// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
    path::Path,
};

use serde::Serialize;

use crate::{Document, Element, QuestRewardItem, export::write_json};

use super::{fields, rows, sheets, world_npcs::WorldNpcs};

pub(crate) fn write(
    doc: &Document,
    npcs: &WorldNpcs,
    directory: &Path,
    counts: &mut BTreeMap<&'static str, usize>,
) -> io::Result<()> {
    let dialogues = dialogues(doc)?;
    let services = villagers(doc, npcs)?;
    let routes = pegasus_routes(doc)?;
    let achievements = achievements(doc)?;
    let hunting_zones = hunting_zones(doc)?;
    let matching = super::dungeon_matching::dungeon_matching(doc)?;
    write_json(&directory.join("villager_dialogues.json"), &dialogues)?;
    write_json(&directory.join("villager_services.json"), &services)?;
    write_json(&directory.join("pegasus_routes.json"), &routes)?;
    write_json(&directory.join("achievements.json"), &achievements)?;
    write_json(&directory.join("hunting_zones.json"), &hunting_zones)?;
    write_json(&directory.join("dungeon_matching.json"), &matching)?;
    counts.extend([
        ("villager_dialogues", dialogues.len()),
        ("villager_services", services.len()),
        ("pegasus_routes", routes.len()),
        ("achievements", achievements.len()),
        ("hunting_zones", hunting_zones.len()),
        ("dungeon_matching", matching.dungeons.len()),
    ]);
    Ok(())
}

/// The hunting zones of each continent (`ContinentData`), whose NPCs belong there.
fn hunting_zones(doc: &Document) -> io::Result<BTreeMap<i32, BTreeSet<u16>>> {
    let mut zones = BTreeMap::<_, BTreeSet<_>>::new();
    for sheet in sheets(doc, "ContinentData")? {
        for continent in doc.children(sheet)? {
            let id = fields(doc, Some(continent))?.integer("id", 0);
            for child in doc.children(continent)? {
                let hunting = fields(doc, Some(child))?.integer("id", 0);
                if doc.name(child)? == "HuntingZone"
                    && let Some(hunting) = u16::try_from(hunting).ok().filter(|&zone| zone > 0)
                {
                    zones.entry(id).or_default().insert(hunting);
                }
            }
        }
    }
    Ok(zones)
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Dialogue {
    hunting_zone_id: i32,
    template_id: i32,
    text_id: i32,
    /// What the button that closes a document says (`<CLOSEPAGEBUTTON>` of its last page).
    #[serde(skip_serializing_if = "Option::is_none")]
    close_button: Option<String>,
}

fn dialogues(doc: &Document) -> io::Result<Vec<Dialogue>> {
    let mut dialogues = BTreeMap::new();
    for sheet in sheets(doc, "VillagerDialog")? {
        let attrs = fields(doc, Some(sheet))?;
        let hunting_zone_id = attrs.integer("huntingZoneId", 0);
        let template_id = attrs.integer("id", 0);
        if template_id <= 0 {
            continue;
        }
        for row in doc.children(sheet)? {
            if doc.name(row)? == "Text"
                && fields(doc, Some(row))?.integer("id", 0) == 1
                && let Some(last_page) = doc.children(row)?.last()
            {
                // The items' own texts belong to no hunting zone.
                let close_button = (hunting_zone_id == 0)
                    .then(|| fields(doc, Some(last_page)))
                    .transpose()?
                    .and_then(|page| close_button(page.text("__value__")));
                dialogues
                    .entry((hunting_zone_id, template_id))
                    .or_insert(Dialogue {
                        hunting_zone_id,
                        template_id,
                        text_id: 1,
                        close_button,
                    });
                break;
            }
        }
    }
    Ok(dialogues.into_values().collect())
}

fn close_button(page: &str) -> Option<String> {
    let (_, label) = page.split_once("<CLOSEPAGEBUTTON>")?;
    let label = label.split_once("</CLOSEPAGEBUTTON>")?.0.trim();
    (!label.is_empty()).then(|| label.to_owned())
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct VillagerService {
    hunting_zone_id: i32,
    template_id: i32,
    services: u16,
    title: String,
}

fn villagers(doc: &Document, npcs: &WorldNpcs) -> io::Result<Vec<VillagerService>> {
    let mut titles = HashMap::new();
    for sheet_name in ["StrSheet_Creature", "StrSheet_Npc"] {
        for sheet in sheets(doc, sheet_name)? {
            for zone in doc.children(sheet)? {
                let zone_id = fields(doc, Some(zone))?.integer("id", 0);
                if zone_id <= 0 {
                    continue;
                }
                for entry in doc.children(zone)? {
                    let attrs = fields(doc, Some(entry))?;
                    let id = attrs.integer("templateId", 0);
                    let title = attrs.text("title").trim();
                    if id > 0 && !title.is_empty() {
                        titles
                            .entry((zone_id, id))
                            .or_insert_with(|| title.to_owned());
                    }
                }
            }
        }
    }
    let mut keys: BTreeSet<(i32, i32)> = titles.keys().copied().collect();
    rows(doc, "VillagerMenu", |row| {
        if let Some((zone, template)) = row.text("id").split_once(',')
            && let (Ok(zone), Ok(template)) = (zone.trim().parse(), template.trim().parse())
            && zone > 0
            && template > 0
        {
            keys.insert((zone, template));
        }
    })?;
    Ok(keys
        .into_iter()
        .filter_map(|(hunting_zone_id, template_id)| {
            let title = titles
                .remove(&(hunting_zone_id, template_id))
                .unwrap_or_default();
            let services =
                classify_villager(&title, npcs.template_name(hunting_zone_id, template_id));
            (services != 0).then_some(VillagerService {
                hunting_zone_id,
                template_id,
                services,
                title,
            })
        })
        .collect())
}

fn classify_villager(title: &str, name: &str) -> u16 {
    const MERCHANT: u16 = 1 << 0;
    const BANKER: u16 = 1 << 1;
    const PARCEL: u16 = 1 << 2;
    const BROKER: u16 = 1 << 3;
    const FLIGHT_MASTER: u16 = 1 << 4;
    const TELEPORTAL: u16 = 1 << 5;
    const SKILL_TRAINER: u16 = 1 << 6;
    const GUILD_MANAGER: u16 = 1 << 7;
    const CRYSTAL_MERCHANT: u16 = 1 << 8;
    const SPECIALTY_STORE: u16 = 1 << 9;
    let title = title.trim().to_ascii_lowercase();
    let rules: &[(&[&str], &str, u16)] = &[
        (&["crystal"], "", CRYSTAL_MERCHANT | MERCHANT),
        (&["specialty"], "", SPECIALTY_STORE | MERCHANT),
        (&["merchant", "vendor", "quartermaster"], "상인", MERCHANT),
        (&["banker"], "창고", BANKER),
        (&["parcel", "post"], "우편", PARCEL),
        (&["broker"], "거래중개", BROKER),
        (&["flight", "pegasus"], "페가수스", FLIGHT_MASTER),
        (&["teleportal", "teleport"], "차원의 마법석", TELEPORTAL),
        (
            &["tactics instructor", "magic instructor", "skill"],
            "교관",
            SKILL_TRAINER,
        ),
        (&["guild"], "길드", GUILD_MANAGER),
    ];
    let mut services = 0;
    if !title.is_empty() {
        for &(tokens, _, bits) in rules {
            if tokens.iter().any(|token| title.contains(token)) {
                services |= bits;
            }
        }
        // Brokers of towns that few players visit: "Temporarily Closed", "Vacationing".
        if title.contains("closed") || title.contains("vacationing") {
            services &= !BROKER;
        }
        if services != 0 {
            return services;
        }
    }
    for &(_, local_name, bits) in rules {
        if !local_name.is_empty() && name.contains(local_name) {
            services |= bits;
        }
    }
    services
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PegasusRoute {
    destination_region_id: i32,
    pegasus_id: i32,
    path_id: i32,
    continent_id: i32,
}

fn pegasus_routes(doc: &Document) -> io::Result<Vec<PegasusRoute>> {
    let mut continents = HashMap::new();
    for sheet in sheets(doc, "PegasusPaths")? {
        for path in doc.children(sheet)? {
            let index = fields(doc, Some(path))?.integer("index", 0);
            if index <= 0 {
                continue;
            }
            for stage in doc.children(path)? {
                let continent = fields(doc, Some(stage))?.integer("continentId", 0);
                if continent > 0 {
                    continents.insert(index, continent);
                }
            }
        }
    }
    let mut routes = Vec::new();
    let mut seen = HashSet::new();
    for sheet in sheets(doc, "PegasusRiderData")? {
        for rider in doc.children(sheet)? {
            for dest in doc.children(rider)? {
                let attrs = fields(doc, Some(dest))?;
                let destination_region_id = attrs.integer("destinationRegionId", 0);
                let path_id = attrs.integer("pegasusPathId", 0);
                if destination_region_id > 0
                    && path_id > 0
                    && seen.insert((destination_region_id, path_id))
                {
                    routes.push(PegasusRoute {
                        destination_region_id,
                        path_id,
                        pegasus_id: attrs.integer("pegasusId", 0),
                        continent_id: continents.get(&path_id).copied().unwrap_or(0),
                    });
                }
            }
        }
    }
    Ok(routes)
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Achievement {
    id: i32,
    classes: String,
    quest_id: i32,
    reward_items: Vec<QuestRewardItem>,
    active: bool,
    points: i32,
    #[serde(skip_serializing_if = "is_zero_i64")]
    money: i64,
    /// The title this achievement unlocks (`TitleReward`), keyed by the achievement ID.
    #[serde(skip_serializing_if = "is_zero_i32")]
    title: i32,
    /// Adds bag slots (`SpecialReward@type="extendInven"`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    extra_slots: bool,
    /// Accomplished by any one condition instead of all of them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    any_condition: bool,
    conditions: Vec<AchievementCondition>,
}

/// One `Condition` of an achievement: a state check or an event counter of `templateId`.
/// `param` is `value1` (a level, quest, abnormality or item); `value` is the target, `max`
/// when authored, otherwise `value1`.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct AchievementCondition {
    id: i32,
    count: bool,
    template: i32,
    param: i64,
    value: i64,
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

fn is_zero_i32(value: &i32) -> bool {
    *value == 0
}

fn achievements(doc: &Document) -> io::Result<Vec<Achievement>> {
    let mut achievements = Vec::new();
    let mut seen = HashSet::new();
    for sheet in sheets(doc, "AchievementList")? {
        let mut pending: Vec<_> = doc.children(sheet)?.collect();
        pending.reverse();
        while let Some(node) = pending.pop() {
            if doc.name(node)? != "Achievement" {
                let children: Vec<_> = doc.children(node)?.collect();
                pending.extend(children.into_iter().rev());
                continue;
            }
            let attrs = fields(doc, Some(node))?;
            let id = attrs.integer("id", 0);
            if id <= 0 || !seen.insert(id) {
                continue;
            }
            let mut conditions = Vec::new();
            let mut reward_items = Vec::new();
            let mut money = 0i64;
            let mut title = 0;
            let mut extra_slots = false;
            for child in doc.children(node)? {
                match doc.name(child)?.as_str() {
                    "Condition" => conditions.push(child),
                    "Reward" | "Rewards" | "RewardList" => {
                        achievement_rewards(doc, child, &mut reward_items)?;
                        for reward in doc.children(child)? {
                            // The title string is `@Achievement:<id>501`: titles are keyed
                            // by the achievement that unlocks them.
                            if doc.name(reward)? == "TitleReward" {
                                title = id;
                            }
                            if doc.name(reward)? == "SpecialReward" {
                                extra_slots |=
                                    fields(doc, Some(reward))?.text("type") == "extendInven";
                            }
                            if doc.name(reward)? == "MoneyReward" {
                                money += i64::from(
                                    fields(doc, Some(reward))?.integer("amount", 0).max(0),
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
            let mut parsed = Vec::new();
            for condition in &conditions {
                let condition = fields(doc, Some(*condition))?;
                let param = condition.integer("value1", 0);
                let target = match condition.integer("max", 0) {
                    max if max > 0 => max,
                    _ => param,
                };
                parsed.push(AchievementCondition {
                    id: condition.integer("id", 0),
                    count: condition.text("type") == "count",
                    template: condition.integer("templateId", 0),
                    param: i64::from(param),
                    value: i64::from(target),
                });
            }
            let mut quest_id = 0;
            if attrs.authored_flag("active")
                && let [condition] = conditions.as_slice()
            {
                let condition = fields(doc, Some(*condition))?;
                if condition.text("type") == "check" && condition.integer("templateId", 0) == 4012 {
                    quest_id = condition.integer("value1", 0);
                }
            }
            achievements.push(Achievement {
                id,
                classes: attrs.text("classes").to_owned(),
                quest_id,
                reward_items,
                active: attrs.authored_flag("active"),
                points: attrs.integer("point", 0),
                money,
                title,
                extra_slots,
                any_condition: tera_assets::achievement_any_condition(id),
                conditions: parsed,
            });
        }
    }
    Ok(achievements)
}

fn achievement_rewards(
    doc: &Document,
    reward: Element<'_>,
    output: &mut Vec<QuestRewardItem>,
) -> io::Result<()> {
    let mut pending = vec![reward];
    while let Some(node) = pending.pop() {
        if matches!(
            doc.name(node)?.as_str(),
            "Reward" | "RewardItem" | "ItemReward" | "Attributes" | "Item"
        ) {
            let attrs = fields(doc, Some(node))?;
            let id = ["templateId", "itemTemplateId"]
                .into_iter()
                .map(|key| attrs.integer(key, 0))
                .find(|&value| value > 0);
            if let Some(id) = id {
                let amount = ["amount", "itemAmount", "quantity", "count"]
                    .into_iter()
                    .map(|key| attrs.integer(key, 0))
                    .find(|&value| value > 0)
                    .unwrap_or(1);
                output.push(QuestRewardItem {
                    item_id: id as u32,
                    amount: amount as u32,
                    character_class: None,
                });
            }
        }
        let children: Vec<_> = doc.children(node)?.collect();
        pending.extend(children.into_iter().rev());
    }
    Ok(())
}
