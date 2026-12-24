// SPDX-License-Identifier: AGPL-3.0-only
//! NPC impact resolution against players (including blocks and the allies they shelter,
//! invincibility frames, and reaction pushes) and against rival NPCs.

use super::*;
use crate::game::{block, landing};

/// `S_EACH_SKILL_RESULT` type of a hit that heals.
pub(in crate::game::npcs) const HEALED: i16 = 2;

pub(super) fn resolve_attack_hit(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    impact: &NpcImpact,
    (online, obstacles): (&mut Online, &Obstacles),
    next_hit_id: &mut u32,
    catalog: Option<&tera_datacenter::RuntimeCatalog>,
    timing: Option<&crate::timing::Trace>,
) -> PlayerHits {
    if impact.shot && impact.own_side.is_some() {
        help_owner(npc, attack, impact, online, next_hit_id);
        return PlayerHits::default();
    }
    // Allied villagers never damage players. Those of a mission are part of its scene.
    let ally = npc.template.is_villager && npc.mission.is_none();
    if ally || impact.own_side.is_some() || impact.launch.is_some() {
        return PlayerHits::default();
    }
    let space = npc.space;
    let npc_gid = npc.game_id;
    let npc_xyz = attack.position_at(impact.at);
    let center = attack.center_at(impact.at);
    let npc_hz_u16 = npc.template.key.hunting_zone_id;
    let npc_template_id = npc.template.key.template_id;
    let skills_of = npc.template.key.skill_lender().template_id;
    let dispatch = timing.map(|_| Instant::now());

    // A skill that moves its caster has carried it somewhere else by now.
    for target in online.players.values_mut() {
        if target.hp > 0 && space.contains_player(target) {
            target.follow_action(impact.at);
        }
    }

    // Collect every living player standing inside the impact area (including bystanders when a
    // monster is fighting an allied NPC or another party member), ordered nearest-first.
    let mut victims: Vec<(i32, f32, Vec<Taken>)> = online
        .players
        .within(space)
        .filter_map(|target| {
            let at = [target.x, target.y, target.z];
            let sees = target.visible_npcs.contains(&npc_gid);
            let exposed = npc.can_reach(target)
                && (sees || npc.out_of_view(at))
                && !target
                    .skill_hit_invincibility
                    .as_ref()
                    .is_some_and(|window| window.blocks(impact.at, &attack.categories))
                && !(impact.harms()
                    && !attack.breaks_immunity
                    && target.incoming_stats.immunity().ignores_attacks());
            let aimed_at =
                !impact.shot || attack.target_npc.is_none() && target.id == attack.target_id;
            if !exposed || !aimed_at || attack.is_spared(impact, target.game_id()) {
                return None;
            }
            let subject = (!impact.conditions.is_empty()).then(|| Subject::player(target, catalog));
            let wide = (!sees).then_some(npc.template.scale);
            let taken = attack.taking(impact, player_body(at), subject.as_ref(), wide);
            (!taken.is_empty()).then(|| (target.id, dist_sq_3d(center, at), taken))
        })
        .collect();
    if victims.is_empty() {
        return PlayerHits::default();
    }
    victims.sort_by(|a, b| {
        a.1.total_cmp(&b.1)
            .then_with(|| (b.0 == attack.target_id).cmp(&(a.0 == attack.target_id)))
    });
    victims.truncate(impact.most_targets().unwrap_or(usize::MAX));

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
    // Whom an area takes counts for its limit and for a split loss, even if its condition fails.
    let targets = victims.len();
    let places: std::collections::HashMap<i32, Crowd> = victims
        .iter()
        .map(|&(id, ..)| id)
        .zip(impact.places(victims.iter().map(|(.., taken)| &taken[..])))
        .collect();
    let areas_on: std::collections::HashMap<i32, Vec<&SkillArea>> = victims
        .iter()
        .map(|(id, _, taken)| {
            let striking = taken.iter().filter(|it| it.strikes);
            (*id, striking.map(|it| it.area).collect::<Vec<_>>())
        })
        .filter(|(_, areas)| !areas.is_empty())
        .collect();
    let struck: Vec<i32> = victims
        .iter()
        .map(|&(id, ..)| id)
        .filter(|id| areas_on.contains_key(id))
        .collect();
    let thrown_from = attack.thrown_from.unwrap_or(npc_xyz);
    let stops = |target: &crate::online::Player, stance: &crate::online::BlockStance| {
        let xyz = [target.x, target.y, target.z];
        let all_around = attack.blockable_all_around;
        stance.covers(xyz, target.heading, thrown_from, all_around)
            && (stance.wall.is_some() || !attack.ignores_block(&areas_on[&target.id]))
    };
    let sheltered = block::sheltered(online, &struck, |target| {
        target
            .block
            .as_ref()
            .is_some_and(|stance| stops(target, stance))
    });
    let mut outcome = PlayerHits {
        struck: victims.iter().map(|&(id, ..)| game_id(id)).collect(),
        ..Default::default()
    };
    for player_id in struck {
        let areas = &areas_on[&player_id][..];
        let power = impact.power_of(areas);
        let protectors = online.protectors_of(player_id);
        let Some(target) = online.players.get_mut(&player_id) else {
            continue;
        };
        let target_gid = target.game_id();
        let target_xyz = [target.x, target.y, target.z];
        let shelter = sheltered.get(&player_id).copied();
        let ignores_blocks = target.block.is_some() && attack.ignores_block(areas);
        // A sheltered player who holds a block uses it whatever side the attack comes from.
        let blocks = target
            .block
            .as_ref()
            .is_some_and(|stance| stops(target, stance) || (shelter.is_some() && !ignores_blocks));
        *next_hit_id = next_hit_id.wrapping_add(1).max(1);
        let hit_id = *next_hit_id;
        let before_hp = target.hp;
        let sheet = target.incoming_stats.sheet();
        let immunity = if attack.breaks_immunity {
            Default::default()
        } else {
            target.incoming_stats.immunity()
        };
        let direction =
            crate::damage::Direction::from_positions(target_xyz, target.heading, npc_xyz);
        let defence = crate::passive_conditions::Defence {
            direction,
            attacker_size: Some(npc.template.size),
            attacker_species: npc.template.species,
            own_hp: target.hp as f64 / target.max_hp.max(1) as f64,
            attacker_enraged: npc.is_enraged(impact.at),
            attacker_has_aggro_on_self: npc.aggro_target == Some(target.id),
            self_in_reaction: target.reacting(Instant::now()).is_some(),
            self_down: target.is_down(Instant::now()),
            critical: false,
        };
        let mut critical = false;
        let damage = if power > 0.0 {
            let mut defender = crate::damage::Defender::player(
                target.class,
                target.level,
                target.incoming_stats.gear_defense,
                target.incoming_stats.endurance_bonus(),
            )
            .with_stats(&sheet);
            crate::passive_conditions::guard_against_species(
                &target.incoming_stats.guards,
                &defence,
                &mut defender,
            );
            let hit = crate::damage::Hit {
                power,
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
            let share = places[&player_id].share(Default::default(), 0.0, &own_effects, attacking);
            crate::stats::scaled(
                crate::stats::scaled(
                    amount,
                    dealt * guards * target.damage_while_casting() * share,
                ),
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
        // No block stops a fixed loss but a Shield Wall.
        let walled = blocks && target.block.is_some_and(|stance| stance.wall.is_some());
        let fixed = if walled {
            0
        } else {
            FixedChange::of(areas.iter().copied(), targets).amount(target.max_hp)
        };
        let mut defend_frame = None;
        let mut struck = crate::game::passive_triggers::Struck {
            categories: &[],
            defence: crate::passive_conditions::Defence {
                critical,
                ..defence
            },
            hurt: damage > 0 || fixed < 0,
            block: None,
            attacker: block::strikes_back(
                target_xyz,
                npc_xyz,
                tera_assets::strike_back_allowance(
                    npc.template.key.hunting_zone_id,
                    npc.template.key.template_id,
                ),
            )
            .then_some(npc_gid),
            npc: Some(npc.template.key),
        };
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
                    Perfect: blocked.perfect,
                }
                .encode()
                .ok()
            });
            struck.block = Some(blocked.perfect);
            struck.hurt = blocked.damage > 0 || fixed < 0;
            if blocked.damage <= 0 && fixed == 0 {
                let answers = crate::game::passive_triggers::answers_of(catalog, target, &struck);
                let session = target.work_mailbox.clone();
                if let Some(frame) = defend_frame {
                    npc.tell(online, player_id, &frame);
                }
                if let Some(answers) = answers {
                    let _ = session.try_send(answers);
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
        let answers = crate::game::passive_triggers::answers_of(catalog, target, &struck);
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
        // Whoever protects the target takes its share of the whole, before any shield.
        let mut damage = damage;
        if !immunity.blocks_hit_damage() {
            let whole = damage;
            for (share, mailbox) in protectors {
                let part = ((whole as f64 * share + 1e-6) as i64).min(damage);
                let taken = crate::online::WorkEvent::SuffersForAnother(part);
                if part > 0 && mailbox.try_send(taken).is_ok() {
                    damage -= part;
                }
            }
        }
        // The loss follows the attack: the shield meets it last.
        let loss = (-fixed).max(0);
        let damage = damage.saturating_add(loss);
        let absorbed = target.absorb(damage);
        let fixed_left = loss.min(damage - absorbed);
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
        let damage = target.limit_damage(damage);
        let damage = target.rescued_from(damage);
        target.hp = (target.hp - damage).max(0);
        target.struck(&attack.categories, before_hp - target.hp);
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
        // The hit shows the last change, which is the fixed one.
        let shown = match loss {
            0 => applied,
            _ if unharmed => 0,
            _ => fixed_left,
        };
        let died = new_hp == 0 && before_hp > 0;
        let target_mailbox = target.mailbox.clone();
        let target_work_mailbox = target.work_mailbox.clone();
        // What leaks through a block neither pushes nor carries abnormalities; allies beside it
        // get them.
        let lands = applied > 0 || absorbed > 0 || unharmed || power <= 0.0;
        let (mut afflictions, mut notices) = (Vec::new(), Vec::new());
        let mut reaction = None;
        let interrupted = target.action.clone();
        if let Some(catalog) = catalog.filter(|_| lands && !died && !blocks) {
            let mut roll = crate::damage::SplitMix(
                ((u64::from(hit_id) << 32) ^ npc_gid ^ attack.skill_id).rotate_left(29),
            );
            let area = areas
                .first()
                .and_then(|area| area.reaction)
                .filter(|_| shelter.is_none() && !immunity.blocks_reactions());
            let push = area.as_ref().map(|area| crate::online::Push {
                area,
                id: hit_id,
                from: crate::game::reactions::pushed_from(area, center, npc_xyz),
                heading: attack.heading,
                strength: npc.reaction_strength(catalog),
                level: npc.template.level,
                size: Some(npc.template.size),
                enraged: npc.is_enraged(impact.at),
                shift: {
                    let mut shift = crate::passive_conditions::reaction_shift(
                        &target.incoming_stats.guards,
                        &defence,
                        &attack.categories,
                    );
                    shift.share += target.incoming_stats.reaction_share(attacked);
                    shift
                },
                critical,
                categories: &attack.categories,
                obstacles,
            });
            // A knockdown comes before the abnormalities of its hit, a stagger after them.
            reaction = push
                .as_ref()
                .and_then(|push| target.knock_down(catalog, push, &mut roll));
            let down = target.is_down(Instant::now());
            let mut held = target.is_held(catalog);
            let from_these = |effect: &&tera_datacenter::TargetAbnormality| {
                effect.place.is_none() || areas.iter().any(|area| area.place == effect.place)
            };
            let skill = (npc_hz_u16, skills_of, (attack.skill_id & 0xffff) as u32);
            for place in areas.iter().filter_map(|area| area.place) {
                let removals = tera_assets::npc_skill_removals(skill, place).iter();
                afflictions.extend(removals.map(crate::online::WorkEvent::TakeOff));
            }
            for effect in impact.abnormalities.iter().filter(from_these) {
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
                    breaks_immunity: attack.breaks_immunity,
                };
                match target.judge_landing(catalog, &attempt, down, &mut roll) {
                    landing::Verdict::Lands(time) => {
                        held |= landing::holds(catalog, id);
                        // What the player does not take, for a stronger one of its kind runs,
                        // gives no points either.
                        if npc.mission.is_some() && target.would_take(catalog, id) {
                            target.mark_for_mission(id);
                        }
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
                            from: Some(npc.template.key),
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
        if applied > 0
            && let Some(frame) = target.combo.end(Instant::now())
        {
            let _ = target.mailbox.try_send(frame);
        }
        if applied > 0
            && let Some(feats) = &target.feats
            && let Some(frame) = feats.lock().struck_by(target.zone, npc.template.size)
        {
            let _ = target.mailbox.try_send(frame);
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
                TemplateId: skills_of,
                SkillId: attack.skill_id,
                OriginSkill: attack.skill_id,
                Id: hit_id,
                Value: shown,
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
        if fixed > 0
            && !died
            && let Some(target) = online.players.get_mut(&player_id)
        {
            let frames = healed(npc, attack, hit_id, target, fixed);
            for frame in frames.into_iter().flatten() {
                npc.tell(online, player_id, &frame);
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
        } else {
            if first_pve_hit {
                let _ = target_work_mailbox.try_send(crate::online::WorkEvent::PveDamaged);
            }
            if let Some(answers) = answers {
                let _ = target_work_mailbox.try_send(answers);
            }
        }
    }
    outcome
}

/// Lets the arrow of a summon change the HP of its owner, wherever that one is.
fn help_owner(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    impact: &NpcImpact,
    online: &mut Online,
    next_hit_id: &mut u32,
) {
    let space = npc.space;
    let Some(owner) = attack.helps else {
        return;
    };
    let Some(target) = online.players.get_mut(&owner) else {
        return;
    };
    let at = [target.x, target.y, target.z];
    let taken = attack.taking(impact, player_body(at), None, None);
    if target.hp <= 0 || !space.contains_player(target) || taken.is_empty() {
        return;
    }
    let change = FixedChange::of(taken.iter().map(|it| it.area), 1).amount(target.max_hp);
    if change <= 0 {
        return;
    }
    *next_hit_id = next_hit_id.wrapping_add(1).max(1);
    let [result, change] = healed(npc, attack, *next_hit_id, target, change);
    for frame in [result, change].into_iter().flatten() {
        npc.tell(online, owner, &frame);
    }
}

/// Gives `target` HP from a skill of `npc`; what shows it.
fn healed(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    hit_id: u32,
    target: &mut crate::online::Player,
    amount: i64,
) -> [std::io::Result<Vec<u8>>; 2] {
    let gain = (amount as f64 * target.incoming_stats.healing_received()) as i64;
    let (healed, _) = target.restore(gain, 0);
    let result = S_EACH_SKILL_RESULT {
        Source: npc.game_id,
        Target: target.game_id(),
        TemplateId: npc.template.key.skill_lender().template_id,
        SkillId: attack.skill_id,
        OriginSkill: attack.skill_id,
        Id: hit_id,
        Value: gain,
        Type: HEALED,
        ..Default::default()
    };
    let change = S_CREATURE_CHANGE_HP {
        CurHp: target.hp,
        MaxHp: target.max_hp,
        Diff: healed,
        Target: target.game_id(),
        Source: npc.game_id,
        ..Default::default()
    };
    [result.encode(), change.encode()]
}

/// What an NPC impact did to players.
#[derive(Default)]
pub(super) struct PlayerHits {
    /// The attack's target died.
    pub(super) target_died: bool,
    /// The impact landed on a player (`IsHit`).
    pub(super) landed: bool,
    /// Everybody its areas took.
    pub(super) struck: Vec<u64>,
    /// What the struck players throw back.
    pub(super) recoils: Vec<crate::npcs::fights::Recoil>,
}

/// An NPC an impact may reach.
pub(super) struct Candidate<'a> {
    pub(super) id: u64,
    pub(super) body: Body,
    /// Set when the impact has conditions.
    pub(super) subject: Option<Subject<'a>>,
}

/// Every NPC among `candidates` reached by this impact (up to the most targets of its areas),
/// nearest first: opponents, or the attacker's own side for an impact that is meant for it.
pub(super) fn npc_hits<'a>(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    impact: &NpcImpact,
    candidates: impl IntoIterator<Item = Candidate<'a>>,
    catalog: Option<&'a tera_datacenter::RuntimeCatalog>,
) -> Vec<crate::npcs::fights::PendingNpcHit> {
    let for_owner = impact.shot && impact.own_side.is_some();
    // What acts on orders is there for the players only, but may do something to itself.
    let for_players = npc.on_orders && impact.own_side != Some(OwnSide::Caster);
    if impact.launch.is_some() || for_owner || for_players {
        return Vec::new();
    }
    let center = attack.center_at(impact.at);
    let itself = Candidate {
        id: npc.game_id,
        body: npc.body(),
        subject: (!impact.conditions.is_empty()).then(|| npc.subject(Instant::now(), catalog)),
    };
    let taking = |it: Candidate| {
        let aimed_at = !impact.shot || attack.target_npc == Some(it.id);
        if !aimed_at || attack.is_spared(impact, it.id) {
            return None;
        }
        let taken = attack.taking(impact, it.body, it.subject.as_ref(), None);
        (!taken.is_empty()).then_some((it.id, it.body, taken))
    };
    let mut victims: Vec<(u64, Body, Vec<Taken>)> = match impact.own_side {
        // The caster is struck wherever the area lies.
        Some(OwnSide::Caster) => {
            let on_itself = impact.areas.iter().map(|area| {
                let asked = impact.condition(area).zip(itself.subject.as_ref());
                Taken {
                    area,
                    strikes: asked
                        .is_none_or(|(asks, who)| who.is_taken(asks) && who.is_struck(asks)),
                }
            });
            vec![(itself.id, itself.body, on_itself.collect())]
        }
        side => candidates
            .into_iter()
            .chain((side == Some(OwnSide::Allies)).then_some(itself))
            .filter_map(taking)
            .collect(),
    };
    victims.sort_by(|a, b| {
        let distance = |body: &Body| dist_sq_3d(center, body.center);
        distance(&a.1)
            .total_cmp(&distance(&b.1))
            .then_with(|| (Some(b.0) == attack.target_npc).cmp(&(Some(a.0) == attack.target_npc)))
    });
    victims.truncate(impact.most_targets().unwrap_or(usize::MAX));
    let targets = victims.len();
    let places = impact.places(victims.iter().map(|(.., taken)| &taken[..]));
    victims
        .into_iter()
        .zip(places)
        .filter_map(|((target, _, taken), place)| {
            let striking = taken.iter().filter(|it| it.strikes);
            let areas: Vec<_> = striking.map(|it| it.area).collect();
            (!areas.is_empty()).then_some((target, place, areas))
        })
        .map(
            |(target, place, areas)| crate::npcs::fights::PendingNpcHit {
                attacker: npc.game_id,
                target,
                skill_id: attack.skill_id,
                categories: attack.categories.clone(),
                damage: impact.damage,
                power: impact.power_of(&areas),
                fixed: FixedChange::of(areas, targets),
                own_side: impact.own_side.is_some(),
                breaks_immunity: attack.breaks_immunity,
                place,
                stats: attack.attacker,
                type_factors: attack.type_factors,
                from: attack.position_at(impact.at),
            },
        )
        .collect()
}

/// The NPCs of `index` that an impact of `npc` may strike, or help when it is for its own side.
pub(super) fn npc_candidates<'a>(
    npc: &SpawnedNpc,
    impact: &NpcImpact,
    index: &'a crate::npcs::fights::NpcIndex,
    catalog: Option<&'a tera_datacenter::RuntimeCatalog>,
) -> impl Iterator<Item = Candidate<'a>> + use<'a> {
    let conditional = !impact.conditions.is_empty();
    let own_id = npc.game_id;
    let hostile = npc.template.is_villager == impact.own_side.is_none();
    index
        .around(npc.side())
        .filter(move |&(id, other)| {
            id != own_id
                && !other.returning
                && if hostile {
                    other.hostile
                } else {
                    other.ally_fighter
                }
        })
        .map(move |(id, other)| Candidate {
            id,
            body: other.body,
            subject: conditional.then(|| Subject {
                npc: Some(other.key),
                health: other.health,
                running: other.abnormalities.clone(),
                staggered: other.staggered,
                catalog,
            }),
        })
}
