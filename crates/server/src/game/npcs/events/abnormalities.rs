// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{
    abnormality_rules::{self as rules, Admission, EndReason, MAX_CHAIN},
    game::immunity::Immunity,
    skill_effects::{Contact, RunningEffect},
};
use tera_assets::{CancelCondition, abnormality_rule};

/// Who puts an abnormality on an NPC, when, and by which catalog.
#[derive(Clone, Copy)]
pub(in crate::game::npcs) struct Applied<'a> {
    pub catalog: &'a RuntimeCatalog,
    pub now: Instant,
    /// Game ID of the creature that applies it.
    pub source: u64,
    /// The stats of that creature, which `StatLink` effects scale with.
    pub caster: Option<&'a StatSheet>,
}

/// Resistance an NPC has grown against one kind of abnormality.
#[derive(Clone, Copy, Debug)]
pub(in crate::game::npcs) struct Repeat {
    kind: i32,
    value: f64,
    until: Instant,
}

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
    fn grow_resistance(&mut self, kind: i32, now: Instant) {
        if kind == 0 {
            return;
        }
        let key = self.template.key;
        let (first, step) =
            tera_assets::repeat_resistance(key.hunting_zone_id, key.template_id, kind);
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
        NpcEffects {
            stunned: self
                .running(now)
                .any(|id| catalog.abnormality_has_effect(id, AbnormalityEffectType::Stun)),
            silenced: self
                .running(now)
                .any(|id| catalog.abnormality_blocks_skill(id, &[])),
            skill_move_rate: self.stat_sheet(now, catalog).skill_move_rate() as f32,
        }
    }

    /// Stats after the running abnormalities (including resolved `StatLink` debuffs).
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
        let resolved: Vec<(tera_datacenter::StatEffect, u32)> = self
            .running(now)
            .flat_map(|id| {
                let stacks = self.abnormality_stacks(id);
                self.abnormality_overrides
                    .get(&id)
                    .map_or_else(|| catalog.abnormality_stat_effects(id), Vec::as_slice)
                    .iter()
                    .map(move |&effect| (effect, stacks))
            })
            .collect();
        let own = sheet;
        sheet.apply(
            &own,
            resolved.iter().map(|(effect, stacks)| (effect, *stacks)),
        );
        sheet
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
        let mut frames = Vec::new();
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
        self.resolve_stat_links(id, by);
        self.fill_shield(id, catalog);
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
        self.resolve_stat_links(id, by);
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

    /// Scales `StatLink` effects from the caster's live stats.
    fn resolve_stat_links(&mut self, id: u32, by: Applied<'_>) {
        let raw = by.catalog.abnormality_stat_effects(id);
        if let Some(caster) = by.caster
            && raw.iter().any(|effect| effect.stat_link.is_some())
        {
            let resolved = raw.iter().map(|&effect| caster.resolve_effect(effect));
            self.abnormality_overrides.insert(id, resolved.collect());
        }
    }

    /// A shield abnormality fills the NPC's one pool, whatever was left in it.
    fn fill_shield(&mut self, id: u32, catalog: &RuntimeCatalog) {
        let shield = catalog.abnormality_stats(id).shield;
        if shield > 0 {
            self.shield.pool = shield;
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

    /// Ends the abnormalities `condition` cancels, or takes one stack of those that lose them
    /// one by one.
    fn cancel_abnormalities(
        &mut self,
        condition: CancelCondition,
        by: Applied<'_>,
        frames: &mut Vec<Vec<u8>>,
    ) {
        for id in rules::cancelled(self.abnormalities.iter().map(|&(id, _)| id), condition, &[]) {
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
        self.abnormality_ticks
            .retain(|&(tick_id, _), _| tick_id != id);
        self.abnormality_overrides.remove(&id);
        if catalog.abnormality_stats(id).shield > 0 {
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
            self.hp = self.hp.saturating_add(change).clamp(0, self.max_hp);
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
        };
        let mut frames = Vec::new();
        // Out of combat the NPC forgets what it grew resistant to.
        if self.state != NpcStatus::Combat {
            self.repeats.clear();
        }
        let before = self.hp;
        let hurt = self.run_abnormality_ticks(now, catalog);
        if self.hp > 0 {
            if hurt {
                self.cancel_abnormalities(CancelCondition::PeriodicDamage, by, &mut frames);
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
                self.cancel_abnormalities(CancelCondition::ShieldEmpty, by, &mut frames);
            }
            self.start_follow_ups(by, &mut frames);
        }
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
    /// abnormality's end included. Returns whether any of them hurt.
    fn run_abnormality_ticks(&mut self, now: Instant, catalog: &RuntimeCatalog) -> bool {
        let mut due = Vec::new();
        let (abnormalities, levels) = (&self.abnormalities, &self.abnormality_levels);
        self.abnormality_ticks.retain(|&(id, index), next| {
            let Some(&(_, until)) = abnormalities.iter().find(|&&(known, _)| known == id) else {
                return false;
            };
            let Some(tick) = catalog.abnormality_ticks(id).get(index) else {
                return false;
            };
            while *next <= now && *next <= until {
                due.push((*tick, levels.get(&id).copied().unwrap_or(1)));
                *next += tick.interval();
            }
            true
        });
        if due.is_empty() {
            return false;
        }
        let unharmed = self.immunity(now, catalog).blocks_periodic_damage();
        let heal_received = crate::skill_effects::healing_received(
            &self.skill_effects(now, catalog),
            Contact::HEALING,
        );
        let mut hurt = false;
        for (tick, stacks) in due {
            let change = tick.amount(self.max_hp, stacks);
            let change = if change >= 0 {
                (change as f64 * heal_received).round() as i64
            } else {
                // An immunity spares the HP, not the shield.
                let damage = self.absorb(change.saturating_neg());
                hurt |= damage > 0;
                if unharmed { 0 } else { -damage }
            };
            self.hp = self.hp.saturating_add(change).clamp(0, self.max_hp);
        }
        hurt
    }
}
