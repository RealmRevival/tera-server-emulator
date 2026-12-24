// SPDX-License-Identifier: AGPL-3.0-only
//! NPC attack selection, stage motion planning, chase-stop broadcast, and initial
//! `S_ACTION_STAGE` dispatch.

use super::*;

impl SpawnedNpc {
    pub(in crate::game::npcs) fn start_attack(
        &mut self,
        (online, npc_index, catalog): (
            &Online,
            &crate::npcs::fights::NpcIndex,
            Option<&tera_datacenter::RuntimeCatalog>,
        ),
        now: Instant,
        target: (i32, Option<u64>, [f32; 3]),
        ranges: (f32, f32),
        scheduler: (&mut u32, &mut Option<BinaryHeap<Reverse<ImpactDeadline>>>),
        fallback_usage: &Usage,
    ) -> bool {
        let ordered = self.ordered.take();
        if ordered.is_none() && (self.effects.silenced || self.ai_off) {
            return false;
        }
        let (target_id, target_npc, target_xyz) = target;
        let (dist, attack_range) = ranges;
        let (next_action_id, impact_deadlines) = scheduler;
        // A linked work follows the previous one at once, and
        // a short-term trigger interrupts the pause between attacks.
        let player = online.players.get(&target_id);
        let target = crate::npcs::combat_ai::TargetView::new(
            self.xyz,
            target_xyz,
            dist,
            player.map(|p| p.class),
        )
        .of(target_id)
        .with_health(player.map_or(0, |p| p.hp), player.map_or(0, |p| p.max_hp));
        let candidates = self.hate_list_views(online);
        let world = crate::npcs::combat_ai::AiWorld {
            online: Some(online),
            npcs: Some(npc_index),
            territories: catalog.map(|catalog| catalog.combat.dungeon_events()),
            catalog,
        };
        let ground = crate::npcs::dist_sq_2d(self.xyz, target_xyz).sqrt();
        let arrived = self.combat_ai.arrive(ground, now);
        if ordered.is_none() && self.combat_ai.approach.is_some() {
            // No trigger comes between: many order a step back, and it would never get there.
            return false;
        }
        if ordered.is_none()
            && arrived.is_none()
            && self.next_attack_at.is_some_and(|at| now < at)
            && !self.combat_ai.has_queued()
            && !self.fire_trigger(target, &candidates, world, now)
        {
            return true;
        }
        let last = match self.last_act {
            Some(crate::npcs::LastAct::Due(skill)) => Some(skill),
            _ => None,
        };
        let chosen = match last
            .or(ordered)
            .or(self.repeated_skill.map(|(skill, _)| skill))
            .or(arrived)
        {
            Some(skill) => Chosen::Act(NpcAiAction::Skill(skill)),
            None => self.choose_work_for(target, &candidates, world, now),
        };
        // A target selector aims this work at another player of the hate list.
        let (target_id, target_npc, target_xyz, dist) = match self.combat_ai.aimed.take() {
            Some(aimed) => (aimed.char_id, aimed.npc, aimed.xyz, aimed.distance),
            None => (target_id, target_npc, target_xyz, dist),
        };
        let missing_skill = match &chosen {
            Chosen::Act(NpcAiAction::Skill(id)) => Some(*id),
            _ => None,
        };
        let chosen_skill = match chosen {
            Chosen::Act(NpcAiAction::Flee(distance)) => {
                self.start_flight(distance);
                return true;
            }
            Chosen::Act(NpcAiAction::Social(social_id)) => {
                if let Ok(frame) = (S_SOCIAL {
                    Target: self.game_id,
                    Animation: social_id,
                    ..Default::default()
                })
                .encode()
                {
                    self.broadcast(online, &frame);
                }
                return true;
            }
            Chosen::Act(NpcAiAction::Rotate(id)) => {
                self.play_rotation(online, id, target_xyz, now);
                return true;
            }
            Chosen::Act(
                NpcAiAction::Move(_)
                | NpcAiAction::Walk(_)
                | NpcAiAction::Event(_)
                | NpcAiAction::Spawn(_),
            ) => return true,
            Chosen::Act(NpcAiAction::Skill(id)) => {
                self.attack_skills.iter().find(|skill| skill.skill_id == id)
            }
            Chosen::Wait | Chosen::Approach => return false,
            Chosen::Pause => return true,
            Chosen::Rules => {
                self.select_attack(dist, attack_range, player.map(|player| player.max_hp))
            }
        };
        // The client knows no other attacks than the authored ones, and one it does not know
        // crashes it: an NPC without any (a training dummy) stands still.
        let Some(skill) = chosen_skill else {
            if let Some(skill_id) = missing_skill {
                fallback_usage.record(Fallback::NpcAttack {
                    hunting_zone_id: self.template.key.hunting_zone_id,
                    template_id: self.template.key.template_id,
                    skill_id,
                    reason: NpcReason::MissingAttackDefinition,
                });
                self.combat_ai.finish_work();
            }
            return true;
        };
        let raw_skill_id = skill.skill_id;
        let record_fallback = |reason| {
            fallback_usage.record(Fallback::NpcAttack {
                hunting_zone_id: self.template.key.hunting_zone_id,
                template_id: self.template.key.template_id,
                skill_id: raw_skill_id,
                reason,
            })
        };
        if skill.fallbacks.range && !skill.motion_only {
            record_fallback(NpcReason::MissingAttackRange);
        }
        // The pace is fixed here: a later debuff slows the next skill.
        let key = self.template.key.skill_lender();
        let keeps_pace =
            tera_assets::npc_skill_keeps_pace(key.hunting_zone_id, key.template_id, raw_skill_id);
        let speed = if keeps_pace && !self.effects.paces_every_skill {
            1.0
        } else {
            self.effects.attack_speed
        };
        let paced = |ms: u64| (ms as f32 / speed).round() as u64;
        let attacker = crate::damage::Attacker::npc(
            self.template.key.hunting_zone_id,
            self.template.key.template_id,
            self.template.level,
            self.template.attack,
            self.template.elite,
        );
        let npc_gid = self.game_id;
        let npc_xyz = self.xyz;
        let npc_heading = self.heading;
        let npc_hz = u64::from(self.template.key.hunting_zone_id);
        let skill_id = (1u64 << 32)
            | (1u64 << 28)
            | ((npc_hz & 0xFFF) << 16)
            | (u64::from(raw_skill_id) & 0xFFFF);
        let target_gid = target_npc.unwrap_or_else(|| game_id(target_id));
        let body = target_npc.and_then(|id| npc_index.get(&id));
        let areas_at = areas_place(skill, self.space.zone_id(), npc_xyz, target_xyz);
        let aim = projectiles::middle(body.map_or_else(|| player_body(target_xyz), |it| it.body));
        let gap =
            self.body().radius + body.map_or(super::super::PLAYER_BODY.0, |it| it.body.radius);
        // Every authored stage is played in order; later stages start when the previous
        // stage's duration has elapsed (a jump's landing is its own stage).
        // Each stage resolves its root motion independently, matching `Skill::StageProcessOnTick`.
        let mut stages: Vec<(Duration, [f32; 3], Vec<ActionStageAnimSeq>)> = Vec::new();
        let mut motion = vec![(now, npc_xyz)];
        let mut stage_offset = Duration::ZERO;
        let mut stage_xyz = npc_xyz;
        for (index, seqs) in skill.stage_anim_seqs.iter().enumerate() {
            let (next_xyz, dest, wire_seqs) = resolve_stage_motion(
                stage_xyz,
                npc_heading,
                (target_xyz, gap),
                self.template.scale,
                self.effects.skill_move_rate,
                seqs,
            );
            stages.push((stage_offset, dest, wire_seqs));
            let stage_ms = skill.stage_durations_ms.get(index).copied().unwrap_or(0);
            let stage_ms = paced(stage_ms.clamp(0, 60_000) as u64);
            // The clips' own pace, along the straight way to the stage's end.
            for (time, share) in tera_datacenter::SkillAnimSeq::pacing(seqs, stage_ms as f32) {
                motion.push((
                    now + stage_offset + Duration::from_millis(time as u64),
                    std::array::from_fn(|axis| {
                        stage_xyz[axis] + (next_xyz[axis] - stage_xyz[axis]) * share
                    }),
                ));
            }
            stage_offset += Duration::from_millis(stage_ms);
            stage_xyz = next_xyz;
            motion.push((now + stage_offset, stage_xyz));
        }
        if stages.is_empty() {
            stages.push((Duration::ZERO, [0.0; 3], Vec::new()));
        }
        // An attack lasts as long as its stages, however short; only one without any has the
        // length of the gameplay rules.
        let lasts = if stage_offset.is_zero() {
            Duration::from_millis(paced(skill.duration_ms))
        } else {
            stage_offset
        };
        let end_xyz = stage_xyz;
        // Damage the gameplay rules set for this NPC, for hits without an authored power.
        let damage = self.template.behavior.attack_damage.max(0);
        // A skill without an area for enemies (a step, a buff, help for allies) strikes nobody.
        let clock = |delay_ms: i32| now + Duration::from_millis(paced(delay_ms.max(0) as u64));
        let mut impacts = self.impacts_of(skill, damage, &clock, &|_, until_ms| until_ms);
        if skill.impacts.is_empty() && skill.launches.is_empty() && damage > 0 {
            if skill.fallbacks.hit_delay {
                record_fallback(NpcReason::MissingHitDelay);
            }
            impacts.push(NpcImpact {
                damage,
                abnormalities: skill.target_abnormalities.clone(),
                ..NpcImpact::new(
                    now + Duration::from_millis(paced(skill.hit_delay_ms)),
                    vec![SkillArea {
                        radius: skill.attack_range.max(attack_range),
                        angle: 360.0,
                        ..Default::default()
                    }],
                )
            });
        }
        impacts.sort_by_key(|impact| impact.at);
        let giver = (key.hunting_zone_id, key.template_id, skill.skill_id);
        let gifts = super::super::gifts::DueGift::of(giver, &skill.gifts, now, paced);
        let hit_at = impacts.first().map(|impact| impact.at);
        let own = self.template.key;
        let calls = super::super::summons::DueCall::of(own, raw_skill_id, now, paced);
        let last_call = calls.first().map_or(now, |due| due.at);
        let ends_at = (now + lasts.max(last_call - now))
            .max(impacts.iter().map(NpcImpact::last_at).max().unwrap_or(now));
        let cooldown =
            Duration::from_millis(self.template.behavior.attack_cooldown_ms).max(ends_at - now);
        impacts.reverse();
        let for_own_side = skill.arrow_ms.is_some() && !skill.own_side.is_empty();
        let owner = self.player_owner.as_ref().map(|summon| summon.char_id);
        let helps = owner.filter(|_| for_own_side);
        let arrow_at = skill
            .arrow_ms
            .filter(|_| !for_own_side || helps.is_some())
            .map(|ms| clock(ms as i32));
        let target_gid = helps.map_or(target_gid, game_id);
        let categories = skill.categories.clone();
        let ignore_defence = skill.ignore_defence;
        let breaks_immunity = skill.breaks_immunity;
        let type_factors = skill.type_factors;
        let blockable_all_around = tera_assets::npc_blockable_all_around(
            key.hunting_zone_id,
            key.template_id,
            skill.skill_id,
        );
        self.next_attack_at = Some(match self.repeated_skill {
            Some((_, interval)) => (now + interval).max(ends_at),
            None => now + cooldown,
        });
        self.attacks_started = self.attacks_started.wrapping_add(1);
        *next_action_id = next_action_id.wrapping_add(1).max(1);
        let action_id = *next_action_id;
        {
            self.active_attack = Some(ActiveNpcAttack {
                zone: self.space.zone_id(),
                target_id,
                skill_id,
                categories,
                ignore_defence,
                blockable_all_around,
                breaks_immunity,
                action_id,
                started_at: now,
                speed,
                attacker,
                type_factors,
                impacts,
                ends_at,
                end_xyz,
                start_xyz: npc_xyz,
                heading: npc_heading,
                motion,
                gifts,
                calls,
                later_stages: stages
                    .drain(1..)
                    .enumerate()
                    .map(|(index, (offset, dest, seqs))| {
                        (index as u32 + 1, now + offset, dest, seqs)
                    })
                    .rev()
                    .collect(),
                target_npc,
                areas_at,
                aim,
                arrow_at,
                helps,
                struck: Vec::new(),
                thrown_from: None,
            });
            let first = arrow_at.into_iter().chain(hit_at).min();
            if let (Some(queue), Some(first)) = (impact_deadlines, first) {
                queue.push(Reverse(ImpactDeadline {
                    at: first,
                    npc_id: self.game_id,
                    action_id,
                }));
            }
        }

        // Cancel any active chase movement with MoveType = 7 (STOP) before starting the skill.
        self.stop_moving(online);
        let (_, first_dest, first_seq) =
            stages
                .pop()
                .unwrap_or((Duration::ZERO, [0.0; 3], Vec::new()));
        if let Ok(stage) = (S_ACTION_STAGE {
            AnimSeq: first_seq,
            GameId: npc_gid,
            X: npc_xyz[0],
            Y: npc_xyz[1],
            Z: npc_xyz[2],
            Heading: npc_heading,
            TemplateId: key.template_id,
            SkillId: skill_id,
            Speed: speed,
            ProjectileSpeed: 1.0,
            ActionId: action_id,
            EffectScale: 1.0,
            DestX: first_dest[0],
            DestY: first_dest[1],
            DestZ: first_dest[2],
            Target: target_gid,
            ..Default::default()
        })
        .encode()
        {
            self.broadcast(online, &stage);
        }
        if let Some(attack) = &self.active_attack {
            self.mark_target(online, attack, 0);
        }
        true
    }

    /// Shows whom `stage` of the attack is about, where the data has a mark for it.
    pub(super) fn mark_target(&self, online: &Online, attack: &ActiveNpcAttack, stage: u32) {
        let key = self.template.key.skill_lender();
        let skill = (attack.skill_id & 0xFFFF) as u32;
        let marks = tera_assets::npc_target_marks(key.hunting_zone_id, key.template_id, skill);
        let Some(marks) = marks else {
            return;
        };
        let target = attack.target_npc;
        let target = target.unwrap_or_else(|| game_id(attack.target_id));
        if marks.follows
            && stage == 0
            && let Ok(frame) = (S_SKILL_CHASE_EFFECT_TARGET {
                Source: self.game_id,
                TemplateId: key.template_id,
                SkillId: attack.skill_id,
                Stage: stage,
                Target: target,
            })
            .encode()
        {
            self.broadcast(online, &frame);
        }
        if marks.stages.contains(&stage)
            && let Ok(frame) = (S_SKILL_ATTENTION_TARGET {
                Source: self.game_id,
                TemplateId: key.template_id,
                SkillId: attack.skill_id,
                Stage: stage,
                Target: target,
                ..Default::default()
            })
            .encode()
        {
            self.broadcast(online, &frame);
        }
    }

    /// What `skill` strikes and launches. `clock` gives the moment of a delay, and `until` the
    /// last moment of a targeting that repeats, from its delay and its authored end.
    pub(super) fn impacts_of(
        &self,
        skill: &NpcAttackSkill,
        damage: i64,
        clock: &dyn Fn(i32) -> Instant,
        until: &dyn Fn(i32, i32) -> i32,
    ) -> Vec<NpcImpact> {
        let key = self.template.key.skill_lender();
        let key = (key.hunting_zone_id, key.template_id, skill.skill_id);
        let conditions_of = |areas: &[SkillArea]| {
            let places = areas.iter().filter_map(|area| area.place);
            places
                .filter_map(|at| Some((at, tera_assets::npc_target_condition(key, at)?)))
                .collect::<Vec<_>>()
        };
        let repeats = |delay_ms: i32, interval_ms: i32, until_ms: i32| {
            let every = clock(delay_ms + interval_ms) - clock(delay_ms);
            let last = until(delay_ms, until_ms);
            (interval_ms > 0 && !every.is_zero() && last > delay_ms).then(|| (every, clock(last)))
        };
        let scaled = |area| crate::game::hit_area::scaled(area, self.template.scale);
        // Walls stop the arrows of players' summons. A monster shoots only at whom it sees, but
        // then its arrow gets there.
        let shot = skill.arrow_ms.is_some();
        let by_sight = |area: SkillArea| SkillArea {
            needs_sight: area.needs_sight || (shot && self.player_owner.is_some()),
            ..area
        };
        let strikes = skill.impacts.iter().map(|impact| NpcImpact {
            damage,
            power: impact.power,
            abnormalities: skill
                .target_abnormalities
                .iter()
                .filter(|effect| effect.delay_ms as i32 == impact.delay_ms)
                .copied()
                .collect(),
            conditions: conditions_of(&impact.areas),
            repeats: repeats(impact.delay_ms, impact.interval_ms, impact.until_ms),
            once: Some(impact.targeting_id).filter(|&id| id > 0),
            shot,
            ..NpcImpact::new(
                clock(impact.delay_ms),
                impact
                    .areas
                    .iter()
                    .map(|&area| by_sight(scaled(area)))
                    .collect(),
            )
        });
        let own_side = skill.own_side.iter().map(|change| NpcImpact {
            own_side: Some(change.side),
            conditions: conditions_of(&[change.area]),
            repeats: repeats(change.delay_ms, change.interval_ms, change.until_ms),
            shot,
            ..NpcImpact::new(clock(change.delay_ms), vec![by_sight(scaled(change.area))])
        });
        let launches = skill.launches.iter().map(|launch| NpcImpact {
            launch: Some(*launch),
            repeats: repeats(launch.delay_ms, launch.interval_ms, launch.until_ms),
            ..NpcImpact::new(clock(launch.delay_ms), Vec::new())
        });
        strikes.chain(own_side).chain(launches).collect()
    }
}

/// Where the areas of `skill` lie if they do not go with its caster at `from`: where its target
/// stands now, at most as far away as the skill can be used.
pub(super) fn areas_place(
    skill: &NpcAttackSkill,
    zone: i32,
    from: [f32; 3],
    target: [f32; 3],
) -> Option<[f32; 3]> {
    if skill.areas_at == AreasAt::Caster {
        return None;
    }
    let away = super::super::dist_sq_2d(from, target).sqrt();
    let farthest = skill.farthest();
    let far = away > farthest;
    let place = if far {
        let part = farthest / away;
        let [x, y] = [0, 1].map(|axis| from[axis] + (target[axis] - from[axis]) * part);
        [x, y, from[2]]
    } else {
        target
    };
    // Short of a target too far away it lies on the ground whatever the skill says.
    if far || skill.areas_at == AreasAt::TowardTarget {
        return Some(crate::game::terrain::walk_reachable(zone, from, place, false).end);
    }
    Some(place)
}

/// Turn speed in degrees per second for a `rotateSpeed` of 1: authored speeds of 10 and more
/// are read as degrees per second themselves.
const BASE_TURN_SPEED: f32 = 180.0;

impl SpawnedNpc {
    /// Plays an `activeRotate` work: one of the template's turns, chosen at random, shown with
    /// `S_CREATURE_ROTATE`; the NPC waits for the turn before its next attack.
    pub(in crate::game::npcs) fn play_rotation(
        &mut self,
        online: &Online,
        id: u32,
        target: [f32; 3],
        now: Instant,
    ) {
        let Some(turns) = self
            .template
            .behavior
            .combat_ai
            .as_ref()
            .and_then(|profile| profile.rotation(id))
            .map(|rotation| rotation.turns.clone())
        else {
            return;
        };
        let index = (crate::damage::Roll::unit(&mut self.wander_rng) * turns.len() as f64) as usize;
        let turn = turns[index.min(turns.len() - 1)];
        let units = |degrees: f32| (degrees * 65_536.0 / 360.0) as i32;
        let face = |to: [f32; 3]| {
            let radians = (to[1] - self.xyz[1]).atan2(to[0] - self.xyz[0]);
            (radians * (32_768.0 / std::f32::consts::PI)) as i32
        };
        let target_heading = match turn.kind {
            tera_datacenter::TurnKind::Left => i32::from(self.heading) + units(turn.angle),
            tera_datacenter::TurnKind::Right => i32::from(self.heading) - units(turn.angle),
            tera_datacenter::TurnKind::ToTarget => face(target),
            tera_datacenter::TurnKind::ToSpawn => face(self.home()),
        } as i16;
        let swept =
            (i32::from(target_heading.wrapping_sub(self.heading)).abs() as f32) * 360.0 / 65_536.0;
        let speed = if turn.speed >= 10.0 {
            turn.speed
        } else {
            BASE_TURN_SPEED * turn.speed.max(0.1)
        };
        let time_ms = ((swept / speed) * 1000.0).round().clamp(0.0, 10_000.0) as u32;
        self.heading = target_heading;
        self.next_attack_at = Some(now + Duration::from_millis(u64::from(time_ms)));
        if let Ok(frame) = (S_CREATURE_ROTATE {
            GameId: self.game_id,
            Heading: target_heading,
            Time: time_ms,
        })
        .encode()
        {
            self.broadcast(online, &frame);
        }
    }
}
