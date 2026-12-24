// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{
    abnormality_rules::{self as rules, Admission, EndReason, MAX_CHAIN},
    game::immunity::Immunity,
    skill_effects::{Contact, RunningEffect},
    stat_sheet::linked_stats,
};
use tera_assets::{CancelCondition, abnormality_rule};

/// Who puts an abnormality on an NPC, when, and by which catalog.
#[derive(Clone, Copy)]
pub(in crate::game::npcs) struct Applied<'a> {
    pub catalog: &'a RuntimeCatalog,
    pub now: Instant,
    /// Game ID of the creature that applies it.
    pub source: u64,
    /// The stats of that creature, which linked stats are a share of.
    pub caster: Option<&'a StatSheet>,
    /// Multiplier its passivities put on stat changes and HP over time (162). What the
    /// abnormality brings along keeps its own values.
    pub strength: f64,
}

/// Resistance an NPC has grown against one kind of abnormality.
#[derive(Clone, Copy, Debug)]
pub(in crate::game::npcs) struct Repeat {
    kind: i32,
    value: f64,
    until: Instant,
}

/// Attack speed of every NPC; no template has one of its own.
const NPC_ATTACK_SPEED: f64 = 100.0;

/// Kinds an NPC remembers at once; no resistance grows against further ones.
const REMEMBERED_KINDS: usize = 8;

impl SpawnedNpc {
    /// Resistance grown against abnormalities of `kind`.
    pub(in crate::game::npcs) fn repeat_resistance(&self, kind: i32, now: Instant) -> f64 {
        self.repeats
            .iter()
            .find(|repeat| repeat.kind == kind && repeat.until > now)
            .map_or(0.0, |repeat| repeat.value)
    }

    /// An abnormality of `kind` begins: the next one lands less easily. Refreshes do not count.
    /// Kinds without a resistance, those of buffs among them, take no place in its memory.
    fn grow_resistance(&mut self, kind: i32, now: Instant) {
        if kind == 0 {
            return;
        }
        let key = self.template.key;
        let (first, step) =
            tera_assets::repeat_resistance(key.hunting_zone_id, key.template_id, kind);
        if (first, step) == (0.0, 0.0) {
            return;
        }
        let forget =
            tera_assets::npc_reaction_stats(key.hunting_zone_id, key.template_id).forget_ms;
        // The time is checked once a second.
        let until = now + Duration::from_millis(u64::from(forget.max(1_000)));
        self.repeats.retain(|repeat| repeat.until > now);
        if let Some(known) = self.repeats.iter_mut().find(|repeat| repeat.kind == kind) {
            known.value += step;
            known.until = until;
        } else if self.repeats.len() < REMEMBERED_KINDS {
            self.repeats.push(Repeat {
                kind,
                value: first,
                until,
            });
        }
    }

    pub(in crate::game::npcs) fn running(&self, now: Instant) -> impl Iterator<Item = u32> + '_ {
        self.abnormalities
            .iter()
            .filter(move |&&(_, until)| until > now)
            .map(|&(id, _)| id)
    }

    /// What the running abnormalities protect the NPC from.
    pub(in crate::game::npcs) fn immunity(
        &self,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) -> Immunity {
        Immunity::of(catalog, self.running(now))
    }

    /// What the running abnormalities do to the NPC's hits and to those it takes.
    pub(in crate::game::npcs) fn skill_effects(
        &self,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) -> Vec<RunningEffect> {
        self.running(now)
            .flat_map(|id| crate::skill_effects::running(catalog, id, self.abnormality_stacks(id)))
            .collect()
    }

    /// What the abnormalities running at `now` allow.
    pub(in crate::game::npcs) fn current_effects(
        &self,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) -> NpcEffects {
        let sheet = self.stat_sheet(now, catalog);
        NpcEffects {
            stunned: self
                .running(now)
                .any(|id| catalog.abnormality_has_effect(id, AbnormalityEffectType::Stun)),
            held: self
                .running(now)
                .any(|id| catalog.abnormality_takes_control(id)),
            frightened: self
                .running(now)
                .any(|id| crate::game::landing::frightens(catalog, id)),
            silenced: self
                .running(now)
                .any(|id| catalog.abnormality_blocks_skill(id, &[])),
            skill_move_rate: sheet.skill_move_rate() as f32,
            run_speed: Some(sheet.get(Stat::RunSpeed) as i16),
            attack_speed: (sheet.get(Stat::AttackSpeed) / NPC_ATTACK_SPEED).clamp(0.2, 10.0) as f32,
            paces_every_skill: self.running(now).any(|id| {
                catalog.abnormality_has_effect(id, AbnormalityEffectType::AttackSpeedCut)
            }),
        }
    }

    /// Stats after the running abnormalities.
    pub(in crate::game::npcs) fn stat_sheet(
        &self,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) -> StatSheet {
        let mut sheet = StatSheet::default();
        let key = self.template.key;
        let own = tera_assets::npc_reaction_stats(key.hunting_zone_id, key.template_id);
        for (stat, value) in [
            Stat::WeakeningResist,
            Stat::PeriodicResist,
            Stat::StunResist,
        ]
        .into_iter()
        .zip(own.abnormality_resistance)
        {
            sheet.set(stat, value);
        }
        sheet.set(Stat::Impact, own.strength);
        sheet.set(Stat::Balance, own.resistance);
        let critical = tera_assets::npc_critical(key.hunting_zone_id, key.template_id);
        for (stat, value) in [
            (Stat::Power, f64::from(self.template.attack)),
            (Stat::Endurance, f64::from(self.template.defence)),
            (Stat::CritFactor, critical.critical_factor),
            (Stat::CritResist, critical.critical_resist),
            (Stat::CritPower, critical.critical_power),
            (Stat::AttackSpeed, NPC_ATTACK_SPEED),
            (Stat::RunSpeed, f64::from(self.own_run_speed(now))),
        ] {
            sheet.set(stat, value);
        }
        let types = tera_assets::npc_type_stats(key.hunting_zone_id, key.template_id);
        for (stat, value) in [
            (Stat::PhysicalAttack, types.physical_attack),
            (Stat::MagicalAttack, types.magical_attack),
            (Stat::PhysicalDefence, types.physical_defence),
            (Stat::MagicalDefence, types.magical_defence),
            (Stat::PhysicalCritPower, types.critical_power),
            (Stat::MagicalCritPower, types.critical_power),
        ] {
            sheet.set(stat, value);
        }
        let own = sheet;
        let effects: Vec<_> = self
            .running(now)
            .flat_map(|id| {
                let stacks = self.abnormality_stacks(id);
                let strength = self.strength_of(id);
                let effects = catalog.abnormality_stat_effects(id);
                effects
                    .iter()
                    .map(move |effect| (effect.strengthened(strength), stacks))
            })
            .collect();
        sheet.apply(
            &own,
            effects.iter().map(|(effect, stacks)| (effect, *stacks)),
        );
        let running: Vec<_> = self.running(now).collect();
        sheet.apply_links(
            self.stat_links
                .iter()
                .filter(|(id, _)| running.contains(id))
                .map(|(id, link)| (link, self.abnormality_stacks(id))),
        );
        // The least a changed stat becomes, and whether it is counted in whole points.
        for (stat, least, whole) in [
            (Stat::Power, 1.0, true),
            (Stat::Endurance, 1.0, true),
            (Stat::CritFactor, 0.0, false),
            (Stat::CritResist, 0.001, false),
            (Stat::CritPower, 0.0, false),
            (Stat::Impact, 0.0, false),
            (Stat::Balance, 0.001, false),
            (Stat::AttackSpeed, 1.0, true),
            (Stat::RunSpeed, 0.0, true),
        ] {
            let value = sheet.get(stat);
            if value != own.get(stat) {
                let value = if whole { value.trunc() } else { value };
                sheet.set(stat, value.max(least));
            }
        }
        sheet
    }

    fn strength_of(&self, id: u32) -> f64 {
        self.abnormality_strength.get(&id).copied().unwrap_or(1.0)
    }

    pub(in crate::game::npcs) fn abnormality_stacks(&self, id: u32) -> u32 {
        self.abnormality_levels.get(&id).copied().unwrap_or(1)
    }

    /// Puts abnormality `id` on the NPC or refreshes it, unless the rules of its kind refuse it;
    /// returns the frames the viewers need.
    pub(in crate::game::npcs) fn apply_abnormality(
        &mut self,
        id: u32,
        duration_ms: u64,
        by: Applied<'_>,
    ) -> Vec<Vec<u8>> {
        let mut frames = std::mem::take(&mut self.abnormality_frames);
        self.start_abnormality(id, duration_ms, by, 0, &mut frames);
        self.start_follow_ups(by, &mut frames);
        frames
    }

    /// Takes abnormality `id` off the NPC.
    pub(in crate::game::npcs) fn remove_abnormality(
        &mut self,
        id: u32,
        by: Applied<'_>,
    ) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        self.finish_abnormality(id, EndReason::Removed, by.catalog, &mut frames);
        self.start_follow_ups(by, &mut frames);
        frames
    }

    /// Ends the abnormalities a skill takes off, or one stack of them.
    pub(in crate::game::npcs) fn take_off(
        &mut self,
        removal: tera_assets::Removal,
        by: Applied<'_>,
    ) -> Vec<Vec<u8>> {
        let held = self.abnormalities.iter().copied();
        let taken: Vec<_> = held
            .filter(|&(id, _)| by.catalog.abnormality_removed(id, removal))
            .collect();
        let mut frames = Vec::new();
        for (id, until) in taken {
            let stacks = self.abnormality_stacks(id);
            if matches!(removal, tera_assets::Removal::Stack(_)) && stacks > 1 {
                self.abnormality_levels.insert(id, stacks - 1);
                frames.extend(self.abnormality_refresh(id, until, by.now));
            } else {
                self.finish_abnormality(id, EndReason::Removed, by.catalog, &mut frames);
            }
        }
        self.start_follow_ups(by, &mut frames);
        frames
    }

    fn start_abnormality(
        &mut self,
        id: u32,
        duration_ms: u64,
        by: Applied<'_>,
        depth: usize,
        frames: &mut Vec<Vec<u8>>,
    ) {
        if duration_ms == 0 || depth >= MAX_CHAIN {
            return;
        }
        let Applied { catalog, now, .. } = by;
        let rule = abnormality_rule(id);
        let deadline = now + Duration::from_millis(duration_ms);
        let running: Vec<u32> = self.abnormalities.iter().map(|&(id, _)| id).collect();
        let holder = (self.template.level, self.state == NpcStatus::Combat);
        let replaces = match rules::admit(catalog, &running, id, holder) {
            Admission::Refused => return,
            Admission::Refresh => {
                // What it carried home counts as new when it is given again.
                self.left_behind.retain(|&left| left != id);
                return self.refresh_abnormality(id, deadline, by, depth, frames);
            }
            Admission::Begin { replaces } => replaces,
        };
        if let Some(old) =
            replaces.or_else(|| rules::crowded_out(catalog, self.abnormalities.iter().copied()))
        {
            self.finish_abnormality(old, EndReason::Removed, catalog, frames);
        }
        self.abnormalities.push((id, deadline));
        self.grow_resistance(catalog.abnormality_stats(id).kind, now);
        self.abnormality_levels.insert(id, rule.start_stacks);
        if rule.counts_damage() {
            self.abnormality_damage.insert(id, 0);
        }
        self.note_caster(id, by);
        self.fill_shield(id, catalog);
        if let Some(length) = catalog.abnormality_effect_value(id, AbnormalityEffectType::Fear) {
            self.fear
                .get_or_insert_with(|| super::super::fear::Fear::new(by.source, length));
        }
        // An emulator choice: a monster that stuns itself finishes the skill that does it.
        self.cut_short |= by.source != self.game_id
            && (catalog.abnormality_takes_control(id)
                || crate::game::landing::frightens(catalog, id));
        for (index, tick) in catalog.abnormality_ticks(id).iter().enumerate() {
            if tick.resource == tera_datacenter::TickResource::Hp {
                let first = tick.first_after(Duration::from_millis(duration_ms));
                self.abnormality_ticks.insert((id, index), now + first);
            }
        }
        frames.extend(
            S_ABNORMALITY_BEGIN {
                Target: self.game_id,
                Source: by.source,
                Id: id,
                Duration: duration_ms as i64,
                Stacks: rule.start_stacks as i32,
                ..Default::default()
            }
            .encode(),
        );
        self.start_linked_abnormalities(id, true, by, depth, frames);
    }

    /// Adds a stack up to the maximum and restarts the time. Periodic effects keep their beat.
    fn refresh_abnormality(
        &mut self,
        id: u32,
        deadline: Instant,
        by: Applied<'_>,
        depth: usize,
        frames: &mut Vec<Vec<u8>>,
    ) {
        let rule = abnormality_rule(id);
        let before = self.abnormality_stacks(id);
        self.abnormality_levels
            .insert(id, before.max((before + 1).min(rule.max_stacks)));
        self.note_caster(id, by);
        self.fill_shield(id, by.catalog);
        self.start_linked_abnormalities(id, false, by, depth, frames);
        // A stack trigger may have used it up.
        let Some(entry) = self
            .abnormalities
            .iter_mut()
            .find(|(running, _)| *running == id)
        else {
            return;
        };
        if !rule.maintain_time {
            entry.1 = deadline;
        }
        let until = entry.1;
        frames.extend(self.abnormality_refresh(id, until, by.now));
    }

    /// Starts or renews the companions of `id` (effect 264) and what its stack count triggers
    /// (effect 248).
    fn start_linked_abnormalities(
        &mut self,
        id: u32,
        begins: bool,
        by: Applied<'_>,
        depth: usize,
        frames: &mut Vec<Vec<u8>>,
    ) {
        let by = Applied {
            strength: 1.0,
            ..by
        };
        // The next tick does it, which also sees to a death.
        if let Some(change) = by.catalog.abnormality_hp_at_once(id) {
            let caster = self.abnormality_casters.get(&id).copied();
            self.hp_changes
                .push((change, self.abnormality_stacks(id), caster));
        }
        for companion in by.catalog.abnormality_companions(id) {
            if let Some(duration) = by.catalog.abnormality_duration(companion.abnormality_id) {
                self.start_abnormality(companion.abnormality_id, duration, by, depth + 1, frames);
            }
        }
        let stacks = self.abnormality_stacks(id);
        for trigger in by.catalog.abnormality_stack_triggers(id) {
            if trigger.threshold != stacks {
                continue;
            }
            if let Some(duration) = by.catalog.abnormality_duration(trigger.abnormality_id) {
                self.start_abnormality(trigger.abnormality_id, duration, by, depth + 1, frames);
            }
            let left = trigger.stacks_left(stacks, begins);
            if left == stacks {
                continue;
            }
            if abnormality_rule(id).clear_stack {
                if let Some(level) = self.abnormality_levels.get_mut(&id) {
                    *level = left;
                }
            } else {
                self.finish_abnormality(id, EndReason::Removed, by.catalog, frames);
            }
        }
    }

    /// Starts what ended abnormalities leave behind (effect 223).
    fn start_follow_ups(&mut self, by: Applied<'_>, frames: &mut Vec<Vec<u8>>) {
        let by = Applied {
            strength: 1.0,
            ..by
        };
        for _ in 0..MAX_CHAIN {
            let follow_ups = std::mem::take(&mut self.abnormality_follow_ups);
            if follow_ups.is_empty() {
                return;
            }
            for follow_up in follow_ups {
                let id = follow_up.abnormality_id;
                if (follow_up.always || self.hp > 0)
                    && let Some(duration) = by.catalog.abnormality_duration(id)
                {
                    self.start_abnormality(id, duration, by, 0, frames);
                }
            }
        }
        self.abnormality_follow_ups.clear();
    }

    /// Notes what abnormality `id` draws from the stats of its caster, and how strong the
    /// passivities of that one make it.
    fn note_caster(&mut self, id: u32, by: Applied<'_>) {
        let links = by.caster.map_or_else(Vec::new, |&caster| {
            linked_stats(by.catalog.abnormality_stat_effects(id), || caster)
        });
        self.stat_links.set(id, links);
        if by.strength == 1.0 {
            self.abnormality_strength.remove(&id);
        } else {
            self.abnormality_strength.insert(id, by.strength);
        }
        self.abnormality_casters.insert(id, by.source);
        // Who lets it bleed takes HP from it too.
        let mut ticks = by.catalog.abnormality_ticks(id).iter();
        if let Some(player) = crate::online::character_id(by.source)
            && ticks.any(|tick| tick.amount(self.max_hp, 1) < 0)
        {
            self.tally.hitters.insert(player);
        }
    }

    /// What the abnormalities of its summon `source` take counts for `player`.
    pub(in crate::game::npcs) fn owe_to(&mut self, source: u64, player: i32) {
        let casters = self.abnormality_casters.values_mut();
        for caster in casters.filter(|caster| **caster == source) {
            *caster = crate::online::game_id(player);
        }
    }

    /// An abnormality of `caster` has taken `lost` HP. What the NPC does to itself is nobody's.
    fn note_loss(&mut self, caster: Option<u64>, lost: i64) {
        let Some(caster) = caster.filter(|&caster| lost > 0 && caster != self.game_id) else {
            return;
        };
        match crate::online::character_id(caster) {
            Some(player) => self.tally.strike_indirectly(player, lost),
            None => self.tally.struck_by_npc(lost),
        }
    }

    /// A shield abnormality fills the NPC's one pool, whatever was left in it.
    fn fill_shield(&mut self, id: u32, catalog: &RuntimeCatalog) {
        let shield = catalog.abnormality_stats(id).shield;
        if shield > 0 {
            self.shield.pool = shield;
            self.shield.giver = id;
            self.shield.broken = false;
        }
    }

    /// Takes `damage` from the shield first; returns what is left. The next tick tells the
    /// viewers and ends the abnormality of a shield that is used up.
    pub(in crate::game::npcs) fn absorb(&mut self, damage: i64) -> i64 {
        let (absorbed, broken) = rules::absorb(&mut self.shield.pool, damage);
        self.shield.absorbed += absorbed;
        self.shield.broken |= broken;
        damage - absorbed
    }

    fn abnormality_refresh(&self, id: u32, until: Instant, now: Instant) -> Option<Vec<u8>> {
        S_ABNORMALITY_REFRESH {
            Target: self.game_id,
            Id: id,
            Duration: until.saturating_duration_since(now).as_millis() as i64,
            Stacks: self.abnormality_stacks(id) as i32,
        }
        .encode()
        .ok()
    }

    /// What it carries, for a player who comes into sight.
    pub(in crate::game::npcs) fn carried(
        &self,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) -> Vec<S_ABNORMALITY_BEGIN> {
        let running = self.abnormalities.iter().filter(|&&(_, until)| until > now);
        running
            .map(|&(id, until)| {
                let left = until.duration_since(now).as_millis() as i64;
                let endless = i64::from(i32::MAX);
                let whole = catalog.abnormality_duration(id).unwrap_or(0) as i64;
                S_ABNORMALITY_BEGIN {
                    Target: self.game_id,
                    Source: self.game_id,
                    Id: id,
                    Duration: if whole >= endless { endless } else { left },
                    Stacks: self.abnormality_stacks(id) as i32,
                    ..Default::default()
                }
            })
            .collect()
    }

    /// Counts `damage` the NPC took and ends the abnormalities that last until a certain amount,
    /// with all their stacks. A refresh does not start the count anew.
    pub(in crate::game::npcs) fn suffer(
        &mut self,
        damage: i64,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) {
        if damage <= 0 || self.abnormality_damage.is_empty() {
            return;
        }
        let max_hp = self.max_hp;
        let mut ended: Vec<u32> = self
            .abnormality_damage
            .iter_mut()
            .filter_map(|(&id, taken)| {
                *taken = taken.saturating_add(damage);
                abnormality_rule(id)
                    .ended_by_damage(*taken, max_hp)
                    .then_some(id)
            })
            .collect();
        ended.sort_unstable();
        self.end_in_between(now, catalog, |npc, _, frames| {
            for id in ended {
                npc.finish_abnormality(id, EndReason::Cancelled, catalog, frames);
            }
        });
    }

    /// A skill with `categories` cost the NPC `damage` HP: some abnormalities end with it, sleep
    /// among them, before the skill adds its own.
    pub(in crate::game::npcs) fn struck(
        &mut self,
        categories: &[i32],
        damage: i64,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) {
        if damage > 0 {
            self.end_in_between(now, catalog, |npc, by, frames| {
                npc.cancel_abnormalities(CancelCondition::Struck, categories, by, frames);
            });
            self.suffer(damage, now, catalog);
        }
    }

    /// A reaction of this sort begins, which ends some abnormalities, a knockdown roots among
    /// them. Fear ends with every one.
    pub(in crate::game::npcs) fn reaction_began(
        &mut self,
        sort: i32,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) {
        self.end_in_between(now, catalog, |npc, by, frames| {
            npc.cancel_abnormalities(CancelCondition::Reaction, &[sort], by, frames);
            let held = npc.abnormalities.iter().map(|&(id, _)| id);
            let fears: Vec<u32> = held
                .filter(|&id| crate::game::landing::frightens(catalog, id))
                .collect();
            for id in fears {
                npc.finish_abnormality(id, EndReason::Cancelled, catalog, frames);
            }
        });
    }

    /// Ends the abnormalities that last until a skill with `categories` ends.
    pub(in crate::game::npcs) fn skill_ended(
        &mut self,
        categories: &[i32],
        now: Instant,
        catalog: &RuntimeCatalog,
    ) {
        self.end_in_between(now, catalog, |npc, by, frames| {
            npc.cancel_abnormalities(CancelCondition::SkillEnded, categories, by, frames);
        });
    }

    /// Lets `end` end abnormalities where nobody can be told at once.
    fn end_in_between(
        &mut self,
        now: Instant,
        catalog: &RuntimeCatalog,
        end: impl FnOnce(&mut Self, Applied<'_>, &mut Vec<Vec<u8>>),
    ) {
        let by = Applied {
            catalog,
            now,
            source: self.game_id,
            caster: None,
            strength: 1.0,
        };
        let mut frames = std::mem::take(&mut self.abnormality_frames);
        end(self, by, &mut frames);
        self.start_follow_ups(by, &mut frames);
        self.abnormality_frames = frames;
    }

    /// Ends the abnormalities `condition` cancels with one of `values`, or takes one stack of
    /// those that lose them one by one.
    fn cancel_abnormalities(
        &mut self,
        condition: CancelCondition,
        values: &[i32],
        by: Applied<'_>,
        frames: &mut Vec<Vec<u8>>,
    ) {
        let running = self.abnormalities.iter().map(|&(id, _)| id);
        for id in rules::cancelled(running, condition, values) {
            let stacks = self.abnormality_stacks(id);
            let by_stack = abnormality_rule(id).clear_stack;
            if by_stack && stacks > 1 {
                self.abnormality_levels.insert(id, stacks - 1);
                if let Some(&(_, until)) = self.abnormalities.iter().find(|(held, _)| *held == id) {
                    frames.extend(self.abnormality_refresh(id, until, by.now));
                }
            } else {
                let reason = if by_stack {
                    EndReason::Removed
                } else {
                    EndReason::Cancelled
                };
                self.finish_abnormality(id, reason, by.catalog, frames);
            }
        }
    }

    /// Ends `id` and, before it, the companions that go with it. Its HP change (effect 221)
    /// applies here; follow-ups wait for [`Self::start_follow_ups`].
    fn finish_abnormality(
        &mut self,
        id: u32,
        reason: EndReason,
        catalog: &RuntimeCatalog,
        frames: &mut Vec<Vec<u8>>,
    ) {
        let Some(place) = self.abnormalities.iter().position(|&(held, _)| held == id) else {
            return;
        };
        self.abnormalities.remove(place);
        let stacks = self.abnormality_levels.remove(&id).unwrap_or(1);
        self.abnormality_damage.remove(&id);
        let caster = self.abnormality_casters.remove(&id);
        self.abnormality_ticks
            .retain(|&(tick_id, _), _| tick_id != id);
        self.stat_links.remove(id);
        self.abnormality_strength.remove(&id);
        // The end of an older shield leaves the pool of the newer one alone.
        if self.shield.giver == id {
            self.shield.pool = 0;
        }
        for companion in catalog.abnormality_companions(id) {
            if companion.ends_with_owner {
                let companion = companion.abnormality_id;
                self.finish_abnormality(companion, EndReason::Removed, catalog, frames);
            }
        }
        if reason == EndReason::Expired
            && let Some(change) = catalog.abnormality_hp_on_end(id)
        {
            self.suffer_or_heal(change, stacks, caster, catalog);
        }
        self.abnormality_follow_ups
            .extend(rules::follow_ups(catalog, id, reason));
        frames.extend(
            S_ABNORMALITY_END {
                Target: self.game_id,
                Id: id,
            }
            .encode(),
        );
    }

    /// Lets an abnormality of `caster` with `stacks` change the HP, which a shield and an immunity may prevent.
    fn suffer_or_heal(
        &mut self,
        change: tera_datacenter::HpChange,
        stacks: u32,
        caster: Option<u64>,
        catalog: &RuntimeCatalog,
    ) {
        let held = self.abnormalities.iter().map(|&(id, _)| id);
        let unharmed = Immunity::of(catalog, held).blocks_periodic_damage();
        let method = change.method;
        let change = change.amount(self.hp, self.max_hp, stacks);
        // Method 1 sets HP, which is no damage.
        let change = if unharmed && method != 1 {
            change.max(0)
        } else {
            change
        };
        let change = if change < 0 {
            -self.absorb(change.saturating_neg())
        } else {
            change
        };
        let before = self.hp;
        self.hp = self.hp.saturating_add(change).clamp(0, self.max_hp);
        self.note_loss(caster, before - self.hp);
    }

    /// Runs due periodic HP ticks, ends expired abnormalities and used-up shields and tells the
    /// viewers. Returns whether any HP change left the NPC without HP.
    pub(in crate::game::npcs) fn expire_abnormalities(
        &mut self,
        online: &Online,
        now: Instant,
        catalog: Option<&RuntimeCatalog>,
    ) -> bool {
        let Some(catalog) = catalog else {
            self.abnormalities.retain(|&(_, until)| until > now);
            return false;
        };
        let by = Applied {
            catalog,
            now,
            source: self.game_id,
            caster: None,
            strength: 1.0,
        };
        let mut frames = Vec::new();
        for id in std::mem::take(&mut self.left_behind) {
            if !catalog.abnormality_stats(id).kept_on_death {
                self.finish_abnormality(id, EndReason::Removed, catalog, &mut frames);
            }
        }
        // Out of combat the NPC forgets what it grew resistant to.
        if self.state != NpcStatus::Combat {
            self.repeats.clear();
        }
        let before = self.hp;
        for (change, stacks, caster) in std::mem::take(&mut self.hp_changes) {
            self.suffer_or_heal(change, stacks, caster, catalog);
        }
        let (hurt, lost) = self.run_abnormality_ticks(now, catalog);
        // Before the end of a shield that this used up.
        let absorbed = std::mem::take(&mut self.shield.absorbed);
        if absorbed > 0 {
            frames.extend(
                S_ABNORMALITY_DAMAGE_ABSORB {
                    Target: self.game_id,
                    Damage: u32::try_from(absorbed).unwrap_or(u32::MAX),
                }
                .encode(),
            );
        }
        if self.hp > 0 {
            self.suffer(lost, now, catalog);
            frames.append(&mut self.abnormality_frames);
            if hurt {
                self.cancel_abnormalities(CancelCondition::PeriodicDamage, &[], by, &mut frames);
            }
            let mut due: Vec<(Instant, u32)> = self
                .abnormalities
                .iter()
                .filter(|&&(_, until)| until <= now)
                .map(|&(id, until)| (until, id))
                .collect();
            due.sort_unstable();
            for (_, id) in due {
                self.finish_abnormality(id, EndReason::Expired, catalog, &mut frames);
            }
            if std::mem::take(&mut self.shield.broken) {
                self.cancel_abnormalities(CancelCondition::ShieldEmpty, &[], by, &mut frames);
            }
            self.start_follow_ups(by, &mut frames);
        }
        if self.hp != before && self.hp > 0 {
            frames.extend(
                S_CREATURE_CHANGE_HP {
                    CurHp: self.hp,
                    MaxHp: self.max_hp,
                    Diff: self.hp - before,
                    Target: self.game_id,
                    Source: self.game_id,
                    ..Default::default()
                }
                .encode(),
            );
        }
        for frame in frames {
            self.broadcast(online, &frame);
        }
        self.hp == 0 && before > 0
    }

    /// Applies the periodic HP changes due by `now`, one that falls exactly on its
    /// abnormality's end included. Returns whether any of them hurt, and the HP they took.
    fn run_abnormality_ticks(&mut self, now: Instant, catalog: &RuntimeCatalog) -> (bool, i64) {
        let mut due = Vec::new();
        let (abnormalities, levels) = (&self.abnormalities, &self.abnormality_levels);
        let strength = &self.abnormality_strength;
        self.abnormality_ticks.retain(|&(id, index), next| {
            let Some(&(_, until)) = abnormalities.iter().find(|&&(known, _)| known == id) else {
                return false;
            };
            let Some(tick) = catalog.abnormality_ticks(id).get(index) else {
                return false;
            };
            while *next <= now && *next <= until {
                let tick = tick.strengthened(strength.get(&id).copied().unwrap_or(1.0));
                due.push((id, tick, levels.get(&id).copied().unwrap_or(1)));
                *next += tick.interval();
            }
            true
        });
        if due.is_empty() {
            return (false, 0);
        }
        let unharmed = self.immunity(now, catalog).blocks_periodic_damage();
        let heal_received = crate::skill_effects::healing_received(
            &self.skill_effects(now, catalog),
            Contact::HEALING,
        );
        let (mut hurt, mut lost) = (false, 0_i64);
        for (id, tick, stacks) in due {
            let change = tick.amount(self.max_hp, stacks);
            let change = if change >= 0 {
                (change as f64 * heal_received).round() as i64
            } else {
                // An immunity spares the HP, not the shield.
                let damage = self.absorb(change.saturating_neg());
                hurt |= damage > 0;
                if unharmed { 0 } else { -damage }
            };
            lost = lost.saturating_sub(change.min(0));
            let before = self.hp;
            self.hp = self.hp.saturating_add(change).clamp(0, self.max_hp);
            let caster = self.abnormality_casters.get(&id).copied();
            self.note_loss(caster, before - self.hp);
        }
        (hurt, lost)
    }
}
