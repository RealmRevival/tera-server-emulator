// SPDX-License-Identifier: AGPL-3.0-only
//! Auras: abnormalities that give another one to the party around their holder (effect 226).
//!
//! The holder looks around at intervals. Whoever stands in the radius then gets the effect, or has
//! it renewed, and whoever does not any more loses it. It ends for everybody with the aura.
//!
//! Whoever has an effect knows from which holders, and keeps it until the last of them takes it
//! back. A holder that is not heard of any more counts as gone, so nobody keeps an effect because
//! a message was lost. A teleport ends what comes from others.

use super::*;
use crate::stat_sheet::{LinkedStat, linked_stats};
use tera_assets::effects::AbnormalityEffectType;

/// The effect with which somebody takes a part of the damage of others.
const PROTECTION: AbnormalityEffectType = AbnormalityEffectType::DamageShared;

/// A share as the client data has it: 0.2, not what single precision makes of it.
fn decimals(share: f32) -> f64 {
    (f64::from(share) * 1e6).round() / 1e6
}

/// Most auras a character holds up at once.
const MOST: usize = 8;

/// An aura the character holds up.
pub(super) struct HeldAura {
    /// The abnormality it belongs to.
    source: u32,
    aura: tera_datacenter::Aura,
    looks_at: tokio::time::Instant,
    /// The others who have the effect from it.
    reached: HashSet<i32>,
}

/// Who gives the character the effects of auras, and until when each counts without a new look.
/// The character's own auras have no limit.
pub(super) type Givers = HashMap<u32, HashMap<i32, Option<tokio::time::Instant>>>;

impl Visit {
    /// Holds up the auras of abnormality `id`, which begins now. The same effect does not come
    /// from two of them.
    pub(super) fn hold_auras(&mut self, id: u32) {
        let now = tokio::time::Instant::now();
        for &aura in self.catalog.abnormality_auras(id) {
            let held = &mut self.abnormalities.auras;
            let known = |it: &HeldAura| it.aura.abnormality_id == aura.abnormality_id;
            if held.len() < MOST && !held.iter().any(known) {
                held.push(HeldAura {
                    source: id,
                    aura,
                    looks_at: now + pause(&aura),
                    reached: HashSet::new(),
                });
            }
        }
    }

    /// Takes the effects of the auras of `id` back. Returns those the character loses itself.
    pub(super) fn drop_auras(&mut self, id: u32) -> Vec<u32> {
        let (dropped, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.abnormalities.auras)
            .into_iter()
            .partition(|held| held.source == id);
        self.abnormalities.auras = kept;
        for held in &dropped {
            self.take_back(held.aura.abnormality_id, &held.reached);
        }
        let own_id = self.character().Id;
        dropped
            .iter()
            .filter(|held| held.aura.own)
            .map(|held| held.aura.abnormality_id)
            .filter(|&effect| self.forget_giver(effect, own_id))
            .collect()
    }

    /// The character leaves the space: the others lose what they have from it. Its auras go on
    /// where it arrives.
    pub(super) fn leave_auras_behind(&mut self) {
        let mut auras = std::mem::take(&mut self.abnormalities.auras);
        for held in &mut auras {
            self.take_back(held.aura.abnormality_id, &held.reached);
            held.reached.clear();
        }
        self.abnormalities.auras = auras;
    }

    /// Tells the players `ids` that the character gives them `effect` no more. Returns those
    /// whose mailbox is full.
    fn take_back(&self, effect: u32, ids: &HashSet<i32>) -> HashSet<i32> {
        let holder = self.character().Id;
        let online = self.online.lock();
        let told = |id: &i32| {
            // Whoever is not here has lost it by leaving.
            online.players.get(id).is_none_or(|player| {
                let end = WorkEvent::AuraGone { holder, effect };
                player.work_mailbox.try_send(end).is_ok()
            })
        };
        ids.iter().filter(|&id| !told(id)).copied().collect()
    }

    /// When an aura looks around next, or one from somebody else runs out. The dead do not look.
    pub(super) fn aura_deadline(&self) -> Option<tokio::time::Instant> {
        let auras = &self.abnormalities.auras;
        let looks = auras
            .iter()
            .map(|held| held.looks_at)
            .min()
            .filter(|_| self.vitals().hp > 0);
        let givers = self.abnormalities.givers.values();
        let ends = givers.flat_map(HashMap::values).flatten().copied().min();
        looks.into_iter().chain(ends).min()
    }

    /// Lets the auras look around that are due, and ends effects whose holder is not heard of.
    pub(super) fn tick_auras(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        if self.aura_deadline().is_none_or(|due| due > now) {
            return Ok(Vec::new());
        }
        let mut frames = self.lose_effects(|_, until| until.is_none_or(|until| until > now))?;
        if self.vitals().hp > 0 {
            frames.extend(self.look_around(now)?);
        }
        Ok(frames)
    }

    fn look_around(&mut self, now: tokio::time::Instant) -> io::Result<Vec<Vec<u8>>> {
        let mut auras = std::mem::take(&mut self.abnormalities.auras);
        let mut own = Vec::new();
        for held in auras.iter_mut().filter(|held| held.looks_at <= now) {
            held.looks_at += pause(&held.aura);
            if held.looks_at <= now {
                // Looks missed while dead or loading are not made up for.
                held.looks_at = now + pause(&held.aura);
            }
            let near = self.party_within(held.aura.radius);
            let gone = held.reached.difference(&near).copied().collect();
            let mut reached = self.take_back(held.aura.abnormality_id, &gone);
            reached.extend(&near);
            held.reached = reached;
            self.give(&held.aura, &near);
            if held.aura.own {
                own.push(held.aura.abnormality_id);
            }
        }
        self.abnormalities.auras = auras;
        let own_id = self.character().Id;
        let mut frames = Vec::new();
        for effect in own {
            let links = self.aura_links(effect);
            frames.extend(self.receive_aura(own_id, effect, None, links)?);
        }
        Ok(frames)
    }

    fn aura_links(&self, effect: u32) -> Vec<LinkedStat> {
        linked_stats(self.catalog.abnormality_stat_effects(effect), || {
            self.stat_sheet()
        })
    }

    /// Gives the effect of `aura` to the players `ids`.
    fn give(&self, aura: &tera_datacenter::Aura, ids: &HashSet<i32>) {
        let effect = aura.abnormality_id;
        let links = self.aura_links(effect);
        let (space, holder) = (self.world_space(), self.character().Id);
        let online = self.online.lock();
        for player in ids.iter().filter_map(|id| online.players.get(id)) {
            let _ = player.work_mailbox.try_send(WorkEvent::Aura {
                space,
                holder,
                effect,
                // One lost message ends nothing yet.
                lasts: pause(aura) * 2 + Duration::from_secs(1),
                links: links.clone(),
            });
        }
    }

    /// The character stands in the aura of `holder`, which counts for `lasts` without a new look.
    pub(crate) fn receive_aura(
        &mut self,
        holder: i32,
        effect: u32,
        lasts: Option<Duration>,
        links: Vec<LinkedStat>,
    ) -> io::Result<Vec<Vec<u8>>> {
        let Some(duration_ms) = self.catalog.abnormality_duration(effect) else {
            return Ok(Vec::new());
        };
        let frames = self.receive_abnormality(effect, duration_ms, Potency::default(), links)?;
        if self.abnormalities.active.contains_key(&effect) {
            let until = lasts.map(|lasts| tokio::time::Instant::now() + lasts);
            let givers = self.abnormalities.givers.entry(effect).or_default();
            givers.insert(holder, until);
            self.note_protectors(effect);
        }
        Ok(frames)
    }

    /// `holder` gives `effect` no more.
    pub(crate) fn aura_gone(&mut self, holder: i32, effect: u32) -> io::Result<Vec<Vec<u8>>> {
        if self.forget_giver(effect, holder) {
            return self.end_abnormalities(|id| id == effect);
        }
        self.note_protectors(effect);
        Ok(Vec::new())
    }

    /// Who takes a part of the damage of the character by an aura it stands in (effect 233): for
    /// each of them whoever renewed it last.
    pub(super) fn protectors(&self) -> Vec<crate::stats::Protector> {
        let own_id = self.character().Id;
        let mut protectors = Vec::new();
        for (&id, givers) in &self.abnormalities.givers {
            let Some(share) = self.catalog.abnormality_effect_value(id, PROTECTION) else {
                continue;
            };
            let share = decimals(share);
            let rule = tera_assets::abnormality_effect_rule(id, PROTECTION.id(), share);
            let others = givers.iter().filter(|&(&holder, _)| holder != own_id);
            let last = others.max_by_key(|&(&holder, &until)| (until, holder));
            // A share of everything, or of nothing, is none.
            if let (Some(rule), Some((&player, &Some(until)))) = (rule, last)
                && 0.0 < share
                && share < 1.0
            {
                protectors.push(crate::stats::Protector {
                    player,
                    share,
                    radius: rule.variation as f32,
                    until,
                });
            }
        }
        protectors
    }

    /// Lets the hits on the character know who protects it, when `effect` is about that.
    fn note_protectors(&self, effect: u32) {
        if self.catalog.abnormality_has_effect(effect, PROTECTION) {
            self.sync_combat_stats();
        }
    }

    /// Loses the HP that the character takes over from somebody it protects. No shield helps.
    pub(crate) fn suffer_for_another(&mut self, damage: i64) -> io::Result<Vec<Vec<u8>>> {
        let mut vitals = self.vitals();
        if vitals.hp <= 0 || self.flying() {
            return Ok(Vec::new());
        }
        let before = vitals.hp;
        vitals.hp = (vitals.hp - damage).max(0);
        let mut frames = self.apply_vitals(vitals)?;
        let left = self.vitals().hp;
        self.suffer(before - left);
        if left <= 0 {
            frames.extend(self.show_death()?);
        }
        Ok(frames)
    }

    /// Whether `holder` was the last who gave `effect`.
    fn forget_giver(&mut self, effect: u32, holder: i32) -> bool {
        let Some(givers) = self.abnormalities.givers.get_mut(&effect) else {
            return false;
        };
        let gave = givers.remove(&holder).is_some();
        gave && givers.is_empty()
    }

    /// Ends the effects that come from others, who do not reach the character where it goes.
    pub(super) fn leave_auras_of_others(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let own_id = self.character().Id;
        self.lose_effects(|holder, _| holder == own_id)
    }

    /// Forgets the givers that `stays` does not hold for, and ends what nobody gives any more.
    fn lose_effects(
        &mut self,
        stays: impl Fn(i32, &Option<tokio::time::Instant>) -> bool,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut lost = HashSet::new();
        self.abnormalities.givers.retain(|&effect, givers| {
            givers.retain(|&holder, until| stays(holder, until));
            if givers.is_empty() {
                lost.insert(effect);
            }
            !givers.is_empty()
        });
        if lost.is_empty() {
            return Ok(Vec::new());
        }
        self.end_abnormalities(|id| lost.contains(&id))
    }

    /// The living party members nearer than `radius`, without the character itself.
    fn party_within(&self, radius: f32) -> HashSet<i32> {
        let party = self.party_members();
        let (space, now) = (self.world_space(), Instant::now());
        let own_id = self.character().Id;
        let online = self.online.lock();
        let Some(own) = online.players.get(&own_id).map(|player| player.place(now)) else {
            return HashSet::new();
        };
        let opponent = online.duel_opponent(own_id).map(|player| player.id);
        party
            .into_iter()
            .filter(|&id| id != own_id && Some(id) != opponent)
            .filter_map(|id| online.players.get(&id))
            .filter(|player| player.hp > 0 && space.contains_player(player))
            .filter(|player| {
                let at = player.place(now);
                tera_datacenter::distance_squared(own, at) < radius * radius
            })
            .map(|player| player.id)
            .collect()
    }
}

fn pause(aura: &tera_datacenter::Aura) -> Duration {
    Duration::from_secs(u64::from(aura.interval.max(1)))
}
