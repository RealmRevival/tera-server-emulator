// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormalities (buffs and debuffs) on the player and the GM damage guard.

use super::*;

impl Visit {
    pub fn apply_abnormality(&mut self, id: u32, duration_ms: u64) -> io::Result<Vec<Vec<u8>>> {
        if id == 0 || duration_ms == 0 {
            return Ok(Vec::new());
        }
        let (id, duration_ms) = if let Some(trigger) =
            self.catalog.abnormality_stats(id).stack_trigger
        {
            let now = tokio::time::Instant::now();
            let Some(until) = now.checked_add(Duration::from_millis(duration_ms)) else {
                return Ok(Vec::new());
            };
            let (count, expiry) = self.abnormalities.stacks.entry(id).or_insert((0, until));
            if *expiry <= now {
                *count = 0;
            }
            *count = count.saturating_add(1);
            *expiry = until;
            if *count < trigger.threshold {
                return Ok(Vec::new());
            }
            *count = trigger
                .remaining_stacks
                .min(trigger.threshold.saturating_sub(1));
            if trigger.no_refresh
                && self.can_inspect_abnormality(self.game_id(), trigger.abnormality_id)
            {
                return Ok(Vec::new());
            }
            let Some(duration) = self.catalog.abnormality_duration(trigger.abnormality_id) else {
                return Ok(Vec::new());
            };
            (trigger.abnormality_id, duration)
        } else {
            (id, duration_ms)
        };
        let begin = tokio::time::Instant::now();
        let Some(deadline) = begin.checked_add(Duration::from_millis(duration_ms)) else {
            return Ok(Vec::new());
        };
        let refreshed = self
            .abnormalities
            .active
            .insert(id, deadline)
            .is_some_and(|previous| previous > begin);
        // Reapplying a stacking abnormality adds a stack up to its maximum.
        let max_stacks = tera_assets::abnormality_max_stacks(id);
        let stacks = if max_stacks > 1 {
            let level = self.abnormalities.levels.entry(id).or_insert(0);
            *level = if refreshed {
                level.saturating_add(1).min(max_stacks)
            } else {
                1
            };
            *level as i32
        } else {
            0
        };
        self.achievement_events
            .push(crate::achievements::Event::Abnormality(id));
        let shield = self.catalog.abnormality_stats(id).shield;
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.abnormalities.insert(id, deadline);
            // A new or refreshed shield starts with its full pool.
            if shield > 0 {
                player.shields.insert(id, shield);
            }
        }
        let changes_stats = refreshed && stacks > 1;
        let frame = if refreshed {
            S_ABNORMALITY_REFRESH {
                Target: self.game_id(),
                Id: id,
                Duration: duration_ms as i64,
                Stacks: stacks,
            }
            .encode()?
        } else {
            S_ABNORMALITY_BEGIN {
                Target: self.game_id(),
                Source: self.game_id(),
                Id: id,
                Duration: duration_ms as i64,
                Stacks: stacks,
                ..Default::default()
            }
            .encode()?
        };
        self.broadcast_space_except(&frame);
        self.publish_party_buffs()?;
        let mut frames = vec![frame];
        frames.extend(self.schedule_abnormality_ticks(id, begin, refreshed)?);
        if (!refreshed || changes_stats) && self.abnormality_changes_stats(id) {
            frames.extend(self.refresh_stats()?);
        }
        Ok(frames)
    }

    /// Starts the periodic HP/MP effects of abnormality `id`. A refresh keeps the running
    /// schedule; a new abnormality applies its once-only (zero-interval) changes immediately.
    fn schedule_abnormality_ticks(
        &mut self,
        id: u32,
        begin: tokio::time::Instant,
        refreshed: bool,
    ) -> io::Result<Vec<Vec<u8>>> {
        let catalog = self.catalog.clone();
        let ticks = catalog.abnormality_ticks(id);
        if ticks.is_empty() || refreshed {
            return Ok(Vec::new());
        }
        let mut immediate = Vec::new();
        for (index, tick) in ticks.iter().enumerate() {
            if tick.interval_ms == 0 {
                immediate.push(*tick);
            } else {
                self.abnormalities.ticks.insert(
                    (id, index),
                    begin + Duration::from_millis(u64::from(tick.interval_ms)),
                );
            }
        }
        self.apply_ticks(&immediate)
    }

    /// Applies HP and MP changes of periodic effects in one vitals update. HP drains stop at 1:
    /// periodic damage alone never kills the player.
    fn apply_ticks(
        &mut self,
        ticks: &[tera_datacenter::AbnormalityTick],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut vitals = self.vitals();
        if ticks.is_empty() || vitals.hp <= 0 {
            return Ok(Vec::new());
        }
        let heal_received = self.stat_sheet().get(Stat::HealReceived).max(0.0);
        let (_, max_stamina) = self.stamina();
        let before = (vitals.hp, vitals.mp);
        let mut stamina_delta = 0_i32;
        for tick in ticks {
            match tick.resource {
                tera_datacenter::TickResource::Hp => {
                    let mut change = tick.amount(vitals.max_hp);
                    if self.flying() {
                        change = change.max(0);
                    }
                    if change > 0 {
                        change = (change as f64 * heal_received).round() as i64;
                    }
                    vitals.hp = (vitals.hp + change).clamp(1.min(vitals.hp), vitals.max_hp);
                }
                tera_datacenter::TickResource::Mp => {
                    let change = tick.amount(i64::from(vitals.max_mp));
                    vitals.mp =
                        (i64::from(vitals.mp) + change).clamp(0, i64::from(vitals.max_mp)) as i32;
                }
                tera_datacenter::TickResource::Stamina => {
                    let change = tick.amount(i64::from(max_stamina));
                    stamina_delta =
                        stamina_delta.saturating_add(i32::try_from(change).unwrap_or(i32::MAX));
                }
            }
        }
        let mut frames = if (vitals.hp, vitals.mp) != before {
            self.apply_vitals(vitals)?
        } else {
            Vec::new()
        };
        if stamina_delta != 0
            && let Some(frame) = self.change_stamina(stamina_delta)?
        {
            frames.push(frame);
        }
        Ok(frames)
    }

    /// Runs every periodic effect due by now, including a tick that falls exactly on its
    /// abnormality's end, and reschedules it.
    fn run_abnormality_ticks(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        let catalog = self.catalog.clone();
        let mut due = Vec::new();
        let abnormalities = &self.abnormalities.active;
        self.abnormalities.ticks.retain(|&(id, index), next| {
            let Some(&until) = abnormalities.get(&id) else {
                return false;
            };
            let Some(tick) = catalog.abnormality_ticks(id).get(index) else {
                return false;
            };
            let interval = Duration::from_millis(u64::from(tick.interval_ms.max(1)));
            while *next <= now && *next <= until {
                due.push(*tick);
                *next += interval;
            }
            *next <= until
        });
        self.apply_ticks(&due)
    }

    /// Ends the active abnormalities `which` selects, as if they expired now.
    pub fn end_abnormalities(&mut self, which: impl Fn(u32) -> bool) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        self.abnormalities.stacks.retain(|&id, _| !which(id));
        let ids: Vec<u32> = self
            .abnormalities
            .active
            .keys()
            .copied()
            .filter(|&id| which(id))
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            for id in &ids {
                player.abnormalities.insert(*id, now);
            }
        }
        for &id in &ids {
            self.abnormalities.active.insert(id, now);
        }
        self.finish_abnormalities(&ids)
    }

    /// Sends the active abnormalities to the other party members.
    fn publish_party_buffs(&self) -> io::Result<()> {
        let active = self.active_abnormalities();
        self.parties
            .lock()
            .update_buffs(self.character().Id, &active)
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

    pub fn abnormality_deadline(&self) -> Option<tokio::time::Instant> {
        self.abnormalities
            .active
            .values()
            .copied()
            .chain(
                self.abnormalities
                    .stacks
                    .values()
                    .map(|&(_, deadline)| deadline),
            )
            .chain(self.abnormalities.ticks.values().copied())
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

    pub fn expire_abnormalities(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.finish_abnormalities(&[])
    }

    /// Ends the abnormalities whose time is up. Each ended one also
    /// ends the abnormalities it is linked to (effect 264), and one that ran its course, rather
    /// than being `cancelled`, applies its follow-up (effect 223).
    fn finish_abnormalities(&mut self, cancelled: &[u32]) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = self.run_abnormality_ticks()?;
        let now = tokio::time::Instant::now();
        self.abnormalities
            .stacks
            .retain(|_, (_, deadline)| *deadline > now);
        let expired: Vec<u32> = self
            .abnormalities
            .active
            .iter()
            .filter(|&(_, &until)| until <= now)
            .map(|(&id, _)| id)
            .collect();
        frames.reserve(expired.len());
        let refresh = expired.iter().any(|&id| self.abnormality_changes_stats(id));
        if !expired.is_empty()
            && let Some(player) = self.online.lock().players.get_mut(&self.character().Id)
        {
            player.abnormalities.retain(|_, until| now < *until);
            let active = &player.abnormalities;
            player.shields.retain(|id, _| active.contains_key(id));
        }
        let ended = !expired.is_empty();
        let catalog = self.catalog.clone();
        let linked: Vec<u32> = expired
            .iter()
            .flat_map(|&id| catalog.abnormality_ends_with(id))
            .copied()
            .filter(|id| !expired.contains(id))
            .collect();
        let follow_ups: Vec<u32> = expired
            .iter()
            .filter(|id| !cancelled.contains(id))
            .flat_map(|&id| catalog.abnormality_then_apply(id))
            .copied()
            .collect();
        let hp_changes: Vec<tera_datacenter::HpChange> = expired
            .iter()
            .filter(|id| !cancelled.contains(id))
            .filter_map(|&id| catalog.abnormality_hp_on_end(id))
            .collect();
        for id in expired {
            self.abnormalities.active.remove(&id);
            self.abnormalities.levels.remove(&id);
            self.abnormalities
                .ticks
                .retain(|&(tick_id, _), _| tick_id != id);
            let frame = S_ABNORMALITY_END {
                Target: self.game_id(),
                Id: id,
            }
            .encode()?;
            self.broadcast_space_except(&frame);
            frames.push(frame);
        }
        if ended {
            self.publish_party_buffs()?;
        }
        if refresh {
            frames.extend(self.refresh_stats()?);
        }
        if !hp_changes.is_empty() {
            let mut vitals = self.vitals();
            let before_hp = vitals.hp;
            if before_hp > 0 {
                for change in hp_changes {
                    let next = change.apply(vitals.hp, vitals.max_hp);
                    let delta = next - vitals.hp;
                    vitals.hp = if delta < 0 && self.flying() {
                        vitals.hp
                    } else if delta < 0 {
                        vitals.hp - self.damage_guard.limit(-delta, vitals.hp)
                    } else {
                        next
                    };
                }
                if vitals.hp != before_hp {
                    let died = vitals.hp == 0;
                    frames.extend(self.apply_vitals(vitals)?);
                    if died {
                        frames.extend(self.show_death()?);
                    }
                }
            }
        }
        if !linked.is_empty() {
            frames.extend(self.end_abnormalities(|id| linked.contains(&id))?);
        }
        for id in follow_ups {
            if let Some(duration) = catalog.abnormality_duration(id) {
                frames.extend(self.apply_abnormality(id, duration)?);
            }
        }
        Ok(frames)
    }

    /// Shows the character's death to the space and opens the revive panel.
    pub(super) fn show_death(&self) -> io::Result<[Vec<u8>; 2]> {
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
        Ok([life, crate::combat::death_window().encode()?])
    }
}
