// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

impl NpcRegistry {
    #[cfg(test)]
    pub fn apply_damage(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        attacker_char_id: i32,
        damage: i64,
    ) -> Option<DamageResult> {
        self.apply_damage_with_threat(space, npc_id, attacker_char_id, damage, 1.0)
    }

    pub fn apply_damage_with_threat(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        attacker_char_id: i32,
        damage: i64,
        threat_scale: f64,
    ) -> Option<DamageResult> {
        let npc = self.npcs.get_mut(&npc_id)?;
        if npc.space != space || !npc.alive || !npc.can_be_attacked() {
            return None;
        }
        let now = Instant::now();
        // A scripted invincibility (the Argon Predator's argon spike phase) blocks the damage
        // but the hit still draws the NPC's attention.
        let immune = self
            .catalog
            .as_deref()
            .is_some_and(|catalog| npc.immune(now, catalog));
        // Damage-taken abnormalities (vulnerability debuffs, `0` for invulnerability).
        let damage = match self.catalog.as_deref() {
            Some(catalog) => crate::stats::taken(&npc.stat_sheet(now, catalog), damage.max(1)),
            None => damage.max(1),
        };
        let applied_damage = if immune { 0 } else { damage.min(npc.hp) };
        npc.last_player_attacker = Some(attacker_char_id);
        npc.hp -= applied_damage;
        let killed = npc.hp == 0;
        // Ambient spawns are only non-aggressive: like any monster without
        // `isAggressiveMonster`, they fight back once attacked.
        let engages = !debug_passive(npc.template.key);
        let prev_aggro = npc.aggro_target;
        let mut cancelled_attack = None;
        if killed {
            cancelled_attack = npc.die(now);
        } else if engages {
            let added_threat = (applied_damage.max(1) as f64) * threat_scale.max(0.0);
            let entry = npc.threat.entry(attacker_char_id).or_insert(0.0);
            *entry += added_threat;
            let attacker_threat = *entry;
            let current_threat = npc
                .aggro_target
                .and_then(|id| npc.threat.get(&id).copied())
                .unwrap_or(0.0);
            if npc.aggro_target.is_none()
                || npc.aggro_target == Some(attacker_char_id)
                || attacker_threat > current_threat * 1.1
            {
                npc.aggro_target = Some(attacker_char_id);
            }
            if !npc.is_enraged(now) && applied_damage > 0 && npc.max_hp >= 100 {
                npc.enrage_damage = npc.enrage_damage.saturating_add(applied_damage);
                let threshold = (npc.max_hp / 10).max(1);
                if npc.enrage_damage >= threshold {
                    npc.enrage_damage = 0;
                    npc.enraged_until = Some(now + Duration::from_secs(36));
                }
            }
            npc.returning = false;
            // The hit reply carries the combat status itself.
            npc.state = super::NpcStatus::Combat;
        }
        let newly_aggroed = !killed
            && engages
            && npc.aggro_target == Some(attacker_char_id)
            && prev_aggro != Some(attacker_char_id);
        let aggro_target_game_id = npc.aggro_target.map_or(0, game_id);
        let (enraged, remaining_enrage_ms) = npc.enrage_status(now);
        let result = DamageResult {
            npc_id,
            template: npc.template.clone(),
            xyz: npc.xyz,
            hp: npc.hp,
            max_hp: npc.max_hp,
            applied_damage,
            killed,
            newly_aggroed,
            aggro_target_game_id,
            enraged,
            remaining_enrage_ms,
            cancelled_attack,
        };
        let event_territory = npc.event_territory;
        let coop_origin = (newly_aggroed && !npc.template.is_villager)
            .then_some((npc.template.key.hunting_zone_id, npc.xyz));
        if applied_damage > 0 {
            self.check_hp_triggers(npc_id);
        }
        if killed && let Some(territory_id) = event_territory {
            self.check_eliminate_trigger(space, territory_id);
        }
        if let Some((hz, origin)) = coop_origin {
            // Aggro cooperation: nearby idle monsters of the same hunting zone join the fight.
            const COOP_RADIUS_SQ: f32 = 250.0 * 250.0;
            for other in self.npcs.values_mut() {
                if other.game_id != npc_id
                    && other.space == space
                    && other.alive
                    && !other.template.is_villager
                    && !other.passive
                    && !other.returning
                    && other.aggro_target.is_none()
                    && other.template.key.hunting_zone_id == hz
                    && !debug_passive(other.template.key)
                    && dist_sq_2d(other.xyz, origin) <= COOP_RADIUS_SQ
                {
                    other.aggro_target = Some(attacker_char_id);
                    other.threat.entry(attacker_char_id).or_insert(1.0);
                    other.state = super::NpcStatus::Combat;
                }
            }
        }
        self.forget_if_scripted(npc_id);
        Some(result)
    }

    /// Applies a skill's abnormality to a living NPC and returns the frame its viewers need;
    /// `None` when the NPC is gone or the abnormality has no duration.
    pub fn apply_skill_abnormality(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        id: u32,
        source: u64,
        caster_stats: Option<&crate::stat_sheet::StatSheet>,
    ) -> Option<Vec<u8>> {
        let catalog = self.catalog.clone();
        let duration_ms = catalog
            .as_deref()
            .and_then(|catalog| catalog.abnormality_duration(id))?;
        let npc = self.npcs.get_mut(&npc_id)?;
        if npc.space != space || !npc.alive {
            return None;
        }
        npc.begin_abnormality(
            id,
            duration_ms,
            source,
            Instant::now(),
            catalog.as_deref(),
            caster_stats,
        )
    }

    pub fn is_airborne(&self, space: WorldSpace, npc_id: u64) -> bool {
        let now = Instant::now();
        self.npcs.get(&npc_id).is_some_and(|npc| {
            npc.space == space
                && npc.alive
                && npc.air_reaction_until.is_some_and(|until| until > now)
        })
    }

    /// Adds `amount` weak-point (runemark) stacks for `attacker_char_id`, capped at 7.
    /// Returns `(previous_stacks, current_stacks)` when the NPC is alive in `space`.
    pub fn add_weak_points(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        attacker_char_id: i32,
        amount: u32,
    ) -> Option<(u32, u32)> {
        if amount == 0 {
            return None;
        }
        let npc = self.npcs.get_mut(&npc_id)?;
        if npc.space != space || !npc.alive {
            return None;
        }
        let entry = npc.weak_points.entry(attacker_char_id).or_insert(0);
        let before = *entry;
        let next = before.saturating_add(amount).min(7);
        *entry = next;
        Some((before, next))
    }

    /// Consumes all weak-point (runemark) stacks for `attacker_char_id` on `npc_id`.
    pub fn consume_weak_points(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        attacker_char_id: i32,
    ) -> u32 {
        let Some(npc) = self.npcs.get_mut(&npc_id) else {
            return 0;
        };
        if npc.space != space || !npc.alive {
            return 0;
        }
        npc.weak_points.remove(&attacker_char_id).unwrap_or(0)
    }

    pub fn apply_air_reaction(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        attacker_xyz: [f32; 3],
        rule: tera_assets::SkillAirReaction,
    ) -> Option<AppliedAirReaction> {
        let npc = self.npcs.get_mut(&npc_id)?;
        if npc.space != space || !npc.alive || !npc.can_be_attacked() {
            return None;
        }
        let reaction_id = tera_assets::npc_air_reaction_id(
            npc.template.key.hunting_zone_id,
            npc.template.key.template_id,
        )?;
        let now = Instant::now();
        let was_airborne = npc.air_reaction_until.is_some_and(|until| until > now);
        if !was_airborne && !rule.can_start {
            return None;
        }
        let duration_ms = if was_airborne {
            rule.duration_ms
        } else {
            rule.first_duration_ms
        };
        let hold_ms = if duration_ms > 0 { duration_ms } else { 150 };
        npc.active_attack = None;
        npc.air_reaction_until = Some(now + Duration::from_millis(u64::from(hold_ms)));
        let dx = attacker_xyz[0] - npc.xyz[0];
        let dy = attacker_xyz[1] - npc.xyz[1];
        let reaction_heading = if dx * dx + dy * dy > 1.0 {
            (dy.atan2(dx) * (32_768.0 / PI)).round() as i16
        } else {
            npc.heading
        };
        npc.heading = reaction_heading;
        self.next_hit_id = self.next_hit_id.wrapping_add(1).max(1);
        Some(AppliedAirReaction {
            reaction_skill_id: (1u64 << 32) | (2u64 << 28) | u64::from(reaction_id),
            reaction_id: self.next_hit_id,
            reaction_xyz: npc.xyz,
            reaction_heading,
            chain: was_airborne,
        })
    }
}
