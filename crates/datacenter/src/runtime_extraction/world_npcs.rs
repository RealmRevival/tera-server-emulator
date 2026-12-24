// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{Document, Element, QuestPosition, Value, combat::HitCylinder};

use super::{Attributes, fields, first_child, read_position, rows, sheets};

type NpcKey = (i32, i32);

struct Template {
    shape_id: i32,
    level: i32,
    max_hp: i64,
    scale: f32,
    villager: bool,
    name: String,
    appear_quest: i32,
    appear_task: i32,
    hide_quest: i32,
    hide_task: i32,
    exp: i32,
    attack: f32,
    defence: f32,
    size: u8,
    wide_broadcaster: bool,
    walk_speed: f64,
    run_speed: f64,
    hit_cylinders: Vec<HitCylinder>,
    /// `Anger@gaugeSize`: anger that starts anger mode; below 1 the NPC never enrages.
    anger_gauge: i64,
    spawn_script_id: u32,
    despawn_script_id: u32,
    /// An object NPC that displacements cannot pass (`isObjectNpc` with `cannotPassThrough`,
    /// which defaults to true).
    obstacle: bool,
    /// `basicActionId`: whose reactions it plays.
    body: u32,
    elite: bool,
    species: i32,
    shows_target: bool,
    shows_pick: bool,
}

impl Template {
    fn is_critter(&self) -> bool {
        self.shape_id > 0
            && (matches!(self.name.as_str(), "염소" | "토끼" | "사슴")
                || !self.villager && self.level == 1 && self.name.contains("환경몬스터"))
    }

    fn is_ambient_villager(&self) -> bool {
        self.shape_id > 0
            && self.villager
            && self.appear_quest == 0
            && self.hide_quest == 0
            && !self.is_critter()
            && !["마커", "투명", "더미", "트리거"]
                .iter()
                .any(|token| self.name.contains(token))
            && !self.name.to_ascii_lowercase().contains("marker")
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Placement {
    continent_id: i32,
    hunting_zone_id: i32,
    template_id: i32,
    x: f32,
    y: f32,
    z: f32,
}

impl Placement {
    fn new(continent_id: i32, (hunting_zone_id, template_id): NpcKey, [x, y, z]: [f32; 3]) -> Self {
        Self {
            continent_id,
            hunting_zone_id,
            template_id,
            x,
            y,
            z,
        }
    }

    fn key(self) -> NpcKey {
        (self.hunting_zone_id, self.template_id)
    }

    fn position(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct AmbientPlacement {
    spawn: Placement,
    heading: i16,
    patrol_points: Vec<QuestPosition>,
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Counts {
    pub(crate) npc_templates: usize,
    pub(crate) npc_spawns: usize,
    pub(crate) ambient_npc_spawns: usize,
    pub(crate) npc_spawns_without_template: usize,
}

pub(crate) struct WorldNpcs {
    templates: BTreeMap<NpcKey, Template>,
    regular: BTreeMap<i32, Vec<Placement>>,
    ambient: BTreeMap<i32, Vec<AmbientPlacement>>,
}

impl WorldNpcs {
    pub(super) fn template_name(&self, zone: i32, template: i32) -> &str {
        self.templates
            .get(&(zone, template))
            .map_or("", |row| row.name.as_str())
    }

    /// Every template: its key, name, level and whether it is a villager.
    pub(super) fn templates(&self) -> impl Iterator<Item = (NpcKey, &str, i32, bool)> {
        self.templates
            .iter()
            .map(|(&key, row)| (key, row.name.as_str(), row.level, row.villager))
    }

    pub(crate) fn read(doc: &Document) -> io::Result<Self> {
        let templates = read_templates(doc)?;
        let regular = read_spawns(doc)?;
        let ambient = read_ambient(doc, &templates, &regular)?;
        Ok(Self {
            templates,
            regular,
            ambient,
        })
    }

    pub(crate) fn write(&self, directory: &Path) -> io::Result<Counts> {
        let mut npcs = BufWriter::new(File::create_new(directory.join("npcs.tsv"))?);
        writeln!(npcs, "{}", crate::combat::NPC_TABLE_HEADER)?;
        for (&(zone, template_id), npc) in &self.templates {
            let name = npc.name.replace(['\t', '\r', '\n'], " ");
            writeln!(
                npcs,
                "{zone}\t{template_id}\t{}\t{}\t{}\t{:.3}\t{}\t{name}\t{}\t{}\t{}\t{}\t{}\t0\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                npc.shape_id,
                npc.level,
                npc.max_hp,
                npc.scale,
                u8::from(npc.villager),
                npc.appear_quest,
                npc.appear_task,
                npc.hide_quest,
                npc.hide_task,
                npc.exp,
                npc.attack,
                npc.defence,
                npc.size,
                u8::from(npc.wide_broadcaster),
                npc.walk_speed,
                npc.run_speed,
                serde_json::to_string(&npc.hit_cylinders)?,
                npc.anger_gauge,
                npc.spawn_script_id,
                npc.despawn_script_id,
                u8::from(npc.obstacle),
                npc.body,
                u8::from(npc.elite),
                npc.species,
                u8::from(npc.shows_target),
                u8::from(npc.shows_pick),
            )?;
        }
        npcs.flush()?;

        let mut spawns = BufWriter::new(File::create_new(directory.join("spawns.tsv"))?);
        writeln!(
            spawns,
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz"
        )?;
        let mut counts = Counts {
            npc_templates: self.templates.len(),
            ..Counts::default()
        };
        for spawn in self.regular.values().flatten() {
            let Placement {
                continent_id,
                hunting_zone_id,
                template_id,
                x,
                y,
                z,
            } = spawn;
            writeln!(
                spawns,
                "{continent_id}\t{hunting_zone_id}\t{template_id}\t{x:.1}\t{y:.1}\t{z:.1}",
            )?;
            counts.npc_spawns += 1;
            counts.npc_spawns_without_template +=
                usize::from(!self.templates.contains_key(&spawn.key()));
        }
        spawns.flush()?;

        let ambient: Vec<_> = self.ambient.values().flatten().collect();
        crate::export::write_json(&directory.join("ambient_npcs.json"), &ambient)?;
        counts.ambient_npc_spawns = ambient.len();
        Ok(counts)
    }
}

fn read_hit_cylinders(doc: &Document) -> io::Result<HashMap<i32, Vec<HitCylinder>>> {
    let mut bodies = HashMap::new();
    for sheet in sheets(doc, "BasicActionData")? {
        for action in doc.children(sheet)? {
            if doc.name(action)? != "BasicActions" {
                continue;
            }
            let id = fields(doc, Some(action))?.integer("id", 0);
            let idle = first_child(doc, Some(action), "Wait")?;
            let Some(hit) = first_child(doc, idle, "HitCylinder")? else {
                continue;
            };
            let mut cylinders = Vec::new();
            for cylinder in doc.children(hit)? {
                let f = fields(doc, Some(cylinder))?;
                let radius = f.float("radius", 0.0);
                let height = f.float("height", 0.0);
                if radius > 0.0 && height > 0.0 {
                    cylinders.push(HitCylinder {
                        radius,
                        height,
                        angle: f.float("locAngle", 0.0),
                        distance: f.float("locDistance", 0.0),
                        z: f.float("locZ", 0.0),
                    });
                }
            }
            if !cylinders.is_empty() {
                bodies.entry(id).or_insert(cylinders);
            }
        }
    }
    Ok(bodies)
}

/// `Stat@maxHp`: 81 billion for the strongest boss, ten trillion for some barriers. Weak critters author fractions (0.83),
/// which round up to a single hit point.
fn max_hp(stat: &Attributes) -> i64 {
    stat.decimal("maxHp")
        .map_or(1000, |hp| hp.ceil().max(1.0) as i64)
}

fn read_templates(doc: &Document) -> io::Result<BTreeMap<NpcKey, Template>> {
    let hit_cylinders = read_hit_cylinders(doc)?;
    let mut names = HashMap::new();
    for sheet_name in ["StrSheet_Creature", "StrSheet_Npc"] {
        for sheet in sheets(doc, sheet_name)? {
            for zone in doc.children(sheet)? {
                let zone_id = fields(doc, Some(zone))?.integer("id", 0);
                if zone_id == 0 {
                    continue;
                }
                for entry in doc.children(zone)? {
                    let entry = fields(doc, Some(entry))?;
                    let template = entry.integer("templateId", 0);
                    let name = entry.text("name");
                    if template != 0 && !name.is_empty() {
                        names
                            .entry((zone_id, template))
                            .or_insert_with(|| name.to_owned());
                    }
                }
            }
        }
    }
    let mut templates = BTreeMap::new();
    for sheet in sheets(doc, "NpcData")? {
        let zone = fields(doc, Some(sheet))?.integer("huntingZoneId", 0);
        if zone == 0 {
            continue;
        }
        for row in doc.children(sheet)? {
            let attrs = fields(doc, Some(row))?;
            let id = attrs.integer("id", 0);
            if id == 0 {
                continue;
            }
            let key = (zone, id);
            let stat = fields(doc, first_child(doc, Some(row), "Stat")?)?;
            let anger = fields(doc, first_child(doc, Some(row), "Anger")?)?;
            let shape_id = attrs.integer("shapeId", 0);
            let scale = attrs.float("scale", 1.0);
            let (walk, run) = tera_assets::npc_speeds(zone as u16, id as u32);
            let name = names
                .get(&key)
                .cloned()
                .unwrap_or_else(|| attrs.text("name").to_owned());
            templates.insert(
                key,
                Template {
                    shape_id,
                    hit_cylinders: hit_cylinders
                        .get(&attrs.integer("basicActionId", 0))
                        .filter(|_| scale.is_finite() && scale > 0.0)
                        .into_iter()
                        .flatten()
                        .map(|c| HitCylinder {
                            radius: c.radius * scale,
                            distance: c.distance * scale,
                            z: c.z * scale,
                            height: c.height * scale,
                            ..*c
                        })
                        .collect(),
                    scale,
                    body: attrs.number("basicActionId"),
                    villager: matches!(attrs.value("villager"), Some(Value::Bool(true))),
                    elite: matches!(attrs.value("elite"), Some(Value::Bool(true))),
                    species: attrs.integer("speciesId", 0),
                    shows_target: matches!(attrs.value("showAggroTarget"), Some(Value::Bool(true))),
                    shows_pick: matches!(
                        attrs.value("showShorttermTarget"),
                        Some(Value::Bool(true))
                    ),
                    level: stat.integer("level", 1).max(1),
                    max_hp: max_hp(&stat),
                    exp: stat.decimal("exp").unwrap_or_default().max(0.0) as i32,
                    attack: stat
                        .decimal("atk")
                        .unwrap_or_default()
                        .clamp(0.0, f64::from(f32::MAX)) as f32,
                    defence: stat
                        .decimal("def")
                        .unwrap_or_default()
                        .clamp(0.0, f64::from(f32::MAX)) as f32,
                    walk_speed: stat
                        .decimal("walkSpeed")
                        .unwrap_or(f64::from(walk))
                        .max(0.0),
                    run_speed: stat.decimal("runSpeed").unwrap_or(f64::from(run)).max(0.0),
                    size: crate::combat::NpcSize::parse(attrs.text("size")).code(),
                    wide_broadcaster: matches!(
                        attrs.value("isWideBroadcaster"),
                        Some(Value::Bool(true))
                    ),
                    name,
                    appear_quest: attrs.integer("appearQuestId", 0),
                    appear_task: attrs.integer("appearQuestTaskId", 0),
                    hide_quest: attrs.integer("hideQuestId", 0),
                    hide_task: attrs.integer("hideQuestTaskId", 0),
                    anger_gauge: anger
                        .decimal("gaugeSize")
                        .map_or(0, |gauge| gauge.clamp(0.0, i64::MAX as f64) as i64),
                    spawn_script_id: attrs.integer("spawnScriptId", 0).max(0) as u32,
                    despawn_script_id: attrs.integer("despawnScriptId", 0).max(0) as u32,
                    obstacle: matches!(attrs.value("isObjectNpc"), Some(Value::Bool(true)))
                        && !matches!(attrs.value("cannotPassThrough"), Some(Value::Bool(false))),
                },
            );
        }
    }
    Ok(templates)
}

/// Where the client's map shows its NPCs. The list kept by hand (`StrSheet_NpcLocManual`) adds
/// whoever the other one lacks; for the ten people in both, it only says again where they stand.
fn read_spawns(doc: &Document) -> io::Result<BTreeMap<i32, Vec<Placement>>> {
    let mut spawns = BTreeMap::<_, Vec<_>>::new();
    let mut listed = HashSet::new();
    for sheet in ["StrSheet_NpcLoc", "StrSheet_NpcLocManual"] {
        let mut found = HashSet::new();
        rows(doc, sheet, |entry| {
            let zone = entry.integer("huntingZoneId", 0);
            let template = entry.integer("templateId", 0);
            if zone == 0 || template == 0 {
                return;
            }
            for token in entry.text("string").split('|') {
                let Some((continent, coordinates)) = token.split_once('#') else {
                    continue;
                };
                let Ok(continent) = continent.trim().parse::<i32>() else {
                    continue;
                };
                if listed.contains(&(continent, zone, template)) {
                    continue;
                }
                if let Some(position) = read_position(&mut coordinates.split(',')) {
                    found.insert((continent, zone, template));
                    spawns.entry(continent).or_default().push(Placement::new(
                        continent,
                        (zone, template),
                        position,
                    ));
                }
            }
        })?;
        listed.extend(found);
    }
    Ok(spawns)
}

fn distance_squared(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [x, y, z] = std::array::from_fn(|i| a[i] - b[i]);
    x * x + y * y + z * z
}

fn patrol_point(zone_id: i32, center: [f32; 3], corner: [f32; 3]) -> QuestPosition {
    // Match the fused interpolation used by the .NET baseline.
    let [x, y, z] = std::array::from_fn(|i| center[i].mul_add(1.0 - 0.6, corner[i] * 0.6));
    QuestPosition { zone_id, x, y, z }
}

fn read_ambient(
    doc: &Document,
    templates: &BTreeMap<NpcKey, Template>,
    regular: &BTreeMap<i32, Vec<Placement>>,
) -> io::Result<BTreeMap<i32, Vec<AmbientPlacement>>> {
    let mut anchors = HashMap::<_, Vec<_>>::new();
    let mut placed = HashSet::new();
    for &spawn in regular.values().flatten() {
        placed.insert(spawn.key());
        anchors
            .entry(spawn.hunting_zone_id)
            .or_default()
            .push(spawn);
    }
    let mut ambient = BTreeMap::<_, Vec<_>>::new();
    for sheet in sheets(doc, "TerritoryData")? {
        let zone = fields(doc, Some(sheet))?.integer("huntingZoneId", 0);
        let Some(anchors) = anchors.get(&zone) else {
            continue;
        };
        for group in doc.children(sheet)? {
            for list in doc.children(group)? {
                for territory in doc.children(list)? {
                    if doc.name(territory)? != "Territory" {
                        continue;
                    }
                    for placement in
                        ambient_placements(doc, territory, zone, anchors, templates, &placed)?
                    {
                        ambient
                            .entry(placement.spawn.continent_id)
                            .or_default()
                            .push(placement);
                    }
                }
            }
        }
    }
    Ok(ambient)
}

fn ambient_placements(
    doc: &Document,
    territory: Element<'_>,
    zone: i32,
    anchors: &[Placement],
    templates: &BTreeMap<NpcKey, Template>,
    placed: &HashSet<NpcKey>,
) -> io::Result<Vec<AmbientPlacement>> {
    if fields(doc, Some(territory))?.integer("absoluteFenceZ", 0) != 0 {
        return Ok(Vec::new());
    }
    let mut fence = Vec::new();
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for child in doc.children(territory)? {
        match doc.name(child)?.as_str() {
            "Npc" => {
                let attrs = fields(doc, Some(child))?;
                let id = attrs.integer("npcTemplateId", 0);
                let key = (zone, id);
                if matches!(attrs.value("conditionalSpawn"), Some(Value::Bool(true))) {
                    continue;
                }
                if let Some(template) = templates.get(&key) {
                    let critter = template.is_critter();
                    if (critter || template.is_ambient_villager() && !placed.contains(&key))
                        && seen.insert(id)
                    {
                        candidates.push((id, attrs.integer("dir", 0), critter));
                    }
                }
            }
            "Fence" => {
                let attrs = fields(doc, Some(child))?;
                let mut parts = attrs.text("pos").split(',');
                match read_position(&mut parts) {
                    Some(point) if parts.next().is_none() => fence.push(point),
                    _ => return Ok(Vec::new()),
                }
            }
            _ => {}
        }
    }
    let [a, b, c] = fence.as_slice() else {
        return Ok(Vec::new());
    };
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let center = std::array::from_fn(|i| (a[i] + b[i] + c[i]) / 3.0);
    if fence
        .iter()
        .any(|&point| distance_squared(center, point) > 250.0_f32.powi(2))
    {
        return Ok(Vec::new());
    }
    // The nearest standard placement identifies the continent of the territory.
    let Some(anchor) = anchors
        .iter()
        .filter_map(|anchor| {
            let distance = distance_squared(center, anchor.position());
            (distance <= 5000.0_f32.powi(2)).then_some((anchor, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(anchor, _)| anchor)
    else {
        return Ok(Vec::new());
    };
    let continent = anchor.continent_id;
    let patrol: Vec<_> = fence
        .iter()
        .map(|&corner| patrol_point(continent, center, corner))
        .collect();
    Ok(candidates
        .into_iter()
        .map(|(id, degrees, critter)| AmbientPlacement {
            spawn: Placement::new(continent, (zone, id), center),
            heading: (i64::from(degrees) * 65536 / 360) as i16,
            patrol_points: if critter { patrol.clone() } else { Vec::new() },
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_kept_by_hand_only_adds_whom_the_other_one_lacks() {
        use super::super::vanguard::tests::{Row, document};
        let entry = |template, at: &str| {
            let place = vec![
                ("huntingZoneId", Value::Integer(63)),
                ("templateId", Value::Integer(template)),
                ("string", Value::Text(at.to_owned())),
            ];
            Row("String", place, vec![])
        };
        let doc = document(Row(
            "Root",
            vec![],
            vec![
                Row(
                    "StrSheet_NpcLoc",
                    vec![],
                    vec![
                        entry(1107, "7005#1151,3611,1779"),
                        entry(2, "7005#1,1,1|7005#9,9,9"),
                    ],
                ),
                Row(
                    "StrSheet_NpcLocManual",
                    vec![],
                    vec![entry(1107, "7005#917,3878,1777"), entry(1108, "7005#5,5,5")],
                ),
            ],
        ));
        let spawns = read_spawns(&doc).unwrap();
        let places: Vec<_> = spawns[&7005]
            .iter()
            .map(|spawn| (spawn.template_id, spawn.x))
            .collect();
        assert_eq!(places, [(1107, 1151.0), (2, 1.0), (2, 9.0), (1108, 5.0)]);
    }

    #[test]
    fn hp_above_32_bits_keeps_its_value() {
        let hp = |value| max_hp(&Attributes(vec![("maxHp".to_owned(), value)]));
        assert_eq!(hp(Value::Float(1e13)), 9_999_999_827_968);
        assert_eq!(hp(Value::Text("7234567890.5".to_owned())), 7_234_567_891);
        assert_eq!(hp(Value::Integer(2_147_483_647)), 2_147_483_647);
        assert_eq!(hp(Value::Float(0.83)), 1);
        assert_eq!(max_hp(&Attributes(Vec::new())), 1000);
    }

    #[test]
    fn patrol_interpolation_rounds_once_when_combining_the_terms() {
        let point = patrol_point(4, [124.3, 0.0, 0.0], [109.7, 0.0, 0.0]);
        assert_eq!(point.zone_id, 4);
        assert_eq!(point.x.to_bits(), 0x42e7_147b);
    }
}
