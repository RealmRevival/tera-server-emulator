// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::game::landing::{self, Verdict};

/// An abnormality a player's hit puts on an NPC.
#[derive(Clone, Copy)]
pub struct SkillAbnormality<'a> {
    pub id: u32,
    /// How it lands, and the factor for the number of targets; `None` lands without a roll.
    pub landing: Option<(tera_datacenter::AbnormalityLanding, f64)>,
    pub strength: [f64; 4],
    pub shift: landing::Shift,
    /// Game ID of the caster.
    pub source: u64,
    pub caster_stats: Option<&'a crate::stat_sheet::StatSheet>,
    pub duration_scale: f64,
    /// Multiplier of its stat changes and HP over time.
    pub strength_scale: f64,
}

/// What became of an abnormality.
#[derive(Default)]
pub struct Landed {
    /// What its viewers need; none when it did not begin.
    pub frames: Vec<Vec<u8>>,
    /// What the caster is told when it failed.
    pub notice: Option<Vec<u8>>,
}

impl SpawnedNpc {
    /// What `damage` becomes with the abnormalities that change the damage this NPC takes.
    pub(super) fn damage_taken(
        &self,
        damage: i64,
        categories: &[i32],
        now: Instant,
        catalog: &RuntimeCatalog,
    ) -> i64 {
        let contact = crate::skill_effects::Contact {
            categories,
            other: None,
        };
        let taken = crate::skill_effects::damage_taken(&self.skill_effects(now, catalog), contact);
        crate::stats::scaled(damage.max(1), taken)
    }

    /// Strength of the reactions its hits cause.
    pub(super) fn reaction_strength(&self, catalog: &RuntimeCatalog) -> f64 {
        self.stat_sheet(Instant::now(), catalog)
            .get(crate::stat_sheet::Stat::Impact)
    }

    fn judge_landing(
        &self,
        catalog: &RuntimeCatalog,
        attempt: &landing::Attempt,
        now: Instant,
        roll: &mut impl crate::damage::Roll,
    ) -> Verdict {
        let key = self.template.key;
        let own = tera_assets::npc_reaction_stats(key.hunting_zone_id, key.template_id);
        let mut resistance = landing::resistances(
            &self.stat_sheet(now, catalog),
            own.abnormality_resistance[3],
        );
        if let Some(attack) = &self.active_attack {
            let guard = attack.guard(key);
            if guard.resists_at(attack.skill_time(now) as i64) {
                for (resistance, added) in resistance.iter_mut().zip(guard.abnormality_resistance) {
                    *resistance += added;
                }
            }
        }
        let running: Vec<u32> = self.running(now).collect();
        let kind = catalog.abnormality_stats(attempt.id).kind;
        landing::judge(
            catalog,
            attempt,
            &landing::Target {
                size: Some(self.template.size),
                resistance,
                repeat: self.repeat_resistance(kind, now),
                received: 1.0,
                running: &running,
                immunity: self.immunity(now, catalog),
                immune_categories: &own.immune_categories,
                knocked_down: self.is_down(now),
            },
            roll,
        )
    }
}

impl NpcRegistry {
    #[cfg(test)]
    pub fn apply_damage(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        attacker_char_id: i32,
        damage: i64,
    ) -> Option<DamageResult> {
        let source = AggroSource {
            char_id: attacker_char_id,
            party: None,
            xyz: [f32::NAN; 3],
            skill_categories: &[],
            scale: 1.0,
            effect: None,
        };
        self.apply_attack_damage(space, npc_id, &source, damage)
    }

    /// Applies a player's hit: damage, the weighted aggro of the attack and anger.
    pub fn apply_attack_damage(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        source: &AggroSource<'_>,
        damage: i64,
    ) -> Option<DamageResult> {
        self.apply_attack(space, npc_id, source, Some(damage))
    }

    /// Applies a targeting without attack power (Battle Cry, Infuriate): only the skill's own
    /// aggro, taunt and anger, with no damage and no minimum hit. `None` when the skill has no
    /// aggro effect, so the targeting leaves the NPC alone.
    pub fn apply_attack_threat(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        source: &AggroSource<'_>,
    ) -> Option<DamageResult> {
        source.effect?;
        self.apply_attack(space, npc_id, source, None)
    }

    /// Takes off an NPC what `removal` of `player` covers; returns the frames for its viewers.
    pub fn strip(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        removal: tera_assets::Removal,
        player: u64,
    ) -> Vec<Vec<u8>> {
        let Some(catalog) = self.catalog.clone() else {
            return Vec::new();
        };
        let npc = self.npcs.get_mut(&npc_id);
        match npc.filter(|npc| npc.space == space && npc.alive) {
            Some(npc) => {
                let by = super::events::Applied {
                    catalog: &catalog,
                    now: Instant::now(),
                    source: player,
                    caster: None,
                    strength: 1.0,
                };
                npc.take_off(removal, by)
            }
            None => Vec::new(),
        }
    }

    /// Whether every attack on this NPC misses now.
    pub fn is_missed(&self, space: WorldSpace, npc_id: u64) -> bool {
        let npc = self.npcs.get(&npc_id).filter(|npc| npc.space == space);
        npc.zip(self.catalog.as_deref())
            .is_some_and(|(npc, catalog)| npc.immunity(Instant::now(), catalog).ignores_attacks())
    }

    fn apply_attack(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        source: &AggroSource<'_>,
        damage: Option<i64>,
    ) -> Option<DamageResult> {
        let attacker_char_id = source.char_id;
        let npc = self.npcs.get_mut(&npc_id)?;
        if npc.space != space || !npc.alive || !npc.can_be_attacked() || npc.untouchable {
            return None;
        }
        let now = Instant::now();
        // Some immunities ignore the whole attack, also one without power. Others (the Argon Predator's argon spike
        // phase) lose no HP, but the hit still draws the NPC's attention.
        let immunity = self
            .catalog
            .as_deref()
            .map_or_else(Default::default, |catalog| npc.immunity(now, catalog));
        if immunity.ignores_attacks() {
            return None;
        }
        // Damage-taken abnormalities (vulnerability debuffs, `0` for invulnerability).
        let damage = damage.map(|damage| {
            self.catalog.as_deref().map_or(damage.max(1), |catalog| {
                npc.damage_taken(damage, source.skill_categories, now, catalog)
            })
        });
        // An immunity spares the HP, not the shield. Such a hit lands, like one the shield
        // absorbs whole; one without any damage does not.
        let landed = damage.is_some_and(|damage| damage > 0);
        let left = damage.map_or(0, |damage| npc.absorb(damage));
        // An open part takes the strike in place of the boss.
        let (part_damage, broken) = npc.strike_part(left, source.xyz).unwrap_or_default();
        let left = left - part_damage;
        let applied_damage = if immunity.blocks_hit_damage() {
            0
        } else {
            left.min(npc.hp)
        };
        // What it carries at the blow decides, so before a killed one loses all of it.
        let points = npc.mission.map(|mission| {
            let catalog = self.catalog.as_deref();
            let rates = catalog.into_iter().flat_map(|catalog| {
                npc.running(now)
                    .filter_map(|id| catalog.abnormality_mission_rate(id))
            });
            (mission, rates.product::<f64>())
        });
        npc.last_player_attacker = Some(attacker_char_id);
        npc.hp -= applied_damage;
        if applied_damage > 0 {
            npc.tally
                .strike(attacker_char_id, source.party, applied_damage);
        }
        let killed = npc.hp == 0;
        // Ambient spawns are only non-aggressive: like any monster without
        // `isAggressiveMonster`, they fight back once attacked.
        let engages =
            !debug_passive(npc.template.key) && !self.unnoticed.contains(&attacker_char_id);
        let prev_aggro = npc.aggro_target;
        let mut cancelled_attack = None;
        if killed {
            cancelled_attack = npc.die(now);
        } else if let Some(catalog) = self.catalog.as_deref() {
            npc.struck(source.skill_categories, applied_damage, now, catalog);
        }
        if !killed && engages {
            // Periodic damage adds its damage both as aggro
            // and as anger.
            let flat = source.effect.map_or(0.0, |effect| effect.aggro);
            if damage.is_some() {
                let hurt = (applied_damage + part_damage).max(1);
                npc.add_attack_aggro(source, hurt as f64 + flat, now);
                npc.add_anger(applied_damage, now);
                npc.combat_ai.record_damaged(now, applied_damage);
            } else if flat > 0.0 {
                npc.add_attack_aggro(source, flat, now);
            }
            if let Some(effect) = source.effect {
                npc.apply_skill_aggro(attacker_char_id, effect, now);
            }
            // The hit reply carries the combat status itself.
            npc.leave_peace();
            npc.state = super::NpcStatus::Combat;
            npc.in_fight = true;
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
            part_damage,
            landed,
            killed,
            lingers: npc.last_act.is_some(),
            newly_aggroed,
            aggro_target_game_id,
            enraged,
            remaining_enrage_ms,
            cancelled_attack,
            tally: if killed {
                std::mem::take(&mut npc.tally)
            } else {
                Default::default()
            },
            encore: npc.encore.is_some(),
        };
        let (event_territory, npc_key) = (npc.event_territory, npc.template.key);
        let event_party = npc.event_party;
        self.events.broken_parts.extend(broken);
        if applied_damage > 0 {
            if let Some((mission, rate)) = points {
                let left = result.hp.max(0) as f64 / result.max_hp.max(1) as f64;
                let blow = (attacker_char_id, applied_damage, rate);
                self.missions.struck((mission, npc_key), blow, left);
            }
            self.check_hp_triggers(npc_id);
        }
        if killed {
            self.on_npc_death(space, npc_id, npc_key, event_territory, event_party);
            self.note_fallen(npc_id);
        }
        self.forget_if_scripted(npc_id);
        Some(result)
    }

    /// Puts abnormality `id` on an NPC without a roll.
    #[cfg(test)]
    pub fn put_abnormality(&mut self, space: WorldSpace, npc_id: u64, id: u32) -> Vec<Vec<u8>> {
        let skill = SkillAbnormality {
            id,
            landing: None,
            strength: [0.0; 4],
            shift: Default::default(),
            source: 1,
            caster_stats: None,
            duration_scale: 1.0,
            strength_scale: 1.0,
        };
        self.apply_skill_abnormality(space, npc_id, &skill, &mut crate::damage::SplitMix(1))
            .frames
    }

    /// Puts a skill's abnormality on a living NPC, if it lands.
    pub fn apply_skill_abnormality(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        skill: &SkillAbnormality<'_>,
        roll: &mut impl crate::damage::Roll,
    ) -> Landed {
        let mut landed = Landed::default();
        let id = skill.id;
        let summoner = self.npcs.get(&skill.source);
        let summoner = summoner.and_then(|npc| Some(npc.player_owner.as_ref()?.char_id));
        let Some(catalog) = self.catalog.clone() else {
            return landed;
        };
        let (Some(duration_ms), Some(npc)) = (
            catalog.abnormality_duration(id),
            self.npcs
                .get_mut(&npc_id)
                .filter(|npc| npc.space == space && npc.alive),
        ) else {
            return landed;
        };
        let now = Instant::now();
        let mut scale = skill.duration_scale;
        if let Some((landing, crowd)) = skill.landing {
            let attempt = landing::Attempt {
                id,
                landing,
                strength: skill.strength,
                shift: skill.shift,
                crowd,
                breaks_immunity: false,
            };
            match npc.judge_landing(&catalog, &attempt, now, roll) {
                Verdict::Lands(time) => scale *= time,
                Verdict::Fails(reason) => {
                    landed.notice =
                        reason.and_then(|reason| landing::failure_notice(npc_id, id, reason));
                    return landed;
                }
            }
        } else if npc.immunity(now, &catalog).refuses(&catalog, id) {
            return landed;
        }
        let by = super::events::Applied {
            catalog: &catalog,
            now,
            source: skill.source,
            caster: skill.caster_stats,
            strength: skill.strength_scale,
        };
        landed.frames = npc.apply_abnormality(
            id,
            crate::abnormality_rules::stretched(duration_ms, scale),
            by,
        );
        if let Some(player) = summoner {
            npc.owe_to(skill.source, player);
        }
        landed
    }

    /// Whether a stun holds the NPC.
    pub fn is_stunned(&self, space: WorldSpace, npc_id: u64, catalog: &RuntimeCatalog) -> bool {
        self.npcs.get(&npc_id).is_some_and(|npc| {
            npc.space == space && npc.alive && npc.current_effects(Instant::now(), catalog).stunned
        })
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
        let air_info = tera_assets::npc_air_reaction(
            npc.template.key.hunting_zone_id,
            npc.template.key.template_id,
        )?;
        let now = Instant::now();
        if self
            .catalog
            .as_deref()
            .is_some_and(|catalog| npc.immunity(now, catalog).blocks_reactions())
        {
            return None;
        }
        let was_airborne = npc.air_reaction.is_some_and(|air| air.is_airborne(now));
        if !was_airborne && !rule.can_start {
            return None;
        }
        let duration_ms = if was_airborne {
            rule.duration_ms
        } else {
            rule.first_duration_ms
        };
        let hold_ms = if duration_ms > 0 { duration_ms } else { 150 };
        let stand_up_ms = air_info.stand_up_ms;
        npc.combat_ai.cut_chain();
        npc.drop_attack();
        npc.reaction = None;
        if let Some(catalog) = self.catalog.as_deref() {
            npc.reaction_began(tera_assets::AIRBORNE, now, catalog);
        }
        let dx = attacker_xyz[0] - npc.xyz[0];
        let dy = attacker_xyz[1] - npc.xyz[1];
        let angle = if dx * dx + dy * dy > 1.0 {
            dy.atan2(dx)
        } else {
            f32::from(npc.heading) * (PI / 32_768.0)
        };
        let reaction_heading = if dx * dx + dy * dy > 1.0 {
            (angle * (32_768.0 / PI)).round() as i16
        } else {
            npc.heading
        };
        let push = rule.distance as f32;
        let dest_xyz = [
            npc.xyz[0] - angle.cos() * push,
            npc.xyz[1] - angle.sin() * push,
            npc.xyz[2],
        ];
        let airborne_until = now + Duration::from_millis(u64::from(hold_ms));
        let standing_until = airborne_until + Duration::from_millis(u64::from(stand_up_ms));
        npc.air_reaction = Some(super::AirReactionState {
            airborne_until,
            standing_until,
            dest_xyz,
            landed: false,
        });
        npc.heading = reaction_heading;
        let home = (npc.home(), npc.leash_sq());
        let (from, body, zone) = (
            npc.xyz,
            Self::npc_displacement_body(npc),
            npc.space.zone_id(),
        );
        // The landing is settled at once: the throw stops
        // at object NPCs and at the leash, and walks without the falling check, so it may go over a
        // ledge.
        let landing = super::reactions::within_leash(home, from, dest_xyz, |to| {
            let stopped = self.stop_at_obstacles(space, Some(npc_id), body, from, to);
            crate::game::terrain::walk_reachable(zone, from, stopped, false).end
        });
        if let Some(air) = self
            .npcs
            .get_mut(&npc_id)
            .and_then(|npc| npc.air_reaction.as_mut())
        {
            air.dest_xyz = landing;
        }
        self.next_hit_id = self.next_hit_id.wrapping_add(1).max(1);
        Some(AppliedAirReaction {
            reaction_skill_id: (1u64 << 32) | (2u64 << 28) | u64::from(air_info.reaction_id),
            reaction_id: self.next_hit_id,
            reaction_xyz: from,
            reaction_heading,
            chain: was_airborne,
        })
    }
}
