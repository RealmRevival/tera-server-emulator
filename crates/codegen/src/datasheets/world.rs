// SPDX-License-Identifier: AGPL-3.0-only
//! World constants from `WorldData`: level adjustments, levels, experience gaps and stamina.

use super::*;

/// Dungeon entry rules: the daily entry limit of each active `DungeonConstraint` and the
/// minimum level and item level `DungeonMatching` gives the dungeon.
pub(super) fn dungeons(directory: &Path) -> io::Result<Table> {
    let constraints = read(directory, "DungeonConstraint.xml")?;
    let constraints = parse(&constraints)?;
    let matching = read(directory, "DungeonMatching.xml")?;
    let matching = parse(&matching)?;
    let levels: std::collections::HashMap<i32, (String, String)> = matching
        .descendants()
        .filter(|node| node.has_tag_name("Dungeon"))
        .filter_map(|node| {
            let id = node.attribute("id")?.trim().parse().ok()?;
            Some((
                id,
                (
                    node.attribute("dungeonMinLevel")
                        .unwrap_or("0")
                        .trim()
                        .to_owned(),
                    node.attribute("minItemLevel")
                        .unwrap_or("0")
                        .trim()
                        .to_owned(),
                ),
            ))
        })
        .collect();
    let mut rows: Vec<(i32, Vec<String>)> = constraints
        .descendants()
        .filter(|node| node.has_tag_name("Constraint"))
        .filter(|node| {
            node.attribute("isActive")
                .is_none_or(|v| v.eq_ignore_ascii_case("true"))
        })
        .filter_map(|node| {
            let continent: i32 = node.attribute("continentId")?.trim().parse().ok()?;
            let limit = node
                .attribute("enterLimitCount")
                .unwrap_or("0")
                .trim()
                .to_owned();
            let (level, item_level) = levels
                .get(&continent)
                .cloned()
                .unwrap_or_else(|| ("0".to_owned(), "0".to_owned()));
            Some((
                continent,
                vec![continent.to_string(), limit, level, item_level],
            ))
        })
        .collect();
    rows.sort_by_key(|(continent, _)| *continent);
    rows.dedup_by_key(|(continent, _)| *continent);
    Ok(Table {
        path: tera_assets::tables::DUNGEONS.path,
        content: tsv(
            &["continent_id", "daily_limit", "min_level", "min_item_level"],
            rows.into_iter().map(|(_, row)| row),
        ),
    })
}

/// Dungeon clear conditions: each `DungeonData_<continent>.xml` `ClearCondition` names an
/// NPC whose kills (`killCount`, else `amount`, else one) clear the dungeon; any row of a
/// dungeon clears it.
pub(super) fn dungeon_clears(directory: &Path) -> io::Result<Table> {
    let mut rows = std::collections::BTreeSet::new();
    for sheet in sheet_paths(directory, "DungeonData_")? {
        let Some(name) = sheet.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let text = read(directory, name)?;
        let doc = parse(&text)?;
        let root = doc.root_element();
        let Some(continent) = root
            .attribute("continentId")
            .and_then(|id| id.trim().parse::<i32>().ok())
            .or_else(|| {
                name.strip_prefix("DungeonData_")?
                    .strip_suffix(".xml")?
                    .parse()
                    .ok()
            })
        else {
            continue;
        };
        for clear in root
            .children()
            .filter(|node| node.has_tag_name("ClearCondition"))
        {
            let int = |name: &str| {
                clear
                    .attribute(name)
                    .and_then(|value| value.trim().parse::<u32>().ok())
            };
            let (Some(zone), Some(template)) = (int("huntingZoneId"), int("templateId")) else {
                continue;
            };
            let count = int("killCount")
                .or_else(|| int("amount"))
                .unwrap_or(1)
                .max(1);
            rows.insert((continent, zone, template, count));
        }
    }
    Ok(Table {
        path: tera_assets::tables::DUNGEON_CLEARS.path,
        content: tsv(
            &[
                "continent_id",
                "hunting_zone_id",
                "template_id",
                "kill_count",
            ],
            rows.into_iter().map(|(continent, zone, template, count)| {
                vec![
                    continent.to_string(),
                    zone.to_string(),
                    template.to_string(),
                    count.to_string(),
                ]
            }),
        ),
    })
}

pub(super) fn constants(root: Node<'_, '_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    let mut add = |key: &str, element: &[&str], attribute: &str| -> io::Result<()> {
        let node = path(root, element)?;
        rows.push(vec![key.to_owned(), number(node, attribute)?]);
        Ok(())
    };
    add("critical_damage_rate", &["Critical"], "damageRate")?;
    add("critical_size_player", &["Critical"], "player")?;
    add("critical_size_large", &["Critical"], "npcLarge")?;
    add("critical_size_medium", &["Critical"], "npcMedium")?;
    add("critical_size_small", &["Critical"], "npcSmall")?;
    add("critical_size_other", &["Critical"], "elseCreature")?;
    add("critical_heal_power", &["Critical"], "healPowerRate")?;
    add("attack_stat_rate", &["Atk"], "statRate")?;
    add("weapon_attack_rate", &["Atk"], "adjDual")?;
    add("endurance_defence_rate", &["Def"], "adjMail")?;
    add("defence_exponent", &["Def"], "powAdjust")?;
    add(
        "type_attack_const",
        &["SkillDamageTypeConstant"],
        "skillDamageTypeAttackConst",
    )?;
    add(
        "type_defence_const",
        &["SkillDamageTypeConstant"],
        "skillDamageTypeDefenceConst",
    )?;
    add(
        "damage_penetration_const",
        &["IgnoreDefence"],
        "damagePenetrationConst",
    )?;
    add(
        "max_damage_penetration",
        &["IgnoreDefence"],
        "maxDamagePenetration",
    )?;
    add("max_ignore_defence", &["IgnoreDefence"], "maxIgnoreDefence")?;
    add(
        "hit_count_damage_a",
        &["DamageFormula"],
        "hitCountDamageRevisionA",
    )?;
    add(
        "hit_count_damage_b",
        &["DamageFormula"],
        "hitCountDamageRevisionB",
    )?;
    add(
        "untargeted_pc_damage_small",
        &["HitDamageAdjustForPC"],
        "bySmallNpc",
    )?;
    add(
        "untargeted_pc_damage_medium",
        &["HitDamageAdjustForPC"],
        "byMediumNpc",
    )?;
    add(
        "untargeted_pc_damage_large",
        &["HitDamageAdjustForPC"],
        "byLargeNpc",
    )?;
    add(
        "hp_recovery_interval_ms",
        &["UserHpRecovery"],
        "recoveryInterval",
    )?;
    add("hp_recovery_rate", &["UserHpRecovery"], "recoveryRate")?;
    add(
        "combat_timeout_pve_ms",
        &["UserCombatStatus"],
        "timeoutOnPve",
    )?;
    add(
        "combat_timeout_pvp_ms",
        &["UserCombatStatus"],
        "timeoutOnPvp",
    )?;
    add("warning_hp_ratio", &["UserWarningHp"], "percent")?;
    add("loot_distance", &["DroppedItem"], "lootingDistance")?;
    add(
        "loot_ownership_sec",
        &["DroppedItem"],
        "ownershipGuaranteeSec",
    )?;
    add("loot_despawn_sec", &["DroppedItem"], "spawnGuaranteeSec")?;
    add("aggro_return_distance", &["Aggro"], "returnDistance")?;
    add("revival_hp_rate", &["Revival"], "recoveryRateHp")?;
    add("revival_auto_sec", &["Revival"], "autoRevivalTime")?;
    add("aggro_check_interval_ms", &["Aggro"], "aggroCheckInterval")?;
    add("aggro_first_by_view", &["Aggro"], "firstAggroByMonsterView")?;
    add("aggro_decrease_rate", &["Aggro"], "aggroDecreaseRate")?;
    add(
        "aggro_decrease_amount",
        &["Aggro"],
        "basicAggroDecreaseAmount",
    )?;
    add(
        "aggro_target_change_gap",
        &["Aggro"],
        "targetChangeAggroGap",
    )?;
    add("aggro_new_target_bonus", &["Aggro"], "newTargetAggroBonus")?;
    add(
        "max_skill_attack_advantage_level",
        &["LevelAdjust", "MaxSkillAtkAdvantage"],
        "applyLevel",
    )?;
    rows.sort();
    Ok(Table {
        path: tera_assets::tables::CONSTANTS.path,
        content: tsv(&["key", "value"], rows),
    })
}

pub(super) fn level_adjust(root: Node<'_, '_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    for (kind, element) in [("damage", "Damage"), ("critical", "Critical")] {
        let section = path(root, &["LevelAdjust", element])?;
        for (enemy, name) in [
            ("strong", "StrongEnemy"),
            ("strong_light_party", "StrongEnemyLightParty"),
            ("strong_solo", "StrongEnemySolo"),
            ("weak", "WeakEnemy"),
        ] {
            let node = path(section, &[name])?;
            rows.push(vec![
                kind.to_owned(),
                enemy.to_owned(),
                number(node, "pve")?,
                number(node, "pveMax")?,
                number(node, "pvp")?,
                number(node, "pvpMax")?,
            ]);
        }
    }
    Ok(Table {
        path: tera_assets::tables::LEVEL_ADJUST.path,
        content: tsv(&["kind", "enemy", "pve", "pve_max", "pvp", "pvp_max"], rows),
    })
}

pub(super) fn target_count_adjust(root: Node<'_, '_>) -> io::Result<Table> {
    let rows = path(root, &["DamageAdjust"])?
        .children()
        .filter(|node| node.has_tag_name("Adjust"))
        .map(|node| {
            Ok(vec![
                number(node, "targetCount")?,
                number(node, "normalAtk")?,
                number(node, "pierceAtk")?,
            ])
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Table {
        path: tera_assets::tables::TARGET_COUNT_ADJUST.path,
        content: tsv(&["targets", "normal", "pierce"], rows),
    })
}

pub(super) fn levels(root: Node<'_, '_>) -> io::Result<Table> {
    let rows = path(root, &["StatByLevel"])?
        .children()
        .filter(|node| node.has_tag_name("Stat"))
        .map(|node| Ok(vec![number(node, "level")?, number(node, "expNeeded")?]))
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Table {
        path: tera_assets::tables::LEVELS.path,
        content: tsv(&["level", "cumulative_exp_to_next"], rows),
    })
}

pub(super) fn exp_level_gap(root: Node<'_, '_>) -> io::Result<Table> {
    let exp = path(root, &["LevelAdjust", "Exp"])?;
    let rows = exp
        .children()
        .filter(|node| node.has_tag_name("WeakEnemy"))
        .map(|node| {
            Ok(vec![
                number(node, "levelGap")?,
                number(node, "expAdjust")?,
                number(node, "goldBagAdjust")?,
                number(node, "itemBagAdjust")?,
            ])
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Table {
        path: tera_assets::tables::EXP_LEVEL_GAP.path,
        content: tsv(
            &["level_gap", "exp_penalty", "gold_penalty", "item_penalty"],
            rows,
        ),
    })
}

/// Class resource (`Stamina`): maximum, tick and recovery rates. Classes without an entry have
/// no resource; dynamic maximums by level are listed as extra rows.
pub(super) fn stamina(root: Node<'_, '_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    for node in path(root, &["Stamina"])?
        .children()
        .filter(Node::is_element)
    {
        let name = node.tag_name().name().to_ascii_lowercase();
        let Some(class) = CLASSES.iter().position(|class| *class == name) else {
            continue;
        };
        let base = [
            number(node, "tickInterval")?,
            number(node, "recoveryRateNormal")?,
            number(node, "recoveryRateLow")?,
        ];
        let mut row = vec![
            class.to_string(),
            CLASS_NAMES[class].to_owned(),
            "0".to_owned(),
            number(node, "maxST")?,
        ];
        row.extend(base.clone());
        rows.push(row);
        for dynamic in node
            .children()
            .filter(|n| n.has_tag_name("DynamicMaxStamina"))
        {
            let mut row = vec![
                class.to_string(),
                CLASS_NAMES[class].to_owned(),
                number(dynamic, "level")?,
                number(dynamic, "maxST")?,
            ];
            row.extend(base.clone());
            rows.push(row);
        }
    }
    rows.sort_by_key(|row| {
        (
            row[0].parse::<i32>().unwrap_or(0),
            row[2].parse::<i32>().unwrap_or(0),
        )
    });
    Ok(Table {
        path: tera_assets::tables::STAMINA.path,
        content: tsv(
            &[
                "class",
                "name",
                "from_level",
                "max",
                "tick_ms",
                "recovery_normal",
                "recovery_low",
            ],
            rows,
        ),
    })
}
