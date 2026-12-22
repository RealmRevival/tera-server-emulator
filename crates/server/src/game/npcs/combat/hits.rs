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

    // Collect every living player standing inside the impact area (including bystanders when a
    // monster is fighting an allied NPC or another party member), ordered nearest-first.
    let mut victims: Vec<(i32, f32)> = online
        .players
        .values()
        .filter(|target| {
            space.contains_player(target.id, target.zone)
                && target.hp > 0
                && target.visible_npcs.contains(&npc_gid)
                && !target
                    .skill_hit_invincibility
                    .as_ref()
                    .is_some_and(|window| window.blocks(impact.at, &attack.categories))
                && !((impact.power > 0.0 || impact.damage > 0)
                    && target.incoming_stats.immunity().ignores_attacks())
                && attack.reaches(impact, player_body([target.x, target.y, target.z]))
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
                physical_factor: 1.0,
                magical_factor: 1.0,
                damage_type: tera_datacenter::DamageType::None,
                ignore_defence_rate: 0.0,
                critical_rate: 1.0,
                critical_passives: crate::skill_effects::critical_chance(&own_effects, attacking),
                direction: crate::damage::Direction::from_positions(
                    target_xyz,
                    target.heading,
                    npc_xyz,
                ),
            };
            let seed = (u64::from(hit_id) << 32) ^ npc_gid ^ attack.skill_id;
            let amount = crate::damage::resolve(
                &attack.attacker,
                &defender,
                &hit,
                &mut crate::damage::SplitMix(seed),
            )
            .amount;
            let guards = crate::passive_conditions::incoming(
                &target.incoming_stats.guards,
                &crate::passive_conditions::Defence {
                    direction: crate::damage::Direction::from_positions(
                        target_xyz,
                        target.heading,
                        npc_xyz,
                    ),
                    attacker_size: Some(npc.template.size),
                    own_hp: target.hp as f64 / target.max_hp.max(1) as f64,
                    attacker_enraged: npc.is_enraged(impact.at),
                    attacker_has_aggro_on_self: npc.aggro_target == Some(target.id),
                    self_in_reaction: target.reaction.is_some(),
                },
            );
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
                    npc.broadcast(online, &frame);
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
        // What leaks through a block carries no abnormalities; allies beside it get them.
        let lands = applied > 0 || absorbed > 0 || unharmed || impact.power <= 0.0;
        let (mut afflictions, mut notices) = (Vec::new(), Vec::new());
        if let Some(catalog) = catalog.filter(|_| lands && !died && !blocks) {
            let mut roll = crate::damage::SplitMix(
                ((u64::from(hit_id) << 32) ^ npc_gid ^ attack.skill_id).rotate_left(29),
            );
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
                match target.judge_landing(catalog, &attempt, &mut roll) {
                    landing::Verdict::Lands(time) => {
                        afflictions.push(crate::online::WorkEvent::Abnormality {
                            origin: target_xyz,
                            radius: 500.0,
                            id,
                            duration_ms: crate::abnormality_rules::stretched(duration_ms, time),
                        });
                    }
                    landing::Verdict::Fails(Some(landing::Reason::Resisted)) => {
                        notices.extend(landing::resist_notice(npc_gid, id));
                    }
                    landing::Verdict::Fails(_) => {}
                }
            }
        }
        let reaction = attack
            .reaction_skill_id
            .filter(|_| {
                applied > 0 && !died && !blocks && shelter.is_none() && !immunity.blocks_reactions()
            })
            .and_then(|skill| {
                crate::online::Reaction::new(hit_id, npc_xyz, target_xyz)
                    .map(|state| (skill, state))
            });
        if applied > 0 {
            target.reaction = reaction.map(|(_, state)| state);
        }
        let reaction_heading = target.heading;

        if let Some(frame) = defend_frame {
            npc.broadcast(online, &frame);
        }
        // A fully absorbed hit still lands: the client shows the hit and the absorb text.
        if applied > 0 || absorbed > 0 || unharmed {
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
            if let Ok(result) = (S_EACH_SKILL_RESULT {
                Source: npc_gid,
                Target: target_gid,
                TemplateId: npc_template_id,
                SkillId: attack.skill_id,
                OriginSkill: attack.skill_id,
                Id: hit_id,
                Value: applied,
                ReactionEnable: reaction.is_some(),
                ReactionPush: reaction.is_some(),
                ReactionId: reaction.map_or(0, |_| hit_id),
                ReactionSkillId: reaction.map_or(0, |(skill, _)| {
                    (1u64 << 32) | (2u64 << 28) | u64::from(skill)
                }),
                ReactionHeading: if reaction.is_some() {
                    reaction_heading
                } else {
                    0
                },
                ReactionX: reaction.map_or(0.0, |_| target_xyz[0]),
                ReactionY: reaction.map_or(0.0, |_| target_xyz[1]),
                ReactionZ: reaction.map_or(0.0, |_| target_xyz[2]),
                Type: 1,
                DamageType: 1,
                ..Default::default()
            })
            .encode()
            {
                npc.broadcast(online, &result);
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
                npc.broadcast(online, &hp_pkt);
            }
        }
        if lands {
            outcome.landed = true;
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
            if let Ok(window) = crate::combat::death_window().encode() {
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
            from: npc_xyz,
        })
        .collect()
}
