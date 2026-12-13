// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

impl NpcRegistry {
    pub fn apply_damage(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        attacker_char_id: i32,
        damage: i64,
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
        let newly_aggroed = !killed && engages && npc.aggro_target != Some(attacker_char_id);
        let mut cancelled_attack = None;
        if killed {
            cancelled_attack = npc.die(now);
        } else if engages {
            npc.aggro_target = Some(attacker_char_id);
            npc.returning = false;
            // The hit reply carries the combat status itself.
            npc.state = super::NpcStatus::Combat;
        }
        let aggro_target_game_id = npc.aggro_target.map_or(0, game_id);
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
            cancelled_attack,
        };
        if applied_damage > 0 {
            self.check_hp_triggers(npc_id);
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
    ) -> Option<Vec<u8>> {
        let duration_ms = self
            .catalog
            .as_deref()
            .and_then(|catalog| catalog.abnormality_duration(id))?;
        let npc = self.npcs.get_mut(&npc_id)?;
        if npc.space != space || !npc.alive {
            return None;
        }
        npc.begin_abnormality(id, duration_ms, source, Instant::now())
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
