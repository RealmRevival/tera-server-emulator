// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormalities (buffs and debuffs) on the player and the GM damage guard.
//!
//! The rules are in [`crate::abnormality_rules`]. Whatever begins or ends one here also starts
//! the follow-ups this set off before it returns.

use super::*;
use crate::{
    abnormality_rules::{self as rules, Admission, EndReason, MAX_CHAIN},
    stat_sheet::{LinkedStat, linked_stats},
};
use tera_assets::{
    CancelCondition, CooldownMoment, abnormality_rule, effects::AbnormalityEffectType,
};
use tera_database::SavedAbnormality;

/// An abnormality that has just ended.
struct Ended {
    id: u32,
    reason: EndReason,
    stacks: u32,
}

impl Abnormalities {
    /// Notes what passivities make of `id`, from its beginning or its latest refresh. Returns
    /// whether that changed.
    fn strengthen(&mut self, id: u32, potency: Potency) -> bool {
        let before = if potency == Potency::default() {
            self.potency.remove(&id)
        } else {
            self.potency.insert(id, potency)
        };
        before.unwrap_or_default() != potency
    }

    /// Multiplier of what the running abnormality `id` does to stats and over time.
    pub(super) fn strength(&self, id: u32) -> f64 {
        self.potency
            .get(&id)
            .map_or(1.0, |potency| potency.strength)
    }
}

impl Visit {
    /// Puts an abnormality of the character's own on it, or refreshes it. The rules of its kind
    /// may refuse it.
    pub fn apply_abnormality(&mut self, id: u32, duration_ms: u64) -> io::Result<Vec<Vec<u8>>> {
        let links = linked_stats(self.catalog.abnormality_stat_effects(id), || {
            self.stat_sheet()
        });
        self.receive_abnormality(id, duration_ms, Potency::default(), links)
    }

    /// The same for one that passivities change (`potency`) or that draws on the stats of its
    /// caster (`links`). What it brings along keeps its own values.
    pub(crate) fn receive_abnormality(
        &mut self,
        id: u32,
        duration_ms: u64,
        potency: Potency,
        links: Vec<LinkedStat>,
    ) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        let mut frames = Vec::new();
        if self
            .abnormalities
            .active
            .values()
            .any(|&until| until <= now)
        {
            frames.extend(self.expire_abnormalities()?);
        }
        frames.extend(self.start_abnormality(id, duration_ms, potency, links, 0)?);
        self.start_follow_ups(&mut frames)?;
        Ok(frames)
    }

    /// What the character's passivities (228) make of the time and strength of abnormality `id`.
    fn received(&self, id: u32) -> (f64, f64) {
        let passivities = self.active_passivity_ids();
        (
            self.catalog.passive_received_duration(&passivities, id),
            self.catalog.passive_received_strength(&passivities, id),
        )
    }

    fn start_abnormality(
        &mut self,
        id: u32,
        duration_ms: u64,
        potency: Potency,
        links: Vec<LinkedStat>,
        depth: usize,
    ) -> io::Result<Vec<Vec<u8>>> {
        let (time, strength) = self.received(id);
        let duration_ms = rules::stretched(duration_ms, time);
        let potency = Potency {
            strength: potency.strength * strength,
            ..potency
        };
        let begin = tokio::time::Instant::now();
        let Some(deadline) = begin.checked_add(Duration::from_millis(duration_ms)) else {
            return Ok(Vec::new());
        };
        if id == 0 || duration_ms == 0 || depth >= MAX_CHAIN {
            return Ok(Vec::new());
        }
        let catalog = self.catalog.clone();
        let running: Vec<u32> = self.abnormalities.active.keys().copied().collect();
        let holder = (self.character().Level.max(1), self.combat.in_combat());
        let replaces = match rules::admit(&catalog, &running, id, holder) {
            Admission::Refused => return Ok(Vec::new()),
            Admission::Refresh => {
                return self.refresh_abnormality(id, deadline, potency, links, depth);
            }
            Admission::Begin { replaces } => replaces,
        };
        let active = &self.abnormalities.active;
        let makes_room = replaces.or_else(|| {
            rules::crowded_out(&catalog, active.iter().map(|(&id, &until)| (id, until)))
        });
        let mut frames = Vec::new();
        if let Some(old) = makes_room {
            frames.extend(self.finish_abnormalities(&[(old, EndReason::Removed)])?);
        }
        let stacks = abnormality_rule(id).start_stacks;
        self.abnormalities.active.insert(id, deadline);
        self.abnormalities.levels.insert(id, stacks);
        self.abnormalities.links.set(id, links);
        self.abnormalities.strengthen(id, potency);
        self.schedule_abnormality_ticks(id, begin, deadline);
        self.achievement_events
            .push(crate::achievements::Event::Abnormality(id));
        self.share_abnormality(id, deadline);
        self.fill_shield(id);
        self.count_damage(id);
        self.note_mp_cost(id);
        self.note_promise(id);
        self.hold_auras(id);
        let frame = self.abnormality_begin(id, duration_ms, stacks)?;
        self.broadcast_space_except(&frame);
        self.publish_party_buffs()?;
        frames.push(frame);
        frames.extend(self.switch_changed(id, true)?);
        frames.extend(self.show_body_scale(id)?);
        if !self.waits_for_block(id) {
            let stamina = catalog.abnormality_stamina_on_begin(id, self.stamina().1);
            frames.extend(self.change_stamina(stamina)?);
        }
        frames.extend(self.act_at_once(id)?);
        frames.extend(self.cut_cooldowns(id)?);
        frames.extend(self.start_linked_abnormalities(id, true, depth)?);
        if self.abnormalities.active.contains_key(&id) && self.abnormality_changes_stats(id) {
            frames.extend(self.refresh_stats()?);
        }
        if self
            .catalog
            .abnormality_has_effect(id, AbnormalityEffectType::SkillUnlock)
        {
            frames.extend(self.skill_category_notices(&[id])?);
        }
        if self
            .catalog
            .abnormality_has_effect(id, AbnormalityEffectType::ThreeElements)
        {
            frames.extend(self.restart_elements()?);
        }
        frames.extend(self.change_cooldowns(id, |change| change.when == CooldownMoment::Begun)?);
        Ok(frames)
    }

    /// What abnormality `id` does whenever it begins, also anew: it takes debuffs off its holder
    /// and gives the party nearby something.
    fn act_at_once(&mut self, id: u32) -> io::Result<Vec<Vec<u8>>> {
        let catalog = self.catalog.clone();
        let mut frames = Vec::new();
        if let Some(level) = catalog.abnormality_cleanses(id) {
            let debuffs = tera_assets::Cleanse {
                kinds: Vec::new(),
                level: Some(level),
                reactions: false,
            };
            frames.extend(self.cleanse(&debuffs)?);
        }
        if let Some(change) = catalog.abnormality_hp_at_once(id) {
            let stacks = self.abnormality_stacks(id);
            frames.extend(self.change_hp(&[(change, stacks)])?);
        }
        for pulse in catalog.abnormality_pulses(id) {
            let around = (self.location().1, pulse.radius);
            let given = pulse.abnormality_id;
            frames.extend(crate::combat::give_party(self, given, around, &[])?);
        }
        Ok(frames)
    }

    /// Lets abnormality `id` start or reset the cooldowns it is about at this moment.
    fn change_cooldowns(
        &mut self,
        id: u32,
        now: impl Fn(&tera_assets::CooldownChange) -> bool,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        for change in tera_assets::abnormality_cooldowns(id) {
            if now(change) {
                let catalog = self.catalog.clone();
                frames.extend(crate::combat::change_cooldowns(&catalog, self, change)?);
            }
        }
        Ok(frames)
    }

    /// Adds a stack up to the maximum and restarts the time. Periodic effects keep their beat.
    fn refresh_abnormality(
        &mut self,
        id: u32,
        deadline: tokio::time::Instant,
        potency: Potency,
        links: Vec<LinkedStat>,
        depth: usize,
    ) -> io::Result<Vec<Vec<u8>>> {
        let rule = abnormality_rule(id);
        let before = self.abnormality_stacks(id);
        self.abnormalities
            .levels
            .insert(id, before.max((before + 1).min(rule.max_stacks)));
        let linked = !links.is_empty();
        self.abnormalities.links.set(id, links);
        let changed = self.abnormalities.strengthen(id, potency);
        self.achievement_events
            .push(crate::achievements::Event::Abnormality(id));
        self.fill_shield(id);
        self.note_mp_cost(id);
        let mut frames = self.start_linked_abnormalities(id, false, depth)?;
        if !self.waits_for_block(id) {
            let most = self.stamina().1;
            let stamina = self.catalog.abnormality_stamina_on_begin(id, most);
            frames.extend(self.change_stamina(stamina)?);
        }
        frames.extend(self.act_at_once(id)?);
        frames.extend(self.cut_cooldowns(id)?);
        frames.extend(self.change_cooldowns(id, |change| {
            change.when == CooldownMoment::Begun && !change.starts
        })?);
        // A stack trigger may have used it up.
        let Some(&running_until) = self.abnormalities.active.get(&id) else {
            return Ok(frames);
        };
        if !rule.maintain_time {
            self.abnormalities.active.insert(id, deadline);
            self.share_abnormality(id, deadline);
        }
        let until = if rule.maintain_time {
            running_until
        } else {
            deadline
        };
        frames.push(self.abnormality_refresh(id, until)?);
        frames.extend(self.switch_changed(id, true)?);
        frames.extend(self.show_body_scale(id)?);
        self.publish_party_buffs()?;
        if self.abnormality_changes_stats(id) {
            if linked || changed || self.abnormality_stacks(id) != before {
                frames.extend(self.refresh_stats()?);
            } else {
                // The effects other actors' hits read last longer now.
                self.sync_combat_stats();
            }
        }
        Ok(frames)
    }

    /// Starts or renews the companions of `id` (effect 264) and what its stack count triggers
    /// (effect 248).
    fn start_linked_abnormalities(
        &mut self,
        id: u32,
        begins: bool,
        depth: usize,
    ) -> io::Result<Vec<Vec<u8>>> {
        let catalog = self.catalog.clone();
        let mut frames = Vec::new();
        for companion in catalog.abnormality_companions(id) {
            if let Some(duration) = catalog.abnormality_duration(companion.abnormality_id) {
                frames.extend(self.start_abnormality(
                    companion.abnormality_id,
                    duration,
                    Potency::default(),
                    Vec::new(),
                    depth + 1,
                )?);
            }
        }
        let stacks = self.abnormality_stacks(id);
        for trigger in catalog.abnormality_stack_triggers(id) {
            if trigger.threshold != stacks {
                continue;
            }
            if let Some(duration) = catalog.abnormality_duration(trigger.abnormality_id) {
                frames.extend(self.start_abnormality(
                    trigger.abnormality_id,
                    duration,
                    Potency::default(),
                    Vec::new(),
                    depth + 1,
                )?);
            }
            let left = trigger.stacks_left(stacks, begins);
            if left == stacks {
                continue;
            }
            if abnormality_rule(id).clear_stack {
                if let Some(level) = self.abnormalities.levels.get_mut(&id) {
                    *level = left;
                }
            } else {
                frames.extend(self.finish_abnormalities(&[(id, EndReason::Removed)])?);
            }
        }
        Ok(frames)
    }

    /// Starts what ended abnormalities leave behind (effect 223).
    fn start_follow_ups(&mut self, frames: &mut Vec<Vec<u8>>) -> io::Result<()> {
        for _ in 0..MAX_CHAIN {
            let follow_ups = std::mem::take(&mut self.abnormalities.follow_ups);
            if follow_ups.is_empty() {
                return Ok(());
            }
            for follow_up in follow_ups {
                if (follow_up.always || self.vitals().hp > 0)
                    && let Some(duration) =
                        self.catalog.abnormality_duration(follow_up.abnormality_id)
                {
                    frames.extend(self.start_abnormality(
                        follow_up.abnormality_id,
                        duration,
                        Potency::default(),
                        Vec::new(),
                        0,
                    )?);
                }
            }
        }
        self.abnormalities.follow_ups.clear();
        Ok(())
    }

    /// Remembers `id` when it changes MP costs: only the newest such abnormality counts.
    fn note_mp_cost(&mut self, id: u32) {
        if self
            .catalog
            .abnormality_has_effect(id, AbnormalityEffectType::SkillMpCost)
        {
            self.abnormalities.mp_cost = Some(id);
        }
    }

    /// Remembers the resurrection that `id` promises, unless there is one already.
    fn note_promise(&mut self, id: u32) {
        self.abnormalities.promise = self
            .abnormalities
            .promise
            .or_else(|| self.catalog.abnormality_rebirth(id));
    }

    /// Offers the dead character what an abnormality promised, once.
    pub(crate) fn keep_promise(&mut self) -> io::Result<()> {
        if let Some(offer) = self.abnormalities.promise.take() {
            let mut online = self.online.lock();
            crate::combat::offer_resurrection(&mut online, self.character().Id, "", offer)?;
        }
        Ok(())
    }

    /// Takes off what a monster's skill ends, or one stack of it.
    pub(crate) fn apply_removal(
        &mut self,
        removal: tera_assets::Removal,
    ) -> io::Result<Vec<Vec<u8>>> {
        if let tera_assets::Removal::Stack(id) = removal
            && let Some(frames) = self.lose_stack(id)?
        {
            return Ok(frames);
        }
        let catalog = self.catalog.clone();
        self.end_abnormalities(|id| catalog.abnormality_removed(id, removal))
    }

    /// Takes one stack of abnormality `id` off, unless it is the last one.
    fn lose_stack(&mut self, id: u32) -> io::Result<Option<Vec<Vec<u8>>>> {
        let stacks = self.abnormality_stacks(id);
        let Some(&until) = self.abnormalities.active.get(&id).filter(|_| stacks > 1) else {
            return Ok(None);
        };
        self.abnormalities.levels.insert(id, stacks - 1);
        let mut frames = vec![self.abnormality_refresh(id, until)?];
        if self.abnormality_changes_stats(id) {
            frames.extend(self.refresh_stats()?);
        }
        Ok(Some(frames))
    }

    /// Takes off what `cleanse` covers.
    pub(crate) fn cleanse(&mut self, cleanse: &tera_assets::Cleanse) -> io::Result<Vec<Vec<u8>>> {
        let catalog = self.catalog.clone();
        self.end_abnormalities(|id| catalog.abnormality_cleansed(id, cleanse))
    }

    pub(crate) fn abnormality_stacks(&self, id: u32) -> u32 {
        self.abnormalities.levels.get(&id).copied().unwrap_or(1)
    }

    fn abnormality_begin(&self, id: u32, duration_ms: u64, stacks: u32) -> io::Result<Vec<u8>> {
        S_ABNORMALITY_BEGIN {
            Target: self.game_id(),
            Source: self.game_id(),
            Id: id,
            Duration: duration_ms as i64,
            Stacks: stacks as i32,
            ..Default::default()
        }
        .encode()
    }

    /// Tells everyone about the stacks and the time of `id`; returns the player's own frame.
    fn abnormality_refresh(&self, id: u32, until: tokio::time::Instant) -> io::Result<Vec<u8>> {
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        let frame = S_ABNORMALITY_REFRESH {
            Target: self.game_id(),
            Id: id,
            // Rounded, so a fresh refresh shows its full time.
            Duration: (left.as_micros() as i64 + 999) / 1000,
            Stacks: self.abnormality_stacks(id) as i32,
        }
        .encode()?;
        self.broadcast_space_except(&frame);
        Ok(frame)
    }

    /// Publishes the end of `id` for the NPC AI and other players.
    fn share_abnormality(&self, id: u32, until: tokio::time::Instant) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.abnormalities.insert(id, until);
        }
    }

    /// A shield abnormality fills the character's one pool, whatever was left in it, and a mana
    /// barrier the other one.
    fn fill_shield(&self, id: u32) {
        let stats = self.catalog.abnormality_stats(id);
        let passivities = self.active_passivity_ids();
        let strength = self.catalog.passive_received_strength(&passivities, id);
        let great = tera_assets::effects::AbnormalityEffectType::GreatShield.id() as u32;
        let values = self.catalog.abnormality_tooltip_values(id).iter();
        let great = values
            .filter(|value| value.effect_type == great)
            .map(|value| value.value);
        let great = great.map(|value| value as i64).max();
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            if let Some(great) = great {
                player.great_shield = great;
            }
            if stats.shield > 0 {
                player.shield = crate::stats::scaled(stats.shield, strength);
            }
            if let Some(barrier) = stats.barrier {
                player.barrier = barrier;
                player.barrier.pool = crate::stats::scaled(barrier.pool, strength);
            }
        }
    }

    /// Starts to count the damage after which `id` ends, if it has such a limit.
    fn count_damage(&self, id: u32) {
        if !abnormality_rule(id).counts_damage() {
            return;
        }
        let max_hp = self.class_stat_sheet().get(crate::stat_sheet::Stat::MaxHp) as i64;
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            let count = crate::online::DamageCount { taken: 0, max_hp };
            player.abnormality_damage.insert(id, count);
        }
    }

    /// Gives what running abnormalities hold ready for a blocked hit. The stamina of one that
    /// waits for a block comes now as well, once.
    pub(super) fn receive_for_block(&mut self, gifts: &[(u32, u32)]) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        let mut paid = Vec::new();
        for &(waiting, given) in gifts {
            if self.vitals().hp <= 0 || !self.held_abnormalities().contains(&waiting) {
                continue;
            }
            let most = self.stamina().1;
            let stamina = self.catalog.abnormality_stamina_on_begin(waiting, most);
            if stamina != 0 && !paid.contains(&waiting) {
                paid.push(waiting);
                let pool = self.class_resource();
                frames.extend(self.combat.change_stamina(pool, stamina)?);
            }
            if let Some(duration) = self.catalog.abnormality_duration(given) {
                frames.extend(self.apply_abnormality(given, duration)?);
            }
        }
        Ok(frames)
    }

    /// Whether abnormality `id` waits for a blocked hit.
    fn waits_for_block(&self, id: u32) -> bool {
        let effect = tera_assets::effects::AbnormalityEffectType::OnBlock;
        self.catalog.abnormality_has_effect(id, effect)
    }

    /// Counts HP the character lost by itself, as [`crate::online::Player::suffer`] does for
    /// hits.
    pub(super) fn suffer(&self, damage: i64) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.suffer(damage);
        }
    }

    /// Starts the periodic effects of abnormality `id`.
    fn schedule_abnormality_ticks(
        &mut self,
        id: u32,
        begin: tokio::time::Instant,
        until: tokio::time::Instant,
    ) {
        for (index, tick) in self.catalog.abnormality_ticks(id).iter().enumerate() {
            let first = tick.first_after(until.saturating_duration_since(begin));
            self.abnormalities.ticks.insert((id, index), begin + first);
        }
    }

    /// What is left of `damage` from an abnormality after the shield and the GM guard, with the
    /// frame that shows the absorbed part. A duel never kills.
    fn reduce_abnormality_damage(
        &self,
        damage: i64,
        hp: i64,
    ) -> io::Result<(i64, Option<Vec<u8>>)> {
        let mut online = self.online.lock();
        let in_group = online.fights_in_group(self.character().Id);
        let Some(player) = online.players.get_mut(&self.character().Id) else {
            return Ok((self.damage_guard.limit(damage, hp).min(hp), None));
        };
        let absorbed = player.absorb(damage);
        let duels = player.duel.is_some() || in_group;
        let most = if duels { hp - 1 } else { hp };
        let frame = (absorbed > 0)
            .then(|| {
                S_ABNORMALITY_DAMAGE_ABSORB {
                    Target: self.game_id(),
                    Damage: u32::try_from(absorbed).unwrap_or(u32::MAX),
                }
                .encode()
            })
            .transpose()?;
        let damage = self.damage_guard.limit(damage - absorbed, hp);
        let damage = player.spare(damage, hp);
        let damage = damage.min(most);
        Ok((damage, frame))
    }

    /// Applies the due changes of periodic effects, each with its stacks and the factor of its
    /// healer, in one vitals update.
    fn apply_ticks(
        &mut self,
        ticks: &[(tera_datacenter::AbnormalityTick, u32, Potency)],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut vitals = self.vitals();
        if ticks.is_empty() || vitals.hp <= 0 {
            return Ok(Vec::new());
        }
        let heal_received = self.healing_received();
        // What is lost at the same time is lost all the same.
        let (no_hp, no_mp) = self.recovery_blocked();
        let unharmed = self.immunity().blocks_periodic_damage();
        let (_, max_stamina) = self.stamina();
        let before = (vitals.hp, vitals.mp);
        let mut frames = Vec::new();
        let mut stamina_delta = 0_i32;
        let (mut hurt, mut lost) = (false, 0);
        for &(tick, stacks, potency) in ticks {
            let tick = tick.strengthened(potency.strength);
            match tick.resource {
                tera_datacenter::TickResource::Hp => {
                    // The healer strengthens points, not shares of the maximum.
                    let tick = if tick.percent || tick.value <= 0.0 {
                        tick
                    } else {
                        tick.strengthened(potency.healer)
                    };
                    let mut change = tick.amount(vitals.max_hp, stacks);
                    if self.flying() {
                        change = change.max(0);
                    }
                    if change > 0 && no_hp {
                        continue;
                    } else if change > 0 {
                        let healed =
                            (change as f64 * heal_received * potency.healing).round() as i64;
                        vitals.hp = vitals.hp.saturating_add(healed).min(vitals.max_hp);
                    } else if change < 0 {
                        let mp = self.vitals().mp;
                        let (damage, absorbed) =
                            self.reduce_abnormality_damage(change.saturating_neg(), vitals.hp)?;
                        // A mana barrier has taken its price already.
                        vitals.mp = (vitals.mp - (mp - self.vitals().mp)).max(0);
                        frames.extend(absorbed);
                        hurt |= damage > 0;
                        // An immunity spares the HP, not the shield.
                        let damage = if unharmed { 0 } else { damage };
                        vitals.hp -= damage;
                        lost += damage;
                        if vitals.hp <= 0 {
                            break;
                        }
                    }
                }
                tera_datacenter::TickResource::Mp => {
                    let mut change = tick.amount(i64::from(vitals.max_mp), stacks);
                    if no_mp {
                        change = change.min(0);
                    }
                    vitals.mp = i64::from(vitals.mp)
                        .saturating_add(change)
                        .clamp(0, i64::from(vitals.max_mp)) as i32;
                }
                tera_datacenter::TickResource::Stamina => {
                    let change = tick.amount(i64::from(max_stamina), stacks);
                    stamina_delta =
                        stamina_delta.saturating_add(i32::try_from(change).unwrap_or(i32::MAX));
                }
            }
        }
        if (vitals.hp, vitals.mp) != before {
            let died = vitals.hp <= 0;
            frames.extend(self.apply_vitals(vitals)?);
            self.suffer(lost);
            if died {
                frames.extend(self.show_death()?);
                return Ok(frames);
            }
        }
        if stamina_delta != 0
            && let Some(frame) = self.change_stamina(stamina_delta)?
        {
            frames.push(frame);
        }
        if hurt {
            frames.extend(self.cancel_abnormalities(CancelCondition::PeriodicDamage)?);
        }
        Ok(frames)
    }

    /// Runs every periodic effect due by now, including a tick that falls exactly on its
    /// abnormality's end, and reschedules it.
    fn run_abnormality_ticks(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        let catalog = self.catalog.clone();
        let mut due = Vec::new();
        let Abnormalities {
            active,
            levels,
            potency,
            ticks,
            ..
        } = &mut self.abnormalities;
        ticks.retain(|&(id, index), next| {
            let Some(&until) = active.get(&id) else {
                return false;
            };
            let Some(tick) = catalog.abnormality_ticks(id).get(index) else {
                return false;
            };
            while *next <= now && *next <= until {
                due.push((
                    *tick,
                    levels.get(&id).copied().unwrap_or(1),
                    potency.get(&id).copied().unwrap_or_default(),
                ));
                *next += tick.interval();
            }
            true
        });
        self.apply_ticks(&due)
    }

    /// Drops the periodic changes that came due while the client was loading; the beat goes on.
    fn skip_missed_ticks(&mut self) {
        let now = tokio::time::Instant::now();
        let catalog = self.catalog.clone();
        for (&(id, index), next) in &mut self.abnormalities.ticks {
            if let Some(tick) = catalog.abnormality_ticks(id).get(index) {
                while *next <= now {
                    *next += tick.interval();
                }
            }
        }
    }

    /// Puts the abnormality of a scripted territory on the character. It goes with the zone.
    pub(crate) fn enter_abnormal_territory(
        &mut self,
        id: u32,
        duration_ms: u64,
    ) -> io::Result<Vec<Vec<u8>>> {
        let frames = self.apply_abnormality(id, duration_ms)?;
        if self.abnormalities.active.contains_key(&id) {
            self.abnormalities.territorial.insert(id);
        }
        Ok(frames)
    }

    /// Ends the abnormalities of the territories in the zone the character leaves.
    pub(super) fn leave_abnormal_territories(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let territorial = std::mem::take(&mut self.abnormalities.territorial);
        self.end_abnormalities(|id| territorial.contains(&id))
    }

    /// Takes the active abnormalities `which` selects off the character.
    pub fn end_abnormalities(&mut self, which: impl Fn(u32) -> bool) -> io::Result<Vec<Vec<u8>>> {
        let mut ending: Vec<_> = self
            .abnormalities
            .active
            .keys()
            .filter(|&&id| which(id))
            .map(|&id| (id, EndReason::Removed))
            .collect();
        ending.sort_unstable_by_key(|&(id, _)| id);
        let mut frames = self.finish_abnormalities(&ending)?;
        self.start_follow_ups(&mut frames)?;
        Ok(frames)
    }

    /// Ends the abnormalities `condition` cancels, or takes one stack of those that lose them
    /// one by one.
    pub(crate) fn cancel_abnormalities(
        &mut self,
        condition: CancelCondition,
    ) -> io::Result<Vec<Vec<u8>>> {
        self.cancel_abnormalities_by_skill(condition, &[])
    }

    /// [`Self::cancel_abnormalities`] for a skill with `categories`.
    pub(crate) fn cancel_abnormalities_by_skill(
        &mut self,
        condition: CancelCondition,
        categories: &[i32],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        let running = self.abnormalities.active.keys().copied();
        for id in rules::cancelled(running, condition, categories) {
            let by_stack = abnormality_rule(id).clear_stack && !condition.is_forced();
            let lost = if by_stack { self.lose_stack(id)? } else { None };
            if let Some(refreshed) = lost {
                frames.extend(refreshed);
            } else {
                let reason = if by_stack || condition.is_forced() {
                    EndReason::Removed
                } else {
                    EndReason::Cancelled
                };
                frames.extend(self.finish_abnormalities(&[(id, reason)])?);
            }
        }
        self.start_follow_ups(&mut frames)?;
        Ok(frames)
    }

    /// Ends the abnormalities that last until skill `skill_id` of the character ends, some of
    /// them a second later. That later end stands even if the abnormality ends and begins again
    /// before it.
    pub(crate) fn skill_ended(&mut self, skill_id: u32) -> io::Result<Vec<Vec<u8>>> {
        let catalog = self.catalog.clone();
        let Some(skill) = catalog.combat.player_skill(self.template_id(), skill_id) else {
            return Ok(Vec::new());
        };
        let later = tokio::time::Instant::now() + Duration::from_secs(1);
        let running = self.abnormalities.active.keys().copied();
        self.abnormalities.ending.extend(
            rules::cancelled(running, CancelCondition::SkillEndedLater, &skill.categories)
                .into_iter()
                .map(|id| (later, id)),
        );
        let mut frames =
            self.cancel_abnormalities_by_skill(CancelCondition::SkillEnded, &skill.categories)?;
        if let Some(slowed) = tera_assets::charge_abnormality(self.template_id(), skill_id) {
            frames.extend(self.end_abnormalities(|id| id == slowed)?);
        }
        Ok(frames)
    }

    /// Ends the abnormalities that do not last into combat, or not beyond it. Passivities may
    /// bring others when combat starts.
    pub(crate) fn stance_changed(&mut self, combat: bool) -> io::Result<Vec<Vec<u8>>> {
        if !combat {
            return self.cancel_abnormalities(CancelCondition::CombatEnded);
        }
        let mut frames = self.cancel_abnormalities(CancelCondition::CombatStarted)?;
        frames.extend(self.cancel_abnormalities(CancelCondition::CombatStartedForced)?);
        frames.extend(self.combat_started()?);
        Ok(frames)
    }

    /// Ends the abnormality of a shield that damage used up, unless a new one fills the pool
    /// again.
    pub(crate) fn shield_broken(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.pool_empty(CancelCondition::ShieldEmpty, |player| player.shield)
    }

    /// The same for a great shield.
    pub(crate) fn great_shield_broken(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.pool_empty(CancelCondition::GreatShieldEmpty, |player| {
            player.great_shield
        })
    }

    /// Lets the passivity rest that has saved the character, and brings what comes with it.
    pub(crate) fn rescued(&mut self, passivity: i32, abnormality: u32) -> io::Result<Vec<Vec<u8>>> {
        self.combat.passivity_works(passivity);
        let Some(duration) = self.catalog.abnormality_duration(abnormality) else {
            return Ok(Vec::new());
        };
        self.apply_abnormality(abnormality, duration)
    }

    /// The same for a mana barrier.
    pub(crate) fn barrier_broken(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.pool_empty(CancelCondition::BarrierEmpty, |player| player.barrier.pool)
    }

    fn pool_empty(
        &mut self,
        condition: CancelCondition,
        pool: impl Fn(&crate::online::Player) -> i64,
    ) -> io::Result<Vec<Vec<u8>>> {
        let filled = self
            .online
            .lock()
            .players
            .get(&self.character().Id)
            .is_none_or(|player| pool(player) > 0);
        if filled {
            return Ok(Vec::new());
        }
        self.cancel_abnormalities(condition)
    }

    /// Takes one stack of `id`; the last one ends it.
    pub(crate) fn spend_stack(&mut self, id: u32) -> io::Result<Vec<Vec<u8>>> {
        let stacks = self.abnormality_stacks(id);
        let Some(&until) = self.abnormalities.active.get(&id) else {
            return Ok(Vec::new());
        };
        if stacks <= 1 {
            return self.end_abnormalities(|carried| carried == id);
        }
        self.abnormalities.levels.insert(id, stacks - 1);
        let mut frames = vec![self.abnormality_refresh(id, until)?];
        if self.abnormality_changes_stats(id) {
            frames.extend(self.refresh_stats()?);
        }
        Ok(frames)
    }

    /// What keeps the crystals of the character whole if it dies here and now. One that is used
    /// up goes before one that is not.
    pub(crate) fn crystal_ward(&self) -> Ward {
        if self.fell || self.catalog.items.is_battlefield(self.location().0) {
            return Ward::All;
        }
        let running = self.active_abnormalities();
        let with = |effect| {
            running
                .iter()
                .map(|&(id, _)| id)
                .find(|&id| self.catalog.abnormality_has_effect(id, effect))
        };
        if let Some(id) = with(AbnormalityEffectType::CrystalWard) {
            Ward::Stack(id)
        } else if with(AbnormalityEffectType::CrystalImmunity).is_some() {
            Ward::All
        } else {
            Ward::None
        }
    }

    /// Ends what a reaction of this `sort` ends; fear ends with every one.
    pub(crate) fn end_by_reaction(&mut self, sort: i32) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = self.cancel_abnormalities_by_skill(CancelCondition::Reaction, &[sort])?;
        let running = self.abnormalities.active.keys().copied();
        let mut fears: Vec<_> = running
            .filter(|&id| crate::game::landing::frightens(&self.catalog, id))
            .map(|id| (id, EndReason::Cancelled))
            .collect();
        fears.sort_unstable_by_key(|&(id, _)| id);
        frames.extend(self.finish_abnormalities(&fears)?);
        self.start_follow_ups(&mut frames)?;
        Ok(frames)
    }

    /// Ends the abnormalities whose limit of lost HP is reached, with all their stacks.
    pub(crate) fn wear_off(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let mut ending: Vec<_> = self
            .online
            .lock()
            .players
            .get(&self.character().Id)
            .into_iter()
            .flat_map(|player| player.worn_off())
            .map(|id| (id, EndReason::Cancelled))
            .collect();
        ending.sort_unstable_by_key(|&(id, _)| id);
        let mut frames = self.finish_abnormalities(&ending)?;
        self.start_follow_ups(&mut frames)?;
        Ok(frames)
    }

    /// Ends every abnormality that does not survive death, and the runemarks of a Valkyrie.
    pub(crate) fn end_abnormalities_on_death(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let catalog = self.catalog.clone();
        let mut frames = self.clear_runemarks()?;
        frames.extend(self.end_abnormalities(|id| !catalog.abnormality_stats(id).kept_on_death)?);
        Ok(frames)
    }

    /// Shows the running abnormalities again after the character entered a space; shields are
    /// full again. Time went on while the client was loading, but periodic effects did not.
    pub(super) fn show_abnormalities(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.skip_missed_ticks();
        let mut frames = self.expire_abnormalities()?;
        if self.first_entry {
            frames.extend(self.cancel_abnormalities(CancelCondition::LoggedIn)?);
        }
        let shown = frames.len();
        for (id, left_ms) in self.active_abnormalities() {
            self.fill_shield(id);
            self.count_damage(id);
            let frame = self.abnormality_begin(id, left_ms, self.abnormality_stacks(id))?;
            self.broadcast_space_except(&frame);
            frames.push(frame);
        }
        if frames.len() > shown {
            self.publish_party_buffs()?;
        }
        Ok(frames)
    }

    /// Takes up what the character carried when it left the game. The time of most stood still
    /// since then.
    pub(super) fn restore_abnormalities(&mut self, saved: Vec<(SavedAbnormality, i64)>) {
        let now = tokio::time::Instant::now();
        for (saved, offline_ms) in saved {
            let real_time = abnormality_rule(saved.id).real_time;
            let left = saved.remaining_ms - if real_time { offline_ms } else { 0 };
            let Some(until) = u64::try_from(left)
                .ok()
                .filter(|&left| left > 0 && self.catalog.abnormality_duration(saved.id).is_some())
                .and_then(|left| now.checked_add(Duration::from_millis(left)))
            else {
                continue;
            };
            self.abnormalities.active.insert(saved.id, until);
            self.abnormalities
                .levels
                .insert(saved.id, saved.stacks.max(1));
            self.abnormalities.links.set(saved.id, Vec::new());
            // What the skill of its caster added is not kept.
            let (_, strength) = self.received(saved.id);
            let potency = Potency {
                strength,
                ..Potency::default()
            };
            self.abnormalities.strengthen(saved.id, potency);
            self.schedule_abnormality_ticks(saved.id, now, until);
            self.note_mp_cost(saved.id);
            self.note_promise(saved.id);
            self.hold_auras(saved.id);
        }
    }

    /// What the character keeps when it leaves the game: whatever has a time limit and is not
    /// lost by a teleport or with the zone.
    pub(super) fn abnormalities_to_save(&mut self) -> Vec<SavedAbnormality> {
        let ended = self
            .cancel_abnormalities(CancelCondition::Teleported)
            .and_then(|_| self.leave_abnormal_territories());
        if let Err(error) = ended {
            tracing::warn!("Failed to end abnormalities at logout: {error}");
        }
        self.active_abnormalities()
            .into_iter()
            .filter(|&(id, _)| !self.catalog.abnormality_stats(id).infinite)
            // A Fusion does not stay open without the elements, a buff that shows the weak side of
            // a monster is nothing without that, and what comes with runemarks not without them.
            // None of them is kept.
            .filter(|&(id, _)| {
                let effects = [
                    AbnormalityEffectType::ElementsReady,
                    AbnormalityEffectType::WeakDirection,
                ];
                let mut effects = effects.into_iter();
                !effects.any(|effect| self.catalog.abnormality_has_effect(id, effect))
                    && !tera_assets::comes_with_runemarks(id)
            })
            .map(|(id, left_ms)| SavedAbnormality {
                id,
                remaining_ms: left_ms as i64,
                stacks: self.abnormality_stacks(id),
            })
            .collect()
    }

    /// Sends the active abnormalities to the other party members.
    fn publish_party_buffs(&self) -> io::Result<()> {
        let active = self.active_abnormalities();
        self.parties
            .lock()
            .update_buffs(self.character().Id, &active)
    }

    pub(crate) fn has_abnormality(&self, id: u32) -> bool {
        self.abnormalities.active.contains_key(&id)
    }

    /// Active abnormalities with their remaining milliseconds.
    pub fn active_abnormalities(&self) -> Vec<(u32, u64)> {
        let now = tokio::time::Instant::now();
        let mut list: Vec<_> = self
            .abnormalities
            .active
            .iter()
            .filter(|&(_, &until)| until > now)
            .map(|(&id, &until)| (id, until.duration_since(now).as_millis() as u64))
            .collect();
        list.sort_unstable();
        list
    }

    pub fn damage_guard(&self) -> crate::online::DamageGuard {
        self.damage_guard
    }

    pub fn set_damage_guard(&mut self, guard: crate::online::DamageGuard) {
        self.damage_guard = guard;
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.damage_guard = guard;
        }
    }

    /// When the next periodic effect or end is due. Nothing is while the client loads a zone.
    pub fn abnormality_deadline(&self) -> Option<tokio::time::Instant> {
        if !self.entered() {
            return None;
        }
        self.abnormalities
            .active
            .values()
            .chain(self.abnormalities.ticks.values())
            .chain(self.abnormalities.ending.iter().map(|(due, _)| due))
            .copied()
            .chain(self.aura_deadline())
            .min()
    }

    pub fn can_inspect_abnormality(&self, target: u64, id: u32) -> bool {
        let now = tokio::time::Instant::now();
        if target == self.game_id() {
            return self
                .abnormalities
                .active
                .get(&id)
                .is_some_and(|&until| now < until);
        }
        let online = self.online.lock();
        let Some(player) = online.players.get(&self.character().Id) else {
            return false;
        };
        player.displayed.iter().any(|id_in_view| {
            online.players.get(id_in_view).is_some_and(|peer| {
                peer.game_id() == target
                    && online.same_space(player, peer)
                    && peer
                        .abnormalities
                        .get(&id)
                        .is_some_and(|&until| now < until)
            })
        })
    }

    /// Runs the due periodic effects and ends the abnormalities whose time is up. Does nothing
    /// while the client loads a zone: the character has no live HP and MP then.
    pub fn expire_abnormalities(&mut self) -> io::Result<Vec<Vec<u8>>> {
        if !self.entered() {
            return Ok(Vec::new());
        }
        let mut frames = self.run_abnormality_ticks()?;
        let now = tokio::time::Instant::now();
        let mut due: Vec<_> = self
            .abnormalities
            .active
            .iter()
            .filter(|&(_, &until)| until <= now)
            .map(|(&id, &until)| (until, id))
            .collect();
        due.sort_unstable();
        let mut due: Vec<_> = due
            .into_iter()
            .map(|(_, id)| (id, EndReason::Expired))
            .collect();
        self.abnormalities.ending.retain(|&(at, id)| {
            if at <= now {
                due.push((id, EndReason::Cancelled));
            }
            at > now
        });
        frames.extend(self.finish_abnormalities(&due)?);
        self.start_follow_ups(&mut frames)?;
        frames.extend(self.tick_auras()?);
        Ok(frames)
    }

    /// Ends the given abnormalities and the companions that go with them. Follow-ups wait for
    /// [`Self::start_follow_ups`].
    fn finish_abnormalities(&mut self, ending: &[(u32, EndReason)]) -> io::Result<Vec<Vec<u8>>> {
        let catalog = self.catalog.clone();
        let mut ended = Vec::new();
        for &(id, reason) in ending {
            self.take_abnormality(id, reason, &mut ended);
        }
        if ended.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            for Ended { id, .. } in &ended {
                player.abnormalities.remove(id);
                player.abnormality_damage.remove(id);
                player.block.take_if(|stance| stance.lent_by == Some(*id));
                let stats = catalog.abnormality_stats(*id);
                if stats.shield > 0 {
                    player.shield = 0;
                }
                if catalog.abnormality_has_effect(*id, AbnormalityEffectType::GreatShield) {
                    player.great_shield = 0;
                }
                if stats.barrier.is_some() {
                    player.barrier = Default::default();
                }
            }
        }
        let relocked: Vec<u32> = ended
            .iter()
            .map(|ended| ended.id)
            .filter(|&id| catalog.abnormality_has_effect(id, AbnormalityEffectType::SkillUnlock))
            .collect();
        if ended.iter().any(|ended| {
            catalog.abnormality_has_effect(ended.id, AbnormalityEffectType::SkillMpCost)
        }) {
            self.abnormalities.mp_cost = None;
        }
        if !ended.is_empty() {
            self.combat.abnormality_ended();
        }
        let mut frames = Vec::with_capacity(ended.len());
        for Ended { id, .. } in &ended {
            let frame = S_ABNORMALITY_END {
                Target: self.game_id(),
                Id: *id,
            }
            .encode()?;
            self.broadcast_space_except(&frame);
            frames.push(frame);
            frames.extend(self.switch_changed(*id, false)?);
            frames.extend(self.show_body_scale(*id)?);
        }
        self.publish_party_buffs()?;
        if ended
            .iter()
            .any(|ended| self.abnormality_changes_stats(ended.id))
        {
            frames.extend(self.refresh_stats()?);
        }
        frames.extend(self.skill_category_notices(&relocked)?);
        for &Ended { id, reason, .. } in &ended {
            frames.extend(self.change_cooldowns(id, |change| match change.when {
                CooldownMoment::Begun => false,
                CooldownMoment::Expired => reason == EndReason::Expired,
                CooldownMoment::Ended => true,
            })?);
            frames.extend(self.weak_direction_closed(id)?);
            if catalog.abnormality_has_effect(id, AbnormalityEffectType::ThreeElements) {
                frames.extend(self.restart_elements()?);
            } else if catalog.abnormality_has_effect(id, AbnormalityEffectType::ElementsReady) {
                frames.extend(self.fusion_closed(id)?);
            }
        }
        let most = self.stamina().1;
        for ended in &ended {
            let gain = catalog.abnormality_stamina_on_end(ended.id, most);
            frames.extend(self.change_stamina(gain)?);
        }
        let changes: Vec<_> = ended
            .iter()
            .filter(|ended| ended.reason == EndReason::Expired)
            .filter_map(|ended| Some((catalog.abnormality_hp_on_end(ended.id)?, ended.stacks)))
            .collect();
        frames.extend(self.change_hp(&changes)?);
        let postponed = AbnormalityEffectType::PostponedDeath;
        if ended
            .iter()
            .any(|ended| catalog.abnormality_has_effect(ended.id, postponed))
        {
            frames.extend(self.pay_owed_damage()?);
        }
        Ok(frames)
    }

    /// Takes the damage whose deadly part was only postponed (effect 328); healing since then
    /// counts against it. A duel never kills.
    fn pay_owed_damage(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let (owed, least) = {
            let mut online = self.online.lock();
            let Some(player) = online.players.get_mut(&self.character().Id) else {
                return Ok(Vec::new());
            };
            let owed = std::mem::take(&mut player.owed_damage);
            (owed, i64::from(player.duel.is_some()))
        };
        let mut vitals = self.vitals();
        let before = vitals.hp;
        if owed <= 0 || before <= 0 {
            return Ok(Vec::new());
        }
        vitals.hp = (before - owed).max(least);
        let mut frames = self.apply_vitals(vitals)?;
        self.suffer(before - vitals.hp);
        if vitals.hp <= 0 {
            frames.extend(self.show_death()?);
        }
        Ok(frames)
    }

    /// Lets abnormalities change the HP of their holder at once, each with its stacks.
    fn change_hp(
        &mut self,
        changes: &[(tera_datacenter::HpChange, u32)],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        if changes.is_empty() {
            return Ok(frames);
        }
        let unharmed = self.immunity().blocks_periodic_damage();
        let mut vitals = self.vitals();
        let before_hp = vitals.hp;
        let (no_hp, _) = self.recovery_blocked();
        for &(change, stacks) in changes {
            if vitals.hp <= 0 {
                break;
            }
            // Method 1 sets HP, which is no damage. An immunity spares the HP, not the shield.
            let harmless = self.flying() || (unharmed && change.method != 1);
            let change = change.amount(vitals.hp, vitals.max_hp, stacks);
            if change < 0 {
                let (damage, absorbed) =
                    self.reduce_abnormality_damage(change.saturating_neg(), vitals.hp)?;
                // A mana barrier may have taken its price.
                vitals.mp = self.vitals().mp;
                frames.extend(absorbed);
                vitals.hp -= if harmless { 0 } else { damage };
            } else if change > 0 && !no_hp {
                vitals.hp = vitals.hp.saturating_add(change).min(vitals.max_hp);
            }
        }
        if vitals.hp != before_hp {
            let died = vitals.hp <= 0;
            frames.extend(self.apply_vitals(vitals)?);
            self.suffer(before_hp - vitals.hp);
            if died {
                frames.extend(self.show_death()?);
            }
        }
        Ok(frames)
    }

    /// Whether a skill with `categories` is locked: it carries a locked category, and no
    /// running abnormality unlocks one of its categories (effect 209).
    pub(crate) fn skill_locked(&self, categories: &[i32]) -> bool {
        let locked = tera_assets::locked_skill_categories();
        categories.iter().any(|category| locked.contains(category))
            && !categories
                .iter()
                .any(|&category| self.skill_category_unlocked(category))
    }

    /// The running abnormality that lets skills with `categories` block, if there is one.
    pub(crate) fn block_lender(&self, categories: &[i32]) -> Option<u32> {
        let lends = |&id: &u32| {
            let named = self.catalog.abnormality_categories(id);
            self.catalog
                .abnormality_has_effect(id, AbnormalityEffectType::BlocksWithSkills)
                && (named.is_empty() || named.iter().any(|it| categories.contains(it)))
        };
        self.abnormalities.active.keys().copied().find(lends)
    }

    /// Whether a running abnormality has `effect`.
    pub(crate) fn carries(&self, effect: AbnormalityEffectType) -> bool {
        let now = tokio::time::Instant::now();
        let mut active = self.abnormalities.active.iter();
        active.any(|(&id, &until)| until > now && self.catalog.abnormality_has_effect(id, effect))
    }

    fn skill_category_unlocked(&self, category: i32) -> bool {
        let now = tokio::time::Instant::now();
        self.abnormalities.active.iter().any(|(&id, &until)| {
            until > now
                && self
                    .catalog
                    .abnormality_has_effect(id, AbnormalityEffectType::SkillUnlock)
                && self.catalog.abnormality_categories(id).contains(&category)
        })
    }

    /// Tells the client whether the locked categories that abnormalities `ids` name are usable
    /// now.
    fn skill_category_notices(&self, ids: &[u32]) -> io::Result<Vec<Vec<u8>>> {
        ids.iter()
            .flat_map(|&id| self.catalog.abnormality_categories(id))
            .filter(|category| tera_assets::locked_skill_categories().contains(category))
            .map(|&category| self.skill_category_notice(category))
            .collect()
    }

    /// Tells the client which skill categories are locked, along with its skill list.
    pub(crate) fn locked_category_notices(&self) -> io::Result<Vec<Vec<u8>>> {
        tera_assets::locked_skill_categories()
            .iter()
            .filter(|&&category| !self.skill_category_unlocked(category))
            .map(|&category| self.skill_category_notice(category))
            .collect()
    }

    fn skill_category_notice(&self, category: i32) -> io::Result<Vec<u8>> {
        S_SKILL_CATEGORY {
            Category: category.unsigned_abs(),
            Enabled: self.skill_category_unlocked(category),
            ..Default::default()
        }
        .encode()
    }

    /// Removes `id` from the running abnormalities, its companions first, and notes its
    /// follow-ups.
    fn take_abnormality(&mut self, id: u32, reason: EndReason, ended: &mut Vec<Ended>) {
        if self.abnormalities.active.remove(&id).is_none() {
            return;
        }
        self.abnormalities.territorial.remove(&id);
        let stacks = self.abnormalities.levels.remove(&id).unwrap_or(1);
        self.abnormalities.links.remove(id);
        self.abnormalities.potency.remove(&id);
        self.abnormalities.givers.remove(&id);
        if self.catalog.abnormality_rebirth(id).is_some() && self.vitals().hp > 0 {
            self.abnormalities.promise = None;
        }
        self.abnormalities
            .ticks
            .retain(|&(tick_id, _), _| tick_id != id);
        for effect in self.drop_auras(id) {
            self.take_abnormality(effect, EndReason::Removed, ended);
        }
        let catalog = self.catalog.clone();
        for companion in catalog.abnormality_companions(id) {
            if companion.ends_with_owner {
                self.take_abnormality(companion.abnormality_id, EndReason::Removed, ended);
            }
        }
        self.abnormalities
            .follow_ups
            .extend(rules::follow_ups(&catalog, id, reason));
        ended.push(Ended { id, reason, stacks });
    }

    /// Ends what does not survive death, shows the character's death to the space and opens the
    /// revive panel.
    pub(crate) fn show_death(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let _ = self.last_reaction(true);
        // The dead lie on the ground, whatever carried them.
        self.set_action_position(self.ground_place(), self.state.heading);
        let mut frames = self.set_mount(0, 0)?;
        self.stand();
        frames.extend(self.end_abnormalities_on_death()?);
        let (_, [x, y, z]) = self.location();
        let life = S_CREATURE_LIFE {
            GameId: self.game_id(),
            X: x,
            Y: y,
            Z: z,
            Alive: false,
            ..Default::default()
        }
        .encode()?;
        self.broadcast_space_except(&life);
        frames.push(life);
        if !self.in_battleground() {
            frames.push(self.death_window().encode()?);
        }
        Ok(frames)
    }
}
