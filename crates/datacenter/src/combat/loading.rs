// SPDX-License-Identifier: AGPL-3.0-only
//! Loading NPC templates, spawns and ambient NPCs from the catalog tables.

use super::*;

pub(crate) fn load_npcs_tsv(path: &Path) -> io::Result<HashMap<QuestNpc, NpcTemplate>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error),
    };
    let mut npcs = HashMap::new();
    for line in text.lines().skip(1) {
        let parts: Vec<_> = line.split('\t').collect();
        if parts.len() < 8 {
            continue;
        }
        let Ok(hunting_zone_id) = parts[0].parse::<u16>() else {
            continue;
        };
        let Ok(template_id) = parts[1].parse::<u32>() else {
            continue;
        };
        let shape_id = parts[2].parse::<u32>().unwrap_or(0);
        let level = parts[3].parse::<i32>().unwrap_or(1).max(1);
        let max_hp = parts[4].parse::<i64>().unwrap_or(1_000).max(1);
        let is_villager = parts[6] == "1";
        let name = parts[7].to_string();
        let appear_quest_id = parts
            .get(8)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let appear_quest_task_id = parts
            .get(9)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let hide_quest_id = parts
            .get(10)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let hide_quest_task_id = parts
            .get(11)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let exp = parts
            .get(12)
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            .max(0);
        let hide_at_task_start = parts.get(13).is_some_and(|&s| s == "1");
        let float = |index: usize| {
            parts
                .get(index)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .unwrap_or(0.0)
        };
        let size = parts
            .get(16)
            .and_then(|s| s.parse::<u8>().ok())
            .map_or_else(NpcSize::default, NpcSize::from_code);
        let key = QuestNpc {
            hunting_zone_id,
            template_id,
        };
        let scale = float(5);
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        npcs.insert(
            key,
            NpcTemplate {
                key,
                name,
                shape_id,
                level,
                max_hp,
                scale,
                is_villager,
                is_boss: false,
                exp,
                appear_quest_id,
                appear_quest_task_id,
                hide_quest_id,
                hide_quest_task_id,
                hide_at_task_start,
                appear_after_task: false,
                behavior: NpcBehaviorRule::default(),
                loot: None,
                loot_bags: Vec::new(),
                class_loot: Arc::from([]),
                attack: float(14),
                defence: float(15),
                size,
                wide_broadcaster: parts.get(17).is_some_and(|&s| s == "1"),
                // GF DataCenter strips `Stat@walkSpeed`/`runSpeed` (leaving only `NpcShape`
                // animation reference speeds in older catalogs), so resolve authored gameplay
                // speeds from `assets/game/combat/npc/speeds.tsv`.
                walk_speed: tera_assets::npc_speeds(hunting_zone_id, template_id).0,
                run_speed: tera_assets::npc_speeds(hunting_zone_id, template_id).1,
                hit_cylinders: parts
                    .get(20)
                    .filter(|text| !text.is_empty())
                    .map(|text| serde_json::from_str(text))
                    .transpose()?
                    .unwrap_or_default(),
                anger_gauge: parts
                    .get(21)
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(0)
                    .max(0),
                spawn_script_id: parts
                    .get(22)
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0),
                despawn_script_id: parts
                    .get(23)
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0),
                obstacle: parts.get(24).is_some_and(|&s| s == "1"),
                body: parts
                    .get(25)
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0),
                elite: parts.get(26).is_some_and(|&s| s == "1"),
                species: parts.get(27).and_then(|s| s.parse().ok()).unwrap_or(0),
                shows_target: parts.get(28).is_some_and(|&s| s == "1"),
                shows_pick: parts.get(29).is_some_and(|&s| s == "1"),
            },
        );
    }
    Ok(npcs)
}

pub(crate) fn load_spawns_tsv(path: &Path) -> io::Result<HashMap<i32, Vec<NpcSpawn>>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error),
    };
    let mut spawns: HashMap<i32, Vec<NpcSpawn>> = HashMap::new();
    for line in text.lines().skip(1) {
        let parts: Vec<_> = line.split('\t').collect();
        if parts.len() < 6 {
            continue;
        }
        let (Ok(zone_id), Ok(hunting_zone_id), Ok(template_id), Ok(x), Ok(y), Ok(z)) = (
            parts[0].parse::<i32>(),
            parts[1].parse::<u16>(),
            parts[2].parse::<u32>(),
            parts[3].parse::<f32>(),
            parts[4].parse::<f32>(),
            parts[5].parse::<f32>(),
        ) else {
            continue;
        };
        spawns.entry(zone_id).or_default().push(NpcSpawn {
            zone_id,
            npc: QuestNpc {
                hunting_zone_id,
                template_id,
            },
            xyz: [x, y, z],
            heading: 0,
            passive: false,
            patrol_points: Vec::new(),
        });
    }
    Ok(spawns)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AmbientNpcEntry {
    spawn: AmbientNpcSpawn,
    #[serde(default)]
    heading: i16,
    #[serde(default, deserialize_with = "null_to_default")]
    patrol_points: Vec<crate::QuestPosition>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AmbientNpcSpawn {
    continent_id: i32,
    hunting_zone_id: u16,
    template_id: u32,
    x: f32,
    y: f32,
    z: f32,
}

pub(crate) fn load_ambient_npcs(
    path: &Path,
    spawns: &mut HashMap<i32, Vec<NpcSpawn>>,
) -> io::Result<()> {
    let entries = read_json::<Vec<AmbientNpcEntry>>(path)?;
    for entry in entries {
        let zone_id = entry.spawn.continent_id;
        let patrol_points = entry
            .patrol_points
            .into_iter()
            .filter(|point| point.zone_id == zone_id)
            .map(|point| [point.x, point.y, point.z])
            .filter(|point| point.iter().all(|coordinate| coordinate.is_finite()))
            .collect();
        spawns.entry(zone_id).or_default().push(NpcSpawn {
            zone_id,
            npc: QuestNpc {
                hunting_zone_id: entry.spawn.hunting_zone_id,
                template_id: entry.spawn.template_id,
            },
            xyz: [entry.spawn.x, entry.spawn.y, entry.spawn.z],
            heading: entry.heading,
            passive: true,
            patrol_points,
        });
    }
    Ok(())
}
