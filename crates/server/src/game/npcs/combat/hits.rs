// SPDX-License-Identifier: AGPL-3.0-only
//! NPC impact resolution against players (including blocks and the allies they shelter,
//! invincibility frames, and reaction pushes) and against rival NPCs.

use super::*;
use crate::game::{block, landing};

pub(super) fn resolve_attack_hit(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    impact: &NpcImpact,
    online: &mut Online,
    next_hit_id: &mut u32,
    catalog: Option<&tera_datacenter::RuntimeCatalog>,
    timing: Option<&crate::timing::Trace>,
) -> PlayerHits {
    // Allied villagers never damage players.
    if npc.template.is_villager {
        return PlayerHits::default();
    }
    let space = npc.space;
    let npc_gid = npc.game_id;
    let npc_xyz = attack.position_at(impact.at);
    let npc_hz_u16 = npc.template.key.hunting_zone_id;
    let npc_template_id = npc.template.key.template_id;
    let dispatch = timing.map(|_| Instant::now());

    // A skill that moves its caster has carried it somewhere else by now.
    for target in online.players.values_mut() {
        if target.hp > 0 && space.contains_player(target.id, target.zone) {
            target.follow_action(impact.at);
        }
    }

    // Collect every living player standing inside the impact area (including bystanders when a
    // monster is fighting an allied NPC or another party member), ordered nearest-first.
    let mut victims: Vec<(i32, f32)> = online
        .players
        .values()
        .filter(|target| {
            let at = [target.x, target.y, target.z];
            let sees = target.visible_npcs.contains(&npc_gid);
            space.contains_player(target.id, target.zone)
                && target.targetable()
                && (sees || npc.out_of_view(at))
                && !target
                    .skill_hit_invincibility
                    .as_ref()
                    .is_some_and(|window| window.blocks(impact.at, &attack.categories))
                && !((impact.power > 0.0 || impact.damage > 0)
                    && target.incoming_stats.immunity().ignores_attacks())
                && if sees {
                    attack.reaches(impact, player_body(at))
                } else {
                    attack.reaches_unseen(impact, npc.template.scale, player_body(at))
                }
        })
        .map(|target| {
            let d2 = dist_sq_3d(npc_xyz, [target.x, target.y, target.z]);
            (target.id, d2)
        })
        .collect();
    if victims.is_empty() {
        return PlayerHits::default();
    }
    victims.sort_by(|a, b| {
        a.1.total_cmp(&b.1)
            .then_with(|| (b.0 == attack.target_id).cmp(&(a.0 == attack.target_id)))
    });
    let max_targets = impact
        .areas
        .iter()
        .map(|area| area.max_targets as usize)
        .max()
        .unwrap_or(0);
    if max_targets > 0 && victims.len() > max_targets {
        victims.truncate(max_targets);
    }

    let own_effects = catalog.map_or_else(Vec::new, |catalog| {
        npc.skill_effects(Instant::now(), catalog)
    });
    let attacker = catalog.map_or(attack.attacker, |catalog| {
        attack
            .attacker
            .with_stats(&npc.stat_sheet(Instant::now(), catalog))
    });
    let own_stats = tera_assets::npc_reaction_stats(npc_hz_u16, npc_template_id);
    // The hit as the struck player sees it, and as the attacker does.
    let attacked = crate::skill_effects::Contact {
        categories: &attack.categories,
        other: Some(npc.template.size),
    };
    let attacking = crate::skill_effects::Contact {
        other: None,
        ..attacked
    };
    let stops = |target: &crate::online::Player, stance: &crate::online::BlockStance| {
        let xyz = [target.x, target.y, target.z];
        stance.covers(xyz, target.heading, npc_xyz, attack.blockable_all_around)
            && (stance.wall.is_some() || !attack.ignores_block(impact, player_body(xyz)))
    };
    let struck: Vec<i32> = victims.iter().map(|&(id, _)| id).collect();
    let sheltered = block::sheltered(online, &struck, |target| {
        target
            .block
            .as_ref()
            .is_some_and(|stance| stops(target, stance))
    });
    let mut outcome = PlayerHits::default();
    for player_id in struck {
        let Some(target) = online.players.get_mut(&player_id) else {
            continue;
        };
        let target_gid = target.game_id();
        let target_xyz = [target.x, target.y, target.z];
        let shelter = sheltered.get(&player_id).copied();
        let ignores_blocks =
            target.block.is_some() && attack.ignores_block(impact, player_body(target_xyz));
        // A sheltered player who holds a block uses it whatever side the attack comes from.
        let blocks = target
            .block
            .as_ref()
            .is_some_and(|stance| stops(target, stance) || (shelter.is_some() && !ignores_blocks));
        *next_hit_id = next_hit_id.wrapping_add(1).max(1);
        let hit_id = *next_hit_id;
        let before_hp = target.hp;
        let sheet = target.incoming_stats.sheet();
        let immunity = target.incoming_stats.immunity();
        let direction =
            crate::damage::Direction::from_positions(target_xyz, target.heading, npc_xyz);
        let defence = crate::passive_conditions::Defence {
            direction,
            attacker_size: Some(npc.template.size),
            own_hp: target.hp as f64 / target.max_hp.max(1) as f64,
            attacker_enraged: npc.is_enraged(impact.at),
            attacker_has_aggro_on_self: npc.aggro_target == Some(target.id),
            self_in_reaction: target.reacting(Instant::now()).is_some(),
            critical: false,
        };
        let mut critical = false;
        let damage = if impact.power > 0.0 {
            let defender = crate::damage::Defender::player(
                target.class,
                target.level,
                target.incoming_stats.gear_defense,
                target.incoming_stats.endurance_bonus(),
            )
            .with_stats(&sheet);
            let hit = crate::damage::Hit {
                power: impact.power,
                physical_factor: f64::from(attack.type_factors.physical),
                magical_factor: f64::from(attack.type_factors.magical),
                damage_type: attack.type_factors.damage_type,
                ignore_defence_rate: 0.0,
                critical_rate: 1.0,
                critical_passives: crate::skill_effects::critical_chance(&own_effects, attacking)
                    .plus(crate::passive_conditions::critical_chance_taken(
                        &target.incoming_stats.guards,
                        &defence,
                    )),
                direction,
            };
            let seed = (u64::from(hit_id) << 32) ^ npc_gid ^ attack.skill_id;
            let mut attacker = attacker;
            // The share is of the monster's own critical power, before abnormalities.
            attacker.critical_power -= crate::passive_conditions::crit_power_taken(
                &target.incoming_stats.guards,
                &defence,
                attack.attacker.critical_power,
            );
            let resolved = crate::damage::resolve(
                &attacker,
                &defender,
                &hit,
                &mut crate::damage::SplitMix(seed),
            );
            critical = resolved.critical;
            let amount = resolved.amount;
            let guards =
                crate::passive_conditions::incoming(&target.incoming_stats.guards, &defence);
            let dealt = crate::skill_effects::damage_dealt(
                &own_effects,
                attacking,
                &mut crate::damage::SplitMix(seed.rotate_left(17)),
            );
            crate::stats::scaled(
                crate::stats::scaled(amount, dealt * guards),
                target.incoming_stats.damage_taken(attacked),
            )
        } else if impact.damage > 0 {
            target
                .incoming_stats
                .damage(target.level, impact.damage, attacked)
        } else {
            // The area only applies effects.
            0
        };
        let mut defend_frame = None;
        let damage = if blocks {
            let blocked = target.block_hit(block::Hit {
                damage,
                from_player: false,
                categories: &attack.categories,
                ignores_blocks,
            });
            defend_frame = blocked.reported.and_then(|stamina| {
                S_DEFEND_SUCCESS {
                    GameId: target_gid,
                    SkillId: attack.skill_id,
                    Stamina: stamina,
                    ..Default::default()
                }
                .encode()
                .ok()
            });
            if blocked.damage <= 0 {
                if let Some(frame) = defend_frame {
                    npc.tell(online, player_id, &frame);
                }
                continue;
            }
            blocked.damage
        } else {
            match shelter {
                Some(block::Shelter::Wall) => {
                    if let Ok(frame) = (S_PROTECT { GameId: target_gid }).encode() {
                        let _ = target.mailbox.try_send(frame);
                    }
                    continue;
                }
                Some(block::Shelter::Share) => block::sheltered_share(damage),
                None => damage,
            }
        };
        // The attacker takes it once all are struck.
        let thrown_back =
            target
                .incoming_stats
                .reflected(Some(npc.template.size), damage, target.hp);
        if thrown_back > 0 {
            outcome.recoils.push(crate::npcs::fights::Recoil {
                npc: npc_gid,
                player: player_id,
                damage: thrown_back,
            });
        }
        let absorbed = target.absorb(damage);
        if absorbed > 0
            && let Ok(frame) = (S_ABNORMALITY_DAMAGE_ABSORB {
                Target: target.game_id(),
                Damage: u32::try_from(absorbed).unwrap_or(u32::MAX),
            })
            .encode()
        {
            let _ = target.mailbox.try_send(frame);
        }
        // Such a hit still lands and drains shields.
        let unharmed = damage > 0 && immunity.blocks_hit_damage();
        let damage = if unharmed { 0 } else { damage - absorbed };
        let damage = target.damage_guard.limit(damage, target.hp);
        target.hp = (target.hp - damage).max(0);
        // The first hit since the stance ended wakes the session to start combat, after the
        // hit frames below.
        let first_pve_hit = target.pve_damaged_at.replace(Instant::now()).is_none();
        if let Some((trace, dispatch)) = timing.zip(dispatch) {
            trace.record(crate::timing::Sample {
                event: "npc_hit",
                space: Some(space),
                due: impact.at,
                dispatch,
                applied: Instant::now(),
            });
        }
        let new_hp = target.hp;
        let max_hp = target.max_hp;
        let applied = before_hp - new_hp;
        let died = new_hp == 0 && before_hp > 0;
        let target_mailbox = target.mailbox.clone();
        let target_work_mailbox = target.work_mailbox.clone();
        // What leaks through a block neither pushes nor carries abnormalities; allies beside it
        // get them.
        let lands = applied > 0 || absorbed > 0 || unharmed || impact.power <= 0.0;
        let (mut afflictions, mut notices) = (Vec::new(), Vec::new());
        let mut reaction = None;
        let interrupted = target.action.clone();
        if let Some(catalog) = catalog.filter(|_| lands && !died && !blocks) {
            let mut roll = crate::damage::SplitMix(
                ((u64::from(hit_id) << 32) ^ npc_gid ^ attack.skill_id).rotate_left(29),
            );
            let area = attack
                .push(impact, player_body(target_xyz))
                .filter(|_| shelter.is_none() && !immunity.blocks_reactions());
            let push = area.as_ref().map(|area| crate::online::Push {
                area,
                id: hit_id,
                from: npc_xyz,
                heading: attack.heading,
                strength: npc.reaction_strength(catalog),
                level: npc.template.level,
                size: Some(npc.template.size),
                enraged: npc.is_enraged(impact.at),
                shift: crate::passive_conditions::reaction_shift(
                    &target.incoming_stats.guards,
                    &defence,
                    &attack.categories,
                ),
                critical,
                categories: &attack.categories,
            });
            // A knockdown comes before the abnormalities of its hit, a stagger after them.
            reaction = push
                .as_ref()
                .and_then(|push| target.knock_down(catalog, push, &mut roll));
            let down = target.is_down(Instant::now());
            let mut held = target.is_held(catalog);
            for effect in &impact.abnormalities {
                let id = effect.abnormality_id;
                let Some(duration_ms) = catalog.abnormality_duration(id) else {
                    continue;
                };
                let attempt = landing::Attempt {
                    id,
                    landing: effect.landing,
                    strength: own_stats.abnormality_strength,
                    shift: Default::default(),
                    crowd: 1.0,
                };
                match target.judge_landing(catalog, &attempt, down, &mut roll) {
                    landing::Verdict::Lands(time) => {
                        held |= landing::holds(catalog, id);
                        afflictions.push(crate::online::WorkEvent::Abnormality {
                            origin: target_xyz,
                            radius: 500.0,
                            id,
                            duration_ms: crate::abnormality_rules::stretched(duration_ms, time),
                            links: crate::stat_sheet::linked_stats(
                                catalog.abnormality_stat_effects(id),
                                || npc.stat_sheet(Instant::now(), catalog),
                            ),
                            strength: 1.0,
                        });
                    }
                    landing::Verdict::Fails(Some(landing::Reason::Resisted)) => {
                        notices.extend(landing::resist_notice(npc_gid, id));
                    }
                    landing::Verdict::Fails(_) => {}
                }
            }
            if let Some(push) = push.filter(|_| !held && reaction.is_none()) {
                reaction = target.stagger(catalog, &push, &mut roll);
            }
        }
        if died {
            target.reaction = None;
        }
        let interruption = reaction.and(interrupted).and_then(|action| {
            S_ACTION_END {
                GameId: target_gid,
                X: target_xyz[0],
                Y: target_xyz[1],
                Z: target_xyz[2],
                Heading: target.heading,
                TemplateId: target.template_id(),
                SkillId: action.skill_id,
                Type: crate::game::reactions::CUT_BY_REACTION,
                ActionId: action.action_id,
            }
            .encode()
            .ok()
        });
        if reaction.is_some() {
            target.interrupt();
        }

        if let Some(frame) = interruption {
            npc.tell(online, player_id, &frame);
        }
        if let Some(frame) = defend_frame {
            npc.tell(online, player_id, &frame);
        }
        // A fully absorbed hit still lands: the client shows the hit and the absorb text.
        if applied > 0 || absorbed > 0 || unharmed || reaction.is_some() {
            tracing::debug!(
                target: "combat",
                "NPC {}:{} (gid={:#x}) hit player {} for {} at npc=({:.0},{:.0},{:.0}) player=({:.0},{:.0},{:.0})",
                npc_hz_u16,
                npc_template_id,
                npc_gid,
                player_id,
                applied,
                npc_xyz[0],
                npc_xyz[1],
                npc_xyz[2],
                target_xyz[0],
                target_xyz[1],
                target_xyz[2]
            );
            let mut result = S_EACH_SKILL_RESULT {
                Source: npc_gid,
                Target: target_gid,
                TemplateId: npc_template_id,
                SkillId: attack.skill_id,
                OriginSkill: attack.skill_id,
                Id: hit_id,
                Value: applied,
                Type: 1,
                DamageType: 1,
                Crit: critical,
                ..Default::default()
            };
            if let Some(reaction) = &reaction {
                reaction.show(&mut result, target_xyz);
            }
            if let Ok(result) = result.encode() {
                npc.tell(online, player_id, &result);
            }
            if let Ok(hp_pkt) = (S_CREATURE_CHANGE_HP {
                CurHp: new_hp,
                MaxHp: max_hp,
                Diff: -applied,
                Type: 0,
                Target: target_gid,
                Source: npc_gid,
                ..Default::default()
            })
            .encode()
            {
                npc.tell(online, player_id, &hp_pkt);
            }
        }
        if lands {
            outcome.landed = true;
            if reaction.is_some() {
                let _ = target_work_mailbox.try_send(crate::online::WorkEvent::Reacted);
            }
            for event in afflictions {
                let _ = target_work_mailbox.try_send(event);
            }
            for notice in notices {
                let _ = target_mailbox.try_send(notice);
            }
        }
        if died {
            if let Ok(life) = (S_CREATURE_LIFE {
                GameId: target_gid,
                X: target_xyz[0],
                Y: target_xyz[1],
                Z: target_xyz[2],
                Alive: false,
                ..Default::default()
            })
            .encode()
            {
                broadcast_space(online, space, &life);
            }
            let _ = target_work_mailbox.try_send(crate::online::WorkEvent::Died);
            if let Ok(window) = crate::combat::death_window(
                (space.zone_id(), target_xyz),
                crate::combat::revival_time(),
            )
            .encode()
            {
                let _ = target_mailbox.try_send(window);
            }
            if let Ok(clear_aggro) = (S_NPC_TARGET_USER {
                Target: npc_gid,
                Status: 0,
            })
            .encode()
            {
                let _ = target_mailbox.try_send(clear_aggro);
            }
            if player_id == attack.target_id {
                outcome.target_died = true;
            }
        } else if first_pve_hit {
            let _ = target_work_mailbox.try_send(crate::online::WorkEvent::PveDamaged);
        }
    }
    outcome
}

/// What an NPC impact did to players.
#[derive(Default)]
pub(super) struct PlayerHits {
    /// The attack's target died.
    pub(super) target_died: bool,
    /// The impact landed on a player (`IsHit`).
    pub(super) landed: bool,
    /// What the struck players throw back.
    pub(super) recoils: Vec<crate::npcs::fights::Recoil>,
}

/// Every opposing NPC reached by this impact's area (up to `max_targets`), ordered nearest-first.
pub(super) fn npc_hits(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    impact: &NpcImpact,
    index: &crate::npcs::fights::NpcIndex,
) -> Vec<crate::npcs::fights::PendingNpcHit> {
    let npc_xyz = attack.position_at(impact.at);
    let mut victims: Vec<(u64, [f32; 3], f32)> = index
        .iter()
        .filter(|&(&id, other)| {
            id != npc.game_id
                && other.space == npc.space
                && !other.returning
                && if npc.template.is_villager {
                    other.hostile
                } else {
                    other.ally_fighter
                }
                && attack.reaches(impact, other.body)
        })
        .map(|(&id, other)| (id, other.xyz, dist_sq_3d(npc_xyz, other.xyz)))
        .collect();
    victims.sort_by(|a, b| {
        a.2.total_cmp(&b.2)
            .then_with(|| (Some(b.0) == attack.target_npc).cmp(&(Some(a.0) == attack.target_npc)))
    });
    let max_targets = impact
        .areas
        .iter()
        .map(|area| area.max_targets as usize)
        .max()
        .unwrap_or(0);
    if max_targets > 0 && victims.len() > max_targets {
        victims.truncate(max_targets);
    }
    victims
        .into_iter()
        .map(|(target, _, _)| crate::npcs::fights::PendingNpcHit {
            attacker: npc.game_id,
            target,
            skill_id: attack.skill_id,
            categories: attack.categories.clone(),
            damage: impact.damage,
            power: impact.power,
            stats: attack.attacker,
            type_factors: attack.type_factors,
            from: npc_xyz,
        })
        .collect()
}
