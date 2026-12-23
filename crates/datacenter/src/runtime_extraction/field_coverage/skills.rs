// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::BTreeMap, io, path::Path};

use crate::{Document, Element, PlayerSkill, cache::read_json, combat::NpcSkillGroup};

use super::{
    super::{
        combat_skills::{
            impact_reach, is_npc_attack, is_player_skill, read_stages, time_rate, valid_radius,
        },
        fields, first_child, sheets,
    },
    Records, Section, Source, Status, status,
};

const PLAYER_FIELDS: [&str; 7] = [
    "mp_cost",
    "cooldown_ms",
    "max_stacks",
    "stage_durations",
    "impact_timing",
    "attack_range",
    "projectile",
];
const NPC_FIELDS: [&str; 4] = [
    "duration_ms",
    "hit_delay_ms",
    "impact_timing",
    "attack_range",
];

#[derive(Default)]
struct Timing {
    has_targeting_area: bool,
    earliest_impact: Option<i32>,
    timer_source: Source,
    defaulted_impact: bool,
}

fn timing(doc: &Document, skill: Element<'_>, rate: f32) -> io::Result<Timing> {
    let mut result = Timing::default();
    let Some(list) = first_child(doc, Some(skill), "TargetingList")? else {
        return Ok(result);
    };
    for targeting in doc.children(list)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        let mut valid = false;
        for area in doc.children(areas)? {
            if doc.name(area)? == "Area"
                && valid_radius(fields(doc, Some(area))?.float("maxRadius", 0.0))
            {
                valid = true;
                break;
            }
        }
        if !valid {
            continue;
        }
        result.has_targeting_area = true;
        let attrs = fields(doc, Some(targeting))?;
        let time = attrs.integer("time", -1);
        result.defaulted_impact |= time < 0;
        if attrs.value("time").is_some() {
            result.timer_source.mark(time >= 0);
        }
        let delay = ((time.max(0) as f32 / rate).round_ties_even() as i32).clamp(0, 30_000);
        result.earliest_impact = Some(
            result
                .earliest_impact
                .map_or(delay, |first| first.min(delay)),
        );
    }
    Ok(result)
}

#[derive(Default)]
struct TimingFacts {
    stage_fallbacks: usize,
    defaulted_impact: bool,
    positive_first_impact: bool,
}

fn projection(source: Option<Source>, populated: bool, defaulted: bool, partial: bool) -> Status {
    if populated && defaulted {
        if partial {
            Status::Partial
        } else {
            Status::Fallback
        }
    } else {
        status(source, populated)
    }
}

pub(super) fn report(doc: &Document, directory: &Path) -> io::Result<(Section, Section)> {
    let mut players = Records::<(u32, u32), 7>::default();
    let mut npcs = Records::<(u16, u32, u32), 4>::default();
    let mut player_timing = BTreeMap::new();
    let mut npc_timing = BTreeMap::new();
    for sheet in sheets(doc, "SkillData")? {
        let zone = fields(doc, Some(sheet))?.integer("huntingZoneId", 0).max(0);
        let zone = u16::try_from(zone)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        for skill in doc.children(sheet)? {
            let attrs = fields(doc, Some(skill))?;
            let (template, id) = (
                attrs.integer("templateId", 0) as u32,
                attrs.integer("id", 0) as u32,
            );
            if id == 0 {
                continue;
            }
            if zone == 0 {
                if !is_player_skill(template, id) {
                    continue;
                }
            } else if template == 0 || u16::try_from(id).is_err() || !is_npc_attack(&attrs) {
                continue;
            }
            let rate = time_rate(&attrs, if zone == 0 { 0.05 } else { 0.1 });
            let stages = read_stages(doc, first_child(doc, Some(skill), "Action")?, rate, None)?;
            if zone != 0 && stages.durations_ms.is_empty() {
                continue;
            }
            let mut duration = Source::Absent;
            if stages.has_duration_fields {
                duration.mark(stages.authored_durations > 0);
            }
            let timing = timing(doc, skill, rate)?;
            let facts = TimingFacts {
                stage_fallbacks: stages.durations_ms.len() - stages.authored_durations,
                defaulted_impact: timing.defaulted_impact,
                positive_first_impact: timing.earliest_impact.is_some_and(|delay| delay > 0),
            };
            let range = attrs.float_or_text("attackRange");
            let positive_range = range.is_finite() && range > 0.0;
            if zone == 0 {
                let precondition = first_child(doc, Some(skill), "Precondition")?;
                let condition = fields(doc, precondition)?;
                let cost = fields(doc, first_child(doc, precondition, "Cost")?)?;
                let mut projectile = Source::Absent;
                if let Some(bullet) = first_child(doc, Some(skill), "Bullet")? {
                    let bullet = fields(doc, Some(bullet))?;
                    let flight = bullet.float("flyingDuration", 0.0);
                    projectile.mark(
                        flight.is_finite()
                            && flight > 0.0
                            && bullet.integer("shotSkill", 0) > 0
                            && bullet.integer("startSkill", 0) as u32 == id,
                    );
                }
                let key = (template, id);
                players.insert(
                    key,
                    [
                        Source::attribute(&cost, "mp", cost.integer("mp", -1) >= 0),
                        Source::attribute(
                            &condition,
                            "coolTime",
                            condition.integer("coolTime", -1) >= 0,
                        ),
                        Source::attribute(
                            &condition,
                            "maxStack",
                            condition.integer("maxStack", 0) > 0,
                        ),
                        duration,
                        timing.timer_source,
                        Source::attribute(
                            &attrs,
                            "attackRange",
                            positive_range || timing.has_targeting_area,
                        ),
                        projectile,
                    ],
                    false,
                );
                player_timing.insert(key, facts);
            } else {
                let key = (zone, template, id);
                npcs.insert(
                    key,
                    [
                        duration,
                        timing.timer_source,
                        timing.timer_source,
                        Source::attribute(&attrs, "attackRange", positive_range),
                    ],
                    true,
                );
                npc_timing.entry(key).or_insert(facts);
            }
        }
    }
    let player_rows: Vec<PlayerSkill> = read_json(&directory.join("player_skills.json"))?;
    let mut player_fields = PLAYER_FIELDS.to_vec();
    player_fields.extend(["projectile_range", "projectile_radius"]);
    let mut player_report =
        Section::new(&players, player_rows.len(), PLAYER_FIELDS, &player_fields);
    for skill in player_rows {
        let key = (skill.template_id, skill.skill_id);
        let raw = |index: usize| players.rows.get(&key).map(|row| row[index]);
        let facts = player_timing.get(&key);
        let stages = facts.map_or(0, |row| row.stage_fallbacks);
        let defaulted_impact = facts.is_some_and(|row| row.defaulted_impact);
        let has_range = skill.attack_range > 0.0;
        let geometry = |present| {
            if present {
                Status::Estimated
            } else {
                Status::NotApplicable
            }
        };
        player_report.observe(
            None,
            [
                (
                    "mp_cost",
                    status(
                        raw(0),
                        skill.mp_cost > 0 || matches!(raw(0), Some(Source::Present)),
                    ),
                ),
                (
                    "cooldown_ms",
                    status(
                        raw(1),
                        skill.cooldown_ms > 0 || matches!(raw(1), Some(Source::Present)),
                    ),
                ),
                (
                    "max_stacks",
                    projection(
                        raw(2),
                        skill.max_stacks > 0,
                        raw(2).is_some_and(|s| !matches!(s, Source::Present)),
                        false,
                    ),
                ),
                (
                    "stage_durations",
                    projection(
                        raw(3),
                        !skill.stage_durations_ms.is_empty(),
                        stages > 0,
                        stages < skill.stage_durations_ms.len(),
                    ),
                ),
                (
                    "impact_timing",
                    projection(
                        raw(4),
                        !skill.impacts.is_empty(),
                        defaulted_impact,
                        matches!(raw(4), Some(Source::Present)),
                    ),
                ),
                ("attack_range", status(raw(5), has_range)),
                ("projectile", status(raw(6), skill.projectile.is_some())),
                (
                    "projectile_range",
                    geometry(
                        skill
                            .projectile
                            .as_ref()
                            .is_some_and(|spec| spec.range > 0.0),
                    ),
                ),
                (
                    "projectile_radius",
                    geometry(
                        skill
                            .projectile
                            .as_ref()
                            .is_some_and(|spec| spec.radius > 0.0),
                    ),
                ),
            ],
        );
    }
    let npc_groups: Vec<NpcSkillGroup> = read_json(&directory.join("npc_skills.json"))?;
    let mut npc_report = Section::new(
        &npcs,
        npc_groups.iter().map(|group| group.skills.len()).sum(),
        NPC_FIELDS,
        &NPC_FIELDS,
    );
    for group in npc_groups {
        for skill in group.skills {
            let key = (group.hunting_zone_id, group.template_id, skill.skill_id);
            let raw = |index: usize| npcs.rows.get(&key).map(|row| row[index]);
            let facts = npc_timing.get(&key);
            let defaulted_impact = facts.is_some_and(|row| row.defaulted_impact);
            let area_reach = impact_reach(&skill.impacts);
            let range_status = if matches!(raw(3), Some(Source::Absent | Source::Unusable))
                && area_reach > 0.0
                && skill.attack_range == area_reach.clamp(1.0, 10_000.0)
            {
                Status::Derived
            } else {
                projection(
                    raw(3),
                    skill.attack_range > 0.0,
                    raw(3).is_some_and(|s| !matches!(s, Source::Present)),
                    false,
                )
            };
            npc_report.observe(
                None,
                [
                    (
                        "duration_ms",
                        projection(
                            raw(0),
                            skill.duration_ms > 0,
                            facts.is_some_and(|row| row.stage_fallbacks > 0),
                            matches!(raw(0), Some(Source::Present)),
                        ),
                    ),
                    (
                        "hit_delay_ms",
                        projection(
                            raw(1),
                            skill.hit_delay_ms > 0,
                            facts.is_some_and(|row| !row.positive_first_impact),
                            false,
                        ),
                    ),
                    (
                        "impact_timing",
                        projection(
                            raw(2),
                            !skill.impacts.is_empty(),
                            defaulted_impact,
                            matches!(raw(2), Some(Source::Present)),
                        ),
                    ),
                    ("attack_range", range_status),
                ],
            );
        }
    }
    Ok((player_report, npc_report))
}
