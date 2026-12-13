// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
};

use crate::{
    DamageType, Document, Element, NpcAttackSkill, PlayerSkill, ProjectileSpec, SelfAbnormality,
    SkillAnimSeq, SkillArea, SkillImpact,
    combat::{NpcAttackFallbacks, NpcSkillGroup, SkillConnection},
};

use std::f32::consts::PI;

use super::{Attributes, fields, first_child, sheets};

pub(crate) struct CombatSkills {
    pub(crate) players: Vec<PlayerSkill>,
    pub(crate) npcs: Vec<NpcSkillGroup>,
}

/// Root motion of an animation clip (`AnimationData/AnimSet/Animation`).
#[derive(Clone, Copy)]
pub(super) struct Clip {
    /// Distance at the end of the clip (`moveDistance7`), negative when `moveDir` points
    /// backwards.
    distance: f32,
    duration_ms: i32,
}

/// Animation clips keyed by lowercase animation set and name.
pub(super) struct AnimationDistances(HashMap<(String, String), Clip>);

impl AnimationDistances {
    pub(super) fn read(doc: &Document) -> io::Result<Self> {
        let mut distances = HashMap::new();
        for sheet in sheets(doc, "AnimationData")? {
            for set in doc.children(sheet)? {
                if doc.name(set)? != "AnimSet" {
                    continue;
                }
                let set_name = fields(doc, Some(set))?.text("name").to_ascii_lowercase();
                for animation in doc.children(set)? {
                    let attrs = fields(doc, Some(animation))?;
                    let mut distance = if attrs.flag("rootMotion") {
                        finite(attrs.float("moveDistance7", 0.0), 0.0)
                    } else {
                        0.0
                    };
                    // `moveDir` is a heading offset; a backward clip moves against the facing.
                    let direction = attrs.integer("moveDir", 0) as f32 * PI / 32_768.0;
                    if direction.cos() < 0.0 {
                        distance = -distance;
                    }
                    distances.insert(
                        (set_name.clone(), attrs.text("name").to_ascii_lowercase()),
                        Clip {
                            distance,
                            duration_ms: attrs.integer("animDuration", 0).max(0),
                        },
                    );
                }
            }
        }
        Ok(Self(distances))
    }

    fn get(&self, set: &str, name: &str) -> Option<Clip> {
        self.0
            .get(&(set.to_ascii_lowercase(), name.to_ascii_lowercase()))
            .copied()
    }
}

pub(crate) fn read(doc: &Document) -> io::Result<CombatSkills> {
    let animations = AnimationDistances::read(doc)?;
    let mut players = BTreeMap::new();
    let mut connect_next = HashMap::new();
    let mut npcs = BTreeMap::<_, NpcSkillGroup>::new();
    let mut seen_attacks = HashSet::new();
    for sheet in sheets(doc, "SkillData")? {
        let zone = fields(doc, Some(sheet))?.integer("huntingZoneId", 0);
        let zone = u16::try_from(zone.max(0))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        for skill in doc.children(sheet)? {
            let attrs = fields(doc, Some(skill))?;
            let template_id = attrs.integer("templateId", 0) as u32;
            let skill_id = attrs.integer("id", 0) as u32;
            if skill_id == 0 {
                continue;
            }
            if zone == 0 {
                if (10_000..=20_000).contains(&template_id) {
                    let row = player(doc, skill, &attrs, template_id, skill_id, &animations)?;
                    let next = attrs.integer("connectNextSkill", 0);
                    if row.show_cooldown_ms > 0 && next > 0 {
                        connect_next.insert((template_id, skill_id), next as u32);
                    }
                    players.insert((template_id, skill_id), row);
                }
            } else if template_id != 0
                && u16::try_from(skill_id).is_ok()
                && !seen_attacks.contains(&(zone, template_id, skill_id))
                && let Some(row) = npc(doc, skill, &attrs, skill_id, &animations)?
            {
                seen_attacks.insert((zone, template_id, skill_id));
                npcs.entry((zone, template_id))
                    .or_insert_with(|| NpcSkillGroup {
                        hunting_zone_id: zone,
                        template_id,
                        skills: Vec::new(),
                    })
                    .skills
                    .push(row);
            }
        }
    }
    // `showCoolTime` is only a cooldown when the skill opens a chain whose follow-up carries
    // that `coolTime` (the Brawler's Quick Dash 400100 shows the 8 s of 400130). Elsewhere it
    // is display state with no server cooldown, such as the Gunner's 100 s on Blast.
    let chain_cooldowns: Vec<_> = players
        .iter()
        .filter(|(_, skill)| skill.cooldown_ms == 0 && skill.show_cooldown_ms > 0)
        .map(|(&key, skill)| {
            let held = connect_next.get(&key).is_some_and(|&next| {
                players
                    .get(&(key.0, next))
                    .is_some_and(|follow_up| follow_up.cooldown_ms == skill.show_cooldown_ms)
            });
            (key, held)
        })
        .collect();
    for (key, held) in chain_cooldowns {
        if !held && let Some(skill) = players.get_mut(&key) {
            skill.show_cooldown_ms = 0;
        }
    }
    for skill in players.values_mut().filter(|skill| skill.cooldown_ms > 0) {
        skill.show_cooldown_ms = 0;
    }
    let connection_triggers: HashSet<_> = players
        .values()
        .flat_map(|skill| {
            skill
                .connections
                .iter()
                .filter_map(|rule| Some((skill.template_id, rule.required_abnormality?)))
        })
        .collect();
    for skill in players.values_mut() {
        if skill.connection_effect.is_some_and(|effect| {
            !connection_triggers.contains(&(skill.template_id, effect.abnormality_id))
        }) {
            skill.connection_effect = None;
        }
    }
    Ok(CombatSkills {
        players: players.into_values().collect(),
        npcs: npcs.into_values().collect(),
    })
}

impl Attributes {
    pub(super) fn float_or_text(&self, name: &str) -> f32 {
        let value = self.float(name, 0.0);
        if value <= 0.0 {
            self.text(name).trim().parse().unwrap_or(value)
        } else {
            value
        }
    }
}

pub(super) fn time_rate(attrs: &Attributes, minimum: f32) -> f32 {
    let time_rate = attrs.float("timeRate", 1.0);
    if time_rate > minimum && time_rate.is_finite() {
        time_rate
    } else {
        1.0
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn round_ms(value: f32) -> i32 {
    value.round_ties_even() as i32
}

#[derive(Default)]
pub(super) struct Stages {
    pub(super) durations_ms: Vec<i32>,
    animations: Vec<Vec<SkillAnimSeq>>,
    pub(super) authored_durations: usize,
    pub(super) has_duration_fields: bool,
}

impl Stages {
    fn root_motion(&self) -> f32 {
        let distance = self
            .animations
            .iter()
            .flatten()
            .map(|seq| seq.distance * seq.xy_rate)
            .sum();
        finite(distance, 0.0).clamp(-800.0, 800.0)
    }
}

/// Reads the stage list. With `clips`, an animation sequence without an authored distance
/// takes the root-motion distance of its clip.
pub(super) fn read_stages(
    doc: &Document,
    action: Option<Element<'_>>,
    rate: f32,
    clips: Option<&AnimationDistances>,
) -> io::Result<Stages> {
    let mut result = Stages::default();
    let Some(list) = first_child(doc, action, "StageList")? else {
        return Ok(result);
    };
    for stage in doc.children(list)? {
        if doc.name(stage)? != "Stage" {
            continue;
        }
        let mut sum_explicit = 0_i32;
        let mut max_read_only = 0;
        let mut animations = Vec::new();
        for seq in doc.children(stage)? {
            if doc.name(seq)? != "AnimSeq" {
                continue;
            }
            let attrs = fields(doc, Some(seq))?;
            let clip =
                clips.and_then(|index| index.get(attrs.text("animSet"), attrs.text("animName")));
            let anim_rate = finite(attrs.float("animRate", 1.0), 1.0).max(0.01);
            // Sequences without an authored length play the whole clip at `animRate`.
            let duration = match attrs.integer("duration", 0) {
                0 => clip.map_or(0, |clip| round_ms(clip.duration_ms as f32 / anim_rate)),
                authored => authored,
            };
            let read_only = attrs.float_or_text("readOnlyDuration");
            result.has_duration_fields |=
                attrs.value("duration").is_some() || attrs.value("readOnlyDuration").is_some();
            sum_explicit = sum_explicit.saturating_add(duration.max(0));
            max_read_only = max_read_only.max(round_ms(read_only));
            let seq_ms = if duration > 0 {
                duration
            } else {
                round_ms(read_only)
            };
            let xy_rate = finite(
                attrs.float("rootMotionXYRate", f32::NAN),
                attrs.float("xyRate", 1.0),
            );
            let z_rate = finite(
                attrs.float("rootMotionZRate", f32::NAN),
                attrs.float("zRate", 1.0),
            );
            let authored = finite(
                attrs.float("movingDistance", f32::NAN),
                attrs.float("distance", 0.0),
            );
            let distance = if authored.abs() > 0.01 {
                authored
            } else {
                clip.map_or(0.0, |clip| clip.distance)
            };
            // Keep one entry per authored sequence: the client pairs the `S_ACTION_STAGE`
            // sequences with its own, and a shorter list crashed it on the Brawler's 20110.
            animations.push(SkillAnimSeq {
                duration_ms: round_ms(seq_ms as f32 / rate).clamp(0, 10_000) as u32,
                xy_rate: finite(xy_rate, 1.0),
                z_rate: finite(z_rate, 1.0),
                distance: finite(distance, 0.0).clamp(-1000.0, 1000.0),
            });
        }
        let raw_ms = if sum_explicit > 0 {
            sum_explicit
        } else {
            max_read_only
        };
        let duration = if raw_ms > 0 {
            result.authored_durations += 1;
            round_ms(raw_ms as f32 / rate).clamp(250, 10_000)
        } else {
            650
        };
        result.durations_ms.push(duration);
        result.animations.push(animations);
    }
    Ok(result)
}

pub(super) fn valid_radius(radius: f32) -> bool {
    radius.is_finite() && radius > 0.0 && radius <= 10_000.0
}

/// Abnormalities a skill applies to its caster and to the enemies it strikes.
fn skill_abnormalities(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    rate: f32,
) -> io::Result<(Vec<SelfAbnormality>, Vec<crate::combat::TargetAbnormality>)> {
    let mut out = Vec::new();
    let mut targets = Vec::new();
    let on_shot = attrs.integer("abnormalityOnShot", 0);
    if on_shot > 0 && finite(attrs.float_or_text("abnormalityOnShotProb"), 0.0) > 0.0 {
        let invoke = attrs.integer("abnormalityOnShotInvokeTime", 0).max(0);
        out.push(SelfAbnormality {
            delay_ms: round_ms(invoke as f32 / rate).clamp(0, 30_000) as u32,
            abnormality_id: on_shot as u32,
            on_hit: false,
        });
    }
    let Some(targetings) = first_child(doc, Some(skill), "TargetingList")? else {
        return Ok((out, targets));
    };
    let mut primary_times = HashMap::new();
    for targeting in doc.children(targetings)? {
        let timing = fields(doc, Some(targeting))?;
        if timing.text("type") != "second_hit" {
            primary_times.insert(timing.number("id"), timing.integer("time", 0));
        }
    }
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let timing = fields(doc, Some(targeting))?;
        let on_hit = timing.text("type") == "second_hit";
        let time = if on_hit {
            let Some(&primary_time) = primary_times.get(&timing.number("id")) else {
                continue;
            };
            primary_time
        } else {
            timing.integer("time", 0)
        };
        let delay = round_ms(time as f32 / rate).clamp(0, 30_000) as u32;
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        for area in doc.children(areas)? {
            if doc.name(area)? != "Area" {
                continue;
            }
            let area_fields = fields(doc, Some(area))?;
            let kind = area_fields.text("type");
            let caster = kind == "me";
            if !caster && !matches!(kind, "enemy" | "enemyOrPvp") {
                continue;
            }
            let Some(effect) = first_child(doc, Some(area), "Effect")? else {
                continue;
            };
            for node in doc.children(effect)? {
                if doc.name(node)? != "AbnormalityOnCommon" {
                    continue;
                }
                let node = fields(doc, Some(node))?;
                let id = node.integer("id", 0);
                if id <= 0 || finite(node.float("abnormalityRate", 1.0), 1.0) <= 0.0 {
                    continue;
                }
                if caster {
                    out.push(SelfAbnormality {
                        delay_ms: delay,
                        abnormality_id: id as u32,
                        on_hit,
                    });
                } else {
                    let effect = crate::combat::TargetAbnormality {
                        delay_ms: delay,
                        abnormality_id: id as u32,
                    };
                    if !targets.contains(&effect) {
                        targets.push(effect);
                    }
                }
            }
        }
    }
    Ok((out, targets))
}

/// Total authored charge duration from `<ChargingStageList>` (sum of `ChargeStage@duration`
/// plus up to 4 overcharge `<Interval>` ticks), scaled by `timeRate`.
fn charge_limit_ms(doc: &Document, skill: Element<'_>, rate: f32) -> io::Result<u32> {
    let Some(list) = first_child(doc, Some(skill), "ChargingStageList")? else {
        return Ok(0);
    };
    let mut total_ms = 0.0_f32;
    for child in doc.children(list)? {
        match doc.name(child)?.as_str() {
            "ChargeStage" => {
                let d = fields(doc, Some(child))?.float_or_text("duration");
                if d.is_finite() && d > 0.0 {
                    total_ms += d;
                }
            }
            "Interval" => {
                let t = fields(doc, Some(child))?.float_or_text("time");
                if t.is_finite() && t > 0.0 {
                    total_ms += t * 4.0;
                }
            }
            _ => {}
        }
    }
    if total_ms <= 0.0 {
        return Ok(0);
    }
    Ok(round_ms(total_ms / rate).clamp(500, 30_000) as u32)
}

/// Stamina spent by a repeating `Targeting` (`interval > 0`, `until = -1`) with a `Cost@st`,
/// as GF authors the Lancer and Warrior blocks. The times stay as authored: `timeRate`
/// paces the animation, not the cost.
fn stamina_drain(
    doc: &Document,
    skill: Element<'_>,
) -> io::Result<Option<crate::combat::StaminaDrain>> {
    let Some(targetings) = first_child(doc, Some(skill), "TargetingList")? else {
        return Ok(None);
    };
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let timing = fields(doc, Some(targeting))?;
        let interval = timing.integer("interval", 0);
        let amount = fields(doc, first_child(doc, Some(targeting), "Cost")?)?.integer("st", 0);
        if interval > 0 && amount > 0 && timing.integer("until", 0) == -1 {
            return Ok(Some(crate::combat::StaminaDrain {
                amount,
                first_ms: timing.integer("time", 0).clamp(0, 30_000) as u32,
                interval_ms: interval.min(30_000) as u32,
            }));
        }
    }
    Ok(None)
}

fn read_impacts(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
    total_atk: f64,
) -> io::Result<Vec<SkillImpact>> {
    let Some(targetings) = first_child(doc, Some(skill), "TargetingList")? else {
        return Ok(Vec::new());
    };
    // Areas are grouped by time, as the targeting index of later impacts depends on it; each
    // keeps its `Targeting@id` and whether it is a super-armor reflection.
    let mut timings = BTreeMap::<_, Vec<(i32, bool, _)>>::new();
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        let timing = fields(doc, Some(targeting))?;
        let time = timing.integer("time", 0);
        let delay = round_ms(time as f32 / rate).clamp(0, 30_000);
        let reflect = timing.text("type") == "super_armor_reflect";
        let id = match timing.integer("id", 0) {
            id if id > 0 => id,
            _ => -1,
        };
        for area in doc.children(areas)? {
            if doc.name(area)? != "Area" {
                continue;
            }
            let attrs = fields(doc, Some(area))?;
            let radius = attrs.float("maxRadius", 0.0);
            if !valid_radius(radius) {
                continue;
            }
            let angle = attrs.float("rangeAngle", 360.0);
            let effect = fields(doc, first_child(doc, Some(area), "Effect")?)?;
            let area = SkillArea {
                radius,
                min_radius: finite(attrs.float("minRadius", 0.0), 0.0).clamp(0.0, radius),
                angle: if angle > 0.0 && angle <= 360.0 {
                    angle
                } else {
                    360.0
                },
                offset: finite(attrs.float("offsetDistance", 0.0), 0.0).clamp(-10_000.0, 10_000.0),
                offset_angle: finite(attrs.float("offsetAngle", 0.0), 0.0),
                rotate_angle: finite(attrs.float("rotateAngle", 0.0), 0.0),
                max_targets: attrs.integer("maxCount", 0).clamp(0, 64),
                atk: finite(effect.float("atk", 0.0), 0.0).max(0.0),
                ignore_defence: attrs.authored_flag("subIgnoreDefence"),
            };
            let areas = timings.entry(delay).or_default();
            if !areas
                .iter()
                .any(|(_, known_reflect, known)| *known == area && *known_reflect == reflect)
            {
                areas.push((id, reflect, area));
            }
        }
    }
    Ok(timings
        .into_iter()
        .map(|(delay_ms, mut areas)| {
            // A reflection sharing its time with real hits is dropped; alone it stays as a
            // flagged impact so the following targeting indices do not shift.
            let super_armor_reflect = areas.iter().all(|(_, reflect, _)| *reflect);
            if !super_armor_reflect {
                areas.retain(|(_, reflect, _)| !reflect);
            }
            let strongest = areas
                .iter()
                .max_by(|a, b| {
                    hit_power(total_atk, a.2.atk).total_cmp(&hit_power(total_atk, b.2.atk))
                })
                .map_or(-1, |(id, _, _)| *id);
            SkillImpact {
                delay_ms,
                power: areas
                    .iter()
                    .map(|(_, _, area)| hit_power(total_atk, area.atk))
                    .fold(0.0, f64::max),
                areas: areas.into_iter().map(|(_, _, area)| area).collect(),
                damage_multiplier: 1.0,
                targeting_id: strongest,
                super_armor_reflect,
            }
        })
        .collect())
}

fn player(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    template_id: u32,
    skill_id: u32,
    animations: &AnimationDistances,
) -> io::Result<PlayerSkill> {
    let kind = attrs.text("type");
    let rate = time_rate(attrs, 0.05);
    let precondition = first_child(doc, Some(skill), "Precondition")?;
    let condition = fields(doc, precondition)?;
    let cost = fields(doc, first_child(doc, precondition, "Cost")?)?;
    let action = first_child(doc, Some(skill), "Action")?;
    let invincible = fields(doc, first_child(doc, action, "MoveInvincible")?)?;
    let category = attrs
        .text("category")
        .split(',')
        .next()
        .and_then(|id| id.trim().parse().ok())
        .unwrap_or_default();
    let hit_invincibility = if let Some(window) = first_child(doc, action, "HitInvincible")? {
        let data = fields(doc, Some(window))?;
        Some((
            data.number("startTime"),
            data.number("endTime"),
            data.text("exceptionalSkillCategory")
                .split(',')
                .filter_map(|s| s.parse().ok())
                .filter(|&id| id > 0)
                .collect(),
        ))
    } else {
        tera_assets::skill_hit_window(template_id, skill_id, category)
            .map(|w| (w.start_ms, w.end_ms, w.exception_categories.clone()))
    }
    .and_then(|(start, end, exception_categories)| {
        let scale = |ms| round_ms(ms as f32 / rate).clamp(0, 30_000) as u32;
        let (start_ms, end_ms) = (scale(start), scale(end));
        (start_ms < end_ms).then_some(crate::combat::HitInvincibility {
            start_ms,
            end_ms,
            exception_categories,
        })
    });
    let cancel = fields(doc, first_child(doc, action, "Cancel")?)?;
    let property = fields(doc, first_child(doc, Some(skill), "Property")?)?;
    let defence = property
        .authored_flag("defence")
        .then(|| -> io::Result<_> {
            let block = fields(doc, first_child(doc, Some(skill), "Defence")?)?;
            Ok(crate::combat::SkillDefence {
                all_direction: block.authored_flag("allDirection"),
                stamina_drain: stamina_drain(doc, skill)?,
            })
        })
        .transpose()?;
    let connect = first_child(doc, Some(skill), "ConnectSkill")?;
    let connect_next_skill_id = attrs.number("connectNextSkill");
    let redirect_skill_id = if kind == "change" {
        fields(doc, connect)?.number("redirectSkill")
    } else {
        0
    };
    let stages = read_stages(doc, action, rate, Some(animations))?;
    let total_atk = total_atk(attrs);
    let impacts = read_impacts(doc, skill, rate, total_atk)?;
    // Keep the first authored area if multiple areas have the same maximum radius.
    let largest_area = impacts
        .iter()
        .flat_map(|impact| &impact.areas)
        .rev()
        .max_by(|a, b| a.radius.total_cmp(&b.radius));
    let factor = |field| {
        let value = finite(attrs.float(field, 1.0), 1.0);
        if value < 0.0 { 1.0 } else { value.min(20.0) }
    };
    let (self_abnormalities, target_abnormalities) = skill_abnormalities(doc, skill, attrs, rate)?;
    let max_charge_ms = charge_limit_ms(doc, skill, rate)?;
    Ok(PlayerSkill {
        template_id,
        skill_id,
        categories: attrs
            .text("category")
            .split(',')
            .filter_map(|id| id.trim().parse().ok())
            .collect(),
        redirect_skill_id,
        mp_cost: cost.integer("mp", 0).max(0),
        hp_cost: cost.integer("hp", 0).max(0),
        stamina_cost: Some(cost.integer("st", 0).max(0)).filter(|&cost| cost != 0),
        stamina_recovery_delay_ms: tera_assets::stamina_recovery_delay(template_id, skill_id),
        only_after_defence: property.text("afterDefenceSuccess") == "onlyAfter",
        max_charge_ms,
        cooldown_ms: condition.integer("coolTime", 0).max(0),
        show_cooldown_ms: condition.integer("showCoolTime", 0).max(0),
        max_stacks: condition.integer("maxStack", 1).max(1),
        cooldown_group: 0,
        shared_cooldown_ms: 0,
        invincible_ms: if invincible.integer("startTime", 0) == 0 {
            invincible.integer("endTime", 0).clamp(0, 30_000)
        } else {
            0
        },
        hit_invincibility,
        defence,
        hit_delay_ms: impacts.first().map_or(0, |impact| impact.delay_ms),
        attack_range: largest_area.map_or_else(
            || finite(attrs.float_or_text("attackRange"), 0.0),
            |area| area.radius,
        ),
        attack_angle: largest_area.map_or(360.0, |area| area.angle),
        offset_distance: largest_area.map_or(0.0, |area| area.offset),
        is_non_damaging: matches!(kind, "counter" | "evade")
            && attrs.text("totalAtk").trim().parse::<f32>() == Ok(0.0),
        hit_on_release: matches!(kind, "charge" | "movingCharge"),
        moves_caster: kind == "evade",
        root_motion_distance: stages.root_motion(),
        damage_multiplier: 1.0,
        physical_factor: factor("physicalFactor"),
        magical_factor: factor("magicalFactor"),
        critical_chance_basis_points: 2500,
        total_atk,
        damage_type: DamageType::parse(attrs.text("skillDamageType")),
        impacts,
        stage_durations_ms: stages.durations_ms,
        stage_anim_seqs: stages.animations,
        next_skill_id: attrs.integer("nextSkill", 0).max(0) as u32,
        connect_next_skill_id,
        is_connect: kind == "connect",
        is_held: matches!(kind, "press" | "pressHit" | "charge" | "movingCharge"),
        rear_cancel_ms: round_ms(cancel.number("rearCancelStartTime") as f32 / rate).max(0) as u32,
        connections: skill_connections(doc, connect, template_id, skill_id)?,
        connection_effect: tera_assets::skill_connection_effect(
            template_id,
            skill_id,
            connect_next_skill_id,
        )
        .filter(|_| attrs.number("abnormalityOnShot") == 0)
        .map(|(abnormality_id, delay)| SelfAbnormality {
            abnormality_id,
            on_hit: false,
            delay_ms: round_ms(delay as f32 / rate).max(0) as u32,
        }),
        projectile: projectile(doc, skill, attrs, skill_id, rate)?,
        self_abnormalities,
        target_abnormalities,
    })
}

fn skill_connections(
    doc: &Document,
    connection: Option<Element<'_>>,
    template: u32,
    skill: u32,
) -> io::Result<Vec<SkillConnection>> {
    let mut rules = Vec::new();
    let Some(connection) = connection else {
        return Ok(rules);
    };
    let mut category_index = 0;
    let mut abnormality_index = 0;
    for node in doc.children(connection)? {
        let fields = fields(doc, Some(node))?;
        let redirect = fields.number("redirectSkill");
        match doc.name(node)?.as_str() {
            "AddConnectSkill" => {
                let categories = if fields.text("categoryCondition").is_empty() {
                    tera_assets::skill_connection_categories(
                        template,
                        skill,
                        false,
                        category_index,
                        redirect,
                    )
                    .to_vec()
                } else {
                    fields
                        .text("categoryCondition")
                        .split(',')
                        .map(|value| value.trim().parse().ok())
                        .collect::<Option<Vec<i32>>>()
                        .unwrap_or_default()
                };
                category_index += 1;
                if redirect != 0 && !categories.is_empty() {
                    rules.push(SkillConnection {
                        skill_id: redirect,
                        required_abnormality: None,
                        required_categories: categories,
                        excluded_categories: Vec::new(),
                    });
                }
            }
            "AddAbnormalityConnectSkill" => {
                let abnormality = fields.number("abnormalityId");
                let excluded = if fields.text("notConnectCategory").is_empty() {
                    tera_assets::skill_connection_categories(
                        template,
                        skill,
                        true,
                        abnormality_index,
                        redirect,
                    )
                    .to_vec()
                } else {
                    fields
                        .text("notConnectCategory")
                        .split(',')
                        .map(|value| value.trim().parse().ok())
                        .collect::<Option<Vec<i32>>>()
                        .unwrap_or_default()
                };
                abnormality_index += 1;
                if redirect != 0 && abnormality != 0 {
                    rules.push(SkillConnection {
                        skill_id: redirect,
                        required_abnormality: Some(abnormality),
                        required_categories: Vec::new(),
                        excluded_categories: excluded,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(rules)
}

fn projectile(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    skill_id: u32,
    rate: f32,
) -> io::Result<Option<ProjectileSpec>> {
    let Some(bullet) = first_child(doc, Some(skill), "Bullet")? else {
        return Ok(None);
    };
    let bullet = fields(doc, Some(bullet))?;
    let flight_ms = bullet.float("flyingDuration", 0.0);
    let visual_skill_id = bullet.integer("shotSkill", 0);
    // The existing GF profile estimates collision geometry for the Fireball category.
    if flight_ms.is_finite()
        && flight_ms > 0.0
        && visual_skill_id > 0
        && bullet.integer("startSkill", 0) as u32 == skill_id
        && attrs
            .text("category")
            .split(',')
            .any(|value| value.trim().parse() == Ok(5001_i32))
    {
        let range = 465.0;
        return Ok(Some(ProjectileSpec {
            speed: range * 1000.0 * rate / flight_ms,
            range,
            radius: 45.0,
            launch_delay_ms: round_ms(bullet.float("detachTime", 0.0) / rate).max(0),
            visual_skill_id: visual_skill_id as u32,
        }));
    }
    Ok(None)
}

/// Reads the first authored reaction motion ID (`basicMotionId` when `basicRate > 0`,
/// otherwise `miniMotionId` when `miniRate > 0`) from an NPC skill's targeting areas.
fn npc_reaction_motion_id(doc: &Document, skill: Element<'_>) -> io::Result<Option<u32>> {
    let Some(targetings) = first_child(doc, Some(skill), "TargetingList")? else {
        return Ok(None);
    };
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        for area in doc.children(areas)? {
            if doc.name(area)? != "Area" {
                continue;
            }
            let Some(reaction) = first_child(doc, Some(area), "Reaction")? else {
                continue;
            };
            let attrs = fields(doc, Some(reaction))?;
            let basic_rate = finite(attrs.float_or_text("basicRate"), 0.0);
            let basic_motion = attrs.integer("basicMotionId", 0);
            if basic_rate > 0.0 && basic_motion > 0 {
                return Ok(Some(basic_motion as u32));
            }
            let mini_rate = finite(attrs.float_or_text("miniRate"), 0.0);
            let mini_motion = attrs.integer("miniMotionId", 0);
            if mini_rate > 0.0 && mini_motion > 0 {
                return Ok(Some(mini_motion as u32));
            }
        }
    }
    Ok(None)
}

/// NPC actions the AI can play. Skills without `totalAtk` (roars, back jumps, groggy and summon
/// motions) are kept so authored AI works and scripted phases can play them; general attack
/// selection skips them.
pub(super) fn is_npc_attack(attrs: &Attributes) -> bool {
    matches!(
        attrs.text("type"),
        "normal" | "movingSkill" | "dash" | "combo" | "combo_instance"
    )
}

fn npc(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    skill_id: u32,
    animations: &AnimationDistances,
) -> io::Result<Option<NpcAttackSkill>> {
    if !is_npc_attack(attrs) {
        return Ok(None);
    }
    let action = first_child(doc, Some(skill), "Action")?;
    let rate = time_rate(attrs, 0.1);
    let stages = read_stages(doc, action, rate, Some(animations))?;
    if stages.durations_ms.is_empty() {
        return Ok(None);
    }
    let duration = stages.durations_ms.iter().sum::<i32>().clamp(700, 10_000);
    let total_atk = total_atk(attrs);
    // NPC attacks run their own impact pipeline; a super-armor reflection is no hit there.
    let mut impacts = read_impacts(doc, skill, rate, total_atk)?;
    impacts.retain(|impact| !impact.super_armor_reflect);
    let hit = impacts.first().map_or(0, |impact| impact.delay_ms);
    let hit_delay_ms = if hit > 0 {
        hit.clamp(250, 300.max(duration - 100))
    } else {
        (duration * 55 / 100).clamp(350, 400.max(duration - 150))
    };
    let authored_range = finite(attrs.float_or_text("attackRange"), 0.0);
    let area_range = impact_reach(&impacts);
    let range = match (authored_range > 0.0, area_range > 0.0) {
        (true, true) => authored_range.min(area_range),
        (true, false) => authored_range,
        (false, true) => area_range,
        (false, false) => 130.0,
    };
    let duration = impacts
        .last()
        .map_or(duration, |impact| duration.max(impact.delay_ms + 80));
    let reaction_skill_id = npc_reaction_motion_id(doc, skill)?;
    Ok(Some(NpcAttackSkill {
        reaction_skill_id,
        skill_id,
        categories: attrs
            .text("category")
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect(),
        duration_ms: duration as u64,
        hit_delay_ms: hit_delay_ms as u64,
        attack_range: range.clamp(1.0, 10_000.0),
        damage_multiplier: 1.0,
        total_atk,
        impacts,
        root_motion_distance: stages.root_motion(),
        stage_durations_ms: stages.durations_ms.clone(),
        stage_anim_seqs: stages.animations,
        ignore_defence: attrs.authored_flag("ignoreDefence"),
        fallbacks: NpcAttackFallbacks {
            hit_delay: hit <= 0,
            range: authored_range <= 0.0 && area_range <= 0.0,
        },
        motion_only: attrs
            .text("totalAtk")
            .trim()
            .parse::<f32>()
            .is_ok_and(|attack| attack <= 0.0),
    }))
}

fn total_atk(attrs: &Attributes) -> f64 {
    attrs
        .text("totalAtk")
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(0.0)
}

/// Area power: a share of `totalAtk` when the authored
/// `Effect@atk` lies in `[0, 1]` and `totalAtk` is positive, otherwise the raw value.
pub(crate) fn hit_power(total_atk: f64, atk: f32) -> f64 {
    let atk = f64::from(atk);
    if total_atk > 0.0 && (0.0..=1.0).contains(&atk) {
        total_atk * atk
    } else {
        atk
    }
}

pub(super) fn impact_reach(impacts: &[SkillImpact]) -> f32 {
    impacts
        .iter()
        .flat_map(|impact| &impact.areas)
        .map(|area| area.radius + area.offset)
        .reduce(f32::max)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StringTable;

    fn element(name: u32, attrs: u32, count: u32, children: u32, child_count: u32) -> [u32; 6] {
        [
            name,
            count | child_count << 16,
            attrs << 16,
            0,
            children << 16,
            0,
        ]
    }

    #[test]
    fn extracts_all_eligible_npc_attacks_in_order_without_repeating_ids() {
        let skills = [1, 2, 3, 4, 5, 6, 7, 8, 9, 1];
        let mut elements = vec![element(0, 0, 0, 1, 1), element(1, 0, 1, 2, 10)];
        let mut attributes = vec![[6 | 1 << 16, 100, 0]];
        for id in skills {
            elements.push(element(0, attributes.len() as u32, 3, 12, 1));
            attributes.extend([
                [7 | 1 << 16, 42, 0],
                [8 | 1 << 16, id, 0],
                [9 | 3 << 16, 0, 0],
            ]);
        }
        elements.extend([
            element(2, 0, 0, 13, 1),
            element(3, 0, 0, 14, 1),
            element(4, 0, 0, 15, 1),
            element(5, attributes.len() as u32, 1, 0, 0),
        ]);
        attributes.push([10 | 1 << 16, 720, 0]);

        let mut bytes = Vec::new();
        bytes.extend(elements.into_iter().flatten().flat_map(u32::to_le_bytes));
        let attrs_start = bytes.len();
        bytes.extend(attributes.into_iter().flatten().flat_map(u32::to_le_bytes));
        let names_start = bytes.len();
        let names = [
            "SkillData",
            "Action",
            "StageList",
            "Stage",
            "AnimSeq",
            "huntingZoneId",
            "templateId",
            "id",
            "type",
            "duration",
        ];
        let mut addresses = Vec::new();
        for name in names {
            let offset = ((bytes.len() - names_start) / 2) as u16;
            addresses.extend([0, 0]);
            addresses.extend(offset.to_le_bytes());
            bytes.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        }
        let addresses_start = bytes.len();
        bytes.extend(addresses);
        let strings_start = bytes.len();
        bytes.extend("normal\0".encode_utf16().flat_map(u16::to_le_bytes));
        let strings_end = bytes.len();

        let doc = Document {
            bytes,
            version: 1,
            elements: std::iter::once(0..attrs_start).collect(),
            attributes: std::iter::once(attrs_start..names_start).collect(),
            names: StringTable {
                segments: std::iter::once(names_start..addresses_start).collect(),
                addresses: addresses_start..strings_start,
            },
            strings: StringTable {
                segments: std::iter::once(strings_start..strings_end).collect(),
                addresses: 0..0,
            },
        };
        let result = read(&doc).unwrap();
        assert_eq!(result.npcs.len(), 1);
        let group = &result.npcs[0];
        assert_eq!((group.hunting_zone_id, group.template_id), (100, 42));
        assert_eq!(
            group
                .skills
                .iter()
                .map(|skill| skill.skill_id)
                .collect::<Vec<_>>(),
            (1..=9).collect::<Vec<_>>()
        );

        let directory = tempfile::tempdir().unwrap();
        crate::export::write_json(&directory.path().join("npc_skills.json"), &result.npcs).unwrap();
        let coverage = super::super::field_coverage::report(&doc, directory.path()).unwrap();
        let coverage = serde_json::to_value(coverage).unwrap();
        let npc = &coverage["npc_attacks"];
        assert_eq!(npc["catalog_records"], 9);
        assert_eq!(npc["duplicate_source_records"], 1);
        assert_eq!(npc["fields"]["duration_ms"]["source_and_catalog"], 9);
        assert_eq!(npc["fields"]["hit_delay_ms"]["fallback"], 9);
        assert_eq!(npc["fields"]["attack_range"]["fallback"], 9);
        assert_eq!(group.skills[8].duration_ms, 720);
        assert_eq!(group.skills[8].stage_anim_seqs[0][0].duration_ms, 720);
    }
}
