// SPDX-License-Identifier: AGPL-3.0-only

//! Fights between NPCs. Guards and quest companions are villagers placed with
//! `isAggressiveMonster`: they attack hostile NPCs inside their
//! view radius, and a monster they strike fights back. Players keep precedence: a monster a
//! player engages turns to that player.

use std::collections::HashMap;
use tokio::time::Instant;

use tera_protocol::{packets::*, wire::Packet};

use super::{NpcRegistry, SpawnedNpc, WorldSpace, dist_sq_2d, events::Layer};
use crate::game::target_count::Crowd;
use crate::online::Online;

/// Which NPCs of a space have to do with each other. Whoever is back for a quest and those it has
/// brought neither strike nor help nor notice the NPCs of the dungeon, and the other way round:
/// that fight leaves the dungeon as it is (an emulator choice). The same holds for the scene of a
/// Guardian Legion mission and the map around it. What a player summons fights with
/// everybody.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Side {
    layer: Layer,
    of_player: bool,
}

impl Side {
    pub(super) fn meets(self, other: Self) -> bool {
        self.layer.space == other.layer.space
            && (self.of_player || other.of_player || self.layer == other.layer)
    }
}

#[cfg(test)]
impl From<WorldSpace> for Side {
    fn from(space: WorldSpace) -> Self {
        Self {
            layer: space.into(),
            of_player: false,
        }
    }
}

#[cfg(test)]
impl Side {
    /// The side of `kind`, who is back for a quest.
    pub(super) fn of_encore(space: WorldSpace, kind: tera_datacenter::QuestNpc) -> Self {
        Self {
            layer: Layer::of_encore(space, Some(kind)),
            of_player: false,
        }
    }
}

/// Where an NPC stood at the start of the tick, for target searches, hit checks and the AI's
/// NPC selectors.
#[derive(Clone)]
pub(super) struct NpcSnapshot {
    pub(super) side: Side,
    pub(super) xyz: [f32; 3],
    /// Its widest hit cylinder.
    pub(super) body: crate::game::hit_area::Body,
    /// Its bodies if nobody can pass through it.
    pub(super) solid: Vec<([f32; 3], f32, f32)>,
    pub(super) hostile: bool,
    pub(super) ally_fighter: bool,
    /// Walking home after a fight: out of reach of new
    /// fights until it arrives.
    pub(super) returning: bool,
    pub(super) key: tera_datacenter::QuestNpc,
    /// HP over maximum HP.
    pub(super) health: f32,
    /// Its running abnormalities.
    pub(super) abnormalities: Vec<u32>,
    /// In any hit reaction.
    pub(super) in_reaction: bool,
    /// In a stagger, which does not throw it down.
    pub(super) staggered: bool,
    pub(super) aggro_target: Option<i32>,
    /// In anger mode (`IsTargetInAnger`).
    pub(super) enraged: bool,
}

/// An NPC attack impact that reached another NPC, applied after the NPC pass.
pub(super) struct PendingNpcHit {
    pub(super) attacker: u64,
    pub(super) target: u64,
    pub(super) skill_id: u64,
    pub(super) categories: Vec<i32>,
    pub(super) damage: i64,
    pub(super) power: f64,
    pub(super) fixed: crate::game::hp_change::FixedChange,
    /// It comes from the target's own side, or the target itself: only `fixed` counts.
    pub(super) own_side: bool,
    pub(super) breaks_immunity: bool,
    /// Its target among those of the strike.
    pub(super) place: Crowd,
    pub(super) stats: crate::damage::Attacker,
    pub(super) type_factors: tera_datacenter::TypeFactors,
    pub(super) from: [f32; 3],
}

/// Damage of an NPC's attack that a struck player throws back (passivity 203), applied after the
/// NPC pass.
pub(super) struct Recoil {
    pub(super) npc: u64,
    pub(super) player: i32,
    pub(super) damage: i64,
}

impl NpcSnapshot {
    pub(super) fn space(&self) -> WorldSpace {
        self.side.layer.space
    }
}

#[derive(Default)]
pub(super) struct NpcIndex {
    all: HashMap<u64, NpcSnapshot>,
    spaces: HashMap<WorldSpace, Vec<u64>>,
}

impl NpcIndex {
    pub(super) fn get(&self, id: &u64) -> Option<&NpcSnapshot> {
        self.all.get(id)
    }

    /// The NPC to change it, but not its space.
    #[cfg(test)]
    pub(super) fn get_mut(&mut self, id: &u64) -> Option<&mut NpcSnapshot> {
        self.all.get_mut(id)
    }

    pub(super) fn within(&self, space: WorldSpace) -> impl Iterator<Item = (u64, &NpcSnapshot)> {
        let ids = self.spaces.get(&space).into_iter().flatten();
        ids.map(|id| (*id, &self.all[id]))
    }

    /// Those that have to do with one of `side`.
    pub(super) fn around(&self, side: Side) -> impl Iterator<Item = (u64, &NpcSnapshot)> {
        let there = self.within(side.layer.space);
        there.filter(move |(_, npc)| side.meets(npc.side))
    }
}

impl FromIterator<(u64, NpcSnapshot)> for NpcIndex {
    fn from_iter<T: IntoIterator<Item = (u64, NpcSnapshot)>>(npcs: T) -> Self {
        let mut index = Self::default();
        for (id, npc) in npcs {
            index.spaces.entry(npc.space()).or_default().push(id);
            index.all.insert(id, npc);
        }
        index
    }
}

impl SpawnedNpc {
    pub(super) fn side(&self) -> Side {
        Side {
            layer: self.layer(),
            of_player: self.player_owner.is_some(),
        }
    }

    /// A villager that fights: placed aggressive, with a view radius and an authored AI.
    pub(super) fn is_ally_fighter(&self) -> bool {
        let behavior = &self.template.behavior;
        self.template.is_villager
            && behavior.aggressive
            && behavior.aggro_radius > 0.0
            && behavior.combat_ai.is_some()
            && !self.attack_skills.is_empty()
    }

    /// The squared distance from its spawn an NPC may stray while fighting.
    pub(super) fn leash_sq(&self) -> f32 {
        self.template.behavior.leash_range.max(300.0).powi(2)
    }

    /// The nearest living hostile NPC inside the ally's view radius. The ally only
    /// takes targets inside its leash around where it stands; otherwise it would chase past the
    /// leash, walk back, see the same monster and start over.
    pub(super) fn find_npc_target(&self, index: &NpcIndex) -> Option<u64> {
        let radius = self.template.behavior.aggro_radius;
        let leash_sq = self.leash_sq();
        index
            .around(self.side())
            .filter(|(_, other)| other.hostile && !other.returning)
            .filter(|(_, other)| super::dist_sq_2d(self.xyz, other.xyz) <= leash_sq)
            .map(|(id, other)| (id, dist_sq_2d(self.xyz, other.xyz)))
            .filter(|&(_, d2)| d2 <= radius * radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }
}

impl NpcRegistry {
    /// Living NPCs of the spaces players are in.
    pub(super) fn snapshot(&self, occupied: impl Fn(WorldSpace) -> bool) -> NpcIndex {
        let now = tokio::time::Instant::now();
        self.npcs
            .awake()
            .filter(|npc| npc.alive && occupied(npc.space))
            .map(|npc| {
                (
                    npc.game_id,
                    NpcSnapshot {
                        side: npc.side(),
                        xyz: npc.xyz,
                        body: npc.body(),
                        solid: npc.solid_bodies().collect(),
                        hostile: !npc.template.is_villager && npc.can_be_attacked(),
                        ally_fighter: npc.is_ally_fighter(),
                        returning: npc.returning,
                        key: npc.template.key,
                        health: npc.health_ratio(),
                        abnormalities: npc
                            .abnormalities
                            .iter()
                            .filter(|&&(_, until)| until > now)
                            .map(|&(id, _)| id)
                            .collect(),
                        in_reaction: npc.in_reaction(now),
                        staggered: npc.is_staggered(now),
                        aggro_target: npc.aggro_target,
                        enraged: npc.is_enraged(now),
                    },
                )
            })
            .collect()
    }

    /// Applies the NPC-on-NPC impacts of this tick.
    pub(super) fn apply_npc_hits(&mut self, online: &Online, now: Instant) {
        for hit in std::mem::take(&mut self.npc_hits) {
            self.apply_npc_hit(online, hit, now);
        }
        for recoil in std::mem::take(&mut self.recoils) {
            self.apply_recoil(online, &recoil, now);
        }
    }

    /// Takes reflected damage from the NPC, which may die of it. It is no hit: no shield, no
    /// change of damage taken and no passivity counts, and nothing reflects it again. An
    /// immunity against damage keeps it away.
    fn apply_recoil(&mut self, online: &Online, recoil: &Recoil, now: Instant) {
        let catalog = self.catalog.clone();
        let Some(npc) = self.npcs.get_mut(&recoil.npc).filter(|npc| npc.alive) else {
            return;
        };
        let immune = catalog
            .as_deref()
            .is_some_and(|catalog| npc.immunity(now, catalog).blocks_hit_damage());
        let applied = recoil.damage.min(npc.hp);
        if immune || applied <= 0 {
            return;
        }
        npc.hp -= applied;
        npc.last_player_attacker = Some(recoil.player);
        npc.tally.strike_indirectly(recoil.player, applied);
        if let Ok(frame) = (S_CREATURE_CHANGE_HP {
            CurHp: npc.hp,
            MaxHp: npc.max_hp,
            Diff: -applied,
            Target: recoil.npc,
            Source: crate::online::game_id(recoil.player),
            ..Default::default()
        })
        .encode()
        {
            npc.broadcast(online, &frame);
        }
        if npc.hp > 0 {
            if let Some(catalog) = catalog.as_deref() {
                npc.suffer(applied, now, catalog);
            }
            self.check_hp_triggers(recoil.npc);
        } else {
            self.kill_npc(online, recoil.npc, Some(recoil.player), now);
        }
    }

    fn apply_npc_hit(&mut self, online: &Online, hit: PendingNpcHit, now: Instant) {
        let Some(attacker) = self.npcs.get(&hit.attacker) else {
            return;
        };
        let summoner = attacker.player_owner.as_ref().map(|owner| owner.char_id);
        let (space, attacker_template, attacker_ally) = (
            attacker.space,
            attacker.template.key.skill_lender().template_id,
            attacker.template.is_villager,
        );
        let defender = (hit.power > 0.0)
            .then(|| self.defender(space, hit.target, hit.from))
            .flatten();
        self.next_hit_id = self.next_hit_id.wrapping_add(1).max(1);
        let hit_id = self.next_hit_id;
        let catalog = self.catalog.clone();
        let (own_effects, attacker_size) = (
            catalog
                .as_deref()
                .map_or_else(Vec::new, |catalog| attacker.skill_effects(now, catalog)),
            attacker.template.size,
        );
        let stats = catalog.as_deref().map_or(hit.stats, |catalog| {
            hit.stats.with_stats(&attacker.stat_sheet(now, catalog))
        });
        let Some(target) = self
            .npcs
            .get_mut(&hit.target)
            .filter(|target| target.alive && target.space == space)
        else {
            return;
        };
        let target_size = target.template.size;
        let immunity = catalog
            .as_deref()
            .filter(|_| !hit.breaks_immunity)
            .map_or_else(Default::default, |catalog| target.immunity(now, catalog));
        if immunity.ignores_attacks() && !hit.own_side {
            return;
        }
        let seen_from = |other| crate::skill_effects::Contact {
            categories: &hit.categories,
            other: Some(other),
        };
        let seed = (u64::from(hit_id) << 32) ^ hit.attacker ^ hit.skill_id;
        let amount = match defender {
            Some((defender, direction)) => {
                let roll = crate::damage::Hit {
                    power: hit.power,
                    physical_factor: f64::from(hit.type_factors.physical),
                    magical_factor: f64::from(hit.type_factors.magical),
                    damage_type: hit.type_factors.damage_type,
                    ignore_defence_rate: 0.0,
                    critical_rate: 1.0,
                    critical_passives: crate::skill_effects::critical_chance(
                        &own_effects,
                        seen_from(target_size),
                    ),
                    direction,
                };
                let amount = crate::damage::resolve(
                    &stats,
                    &defender,
                    &roll,
                    &mut crate::damage::SplitMix(seed),
                )
                .amount;
                let dealt = crate::skill_effects::damage_dealt(
                    &own_effects,
                    seen_from(target_size),
                    &mut crate::damage::SplitMix(seed.rotate_left(17)),
                );
                let contact = seen_from(target_size);
                let share = hit
                    .place
                    .share(Default::default(), 0.0, &own_effects, contact);
                crate::stats::scaled(amount, dealt * share)
            }
            None => hit.damage,
        };
        let taken = catalog.as_deref().map_or(1.0, |catalog| {
            crate::skill_effects::damage_taken(
                &target.skill_effects(now, catalog),
                seen_from(attacker_size),
            )
        });
        // Guards and companions are not meant to fall: their HP stops at 1.
        // A player's summon falls like any fighter.
        let floor = i64::from(target.template.is_villager && target.player_owner.is_none());
        let fixed = hit.fixed.amount(target.max_hp);
        let struck = if hit.own_side {
            0
        } else {
            crate::stats::scaled(amount.max(1), taken)
        };
        if fixed > 0 {
            let received = catalog.as_deref().map_or(1.0, |catalog| {
                crate::skill_effects::healing_received(
                    &target.skill_effects(now, catalog),
                    crate::skill_effects::Contact::HEALING,
                )
            });
            target.heal_by_skill(online, &hit, (hit_id, attacker_template), fixed, received);
        }
        if struck == 0 && fixed >= 0 {
            return;
        }
        let left = target.absorb(struck.saturating_add((-fixed).max(0)));
        let applied = if immunity.blocks_hit_damage() {
            0
        } else {
            left.min((target.hp - floor).max(0))
        };
        target.hp -= applied;
        // What a summon takes counts for its player.
        match summoner {
            _ if applied <= 0 || hit.attacker == hit.target => {}
            Some(player) => target.tally.strike_indirectly(player, applied),
            None => target.tally.struck_by_npc(applied),
        }
        if target.hp > 0
            && let Some(catalog) = catalog.as_deref()
        {
            target.struck(&hit.categories, applied, now, catalog);
        }
        if let Ok(frame) = (S_EACH_SKILL_RESULT {
            Source: hit.attacker,
            Target: hit.target,
            TemplateId: attacker_template,
            SkillId: hit.skill_id,
            OriginSkill: hit.skill_id,
            Id: hit_id,
            Value: applied,
            Type: 1,
            DamageType: 1,
            ..Default::default()
        })
        .encode()
        {
            target.broadcast(online, &frame);
        }
        if let Ok(frame) = (S_CREATURE_CHANGE_HP {
            CurHp: target.hp,
            MaxHp: target.max_hp,
            Diff: -applied,
            Target: hit.target,
            Source: hit.attacker,
            ..Default::default()
        })
        .encode()
        {
            target.broadcast(online, &frame);
        }
        // A monster an ally strikes fights back unless a player holds its attention.
        // Non-fighter villagers (teleportals, quest NPCs, merchants) never retaliate or enter
        // combat, because they have no authored combat skills or animations.
        if attacker_ally != target.template.is_villager
            && (!target.template.is_villager || target.is_ally_fighter())
            && target.aggro_target.is_none()
            && target.npc_target.is_none()
            && !target.returning
        {
            target.npc_target = Some(hit.attacker);
            target.set_state(online, super::NpcStatus::Combat, hit.attacker);
        }
        if target.hp > 0 {
            if applied > 0 {
                self.check_hp_triggers(hit.target);
            }
            return;
        }
        let fought = target.last_player_attacker;
        for npc in self.npcs.within_mut(space) {
            if npc.npc_target == Some(hit.target) {
                npc.npc_target = None;
            }
        }
        self.finish_npc(online, hit.target, [fought, None], now);
    }
}

impl SpawnedNpc {
    /// Gains the fixed `amount` a skill of its own side gives, times `received`, and shows it.
    fn heal_by_skill(
        &mut self,
        online: &Online,
        hit: &PendingNpcHit,
        (hit_id, attacker_template): (u32, u32),
        amount: i64,
        received: f64,
    ) {
        let gain = (amount as f64 * received) as i64;
        let healed = self.hp.saturating_add(gain).min(self.max_hp) - self.hp;
        self.hp += healed;
        let result = S_EACH_SKILL_RESULT {
            Source: hit.attacker,
            Target: hit.target,
            TemplateId: attacker_template,
            SkillId: hit.skill_id,
            OriginSkill: hit.skill_id,
            Id: hit_id,
            Value: gain,
            Type: super::combat::HEALED,
            ..Default::default()
        };
        let change = S_CREATURE_CHANGE_HP {
            CurHp: self.hp,
            MaxHp: self.max_hp,
            Diff: healed,
            Target: hit.target,
            Source: hit.attacker,
            ..Default::default()
        };
        for frame in [result.encode(), change.encode()].into_iter().flatten() {
            self.broadcast(online, &frame);
        }
    }

    /// One combat step against a player (`target.0`) or an NPC (`target.1`): the rule against
    /// runners, a scripted move, the flee rule, an attack or the approach.
    pub(super) fn engage(
        &mut self,
        online: &Online,
        world: (&NpcIndex, Option<&tera_datacenter::RuntimeCatalog>),
        now: Instant,
        target: (i32, Option<u64>, [f32; 3]),
        scheduler: Scheduler<'_>,
        fallback_usage: &crate::fallbacks::Usage,
    ) -> bool {
        if self.is_thing() {
            return false;
        }
        self.combat_ai.started.get_or_insert(now);
        if target.1.is_none() {
            self.heed_a_runner(online, target.0, now);
        }
        let from = self.xyz;
        let gave_up = self.fight_on(online, world, now, target, scheduler, fallback_usage);
        let walks = self.xyz != from || self.combat_ai.is_walking();
        let since = &mut self.combat_ai.patience.walking_since;
        if walks && self.active_attack.is_none() {
            since.get_or_insert(now);
        } else {
            *since = None;
        }
        gave_up
    }

    fn fight_on(
        &mut self,
        online: &Online,
        (npc_index, catalog): (&NpcIndex, Option<&tera_datacenter::RuntimeCatalog>),
        now: Instant,
        (target_id, target_npc, target_xyz): (i32, Option<u64>, [f32; 3]),
        scheduler: Scheduler<'_>,
        fallback_usage: &crate::fallbacks::Usage,
    ) -> bool {
        if let Some(dest) = self.combat_ai.moving {
            if self.step_to(online, dest) {
                self.combat_ai.moving = None;
                self.combat_ai.finish_work();
            }
            return false;
        }
        if let Some(near) = self.combat_ai.following {
            if super::dist_sq_2d(self.xyz, target_xyz) <= near * near {
                self.combat_ai.following = None;
                self.combat_ai.finish_work();
                return false;
            }
            return self.chase(online, target_xyz, near);
        }
        self.check_flee();
        if self.combat_ai.flee_remaining > 0.0 {
            let moved = self.flee(online, target_xyz, self.combat_ai.flee_remaining);
            self.combat_ai.flee_remaining = (self.combat_ai.flee_remaining - moved).max(0.0);
            return false;
        }
        let attack_range = self.combat_attack_range();
        let dist = super::dist_sq_3d(self.xyz, target_xyz).sqrt();
        self.heading = super::heading_toward(self.xyz, target_xyz);
        let ready = dist <= attack_range || self.combat_ai.has_queued();
        // Who shoots begins nothing before it sees its target, and goes on to it until then.
        self.combat_ai.blind = ready && self.shoots() && {
            let target = super::combat::player_body(target_xyz);
            let zone = self.space.zone_id();
            !crate::game::hit_area::in_sight(zone, &Default::default(), self.xyz, target)
        };
        if self.combat_ai.blind {
            return self.chase(online, target_xyz, 0.0);
        }
        let ai = self.template.behavior.combat_ai.as_ref();
        let chooses = ai.is_some_and(|ai| !ai.attacks.is_empty());
        let held_position = (ready || chooses)
            && self.start_attack(
                (online, npc_index, catalog),
                now,
                (target_id, target_npc, target_xyz),
                (dist, attack_range),
                scheduler,
                fallback_usage,
            );
        if held_position {
            self.path_failures = 0;
        }
        let ground = super::dist_sq_2d(self.xyz, target_xyz).sqrt();
        if !held_position && self.steps_back(online, target_xyz, ground) {
            return false;
        }
        let usual = self.approach(held_position, dist, now);
        let reach = (self.combat_ai.approach).map_or(usual, |approach| approach.reach);
        let mut approach = reach * STEP_INTO_REACH;
        let last = self.chased.replace(target_xyz);
        if last.is_some_and(|last| super::dist_sq_2d(last, target_xyz) > 1.0) {
            approach = approach.min((reach - RUNS_ON).max(reach * NEAREST));
        }
        // The walk to a chosen skill is measured on the ground, as its reach is.
        let dist = if self.combat_ai.approach.is_some() {
            ground
        } else {
            dist
        };
        !held_position && dist > approach && self.chase(online, target_xyz, approach)
    }
}

/// The number of the next action, and the queue of the hits to come.
type Scheduler<'a> = (
    &'a mut u32,
    &'a mut Option<std::collections::BinaryHeap<std::cmp::Reverse<super::ImpactDeadline>>>,
);

/// A monster that chases its target goes this share of its reach near, so that a player who runs
/// is still in reach when the attack begins. An emulator choice.
const STEP_INTO_REACH: f32 = 0.8;
/// Who runs gets about this far until it can strike, more than a small monster has to spare: it
/// goes so much nearer, but not nearer than this share of its reach. Emulator choices.
const RUNS_ON: f32 = 30.0;
const NEAREST: f32 = 0.2;

/// The work channel is replaced on each map load. A weak handle identifies
/// the exact presence without keeping an old mailbox alive.
#[derive(Clone)]
pub(super) struct DialogPartner {
    last_event: Instant,
    conversation: std::sync::Weak<()>,
    presence: tokio::sync::mpsc::WeakSender<crate::online::WorkEvent>,
}

/// A conversation partner who stopped reporting is dropped after this long, so a lost
/// connection cannot freeze an NPC.
const DIALOG_PARTNER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

impl SpawnedNpc {
    /// Whether a player still talks with this NPC; forgets partners who left or went silent.
    pub(super) fn in_conversation(&mut self, online: &Online, now: Instant) -> bool {
        if self.dialog_partners.is_empty() {
            return false;
        }
        self.dialog_partners.retain(|id, partner| {
            let Some(player) = online.players.get(id) else {
                return false;
            };
            partner.conversation.strong_count() > 0
                && now.duration_since(partner.last_event) < DIALOG_PARTNER_TIMEOUT
                && partner
                    .presence
                    .upgrade()
                    .is_some_and(|sender| sender.same_channel(&player.work_mailbox))
        });
        if self.dialog_partners.is_empty() {
            self.end_conversation(online);
            return false;
        }
        true
    }

    fn end_conversation(&self, online: &Online) {
        if let Ok(frame) = (S_SOCIAL_CANCEL {
            Target: self.game_id,
        })
        .encode()
        {
            self.broadcast(online, &frame);
        }
    }
}

impl NpcRegistry {
    /// A player opened (types 0 and 1) or closed (type 2) a conversation with `npc`.
    /// Active movement is stopped first (`MoveType = 7`), the
    /// partner set is updated, `S_SOCIAL_CANCEL` is broadcast before `S_DIALOG_EVENT` when the
    /// last partner leaves, and nearby players receive `S_DIALOG_EVENT` with `TextId` and `Page`.
    pub fn dialog_event(
        &mut self,
        online: &Online,
        npc: u64,
        player: i32,
        (kind, text_id, page): (i32, i32, i32),
        conversation: std::sync::Weak<()>,
        now: Instant,
    ) {
        // Opening a conversation starts the NPC's `talkNpc` groups.
        if kind == 0
            && let Some((space, key)) = self
                .npcs
                .get(&npc)
                .filter(|npc| npc.alive)
                .map(|npc| (npc.space, npc.template.key))
        {
            self.queue_matching(space, |trigger| {
                matches!(trigger, tera_datacenter::DungeonEventTrigger::TalkNpc(talk)
                    if talk.key() == key)
            });
        }
        let Some(npc) = self.npcs.get_mut(&npc).filter(|npc| npc.alive) else {
            return;
        };
        // A late close must not interrupt a patrol that already resumed.
        if kind == 2 && npc.dialog_partners.remove(&player).is_none() {
            return;
        }
        npc.stop_moving(online);
        if kind != 2 {
            let Some(presence) = online.players.get(&player) else {
                return;
            };
            npc.dialog_partners.insert(
                player,
                DialogPartner {
                    last_event: now,
                    conversation,
                    presence: presence.work_mailbox.downgrade(),
                },
            );
        }
        if kind == 2 && npc.dialog_partners.is_empty() {
            npc.end_conversation(online);
        }
        if let Ok(frame) = (S_DIALOG_EVENT {
            Npc: npc.game_id,
            User: crate::online::game_id(player),
            Type: kind,
            TextId: text_id,
            Page: page,
        })
        .encode()
        {
            npc.broadcast(online, &frame);
        }
    }
}

#[cfg(test)]
mod tests;
