// SPDX-License-Identifier: AGPL-3.0-only
//! Hit resolution against NPC targets and the boss gauge.

use super::triggers::Prey;
use super::*;
use crate::game::passive_triggers::{AFTER_HIT, Landed};
use crate::game::target_count::{self, Crowd};
use crate::passive_conditions::{Attack, LandedHit};
use std::collections::BTreeSet;
use tera_datacenter::TargetAbnormality;

/// One targeting of a skill: its action, skill, origin, reach, hit rules and chosen target.
pub(super) struct Strike {
    pub(super) action_id: Option<u32>,
    /// The use of the skill it belongs to, when its action may be over.
    pub(super) cast: Option<u32>,
    /// The projectile that lies or flies there and strikes on its own.
    pub(super) projectile: Option<u64>,
    pub(super) skill_id: u64,
    pub(super) xyz: [f32; 3],
    pub(super) heading: i16,
    pub(super) reach: Reach,
    pub(super) spec: HitSpec,
    pub(super) target: u64,
    /// When it was due.
    pub(super) at: tokio::time::Instant,
}

/// Share of a per-target gain a small monster gives (`WorldData` `MpBonusAdjust`,
/// `HpBonusAdjust` and `StBonusAdjust`); larger ones and players give all of it.
const SMALL_TARGET_GAIN: f64 = 0.34;

/// A struck target: where it stands and faces, and whether a stun held it before the hit.
struct Struck {
    xyz: [f32; 3],
    heading: i16,
    stunned: bool,
}

/// The hatred that a strike without power draws; `None` when it does nothing to its target.
///
/// A debuff or a push `works` whether or not its skill names any. An emulator choice: it draws one
/// point at least, as a hit does, or the monster would walk home and lose the debuff there.
fn provocation(template_id: u32, skill_id: u32, works: bool) -> Option<tera_assets::SkillAggro> {
    let named = tera_assets::skill_aggro(template_id, skill_id);
    if !works {
        return named;
    }
    let named = named.unwrap_or_default();
    Some(tera_assets::SkillAggro {
        aggro: named.aggro.max(1.0),
        ..named
    })
}

/// Queues the skill's `second_hit` targetings around each target that a targeting with the same
/// `Targeting@id` just struck: they start where the target stands and face as it does. Each
/// looks for its targets anew, so in a crowd everybody is struck once for each one struck first
/// (Confirmed). Their time counts from `at`, when the first one was due.
fn schedule_second_hits(
    visit: &mut Visit,
    skill: &tera_datacenter::PlayerSkill,
    (action_id, skill_id): (u32, u64),
    first: &HitSpec,
    struck_at: &[Struck],
    at: tokio::time::Instant,
) {
    // Cascade of Stuns and its kin only follow up on a target that a stun already held.
    let needs_stun =
        tera_assets::second_hit_needs_reaction(visit.template_id(), skill_template(skill_id));
    let starts: Vec<_> = struck_at
        .iter()
        .filter(|struck| !needs_stun || struck.stunned)
        .collect();
    if first.second_hit || starts.is_empty() {
        return;
    }
    let speed = visit.cast_speed(&skill.categories);
    for (place, impact) in skill.impacts.iter().enumerate() {
        let harmless = impact.power <= 0.0
            && !skill.target_abnormalities.iter().any(|effect| {
                effect.second_hit && effect.delay_ms == impact.delay_ms.max(0) as u32
            });
        if !impact.second_hit || harmless || impact.targeting_id != first.targeting_id {
            continue;
        }
        let mut spec = HitSpec {
            power: impact.power,
            targeting_ms: impact.delay_ms.max(0) as u32,
            targeting_id: impact.targeting_id,
            reaction: impact.areas.iter().find_map(|area| area.reaction),
            second_hit: true,
            strikes_back: false,
            ..*first
        }
        .with_targeting(impact.targeting_index.map_or(place, |index| index as usize));
        spec.legacy_multiplier *= impact.damage_multiplier;
        let due_at = at
            + Duration::from_millis(scale_ms(impact.delay_ms.max(0), speed) as u64)
            + Duration::from_millis(tera_assets::second_hit_delay_ms(
                visit.template_id(),
                skill_template(skill_id),
            ));
        visit
            .combat
            .pending_hits
            .extend(starts.iter().map(|struck| PendingHit {
                due_at,
                action_id,
                skill_id,
                reach: Reach::authored(&impact.areas, Default::default()),
                spec,
                target: 0,
                origin: Some(struck.xyz),
                heading: Some(struck.heading),
                // It follows a strike that has landed, so a cut does not stop it (Confirmed).
                launched_at: Some(at),
                projectile: None,
            }));
    }
}

/// Farther than anybody gets before a debuff that follows a strike.
const ANYWHERE: f32 = 2_000.0;

/// Queues the debuffs of `skill` that follow the targeting of `first` (`delayed` targetings) for
/// those whom it has `struck`, wherever they are by then. A cut does not stop them.
fn schedule_late_debuffs(
    visit: &mut Visit,
    skill: &tera_datacenter::PlayerSkill,
    (action_id, skill_id): (u32, u64),
    first: &HitSpec,
    struck: &[u64],
    at: tokio::time::Instant,
) {
    if first.late || first.second_hit || struck.is_empty() {
        return;
    }
    let follows = |debuff: &&TargetAbnormality| debuff.after == Some(first.targeting_id);
    let debuffs = skill.target_abnormalities.iter().filter(follows);
    let times: BTreeSet<_> = debuffs.map(|debuff| debuff.delay_ms).collect();
    if times.is_empty() {
        return;
    }
    let speed = visit.cast_speed(&skill.categories);
    for delay_ms in times {
        let mut spec = HitSpec::new(Some(skill), 0.0, 0.0, delay_ms);
        (spec.late, spec.harmless) = (true, true);
        // It is no targeting that strikes once for a cast, nor one with rules of its own.
        (spec.targeting_id, spec.targeting_index) = (-1, -1);
        let due_at = at + Duration::from_millis(scale_ms(delay_ms as i32, speed) as u64);
        let hits = struck.iter().map(|&target| PendingHit {
            due_at,
            action_id,
            skill_id,
            reach: Reach {
                explicit_only: true,
                ..Reach::area(ANYWHERE, 360.0, 1)
            },
            spec,
            target,
            origin: None,
            heading: None,
            launched_at: Some(at),
            projectile: None,
        });
        visit.combat.pending_hits.extend(hits);
    }
}

pub(super) async fn resolve_skill_hits(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    strike: Strike,
    timing: Option<(
        &crate::timing::Trace,
        tokio::time::Instant,
        tokio::time::Instant,
    )>,
) -> io::Result<Vec<Vec<u8>>> {
    let Strike {
        action_id,
        cast,
        projectile,
        skill_id,
        xyz,
        heading,
        reach,
        spec,
        target: explicit_target,
        at,
    } = strike;
    // For passivities that count once per skill use.
    let cast = cast.or(action_id);
    let mut frames = Vec::new();
    let mut kills = Vec::new();
    // Abnormalities this hit put on monsters, for abnormality quest tasks.
    let space = visit.world_space();
    let char_id = visit.character().Id;
    let template_id = visit.template_id();
    let raw_skill_id = skill_template(skill_id);
    let party = visit.party_id();
    let air_rule =
        tera_assets::skill_air_reaction(template_id, raw_skill_id, spec.targeting_index as usize);
    let skill_info = catalog.combat.player_skill(template_id, raw_skill_id);
    let effects = skill_info.map_or(&[][..], |skill| skill.self_abnormalities.as_slice());
    // The Edge of this moment counts for every target of the strike.
    let mut strong = spec.landing(&catalog, visit, skill_info);
    let (shot, gain) = visit.combat.overcharged_shot;
    if cast == Some(shot) {
        strong.power *= 1.0 + gain;
    }
    // Debuffs this targeting puts on the enemies it strikes.
    let mut debuffs: Vec<TargetAbnormality> = skill_info
        .map_or(&[][..], |skill| skill.target_abnormalities.as_slice())
        .iter()
        .filter(|effect| {
            effect.delay_ms == spec.targeting_ms
                && effect.second_hit == spec.second_hit
                && effect.after.is_some() == spec.late
        })
        .copied()
        .collect();
    debuffs.sort_by_key(|effect| effect.abnormality_id);
    debuffs.dedup_by_key(|effect| effect.abnormality_id);
    let multi_hit = effects.iter().any(|effect| effect.on_hit)
        || air_rule.is_some()
        || (spec.targeting_index > 0
            && tera_assets::skill_air_reaction(template_id, raw_skill_id, 0).is_some());
    let marking = runemarks::Marking::of(
        template_id,
        raw_skill_id,
        &reach,
        spec.targeting_index as u32,
    );
    let mut landed = false;
    // The strike met a target, hurt or not.
    let mut reached = false;
    // It cost somebody HP.
    let mut hurt = false;
    // The buff whose weak side a strike found.
    let mut found_weakness = None;
    // Struck targets weighed by their size, for gains per target.
    let mut gain_weight = 0.0_f64;
    let mut struck_npcs: Vec<QuestNpc> = Vec::new();
    // Everybody it met, for the runemarks.
    let mut met: Vec<runemarks::Met> = Vec::new();
    // Where the struck targets stand and face, for second hits.
    let mut struck_at: Vec<Struck> = Vec::new();
    // Whom debuffs may follow that come later.
    let mut followed: Vec<u64> = Vec::new();
    let brings_late = skill_info.is_some_and(|skill| {
        let mut debuffs = skill.target_abnormalities.iter();
        !spec.late && debuffs.any(|debuff| debuff.after == Some(spec.targeting_id))
    });
    let infused = visit.infused(cast);
    let active_passivities = visit.active_passivity_ids();
    let held_passives = visit.conditional_passives();
    let skill_effects = visit.skill_effects();
    let skill_categories = skill_info.map_or(&[][..], |skill| skill.categories.as_slice());
    // What the attacker's passivities make of the time and strength of a debuff.
    let potency = |id: u32| {
        (
            catalog.passive_applied_duration(&active_passivities, skill_categories, id)
                * infused.duration,
            catalog.passive_applied_strength(&active_passivities, skill_categories, id),
        )
    };
    let cooldown_cuts = catalog.passive_cooldown_cuts(&active_passivities, skill_categories);
    let restores = catalog.passive_hit_restores(&active_passivities, skill_categories);
    let triggers = catalog.passive_triggers(&active_passivities, skill_categories, &AFTER_HIT);
    // Who was struck, for passivities that count each target once per skill use.
    let mut struck_ids: Vec<u64> = Vec::new();
    // What each of them was like, for the passivities that answer.
    let mut blows: Vec<LandedHit> = Vec::new();
    // Extracted targetings carry their areas and `Effect@atk`, so a zero power is authored, not
    // missing data.
    let authored_power = spec.harmless
        || skill_info
            .is_some_and(|skill| skill.impacts.iter().any(|impact| !impact.areas.is_empty()));
    let level = i64::from(visit.character().Level.max(1));
    let dispel = tera_assets::skill_dispel(template_id, raw_skill_id)
        .filter(|_| !spec.second_hit && !spec.late && !spec.strikes_back);
    let condition =
        tera_assets::skill_target_condition(template_id, raw_skill_id, spec.targeting_index);
    let struck_before = |target: u64| {
        let active = visit.combat.active_skill.as_ref();
        active.is_some_and(|active| active.hit_targets.iter().any(|&(_, id)| id == target))
    };
    let meets = |target: u64, held: &[u32]| {
        condition.is_none_or(|asked| {
            let carries = |kinds: &[i32]| {
                held.iter()
                    .any(|&id| kinds.contains(&catalog.abnormality_kind(id)))
            };
            (asked.kinds.is_empty() || carries(&asked.kinds))
                && !carries(&asked.not_kinds)
                && (!asked.struck || struck_before(target))
        })
    };
    let mut found = npcs.lock().targets_by_area(
        space,
        &visit.visible_npcs,
        crate::npcs::TargetQuery {
            origin: xyz,
            heading,
            areas: &reach.areas,
            range: reach.range,
            angle_deg: reach.angle,
            max_targets: reach.max_targets,
            explicit_target,
            explicit_locked: visit.combat.fired_locks.holds(action_id, explicit_target),
            explicit_only: reach.explicit_only,
        },
    );
    if condition.is_some() {
        let registry = npcs.lock();
        found.retain(|&(id, _)| meets(id, &registry.abnormality_ids(id)));
    }
    let rivals: Vec<(u64, [f32; 3])> = {
        let mut rivals = visit.rivals();
        if condition.is_some() {
            let online = visit.online().lock();
            rivals.retain(|&(id, _)| {
                let rival = crate::online::character_id(id);
                let rival = rival.and_then(|id| online.players.get(&id));
                rival.is_some_and(|rival| meets(id, &rival.held_abnormalities()))
            });
        }
        rivals
    };
    let taken = explicit_target != 0 && found.iter().any(|&(id, _)| id == explicit_target);
    let crowd = tera_assets::multi_hit_landing(template_id, raw_skill_id, found.len() as u32);
    let reaction_strength = visit.reaction_strength();
    let caster = visit.location().1;
    let thrower = projectile.map_or(xyz, |_| caster);
    let pushed_from = |area: &tera_datacenter::AreaReaction| {
        crate::game::reactions::pushed_from(area, xyz, thrower)
    };
    // How the hit pushes a monster that stands at `body`.
    let area_reaction = |body: Option<crate::game::hit_area::Body>| {
        crate::npcs::area_reaction(&reach.areas, xyz, heading, body?, spec.reaction)
    };
    let strength = visit.debuff_strength();
    // Slices sharing a positive `Targeting@id` strike each
    // target once per cast; `-1` hits are independent. Catalogs without IDs keep one hit per
    // cast unless the skill authors on-hit effects or air reactions. A second hit looks for its
    // targets anew, and the one it starts from is among them. What a perfect block strikes back
    // with leaves the attacker to the strike of the skill itself.
    let once_per = match spec.targeting_id {
        _ if spec.second_hit || spec.strikes_back || projectile.is_some() => None,
        id if id > 0 => Some(id),
        0 if !multi_hit => Some(0),
        _ => None,
    };
    // The more targets an area takes, the less each of them suffers.
    // A projectile strikes nobody twice with targetings of the same positive ID either.
    let by = projectile.filter(|_| spec.targeting_id > 0 && !spec.second_hit);
    let struck_already = |target: u64| {
        let struck = |by| (by, spec.targeting_id, target);
        if by.is_some_and(|by| visit.combat.struck_by.contains(&struck(by))) {
            return true;
        }
        let active = visit.combat.active_skill.as_ref();
        active.zip(once_per).is_some_and(|(active, group)| {
            Some(active.action_id) == action_id && active.hit_targets.contains(&(group, target))
        })
    };
    let rivals_struck = if reach.areas.is_empty() || reach.explicit_only {
        0
    } else {
        let touched = rivals::in_reach(visit, &reach, xyz, heading).into_iter();
        let meets = |id| rivals.iter().any(|&(rival, _)| rival == id);
        touched
            .filter(|&(id, ..)| meets(id) && !struck_already(id))
            .count()
    };
    let struck: Vec<_> = found
        .iter()
        .map(|&(id, area)| (!struck_already(id)).then_some(area))
        .collect();
    let places = target_count::places(&struck, rivals_struck);
    let spread = (
        skill_info.map_or_else(Default::default, |skill| skill.spread),
        tera_assets::target_count_exception(template_id, raw_skill_id),
    );
    let bonus = catalog.passive_target_count_bonus(&active_passivities, skill_categories);
    let share_of = |crowd: Crowd, contact| {
        // An arrow or a shell meets one after the other.
        let crowd = if reach.explicit_only {
            Crowd::on_the_way(spec.nth as usize)
        } else {
            crowd
        };
        crowd.share(spread, bonus, &skill_effects, contact)
    };
    // The marks of this moment count for every target.
    let targets: Vec<_> = found
        .into_iter()
        .zip(places)
        .filter_map(|((id, _), place)| Some((id, place, visit.marked(&marking, id)?)))
        .collect();
    let debuffs_for = |marked: &runemarks::Marked| -> Vec<TargetAbnormality> {
        let meant = |debuff: &&TargetAbnormality| {
            let place = debuff.place;
            place.is_none_or(|place| marking.allows(place, marked))
        };
        debuffs.iter().filter(meant).copied().collect()
    };
    for (target_id, place, marked) in targets {
        if let Some(projectile) = by
            && !visit
                .combat
                .struck_by
                .insert((projectile, spec.targeting_id, target_id))
        {
            continue;
        }
        let debuffs = debuffs_for(&marked);
        if let Some(group) = once_per
            && let Some(aid) = action_id
            && let Some(active) = visit.combat.active_skill.as_mut()
            && active.action_id == aid
            && !active.hit_targets.insert((group, target_id))
        {
            continue;
        }
        // It neither marks nor pushes, and brings no debuff.
        if npcs.lock().is_missed(space, target_id) {
            continue;
        }
        visit.combat.next_hit_id = visit.combat.next_hit_id.wrapping_add(1).max(1);
        let hit_id = visit.combat.next_hit_id;
        // Zero-power air-reaction-only targetings (e.g. Valkyrie Leaping Slash slam-down)
        // emit the chained air reaction without dealing damage.
        if spec.power <= 0.0
            && let Some(rule) = air_rule
        {
            let body = npcs.lock().npc_body(space, target_id);
            let Some(air) = npcs.lock().apply_air_reaction(space, target_id, xyz, rule) else {
                continue;
            };
            met.extend(body.map(|(at, ..)| runemarks::Met::plain(target_id, at, marked)));
            let hit_pkt = S_EACH_SKILL_RESULT {
                Source: visit.game_id(),
                Target: target_id,
                TemplateId: template_id,
                SkillId: skill_id,
                OriginSkill: skill_id,
                Targeting: spec.targeting_index,
                Area: 0,
                Id: hit_id,
                Value: 0,
                Type: 0,
                ReactionEnable: true,
                ReactionAir: true,
                ReactionAirChain: air.chain,
                ReactionX: air.reaction_xyz[0],
                ReactionY: air.reaction_xyz[1],
                ReactionZ: air.reaction_xyz[2],
                ReactionHeading: air.reaction_heading,
                ReactionSkillId: air.reaction_skill_id,
                ReactionStage: 0,
                ReactionId: air.reaction_id,
                ..Default::default()
            }
            .encode()?;
            visit.broadcast_npc_viewers(target_id, &hit_pkt);
            frames.push(hit_pkt);
            continue;
        }
        // Authored targetings without attack power (Battle Cry, Infuriate, Charging Slash)
        // deal no damage; estimating one turned them into full hits. They only carry the
        // skill's aggro, taunt and debuffs.
        if spec.power <= 0.0 && authored_power {
            let body = npcs.lock().npc_body(space, target_id);
            met.extend(body.map(|(at, ..)| runemarks::Met::plain(target_id, at, marked)));
            let threat_scale = visit
                .stat_sheet()
                .get(crate::stat_sheet::Stat::Threat)
                .max(0.0)
                * catalog.passive_skill_threat_scale(&active_passivities, skill_categories)
                * infused.aggro
                * visit.hatred_factor(skill_categories);
            // Mana Volley names one that lasts no time: it does nothing to its targets.
            let size = npcs.lock().attack_context(space, target_id, xyz, char_id);
            let size = size.map(|context| context.size);
            let afflicts = debuffs
                .iter()
                .any(|debuff| crate::game::landing::may_land(&debuff.landing, size));
            let pushes = size.is_some_and(|size| {
                let area = area_reaction(npcs.lock().hit_body(space, target_id));
                area.is_some_and(|area| area.works_on(size))
            });
            let works = afflicts || pushes || brings_late || dispel.is_some();
            let Some(outcome) = npcs.lock().apply_attack_threat(
                space,
                target_id,
                &crate::npcs::AggroSource {
                    char_id,
                    xyz,
                    skill_categories,
                    scale: threat_scale,
                    party,
                    effect: provocation(template_id, raw_skill_id, works),
                },
            ) else {
                continue;
            };
            struck_npcs.push(outcome.template.key);
            followed.push(target_id);
            let status = if outcome.aggro_target_game_id != 0 {
                NpcStatus::Combat
            } else {
                NpcStatus::Peace
            };
            let status_pkt = status.encode_with_enrage(
                outcome.npc_id,
                compute_hp_level(outcome.hp, outcome.max_hp),
                outcome.aggro_target_game_id,
                outcome.enraged,
                outcome.remaining_enrage_ms,
            )?;
            visit.broadcast_npc_viewers(outcome.npc_id, &status_pkt);
            frames.push(status_pkt);
            let sheet = visit.stat_sheet();
            let body = npcs.lock().hit_body(space, target_id);
            let mut roll = crate::damage::SplitMix(
                ((u64::from(hit_id) << 32) ^ target_id ^ skill_id).rotate_left(23),
            );
            let area = area_reaction(body);
            let push = area.as_ref().map(|area| crate::online::Push {
                area,
                id: hit_id,
                from: pushed_from(area),
                heading,
                strength: reaction_strength,
                level: level as i32,
                size: None,
                enraged: false,
                shift: Default::default(),
                critical: false,
                categories: skill_categories,
                obstacles: &crate::npcs::OPEN,
            });
            let thrown =
                push.and_then(|push| npcs.lock().react(space, target_id, &push, false, &mut roll));
            strip(&npcs, visit, target_id, dispel, &mut frames);
            let mut notices = afflict(
                &npcs,
                visit,
                &debuffs,
                &Affliction {
                    space,
                    target: outcome.npc_id,
                    // Without damage there is no hit to give the passivities a context.
                    shift: Default::default(),
                    crowd,
                    strength,
                    caster_stats: &sheet,
                    seed: (u64::from(hit_id) << 32) ^ target_id ^ skill_id,
                },
                &potency,
            );
            let reaction = thrown.or_else(|| {
                let mut registry = npcs.lock();
                registry.react(space, target_id, &push?, true, &mut roll)
            });
            let reacted = reaction.is_some();
            if let Some(started) = reaction {
                let mut result = S_EACH_SKILL_RESULT {
                    Source: visit.game_id(),
                    Target: target_id,
                    TemplateId: template_id,
                    SkillId: skill_id,
                    OriginSkill: skill_id,
                    Targeting: spec.targeting_index,
                    Id: hit_id,
                    Type: 0,
                    ..Default::default()
                };
                started.reaction.show(&mut result, started.at);
                for frame in started.interruption.into_iter().chain([result.encode()?]) {
                    visit.broadcast_npc_viewers(target_id, &frame);
                    frames.push(frame);
                }
            }
            let begun = std::mem::take(&mut notices.begun);
            notices.send(visit, target_id, &mut frames);
            frames.extend(place_swap::mark(&npcs, visit, target_id, &begun)?);
            let place = npcs.lock().npc_position(space, target_id);
            if let Some(at) = place {
                let target = (target_id, at);
                frames.extend(visit.receive_from_debuffs(&catalog, &begun, target, &mut roll)?);
            }
            let size = Some(outcome.template.size);
            let shouted = visit.glyphs_without_a_blow(skill_categories, size).theirs;
            if !shouted.is_empty() {
                let prey = Prey {
                    npcs: &npcs,
                    space,
                    id: target_id,
                    strength,
                    caster_stats: &sheet,
                };
                for trigger in shouted {
                    let (id, once) = (trigger.passivity, trigger.once);
                    if visit.combat.may_judge(id, once, cast, target_id)
                        && visit.combat.trigger_fires(&trigger, &mut roll)
                    {
                        prey.afflict(visit, trigger.abnormality, &mut roll, &mut frames);
                    }
                }
            }
            // A shout can throw its target down, which answers like any hit that does.
            if reacted && !triggers.is_empty() {
                let hit = Landed {
                    critical: false,
                    direction: crate::damage::Direction::Front,
                    reacted,
                    reaction: npcs.lock().reaction_kind(space, target_id),
                    target: Some(outcome.template.size),
                };
                let prey = Prey {
                    npcs: &npcs,
                    space,
                    id: target_id,
                    strength,
                    caster_stats: &sheet,
                };
                prey.answer(visit, &triggers, &hit, &mut roll, &mut frames)?;
            }
            continue;
        }
        let (stood, stunned, body) = {
            let registry = npcs.lock();
            (
                registry.npc_body(space, target_id),
                registry.is_stunned(space, target_id, &catalog),
                registry.hit_body(space, target_id),
            )
        };
        let mut chance = crate::damage::SplitMix(
            ((u64::from(hit_id) << 32) ^ target_id ^ skill_id).rotate_left(41),
        );
        let passives = crate::passive_conditions::rolled(&held_passives, &mut chance);
        let (target_held, target_down) = {
            let registry = npcs.lock();
            let reaction = registry.reaction_kind(space, target_id);
            let down = reaction == Some(crate::game::reactions::ReactionKind::Knockdown);
            (registry.abnormality_ids(target_id), down)
        };
        let passives = crate::passive_conditions::Held {
            catalog: Some(&catalog),
            target: &target_held,
            attacker: &visit.held_abnormalities(),
        }
        .sift(passives);
        let stats = visit.combat_stats();
        let sheet = visit.strike_sheet(skill_categories);
        let vitals = visit.vitals();
        let mut attack_ctx = npcs
            .lock()
            .attack_context(space, target_id, xyz, char_id)
            .map(|ctx| crate::passive_conditions::Attack {
                categories: skill_categories,
                direction: ctx.direction,
                target_size: Some(ctx.size),
                target_species: ctx.species,
                target_hp: ctx.hp_ratio,
                own_hp: vitals.hp as f64 / vitals.max_hp.max(1) as f64,
                target_enraged: ctx.enraged,
                target_has_aggro_on_self: ctx.aggro_on_attacker,
                target_in_reaction: ctx.in_reaction,
                target_down,
                target_airborne: ctx.airborne,
                critical: false,
                weak_side: false,
            });
        // Some skills grow stronger with the HP that they or their targets have lost.
        let by_hp = attack_ctx.as_ref().map_or(1.0, |attack| {
            tera_assets::power_by_hp(template_id, raw_skill_id, attack.own_hp, attack.target_hp)
        });
        let contact = crate::skill_effects::Contact {
            categories: skill_categories,
            other: attack_ctx.as_ref().and_then(|attack| attack.target_size),
        };
        let mut defender = (spec.power > 0.0)
            .then(|| npcs.lock().defender(space, target_id, xyz))
            .flatten();
        let weakness = stood
            .as_ref()
            .and_then(|&(at, ..)| visit.finds_weakness((target_id, at), skill_categories));
        if weakness.is_some() || crate::skill_effects::strikes_from_behind(&skill_effects, contact)
        {
            let weak = weakness.is_some();
            weak_direction::turn_to_back(attack_ctx.as_mut(), defender.as_mut(), weak);
        }
        let (damage, ep_damage, is_crit) = if let Some((defender, direction)) = defender {
            let mut attacker = crate::damage::Attacker::player(
                visit.character().Class,
                level as i32,
                stats.gear.min_atk,
                stats.gear.max_atk,
                stats.power_bonus,
            )
            .with_stats(&sheet);
            attacker.critical_power += sheet
                .get(crate::stat_sheet::Stat::MonsterCritPower)
                .max(0.0);
            if let Some(ref attack) = attack_ctx {
                attacker.critical_power += crate::passive_conditions::crit_power_bonus(
                    &passives,
                    attack,
                    tera_assets::class_stats(visit.character().Class).critical_power,
                );
            }
            attacker.critical_power *=
                catalog.passive_crit_power_scale(&active_passivities, skill_categories);
            if let Some(ref attack) = attack_ctx {
                crate::passive_conditions::against_species(&passives, attack, &mut attacker);
            }
            let hit = crate::damage::Hit {
                power: strong.power * marked.share * by_hp,
                physical_factor: f64::from(spec.physical_factor),
                magical_factor: f64::from(spec.magical_factor),
                damage_type: spec.damage_type,
                ignore_defence_rate: 0.0,
                critical_rate: tera_assets::targeting_critical_rate(
                    template_id,
                    raw_skill_id,
                    spec.targeting_index,
                ),
                critical_passives: attack_ctx
                    .as_ref()
                    .map_or_else(Default::default, |attack| {
                        crate::passive_conditions::critical_chance(&passives, attack).plus(
                            crate::skill_effects::critical_chance(&skill_effects, contact),
                        )
                    })
                    .times(strong.exploding.unwrap_or(1.0)),
                direction,
            };
            let seed = (u64::from(hit_id) << 32) ^ u64::from(char_id as u32) ^ skill_id;
            let outcome = crate::damage::resolve(
                &attacker,
                &defender,
                &hit,
                &mut crate::damage::SplitMix(seed),
            );
            if let Some(attack) = &mut attack_ctx {
                attack.critical = outcome.critical;
            }
            let ep = attack_ctx.as_ref().map_or(0.0, |attack| {
                crate::passive_conditions::ep_attack(&passives, attack)
                    * tera_assets::ep_attack(visit.character().Class)
            });
            let extra = crate::damage::ep_damage(&attacker, &defender, &hit, ep, outcome.critical);
            (outcome.amount, extra, outcome.critical)
        } else {
            visit.fallback_usage.record(Fallback::PlayerSkill {
                template_id,
                skill_id: skill_template(skill_id),
                reason: PlayerReason::EstimatedDamage,
            });
            // Deterministic-spread crit & variance roll seeded by hit_id.
            let roll = hit_id.wrapping_mul(2_654_435_761) % 10_000;
            let is_crit = roll < spec.legacy_crit_bp;
            let variance = i64::from(hit_id.wrapping_mul(224_682_251) % (80 + level as u32 * 15));
            (
                stats.outgoing_damage(level as i32, variance, spec.legacy_multiplier, is_crit),
                0,
                is_crit,
            )
        };
        let damage = match attack_ctx {
            Some(ref attack) => {
                let mut roll =
                    crate::damage::SplitMix((u64::from(hit_id) << 32) ^ target_id ^ skill_id);
                let dealt = crate::skill_effects::damage_dealt(&skill_effects, contact, &mut roll);
                let dealt = dealt * share_of(place, contact) * infused.damage;
                let damage = crate::stats::scaled(damage, dealt);
                let scale = crate::passive_conditions::outgoing(&passives, attack, 0.0);
                ((damage as f64 * scale).round() as i64).max(i64::from(damage > 0))
                    + crate::stats::scaled(ep_damage, dealt)
            }
            None => damage,
        };
        let threat_scale = sheet.get(crate::stat_sheet::Stat::Threat).max(0.0)
            * catalog.passive_skill_threat_scale(&active_passivities, skill_categories)
            * infused.aggro
            * visit.hatred_factor(skill_categories);
        let (outcome, air_reaction, applied) = {
            let mut registry = npcs.lock();
            let Some(outcome) = registry.apply_attack_damage(
                space,
                target_id,
                &crate::npcs::AggroSource {
                    char_id,
                    xyz,
                    skill_categories,
                    scale: threat_scale,
                    party,
                    effect: tera_assets::skill_aggro(template_id, skill_template(skill_id)),
                },
                damage,
            ) else {
                continue;
            };
            let air = if !outcome.killed {
                air_rule.and_then(|rule| registry.apply_air_reaction(space, target_id, xyz, rule))
            } else {
                None
            };
            (outcome, air, timing.map(|_| tokio::time::Instant::now()))
        };
        reached = true;
        visit.combat.pve_dealt_at = Some(tokio::time::Instant::now());
        // The caster's summons go after what the caster strikes.
        npcs.lock().note_owner_target(char_id, outcome.npc_id);
        // A strike that does nothing leaves the weak side open.
        if outcome.applied_damage + outcome.part_damage > 0 {
            hurt = true;
            found_weakness = found_weakness.or(weakness);
        }
        if outcome.landed {
            followed.push(outcome.npc_id);
            landed = true;
            struck_ids.push(outcome.npc_id);
            blows.push(LandedHit {
                attack: attack_ctx.unwrap_or(Attack {
                    target_size: Some(outcome.template.size),
                    target_species: outcome.template.species,
                    critical: is_crit,
                    ..Attack::of(skill_categories)
                }),
                target_held,
                killed: outcome.killed,
            });
            gain_weight += match outcome.template.size {
                tera_datacenter::NpcSize::Small => SMALL_TARGET_GAIN,
                _ => 1.0,
            };
            struck_at.extend(stood.map(|(xyz, heading, _)| Struck {
                xyz,
                heading,
                stunned,
            }));
        }
        struck_npcs.push(outcome.template.key);
        if let Some(((trace, due, dispatch), applied)) = timing.zip(applied) {
            trace.record(crate::timing::Sample {
                event: "player_hit",
                space: Some(space),
                due,
                dispatch,
                applied,
            });
        }
        let mut hit_result = S_EACH_SKILL_RESULT {
            Source: visit.game_id(),
            Target: outcome.npc_id,
            TemplateId: template_id,
            SkillId: skill_id,
            OriginSkill: skill_id,
            Targeting: spec.targeting_index,
            Area: 0,
            Id: hit_id,
            Value: outcome.applied_damage + outcome.part_damage,
            Type: 1,
            Crit: is_crit,
            StackExplode: strong.exploding.is_some(),
            ..Default::default()
        };
        // A knockdown comes before the debuffs of the hit, a stagger after them.
        let mut roll = crate::damage::SplitMix(
            ((u64::from(hit_id) << 32) ^ outcome.npc_id ^ skill_id).rotate_left(23),
        );
        let struck = outcome.landed && !outcome.killed;
        let area = area_reaction(body).filter(|_| struck && air_reaction.is_none());
        let push = area.as_ref().map(|area| crate::online::Push {
            area,
            id: hit_id,
            from: pushed_from(area),
            heading,
            strength: reaction_strength,
            level: level as i32,
            size: None,
            enraged: false,
            shift: attack_ctx.as_ref().map_or_else(Default::default, |attack| {
                crate::passive_conditions::attack_shift(&passives, 153, attack)
            }),
            critical: is_crit,
            categories: skill_categories,
            obstacles: &crate::npcs::OPEN,
        });
        let thrown = push.and_then(|push| {
            npcs.lock()
                .react(space, outcome.npc_id, &push, false, &mut roll)
        });
        let mut notices = Notices::default();
        if struck {
            strip(&npcs, visit, outcome.npc_id, dispel, &mut frames);
            notices = afflict(
                &npcs,
                visit,
                &debuffs,
                &Affliction {
                    space,
                    target: outcome.npc_id,
                    shift: attack_ctx.as_ref().map_or_else(Default::default, |attack| {
                        crate::passive_conditions::attack_shift(&passives, 154, attack)
                    }),
                    crowd,
                    strength,
                    caster_stats: &sheet,
                    seed: (u64::from(hit_id) << 32) ^ target_id ^ skill_id,
                },
                &potency,
            );
        }
        let reaction = thrown.or_else(|| {
            let mut registry = npcs.lock();
            registry.react(space, outcome.npc_id, &push?, true, &mut roll)
        });
        let reacted = reaction.is_some();
        if let Some(started) = reaction {
            started.reaction.show(&mut hit_result, started.at);
            if let Some(frame) = started.interruption {
                visit.broadcast_npc_viewers(outcome.npc_id, &frame);
                frames.push(frame);
            }
        }
        if let Some(air) = air_reaction {
            hit_result.ReactionEnable = true;
            hit_result.ReactionAir = true;
            hit_result.ReactionAirChain = air.chain;
            hit_result.ReactionX = air.reaction_xyz[0];
            hit_result.ReactionY = air.reaction_xyz[1];
            hit_result.ReactionZ = air.reaction_xyz[2];
            hit_result.ReactionHeading = air.reaction_heading;
            hit_result.ReactionSkillId = air.reaction_skill_id;
            hit_result.ReactionStage = 0;
            hit_result.ReactionId = air.reaction_id;
        }
        let hit_pkt = hit_result.encode()?;
        let hp_pkt = S_CREATURE_CHANGE_HP {
            CurHp: outcome.hp,
            MaxHp: outcome.max_hp,
            Diff: -outcome.applied_damage,
            Type: 0,
            Target: outcome.npc_id,
            Source: visit.game_id(),
            Crit: is_crit,
            ..Default::default()
        }
        .encode()?;
        let status = if outcome.killed {
            NpcStatus::Dead
        } else if outcome.aggro_target_game_id != 0 {
            NpcStatus::Combat
        } else {
            NpcStatus::Peace
        };
        let status_pkt = status.encode_with_enrage(
            outcome.npc_id,
            compute_hp_level(outcome.hp, outcome.max_hp),
            outcome.aggro_target_game_id,
            outcome.enraged,
            outcome.remaining_enrage_ms,
        )?;
        let show_hp_pkt = S_SHOW_HP {
            GameId: outcome.npc_id,
            CurHp: outcome.hp,
            MaxHp: outcome.max_hp,
            Enemy: !outcome.template.is_villager,
            ..Default::default()
        }
        .encode()?;
        visit.broadcast_npc_viewers(outcome.npc_id, &hit_pkt);
        visit.broadcast_npc_viewers(outcome.npc_id, &hp_pkt);
        frames.push(hit_pkt);
        frames.push(hp_pkt);
        // An object that still casts its last skill is dead for the client when that is over.
        if !outcome.lingers {
            visit.broadcast_npc_viewers(outcome.npc_id, &status_pkt);
            frames.push(status_pkt);
        }
        frames.push(show_hp_pkt);
        visit.combat.target_bars.show(outcome.npc_id);
        if struck {
            let begun = std::mem::take(&mut notices.begun);
            notices.send(visit, outcome.npc_id, &mut frames);
            frames.extend(place_swap::mark(&npcs, visit, outcome.npc_id, &begun)?);
            if let Some(&(at, ..)) = stood.as_ref() {
                let target = (outcome.npc_id, at);
                frames.extend(visit.receive_from_debuffs(&catalog, &begun, target, &mut roll)?);
            }
            let size = Some(outcome.template.size);
            let prey = Prey {
                npcs: &npcs,
                space,
                id: outcome.npc_id,
                strength,
                caster_stats: &sheet,
            };
            let mut roll =
                crate::damage::SplitMix((u64::from(hit_id) << 32) ^ outcome.npc_id ^ skill_id);
            let own_held = visit.held_abnormalities();
            for trigger in
                catalog.passive_target_abnormalities_on_hit(&active_passivities, skill_categories)
            {
                if blows
                    .last()
                    .is_some_and(|blow| blow.meets(&catalog, &trigger.when(), &own_held))
                    && visit
                        .combat
                        .may_judge(trigger.passivity, trigger.once, cast, outcome.npc_id)
                    && visit.combat.trigger_fires(&trigger, &mut roll)
                {
                    prey.afflict(visit, trigger.abnormality, &mut roll, &mut frames);
                }
            }
            if !triggers.is_empty()
                && let Some(attack) = &attack_ctx
            {
                let hit = Landed {
                    critical: is_crit,
                    direction: attack.direction,
                    reacted,
                    reaction: npcs.lock().reaction_kind(space, outcome.npc_id),
                    target: size,
                };
                prey.answer(visit, &triggers, &hit, &mut roll, &mut frames)?;
            }
        }
        if outcome.landed
            && let Some((at, ..)) = stood
        {
            // A critical hit may add marks of its own (193). One that kills counts like others.
            let size = Some(outcome.template.size);
            let more = if is_crit {
                catalog.passive_weak_point_gain(&active_passivities, skill_categories, size)
            } else {
                0
            };
            met.push(runemarks::Met {
                more,
                ..runemarks::Met::plain(outcome.npc_id, at, marked)
            });
        }
        if outcome.template.is_boss || visit.combat.boss_gauges.contains(&outcome.npc_id) {
            let boss_pkt = S_BOSS_GAGE_INFO {
                GameId: outcome.npc_id,
                HuntingZoneId: u32::from(outcome.template.key.hunting_zone_id),
                TemplateId: outcome.template.key.template_id,
                Target: visit.game_id(),
                // Pass the HP change here and always set the final byte.
                Unk1: i32::try_from(-outcome.applied_damage).unwrap_or(i32::MIN),
                CurHp: outcome.hp,
                MaxHp: outcome.max_hp,
                Unk3: 1,
                ..Default::default()
            }
            .encode()?;
            visit.broadcast_npc_viewers(outcome.npc_id, &boss_pkt);
            frames.push(boss_pkt);
            if let Some(frame) = boss_gauge_stack(
                outcome.npc_id,
                outcome.template.key,
                outcome.hp,
                outcome.max_hp,
            )? {
                visit.broadcast_npc_viewers(outcome.npc_id, &frame);
                frames.push(frame);
            }
        }
        if outcome.newly_aggroed {
            frames.push(
                S_NPC_TARGET_USER {
                    Target: outcome.npc_id,
                    Status: 1,
                }
                .encode()?,
            );
        }
        if outcome.killed {
            if let Some(attack) = outcome.cancelled_attack {
                let cancel_action = S_ACTION_END {
                    GameId: outcome.npc_id,
                    X: outcome.xyz[0],
                    Y: outcome.xyz[1],
                    Z: outcome.xyz[2],
                    Heading: attack.heading,
                    TemplateId: outcome.template.key.skill_lender().template_id,
                    SkillId: attack.skill_id,
                    Type: 23,
                    ActionId: attack.action_id,
                }
                .encode()?;
                visit.broadcast_npc_viewers(outcome.npc_id, &cancel_action);
                frames.push(cancel_action);
            }
            if !outcome.lingers {
                let despawn = S_DESPAWN_NPC {
                    GameId: outcome.npc_id,
                    X: outcome.xyz[0],
                    Y: outcome.xyz[1],
                    Z: outcome.xyz[2],
                    Type: 5,
                    ..Default::default()
                }
                .encode()?;
                visit.broadcast_npc_viewers(outcome.npc_id, &despawn);
                frames.push(despawn);
            }
            kills.push(outcome);
        }
    }
    if let (Some(action_id), Some(skill)) = (action_id, skill_info) {
        schedule_second_hits(visit, skill, (action_id, skill_id), &spec, &struck_at, at);
    }
    let monsters = struck.iter().flatten().count();
    let mut rival_hits: Vec<rivals::RivalHit> = Vec::new();
    for (rival, at) in rivals {
        let Some(marked) = visit.marked(&marking, rival) else {
            continue;
        };
        // The first one counts beside the monsters; an area takes no more than it can.
        let before = monsters + rival_hits.len();
        if !rival_hits.is_empty() && reach.max_targets > 0 && before >= reach.max_targets {
            break;
        }
        let mut strong = strong;
        strong.power *= marked.share;
        let place = Crowd {
            before,
            targets: monsters + rivals_struck.max(rival_hits.len() + 1),
            in_flight: false,
        };
        let contact = crate::skill_effects::Contact {
            categories: skill_categories,
            other: None,
        };
        let hit = rivals::strike(
            (&catalog, &npcs),
            visit,
            rival,
            &rivals::Blow {
                action_id,
                cast,
                skill_id,
                xyz,
                thrower,
                heading,
                reach: &reach,
                spec: &strong,
                explicit_target,
                taken,
                once_per,
                projectile: by,
                skill: skill_info,
                debuffs: &debuffs_for(&marked),
                crowd,
                share: share_of(place, contact),
                authored_power,
            },
            &mut frames,
        )?;
        if let Some(hit) = hit {
            let more = if hit.critical {
                catalog.passive_weak_point_gain(&active_passivities, skill_categories, None)
            } else {
                0
            };
            met.push(runemarks::Met {
                more,
                blocked: hit.blocked,
                ..runemarks::Met::plain(rival, at, marked)
            });
            frames.extend(place_swap::mark(&npcs, visit, rival, &hit.debuffs)?);
            if !hit.blocked {
                followed.push(rival);
            }
            rival_hits.push(hit);
        }
    }
    if brings_late && let Some(skill) = skill_info {
        let cast = (cast.unwrap_or_default(), skill_id);
        schedule_late_debuffs(visit, skill, cast, &spec, &followed, at);
    }
    frames.extend(visit.mark(skill_info, raw_skill_id, &met)?);
    reached |= !rival_hits.is_empty();
    hurt |= rival_hits.iter().any(|hit| hit.hurt.is_some());
    if hurt {
        let mut online = visit.online().lock();
        let player = online.players.get_mut(&char_id);
        let now = tokio::time::Instant::now();
        frames.extend(player.into_iter().flat_map(|player| {
            let combo = player.combo.count(now);
            let feat = player.feats.as_ref();
            let feat = feat.and_then(|feats| {
                let mut feats = feats.lock();
                feats.reaches_combo(player.zone, player.combo.hits())
            });
            combo.into_iter().chain(feat)
        }));
    }
    if let Some(skill) = skill_info.filter(|_| !spec.second_hit) {
        frames.extend(visit.strike_own_marks(skill, &reach)?);
    }
    if reached {
        let struck = tera_assets::CancelCondition::SkillStruck;
        frames.extend(visit.cancel_abnormalities_by_skill(struck, skill_categories)?);
    }
    if reached && strong.exploding.is_some() {
        visit.combat.edge.spend();
        frames.push(visit.build_stat_update().encode()?);
    }
    for blow in rival_hits.into_iter().filter_map(|hit| hit.hurt) {
        blows.push(LandedHit {
            attack: Attack {
                categories: skill_categories,
                ..blow.attack
            },
            ..blow
        });
        landed = true;
        gain_weight += 1.0;
        struck_ids.push(explicit_target);
    }
    if let Some(buff) = found_weakness {
        frames.extend(visit.end_abnormalities(|id| id == buff)?);
    }
    if landed {
        frames.extend(visit.restore_on_hit(&restores, &struck_ids, &blows, cast)?);
        frames.extend(visit.restore_by_use(skill_categories, true, cast)?);
        let change = visit.resource_on_hit(skill_categories);
        if change != 0 {
            let pool = visit.class_resource();
            frames.extend(visit.combat.change_stamina(pool, change)?);
        }
        frames.extend(visit.hp_on_hit(&catalog, skill_categories, &struck_ids, cast)?);
        for cut in &cooldown_cuts {
            // Every struck target counts, unless the passivity has to rest or works once per use.
            let own_held = visit.held_abnormalities();
            let meets = |blow: &&LandedHit| blow.meets(&catalog, &cut.when, &own_held);
            let most = match cut.once {
                false => usize::MAX,
                true if !blows.iter().any(|blow| meets(&blow)) => 0,
                true => usize::from(visit.combat.may_judge(cut.passivity, true, cast, 0)),
            };
            let times = blows
                .iter()
                .filter(meets)
                .take(most)
                .filter(|_| visit.combat.passivity_works(cut.passivity))
                .count() as u32;
            let less = Duration::from_millis(u64::from(cut.milliseconds)) * times;
            frames.extend(shorten_cooldowns(&catalog, visit, cut.category, less)?);
        }
        if visit
            .combat
            .cooldown_on_hit
            .is_some_and(|(skill, ..)| skill == raw_skill_id)
            && let Some((_, requested, holder)) = visit.combat.cooldown_on_hit.take()
            && let Some(info) = catalog.combat.player_skill(template_id, holder)
        {
            start_cooldown(&catalog, visit, requested, info, &mut frames)?;
        }
        let on_hit: BTreeSet<_> = effects
            .iter()
            .filter(|effect| {
                effect.on_hit && !spec.second_hit && effect.delay_ms == spec.targeting_ms
            })
            .map(|effect| effect.abnormality_id)
            .collect();
        for id in on_hit {
            frames.extend(visit.receive_from_skill(id, skill_categories)?);
        }
        let edge = tera_assets::skill_edge_gain(template_id, raw_skill_id, spec.targeting_index);
        if edge > 0 {
            let more = catalog.passive_edge_bonus(&active_passivities, skill_categories);
            let amount = edge.saturating_add_signed(more);
            let now = tokio::time::Instant::now();
            let hit = action_id.map(|action| (action, spec.targeting_index));
            visit.combat.edge.gain(hit, amount, now);
            frames.push(visit.build_stat_update().encode()?);
        }
        frames.extend(visit.charge_element(&catalog, raw_skill_id)?);
        // HP, MP, class resource and abnormalities of the landed targeting; MP is scaled by
        // MP-on-hit passivities.
        // Of targetings that ask for marks each has its own, and only those count whose marks
        // the strike found.
        let own = spec.targeting_index;
        let mut found: BTreeSet<_> = met
            .iter()
            .flat_map(|met| {
                let others = marking.others(met.marked.marks(), own.max(0) as u32);
                others.chain([met.marked.targeting()])
            })
            .map(|targeting| targeting as i32)
            .collect();
        if met.is_empty() {
            found.insert(own);
        }
        let gains = found
            .into_iter()
            .flat_map(|targeting| tera_assets::on_hit_gains(template_id, raw_skill_id, targeting));
        for (place, gain) in gains.enumerate() {
            let weight = |flat: bool| if flat { 1.0 } else { gain_weight };
            let mut vitals = visit.vitals();
            if vitals.hp > 0 {
                let hp = gain.hp + (vitals.max_hp as f64 * gain.hp_rate).trunc();
                let mp = gain.mp + (f64::from(vitals.max_mp) * gain.mp_rate).trunc();
                let hp = (hp * weight(gain.flat_hp)).round() as i64;
                let mp = (mp
                    * weight(gain.flat_mp)
                    * catalog.passive_mp_on_hit_scale(&active_passivities, skill_categories))
                .round() as i32;
                let healed = vitals
                    .hp
                    .saturating_add(hp)
                    .min(vitals.max_hp.max(vitals.hp));
                let restored = vitals
                    .mp
                    .saturating_add(mp)
                    .min(vitals.max_mp.max(vitals.mp));
                if (healed, restored) != (vitals.hp, vitals.mp) {
                    (vitals.hp, vitals.mp) = (healed, restored);
                    frames.extend(visit.apply_vitals(vitals)?);
                }
            }
            let more = if gain.stamina > 0.0 {
                catalog.passive_stamina_on_hit_scale(&active_passivities, skill_categories)
            } else {
                1.0
            };
            let stamina = (gain.stamina * weight(gain.flat_stamina) * more).round() as i32;
            if stamina != 0
                && let Some(frame) = visit.change_stamina(stamina)?
            {
                frames.push(frame);
            }
            if gain.abnormality != 0 {
                let mut roll = crate::damage::SplitMix(
                    (u64::from(visit.combat.next_hit_id) << 32)
                        ^ u64::from(gain.abnormality)
                        ^ skill_id
                        ^ place as u64,
                );
                if (gain.chance >= 1.0 || crate::damage::Roll::unit(&mut roll) < gain.chance)
                    && let Some(duration) = catalog.abnormality_duration(gain.abnormality)
                {
                    frames.extend(visit.apply_abnormality(gain.abnormality, duration)?);
                }
            }
        }
        let own_held = visit.held_abnormalities();
        let stamina: i32 = catalog
            .passive_stamina_on_hit(&active_passivities, skill_categories)
            .iter()
            .map(|(when, amount)| {
                let hits = blows
                    .iter()
                    .filter(|blow| blow.meets(&catalog, when, &own_held));
                amount.saturating_mul(hits.count() as i32)
            })
            .sum();
        if stamina != 0
            && let Some(frame) = visit.change_stamina(stamina)?
        {
            frames.push(frame);
        }
        let passive_triggers =
            catalog.passive_on_hit_abnormalities(&active_passivities, skill_categories);
        if !passive_triggers.is_empty() {
            let mut roll = crate::damage::SplitMix(
                (u64::from(visit.combat.next_hit_id) << 32) ^ u64::from(char_id as u32) ^ skill_id,
            );
            // Every struck target is judged on its own.
            for (&target, blow) in struck_ids.iter().zip(&blows) {
                for trigger in &passive_triggers {
                    let (id, once) = (trigger.passivity, trigger.once);
                    if !blow.meets(&catalog, &trigger.when(), &visit.held_abnormalities())
                        || !visit.combat.may_judge(id, once, cast, target)
                    {
                        continue;
                    }
                    if blow.attack.critical && tera_assets::stacks_until_critical(id) {
                        frames.extend(
                            visit.end_abnormalities(|carried| carried == trigger.abnormality)?,
                        );
                    } else {
                        frames.extend(visit.fire_triggers(
                            [*trigger],
                            skill_categories,
                            &mut roll,
                        )?);
                    }
                }
            }
        }
    }
    // The journal is in the database, which may be busy: no hit waits for it without need.
    if !struck_npcs.is_empty() && catalog.asks_to_hit_with(raw_skill_id) {
        frames.extend(
            crate::quests::credit_objectives(db.clone(), catalog.clone(), visit, move |_, task| {
                struck_npcs
                    .iter()
                    .flat_map(|&npc| task.skill_hit_credits(npc, raw_skill_id))
                    .collect()
            })
            .await?,
        );
    }
    // Any of them may take the player away, so first whose they are.
    let kills: Vec<_> = kills
        .into_iter()
        .map(|outcome| {
            let kill = outcome.kill(space);
            (visit.taker(&kill), kill)
        })
        .collect();
    for (taker, kill) in kills {
        let (db, catalog, npcs) = (db.clone(), catalog.clone(), npcs.clone());
        frames.extend(on_monster_killed(db, catalog, npcs, visit, taker, kill).await?);
    }
    Ok(frames)
}

/// A hit about to put its abnormalities on an NPC.
struct Affliction<'a> {
    space: crate::npcs::WorldSpace,
    target: u64,
    shift: crate::game::landing::Shift,
    /// Factor on the chance for the number of targets struck at once.
    crowd: f64,
    strength: [f64; 4],
    caster_stats: &'a crate::stat_sheet::StatSheet,
    seed: u64,
}

/// What debuffs have to tell once the hit itself is shown.
#[derive(Default)]
struct Notices {
    everyone: Vec<Vec<u8>>,
    /// Those that did not land.
    caster: Vec<Vec<u8>>,
    /// The debuffs that began or were renewed.
    begun: Vec<u32>,
}

impl Notices {
    fn send(self, visit: &Visit, target: u64, frames: &mut Vec<Vec<u8>>) {
        for frame in self.everyone {
            visit.broadcast_npc_viewers(target, &frame);
            frames.push(frame);
        }
        frames.extend(self.caster);
    }
}

/// Takes off the struck NPC what `dispel` covers, before the debuffs of the strike come.
fn strip(
    npcs: &WorldNpcs,
    visit: &Visit,
    target: u64,
    dispel: Option<&tera_assets::Removal>,
    frames: &mut Vec<Vec<u8>>,
) {
    let Some(&removal) = dispel else {
        return;
    };
    let taken = npcs
        .lock()
        .strip(visit.world_space(), target, removal, visit.game_id());
    for frame in taken {
        visit.broadcast_npc_viewers(target, &frame);
        frames.push(frame);
    }
}

/// Puts the `debuffs` that land on the struck NPC and reports those that began.
fn afflict(
    npcs: &WorldNpcs,
    visit: &Visit,
    debuffs: &[TargetAbnormality],
    hit: &Affliction<'_>,
    potency: &impl Fn(u32) -> (f64, f64),
) -> Notices {
    let mut roll = crate::damage::SplitMix(hit.seed.rotate_left(29));
    let mut notices = Notices::default();
    for effect in debuffs {
        let id = effect.abnormality_id;
        let (duration_scale, strength_scale) = potency(id);
        let landed = npcs.lock().apply_skill_abnormality(
            hit.space,
            hit.target,
            &crate::npcs::SkillAbnormality {
                id,
                landing: Some((effect.landing, hit.crowd)),
                strength: hit.strength,
                shift: hit.shift,
                source: visit.game_id(),
                caster_stats: Some(hit.caster_stats),
                duration_scale,
                strength_scale,
            },
            &mut roll,
        );
        if !landed.frames.is_empty() {
            notices.begun.push(id);
        }
        notices.everyone.extend(landed.frames);
        notices.caster.extend(landed.notice);
    }
    notices
}

/// The GF boss gauge shows its HP bar count (`X10`) through the stack marker, since the client
/// no longer carries `BossGage@layer`. The stack is the number of bars left.
pub(crate) fn boss_gauge_stack(
    game_id: u64,
    key: QuestNpc,
    hp: i64,
    max_hp: i64,
) -> io::Result<Option<Vec<u8>>> {
    let Some(layers) = tera_assets::boss_gauge_layers(key.hunting_zone_id, key.template_id) else {
        return Ok(None);
    };
    let stack = if hp <= 0 || max_hp <= 0 {
        0
    } else {
        let layers = i64::from(layers);
        ((hp.min(max_hp) * layers + max_hp - 1) / max_hp).clamp(1, layers) as i32
    };
    S_BOSS_GAGE_STACK_INFO {
        GameId: game_id,
        HuntingZoneId: u32::from(key.hunting_zone_id),
        TemplateId: key.template_id,
        Stack: stack,
        ..Default::default()
    }
    .encode()
    .map(Some)
}

impl Visit {
    /// Gives, or takes, the HP that running abnormalities name for a strike of a skill with
    /// `categories` (effect 151). The `struck` share it, and it never kills.
    fn hp_on_hit(
        &mut self,
        catalog: &RuntimeCatalog,
        categories: &[i32],
        struck: &[u64],
        action: Option<u32>,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut vitals = self.vitals();
        let before = vitals.hp;
        if before <= 0 || struck.is_empty() {
            return Ok(Vec::new());
        }
        for (id, _) in self.active_abnormalities() {
            let Some(once) = tera_assets::abnormality_hp_on_hit(id) else {
                continue;
            };
            let share: f64 = crate::skill_effects::running(catalog, id, 1)
                .map(|effect| effect.hp_on_hit(categories, vitals.max_hp))
                .sum();
            if share == 0.0 {
                continue;
            }
            // Numbers of abnormalities and passivities do not meet in this list: those here are
            // negative.
            let key = -(id as i32);
            let new = struck
                .iter()
                .filter(|&&target| self.combat.may_judge(key, once, action, target));
            let change = share * new.count() as f64 / struck.len() as f64;
            vitals.hp = (vitals.hp + change.round() as i64).clamp(1, vitals.max_hp.max(before));
        }
        if vitals.hp == before {
            return Ok(Vec::new());
        }
        self.apply_vitals(vitals)
    }

    /// Gives back what passivities promise for each use of a skill with `categories`: MP as it
    /// begins, or HP once it has struck something (`hp`).
    pub(crate) fn restore_by_use(
        &mut self,
        categories: &[i32],
        hp: bool,
        action: Option<u32>,
    ) -> io::Result<Vec<Vec<u8>>> {
        let ids = self.active_passivity_ids();
        let restores = self
            .catalog_handle()
            .passive_use_restores(&ids, categories, hp);
        let mut vitals = self.vitals();
        if restores.is_empty() || vitals.hp <= 0 {
            return Ok(Vec::new());
        }
        let before = (vitals.hp, vitals.mp);
        for restore in restores {
            // However many targets and strikes the use has.
            if !self.combat.may_judge(restore.passivity, true, action, 0) {
                continue;
            }
            if hp {
                let gain = restore.amount(vitals.max_hp);
                vitals.hp = (vitals.hp + gain).min(vitals.max_hp.max(vitals.hp));
            } else {
                let gain = restore.amount(i64::from(vitals.max_mp)) as i32;
                vitals.mp = (vitals.mp + gain).min(vitals.max_mp.max(vitals.mp));
            }
        }
        if (vitals.hp, vitals.mp) == before {
            return Ok(Vec::new());
        }
        self.apply_vitals(vitals)
    }

    /// Gives back the HP and MP `restores` promise for the `struck` targets of a landed hit.
    pub(super) fn restore_on_hit(
        &mut self,
        restores: &[tera_datacenter::HitRestore],
        struck: &[u64],
        blows: &[LandedHit<'_>],
        action: Option<u32>,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut vitals = self.vitals();
        if restores.is_empty() || vitals.hp <= 0 {
            return Ok(Vec::new());
        }
        let before = (vitals.hp, vitals.mp);
        let (own, catalog) = (self.held_abnormalities(), self.catalog_handle());
        for restore in restores {
            for (&target, blow) in struck.iter().zip(blows) {
                let id = restore.passivity;
                if !blow.meets(&catalog, &restore.when, &own)
                    || !self.combat.may_judge(id, restore.once, action, target)
                    || !self.combat.passivity_works(id)
                {
                    continue;
                }
                let targets = struck.len() as u32;
                if restore.hp {
                    let gain = restore.amount(vitals.max_hp, targets);
                    vitals.hp = vitals
                        .hp
                        .saturating_add(gain)
                        .min(vitals.max_hp.max(vitals.hp));
                } else {
                    let gain = restore.amount(i64::from(vitals.max_mp), targets) as i32;
                    vitals.mp = vitals
                        .mp
                        .saturating_add(gain)
                        .min(vitals.max_mp.max(vitals.mp));
                }
            }
        }
        if (vitals.hp, vitals.mp) == before {
            return Ok(Vec::new());
        }
        self.apply_vitals(vitals)
    }
}

#[cfg(test)]
mod boss_gauge_tests {
    use super::*;

    #[test]
    fn boss_gauge_stack_counts_remaining_hp_bars() {
        let predator = QuestNpc {
            hunting_zone_id: 828,
            template_id: 5000,
        };
        let stack = |hp| {
            S_BOSS_GAGE_STACK_INFO::decode(
                &boss_gauge_stack(7, predator, hp, 1000).unwrap().unwrap(),
            )
            .unwrap()
            .Stack
        };
        assert_eq!([1000, 901, 900, 899, 1, 0].map(stack), [10, 10, 9, 9, 1, 0]);
        let ordinary = QuestNpc {
            hunting_zone_id: 828,
            template_id: 5011,
        };
        assert!(boss_gauge_stack(7, ordinary, 10, 10).unwrap().is_none());
    }
}
