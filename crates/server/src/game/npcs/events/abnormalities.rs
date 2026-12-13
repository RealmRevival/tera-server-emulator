// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

impl SpawnedNpc {
    /// Holds an abnormality that blocks damage (`Immunity`).
    pub(in crate::game::npcs) fn immune(&self, now: Instant, catalog: &RuntimeCatalog) -> bool {
        self.abnormalities.iter().any(|&(id, until)| {
            until > now && catalog.abnormality_has_effect(id, AbnormalityEffectType::Immunity)
        })
    }

    /// What the abnormalities running at `now` allow.
    pub(in crate::game::npcs) fn current_effects(
        &self,
        now: Instant,
        catalog: &RuntimeCatalog,
    ) -> NpcEffects {
        let running = || {
            self.abnormalities
                .iter()
                .filter(move |&&(_, until)| until > now)
                .map(|&(id, _)| id)
        };
        NpcEffects {
            stunned: running()
                .any(|id| catalog.abnormality_has_effect(id, AbnormalityEffectType::Stun)),
            silenced: running().any(|id| catalog.abnormality_blocks_skill(id, &[])),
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
        let resolved: Vec<tera_datacenter::StatEffect> = self
            .abnormalities
            .iter()
            .filter(|&&(_, until)| until > now)
            .flat_map(|&(id, _)| {
                self.abnormality_overrides
                    .get(&id)
                    .map_or_else(|| catalog.abnormality_stat_effects(id), Vec::as_slice)
                    .iter()
                    .copied()
            })
            .collect();
        sheet.apply(resolved.iter().map(|effect| (effect, 1)));
        sheet
    }

    /// Starts or refreshes abnormality `id`; returns the frame the viewers need.
    pub(in crate::game::npcs) fn begin_abnormality(
        &mut self,
        id: u32,
        duration_ms: u64,
        source: u64,
        now: Instant,
        catalog: Option<&RuntimeCatalog>,
        caster_stats: Option<&StatSheet>,
    ) -> Option<Vec<u8>> {
        let refreshed = self.abnormalities.iter().any(|&(known, _)| known == id);
        self.abnormalities.retain(|&(known, _)| known != id);
        self.abnormalities
            .push((id, now + Duration::from_millis(duration_ms)));
        if let Some(catalog) = catalog {
            if let Some(caster) = caster_stats {
                let raw = catalog.abnormality_stat_effects(id);
                if raw.iter().any(|e| e.stat_link.is_some()) {
                    self.abnormality_overrides
                        .insert(id, raw.iter().map(|&e| caster.resolve_effect(e)).collect());
                }
            }
            if !refreshed {
                for (index, tick) in catalog.abnormality_ticks(id).iter().enumerate() {
                    if tick.resource == tera_datacenter::TickResource::Hp {
                        let due = now + Duration::from_millis(u64::from(tick.interval_ms));
                        self.abnormality_ticks.insert((id, index), due);
                    }
                }
            }
        }
        let frame = if refreshed {
            S_ABNORMALITY_REFRESH {
                Target: self.game_id,
                Id: id,
                Duration: duration_ms as i64,
                ..Default::default()
            }
            .encode()
        } else {
            S_ABNORMALITY_BEGIN {
                Target: self.game_id,
                Source: source,
                Id: id,
                Duration: duration_ms as i64,
                ..Default::default()
            }
            .encode()
        };
        frame.ok()
    }

    /// Runs due periodic HP ticks, ends expired abnormalities and tells the viewers. Each ended
    /// abnormality also ends its linked ones (effect 264), applies its follow-up (effect 223)
    /// and its HP change (effect 221). Returns whether any HP change left the NPC without HP.
    pub(in crate::game::npcs) fn expire_abnormalities(
        &mut self,
        online: &Online,
        now: Instant,
        catalog: Option<&RuntimeCatalog>,
    ) -> bool {
        let before = self.hp;
        if let Some(catalog) = catalog
            && !self.abnormality_ticks.is_empty()
        {
            let immune = self.immune(now, catalog);
            let sheet = self.stat_sheet(now, catalog);
            let heal_received = sheet.get(crate::stat_sheet::Stat::HealReceived).max(0.0);
            let damage_taken = sheet.get(crate::stat_sheet::Stat::DamageTaken).max(0.0);
            let mut due_delta = 0_i64;
            let abnormalities = &self.abnormalities;
            let max_hp = self.max_hp;
            self.abnormality_ticks.retain(|&(id, index), next| {
                let Some(&(_, until)) = abnormalities.iter().find(|&&(known, _)| known == id)
                else {
                    return false;
                };
                let Some(tick) = catalog.abnormality_ticks(id).get(index) else {
                    return false;
                };
                if tick.interval_ms == 0 {
                    if *next <= now {
                        let raw = tick.amount(max_hp);
                        let delta = if raw > 0 {
                            (raw as f64 * heal_received).round() as i64
                        } else if immune {
                            0
                        } else {
                            (raw as f64 * damage_taken).round() as i64
                        };
                        due_delta = due_delta.saturating_add(delta);
                    }
                    return false;
                }
                let interval = Duration::from_millis(u64::from(tick.interval_ms));
                while *next <= now && *next <= until {
                    let raw = tick.amount(max_hp);
                    let delta = if raw > 0 {
                        (raw as f64 * heal_received).round() as i64
                    } else if immune {
                        0
                    } else {
                        (raw as f64 * damage_taken).round() as i64
                    };
                    due_delta = due_delta.saturating_add(delta);
                    *next += interval;
                }
                *next <= until
            });
            if due_delta != 0 {
                self.hp = self.hp.saturating_add(due_delta).clamp(0, self.max_hp);
            }
        }
        let mut ended = Vec::new();
        self.abnormalities.retain(|&(id, until)| {
            let keep = until > now;
            if !keep {
                ended.push(id);
            }
            keep
        });
        let Some(catalog) = catalog else {
            for id in ended {
                self.abnormality_ticks
                    .retain(|&(tick_id, _), _| tick_id != id);
                self.send_abnormality_end(online, id);
            }
            return false;
        };
        for change in ended
            .iter()
            .filter_map(|&id| catalog.abnormality_hp_on_end(id))
        {
            self.hp = change.apply(self.hp, self.max_hp);
        }
        if self.hp != before
            && self.hp > 0
            && let Ok(frame) = (S_CREATURE_CHANGE_HP {
                CurHp: self.hp,
                MaxHp: self.max_hp,
                Diff: self.hp - before,
                Target: self.game_id,
                Source: self.game_id,
                ..Default::default()
            })
            .encode()
        {
            self.broadcast(online, &frame);
        }
        let linked: Vec<u32> = ended
            .iter()
            .flat_map(|&id| catalog.abnormality_ends_with(id))
            .copied()
            .filter(|id| self.abnormalities.iter().any(|&(known, _)| known == *id))
            .collect();
        self.abnormalities.retain(|(id, _)| !linked.contains(id));
        let follow_ups: Vec<u32> = ended
            .iter()
            .flat_map(|&id| catalog.abnormality_then_apply(id))
            .copied()
            .collect();
        for id in ended.into_iter().chain(linked) {
            self.abnormality_ticks
                .retain(|&(tick_id, _), _| tick_id != id);
            self.abnormality_overrides.remove(&id);
            self.send_abnormality_end(online, id);
        }
        for id in follow_ups {
            if let Some(duration) = catalog.abnormality_duration(id)
                && let Some(frame) =
                    self.begin_abnormality(id, duration, self.game_id, now, Some(catalog), None)
            {
                self.broadcast(online, &frame);
            }
        }
        self.hp == 0 && before > 0
    }

    pub(super) fn send_abnormality_end(&self, online: &Online, id: u32) {
        if let Ok(frame) = (S_ABNORMALITY_END {
            Target: self.game_id,
            Id: id,
        })
        .encode()
        {
            self.broadcast(online, &frame);
        }
    }
}
