// SPDX-License-Identifier: AGPL-3.0-only
//! The NPC hate list and anger mode.
//!
//! Aggro: damage adds its amount to the attacker's entry and the NPC targets the highest entry.
//! A newly chosen target receives `newTargetAggroBonus` (`WorldData/Aggro`). Once per second,
//! every entry other than the current target loses `aggroDecreaseRate` of itself plus
//! `basicAggroDecreaseAmount`, never dropping below zero.
//!
//! Weights and sharing (`NpcData/Aggro`): an attack's aggro is multiplied by the sight weight
//! when the attacker stands in the NPC's sight, by the hate-skill weight for a listed skill
//! category and by the big-reaction weight while the NPC is in a reaction. A share of it
//! (`aggroSendStackRate`, or the first-attack rate) goes to the NPC's spread list, which decays
//! like the hate list. Each second the five largest spread entries go to every NPC of the same
//! clan (an empty clan name included) within `aggroSendToClanDistance`, which receives them
//! times its `aggroReceiveRate`, and only for attackers it sees when `aggroReceiveOnlyInSight`.
//! Members of the NPC's `TerritoryData` party that the clan did not reach receive them within
//! `aggroSendToPartyDistance`. `aggroIgnoreClanName` is ignored.
//!
//! Anger: damage taken outside anger mode fills the gauge, at the template's rate for its HP: low
//! below 30%, medium below 60%, high from there on. When the gauge reaches the template's
//! `Anger@gaugeSize`, anger mode lasts for `Anger@time`, and leaving it empties the gauge.
//! Templates whose gauge is below one, and villagers, never enter anger mode. While angry, the NPC
//! runs at `moveSpeedUpRate` times its run speed. Entering anger mode casts the template's
//! `onChangeAngerMode` skill next, and the death of a party member during a fight starts anger
//! mode with `modeOnProbabilityWhenPartyMemberDead`.

use super::{fights::Side, *};
use tera_datacenter::NpcAggroRule;

/// Where eyes sit on a body, as a share of its height, and the tallest body counted: a boss
/// does not look over the walls of its room (emulator choices).
const EYES: f32 = 0.9;
const TALLEST_EYES: f32 = 200.0;
/// How often non-target hate entries decay and spread entries are shared.
const AGGRO_DECAY_INTERVAL: Duration = Duration::from_secs(1);

/// How many spread entries an NPC shares per second.
const SHARED_ENTRIES: usize = 5;

/// Which of a template's three anger rates (low, medium, high HP) counts at an HP share.
fn anger_band(share: f64) -> usize {
    if share < constant("anger_low_hp") {
        0
    } else if share < constant("anger_high_hp") {
        1
    } else {
        2
    }
}

/// The player behind an attack, for the aggro weights.
pub struct AggroSource<'a> {
    pub char_id: i32,
    /// Its party, for which it strikes.
    pub party: Option<u64>,
    pub xyz: [f32; 3],
    pub skill_categories: &'a [i32],
    /// The attacker's aggro multiplier (threat stat and threat passivities).
    pub scale: f64,
    /// The skill's own aggro effects (flat aggro and anger, taunt, forced top).
    pub effect: Option<tera_assets::SkillAggro>,
}

/// Spread entries one NPC shares this second.
pub(super) struct AggroShare {
    space: WorldSpace,
    side: Side,
    from: u64,
    xyz: [f32; 3],
    clan: String,
    distance: f32,
    /// The sender's party and its sharing range.
    party: Vec<QuestNpc>,
    event_party: Option<super::events::PartyKey>,
    party_distance: f32,
    entries: Vec<(i32, f64)>,
}

/// Sight test: within `view_radius` on the ground, within the smaller of the
/// radius and 500 in height, and inside `heading ± view_angle / 2`, with no wall or
/// hill between.
fn sees(npc: &SpawnedNpc, rule: &NpcAggroRule, xyz: [f32; 3]) -> bool {
    if !xyz.iter().all(|value| value.is_finite()) {
        return false;
    }
    let reach = rule.view_radius.min(500.0);
    if (xyz[2] - npc.xyz[2]).abs() > reach || dist_sq_2d(npc.xyz, xyz) > rule.view_radius.powi(2) {
        return false;
    }
    let view = combat_ai::TargetView::new(npc.xyz, xyz, 0.0, None);
    combat_ai::in_sector(view.angle, npc.heading, 0, rule.view_angle as i32)
        && npc.has_line_of_sight(xyz)
}

impl SpawnedNpc {
    /// Whether the NPC can do something to the player: not on a Pegasus, and on a mount in the
    /// air no farther above or below than it strikes. An emulator choice. Those of a Guardian
    /// Legion mission leave passers-by alone.
    pub(super) fn can_reach(&self, player: &Player) -> bool {
        player.targetable()
            && !self.spares(player)
            && (player.soaring.is_none()
                || (player.z - self.xyz[2]).abs() <= self.combat_attack_range())
    }

    /// Whether no wall or hill stands between this NPC's eyes and a player at `xyz`.
    pub(super) fn has_line_of_sight(&self, xyz: [f32; 3]) -> bool {
        let tallest = self
            .template
            .hit_cylinders
            .iter()
            .map(|body| body.z + body.height)
            .fold(0.0, f32::max);
        let eyes = |xyz: [f32; 3], height: f32| [xyz[0], xyz[1], xyz[2] + height * EYES];
        crate::game::terrain::sees(
            self.space.zone_id(),
            eyes(self.xyz, tallest.clamp(PLAYER_BODY.1, TALLEST_EYES)),
            eyes(xyz, PLAYER_BODY.1),
        )
    }

    /// Adds the aggro of a player's attack: `amount` times the attacker's scale and this NPC's
    /// weights, and its share for the spread list.
    pub(super) fn add_attack_aggro(&mut self, source: &AggroSource<'_>, amount: f64, now: Instant) {
        let mut amount = amount * source.scale.max(0.0);
        if let Some(rule) = self.template.behavior.aggro.clone() {
            if sees(self, &rule, source.xyz) {
                amount *= f64::from(rule.sight_weight);
            }
            if source
                .skill_categories
                .iter()
                .any(|category| rule.hate_skill_categories.contains(category))
            {
                amount *= f64::from(rule.hate_skill_weight);
            }
            if self.is_down(now) || self.air_reaction.is_some_and(|air| air.is_active(now)) {
                amount *= f64::from(rule.big_reaction_weight);
            }
            let rate = if self.spread.contains_key(&source.char_id) {
                rule.send_stack_rate
            } else {
                rule.send_stack_rate_first
            };
            if rate > 0.0 {
                *self.spread.entry(source.char_id).or_insert(0.0) += amount * f64::from(rate);
            }
        }
        self.add_aggro(source.char_id, amount);
    }

    /// The living players of the hate list in this NPC's space, highest aggro first, as the
    /// AI target selectors see them.
    pub(super) fn hate_list_views(&self, online: &Online) -> Vec<combat_ai::TargetView> {
        let mut entries: Vec<_> = self
            .threat
            .iter()
            .map(|(&id, &value)| (id, value))
            .collect();
        entries.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        entries
            .into_iter()
            .filter_map(|(id, _)| {
                let player = online.players.get(&id)?;
                (self.space.contains_player(player) && self.can_reach(player)).then(|| {
                    let xyz = [player.x, player.y, player.z];
                    combat_ai::TargetView::new(
                        self.xyz,
                        xyz,
                        dist_sq_3d(self.xyz, xyz).sqrt(),
                        Some(player.class),
                    )
                    .of(id)
                    .with_health(player.hp, player.max_hp)
                })
            })
            .collect()
    }

    /// Adds `amount` aggro for `char_id` and retargets the highest entry.
    pub(super) fn add_aggro(&mut self, char_id: i32, amount: f64) {
        *self.threat.entry(char_id).or_insert(0.0) += amount.max(0.0);
        self.retarget_by_aggro();
    }

    /// Targets the highest hate entry. A tie keeps the current target, and then the lowest
    /// character ID wins, so the choice does not depend on map order.
    pub(super) fn retarget_by_aggro(&mut self) -> Option<i32> {
        let current = self.aggro_target;
        // A forced top target (`TopAggro`) keeps the NPC while it lasts.
        if let Some((forced, until)) = self.forced_top {
            if until > Instant::now() && self.threat.contains_key(&forced) {
                self.note_aggro_change(Some(forced));
                self.aggro_target = Some(forced);
                return self.aggro_target;
            }
            self.forced_top = None;
        }
        let top = self
            .threat
            .iter()
            .max_by(|(a_id, a), (b_id, b)| {
                a.total_cmp(b)
                    .then_with(|| (current == Some(**a_id)).cmp(&(current == Some(**b_id))))
                    .then_with(|| b_id.cmp(a_id))
            })
            .map(|(&id, _)| id);
        let hate = |id: Option<i32>| id.and_then(|id| self.threat.get(&id).copied());
        let (own, highest) = (hate(current), hate(top).unwrap_or(0.0));
        // Another player has to lead by a margin. One that is gone gives way at once.
        let holds = own.is_some_and(|own| highest < own + constant("aggro_target_change_gap"));
        if top.is_some() && top != current && !holds {
            self.note_aggro_change(top);
            self.combat_ai.new_target |= own.is_some();
            self.aggro_target = top;
            if let Some(entry) = top.and_then(|id| self.threat.get_mut(&id)) {
                *entry += constant("aggro_new_target_bonus");
            }
        }
        self.aggro_target
    }

    /// Removes `char_id` from the hate list (dead, gone or out of reach) and returns the next
    /// target, if any entry remains.
    pub(super) fn drop_aggro(&mut self, char_id: i32) -> Option<i32> {
        self.threat.remove(&char_id);
        if self.aggro_target == Some(char_id) {
            self.aggro_target = None;
        }
        self.retarget_by_aggro()
    }

    /// Forgets every hate entry.
    pub(super) fn clear_aggro(&mut self) {
        self.threat.clear();
        self.spread.clear();
        self.forced_top = None;
        self.aggro_target = None;
        self.aggro_decay_at = None;
    }

    /// Applies the once-per-second decay to every entry except the current target.
    /// Returns the spread entries to share when the one-second step ran.
    pub(super) fn decay_aggro(&mut self, now: Instant) -> Option<AggroShare> {
        if self.threat.is_empty() && self.spread.is_empty() {
            self.aggro_decay_at = None;
            return None;
        }
        let Some(due) = self.aggro_decay_at else {
            self.aggro_decay_at = Some(now + AGGRO_DECAY_INTERVAL);
            return None;
        };
        if now < due {
            return None;
        }
        self.aggro_decay_at = Some(now + AGGRO_DECAY_INTERVAL);
        let rate = constant("aggro_decrease_rate");
        let amount = constant("aggro_decrease_amount");
        let target = self.aggro_target;
        for (&id, value) in self.threat.iter_mut().chain(self.spread.iter_mut()) {
            if Some(id) != target {
                // Truncate the decrement to a whole amount.
                *value = (*value - (*value * rate + amount).trunc()).max(0.0);
            }
        }
        // A returning NPC shares nothing.
        let rule = self.template.behavior.aggro.as_ref()?;
        if self.returning || (rule.clan_distance <= 0.0 && rule.party_distance <= 0.0) {
            return None;
        }
        let mut entries: Vec<_> = self
            .spread
            .iter()
            .filter(|(_, value)| **value > 0.0)
            .map(|(&id, &value)| (id, value))
            .collect();
        entries.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        entries.truncate(SHARED_ENTRIES);
        (!entries.is_empty()).then(|| AggroShare {
            space: self.space,
            side: self.side(),
            from: self.game_id,
            xyz: self.xyz,
            clan: rule.clan_name.clone(),
            distance: rule.clan_distance,
            party: self
                .template
                .behavior
                .party
                .as_ref()
                .map(|party| party.members.iter().map(|member| member.key()).collect())
                .unwrap_or_default(),
            event_party: self.event_party,
            party_distance: rule.party_distance,
            entries,
        })
    }

    /// Receives aggro another NPC of its clan shared.
    fn receive_shared_aggro(&mut self, online: &Online, entries: &[(i32, f64)]) {
        // Nobody matters to it on its way home.
        if self.returning {
            return;
        }
        let Some(rule) = self.template.behavior.aggro.clone() else {
            return;
        };
        let idle = self.aggro_target.is_none();
        for &(char_id, amount) in entries {
            let player = online.players.get(&char_id);
            if player.is_some_and(|player| player.incoming_stats.is_unnoticed()) {
                continue;
            }
            let seen =
                player.is_some_and(|player| sees(self, &rule, [player.x, player.y, player.z]));
            if rule.receive_only_in_sight && !seen {
                continue;
            }
            self.add_aggro(char_id, amount * f64::from(rule.receive_rate));
        }
        if idle && let Some(target) = self.aggro_target {
            self.set_state(online, NpcStatus::Combat, game_id(target));
        }
    }

    /// The authored anger mode of this NPC's template.
    fn anger_profile(&self) -> tera_assets::NpcAnger {
        tera_assets::npc_anger(
            self.template.key.hunting_zone_id,
            self.template.key.template_id,
        )
    }

    /// Adds `amount` anger from damage taken. Returns `true` when this starts anger mode.
    pub(super) fn add_anger(&mut self, amount: i64, now: Instant) -> bool {
        if self.template.is_villager || self.is_enraged(now) || amount <= 0 {
            return false;
        }
        let rates = tera_assets::npc_anger_rates(
            self.template.key.hunting_zone_id,
            self.template.key.template_id,
        );
        let rate = rates[anger_band(self.hp as f64 / self.max_hp.max(1) as f64)];
        self.anger = self.anger.saturating_add((amount as f64 * rate) as i64);
        self.anger >= self.template.anger_gauge && self.start_anger(now)
    }

    /// Enters anger mode for the authored time; templates without a gauge never do. The
    /// template's `onChangeAngerMode` skill, when the NPC has it, is cast next.
    pub(super) fn start_anger(&mut self, now: Instant) -> bool {
        if self.template.is_villager || self.template.anger_gauge < 1 {
            return false;
        }
        let profile = self.anger_profile();
        let duration = Duration::from_millis(u64::from(profile.time_ms));
        self.enraged_until = Some(now + duration);
        let skill = profile.change_skill;
        if skill != 0
            && self
                .attack_skills
                .iter()
                .any(|known| known.skill_id == skill)
        {
            self.combat_ai.anger_skill = Some(skill);
        }
        true
    }

    /// Begins a rage, or the time of the one under way anew, without the skill that a rage
    /// otherwise begins with.
    pub(super) fn rage_at_once(&mut self, now: Instant) {
        if self.is_enraged(now) {
            self.renew_anger(now);
        } else {
            let waiting = self.combat_ai.anger_skill;
            self.start_anger(now);
            self.combat_ai.anger_skill = waiting;
        }
    }

    /// Lets one that rages already do so for its whole time again, without beginning anew.
    fn renew_anger(&mut self, now: Instant) {
        let time = u64::from(self.anger_profile().time_ms);
        self.enraged_until = Some(now + Duration::from_millis(time));
    }

    /// Reaction to a party member's death: outside anger mode, the NPC enters
    /// it with the template's `modeOnProbabilityWhenPartyMemberDead`.
    pub(super) fn on_party_member_death(&mut self, now: Instant) {
        self.combat_ai.note_party_death();
        if self.combat_ai.started.is_none() || self.is_enraged(now) {
            return;
        }
        let chance = self.anger_profile().party_death_probability;
        if chance > 0.0 && crate::damage::Roll::unit(&mut self.wander_rng) < f64::from(chance) {
            self.start_anger(now);
        }
    }

    /// Applies a skill's own aggro effects after its hit: a taunt the NPC's level allows makes
    /// the caster the top entry (the highest aggro plus `targetChangeAggroGap` and
    /// `firstAggroByMonsterView`) and starts anger mode; a forced top keeps the caster targeted
    /// for its duration; flat anger fills the gauge.
    pub(super) fn apply_skill_aggro(
        &mut self,
        char_id: i32,
        effect: tera_assets::SkillAggro,
        now: Instant,
    ) {
        if effect.taunt_level > 0 && self.template.level <= effect.taunt_level {
            let top = self.threat.values().copied().fold(0.0, f64::max);
            let taunted =
                top + constant("aggro_target_change_gap") + constant("aggro_first_by_view");
            self.combat_ai.taunted |= self.aggro_target != Some(char_id);
            self.threat.insert(char_id, taunted);
            self.retarget_by_aggro();
            if self.is_enraged(now) {
                self.renew_anger(now);
            } else {
                self.start_anger(now);
            }
        }
        if effect.top_aggro_ms > 0 && self.threat.contains_key(&char_id) {
            self.forced_top = Some((
                char_id,
                now + Duration::from_millis(u64::from(effect.top_aggro_ms)),
            ));
            self.retarget_by_aggro();
        }
        if effect.anger > 0.0 {
            self.add_anger(effect.anger as i64, now);
        }
    }

    /// Leaves anger mode and empties the gauge.
    pub(super) fn end_anger(&mut self) {
        self.anger = 0;
        self.enraged_until = None;
    }

    /// Run speed with the anger-mode multiplier applied.
    pub(super) fn angry_run_speed(&self, base: i16, now: Instant) -> i16 {
        if !self.is_enraged(now) {
            return base;
        }
        let scaled = f32::from(base) * self.anger_profile().move_speed_up_rate;
        scaled.round().clamp(0.0, f32::from(i16::MAX)) as i16
    }
}

/// Delivers this second's shared spread entries to the clan members in range.
pub(super) fn share_aggro(
    npcs: &mut super::population::Population,
    online: &Online,
    shares: Vec<AggroShare>,
) {
    for share in shares {
        for npc in npcs.within_mut(share.space) {
            if npc.game_id == share.from
                || !share.side.meets(npc.side())
                || !npc.alive
                || npc.returning
                || npc.is_thing()
                || npc.template.is_villager
                || debug_passive(npc.template.key)
            {
                continue;
            }
            let distance_sq = dist_sq_2d(npc.xyz, share.xyz);
            let clan = share.distance > 0.0
                && distance_sq < share.distance.powi(2)
                && npc
                    .template
                    .behavior
                    .aggro
                    .as_ref()
                    .is_some_and(|rule| rule.clan_name == share.clan);
            // Party members the clan did not reach (second pass).
            let party = !clan
                && share.party_distance > 0.0
                && distance_sq < share.party_distance.powi(2)
                && match (share.event_party, npc.event_party) {
                    (Some(own), Some(other)) => own == other,
                    _ => share.party.contains(&npc.template.key),
                };
            if clan || party {
                npc.receive_shared_aggro(online, &share.entries);
            }
        }
    }
}

#[cfg(test)]
impl super::NpcRegistry {
    /// Lets every NPC hate player `char_id`.
    pub(crate) fn provoke_all(&mut self, char_id: i32, amount: f64) {
        for npc in self.npcs.values_mut() {
            npc.add_aggro(char_id, amount);
        }
    }

    pub(crate) fn ids(&self) -> std::collections::HashSet<u64> {
        self.npcs.keys().copied().collect()
    }

    /// What all NPCs together feel for player `char_id`.
    pub(crate) fn hatred(&self, char_id: i32) -> f64 {
        let hates = self
            .npcs
            .values()
            .filter_map(|npc| npc.threat.get(&char_id));
        hates.sum()
    }
}

/// How far from the helped player monsters notice the help.
const SUPPORT_NOTICE: f32 = 1_500.0;

impl SpawnedNpc {
    /// Whoever heals or protects those who fight one that is back for a quest takes part as well.
    fn note_helper(&mut self, helper: i32) {
        if self.encore.is_some() {
            self.tally.hitters.insert(helper);
        }
    }
}

impl super::NpcRegistry {
    /// Looks who draws no hatred for now.
    pub(super) fn heed_unnoticed(&mut self, online: &Online) {
        let players = online.players.values();
        let unnoticed = players.filter(|player| player.incoming_stats.is_unnoticed());
        self.unnoticed.clear();
        self.unnoticed.extend(unnoticed.map(|player| player.id));
    }

    /// Lets the living monsters of `space` up to `level_limit` forget player `char_id`.
    pub fn end_hatred_of(
        &mut self,
        online: &Online,
        space: super::WorldSpace,
        char_id: i32,
        level_limit: i32,
    ) {
        for npc in self.npcs.within_mut(space) {
            if !npc.alive || npc.template.level > level_limit {
                continue;
            }
            npc.spread.remove(&char_id);
            if npc.threat.contains_key(&char_id) {
                if npc.aggro_target == Some(char_id) {
                    npc.release_target(online);
                }
                npc.drop_aggro(char_id);
            }
        }
    }

    /// Records that `helper_id` helped `helped_id`, who stands at `xyz`: every monster near
    /// enough that hates the helped player hates the helper by `amount` more.
    pub fn record_support_aggro(
        &mut self,
        space: super::WorldSpace,
        helper_id: i32,
        (helped_id, xyz): (i32, [f32; 3]),
        amount: f64,
    ) {
        if self.unnoticed.contains(&helper_id) {
            return;
        }
        for npc in self.npcs.within_mut(space) {
            if npc.alive
                && !npc.template.is_villager
                && !npc.returning
                && npc.threat.contains_key(&helped_id)
                && (0..3)
                    .map(|axis| (npc.xyz[axis] - xyz[axis]).powi(2))
                    .sum::<f32>()
                    < SUPPORT_NOTICE * SUPPORT_NOTICE
            {
                npc.add_aggro(helper_id, amount);
                npc.note_helper(helper_id);
            }
        }
    }

    /// Records aggro from healing `healed_id` in `space`: every living engaged monster whose hate
    /// list already includes `healed_id` adds `0.5 * amount` threat for `healer_id`.
    pub fn record_heal_aggro(
        &mut self,
        space: super::WorldSpace,
        healer_id: i32,
        healed_id: i32,
        amount: f64,
    ) {
        if amount <= 0.0 || self.unnoticed.contains(&healer_id) {
            return;
        }
        let threat = (amount * 0.5).max(1.0);
        for npc in self.npcs.within_mut(space) {
            if npc.alive
                && !npc.template.is_villager
                && !npc.returning
                && npc.threat.contains_key(&healed_id)
            {
                npc.add_aggro(healer_id, threat);
                npc.note_helper(healer_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::anger_band;

    #[test]
    fn anger_rates_change_at_thirty_and_sixty_percent_hp() {
        let bands = [0.0, 0.299, 0.3, 0.599, 0.6, 1.0].map(anger_band);
        assert_eq!(bands, [0, 0, 1, 1, 2, 2]);
    }
}
