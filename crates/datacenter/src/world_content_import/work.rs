// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn import_work_effects(
    directory: &Path,
    catalog_dir: &Path,
    catalog: &RuntimeCatalog,
    shapes: &HashMap<NpcKey, i32>,
    territories: &TerritorySpawns,
    defaults: &mut Value,
    report: &mut Report,
) -> io::Result<()> {
    let native_zones: HashMap<_, _> =
        read_json::<Vec<NativeTeleport>>(&catalog_dir.join("teleports.json"))?
            .into_iter()
            .map(|entry| (entry.id, entry.zone_id))
            .collect();
    let abnormalities: HashSet<_> =
        read_json::<Vec<Abnormality>>(&catalog_dir.join("abnormalities.json"))?
            .into_iter()
            .map(|entry| entry.id)
            .collect();
    let mut effects = index(defaults, "workEffects", |row| json_id(&row["templateId"]));
    let mut teleports = index(defaults, "teleports", |row| json_id(&row["id"]));
    let teleport_text = xml_text(&directory.join("TeleportData.xml"))?;
    let teleport_doc = xml(&teleport_text, &directory.join("TeleportData.xml"))?;
    let mut destinations = HashMap::new();
    for row in teleport_doc
        .descendants()
        .filter(|row| row.has_tag_name("Teleport"))
    {
        let id = integer(row, "uniqueId");
        destinations
            .entry(id)
            .and_modify(|row| *row = None)
            .or_insert(Some(row));
    }

    let script_times = script_playing_times(directory)?;
    let work_path = directory.join("WorkObjectData.xml");
    let work_text = xml_text(&work_path)?;
    let work_doc = xml(&work_text, &work_path)?;
    for row in work_doc
        .descendants()
        .filter(|row| row.has_tag_name("WorkObject"))
    {
        let id = integer(row, "templateId");
        let Some(work) = catalog
            .work_object(id)
            .filter(|_| !effects.contains_key(&id))
        else {
            continue;
        };
        let groups: Vec<_> = children(row, "WorkGroup").collect();
        if !groups
            .iter()
            .any(|&group| children(group, "Work").next().is_some())
        {
            continue;
        }
        if work.quest_id != integer(row, "isForQuestId") {
            report.incompatible_work_templates.insert(id);
            continue;
        }
        let window = (integer(row, "firstTaskId"), integer(row, "lastTaskId"));
        if window != (work.first_task, work.last_task) {
            if !matches_renumbering(directory, catalog, work, window)? {
                report.incompatible_work_templates.insert(id);
                continue;
            }
            report.remapped_work_windows.insert(id);
        }
        let Some((mut effect, teleport)) =
            read_effect(work, &groups, &abnormalities, territories, shapes, catalog)
        else {
            report.unsupported_work_effects.insert(id);
            continue;
        };
        if let Some(ms) = effect["departureScriptId"]
            .as_u64()
            .and_then(|script| script_times.get(&script))
        {
            effect["departureScriptMs"] = json!(ms);
        }
        if teleport > 0 && !teleports.contains_key(&teleport) {
            let Some(destination) = destinations
                .get(&teleport)
                .and_then(|row| *row)
                .and_then(|row| read_teleport(row, &native_zones))
            else {
                report.incompatible_work_templates.insert(id);
                continue;
            };
            teleports.insert(teleport, destination);
        }
        effects.insert(id, effect);
        report.added_work_effects += 1;
    }

    defaults["workEffects"] = Value::Array(effects.into_values().collect());
    defaults["teleports"] = Value::Array(teleports.into_values().collect());

    Ok(())
}

pub(super) fn import_work_headings(
    directory: &Path,
    catalog: &RuntimeCatalog,
) -> io::Result<Vec<Value>> {
    let mut matched = BTreeMap::<(i32, usize), (QuestPosition, Option<i16>)>::new();
    for (_, path) in files(directory, "WorkObjectTerritory_")? {
        let text = xml_text(&path)?;
        let doc = xml(&text, &path)?;
        for row in doc
            .descendants()
            .filter(|row| row.has_tag_name("WorkObject"))
        {
            let template_id = integer(row, "templateId");
            let Some(work) = catalog.work_object(template_id) else {
                continue;
            };
            let Some(position) = row
                .attribute("pos")
                .and_then(|pos| read_position(&mut pos.split(',')))
            else {
                continue;
            };
            let Some(degrees) = number(row.attribute("dir")) else {
                continue;
            };
            let mut candidates = work.locations.iter().enumerate().filter(|(_, location)| {
                distance_squared([location.x, location.y, location.z], position) <= 25.0
            });
            let (Some((index, &location)), None) = (candidates.next(), candidates.next()) else {
                continue;
            };
            let heading = packed_heading(degrees);
            matched
                .entry((template_id, index))
                .and_modify(|(_, existing)| {
                    if *existing != Some(heading) {
                        *existing = None;
                    }
                })
                .or_insert((location, Some(heading)));
        }
    }
    Ok(matched
        .into_iter()
        .filter_map(|((id, _), (pos, heading))| {
            Some(json!({"templateId": id, "position": pos, "heading": heading?}))
        })
        .collect())
}

fn matches_renumbering(
    directory: &Path,
    catalog: &RuntimeCatalog,
    work: &QuestWorkObject,
    (first, last): (i32, i32),
) -> io::Result<bool> {
    if first <= 0 || last.checked_sub(first) != work.last_task.checked_sub(work.first_task) {
        return Ok(false);
    }
    let Some(quest) = catalog.quest(work.quest_id) else {
        return Ok(false);
    };
    let mut targets = quest
        .tasks
        .iter()
        .filter(|task| task.work_object_ids().any(|id| id == work.template_id));
    let Some(target) = targets.next() else {
        return Ok(false);
    };
    if targets.next().is_some() || !(work.first_task..=work.last_task).contains(&target.id) {
        return Ok(false);
    }
    let path = directory
        .join("QuestData")
        .join(format!("{:06}.quest", work.quest_id));
    let text = match xml_text(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let reference = work.template_id.to_string();
    let parsed = xml(&text, &path)?;
    let mut tasks = parsed.descendants().filter(|row| {
        row.has_tag_name("Task")
            && row
                .descendants()
                .any(|id| id.has_tag_name("오브젝트Id") && id.text() == Some(&reference))
    });
    let local_id = tasks
        .next()
        .and_then(|row| children(row, "Header").next())
        .and_then(|header| children(header, "Id").next())
        .and_then(|id| id.text())
        .and_then(|id| id.trim().parse::<i32>().ok());
    Ok(tasks.next().is_none()
        && local_id.is_some_and(|id| {
            (first..=last).contains(&id) && id - first == target.id - work.first_task
        }))
}

/// `Script@playingTime` from every `S1ActionScripts*.xml` sheet, by script ID.
fn script_playing_times(directory: &Path) -> io::Result<HashMap<u64, u64>> {
    let mut times = HashMap::new();
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        let is_sheet = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("S1ActionScripts") && name.ends_with(".xml"));
        if !is_sheet {
            continue;
        }
        let text = xml_text(&path)?;
        let doc = xml(&text, &path)?;
        for row in doc.descendants().filter(|row| row.has_tag_name("Script")) {
            let (id, ms) = (integer(row, "id"), integer(row, "playingTime"));
            if id > 0 && ms > 0 {
                times.insert(id as u64, ms as u64);
            }
        }
    }
    Ok(times)
}

fn read_effect(
    work: &QuestWorkObject,
    groups: &[Node],
    abnormalities: &HashSet<i32>,
    territories: &TerritorySpawns,
    shapes: &HashMap<NpcKey, i32>,
    catalog: &RuntimeCatalog,
) -> Option<(Value, i32)> {
    let mut effect = json!({
        "templateId": work.template_id, "questId": work.quest_id,
        "firstTask": work.first_task, "lastTask": work.last_task,
    });
    let mut teleport = 0;
    let mut items = Vec::new();
    let mut outcomes = Vec::new();
    let mut total = 0.0;
    let deterministic = groups.len() == 1 && certain(groups[0]);
    for &group in groups {
        let weight = match group.attribute("prob") {
            Some(prob) => number(Some(prob))?,
            None => 1.0,
        };
        if weight <= 0.0 || weight > 1.0 {
            return None;
        }
        let mut spawns = Vec::new();
        let mut area = Vec::new();
        for row in children(group, "Work") {
            if !certain(row) {
                return None;
            }
            match row.attribute("type") {
                Some("teleport")
                    if deterministic && teleport == 0 && integer(row, "teleportId") > 0 =>
                {
                    teleport = integer(row, "teleportId");
                    effect["teleportId"] = json!(teleport);
                    let script = integer(row, "pcDespawnScriptId");
                    if script > 0 {
                        effect["departureScriptId"] = json!(script);
                    }
                }
                Some("item") if deterministic => {
                    let id = integer(row, "itemId");
                    let amount = integer(row, "amountMin");
                    if id <= 0 || amount <= 0 || amount != integer(row, "amountMax") {
                        return None;
                    }
                    items.push(json!({"itemId": id, "amount": amount}));
                }
                Some("npc") => spawns.extend(read_spawns(row, territories, shapes, catalog)?),
                Some("abnormality") => {
                    let id = integer(row, "abnormalityId");
                    let radius = number(row.attribute("maxRadius"))?;
                    if id <= 0 || !abnormalities.contains(&id) || radius <= 0.0 {
                        return None;
                    }
                    area.push(json!({"id": id, "radius": radius}));
                }
                _ => return None,
            }
        }
        if !spawns.is_empty() || !area.is_empty() {
            total += weight;
            outcomes.push(json!({"probability": weight, "spawns": spawns, "abnormalities": area}));
        }
    }
    if total > 1.00001 || teleport == 0 && items.is_empty() && outcomes.is_empty() {
        return None;
    }
    effect["grantItems"] = json!(items);
    effect["outcomes"] = json!(outcomes);
    Some((effect, teleport))
}

fn read_spawns(
    row: Node,
    territories: &TerritorySpawns,
    shapes: &HashMap<NpcKey, i32>,
    catalog: &RuntimeCatalog,
) -> Option<Vec<Value>> {
    let (zone, territory) = (integer(row, "huntingZoneId"), integer(row, "territoryId"));
    let (min, max) = (
        number(row.attribute("distMin"))?,
        number(row.attribute("distMax"))?,
    );
    if zone <= 0 || territory <= 0 || min < 0.0 || max < min {
        return None;
    }
    let counts = territories.get(&(zone, territory))?.as_ref()?;
    if counts.is_empty() {
        return None;
    }
    counts.iter().map(|&(id, count)| {
        let key = (zone, id);
        let template = catalog.combat.npc(npc(key)?)?;
        if !(1..=64).contains(&count) || i64::from(*shapes.get(&key)?) != i64::from(template.shape_id) { return None }
        Some(json!({"npc": npc_json(key), "count": count, "minDistance": min, "maxDistance": max}))
    }).collect()
}
