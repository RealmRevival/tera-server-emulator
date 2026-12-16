// SPDX-License-Identifier: AGPL-3.0-only
//! Skill tables: links, stamina recovery delays, projectiles and air reactions.

use super::*;

pub(super) fn skill_links(directory: &Path) -> io::Result<[Table; 4]> {
    let abnormality = read(directory, "Abnormality.xml")?;
    let effects = parse(&abnormality)?;
    let linked: HashMap<u32, Vec<u32>> = effects
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Abnormal"))
        .filter_map(|node| {
            let id = node.attribute("id")?.parse().ok()?;
            let targets = node
                .children()
                .filter_map(|effect| {
                    (effect.has_tag_name("AbnormalityEffect")
                        && effect.attribute("type") == Some("264"))
                    .then(|| effect.attribute("value")?.parse().ok())
                    .flatten()
                })
                .collect();
            Some((id, targets))
        })
        .collect();
    let paths = sheet_paths(directory, "UserSkillData_")?;
    let mut links = BTreeMap::new();
    let mut markers = BTreeMap::new();
    let mut evade_redirects = BTreeMap::new();
    let mut invincibility = BTreeMap::new();
    for path in paths {
        let xml = fs::read_to_string(path)?;
        let document = parse(xml.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(template) = root
            .attribute("templateId")
            .and_then(|id| id.parse::<u32>().ok())
        else {
            continue;
        };
        let skills: Vec<_> = root
            .children()
            .filter(|node| node.has_tag_name("Skill"))
            .collect();
        let triggers: HashSet<u32> = skills
            .iter()
            .filter_map(|&node| child(node, "ConnectSkill"))
            .flat_map(|node| node.children())
            .filter(|node| node.has_tag_name("AddAbnormalityConnectSkill"))
            .filter_map(|node| node.attribute("abnormalityId")?.parse().ok())
            .collect();
        for skill in skills {
            let Some(id) = skill.attribute("id").and_then(|id| id.parse::<u32>().ok()) else {
                continue;
            };
            if let Some(window) =
                child(skill, "Action").and_then(|action| child(action, "HitInvincible"))
                && let (Some(start), Some(end), Some(category)) = (
                    window
                        .attribute("startTime")
                        .and_then(|value| value.parse::<u32>().ok()),
                    window
                        .attribute("endTime")
                        .and_then(|value| value.parse::<u32>().ok()),
                    skill
                        .attribute("category")
                        .and_then(|value| value.split(',').next())
                        .and_then(|value| value.parse::<i32>().ok()),
                )
                && start < end
            {
                let exceptions = window
                    .attribute("exceptionalSkillCategory")
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|value| value.parse::<i32>().ok())
                    .filter(|&value| value > 0)
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                let exceptions = if exceptions.is_empty() {
                    "0".into()
                } else {
                    exceptions
                };
                invincibility.insert((template, id, category), (start, end, exceptions));
            }
            if let Some(evade) = child(skill, "Evade")
                && let (Some(abnormality), Some(redirect)) = (
                    evade
                        .attribute("abnormalityId")
                        .and_then(|value| value.parse::<u32>().ok())
                        .filter(|&id| id != 0),
                    evade
                        .attribute("redirectSkill")
                        .and_then(|value| value.parse::<u32>().ok())
                        .filter(|&id| id != 0),
                )
            {
                evade_redirects.insert((template, id), (abnormality, redirect));
            }
            if let Some(connect) = child(skill, "ConnectSkill") {
                for (ordinal, condition) in connect
                    .children()
                    .filter(|node| node.has_tag_name("AddConnectSkill"))
                    .enumerate()
                {
                    if let (Some(next), Some(categories)) = (
                        condition
                            .attribute("redirectSkill")
                            .and_then(|id| id.parse::<u32>().ok()),
                        condition
                            .attribute("categoryCondition")
                            .filter(|text| !text.trim().is_empty()),
                    ) {
                        links.insert((template, id, 0, ordinal, next), categories.to_owned());
                    }
                }
                for (ordinal, condition) in connect
                    .children()
                    .filter(|node| node.has_tag_name("AddAbnormalityConnectSkill"))
                    .enumerate()
                {
                    if let (Some(next), Some(categories)) = (
                        condition
                            .attribute("redirectSkill")
                            .and_then(|id| id.parse::<u32>().ok()),
                        condition
                            .attribute("notConnectCategory")
                            .filter(|text| !text.trim().is_empty()),
                    ) {
                        links.insert((template, id, 1, ordinal, next), categories.to_owned());
                    }
                }
            }
            if let Some(effect) = skill
                .attribute("abnormalityOnShot")
                .and_then(|id| id.parse::<u32>().ok())
                && skill
                    .attribute("abnormalityOnShotProb")
                    .and_then(|value| value.parse::<f32>().ok())
                    == Some(1.0)
            {
                let mut candidates = std::iter::once(effect)
                    .chain(linked.get(&effect).into_iter().flatten().copied());
                if let Some(marker) = candidates.find(|candidate| triggers.contains(candidate)) {
                    let delay = skill
                        .attribute("abnormalityOnShotInvokeTime")
                        .and_then(|value| value.parse::<u32>().ok())
                        .unwrap_or_default();
                    let next = skill
                        .attribute("connectNextSkill")
                        .and_then(|value| value.parse::<u32>().ok())
                        .unwrap_or_default();
                    markers.insert((template, id, next), (marker, delay));
                }
            }
        }
    }
    Ok([
        Table {
            path: tera_assets::tables::SKILL_CONNECTIONS.path,
            content: tsv(
                &[
                    "template_id",
                    "skill_id",
                    "abnormality_rule",
                    "rule_index",
                    "redirect_skill_id",
                    "categories",
                ],
                links.into_iter().map(
                    |((template, skill, abnormality, index, redirect), categories)| {
                        vec![
                            template.to_string(),
                            skill.to_string(),
                            abnormality.to_string(),
                            index.to_string(),
                            redirect.to_string(),
                            categories,
                        ]
                    },
                ),
            ),
        },
        Table {
            path: tera_assets::tables::SKILL_CONNECTION_EFFECTS.path,
            content: tsv(
                &[
                    "template_id",
                    "skill_id",
                    "next_skill_id",
                    "abnormality_id",
                    "delay_ms",
                ],
                markers
                    .into_iter()
                    .map(|((template, skill, next), (effect, delay))| {
                        [template, skill, next, effect, delay]
                            .map(|value| value.to_string())
                            .into()
                    }),
            ),
        },
        Table {
            path: tera_assets::tables::SKILL_EVADE_REDIRECTS.path,
            content: tsv(
                &[
                    "template_id",
                    "skill_id",
                    "abnormality_id",
                    "redirect_skill_id",
                ],
                evade_redirects
                    .into_iter()
                    .map(|((template, skill), (abnormality, redirect))| {
                        [template, skill, abnormality, redirect]
                            .map(|value| value.to_string())
                            .into()
                    }),
            ),
        },
        Table {
            path: tera_assets::tables::SKILL_HIT_INVINCIBILITY.path,
            content: tsv(
                &[
                    "template_id",
                    "skill_id",
                    "category",
                    "start_ms",
                    "end_ms",
                    "exception_categories",
                ],
                invincibility.into_iter().map(
                    |((template, skill, category), (start, end, exceptions))| {
                        vec![
                            template.to_string(),
                            skill.to_string(),
                            category.to_string(),
                            start.to_string(),
                            end.to_string(),
                            exceptions,
                        ]
                    },
                ),
            ),
        },
    ])
}

/// `stRecoveryDelay` of player skills that spend stamina (`UserSkillData_*.xml`): how long
/// the class pool waits after the spend before it regenerates. GF strips the attribute.
/// Keyed by `(class_id, skill_id)`, with the class taken from the skill's `templateId`.
pub(super) fn stamina_recovery_delays(directory: &Path) -> io::Result<Table> {
    let paths = sheet_paths(directory, "UserSkillData_")?;
    let number = |node: Node<'_, '_>, name: &str| {
        node.attribute(name)
            .and_then(|value| value.trim().parse::<i64>().ok())
            .unwrap_or(0)
    };
    let mut entries = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        for skill in document
            .root_element()
            .descendants()
            .filter(|node| node.has_tag_name("Skill"))
        {
            let delay = number(skill, "stRecoveryDelay");
            let spends_stamina = skill
                .descendants()
                .any(|node| node.has_tag_name("Cost") && number(node, "st") > 0);
            if delay <= 0 || !spends_stamina {
                continue;
            }
            let class_id = number(skill, "templateId") % 100 - 1;
            entries
                .entry((class_id, number(skill, "id")))
                .or_insert(delay);
        }
    }
    let rows = entries.into_iter().map(|((class_id, skill_id), delay)| {
        vec![
            class_id.to_string(),
            skill_id.to_string(),
            delay.to_string(),
        ]
    });
    Ok(Table {
        path: tera_assets::tables::STAMINA_RECOVERY_DELAYS.path,
        content: tsv(&["class_id", "skill_id", "delay_ms"], rows),
    })
}

/// Flying `ProjectileSkill` launches (`UserSkillData_*.xml`) that spawn server-driven `userslug`
/// projectiles (`S_START_USER_PROJECTILE`), such as Sorcerer Arcane Pulse (`40110..40113` ->
/// `40120..40123`). Keyed by `(class_id, skill_id)`.
pub(super) fn user_projectiles(directory: &Path) -> io::Result<Table> {
    let paths = sheet_paths(directory, "UserSkillData_")?;
    let mut entries = BTreeMap::new();
    for path in paths {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(class_name) = stem.split('_').nth(1) else {
            continue;
        };
        let Some(class_id) = CLASSES
            .iter()
            .position(|&name| name.eq_ignore_ascii_case(class_name))
        else {
            continue;
        };
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let mut slug_piercing = HashMap::new();
        for skill in root.descendants().filter(|node| node.has_tag_name("Skill")) {
            if skill.attribute("type") != Some("userslug") {
                continue;
            }
            let Some(id) = skill
                .attribute("id")
                .and_then(|id| id.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let piercing = child(skill, "Projectile")
                .and_then(|node| node.attribute("destroyWhenHit"))
                .is_some_and(|flag| flag.eq_ignore_ascii_case("false"));
            slug_piercing.insert(id, piercing);
        }
        for skill in root.descendants().filter(|node| node.has_tag_name("Skill")) {
            let Some(skill_id) = skill
                .attribute("id")
                .and_then(|id| id.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let rate = skill
                .attribute("timeRate")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|&v| v > 0.0)
                .unwrap_or(1.0);
            let Some(targeting_list) = child(skill, "TargetingList") else {
                continue;
            };
            for targeting in targeting_list
                .children()
                .filter(|node| node.has_tag_name("Targeting"))
            {
                let delay_ms = targeting
                    .attribute("time")
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .map_or(0, |t| (t / rate).round().max(0.0) as i32);
                let Some(proj_list) = child(targeting, "ProjectileSkillList") else {
                    continue;
                };
                for proj in proj_list
                    .children()
                    .filter(|node| node.has_tag_name("ProjectileSkill"))
                {
                    if !proj
                        .attribute("flying")
                        .is_some_and(|flag| flag.eq_ignore_ascii_case("true"))
                    {
                        continue;
                    }
                    let slug_id = proj
                        .attribute("id")
                        .and_then(|v| v.trim().parse::<u32>().ok())
                        .unwrap_or(0);
                    let speed = proj
                        .attribute("flyingSpeed")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let range = proj
                        .attribute("flyingDistance")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let radius = proj
                        .attribute("areaRadius")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(45.0)
                        .max(10.0);
                    let detach_distance = proj
                        .attribute("detachDistance")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let detach_height = proj
                        .attribute("detachHeight")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    if slug_id == 0 || speed <= 0.0 || range <= 0.0 {
                        continue;
                    }
                    let piercing = slug_piercing.get(&slug_id).copied().unwrap_or(false);
                    entries.entry((class_id, skill_id)).or_insert((
                        slug_id,
                        delay_ms,
                        speed.round() as i32,
                        range.round() as i32,
                        radius.round() as i32,
                        detach_distance.round() as i32,
                        detach_height.round() as i32,
                        u8::from(piercing),
                    ));
                    break;
                }
            }
        }
    }
    let rows = entries.into_iter().map(
        |(
            (class_id, skill_id),
            (slug_id, delay_ms, speed, range, radius, detach_dist, detach_h, piercing),
        )| {
            vec![
                class_id.to_string(),
                skill_id.to_string(),
                slug_id.to_string(),
                delay_ms.to_string(),
                speed.to_string(),
                range.to_string(),
                radius.to_string(),
                detach_dist.to_string(),
                detach_h.to_string(),
                piercing.to_string(),
            ]
        },
    );
    Ok(Table {
        path: tera_assets::tables::USER_PROJECTILES.path,
        content: tsv(
            &[
                "class_id",
                "skill_id",
                "slug_skill_id",
                "launch_delay_ms",
                "speed",
                "range",
                "radius",
                "detach_distance",
                "detach_height",
                "piercing",
            ],
            rows,
        ),
    })
}

/// Air-reaction (knockup / aerial chain) rules per `(class_id, skill_id, targeting_index)` from
/// `UserSkillData_*.xml`.
pub(super) fn skill_air_reactions(directory: &Path) -> io::Result<Table> {
    let mut paths: Vec<_> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("UserSkillData_")
                        && name.ends_with(".xml")
                        && !name.contains("EventSeed")
                })
        })
        .collect();
    paths.sort();

    // Key: (class_id, skill_id, targeting_index)
    // Value: (can_start, first_duration_ms, duration_ms, distance)
    let mut entries = BTreeMap::<(i32, u32, usize), (u8, i32, i32, i32)>::new();
    for file in paths {
        let text = fs::read_to_string(&file)?;
        let text = text.trim_start_matches('\u{feff}');
        let doc = parse(text)?;
        for skill in doc
            .root_element()
            .descendants()
            .filter(|node| node.has_tag_name("Skill"))
        {
            let Some(template_id) = skill
                .attribute("templateId")
                .and_then(|v| v.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let class_id = (template_id % 100) as i32 - 1;
            if !(0..13).contains(&class_id) {
                continue;
            }
            let Some(skill_id) = skill
                .attribute("id")
                .and_then(|v| v.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let Some(targeting_list) = child(skill, "TargetingList") else {
                continue;
            };
            for (targeting_idx, targeting) in targeting_list
                .children()
                .filter(|node| node.has_tag_name("Targeting"))
                .enumerate()
            {
                let Some(area_list) = child(targeting, "AreaList") else {
                    continue;
                };
                for area in area_list
                    .children()
                    .filter(|node| node.has_tag_name("Area"))
                {
                    let Some(reaction) = child(area, "Reaction") else {
                        continue;
                    };
                    let first_rate = reaction
                        .attribute("firstAirRate")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let second_rate = reaction
                        .attribute("secondAirRate")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    if first_rate <= 0.0 && second_rate <= 0.0 {
                        continue;
                    }
                    let Some(air) = child(reaction, "AirReaction") else {
                        continue;
                    };
                    let can_start = air
                        .attribute("canStart")
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
                    let duration_ms = air
                        .attribute("duration")
                        .and_then(|v| v.trim().parse::<i32>().ok())
                        .unwrap_or(0)
                        .max(0);
                    let first_duration_ms = air
                        .attribute("firstDuration")
                        .and_then(|v| v.trim().parse::<i32>().ok())
                        .unwrap_or(duration_ms)
                        .max(0);
                    let distance = air
                        .attribute("firstDistance")
                        .or_else(|| air.attribute("distance"))
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0)
                        .round() as i32;
                    entries
                        .entry((class_id, skill_id, targeting_idx))
                        .or_insert((
                            u8::from(can_start),
                            first_duration_ms,
                            duration_ms,
                            distance,
                        ));
                    break;
                }
            }
        }
    }

    let rows = entries.into_iter().map(
        |((class_id, skill_id, targeting), (can_start, first_dur, dur, dist))| {
            vec![
                class_id.to_string(),
                skill_id.to_string(),
                targeting.to_string(),
                can_start.to_string(),
                first_dur.to_string(),
                dur.to_string(),
                dist.to_string(),
            ]
        },
    );
    Ok(Table {
        path: tera_assets::tables::SKILL_AIR_REACTIONS.path,
        content: tsv(
            &[
                "class_id",
                "skill_id",
                "targeting",
                "can_start",
                "first_duration_ms",
                "duration_ms",
                "distance",
            ],
            rows,
        ),
    })
}

/// Aggro effects of player skill areas (`Area/Effect`), which the GF client DataCenter strips:
/// flat aggro (`AggroDiff`) and anger (`AngerDiff`) per hit, the taunt level limit
/// (`TauntAggro@levelLimit`) and the forced top-aggro time (`TopAggro@duration`). Keyed by
/// `(class_id, skill_id)`; when areas differ, each field keeps its largest value.
pub(super) fn skill_aggro(directory: &Path) -> io::Result<Table> {
    let value = |effect: Node<'_, '_>, tag: &str, attribute: &str| {
        child(effect, tag)
            .and_then(|node| node.attribute(attribute))
            .and_then(|text| text.trim().parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(0.0)
    };
    let mut entries = BTreeMap::<(i64, i64), [f64; 4]>::new();
    for path in sheet_paths(directory, "UserSkillData_")? {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        for skill in document
            .root_element()
            .descendants()
            .filter(|node| node.has_tag_name("Skill"))
        {
            let integer = |name: &str| {
                skill
                    .attribute(name)
                    .and_then(|text| text.trim().parse::<i64>().ok())
            };
            let (Some(template), Some(id)) = (integer("templateId"), integer("id")) else {
                continue;
            };
            for effect in skill
                .descendants()
                .filter(|node| node.has_tag_name("Area"))
                .filter_map(|area| child(area, "Effect"))
            {
                let found = [
                    value(effect, "AggroDiff", "value"),
                    value(effect, "AngerDiff", "value"),
                    value(effect, "TauntAggro", "levelLimit"),
                    value(effect, "TopAggro", "duration"),
                ];
                if found.iter().all(|value| *value == 0.0) {
                    continue;
                }
                let entry = entries.entry((template % 100 - 1, id)).or_default();
                for (kept, found) in entry.iter_mut().zip(found) {
                    *kept = kept.max(found);
                }
            }
        }
    }
    let rows = entries.into_iter().map(|((class_id, skill_id), values)| {
        let mut row = vec![class_id.to_string(), skill_id.to_string()];
        row.extend(values.iter().map(|value| format_number(*value)));
        row
    });
    Ok(Table {
        path: tera_assets::tables::SKILL_AGGRO.path,
        content: tsv(
            &[
                "class_id",
                "skill_id",
                "aggro",
                "anger",
                "taunt_level",
                "top_aggro_ms",
            ],
            rows,
        ),
    })
}
