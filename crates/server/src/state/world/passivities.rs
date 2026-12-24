// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities that work when something happens to the character.

use super::*;
use crate::{
    abnormality_rules::stretched,
    damage::{Roll, SplitMix},
    game::{
        landing::{Attempt, Verdict},
        passive_triggers,
        reactions::Reaction,
    },
    stat_sheet::linked_stats,
};
use std::time::{SystemTime, UNIX_EPOCH};
use tera_assets::effects::PassivityEffectType as Effect;
use tera_datacenter::{PassiveRegeneration, PassiveTrigger};

/// HP and MP that passivities give back at intervals (51, 52).
#[derive(Default)]
pub(super) struct Regeneration {
    /// The passivities, with the beats each has counted since it last gave something.
    parts: Vec<(PassiveRegeneration, u32)>,
    next_beat: Option<tokio::time::Instant>,
}

impl Regeneration {
    /// Intervals are counted in beats of the character.
    const BEAT: Duration = Duration::from_secs(1);

    /// The gains due at this beat for a character with `vitals`, in HP and MP.
    fn beat(&mut self, vitals: &Vitals) -> (i64, i64) {
        let health = vitals.hp as f64 / vitals.max_hp.max(1) as f64;
        let mut gains = (0, 0);
        for (part, beats) in &mut self.parts {
            *beats += 1;
            if *beats < part.interval {
                continue;
            }
            *beats = 0;
            if part.below.is_some_and(|below| health >= f64::from(below)) {
                continue;
            }
            if part.hp {
                gains.0 += part.amount(vitals.max_hp);
            } else {
                gains.1 += part.amount(i64::from(vitals.max_mp));
            }
        }
        gains
    }
}

/// What glyphs give for a skill that reached somebody without a blow.
pub(crate) struct SoftHit {
    /// Abnormalities for the caster.
    pub own: Vec<PassiveTrigger>,
    /// Abnormalities for whom the skill reached.
    pub theirs: Vec<PassiveTrigger>,
    pub restores: Vec<tera_datacenter::HitRestore>,
}

impl Visit {
    /// Takes over the periodic passivities the character has now. Those it had before start to
    /// count anew when any of them changed.
    pub(super) fn sync_regeneration(&mut self) {
        let parts = self
            .catalog
            .passive_regeneration(&self.active_passivity_ids());
        if parts
            .iter()
            .eq(self.regeneration.parts.iter().map(|(part, _)| part))
        {
            return;
        }
        self.regeneration.next_beat =
            (!parts.is_empty()).then(|| tokio::time::Instant::now() + Regeneration::BEAT);
        self.regeneration.parts = parts.into_iter().map(|part| (part, 0)).collect();
    }

    /// The character's beat starts now: it has just arrived in a zone.
    pub(super) fn resume_regeneration(&mut self) {
        self.sync_regeneration();
        if let Some(beat) = &mut self.regeneration.next_beat {
            *beat = tokio::time::Instant::now() + Regeneration::BEAT;
        }
    }

    /// When periodic passivities count their next beat; never while the client loads a zone.
    pub fn regeneration_deadline(&self) -> Option<tokio::time::Instant> {
        self.regeneration.next_beat.filter(|_| self.entered())
    }

    /// Counts the beats due and gives what periodic passivities promise. The dead get nothing,
    /// and their beats do not count.
    pub fn regenerate(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        let now = tokio::time::Instant::now();
        while let Some(beat) = self.regeneration_deadline().filter(|&beat| beat <= now) {
            self.regeneration.next_beat = Some(beat + Regeneration::BEAT);
            let vitals = self.vitals();
            // On a Pegasus everything that changes HP pauses, as periodic damage does.
            if vitals.hp <= 0 || self.flying() {
                continue;
            }
            let (hp, mp) = self.regeneration.beat(&vitals);
            if (hp > 0 && vitals.hp < vitals.max_hp) || (mp > 0 && vitals.mp < vitals.max_mp) {
                let given = self.change_vitals(|vitals| {
                    vitals.hp = (vitals.hp + hp).min(vitals.max_hp.max(vitals.hp));
                    let most = i64::from(vitals.max_mp.max(vitals.mp));
                    vitals.mp = (i64::from(vitals.mp) + mp).min(most) as i32;
                })?;
                frames.extend(given.into_iter().flatten());
            }
        }
        Ok(frames)
    }

    /// Puts the abnormalities of `triggers` on the character, each by its chance and unless its
    /// passivity rests. An own skill with `categories` has started them, if any.
    pub(crate) fn fire_triggers(
        &mut self,
        triggers: impl IntoIterator<Item = PassiveTrigger>,
        categories: &[i32],
        roll: &mut impl Roll,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        for trigger in triggers {
            if self.vitals().hp > 0 && self.combat.trigger_fires(&trigger, roll) {
                let given = self.receive_own(trigger.abnormality, categories, roll)?;
                // Only for glyphs and EP perks: what the same effect does to the buffs of skills, which
                // allow a second use, is open.
                let resets = !given.is_empty()
                    && (self.crest_passivities().contains(&trigger.passivity)
                        || self.ep_grants(trigger.passivity));
                frames.extend(given);
                if resets {
                    let catalog = self.catalog.clone();
                    let categories = catalog.abnormality_cooldown_resets(trigger.abnormality);
                    crate::combat::reset_cooldowns(&catalog, self, categories, &mut frames)?;
                }
            }
        }
        Ok(frames)
    }

    /// Puts abnormality `id` of an own skill with `categories` on the character. Passivities may
    /// strengthen and stretch it (110, 162, 163, 165).
    pub(crate) fn receive_from_skill(
        &mut self,
        id: u32,
        categories: &[i32],
    ) -> io::Result<Vec<Vec<u8>>> {
        let Some(duration_ms) = self.catalog.abnormality_duration(id) else {
            return Ok(Vec::new());
        };
        let passivities = self.active_passivity_ids();
        let catalog = &self.catalog;
        let potency = Potency {
            strength: catalog.passive_applied_strength(&passivities, categories, id),
            healing: catalog.passive_own_healing(&passivities, categories),
            healer: self.healer(categories).over_time(),
        };
        let mut time = catalog.passive_applied_duration(&passivities, categories, id)
            * self.infused_now().duration;
        if catalog.abnormality_is_buff(id) {
            // Buffs never last less than their time.
            time = time.max(1.0);
        }
        let duration_ms = stretched(duration_ms, time);
        let links = linked_stats(self.catalog.abnormality_stat_effects(id), || {
            self.stat_sheet()
        });
        self.receive_abnormality(id, duration_ms, potency, links)
    }

    /// Puts abnormality `id` of an ally's skill on the character, whose own passivities add to its
    /// healing (110).
    pub(crate) fn receive_support(
        &mut self,
        id: u32,
        duration_ms: u64,
        links: Vec<crate::stat_sheet::LinkedStat>,
        mut potency: Potency,
    ) -> io::Result<Vec<Vec<u8>>> {
        let received = self
            .catalog
            .passive_healing_received(&self.active_passivity_ids());
        potency.healing = (potency.healing + received - 1.0).max(0.0);
        self.receive_abnormality(id, duration_ms, potency, links)
    }

    /// The share of HP and MP that glyphs give whom a skill with `categories` raises (174).
    pub(crate) fn resurrection_share(&self, categories: &[i32]) -> Option<f64> {
        self.catalog
            .passive_resurrection_share(&self.active_passivity_ids(), categories)
    }

    /// What an own skill with `categories` makes of abnormality `id` for an ally: how long it
    /// runs, what it draws from the character's stats, and its strength without what the ally
    /// adds.
    pub(crate) fn support_for_ally(
        &self,
        id: u32,
        categories: &[i32],
    ) -> Option<(u64, Vec<crate::stat_sheet::LinkedStat>, Potency)> {
        let catalog = &self.catalog;
        let passivities = self.active_passivity_ids();
        let mut time = catalog.passive_applied_duration(&passivities, categories, id)
            * self.infused_now().duration;
        if catalog.abnormality_is_buff(id) {
            time = time.max(1.0);
        }
        let links = linked_stats(catalog.abnormality_stat_effects(id), || self.stat_sheet());
        let potency = Potency {
            strength: catalog.passive_applied_strength(&passivities, categories, id),
            healing: catalog.passive_skill_heal_scale(&passivities, categories),
            healer: self.healer(categories).over_time(),
        };
        Some((
            stretched(catalog.abnormality_duration(id)?, time),
            links,
            potency,
        ))
    }

    /// What the active glyphs do when a skill with `categories` reaches somebody without hurting
    /// it: they ask for a hit, and their text names a skill that only helps, or a shout. The EP
    /// perks do the same. Other passivities do nothing then. `monster` is the size of the monster
    /// a shout has reached; without one it is an ally, who gets nothing that wants an enemy.
    pub(crate) fn glyphs_without_a_blow(
        &self,
        categories: &[i32],
        monster: Option<tera_datacenter::NpcSize>,
    ) -> SoftHit {
        let glyphs = self.crest_passivities();
        let mut ids = self.active_passivity_ids();
        let perks = self.ep_passives();
        ids.retain(|id| glyphs.contains(id) || perks.contains(id));
        let catalog = &self.catalog;
        let glyph = |trigger: &PassiveTrigger| glyphs.contains(&trigger.passivity);
        // The same perk may have one version for monsters and another for players.
        let meant = |trigger: &PassiveTrigger| match trigger.other {
            _ if monster.is_some() => trigger.meets(monster),
            None => glyph(trigger),
            Some(other) => {
                !glyph(trigger)
                    && other == tera_datacenter::PassiveTarget::Player
                    && catalog.abnormality_is_buff(trigger.abnormality)
            }
        };
        let mut own = catalog.passive_on_hit_abnormalities(&ids, categories);
        own.retain(|trigger| {
            matches!(trigger.condition, 25 | 37 | 38) && glyph(trigger) && meant(trigger)
        });
        let mut theirs = catalog.passive_target_abnormalities_on_hit(&ids, categories);
        theirs.retain(|trigger| trigger.condition == 25 && meant(trigger));
        let mut restores = catalog.passive_hit_restores(&ids, categories);
        restores
            .retain(|restore| restore.when.condition == 25 && glyphs.contains(&restore.passivity));
        for restore in &mut restores {
            restore.when.target = None;
        }
        SoftHit {
            own,
            theirs,
            restores,
        }
    }

    /// After a change of the perks or cards, which had the passivities `before`: ends what those
    /// that are gone have brought the character, and nothing it still has brings. It may have no end of its
    /// own.
    pub(crate) fn end_what_perks_brought(&mut self, before: &[i32]) -> io::Result<Vec<Vec<u8>>> {
        let (perks, cards) = (self.ep_passives(), self.card_passives());
        let stays = |id: &&i32| perks.contains(id) || cards.contains(id);
        let gone = before.iter().filter(|id| !stays(id));
        let gone: Vec<i32> = gone.copied().collect();
        if gone.is_empty() {
            return Ok(Vec::new());
        }
        let kept = self.passivities(self.crest_passivities());
        let kept = self.catalog.passive_own_abnormalities(&kept);
        let mut ending = self.catalog.passive_own_abnormalities(&gone);
        ending.retain(|id| !kept.contains(id));
        self.end_abnormalities(|id| ending.contains(&id))
    }

    /// How strong the character's debuffs are for each of their properties: weakening, periodic
    /// damage, stuns and others.
    pub(crate) fn debuff_strength(&self) -> [f64; 4] {
        let own = tera_assets::class_reactions(self.character().Class).abnormality_strength;
        let ids = self.active_passivity_ids();
        self.catalog.passive_debuff_strength(&ids, own)
    }

    /// Puts abnormality `id` of an own passivity on the character. A debuff has to land like
    /// that of anyone else.
    fn receive_own(
        &mut self,
        id: u32,
        categories: &[i32],
        roll: &mut impl Roll,
    ) -> io::Result<Vec<Vec<u8>>> {
        let Some(duration_ms) = self.catalog.abnormality_duration(id) else {
            return Ok(Vec::new());
        };
        let attempt = Attempt {
            breaks_immunity: false,
            id,
            landing: Default::default(),
            strength: self.debuff_strength(),
            shift: Default::default(),
            crowd: 1.0,
        };
        let verdict = self
            .online
            .lock()
            .players
            .get(&self.character().Id)
            .map(|player| {
                let down = player.is_down(Instant::now());
                player.judge_landing(&self.catalog, &attempt, down, roll)
            });
        match verdict {
            Some(Verdict::Lands(time)) => {
                let ids = self.active_passivity_ids();
                let (strength, longer) = self.catalog.passive_own_changes(&ids, categories, id);
                let duration_ms = stretched(duration_ms, time * longer);
                if strength == 1.0 {
                    return self.apply_abnormality(id, duration_ms);
                }
                let potency = Potency {
                    strength,
                    ..Potency::default()
                };
                let links = linked_stats(self.catalog.abnormality_stat_effects(id), || {
                    self.stat_sheet()
                });
                self.receive_abnormality(id, duration_ms, potency, links)
            }
            _ => Ok(Vec::new()),
        }
    }

    pub(crate) fn catalog_handle(&self) -> std::sync::Arc<tera_datacenter::RuntimeCatalog> {
        self.catalog.clone()
    }

    /// What running abnormalities add to the marks of a strike with `categories` (effect 172).
    pub(crate) fn runemark_gains(&self, categories: &[i32]) -> impl Iterator<Item = i32> {
        let effect = tera_assets::effects::AbnormalityEffectType::RunemarkGain.id() as u32;
        let catalog = &self.catalog;
        let held = self.held_abnormalities().into_iter();
        let meant = held.filter(|&id| {
            let asked = catalog.abnormality_categories(id);
            asked.is_empty() || asked.iter().any(|it| categories.contains(it))
        });
        let gains = meant.flat_map(|id| {
            let values = catalog.abnormality_tooltip_values(id).iter();
            values
                .filter(|value| value.effect_type == effect)
                .map(|value| value.value as i32)
        });
        gains.collect::<Vec<_>>().into_iter()
    }

    /// What each hit with a skill of `categories` changes of the class resource (effect 153).
    pub(crate) fn resource_on_hit(&self, categories: &[i32]) -> i32 {
        let effect = tera_assets::effects::AbnormalityEffectType::ResourceOnHit.id() as u32;
        let most = f64::from(self.stamina().1);
        let mut change = 0.0;
        for (id, ..) in self.running_abnormalities() {
            let asked = self.catalog.abnormality_categories(id);
            if asked.is_empty() || asked.iter().any(|it| categories.contains(it)) {
                let values = self.catalog.abnormality_tooltip_values(id).iter();
                let own = values.filter(|value| value.effect_type == effect);
                change += own
                    .map(|value| (f64::from(value.value) - 1.0) * most)
                    .sum::<f64>();
            }
        }
        change.round() as i32
    }

    /// Shortens the cooldowns that abnormality `id` names as it begins (effect 318).
    pub(crate) fn cut_cooldowns(&mut self, id: u32) -> io::Result<Vec<Vec<u8>>> {
        let effect = tera_assets::effects::AbnormalityEffectType::CooldownCut.id() as u32;
        let catalog = self.catalog.clone();
        let values = catalog.abnormality_tooltip_values(id).iter();
        let own = values.filter(|value| value.effect_type == effect && value.value < 0.0);
        let less: f64 = own.map(|value| -f64::from(value.value)).sum();
        let mut frames = Vec::new();
        if less > 0.0 {
            let less = Duration::from_millis(less as u64);
            for &category in catalog.abnormality_categories(id) {
                let cut = crate::combat::shorten_cooldowns(&catalog, self, category, less)?;
                frames.extend(cut);
            }
        }
        Ok(frames)
    }

    /// How large the character is, 1 as a rule: the largest of what runs (effect 259).
    pub(crate) fn body_scale(&self) -> f32 {
        let effect = tera_assets::effects::AbnormalityEffectType::BodyScale.id() as u32;
        let running = self.running_abnormalities().flat_map(|(id, _, stacks)| {
            let values = self.catalog.abnormality_tooltip_values(id).iter();
            let own = values.filter(move |value| value.effect_type == effect);
            own.map(move |value| 1.0 + value.value * stacks as f32)
        });
        running.fold(1.0, f32::max)
    }

    /// Shows how large the character is, when abnormality `id` has begun or ended and changes it.
    pub(crate) fn show_body_scale(&self, id: u32) -> io::Result<Option<Vec<u8>>> {
        /// How long the client takes to grow or shrink it.
        const CHANGE_MS: i32 = 1_000;
        let effect = tera_assets::effects::AbnormalityEffectType::BodyScale;
        if !self.catalog.abnormality_has_effect(id, effect) {
            return Ok(None);
        }
        let frame = S_ABNORMALITY_SCALE_UP {
            Target: self.game_id(),
            Scale: self.body_scale(),
            Milliseconds: CHANGE_MS,
        }
        .encode()?;
        self.broadcast_space_except(&frame);
        Ok(Some(frame))
    }

    /// Factor of running abnormalities on the hatred that a skill with `categories` draws
    /// (effect 171). Several add up.
    pub(crate) fn hatred_factor(&self, categories: &[i32]) -> f64 {
        let effect = tera_assets::effects::AbnormalityEffectType::HatredFactor.id() as u32;
        let more = self.running_abnormalities().map(|(id, _, stacks)| {
            let asked = self.catalog.abnormality_categories(id);
            if !asked.is_empty() && !asked.iter().any(|it| categories.contains(it)) {
                return 0.0;
            }
            let values = self.catalog.abnormality_tooltip_values(id).iter();
            let own = values.filter(|value| value.effect_type == effect);
            own.map(|value| (f64::from(value.value) - 1.0) * f64::from(stacks))
                .sum::<f64>()
        });
        (1.0 + more.sum::<f64>()).max(0.0)
    }

    /// The abnormalities the character carries.
    pub(crate) fn held_abnormalities(&self) -> Vec<u32> {
        self.running_abnormalities().map(|(id, ..)| id).collect()
    }

    /// Whether the character meets the condition of a passivity that answers its hits: 37 asks
    /// for an abnormality, 38 for one of a kind.
    pub(crate) fn holds_for(&self, trigger: &PassiveTrigger) -> bool {
        let wanted = trigger.condition_value;
        let mut held = self.running_abnormalities().map(|(id, ..)| id);
        match trigger.condition {
            37 => held.any(|id| id == wanted as u32),
            38 => held.any(|id| self.catalog.abnormality_kind(id) == wanted as i32),
            _ => true,
        }
    }

    /// A hit on the character starts `triggers`, and a perfect block brings what its skill gives.
    pub(crate) fn answer_blow(
        &mut self,
        triggers: Vec<PassiveTrigger>,
        perfect: Option<u32>,
        gifts: &[(u32, u32)],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        frames.extend(self.receive_for_block(gifts)?);
        if let Some(id) = perfect
            && self.vitals().hp > 0
            && let Some(duration) = self.catalog.abnormality_duration(id)
        {
            frames.extend(self.apply_abnormality(id, duration)?);
        }
        let mut roll = self.trigger_roll();
        let (cuts, triggers): (Vec<_>, Vec<_>) = triggers
            .into_iter()
            .partition(|trigger| trigger.event == Effect::CooldownCutWhenHit);
        frames.extend(self.fire_triggers(triggers, &[], &mut roll)?);
        for cut in cuts {
            // Here the value is a time.
            let less = Duration::from_millis(u64::from(cut.abnormality));
            if let Some(category) = tera_assets::passivity_cooldown_target(cut.passivity)
                && self.combat.trigger_fires(&cut, &mut roll)
            {
                let catalog = self.catalog.clone();
                frames.extend(crate::combat::shorten_cooldowns(
                    &catalog, self, category, less,
                )?);
            }
        }
        Ok(frames)
    }

    /// Whether a condition holds that asks for no hit (`Passive@condition` 35 and 91 to 102).
    pub(crate) fn event_holds(&self, condition: i32, value: f64) -> bool {
        let vitals = self.vitals();
        let health = vitals.hp as f64 / vitals.max_hp.max(1) as f64;
        let (left, most) = self.stamina();
        let resource = f64::from(left) / f64::from(most.max(1));
        let held = self.held_abnormalities();
        match condition {
            0 => true,
            35 => health >= value,
            91 | 97 => held.contains(&(value as u32)),
            92 | 98 => {
                let mut kinds = held.iter().map(|&id| self.catalog.abnormality_kind(id));
                kinds.any(|kind| kind == value as i32)
            }
            94 => health < value,
            95 => health > value,
            101 => resource <= value,
            102 => resource >= value,
            _ => false,
        }
    }

    /// The character got up from the dead.
    pub(crate) fn risen(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.answer(&[Effect::AbnormalityOnRevival], |trigger| {
            trigger.condition == 0
        })
    }

    /// A held skill with `categories` begins.
    pub(crate) fn charging_started(&mut self, categories: &[i32]) -> io::Result<Vec<Vec<u8>>> {
        let events = [Effect::AbnormalityWhileCharging];
        let ids = self.active_passivity_ids();
        let mut triggers = self.catalog.passive_triggers(&ids, categories, &events);
        triggers.retain(|trigger| trigger.condition == 0);
        let mut roll = self.trigger_roll();
        self.fire_triggers(triggers, categories, &mut roll)
    }

    /// The class resource changed to `left` of its maximum: some passivities work from a share
    /// of it on (condition 102).
    pub(crate) fn resource_changed(&mut self, left: f64) -> io::Result<Vec<Vec<u8>>> {
        let events = [Effect::AbnormalityByResource];
        let ids = self.active_passivity_ids();
        let mut triggers = self.catalog.passive_triggers(&ids, &[], &events);
        triggers.retain(|trigger| trigger.condition == 102);
        let mut frames = Vec::new();
        for trigger in triggers {
            let held = self.abnormalities.active.contains_key(&trigger.abnormality);
            let wanted = self.vitals().hp > 0 && left >= trigger.condition_value;
            if wanted && !held {
                let mut roll = self.trigger_roll();
                frames.extend(self.fire_triggers([trigger], &[], &mut roll)?);
            } else if held && !wanted {
                frames.extend(self.end_abnormalities(|id| id == trigger.abnormality)?);
            }
        }
        Ok(frames)
    }

    /// The character has entered combat.
    pub(super) fn combat_started(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.answer(&[Effect::AbnormalityOnCombat], |trigger| {
            trigger.condition == 0
        })
    }

    /// A hit has staggered the character or thrown it down.
    pub(crate) fn reaction_started(&mut self, reaction: &Reaction) -> io::Result<Vec<Vec<u8>>> {
        self.answer(&[Effect::AbnormalityOnReaction], |trigger| {
            passive_triggers::answers_reaction(trigger, reaction.kind(), reaction.by)
        })
    }

    fn answer(
        &mut self,
        events: &[Effect],
        holds: impl Fn(&PassiveTrigger) -> bool,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut triggers = self
            .catalog
            .passive_triggers(&self.active_passivity_ids(), &[], events);
        triggers.retain(holds);
        if triggers.is_empty() {
            return Ok(Vec::new());
        }
        let mut roll = self.trigger_roll();
        self.fire_triggers(triggers, &[], &mut roll)
    }

    /// Dice for what no hit of the character starts.
    fn trigger_roll(&self) -> SplitMix {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos() as u64);
        SplitMix(nanos ^ self.game_id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_passivity_counts_its_own_beats() {
        let part = |passivity, hp, method, value, interval, below| PassiveRegeneration {
            passivity,
            hp,
            method,
            value,
            interval,
            below,
        };
        let mut regeneration = Regeneration {
            parts: vec![
                (part(1, true, 3, 0.012, 5, None), 0),
                (part(2, false, 2, 18.0, 2, None), 0),
                (part(3, true, 2, 7.0, 1, Some(0.5)), 0),
            ],
            next_beat: None,
        };
        let vitals = |hp| Vitals {
            hp,
            max_hp: 100_000,
            mp: 0,
            max_mp: 1_000,
        };
        let gains: Vec<_> = (0..5).map(|_| regeneration.beat(&vitals(90_000))).collect();
        assert_eq!(gains, [(0, 0), (0, 18), (0, 0), (0, 18), (1_200, 0)]);
        // The last one works below half of the HP, at every beat.
        assert_eq!(regeneration.beat(&vitals(49_000)), (7, 18));
        assert_eq!(regeneration.beat(&vitals(50_000)), (0, 0));
    }
}
