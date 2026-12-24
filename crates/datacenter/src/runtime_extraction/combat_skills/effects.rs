// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Abnormalities a skill applies to its caster and to the enemies it strikes; `landing` tells
/// how each lands on an enemy.
pub(super) fn skill_abnormalities(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    rate: f32,
    landing: &dyn Fn(u32) -> tera_assets::AbnormalityLanding,
    npc: Option<(u16, u32, u32)>,
    keep_places: bool,
) -> io::Result<(Vec<SelfAbnormality>, Vec<crate::combat::TargetAbnormality>)> {
    let keep_places = keep_places || npc.is_some_and(tera_assets::npc_skill_has_conditions);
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
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok((out, targets));
    };
    // The areas of a projectile that strikes whom it meets name no type; they are for enemies.
    let collides = npc.is_none() && attrs.text("type") == "userslug";
    let mut primary_times = HashMap::new();
    for targeting in doc.children(targetings)? {
        let timing = fields(doc, Some(targeting))?;
        if !matches!(timing.text("type"), "second_hit" | "delayed") {
            primary_times.insert(timing.number("id"), timing.integer("time", 0));
        }
    }
    let mut listed = 0;
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let index = listed;
        listed += 1;
        if npc.is_some() && only_launches(doc, targeting)? {
            continue;
        }
        let timing = fields(doc, Some(targeting))?;
        let on_hit = timing.text("type") == "second_hit";
        let late = npc.is_none() && timing.text("type") == "delayed";
        let time = if on_hit {
            let Some(&primary_time) = primary_times.get(&timing.number("id")) else {
                continue;
            };
            primary_time
        } else {
            timing.integer("time", 0)
        };
        let scaled = |time: i32| round_ms(time as f32 / rate).clamp(0, 30_000) as u32;
        let (delay, own_delay) = (scaled(time), scaled(timing.integer("time", 0)));
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        let mut place = 0;
        for area in doc.children(areas)? {
            if doc.name(area)? != "Area" {
                continue;
            }
            let here = (index, place);
            place += 1;
            let area_fields = fields(doc, Some(area))?;
            let kind = area_fields.text("type");
            let caster = kind == "me";
            let strikes = strikes_enemies(kind) || collides && kind.is_empty();
            if !caster && (kind == "pvp" || !strikes) {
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
                if id <= 0 {
                    continue;
                }
                if caster {
                    let leader = primary_times.get(&timing.number("id")).copied();
                    let leader = leader.filter(|_| late).unwrap_or(0);
                    out.push(SelfAbnormality {
                        delay_ms: delay + scaled(leader),
                        abnormality_id: id as u32,
                        on_hit,
                    });
                } else {
                    // A second hit runs on its own clock, from the strike it follows.
                    let effect = crate::combat::TargetAbnormality {
                        delay_ms: if on_hit { own_delay } else { delay },
                        abnormality_id: id as u32,
                        landing: landing(id as u32).into(),
                        second_hit: on_hit,
                        place: keep_places.then_some(here),
                        after: late.then(|| timing.integer("id", 0)),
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

/// The projectiles a skill puts down, in list order.
pub(super) fn skill_placements(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
) -> io::Result<Vec<SkillPlacement>> {
    let mut placements = Vec::new();
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(placements);
    };
    for targeting in doc.children(targetings)? {
        let timing = fields(doc, Some(targeting))?;
        // `delayed` targetings mark enemies first; what they put down is not modelled.
        if doc.name(targeting)? != "Targeting" || timing.text("type") == "delayed" {
            continue;
        }
        let Some(list) = first_child(doc, Some(targeting), "ProjectileSkillList")? else {
            continue;
        };
        for node in doc.children(list)? {
            let node = fields(doc, Some(node))?;
            let skill_id = node.number("id");
            if skill_id == 0 || finite(node.float_or_text("flyingSpeed"), 0.0) > 0.0 {
                continue;
            }
            placements.push(SkillPlacement {
                skill_id,
                delay_ms: round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000),
                distance: finite(node.float_or_text("detachDistance"), 0.0)
                    .clamp(-2_000.0, 2_000.0),
                at_end: timing.text("type") == "second_hit",
            });
        }
    }
    Ok(placements)
}

/// The projectiles of `delayed` targetings, each with the position of the targeting that has its
/// ID. They follow it when it strikes.
pub(super) fn bursts(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
) -> io::Result<Vec<crate::combat::Burst>> {
    let mut found = Vec::new();
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(found);
    };
    let mut leaders = HashMap::new();
    let mut index = 0;
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let timing = fields(doc, Some(targeting))?;
        let id = timing.integer("id", 0);
        if timing.text("type") != "delayed" {
            leaders.entry(id).or_insert(index);
        } else if let Some(&after) = leaders.get(&id)
            && let Some(list) = first_child(doc, Some(targeting), "ProjectileSkillList")?
        {
            for node in doc.children(list)? {
                let skill_id = fields(doc, Some(node))?.number("id");
                if skill_id != 0 {
                    found.push(crate::combat::Burst {
                        after,
                        targeting: index,
                        skill_id,
                        delay_ms: round_ms(timing.integer("time", 0) as f32 / rate)
                            .clamp(0, 30_000),
                    });
                }
            }
        }
        index += 1;
    }
    Ok(found)
}

/// The projectiles a skill sends out, in list order. When those leave that follow another
/// projectile (`followed`) or whom one struck (`condition_hit`) is unknown; they are left out.
pub(super) fn skill_launches(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
) -> io::Result<Vec<SkillLaunch>> {
    let mut launches = Vec::new();
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(launches);
    };
    for targeting in doc.children(targetings)? {
        let timing = fields(doc, Some(targeting))?;
        let kind = timing.text("type");
        if doc.name(targeting)? != "Targeting"
            || !matches!(kind, "" | "none" | "delayedShot" | "second_hit")
        {
            continue;
        }
        let Some(list) = first_child(doc, Some(targeting), "ProjectileSkillList")? else {
            continue;
        };
        for node in doc.children(list)? {
            let node = fields(doc, Some(node))?;
            // The client data holds some of these numbers as text, negative ones too.
            let number = |name| {
                let value = node.float(name, 0.0);
                if value == 0.0 {
                    node.text(name).trim().parse().unwrap_or(0.0)
                } else {
                    value
                }
            };
            let number = |name| finite(number(name), 0.0);
            let (skill_id, speed) = (node.number("id"), number("flyingSpeed"));
            if skill_id == 0 || speed <= 0.0 {
                continue;
            }
            launches.push(SkillLaunch {
                skill_id,
                delay_ms: round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000),
                speed,
                range: number("flyingDistance").clamp(0.0, 5_000.0),
                radius: number("areaRadius").clamp(0.0, 1_000.0),
                distance: number("detachDistance").clamp(-2_000.0, 2_000.0),
                angle: number("detachAngle"),
                height: number("detachHeight").clamp(-1_000.0, 1_000.0),
                turn: number("shootAngle"),
                forward: node.authored_flag("shootForward"),
                at_end: kind == "second_hit",
                ignores_walls: node.authored_flag("ignoreGeo"),
                on_its_own: kind == "delayedShot",
            });
        }
    }
    Ok(launches)
}

/// The areas of a player skill that strike enemies, by the ID of their targeting.
fn first_strikes(
    doc: &Document,
    targetings: Element<'_>,
    rate: f32,
) -> io::Result<HashMap<i32, Vec<crate::combat::FriendlyStrike>>> {
    let mut strikes = HashMap::<_, Vec<_>>::new();
    for targeting in doc.children(targetings)? {
        let timing = fields(doc, Some(targeting))?;
        if doc.name(targeting)? != "Targeting" || timing.text("type") == "second_hit" {
            continue;
        }
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        for area in doc.children(areas)? {
            let attrs = fields(doc, Some(area))?;
            let radius = attrs.float("maxRadius", 0.0);
            let kind = attrs.text("type");
            if doc.name(area)? != "Area"
                || !(kind.is_empty() || strikes_enemies(kind))
                || !valid_radius(radius)
            {
                continue;
            }
            strikes.entry(timing.integer("id", 0)).or_default().push(
                crate::combat::FriendlyStrike {
                    delay_ms: round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000),
                    locked: timing.text("method") == "useCollected",
                    area: super::impacts::shape(&attrs, radius),
                },
            );
        }
    }
    Ok(strikes)
}

/// The areas of a player skill for its caster's side that do something for it. The abnormalities
/// of the caster itself are among them only when the areas work `in_stages`.
pub(super) fn friendly_areas(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
    (template_id, skill_id): (u32, u32),
    in_stages: bool,
) -> io::Result<Vec<FriendlyArea>> {
    let mut found = Vec::new();
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(found);
    };
    let rule = tera_assets::friendly_rule(template_id, skill_id);
    // The skills of a class name points, however few; common skills may name a share.
    let points = tera_assets::HpRule {
        points: template_id > tera_assets::COMMON_TEMPLATE,
        split: false,
        ..Default::default()
    };
    let strikes = first_strikes(doc, targetings, rate)?;
    let raises = tera_assets::resurrection(template_id, skill_id).is_some();
    let mut index = 0;
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let here = index;
        index += 1;
        let timing = fields(doc, Some(targeting))?;
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        let (interval_ms, until_ms) = repetition(&timing, rate);
        let targeting_id = timing.integer("id", 0);
        let cleanses = tera_assets::cleanse(template_id, skill_id, targeting_id).is_some();
        for area in doc.children(areas)? {
            let attrs = fields(doc, Some(area))?;
            let kind = attrs.text("type").to_ascii_lowercase();
            let (side, others_only) = match kind.as_str() {
                "me" => (FriendlySide::Caster, false),
                "ally" => (FriendlySide::Allies, false),
                "allyexceptme" => (FriendlySide::Allies, true),
                "party" | "raid" => (FriendlySide::Party, false),
                "partyexceptme" | "raidexceptme" => (FriendlySide::Party, true),
                "allyondeath" if raises => (FriendlySide::Dead, true),
                _ => continue,
            };
            let radius = attrs.float("maxRadius", 0.0);
            if !valid_radius(radius) {
                continue;
            }
            let effect = first_child(doc, Some(area), "Effect")?;
            let gains = hp_change(doc, effect, here, points)?
                .filter(|change| change.points > 0.0 || change.share > 0.0);
            let (mut mp, mut abnormalities) = (0.0, Vec::new());
            if let Some(effect) = effect {
                for node in doc.children(effect)? {
                    let value = fields(doc, Some(node))?;
                    match doc.name(node)?.as_str() {
                        "MpDiff" => mp += value.precise("value"),
                        "AbnormalityOnCommon" if in_stages || side != FriendlySide::Caster => {
                            abnormalities.extend(Some(value.number("id")).filter(|&id| id != 0));
                        }
                        _ => {}
                    }
                }
            }
            let helps = cleanses || side == FriendlySide::Dead;
            if gains.is_none() && mp <= 0.0 && abnormalities.is_empty() && !helps {
                continue;
            }
            let after_hit = (timing.text("type") == "second_hit").then_some(targeting_id);
            found.push(FriendlyArea {
                targeting_id,
                delay_ms: round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000),
                interval_ms,
                until_ms,
                side,
                others_only,
                area: crate::combat::SkillArea {
                    hp_change: gains,
                    needs_sight: !rule.through_walls,
                    on_ground: rule.on_ground,
                    ..super::impacts::shape(&attrs, radius)
                },
                mp: mp.max(0.0) as i32,
                abnormalities,
                locked: timing.text("method") == "useCollected",
                after_hit,
                strikes: after_hit
                    .and_then(|id| strikes.get(&id).cloned())
                    .unwrap_or_default(),
            });
        }
    }
    Ok(found)
}

/// The abnormalities a projectile gives to its owner's side.
pub(super) fn ally_abnormalities(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
) -> io::Result<Vec<AllyAbnormality>> {
    let mut gifts = Vec::new();
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(gifts);
    };
    for targeting in doc.children(targetings)? {
        let timing = fields(doc, Some(targeting))?;
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        let (interval_ms, until_ms) = repetition(&timing, rate);
        for area in doc.children(areas)? {
            let attrs = fields(doc, Some(area))?;
            let radius = attrs.float("maxRadius", 0.0);
            if !matches!(attrs.text("type"), "me" | "ally" | "party" | "raid")
                || !valid_radius(radius)
            {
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
                let abnormality_id = node.number("id");
                if abnormality_id == 0 {
                    continue;
                }
                gifts.push(AllyAbnormality {
                    abnormality_id,
                    delay_ms: round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000),
                    interval_ms,
                    until_ms,
                    radius,
                    min_radius: finite(attrs.float("minRadius", 0.0), 0.0).clamp(0.0, radius),
                });
            }
        }
    }
    Ok(gifts)
}

/// How long a charge lasts before its shot goes off by itself: its stages, then
/// [`LAST_STAGE_HOLD_MS`](crate::combat::LAST_STAGE_HOLD_MS) more. Zero for a skill without
/// stages.
pub(super) fn charge_limit_ms(doc: &Document, skill: Element<'_>, rate: f32) -> io::Result<u32> {
    let Some(list) = first_child(doc, Some(skill), "ChargingStageList")? else {
        return Ok(0);
    };
    let (mut stages, mut total_ms) = (0, 0.0_f32);
    for child in doc.children(list)? {
        if doc.name(child)? == "ChargeStage" {
            stages += 1;
            let duration = fields(doc, Some(child))?.float_or_text("duration");
            total_ms += finite(duration, 0.0).max(0.0);
        }
    }
    if stages == 0 {
        return Ok(0);
    }
    let stages_ms = round_ms(total_ms / rate).max(0) as u32;
    Ok((stages_ms + crate::combat::LAST_STAGE_HOLD_MS).min(30_000))
}

/// The stages of a charge, each with its shot and its part of the MP. What the skill costs when
/// it starts is a part of the whole: a stage costs only what it has not paid yet (Inferred).
pub(super) fn charge_stages(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
    started_with: i32,
) -> io::Result<Vec<crate::combat::ChargeStage>> {
    let mut stages = Vec::new();
    let Some(list) = first_child(doc, Some(skill), "ChargingStageList")? else {
        return Ok(stages);
    };
    let total = finite(fields(doc, Some(list))?.float_or_text("costTotalMp"), 0.0).max(0.0);
    let (mut due, mut paid) = (0.0, started_with);
    for child in doc.children(list)? {
        if doc.name(child)? != "ChargeStage" {
            continue;
        }
        let stage = fields(doc, Some(child))?;
        let duration = finite(stage.float_or_text("duration"), 0.0).max(0.0);
        let share = finite(stage.float_or_text("costMpRate"), 0.0).max(0.0);
        due += total * share;
        let mp = (due.round() as i32 - paid).max(0);
        paid += mp;
        stages.push(crate::combat::ChargeStage {
            duration_ms: round_ms(duration / rate).clamp(0, 30_000),
            mp,
            shot: stage.number("shotSkillId"),
        });
    }
    Ok(stages)
}

/// The steps in which a charge goes on in its last stage. The first interval ends the first step.
pub(super) fn overcharge(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
) -> io::Result<Option<crate::combat::Overcharge>> {
    let Some(list) = first_child(doc, Some(skill), "ChargingStageList")? else {
        return Ok(None);
    };
    let Some(interval) = first_child(doc, Some(list), "Interval")? else {
        return Ok(None);
    };
    let mut last = 0.0;
    for child in doc.children(list)? {
        if doc.name(child)? == "ChargeStage" {
            let duration = fields(doc, Some(child))?.float_or_text("duration");
            last = finite(duration, 0.0).max(0.0);
        }
    }
    let (total, each) = (fields(doc, Some(list))?, fields(doc, Some(interval))?);
    let time = finite(each.float_or_text("time"), 0.0);
    if time < 1.0 || last <= time {
        return Ok(None);
    }
    let of = |total: f32, share: &str| {
        finite(total, 0.0).max(0.0) * finite(each.float_or_text(share), 0.0).max(0.0)
    };
    Ok(Some(crate::combat::Overcharge {
        interval_ms: round_ms(time / rate).max(1),
        steps: (last / time).ceil() as u32 - 1,
        hp_share: of(total.float_or_text("costTotalHpRate"), "costHpRate"),
        hp: of(total.float_or_text("costTotalHp"), "costHpRate") as i32,
        mp: of(total.float_or_text("costTotalMp"), "costMpRate") as i32,
    }))
}

/// The zone in which a block shelters allies: the first area of its first `Targeting`, unless
/// it is for the blocker alone. A target counts by its center, whatever its height.
pub(super) fn ally_zone(
    doc: &Document,
    skill: Element<'_>,
) -> io::Result<Option<crate::combat::SkillArea>> {
    let targetings = first_child(doc, Some(skill), "TargetingList")?;
    let targeting = first_child(doc, targetings, "Targeting")?;
    let areas = first_child(doc, targeting, "AreaList")?;
    let Some(area) = first_child(doc, areas, "Area")? else {
        return Ok(None);
    };
    let attrs = fields(doc, Some(area))?;
    let for_allies = ["ally", "allyExceptMe"]
        .iter()
        .any(|kind| kind.eq_ignore_ascii_case(attrs.text("type")));
    let radius = attrs.float("maxRadius", 0.0);
    if !for_allies || !valid_radius(radius) {
        return Ok(None);
    }
    Ok(Some(crate::combat::SkillArea {
        radius,
        min_radius: finite(attrs.float("minRadius", 0.0), 0.0).clamp(0.0, radius),
        angle: finite(attrs.float("rangeAngle", 360.0), 360.0)
            .abs()
            .min(360.0),
        offset: area_offset(&attrs),
        offset_angle: 0.0,
        rotate_angle: finite(attrs.float("rotateAngle", 0.0), 0.0),
        max_targets: 0,
        atk: 0.0,
        height: None,
        players_only: false,
        exact: true,
        ignore_defence: false,
        needs_sight: false,
        on_ground: false,
        place: None,
        hp_change: None,
        reaction: None,
    }))
}

/// Stamina spent by a repeating `Targeting` (`interval > 0`, `until = -1`) with a `Cost@st`,
/// as GF authors the Lancer and Warrior blocks. The times stay as authored: `timeRate`
/// paces the animation, not the cost.
pub(super) fn stamina_drain(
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
