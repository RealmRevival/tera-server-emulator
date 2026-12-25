// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn player(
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
    let defence = defence(doc, skill)?;
    let connect = first_child(doc, Some(skill), "ConnectSkill")?;
    let connect_next_skill_id = attrs.number("connectNextSkill");
    let redirect_skill_id = if kind == "change" {
        fields(doc, connect)?.number("redirectSkill")
    } else {
        0
    };
    let mut stages = read_stages(doc, action, rate, Some(animations))?;
    stages.last_until(last_targeting(doc, skill, rate)?);
    let total_atk = total_atk(attrs);
    let marks = !tera_assets::runemark_rules(template_id, skill_id).is_empty();
    let Impacts {
        strikes: impacts,
        areas,
        ..
    } = read_impacts(
        doc,
        skill,
        rate,
        total_atk,
        &|place| tera_assets::skill_area_reactions(template_id, skill_id, place),
        None,
        marks,
    )?;
    // Keep the first authored area if multiple areas have the same maximum radius.
    let largest_area = areas.iter().rev().max_by(|a, b| a.0.total_cmp(&b.0));
    let type_factors = type_factors(attrs);
    let (mut self_abnormalities, target_abnormalities) = skill_abnormalities(
        doc,
        skill,
        attrs,
        rate,
        &|id| tera_assets::skill_abnormality_landing(template_id, skill_id, id),
        None,
        marks,
    )?;
    let max_charge_ms = charge_limit_ms(doc, skill, rate)?;
    let mut friendly = friendly_areas(doc, skill, rate, (template_id, skill_id), false)?;
    let (mut stages_of_charge, mut goes_on) = (Vec::new(), None);
    if matches!(kind, "charge" | "movingCharge") {
        stages_of_charge = charge_stages(doc, skill, rate, cost.integer("mp", 0).max(0))?;
        goes_on = overcharge(doc, skill, rate)?;
    }
    if !stages_of_charge.is_empty()
        && friendly
            .iter()
            .any(|area| area.side != FriendlySide::Caster)
    {
        friendly = friendly_areas(doc, skill, rate, (template_id, skill_id), true)?;
        self_abnormalities.clear();
    }
    let is_projectile = matches!(kind, "projectile" | "userslug" | "chainProjectile");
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
        hp_cost_rate: finite(cost.float("hpRate", 0.0), 0.0).clamp(0.0, 1.0),
        stamina_cost: Some(cost.integer("st", 0).max(0)).filter(|&cost| cost != 0),
        stamina_recovery_delay_ms: tera_assets::stamina_recovery_delay(template_id, skill_id),
        gets_up: kind == "stand",
        while_reacting: attrs.authored_flag("useSkillWhileReaction"),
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
        hit_delay_ms: impacts
            .iter()
            .find(|impact| !impact.second_hit)
            .map_or(0, |impact| impact.delay_ms),
        attack_range: largest_area.map_or_else(
            || finite(attrs.float_or_text("attackRange"), 0.0),
            |area| area.0,
        ),
        attack_angle: largest_area.map_or(360.0, |area| area.1),
        offset_distance: largest_area.map_or(0.0, |area| area.2),
        is_non_damaging: matches!(kind, "counter" | "evade")
            && attrs.text("totalAtk").trim().parse::<f32>() == Ok(0.0),
        hit_on_release: matches!(kind, "charge" | "movingCharge"),
        moves_caster: kind == "evade",
        root_motion_distance: stages.root_motion(),
        damage_multiplier: 1.0,
        ignore_defence: attrs.authored_flag("ignoreDefence"),
        physical_factor: type_factors.physical,
        magical_factor: type_factors.magical,
        critical_chance_basis_points: 2500,
        total_atk,
        damage_type: type_factors.damage_type,
        spares_enemies: impacts.is_empty() && !areas.is_empty(),
        impacts: impacts.into(),
        stage_durations_ms: stages.durations_ms.into(),
        stage_anim_seqs: stages.animations.into_iter().map(Into::into).collect(),
        next_skill_id: attrs.integer("nextSkill", 0).max(0) as u32,
        connect_next_skill_id,
        is_connect: kind == "connect",
        is_held: matches!(kind, "press" | "pressHit" | "charge" | "movingCharge"),
        rear_cancel_ms: round_ms(cancel.number("rearCancelStartTime") as f32 / rate).max(0) as u32,
        chain_from_ms: first_child(doc, action, "Pending")?
            .map(|pending| fields(doc, Some(pending)))
            .transpose()?
            .map(|pending| {
                round_ms(pending.integer("startTime", 0).max(0) as f32 / rate).max(0) as u32
            }),
        stops_at_target: attrs.text("pushtarget") == "stop",
        catch_back: kind == "catchBack",
        summon_command: summon_command(doc, skill)?,
        dash: if kind == "dash" {
            let dash = fields(doc, first_child(doc, Some(skill), "Dash")?)?;
            let speed = finite(dash.float("speed", 0.0), 0.0);
            (speed > 0.0).then(|| crate::combat::SkillDash {
                speed,
                redirect_skill_id: dash.number("dashRedirectSkill"),
            })
        } else {
            None
        },
        move_cancel_ms: Some(cancel.integer("moveCancelStartTime", -1))
            .filter(|&ms| ms >= 0)
            .map(|ms| round_ms(ms as f32 / rate).max(0) as u32),
        connections: {
            let mut rules = skill_connections(doc, connect, template_id, skill_id)?;
            if kind == "evade"
                && let Some((abnormality_id, redirect_skill_id)) =
                    evade_redirect(doc, skill, template_id, skill_id)?
                && !rules.iter().any(|rule| {
                    rule.skill_id == redirect_skill_id
                        && rule.required_abnormality == Some(abnormality_id)
                })
            {
                rules.push(SkillConnection {
                    skill_id: redirect_skill_id,
                    required_abnormality: Some(abnormality_id),
                    required_crest: None,
                    required_categories: Vec::new(),
                    excluded_categories: Vec::new(),
                });
            }
            rules
        },
        start_abnormalities: tera_assets::start_abnormalities(template_id, skill_id)
            .iter()
            .map(|&(abnormality_id, delay)| SelfAbnormality {
                abnormality_id,
                on_hit: false,
                delay_ms: round_ms(delay as f32 / rate).max(0) as u32,
            })
            .collect(),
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
        shot_leaves_ms: if is_shot(kind) {
            let bullet = fields(doc, first_child(doc, Some(skill), "Bullet")?)?;
            Some(round_ms(bullet.float("detachTime", 0.0) / rate).clamp(0, 30_000) as u32)
        } else {
            None
        },
        spread: crate::combat::Spread::of(kind),
        self_abnormalities,
        target_abnormalities,
        placements: skill_placements(doc, skill, rate)?,
        bursts: if marks {
            bursts(doc, skill, rate)?
        } else {
            Vec::new()
        },
        launches: skill_launches(doc, skill, rate)?,
        collides: kind == "userslug",
        waits_for_shot: fields(doc, first_child(doc, Some(skill), "Projectile")?)?
            .authored_flag("instanceShotHit"),
        sets_off: fields(doc, first_child(doc, Some(skill), "Bullet")?)?
            .authored_flag("projectileHit"),
        life_ms: is_projectile
            .then(|| projectile_life(doc, skill, rate))
            .transpose()?,
        friendly,
        charge_stages: stages_of_charge,
        overcharge: goes_on,
        ally_abnormalities: if is_projectile {
            ally_abnormalities(doc, skill, rate)?
        } else {
            Vec::new()
        },
        targeting_costs: if is_projectile {
            Vec::new()
        } else {
            targeting_costs(doc, skill, rate)?
        },
        opens: opened_skills(doc, skill)?,
        leads_to: leads_to(doc, skill, attrs, template_id, skill_id)?,
        locks_on: locks_on(doc, skill)?,
        lock_mp: lock_mp(doc, skill)?,
    })
}

/// The skills of [`PlayerSkill::opens`].
fn opened_skills(doc: &Document, skill: Element<'_>) -> io::Result<Vec<u32>> {
    let mut opened = Vec::new();
    for part in doc.children(skill)? {
        let named = fields(doc, Some(part))?;
        match doc.name(part)?.as_str() {
            "ChargingStageList" => {
                for stage in doc.children(part)? {
                    let stage = fields(doc, Some(stage))?;
                    opened.extend([stage.number("shotSkillId"), stage.number("redirectSkill")]);
                }
            }
            // Among them those whose condition the client data lacks.
            "ConnectSkill" => {
                for rule in doc.children(part)? {
                    opened.push(fields(doc, Some(rule))?.number("redirectSkill"));
                }
            }
            "KeyState" => {
                for state in doc.children(part)? {
                    opened.push(fields(doc, Some(state))?.number("skillId"));
                }
            }
            "Drain" => opened.push(named.number("backSkillId")),
            "Dash" => opened.push(named.number("dashFailSkill")),
            "AutoContinue" => opened.push(named.number("skillId")),
            "InverseCapture" => opened.push(named.number("shotSkill")),
            _ => {}
        }
    }
    opened.retain(|&id| id != 0);
    opened.sort_unstable();
    opened.dedup();
    Ok(opened)
}

/// Whether a targeting only picks targets for the next skill. `autoLockOn` is taken for a
/// `lockOn` whose client picks by itself (Inferred).
fn picks_targets(method: &str) -> bool {
    matches!(method, "lockOn" | "autoLockOn")
}

/// The MP costs of the targetings. One that collects targets is paid when they are fired at
/// ([`lock_mp`]), and a `second_hit` belongs to the hit before it.
pub(super) fn targeting_costs(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
) -> io::Result<Vec<crate::combat::TargetingCost>> {
    let mut costs = Vec::new();
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(costs);
    };
    for targeting in doc.children(targetings)? {
        let timing = fields(doc, Some(targeting))?;
        if picks_targets(timing.text("method")) || timing.text("type") == "second_hit" {
            continue;
        }
        let mp = fields(doc, first_child(doc, Some(targeting), "Cost")?)?.integer("mp", 0);
        if mp > 0 {
            let (interval_ms, until_ms) = repetition(&timing, rate);
            costs.push(crate::combat::TargetingCost {
                mp,
                delay_ms: round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000),
                interval_ms,
                until_ms,
            });
        }
    }
    Ok(costs)
}

/// The MP cost of the targeting that collects targets for the next skill.
pub(super) fn lock_mp(doc: &Document, skill: Element<'_>) -> io::Result<i32> {
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(0);
    };
    let mut mp = 0;
    for targeting in doc.children(targetings)? {
        if picks_targets(fields(doc, Some(targeting))?.text("method")) {
            mp += fields(doc, first_child(doc, Some(targeting), "Cost")?)?.integer("mp", 0);
        }
    }
    Ok(mp.max(0))
}

/// Whether a targeting of the skill collects targets for the next one.
fn locks_on(doc: &Document, skill: Element<'_>) -> io::Result<bool> {
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(false);
    };
    for targeting in doc.children(targetings)? {
        if picks_targets(fields(doc, Some(targeting))?.text("method")) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn skill_connections(
    doc: &Document,
    connection: Option<Element<'_>>,
    template: u32,
    skill: u32,
) -> io::Result<Vec<SkillConnection>> {
    // `AddCrestConnectSkill` is not in the client data.
    let mut rules: Vec<_> = tera_assets::crest_connection(template, skill)
        .map(|(crest, skill_id)| SkillConnection {
            skill_id,
            required_abnormality: None,
            required_crest: Some(crest),
            required_categories: Vec::new(),
            excluded_categories: Vec::new(),
        })
        .into_iter()
        .collect();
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
                        required_crest: None,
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
                        required_crest: None,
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

fn evade_redirect(
    doc: &Document,
    skill: Element<'_>,
    template: u32,
    skill_id: u32,
) -> io::Result<Option<(u32, u32)>> {
    if let Some(evade) = first_child(doc, Some(skill), "Evade")? {
        let evade = fields(doc, Some(evade))?;
        let abnormality = evade.number("abnormalityId");
        let redirect = evade.number("redirectSkill");
        if abnormality != 0 && redirect != 0 {
            return Ok(Some((abnormality, redirect)));
        }
    }
    Ok(tera_assets::skill_evade_redirect(template, skill_id))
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

/// `Projectile@lifeTime`; without one the projectile ends with its last targeting.
fn projectile_life(doc: &Document, skill: Element<'_>, rate: f32) -> io::Result<u32> {
    let authored = fields(doc, first_child(doc, Some(skill), "Projectile")?)?.number("lifeTime");
    if authored > 0 {
        return Ok(authored);
    }
    Ok(last_targeting(doc, skill, rate)? as u32)
}

/// When the last targeting of a skill strikes. `second_hit`s follow a hit and do not count.
fn last_targeting(doc: &Document, skill: Element<'_>, rate: f32) -> io::Result<i32> {
    let mut last = 0;
    if let Some(targetings) = targeting_list(doc, skill)? {
        for targeting in doc.children(targetings)? {
            let timing = fields(doc, Some(targeting))?;
            if doc.name(targeting)? == "Targeting" && timing.text("type") != "second_hit" {
                let start = round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000);
                let (interval, until) = repetition(&timing, rate);
                let repeats = if interval > 0 {
                    (until - start).max(0) / interval
                } else {
                    0
                };
                last = last.max(start + repeats * interval);
            }
        }
    }
    Ok(last)
}

/// The summon order of the first `spirit*` targeting.
fn summon_command(
    doc: &Document,
    skill: Element<'_>,
) -> io::Result<Option<crate::combat::SummonCommand>> {
    let Some(targetings) = first_child(doc, Some(skill), "TargetingList")? else {
        return Ok(None);
    };
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? == "Targeting"
            && let Some(command) =
                crate::combat::SummonCommand::parse(fields(doc, Some(targeting))?.text("method"))
        {
            return Ok(Some(command));
        }
    }
    Ok(None)
}

/// Where a skill of type `kind` names the skills that count as learned with it: an element
/// (empty for the skill itself) and the attribute it or its children carry. Projectiles and the
/// next shot of an `instance` skill never do.
pub(super) fn level_links(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind.to_ascii_lowercase().as_str() {
        "combo" | "combo_instance" | "drain" | "switch" | "stone" | "movingskill" => {
            &[("", "nextSkill")]
        }
        "evade" => &[("", "nextSkill"), ("Evade", "redirectSkill")],
        "movingcharge" => &[
            ("ChargingStageList", "shotSkillId"),
            ("ChargingStageList", "redirectSkill"),
        ],
        "connect" | "change" | "inversecapture" => &[
            ("ConnectSkill", "redirectSkill"),
            ("ConnectSkill", "chanceSkill"),
            ("InverseCapture", "shotSkill"),
        ],
        "dash" => &[("Dash", "dashRedirectSkill"), ("Dash", "dashFailSkill")],
        _ => &[],
    }
}

/// The skills that count as learned with `skill`.
fn leads_to(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    template: u32,
    skill_id: u32,
) -> io::Result<Vec<u32>> {
    let links = level_links(attrs.text("type"));
    let mut linked = Vec::new();
    for &(name, field) in links.iter().chain(&[("AutoContinue", "skillId")]) {
        if name.is_empty() {
            linked.push(attrs.number(field));
        } else if let Some(element) = first_child(doc, Some(skill), name)? {
            linked.push(fields(doc, Some(element))?.number(field));
            for child in doc.children(element)? {
                linked.push(fields(doc, Some(child))?.number(field));
            }
        }
    }
    // The client lacks these links.
    if links.iter().any(|link| link.0 == "Evade") {
        linked.extend(tera_assets::skill_evade_redirect(template, skill_id).map(|to| to.1));
    }
    if links.iter().any(|link| link.0 == "ConnectSkill") {
        linked.extend(tera_assets::crest_connection(template, skill_id).map(|to| to.1));
    }
    linked.extend(tera_assets::counter_hit(template, skill_id));
    linked.retain(|&to| to != 0 && to != skill_id);
    linked.sort_unstable();
    linked.dedup();
    Ok(linked)
}

/// How `skill` blocks: held up like a shield (`Property@defence`), or while it strikes or runs
/// (`Defence@superArmor`).
pub(super) fn defence(
    doc: &Document,
    skill: Element<'_>,
) -> io::Result<Option<crate::combat::SkillDefence>> {
    let property = fields(doc, first_child(doc, Some(skill), "Property")?)?;
    let block = fields(doc, first_child(doc, Some(skill), "Defence")?)?;
    let held = property.authored_flag("defence");
    if !held && !block.authored_flag("superArmor") {
        return Ok(None);
    }
    Ok(Some(crate::combat::SkillDefence {
        striking: !held,
        all_direction: block.authored_flag("allDirection"),
        stamina_drain: stamina_drain(doc, skill)?,
        ally_zone: ally_zone(doc, skill)?,
    }))
}
