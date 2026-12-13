// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::{self, BufRead, BufReader},
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Manifest,
    integrity::{invalid, open, read_json},
};
use crate::{
    ItemCatalog, PlayerSkill, QuestNpc, QuestWorkObject,
    cache::{QuestCollectionEntry, QuestItemAmount, SkillGrant},
    combat::NpcSkillGroup,
    items::{EquipmentStats, ITEM_METADATA_FILE},
};

#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(untagged)]
pub(crate) enum Key {
    Id(i64),
    Pair([i64; 2]),
}

fn id(value: impl Into<i64>) -> Key {
    Key::Id(value.into())
}

fn pair(first: impl Into<i64>, second: impl Into<i64>) -> Key {
    Key::Pair([first.into(), second.into()])
}

fn npc_key(npc: QuestNpc) -> Key {
    pair(npc.hunting_zone_id, npc.template_id)
}

#[derive(Serialize)]
pub(crate) struct MissingReference {
    pub(super) table: &'static str,
    record: Key,
    field: &'static str,
    pub(crate) target_table: &'static str,
    pub(crate) target: Key,
}

type Keys = HashSet<Key>;

struct Table<'a> {
    directory: &'a Path,
    name: &'static str,
    expected: usize,
}

impl Table<'_> {
    fn count(&self, actual: usize) -> io::Result<()> {
        count(self.name, self.expected, actual)
    }

    fn json<T: serde::de::DeserializeOwned>(&self) -> io::Result<Vec<T>> {
        let rows: Vec<_> = read_json(self.directory, self.name)?;
        self.count(rows.len())?;
        Ok(rows)
    }

    fn unique(&self, keys: &mut Keys, key: Key) -> io::Result<()> {
        if !keys.insert(key) {
            return Err(invalid(format!(
                "{}: duplicate key {}",
                self.name,
                serde_json::to_string(&key)?
            )));
        }
        Ok(())
    }

    fn ids(&self, field: &'static str) -> io::Result<Keys> {
        let rows = self.json::<Value>()?;
        let mut keys = Keys::with_capacity(rows.len());
        for row in rows {
            self.unique(&mut keys, id(integer(self.name, &row, field)?))?;
        }
        Ok(keys)
    }
}

fn count(label: &str, expected: usize, actual: usize) -> io::Result<()> {
    if actual != expected {
        return Err(invalid(format!(
            "{label}: expected {expected} records, found {actual}"
        )));
    }
    Ok(())
}

fn integer(file: &str, row: &Value, field: &str) -> io::Result<i64> {
    row.get(field)
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid(format!("{file}: {field} must be an integer")))
}

fn tsv<const N: usize>(
    table: &Table<'_>,
    header: &str,
    mut inspect: impl FnMut([&str; N]) -> io::Result<()>,
) -> io::Result<()> {
    let reader = BufReader::new(open(table.directory, table.name)?);
    let mut lines = reader.lines();
    if lines
        .next()
        .transpose()?
        .as_deref()
        .map(|line| line.trim_start_matches('\u{feff}'))
        != Some(header)
    {
        return Err(invalid(format!("{}: invalid TSV header", table.name)));
    }
    let mut count = 0;
    for (index, line) in lines.enumerate() {
        let line = line?;
        let columns = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| {
                invalid(format!(
                    "{}: invalid column count on line {}",
                    table.name,
                    index + 2
                ))
            })?;
        inspect(columns)
            .map_err(|error| invalid(format!("{}:{}: {error}", table.name, index + 2)))?;
        count += 1;
    }
    table.count(count)
}

fn number<T: std::str::FromStr>(field: &str, value: &str) -> io::Result<T> {
    value
        .parse()
        .map_err(|_| invalid(format!("invalid {field}")))
}

fn reference(
    output: &mut Vec<MissingReference>,
    (table, record, field): (&'static str, Key, &'static str),
    (target_table, target, keys): (&'static str, Key, &Keys),
) {
    if !keys.contains(&target) {
        output.push(MissingReference {
            table,
            record,
            field,
            target_table,
            target,
        });
    }
}

struct Index {
    npcs: Keys,
    items: Keys,
    quests: Keys,
    collections: Keys,
    work: Keys,
    teleports: Keys,
    abnormalities: Keys,
}

pub(super) fn inspect(directory: &Path, manifest: &Manifest) -> io::Result<Vec<MissingReference>> {
    let mut findings = Vec::new();
    let npcs = world(directory, manifest, &mut findings)?;
    let items = items(directory, manifest, &mut findings)?;
    let mut index = Index {
        npcs,
        items,
        quests: Keys::new(),
        collections: Keys::new(),
        work: Keys::new(),
        teleports: Table {
            directory,
            name: "teleports.json",
            expected: manifest.teleports,
        }
        .ids("Id")?,
        abnormalities: service(directory, manifest, "abnormalities", "abnormalities.json")?
            .ids("Id")?,
    };
    skills(directory, manifest, &index.npcs, &mut findings)?;
    quests(directory, manifest, &mut index, &mut findings)?;
    services(directory, manifest, &index, &mut findings)?;
    findings.sort_by_key(|row| {
        (
            row.table,
            row.record,
            row.field,
            row.target_table,
            row.target,
        )
    });
    findings.dedup_by_key(|row| {
        (
            row.table,
            row.record,
            row.field,
            row.target_table,
            row.target,
        )
    });
    Ok(findings)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Ambient {
    spawn: QuestNpc,
}

fn world(
    directory: &Path,
    manifest: &Manifest,
    findings: &mut Vec<MissingReference>,
) -> io::Result<Keys> {
    let mut npcs = Keys::new();
    let table = Table {
        directory,
        name: "npcs.tsv",
        expected: manifest.world_npcs.npc_templates,
    };
    tsv(
        &table,
        crate::combat::NPC_TABLE_HEADER,
        |[
            zone,
            template,
            shape,
            level,
            hp,
            scale,
            villager,
            _,
            appear,
            appear_task,
            hide,
            hide_task,
            exp,
            hide_at_start,
            attack,
            defence,
            size,
            wide_broadcaster,
            walk_speed,
            run_speed,
            hit_cylinders,
            anger_gauge,
        ]| {
            let zone = number::<u16>("hunting zone", zone)?;
            let template = number::<u32>("NPC template", template)?;
            number::<i32>("shape", shape)?;
            number::<i32>("level", level)?;
            number::<i64>("HP", hp)?;
            if !number::<f32>("attack", attack)?.is_finite()
                || !number::<f32>("defence", defence)?.is_finite()
                || number::<u8>("size", size)? > 2
            {
                return Err(invalid("invalid NPC combat stats"));
            }
            if !number::<f32>("scale", scale)?.is_finite()
                || !matches!(villager, "0" | "1")
                || !matches!(hide_at_start, "0" | "1")
                || !matches!(wide_broadcaster, "0" | "1")
            {
                return Err(invalid("invalid NPC scale or flag"));
            }
            for value in [walk_speed, run_speed] {
                let speed = number::<f32>("movement speed", value)?;
                if !speed.is_finite() || !(0.0..=f32::from(i16::MAX)).contains(&speed) {
                    return Err(invalid("invalid NPC movement speed"));
                }
            }
            let cylinders: Vec<crate::combat::HitCylinder> = serde_json::from_str(hit_cylinders)?;
            if cylinders.iter().any(|body| {
                body.radius <= 0.0
                    || body.height <= 0.0
                    || ![body.radius, body.height, body.angle, body.distance, body.z]
                        .iter()
                        .all(|value| value.is_finite())
            }) {
                return Err(invalid("invalid NPC hit cylinder"));
            }
            for value in [appear, appear_task, hide, hide_task] {
                number::<i32>("quest phase", value)?;
            }
            number::<i64>("experience", exp)?;
            if number::<i64>("anger gauge", anger_gauge)? < 0 {
                return Err(invalid("invalid NPC anger gauge"));
            }
            table.unique(&mut npcs, pair(zone, template))
        },
    )?;
    let mut missing = 0;
    let spawns = Table {
        directory,
        name: "spawns.tsv",
        expected: manifest.world_npcs.npc_spawns,
    };
    tsv(
        &spawns,
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz",
        |[zone, hz, template, x, y, z]| {
            number::<i32>("continent", zone)?;
            let key = pair(
                number::<u16>("hunting zone", hz)?,
                number::<u32>("NPC template", template)?,
            );
            for value in [x, y, z] {
                if !number::<f32>("position", value)?.is_finite() {
                    return Err(invalid("invalid spawn position"));
                }
            }
            missing += usize::from(!npcs.contains(&key));
            reference(
                findings,
                (spawns.name, key, "template"),
                (table.name, key, &npcs),
            );
            Ok(())
        },
    )?;
    count(
        "spawns without NPC templates",
        manifest.world_npcs.npc_spawns_without_template,
        missing,
    )?;
    let ambient = Table {
        directory,
        name: "ambient_npcs.json",
        expected: manifest.world_npcs.ambient_npc_spawns,
    };
    for row in ambient.json::<Ambient>()? {
        let key = npc_key(row.spawn);
        reference(
            findings,
            (ambient.name, key, "Spawn"),
            (table.name, key, &npcs),
        );
    }
    Ok(npcs)
}

fn items(
    directory: &Path,
    manifest: &Manifest,
    findings: &mut Vec<MissingReference>,
) -> io::Result<Keys> {
    let metadata: ItemCatalog = read_json(directory, ITEM_METADATA_FILE)?;
    count(
        "item categories",
        manifest.item_categories,
        metadata.categories.len(),
    )?;
    count(
        "item levels",
        manifest.equipment_levels,
        metadata.equipment.len(),
    )?;
    count(
        "item cooldowns",
        manifest.item_cooldowns,
        metadata.cooldowns.len(),
    )?;
    let equipment = Table {
        directory,
        name: "equipment_stats.json",
        expected: manifest.equipment_stats,
    };
    let mut known_items: Keys = metadata.categories.keys().copied().map(id).collect();
    let mut equipment_ids = Keys::new();
    for row in equipment.json::<EquipmentStats>()? {
        equipment.unique(&mut equipment_ids, id(row.item_id))?;
        known_items.insert(id(row.item_id));
        if metadata.equipment.get(&row.item_id) != Some(&row.item_level)
            || metadata.cooldowns.get(&row.item_id).copied().unwrap_or(0) != row.cool_time_sec
        {
            return Err(invalid(format!(
                "{}: item {} disagrees with {ITEM_METADATA_FILE}",
                equipment.name, row.item_id
            )));
        }
    }
    known_items.extend(
        Table {
            directory,
            name: "item_use.json",
            expected: manifest.item_use,
        }
        .ids("TemplateId")?,
    );
    let shop = Table {
        directory,
        name: "shop_items.json",
        expected: manifest.shop_items,
    };
    for key in shop.ids("TemplateId")? {
        reference(
            findings,
            (shop.name, key, "TemplateId"),
            ("item index", key, &known_items),
        );
    }
    Ok(known_items)
}

fn skills(
    directory: &Path,
    manifest: &Manifest,
    npcs: &Keys,
    findings: &mut Vec<MissingReference>,
) -> io::Result<()> {
    let players = Table {
        directory,
        name: "player_skills.json",
        expected: manifest.player_skills,
    };
    let rows = players.json::<PlayerSkill>()?;
    let mut player_keys = Keys::new();
    let mut skill_ids = Keys::new();
    for row in &rows {
        players.unique(&mut player_keys, pair(row.template_id, row.skill_id))?;
        skill_ids.insert(id(row.skill_id));
    }
    for row in rows {
        let key = pair(row.template_id, row.skill_id);
        for (field, target) in [
            ("RedirectSkillId", row.redirect_skill_id),
            ("NextSkillId", row.next_skill_id),
        ] {
            if target != 0 {
                reference(
                    findings,
                    (players.name, key, field),
                    (players.name, pair(row.template_id, target), &player_keys),
                );
            }
        }
    }
    let npc = Table {
        directory,
        name: "npc_skills.json",
        expected: manifest.npc_skill_groups,
    };
    let mut npc_keys = Keys::new();
    let mut attacks = 0;
    for row in npc.json::<NpcSkillGroup>()? {
        let key = pair(row.hunting_zone_id, row.template_id);
        npc.unique(&mut npc_keys, key)?;
        let mut ids = Keys::new();
        for skill in row.skills {
            npc.unique(&mut ids, id(skill.skill_id))?;
            attacks += 1;
        }
        reference(
            findings,
            (npc.name, key, "TemplateId"),
            ("npcs.tsv", key, npcs),
        );
    }
    count("NPC attack skills", manifest.npc_attack_skills, attacks)?;
    let templates = Table {
        directory,
        name: "skills.tsv",
        expected: manifest.player_template_skill_sets,
    };
    let mut template_keys = Keys::new();
    tsv(
        &templates,
        "template_id\tskill_ids",
        |[template, skills]| {
            let template = number::<u32>("player template", template)?;
            templates.unique(&mut template_keys, id(template))?;
            let mut ids = Keys::new();
            for raw in skills.split(',') {
                let skill = number::<u32>("skill ID", raw)?;
                templates.unique(&mut ids, id(skill))?;
                reference(
                    findings,
                    (templates.name, pair(template, skill), "skill_ids"),
                    (players.name, pair(template, skill), &player_keys),
                );
            }
            Ok(())
        },
    )?;

    let classes: BTreeMap<i32, Vec<SkillGrant>> = read_json(directory, "class_skills.json")?;
    count(
        "class skill groups",
        manifest.class_skill_groups,
        classes.len(),
    )?;
    count(
        "class skill grants",
        manifest.class_skill_grants,
        classes.values().map(Vec::len).sum(),
    )?;
    for (class, grants) in classes {
        let mut unique = HashSet::new();
        for grant in grants {
            let skill = i64::try_from(grant.skill_id)
                .map_err(|_| invalid("class_skills.json: invalid skill ID"))?;
            if !unique.insert((skill, grant.race, grant.gender, grant.is_active)) {
                return Err(invalid(format!(
                    "class_skills.json: duplicate grant for class {class} and skill {skill}"
                )));
            }
            reference(
                findings,
                ("class_skills.json", pair(class, skill), "SkillId"),
                ("player skill IDs", id(skill), &skill_ids),
            );
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Quest {
    quest_id: i32,
    start_npc: Option<QuestNpc>,
    required_quest_id: i32,
    #[serde(default)]
    required_quest_ids: Vec<i32>,
    tasks: Vec<Task>,
    rewards: Vec<Option<crate::QuestReward>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Task {
    id: i32,
    next_id: Option<i32>,
    kind: u8,
    objectives: Vec<Objective>,
    consumed_items: Vec<QuestItemAmount>,
    granted_items: Vec<QuestItemAmount>,
    complete_abnormality_id: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Objective {
    targets: Vec<QuestNpc>,
    work_object_id: i32,
    collection_id: i32,
    item_id: u32,
}

#[derive(Deserialize)]
struct UnsupportedTask {
    quest_id: i32,
    task_id: i32,
    #[serde(rename = "source_task_name")]
    _source_task_name: String,
}

fn quests(
    directory: &Path,
    manifest: &Manifest,
    index: &mut Index,
    findings: &mut Vec<MissingReference>,
) -> io::Result<()> {
    let collection = Table {
        directory,
        name: "quest_collections.json",
        expected: manifest.quest_collections,
    };
    let collections = collection.json::<QuestCollectionEntry>()?;
    count(
        "collection locations",
        manifest.quest_collection_locations,
        collections.iter().map(|row| row.locations.len()).sum(),
    )?;
    for row in collections {
        collection.unique(&mut index.collections, id(row.template_id))?;
    }
    let work = Table {
        directory,
        name: "work_objects.json",
        expected: manifest.work_objects,
    };
    let works = work.json::<QuestWorkObject>()?;
    count(
        "work object locations",
        manifest.work_object_locations,
        works.iter().map(|entry| entry.locations.len()).sum(),
    )?;
    for entry in &works {
        work.unique(&mut index.work, id(entry.template_id))?;
    }
    let table = Table {
        directory,
        name: "quests.json",
        expected: manifest.quests,
    };
    let rows = table.json::<Quest>()?;
    count(
        "quest tasks",
        manifest.quest_tasks,
        rows.iter().map(|row| row.tasks.len()).sum(),
    )?;
    for row in &rows {
        table.unique(&mut index.quests, id(row.quest_id))?;
    }
    let mut unsupported = BTreeSet::new();
    for row in rows {
        let quest = id(row.quest_id);
        if let Some(npc) = row.start_npc {
            reference(
                findings,
                (table.name, quest, "StartNpc"),
                ("npcs.tsv", npc_key(npc), &index.npcs),
            );
        }
        if row.required_quest_id > 0 {
            reference(
                findings,
                (table.name, quest, "RequiredQuestId"),
                (table.name, id(row.required_quest_id), &index.quests),
            );
        }
        for required in row.required_quest_ids {
            reference(
                findings,
                (table.name, quest, "RequiredQuestIds"),
                (table.name, id(required), &index.quests),
            );
        }
        for reward in row
            .rewards
            .into_iter()
            .flatten()
            .flat_map(|reward| reward.items)
        {
            reference(
                findings,
                (table.name, quest, "Rewards.Items"),
                ("item index", id(reward.item_id), &index.items),
            );
        }
        let mut tasks = Keys::new();
        for task in &row.tasks {
            table.unique(&mut tasks, pair(row.quest_id, task.id))?;
        }
        for task in row.tasks {
            let key = pair(row.quest_id, task.id);
            if task.kind == 0 {
                unsupported.insert(key);
            }
            if let Some(next) = task.next_id {
                reference(
                    findings,
                    (table.name, key, "NextId"),
                    ("quest tasks", pair(row.quest_id, next), &tasks),
                );
            }
            if task.complete_abnormality_id != 0 {
                reference(
                    findings,
                    (table.name, key, "CompleteAbnormalityId"),
                    (
                        "abnormalities.json",
                        id(task.complete_abnormality_id),
                        &index.abnormalities,
                    ),
                );
            }
            for goal in task.objectives {
                for npc in goal.targets {
                    reference(
                        findings,
                        (table.name, key, "Objectives.Targets"),
                        ("npcs.tsv", npc_key(npc), &index.npcs),
                    );
                }
                for (field, value, target, keys) in [
                    (
                        "Objectives.WorkObjectId",
                        i64::from(goal.work_object_id),
                        work.name,
                        &index.work,
                    ),
                    (
                        "Objectives.CollectionId",
                        i64::from(goal.collection_id),
                        collection.name,
                        &index.collections,
                    ),
                    (
                        "Objectives.ItemId",
                        i64::from(goal.item_id),
                        "item index",
                        &index.items,
                    ),
                ] {
                    if value > 0 {
                        reference(
                            findings,
                            (table.name, key, field),
                            (target, id(value), keys),
                        );
                    }
                }
            }
            for (field, items) in [
                ("ConsumedItems", task.consumed_items),
                ("GrantedItems", task.granted_items),
            ] {
                for item in items {
                    reference(
                        findings,
                        (table.name, key, field),
                        ("item index", id(item.item_id), &index.items),
                    );
                }
            }
        }
    }
    let report = Table {
        directory,
        name: "unsupported_quests.json",
        expected: manifest.unsupported_quest_tasks,
    };
    for row in report.json::<UnsupportedTask>()? {
        if !unsupported.remove(&pair(row.quest_id, row.task_id)) {
            return Err(invalid(format!(
                "{}: unexpected record for quest {}, task {}",
                report.name, row.quest_id, row.task_id
            )));
        }
    }
    if !unsupported.is_empty() {
        return Err(invalid(
            "unsupported_quests.json: missing unsupported tasks",
        ));
    }
    for entry in works {
        let key = id(entry.template_id);
        reference(
            findings,
            (work.name, key, "QuestId"),
            (table.name, id(entry.quest_id), &index.quests),
        );
        if let Some(npc) = entry.visual_npc {
            reference(
                findings,
                (work.name, key, "VisualNpc"),
                ("npcs.tsv", npc_key(npc), &index.npcs),
            );
        }
        if entry.teleport_id > 0 {
            reference(
                findings,
                (work.name, key, "TeleportId"),
                ("teleports.json", id(entry.teleport_id), &index.teleports),
            );
        }
        for item in entry.grant_items {
            reference(
                findings,
                (work.name, key, "GrantItems"),
                ("item index", id(item.item_id), &index.items),
            );
        }
    }
    Ok(())
}

fn service<'a>(
    directory: &'a Path,
    manifest: &Manifest,
    name: &str,
    file: &'static str,
) -> io::Result<Table<'a>> {
    let expected = *manifest
        .service_tables
        .get(name)
        .ok_or_else(|| invalid(format!("Manifest is missing the {name} row count")))?;
    Ok(Table {
        directory,
        name: file,
        expected,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Achievement {
    id: i32,
    quest_id: i32,
    reward_items: Vec<crate::QuestRewardItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Recipe {
    id: i32,
    result_item_id: u32,
    critical_item_id: u32,
    materials: Vec<QuestItemAmount>,
}

fn services(
    directory: &Path,
    manifest: &Manifest,
    index: &Index,
    findings: &mut Vec<MissingReference>,
) -> io::Result<()> {
    count("service tables", 12, manifest.service_tables.len())?;
    for (name, file, field) in [
        ("enchant_profiles", "enchant_profiles.json", "Id"),
        ("skill_polishing", "skill_polishing.json", "Id"),
        ("inventory_expansion", "inventory_expansion.json", "Step"),
    ] {
        service(directory, manifest, name, file)?.ids(field)?;
    }
    let crest_points = service(
        directory,
        manifest,
        "crest_max_points",
        "crest_max_points.json",
    )?;
    let costs: BTreeMap<u32, u32> = read_json(directory, crest_points.name)?;
    crest_points.count(costs.len())?;
    let routes = service(directory, manifest, "pegasus_routes", "pegasus_routes.json")?;
    let mut route_keys = Keys::new();
    for row in routes.json::<Value>()? {
        routes.unique(
            &mut route_keys,
            pair(
                integer(routes.name, &row, "DestinationRegionId")?,
                integer(routes.name, &row, "PathId")?,
            ),
        )?;
    }
    for (name, file) in [
        ("villager_dialogues", "villager_dialogues.json"),
        ("villager_services", "villager_services.json"),
    ] {
        let table = service(directory, manifest, name, file)?;
        let mut keys = Keys::new();
        for npc in table.json::<QuestNpc>()? {
            let key = npc_key(npc);
            table.unique(&mut keys, key)?;
            reference(
                findings,
                (file, key, "TemplateId"),
                ("npcs.tsv", key, &index.npcs),
            );
        }
    }
    let passivities = service(directory, manifest, "passivities", "passivities.json")?;
    let passivity_ids = passivities.ids("Id")?;
    let crests = service(directory, manifest, "crests", "crests.json")?;
    let mut keys = Keys::new();
    for row in crests.json::<Value>()? {
        let key = id(integer(crests.name, &row, "Id")?);
        crests.unique(&mut keys, key)?;
        let target = integer(crests.name, &row, "PassivityId")?;
        if target > 0 {
            reference(
                findings,
                (crests.name, key, "PassivityId"),
                (passivities.name, id(target), &passivity_ids),
            );
        }
    }
    let achievements = service(directory, manifest, "achievements", "achievements.json")?;
    let mut keys = Keys::new();
    for row in achievements.json::<Achievement>()? {
        let key = id(row.id);
        achievements.unique(&mut keys, key)?;
        if row.quest_id > 0 {
            reference(
                findings,
                (achievements.name, key, "QuestId"),
                ("quests.json", id(row.quest_id), &index.quests),
            );
        }
        for item in row.reward_items {
            reference(
                findings,
                (achievements.name, key, "RewardItems"),
                ("item index", id(item.item_id), &index.items),
            );
        }
    }
    let recipes = service(
        directory,
        manifest,
        "crafting_recipes",
        "crafting_recipes.json",
    )?;
    let mut keys = Keys::new();
    for row in recipes.json::<Recipe>()? {
        let key = id(row.id);
        recipes.unique(&mut keys, key)?;
        reference(
            findings,
            (recipes.name, key, "ResultItemId"),
            ("item index", id(row.result_item_id), &index.items),
        );
        if row.critical_item_id > 0 {
            reference(
                findings,
                (recipes.name, key, "CriticalItemId"),
                ("item index", id(row.critical_item_id), &index.items),
            );
        }
        for item in row.materials {
            reference(
                findings,
                (recipes.name, key, "Materials"),
                ("item index", id(item.item_id), &index.items),
            );
        }
    }
    Ok(())
}
