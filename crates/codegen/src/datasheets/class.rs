// SPDX-License-Identifier: AGPL-3.0-only
//! Class tables from `UserData`: stats, levels and mana.

use super::*;

pub(super) fn mana(user: &Document<'_>) -> io::Result<Table> {
    let rows = templates_by_class(user)?
        .into_iter()
        .enumerate()
        .map(|(class, templates)| {
            let values = |template| -> io::Result<Vec<String>> {
                let mana = path(template, &["ManaPoint"])?;
                Ok(vec![
                    attr(mana, "managementType")?.to_owned(),
                    number(mana, "tickCycle")?,
                    number(mana, "effectValue")?,
                    number(mana, "decayStartTime")?,
                    number(mana, "decayStartTimeMpFull")?,
                ])
            };
            let mut profiles = templates
                .into_iter()
                .filter(|&node| child(node, "ManaPoint").is_some())
                .map(values);
            let profile = profiles.next().ok_or_else(|| {
                invalid(format!("missing ManaPoint for {}", CLASS_NAMES[class]))
            })??;
            for other in profiles {
                if other? != profile {
                    return Err(invalid(format!(
                        "inconsistent ManaPoint for {}",
                        CLASS_NAMES[class]
                    )));
                }
            }
            let mut row = vec![class.to_string(), CLASS_NAMES[class].to_owned()];
            row.extend(profile);
            Ok(row)
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Table {
        path: tera_assets::tables::MANA.path,
        content: tsv(
            &[
                "class",
                "name",
                "management",
                "tick_cycle",
                "effect",
                "decay_ms",
                "decay_full_ms",
            ],
            rows,
        ),
    })
}

/// First template of each class, checked against every other template of that class.
pub(super) fn templates_by_class<'a, 'i>(
    user: &'a Document<'i>,
) -> io::Result<Vec<Vec<Node<'a, 'i>>>> {
    let mut classes = vec![Vec::new(); CLASSES.len()];
    for template in user
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Template"))
    {
        let class = attr(template, "class")?;
        let index = CLASSES
            .iter()
            .position(|name| class.eq_ignore_ascii_case(name))
            .ok_or_else(|| invalid(format!("unknown class {class}")))?;
        classes[index].push(template);
    }
    if let Some(index) = classes.iter().position(Vec::is_empty) {
        return Err(invalid(format!("no template for class {}", CLASSES[index])));
    }
    Ok(classes)
}

pub(super) fn class_stats(user: &Document<'_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    for (index, templates) in templates_by_class(user)?.into_iter().enumerate() {
        let mut variants = Vec::new();
        for template in templates {
            let stat = path(template, &["Stat"])?;
            let critical = path(template, &["Critical"])?;
            let adjust = path(template, &["PveCriticalAdjust"])?;
            let row = vec![
                number(stat, "atk")?,
                number(stat, "def")?,
                number_or(stat, "attackSpeed", 100.0)?,
                number(critical, "str")?,
                number(critical, "res")?,
                number(critical, "powRate")?,
                number(critical, "physicalPowRate")?,
                number(critical, "magicalPowRate")?,
                number(adjust, "front")?,
                number(adjust, "right")?,
                number(adjust, "back")?,
            ];
            if number(adjust, "right")? != number(adjust, "left")? {
                return Err(invalid("PveCriticalAdjust left and right differ"));
            }
            variants.push(row);
        }
        variants.dedup();
        if variants.windows(2).any(|pair| pair[0] != pair[1]) {
            return Err(invalid(format!(
                "{} templates disagree on combat stats",
                CLASSES[index]
            )));
        }
        let mut row = vec![index.to_string(), CLASS_NAMES[index].to_owned()];
        row.extend(variants.swap_remove(0));
        rows.push(row);
    }
    Ok(Table {
        path: tera_assets::tables::CLASS_STATS.path,
        content: tsv(
            &[
                "class",
                "name",
                "power",
                "endurance",
                "attack_speed",
                "critical_factor",
                "critical_resist",
                "critical_power",
                "physical_critical_power",
                "magical_critical_power",
                "front",
                "side",
                "back",
            ],
            rows,
        ),
    })
}

pub(super) fn class_levels(user: &Document<'_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    for (index, templates) in templates_by_class(user)?.into_iter().enumerate() {
        let mut table: Option<BTreeMap<i32, (String, String)>> = None;
        for template in templates {
            let mut levels = BTreeMap::new();
            for row in path(template, &["StatByLevelTable"])?
                .children()
                .filter(|node| node.has_tag_name("StatByLevel"))
            {
                let level: i32 = attr(row, "level")?
                    .parse()
                    .map_err(|_| invalid("invalid StatByLevel level"))?;
                levels.insert(level, (number(row, "maxHp")?, number(row, "maxMp")?));
            }
            match &table {
                None => table = Some(levels),
                Some(existing) if *existing != levels => {
                    return Err(invalid(format!(
                        "{} templates disagree on HP or MP",
                        CLASSES[index]
                    )));
                }
                Some(_) => {}
            }
        }
        for (level, (hp, mp)) in table.unwrap_or_default() {
            rows.push(vec![index.to_string(), level.to_string(), hp, mp]);
        }
    }
    Ok(Table {
        path: tera_assets::tables::CLASS_LEVELS.path,
        content: tsv(&["class", "level", "max_hp", "max_mp"], rows),
    })
}
