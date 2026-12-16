// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Places quest-phased NPCs (such as the floating objective markers) whose spawn the client
/// DataCenter does not list, using the historical territory position, height offset and heading.
pub(super) fn import_placements(
    directory: &Path,
    catalog: &RuntimeCatalog,
    phases: &BTreeMap<NpcKey, Value>,
    placements: &mut BTreeMap<(NpcKey, i32, i32), Value>,
) -> io::Result<()> {
    let mut known = HashSet::new();
    let mut continents = HashMap::<i32, HashMap<i32, usize>>::new();
    for (continent, spawn) in catalog.combat.all_spawns() {
        let key = (
            i32::from(spawn.npc.hunting_zone_id),
            spawn.npc.template_id as i32,
        );
        known.insert(key);
        *continents
            .entry(key.0)
            .or_default()
            .entry(continent)
            .or_default() += 1;
    }
    for (zone, path) in files(directory, "TerritoryData_")? {
        // The client lists each hunting zone's spawns under one continent in practice.
        let Some(continent) = continents.get(&zone).and_then(|counts| {
            counts
                .iter()
                .max_by_key(|&(id, count)| (*count, -*id))
                .map(|(&id, _)| id)
        }) else {
            continue;
        };
        let source = xml_text(&path)?;
        let doc = xml(&source, &path)?;
        for row in doc.descendants().filter(|row| row.has_tag_name("Npc")) {
            let key = (zone, integer(row, "npcTemplateId"));
            if !phases.contains_key(&key)
                || known.contains(&key)
                || npc(key).is_none_or(|npc| catalog.combat.npc(npc).is_none())
                || integer(row, "spawnCount") != 1
            {
                continue;
            }
            let Some([x, y, z]) = row
                .attribute("pos")
                .and_then(|pos| read_position(&mut pos.split(',')))
            else {
                continue;
            };
            let z = z + number(row.attribute("offsetZ")).unwrap_or(0.0);
            let degrees = number(row.attribute("dir")).unwrap_or(0.0);
            let heading = packed_heading(degrees);
            placements.insert(
                (key, x as i32, y as i32),
                json!({
                    "continentId": continent,
                    "huntingZoneId": key.0,
                    "templateId": key.1,
                    "x": x,
                    "y": y,
                    "z": z,
                    "heading": heading,
                }),
            );
        }
    }
    Ok(())
}
