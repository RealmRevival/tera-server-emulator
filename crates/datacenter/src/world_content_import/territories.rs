// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[derive(Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
struct Perception {
    alert_radius: i64,
    alert_angle: i64,
    view_radius: i64,
    view_angle: i64,
    aggressive: bool,
    leash_range: i64,
}

pub(super) fn import_territories(
    directory: &Path,
    catalog: &RuntimeCatalog,
    shapes: &HashMap<NpcKey, i32>,
    perceptions: &mut BTreeMap<NpcKey, Value>,
) -> io::Result<TerritorySpawns> {
    let mut territories = HashMap::new();
    let mut profiles = HashMap::<_, HashSet<Perception>>::new();
    for (zone, path) in files(directory, "TerritoryData_")? {
        let source = xml_text(&path)?;
        let doc = xml(&source, &path)?;
        for row in doc.descendants().filter(|row| row.has_tag_name("Npc")) {
            let key = (zone, integer(row, "npcTemplateId"));
            // Villagers matter only when they fight: guards and quest companions placed with
            // `isAggressiveMonster` attack hostile NPCs inside their view radius.
            let fights = row
                .attribute("isAggressiveMonster")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            if perceptions.contains_key(&key)
                || !npc(key)
                    .and_then(|npc| catalog.combat.npc(npc))
                    .is_some_and(|template| {
                        (!template.is_villager || fights)
                            && template.shape_id > 0
                            && shapes.get(&key).is_some_and(|&shape| {
                                i64::from(shape) == i64::from(template.shape_id)
                            })
                    })
            {
                continue;
            }
            // Perception uses binary32 at runtime. Compare the rounded integers
            // before deciding whether placements agree on one profile.
            let rounded = |field| integer(row, field) as f32 as i64;
            profiles.entry(key).or_default().insert(Perception {
                alert_radius: rounded("alertRadius"),
                alert_angle: rounded("alertAngle"),
                view_radius: rounded("viewRadius"),
                view_angle: rounded("viewAngle"),
                aggressive: row
                    .attribute("isAggressiveMonster")
                    .is_some_and(|value| value.eq_ignore_ascii_case("true")),
                leash_range: rounded("returnDistance"),
            });
        }
        for row in doc
            .descendants()
            .filter(|row| row.has_tag_name("Territory"))
        {
            match territories.entry((zone, integer(row, "id"))) {
                Entry::Occupied(mut entry) => {
                    entry.insert(None);
                }
                Entry::Vacant(entry) => {
                    let mut counts = Vec::<(i32, i64)>::new();
                    for child in row.descendants().filter(|child| child.has_tag_name("Npc")) {
                        let id = integer(child, "npcTemplateId");
                        let count = i64::from(integer(child, "spawnCount"));
                        if let Some((_, total)) = counts.iter_mut().find(|(other, _)| *other == id)
                        {
                            *total += count;
                        } else {
                            counts.push((id, count));
                        }
                    }
                    entry.insert(Some(counts));
                }
            }
        }
    }
    for (key, profiles) in profiles {
        if profiles.len() == 1
            && let Some(profile) = profiles.into_iter().next()
            && profile.leash_range > 0
            && (profile.alert_radius > 0 || profile.aggressive && profile.view_radius > 0)
        {
            perceptions.insert(
                key,
                json!({"npc": npc_json(key), "shapeId": shapes[&key], "perception": profile}),
            );
        }
    }
    Ok(territories)
}
