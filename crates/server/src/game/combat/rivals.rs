// SPDX-License-Identifier: AGPL-3.0-only
//! Hits between players. A player can only hurt its rivals: the opponent of its running duel
//! (`state/duel.rs`), the other team of its duel between groups (`state/group_duel.rs`) or of its
//! battleground match (`state/battlegrounds.rs`), or the members of guilds at war with its own
//! (`state/guild/war.rs`). The blow follows the rules of a hit on a monster and of a monster's hit
//! on a player.

use tera_assets::effects::{AbnormalityEffectType, PassivityEffectType as Effect};
use tera_datacenter::TargetAbnormality;

use super::*;
use crate::passive_conditions::{Attack, LandedHit};
use crate::{
    game::{
        block,
        hit_area::{self, Body},
        landing,
        passive_triggers::{self, Landed},
        reactions::Reaction,
    },
    online::{Player, WorkEvent},
};

/// How far an aimed target may have moved out of a skill's reach, as for monsters.
const MOVEMENT_ALLOWANCE: f32 = 80.0;

/// One targeting of a player skill, as a rival meets it.
pub(super) struct Blow<'a> {
    pub(super) action_id: Option<u32>,
    pub(super) cast: Option<u32>,
    pub(super) skill_id: u64,
    pub(super) xyz: [f32; 3],
    /// Where the caster stands when a projectile strikes at `xyz`.
    pub(super) thrower: [f32; 3],
    pub(super) heading: i16,
    pub(super) reach: &'a Reach,
    pub(super) spec: &'a HitSpec,
    pub(super) explicit_target: u64,
    /// The aimed monster takes this targeting alone.
    pub(super) taken: bool,
    /// `Targeting@id` group that strikes each target once per cast.
    pub(super) once_per: Option<i32>,
    /// The projectile that strikes, when its targeting takes each target once.
    pub(super) projectile: Option<u64>,
    pub(super) skill: Option<&'a tera_datacenter::PlayerSkill>,
    pub(super) debuffs: &'a [TargetAbnormality],
    /// Factor on the landing chance for the number of targets struck at once.
    pub(super) crowd: f64,
    /// What its damage keeps for that number.
    pub(super) share: f64,
    pub(super) authored_power: bool,
}

fn position(player: &Player) -> [f32; 3] {
    player.place(Instant::now())
}

impl Blow<'_> {
    fn pushes(&self) -> bool {
        let mut areas = self.reach.areas.iter().filter_map(|area| area.reaction);
        let pushes = |reaction: tera_datacenter::AreaReaction| reaction.push.is_some();
        areas.any(pushes) || self.spec.reaction.is_some_and(pushes)
    }

    /// How the hit pushes an opponent at `at`.
    fn area_reaction(&self, at: [f32; 3]) -> Option<tera_datacenter::AreaReaction> {
        crate::npcs::area_reaction(
            &self.reach.areas,
            self.xyz,
            self.heading,
            body(at),
            self.spec.reaction,
        )
    }

    fn reaches(&self, opponent: &Player) -> bool {
        let at = position(opponent);
        if !self.reach.areas.is_empty() && !self.reach.explicit_only {
            return in_areas(self.reach, self.xyz, self.heading, at);
        }
        let distance = dist_sq(self.xyz, at).sqrt();
        let range = if self.reach.range > 0.0 {
            self.reach.range
        } else {
            220.0
        };
        if self.explicit_target == opponent.game_id() {
            return distance <= range + range.min(MOVEMENT_ALLOWANCE);
        }
        !self.taken
            && !self.reach.explicit_only
            && distance <= range
            && (self.reach.angle <= 0.0
                || self.reach.angle >= 359.0
                || crate::damage::angle_from_facing(self.xyz, self.heading, at)
                    <= self.reach.angle.to_radians() * 0.5)
    }
}

fn body(at: [f32; 3]) -> Body {
    Body {
        center: at,
        radius: crate::npcs::PLAYER_BODY.0,
        height: crate::npcs::PLAYER_BODY.1,
    }
}

fn in_areas(reach: &Reach, xyz: [f32; 3], heading: i16, at: [f32; 3]) -> bool {
    let body = body(at);
    let facing = hit_area::facing(heading);
    reach
        .areas
        .iter()
        .any(|area| hit_area::touches(area, facing, xyz, body))
}

/// The rivals one of the areas touches, with their places and where they look.
pub(super) fn in_reach(
    visit: &Visit,
    reach: &Reach,
    xyz: [f32; 3],
    heading: i16,
) -> Vec<(u64, [f32; 3], i16)> {
    let online = visit.online().lock();
    let rivals = online.rivals(visit.character().Id).into_iter();
    rivals
        .filter(|rival| rival.targetable() && in_areas(reach, xyz, heading, position(rival)))
        .map(|rival| (rival.game_id(), position(rival), rival.heading))
        .collect()
}

/// The rivals and their bodies.
pub(super) fn bodies(visit: &Visit) -> Vec<(u64, Body)> {
    let online = visit.online().lock();
    let rivals = online.rivals(visit.character().Id).into_iter();
    rivals
        .map(|rival| (rival.game_id(), body(position(rival))))
        .collect()
}

/// The body of `target` if it is one of `bodies`.
pub(super) fn body_of(bodies: &[(u64, Body)], target: u64) -> Option<Body> {
    let found = bodies.iter().find(|&&(id, _)| id == target);
    found.map(|&(_, body)| body)
}

/// The rivals on a projectile's path, and how far the projectile flies to each.
pub(super) fn in_path(
    visit: &Visit,
    (origin, dir): ([f32; 3], [f32; 2]),
    (length, radius): (f32, f32),
) -> Vec<(u64, f32)> {
    let online = visit.online().lock();
    let rivals = online.rivals(visit.character().Id).into_iter();
    rivals
        .filter_map(|rival| {
            let [x, y, z] = position(rival);
            let (dx, dy) = (x - origin[0], y - origin[1]);
            let along = dx * dir[0] + dy * dir[1];
            let side = dx * dir[1] - dy * dir[0];
            (rival.targetable()
                && (z - origin[2]).abs() <= crate::npcs::PROJECTILE_HEIGHT_TOLERANCE
                && (-radius..=length + radius).contains(&along)
                && side.abs() <= radius)
                .then_some((rival.game_id(), along.max(0.0)))
        })
        .collect()
}

/// What a strike did to a rival.
#[derive(Clone)]
pub(super) struct RivalHit {
    /// Given when it lost HP, without the categories of the skill.
    pub(super) hurt: Option<LandedHit<'static>>,
    pub(super) blocked: bool,
    /// A critical hit that did damage, though a shield may have taken it.
    pub(super) critical: bool,
    /// The abnormalities that landed.
    pub(super) debuffs: Vec<u32>,
}

/// Strikes the rival `target` when this targeting reaches it; `None` out of reach.
pub(super) fn strike(
    (catalog, npcs): (&RuntimeCatalog, &WorldNpcs),
    visit: &mut Visit,
    target: u64,
    blow: &Blow<'_>,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<Option<RivalHit>> {
    let own_id = visit.character().Id;
    let own_name = visit.character().Name.clone();
    let now = Instant::now();
    let categories = blow
        .skill
        .map_or(&[][..], |skill| skill.categories.as_slice());
    let Some(opponent_id) = visit
        .online()
        .lock()
        .rivals(own_id)
        .into_iter()
        .find(|opponent| {
            opponent.game_id() == target
                && opponent.targetable()
                && blow.reaches(opponent)
                && !opponent
                    .skill_hit_invincibility
                    .as_ref()
                    .is_some_and(|window| window.blocks(now, categories))
        })
        .map(|opponent| opponent.id)
    else {
        return Ok(None);
    };
    let target_gid = crate::online::game_id(opponent_id);
    if let Some(projectile) = blow.projectile
        && !visit
            .combat
            .struck_by
            .insert((projectile, blow.spec.targeting_id, target_gid))
    {
        return Ok(None);
    }
    if let Some(group) = blow.once_per
        && let Some(action) = blow.action_id
        && let Some(active) = visit.combat.active_skill.as_mut()
        && active.action_id == action
        && !active.hit_targets.insert((group, target_gid))
    {
        return Ok(None);
    }
    visit.combat.next_hit_id = visit.combat.next_hit_id.wrapping_add(1).max(1);
    let hit_id = visit.combat.next_hit_id;
    let level = visit.character().Level.max(1);
    let class = visit.character().Class;
    let template_id = visit.template_id();
    let own_gid = visit.game_id();
    let stats = visit.combat_stats();
    let sheet = visit.strike_sheet(categories);
    let vitals = visit.vitals();
    let reaction_strength = visit.reaction_strength();
    let debuff_strength = visit.debuff_strength();
    let mut chance = crate::damage::SplitMix(
        ((u64::from(hit_id) << 32) ^ target_gid ^ blow.skill_id).rotate_left(41),
    );
    let passives = crate::passive_conditions::rolled(&visit.conditional_passives(), &mut chance);
    let skill_effects = visit.skill_effects();
    let contact = crate::skill_effects::Contact {
        categories,
        other: None,
    };
    let active_passivities = visit.active_passivity_ids();
    let infused = visit.infused(blow.cast);
    let fallback = visit.fallback_usage.clone();
    let triggers = catalog.passive_triggers(
        &active_passivities,
        categories,
        &passive_triggers::AFTER_HIT,
    );
    // What a debuff draws from the attacker.
    let linked =
        |id: u32| crate::stat_sheet::linked_stats(catalog.abnormality_stat_effects(id), || sheet);
    // What the hit brings its attacker, once the opponent is dealt with.
    let mut own_triggers = Vec::new();

    // A block faces the shooter of a shot in flight, wherever the shot was fired.
    let guard_against = if blow.reach.explicit_only {
        visit.location().1
    } else {
        blow.xyz
    };
    let obstacles = if blow.pushes() {
        npcs.lock().obstacles(visit.world_space(), None)
    } else {
        Default::default()
    };
    let players = visit.online().clone();
    let mut online = players.lock();
    let deadly = online.can_kill(own_id, opponent_id);
    let Some(target) = online.players.get_mut(&opponent_id) else {
        return Ok(None);
    };
    target.follow_action(now);
    let at = [target.x, target.y, target.z];
    let direction = if crate::skill_effects::strikes_from_behind(&skill_effects, contact) {
        crate::damage::Direction::Back
    } else {
        crate::damage::Direction::from_positions(at, target.heading, blow.xyz)
    };
    let ignores_block = blow.skill.is_some_and(|skill| skill.ignore_defence);
    let all_around = blow
        .skill
        .is_some_and(|skill| tera_assets::blockable_all_around(template_id, skill.skill_id));
    let hurts = blow.spec.power > 0.0 || !blow.authored_power;
    let immunity = target.incoming_stats.immunity();
    if immunity.ignores_attacks() {
        return Ok(None);
    }
    let blocks = target.block.as_ref().is_some_and(|stance| {
        (stance.wall.is_some() || !ignores_block)
            && !stance.monsters_only
            && stance.covers(at, target.heading, guard_against, all_around)
    });

    let attack = crate::passive_conditions::Attack {
        categories,
        direction,
        target_size: None,
        target_species: 0,
        target_hp: target.hp as f64 / target.max_hp.max(1) as f64,
        own_hp: vitals.hp as f64 / vitals.max_hp.max(1) as f64,
        target_enraged: false,
        target_has_aggro_on_self: false,
        target_in_reaction: target.reacting(Instant::now()).is_some(),
        target_down: target.is_down(Instant::now()),
        // Air reactions between players are not modelled.
        target_airborne: false,
        critical: false,
        weak_side: false,
    };
    let target_held = target.held_abnormalities();
    let own_held = visit.held_abnormalities();
    let passives = crate::passive_conditions::Held {
        catalog: Some(catalog),
        target: &target_held,
        attacker: &own_held,
    }
    .sift(passives);
    let blow_shift = crate::passive_conditions::attack_shift(&passives, 154, &attack);
    let defence = crate::passive_conditions::Defence {
        direction,
        attacker_size: None,
        attacker_species: 0,
        own_hp: attack.target_hp,
        attacker_enraged: false,
        attacker_has_aggro_on_self: false,
        self_in_reaction: attack.target_in_reaction,
        self_down: attack.target_down,
        critical: false,
    };
    let guards = &target.incoming_stats.guards;
    let (mut damage, critical) = if !hurts {
        (0, false)
    } else if blow.spec.power > 0.0 {
        let mut attacker = crate::damage::Attacker::player(
            class,
            level,
            stats.gear.min_atk,
            stats.gear.max_atk,
            stats.power_bonus,
        )
        .with_stats(&sheet);
        let own_power = tera_assets::class_stats(class).critical_power;
        attacker.critical_power +=
            crate::passive_conditions::crit_power_bonus(&passives, &attack, own_power)
                - crate::passive_conditions::crit_power_taken(guards, &defence, own_power);
        attacker.critical_power *=
            catalog.passive_crit_power_scale(&active_passivities, categories);
        let defender = crate::damage::Defender::player(
            target.class,
            target.level,
            target.incoming_stats.gear_defense,
            target.incoming_stats.endurance_bonus(),
        )
        .with_stats(&target.incoming_stats.sheet());
        let hit = crate::damage::Hit {
            power: blow.spec.power
                * tera_assets::power_by_hp(
                    template_id,
                    skill_template(blow.skill_id),
                    attack.own_hp,
                    attack.target_hp,
                ),
            physical_factor: f64::from(blow.spec.physical_factor),
            magical_factor: f64::from(blow.spec.magical_factor),
            damage_type: blow.spec.damage_type,
            ignore_defence_rate: 0.0,
            critical_rate: tera_assets::targeting_critical_rate(
                template_id,
                skill_template(blow.skill_id),
                blow.spec.targeting_index,
            ),
            critical_passives: crate::passive_conditions::critical_chance(&passives, &attack)
                .plus(crate::skill_effects::critical_chance(
                    &skill_effects,
                    contact,
                ))
                .plus(crate::passive_conditions::critical_chance_taken(
                    guards, &defence,
                ))
                .times(blow.spec.exploding.unwrap_or(1.0)),
            direction,
        };
        let seed = (u64::from(hit_id) << 32) ^ u64::from(own_id as u32) ^ blow.skill_id;
        let outcome = crate::damage::resolve(
            &attacker,
            &defender,
            &hit,
            &mut crate::damage::SplitMix(seed),
        );
        let struck = crate::passive_conditions::Attack {
            critical: outcome.critical,
            ..attack
        };
        let ep = crate::passive_conditions::ep_attack(&passives, &struck)
            * tera_assets::ep_attack(class);
        let ep = crate::damage::ep_damage(&attacker, &defender, &hit, ep, outcome.critical);
        let taken = crate::passive_conditions::taken_share(guards, &defence);
        let points = |held: &[u32], effect| {
            let values = held.iter();
            let values = values.filter_map(|&id| catalog.abnormality_effect_value(id, effect));
            values.map(f64::from).sum::<f64>()
        };
        let extra = [
            points(&own_held, AbnormalityEffectType::PvpAttack),
            points(&target_held, AbnormalityEffectType::PvpDefence),
        ];
        let pvp = crate::passive_conditions::pvp(&passives, &attack, guards, &defence, extra);
        let mut roll = crate::damage::SplitMix(seed.rotate_left(17));
        // The part of the EP perks heeds everything but the passivities for damage.
        let both = crate::skill_effects::damage_dealt(&skill_effects, contact, &mut roll)
            * target.damage_while_casting()
            * pvp
            * blow.share
            * infused.damage;
        let dealt = both * crate::passive_conditions::outgoing(&passives, &struck, taken);
        (
            crate::stats::scaled(
                crate::stats::scaled(outcome.amount, dealt) + crate::stats::scaled(ep, both),
                target.incoming_stats.damage_taken(contact),
            ),
            outcome.critical,
        )
    } else {
        fallback.record(Fallback::PlayerSkill {
            template_id,
            skill_id: skill_template(blow.skill_id),
            reason: PlayerReason::EstimatedDamage,
        });
        let amount = stats.outgoing_damage(level, 0, blow.spec.legacy_multiplier, false);
        (
            target.incoming_stats.damage(target.level, amount, contact),
            false,
        )
    };

    let mut seen_by_all = Vec::new();
    let mut struck = passive_triggers::Struck {
        categories,
        defence: crate::passive_conditions::Defence {
            critical,
            ..defence
        },
        hurt: damage > 0,
        block: None,
        // Nobody strikes back at what strikes back.
        attacker: (!blow.spec.strikes_back && block::strikes_back(at, visit.location().1, 0.0))
            .then(|| visit.game_id()),
        npc: None,
    };
    if blocks {
        let blocked = target.block_hit(block::Hit {
            damage,
            from_player: true,
            categories,
            ignores_blocks: ignores_block,
        });
        if let Some(stamina) = blocked.reported {
            seen_by_all.push(
                S_DEFEND_SUCCESS {
                    GameId: target_gid,
                    SkillId: blow.skill_id,
                    Stamina: stamina,
                    Perfect: blocked.perfect,
                }
                .encode()?,
            );
        }
        damage = blocked.damage;
        struck.block = Some(blocked.perfect);
        struck.hurt = damage > 0;
    }
    let answers = passive_triggers::answers_of(Some(catalog), target, &struck);
    let dispel = blow.skill.and_then(|skill| {
        let own = !blow.spec.second_hit && !blow.spec.late && !blow.spec.strikes_back;
        tera_assets::skill_dispel(template_id, skill.skill_id).filter(|_| own && !blocks)
    });
    if let Some(removal) = dispel {
        let _ = target.work_mailbox.try_send(WorkEvent::TakeOff(removal));
    }
    let thrown_back = target.incoming_stats.reflected(None, damage, target.hp);
    let absorbed = target.absorb(damage);
    if absorbed > 0 {
        let frame = S_ABNORMALITY_DAMAGE_ABSORB {
            Target: target_gid,
            Damage: u32::try_from(absorbed).unwrap_or(u32::MAX),
        }
        .encode()?;
        let _ = target.mailbox.try_send(frame);
    }
    let before = target.hp;
    // Such a hit still lands and drains shields.
    let unharmed = damage > 0 && immunity.blocks_hit_damage();
    let damage = if unharmed { 0 } else { damage - absorbed };
    let damage = target.limit_damage(damage);
    // A duel never kills: the beaten player keeps one HP. A battleground and a war do.
    let beaten = damage >= before;
    let killed = beaten && deadly;
    target.hp = (before - damage).max(i64::from(!killed));
    let applied = before - target.hp;
    target.struck(categories, applied);
    target.note_blow(&own_name, applied);
    // A blocked skill neither pushes nor leaves a debuff, as for monster attacks.
    let mut landed = Vec::new();
    let mut reaction = None;
    let interrupted = target.action.clone();
    let mut notices = Vec::new();
    if !blocks && !beaten {
        let mut roll = crate::damage::SplitMix(
            ((u64::from(hit_id) << 32) ^ u64::from(own_id as u32) ^ blow.skill_id).rotate_left(29),
        );
        let area = blow
            .area_reaction(at)
            .filter(|_| !immunity.blocks_reactions());
        let own = tera_assets::class_reactions(class);
        let mut shift = crate::passive_conditions::attack_shift(&passives, 153, &attack);
        let taken = crate::passive_conditions::reaction_shift(
            &target.incoming_stats.guards,
            &defence,
            categories,
        );
        shift.flat += taken.flat;
        shift.share += taken.share + target.incoming_stats.reaction_share(contact);
        let push = area.as_ref().map(|area| crate::online::Push {
            area,
            id: hit_id,
            from: crate::game::reactions::pushed_from(area, blow.xyz, blow.thrower),
            heading: blow.heading,
            strength: reaction_strength + own.pvp_strength,
            level,
            size: None,
            enraged: false,
            shift,
            critical,
            categories,
            obstacles: &obstacles,
        });
        reaction = push
            .as_ref()
            .and_then(|push| target.knock_down(catalog, push, &mut roll));
        let down = target.is_down(Instant::now());
        let mut held = target.is_held(catalog);
        for effect in blow.debuffs {
            let id = effect.abnormality_id;
            let Some(duration_ms) = catalog.abnormality_duration(id) else {
                continue;
            };
            let attempt = landing::Attempt {
                breaks_immunity: false,
                id,
                landing: effect.landing,
                strength: debuff_strength,
                shift: blow_shift,
                crowd: blow.crowd,
            };
            match target.judge_landing(catalog, &attempt, down, &mut roll) {
                landing::Verdict::Lands(time) => {
                    held |= landing::holds(catalog, id);
                    let scale = time
                        * catalog.passive_applied_duration(&active_passivities, categories, id)
                        * infused.duration;
                    let ms = crate::abnormality_rules::stretched(duration_ms, scale);
                    let strength =
                        catalog.passive_applied_strength(&active_passivities, categories, id);
                    receive(target, at, id, ms, strength, linked(id));
                    landed.push(id);
                }
                landing::Verdict::Fails(reason) => {
                    notices.extend(resisted(target, own_gid, id, reason));
                }
            }
        }
        if let Some(push) = push.filter(|_| !held && reaction.is_none()) {
            reaction = target.stagger(catalog, &push, &mut roll);
        }
        let now = Instant::now();
        let hit = Landed {
            critical,
            direction,
            reacted: reaction.is_some(),
            reaction: target.reacting(now).map(Reaction::kind),
            target: None,
        };
        let landed_hit = LandedHit {
            attack: crate::passive_conditions::Attack { critical, ..attack },
            target_held: target_held.clone(),
            killed: false,
        };
        // Debuffs of gear and glyphs (156) come with hits that did damage.
        let mut answers = Vec::new();
        if applied > 0 || absorbed > 0 || unharmed {
            answers = catalog.passive_target_abnormalities_on_hit(&active_passivities, categories);
            answers.retain(|trigger| {
                let (id, once) = (trigger.passivity, trigger.once);
                landed_hit.meets(catalog, &trigger.when(), &own_held)
                    && visit.combat.may_judge(id, once, blow.cast, target_gid)
            });
        }
        answers.extend(
            triggers
                .into_iter()
                .filter(|trigger| passive_triggers::answers_hit(trigger, &hit)),
        );
        for trigger in &answers {
            if matches!(
                trigger.event,
                Effect::AbnormalityOnReactionCaused | Effect::AbnormalityOnCrit
            ) {
                own_triggers.push(*trigger);
                continue;
            }
            let id = trigger.abnormality;
            let Some(duration_ms) = catalog.abnormality_duration(id) else {
                continue;
            };
            if !visit.combat.trigger_fires(trigger, &mut roll) {
                continue;
            }
            let attempt = landing::Attempt {
                breaks_immunity: false,
                id,
                landing: Default::default(),
                strength: debuff_strength,
                shift: Default::default(),
                crowd: 1.0,
            };
            match target.judge_landing(catalog, &attempt, target.is_down(now), &mut roll) {
                landing::Verdict::Lands(time) => {
                    let ms = crate::abnormality_rules::stretched(duration_ms, time);
                    receive(target, at, id, ms, 1.0, linked(id));
                    landed.push(id);
                }
                landing::Verdict::Fails(reason) => {
                    notices.extend(resisted(target, own_gid, id, reason));
                }
            }
        }
    }
    if reaction.is_some() {
        if let Some(action) = interrupted {
            seen_by_all.push(
                S_ACTION_END {
                    GameId: target_gid,
                    X: at[0],
                    Y: at[1],
                    Z: at[2],
                    Heading: target.heading,
                    TemplateId: target.template_id(),
                    SkillId: action.skill_id,
                    Type: crate::game::reactions::CUT_BY_REACTION,
                    ActionId: action.action_id,
                }
                .encode()?,
            );
        }
        target.interrupt();
    }
    if applied > 0 || absorbed > 0 || unharmed || reaction.is_some() {
        let mut result = S_EACH_SKILL_RESULT {
            Source: own_gid,
            Target: target_gid,
            TemplateId: template_id,
            SkillId: blow.skill_id,
            OriginSkill: blow.skill_id,
            Targeting: blow.spec.targeting_index,
            Id: hit_id,
            Value: applied,
            Type: 1,
            Crit: critical,
            StackExplode: blow.spec.exploding.is_some(),
            ..Default::default()
        };
        if let Some(reaction) = &reaction {
            reaction.show(&mut result, at);
        }
        seen_by_all.push(result.encode()?);
        seen_by_all.push(
            S_CREATURE_CHANGE_HP {
                CurHp: target.hp,
                MaxHp: target.max_hp,
                Diff: -applied,
                Type: 0,
                Target: target_gid,
                Source: own_gid,
                Crit: critical,
                ..Default::default()
            }
            .encode()?,
        );
    }
    if killed && let Some(target) = online.players.get(&opponent_id) {
        seen_by_all.push(fallen(target)?);
    }
    if applied > 0 || absorbed > 0 || !landed.is_empty() {
        online.note_rival_hit(opponent_id, own_id);
    }
    if killed {
        online.note_war_kill(opponent_id, own_id);
    }
    for &id in &landed {
        online.note_duel_debuff(opponent_id, id);
        online.note_group_duel_debuff(opponent_id, id);
    }
    for frame in &seen_by_all {
        for viewer in online.players.values().filter(|viewer| {
            viewer.id != own_id
                && (viewer.id == opponent_id || viewer.displayed.contains(&opponent_id))
        }) {
            let _ = viewer.mailbox.try_send(frame.clone());
        }
    }
    if let Some(target) = online.players.get(&opponent_id) {
        if reaction.is_some() {
            let _ = target.work_mailbox.try_send(WorkEvent::Reacted);
        }
        if killed {
            let _ = target.work_mailbox.try_send(WorkEvent::Died);
        }
        if let Some(answers) = answers.filter(|_| !beaten) {
            let _ = target.work_mailbox.try_send(answers);
        }
    }
    let hit = !seen_by_all.is_empty();
    frames.extend(seen_by_all);
    frames.extend(notices);
    if hit {
        frames.push(
            S_SHOW_HP {
                GameId: target_gid,
                CurHp: before - applied,
                MaxHp: online.players[&opponent_id].max_hp,
                Enemy: true,
                ..Default::default()
            }
            .encode()?,
        );
    }
    if beaten && !killed {
        online.beaten_in_duel(opponent_id)?;
    } else if !beaten && thrown_back > 0 {
        frames.extend(recoil(&mut online, own_id, target_gid, thrown_back)?);
    }
    drop(online);
    if !own_triggers.is_empty() {
        let seed = (u64::from(hit_id) << 32) ^ u64::from(own_id as u32) ^ blow.skill_id;
        let mut roll = crate::damage::SplitMix(seed.rotate_left(41));
        frames.extend(visit.fire_triggers(own_triggers, categories, &mut roll)?);
    }
    Ok(Some(RivalHit {
        hurt: (applied > 0).then_some(LandedHit {
            attack: Attack {
                categories: &[],
                critical,
                ..attack
            },
            target_held,
            killed,
        }),
        blocked: blocks,
        critical: critical && (applied > 0 || absorbed > 0 || unharmed),
        debuffs: landed,
    }))
}

/// Damage the opponent `source` throws back at the attacker `id` (passivity 203). It is no hit:
/// no shield keeps it away and nothing reflects it again, but an immunity against damage does.
/// It can decide the duel, which leaves one HP, or kill in a battleground
/// or a war.
fn recoil(
    online: &mut crate::online::Online,
    id: i32,
    source: u64,
    damage: i64,
) -> io::Result<Vec<Vec<u8>>> {
    let thrower = crate::online::character_id(source);
    let deadly = thrower.is_some_and(|by| online.can_kill(by, id));
    let thrower = thrower.and_then(|by| Some(online.players.get(&by)?.name.clone()));
    let Some(player) = online.players.get_mut(&id).filter(|player| player.hp > 0) else {
        return Ok(Vec::new());
    };
    if player.incoming_stats.immunity().blocks_hit_damage() {
        return Ok(Vec::new());
    }
    let before = player.hp;
    let damage = player.limit_damage(damage);
    if damage <= 0 {
        return Ok(Vec::new());
    }
    let killed = damage >= before && deadly;
    player.hp = (before - damage).max(i64::from(!killed));
    player.suffer(before - player.hp);
    if killed {
        player.killer = thrower;
    }
    let frame = S_CREATURE_CHANGE_HP {
        CurHp: player.hp,
        MaxHp: player.max_hp,
        Diff: player.hp - before,
        Type: 0,
        Target: player.game_id(),
        Source: source,
        ..Default::default()
    }
    .encode()?;
    for viewer in online
        .players
        .values()
        .filter(|viewer| viewer.id != id && viewer.displayed.contains(&id))
    {
        let _ = viewer.mailbox.try_send(frame.clone());
    }
    if let Some(by) = crate::online::character_id(source) {
        online.note_rival_hit(id, by);
        if killed {
            online.note_war_kill(id, by);
        }
    }
    if killed {
        let Some(player) = online.players.get(&id) else {
            return Ok(vec![frame]);
        };
        let life = fallen(player)?;
        let _ = player.work_mailbox.try_send(WorkEvent::Died);
        let viewers = online.players.values();
        for viewer in viewers.filter(|it| it.id != id && it.displayed.contains(&id)) {
            let _ = viewer.mailbox.try_send(life.clone());
        }
        return Ok(vec![frame, life]);
    }
    if damage >= before {
        online.beaten_in_duel(id)?;
    }
    Ok(vec![frame])
}

/// Shows that `player` is dead.
fn fallen(player: &Player) -> io::Result<Vec<u8>> {
    S_CREATURE_LIFE {
        GameId: player.game_id(),
        X: player.x,
        Y: player.y,
        Z: player.z,
        Alive: false,
        ..Default::default()
    }
    .encode()
}

/// Takes `gone` off the rival `target` and gives it abnormality `id` without a roll.
pub(super) fn take_and_give(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    target: u64,
    (gone, id): (&'static tera_assets::Removal, u32),
) {
    let mut online = visit.online().lock();
    let rivals = online.rivals(visit.character().Id);
    let Some(rival) = rivals.into_iter().find(|rival| rival.game_id() == target) else {
        return;
    };
    let _ = rival.work_mailbox.try_send(WorkEvent::TakeOff(gone));
    if let Some(duration) = catalog.abnormality_duration(id) {
        receive(rival, position(rival), id, duration, 1.0, Vec::new());
        let rival = rival.id;
        online.note_duel_debuff(rival, id);
    }
}

/// Hands abnormality `id`, which has landed, to the session of `target`.
fn receive(
    target: &Player,
    at: [f32; 3],
    id: u32,
    duration_ms: u64,
    strength: f64,
    links: Vec<crate::stat_sheet::LinkedStat>,
) {
    let _ = target.work_mailbox.try_send(WorkEvent::Abnormality {
        origin: at,
        radius: 500.0,
        id,
        duration_ms,
        links,
        strength,
        from: None,
    });
}

/// Tells `target` that it resisted abnormality `id`; returns what the attacker is told.
fn resisted(
    target: &Player,
    attacker: u64,
    id: u32,
    reason: Option<landing::Reason>,
) -> Option<Vec<u8>> {
    if reason == Some(landing::Reason::Resisted)
        && let Some(notice) = landing::resist_notice(attacker, id)
    {
        let _ = target.mailbox.try_send(notice);
    }
    landing::failure_notice(target.game_id(), id, reason?)
}
