// SPDX-License-Identifier: AGPL-3.0-only
//! Whether the places the walker went to can be reached on foot, over the terrain, walls and
//! path graphs the launcher builds (`TERA_STORY_GEOMETRY` names the catalog that holds them), or
//! through the portals and flights a player finds on the way.

use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
};

use tera_datacenter::{
    RecallTarget, RuntimeCatalog,
    terrain::{WorldTerrain, collision::ContinentCollision, ground::Ground, paths::PathGraph},
};

use super::walker::{Place, Way};

/// How near a player has to get: conversations, work objects and hunts begin farther away.
const BESIDE: f32 = 200.0;
/// Longest fall or jump looked for between two points of the graph.
const LEAP: f32 = 320.0;
/// How high a player jumps (assumed; the client data does not say it).
const JUMP: f32 = 60.0;
const JUMP_WIDTH: f32 = 160.0;
/// How many leaps are tried to reach a part of a map.
const TRIES: u32 = 60;
/// How far from the ends of a way leaps are looked for.
const LEAPS_WITHIN: f32 = 2_500.0;

/// What a way needs beyond walking as monsters do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Means {
    Foot,
    /// Drops deeper than monsters take.
    Fall,
    /// Steps up to [`JUMP`].
    Jump,
}

type Reached = Rc<Vec<bool>>;
/// The means, the parts it begins in, and the ends of the way when leaps count.
type Search = (Means, Vec<u32>, Option<[[i32; 3]; 2]>);

struct Map {
    collision: Option<ContinentCollision>,
    graph: PathGraph,
    cells: HashMap<(i32, i32), Vec<u32>>,
    /// The part of the map each point lies in: within one everything is reached on foot.
    parts: Vec<u32>,
    /// The points reached from others, by the means.
    reached: RefCell<HashMap<Search, Reached>>,
}

struct Portal {
    name: String,
    from: Place,
    to: Place,
    /// Only at some tasks of a quest.
    at_times: bool,
    /// From everywhere on its map: a login after leaving the game in a dungeon.
    anywhere: bool,
}

/// Where a way leads: beside somebody, or to any of these points of the graph.
#[derive(Clone, Copy)]
enum Goal<'a> {
    Beside(Place),
    Within(Place, &'a [u32]),
}

struct World {
    geometry: PathBuf,
    terrain: WorldTerrain,
    /// Read when a way leads there.
    maps: BTreeMap<i32, OnceCell<Option<Map>>>,
    portals: Vec<Portal>,
}

fn cell(xyz: [f32; 3]) -> (i32, i32) {
    (
        (xyz[0] / LEAP).floor() as i32,
        (xyz[1] / LEAP).floor() as i32,
    )
}

/// The cells beside that of a place, and its own.
fn around(xyz: [f32; 3]) -> impl Iterator<Item = (i32, i32)> {
    let (x, y) = cell(xyz);
    (x - 1..=x + 1).flat_map(move |x| (y - 1..=y + 1).map(move |y| (x, y)))
}

fn across(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Where the teleport scroll `item` leads from `here`.
pub(super) fn scroll(catalog: &RuntimeCatalog, item: u32, here: Place) -> Option<Place> {
    match catalog.items.recall(item)?.target {
        RecallTarget::Haven => {
            let point = tera_assets::scroll_point(here.0, here.1)?;
            Some((point.continent, point.xyz))
        }
        RecallTarget::Place { continent, xyz, .. } => Some((continent, xyz)),
        RecallTarget::Chosen => None,
    }
}

fn portals(catalog: &RuntimeCatalog) -> Vec<Portal> {
    let mut portals: Vec<_> = tera_assets::doors()
        .iter()
        .map(|door| Portal {
            name: format!("door {}", door.template_id),
            from: (door.zone, door.xyz),
            to: (door.to_zone, door.to_xyz),
            at_times: door.quest != 0,
            anywhere: false,
        })
        .collect();
    let events = catalog.combat.dungeon_events();
    let mut people: Vec<_> = catalog
        .combat
        .all_spawns()
        .map(|(zone, spawn)| (zone, spawn.npc, spawn.xyz, false))
        .collect();
    // Some come only with the script of their dungeon, or stand where its rows say.
    for zone in (1..10_000).filter(|&zone| events.has_zone(zone)) {
        let placed = events.placed_territories(zone).iter();
        let placed = placed.filter_map(|&id| events.territory(id));
        for territory in placed.chain(events.event_only_territories(zone)) {
            let rows = territory.npcs.iter().filter(|row| row.x != 0.0);
            people.extend(rows.map(|row| (zone, row.npc.key(), [row.x, row.y, row.z], true)));
        }
    }
    for (zone, npc, xyz, scripted) in people {
        let mut to = Vec::new();
        match tera_assets::travel_menu(npc.hunting_zone_id, npc.template_id) {
            Some(tera_assets::TravelMenu::Teleport(list)) => {
                to.extend(tera_assets::teleport_list(list).iter().filter_map(|entry| {
                    let destination = catalog.teleport_destination(entry.destination)?;
                    Some((destination.continent, entry.place?.0))
                }));
            }
            Some(tera_assets::TravelMenu::Pegasus(menu)) => {
                let routes = tera_assets::pegasus_routes().iter();
                to.extend(
                    routes
                        .filter(|route| route.menu == menu)
                        .filter_map(|route| {
                            let stage = catalog.flight_path(route.path)?.stages.last()?;
                            Some((stage.continent, stage.steps.last()?.xyz))
                        }),
                );
            }
            Some(tera_assets::TravelMenu::Camp(menu)) => {
                let camps = tera_assets::camp_menu(menu).iter();
                to.extend(camps.map(|camp| (camp.continent, camp.xyz)));
            }
            None => {}
        }
        let goods = tera_assets::merchant_items(npc.hunting_zone_id, npc.template_id).iter();
        to.extend(goods.filter_map(|goods| scroll(catalog, goods.item_id, (zone, xyz))));
        let at_times = catalog
            .combat
            .npc(npc)
            .is_some_and(|npc| npc.appear_quest_id != 0 || npc.hide_quest_id != 0)
            || scripted;
        portals.extend(to.into_iter().map(|to| Portal {
            name: format!("{}:{}", npc.hunting_zone_id, npc.template_id),
            from: (zone, xyz),
            to,
            at_times,
            anywhere: false,
        }));
    }
    let dungeons = portals
        .iter()
        .map(|portal| portal.to.0)
        .collect::<BTreeSet<_>>();
    portals.extend(dungeons.into_iter().filter_map(|zone| {
        let (to_zone, to, _) = tera_assets::dungeon_place(zone)?.exit?;
        Some(Portal {
            name: "logout".into(),
            from: (zone, [0.0; 3]),
            to: (to_zone, to),
            at_times: true,
            anywhere: true,
        })
    }));
    portals
}

/// Numbers the strongly connected parts of a graph.
fn parts(graph: &PathGraph) -> Vec<u32> {
    let nodes = graph.nodes();
    const NONE: u32 = u32::MAX;
    let mut part = vec![NONE; nodes.len()];
    let (mut order, mut low) = (vec![NONE; nodes.len()], vec![0; nodes.len()]);
    let (mut count, mut stack, mut calls) = (0, Vec::new(), Vec::new());
    for root in 0..nodes.len() {
        if order[root] != NONE {
            continue;
        }
        calls.push((root, 0));
        while let Some((node, link)) = calls.pop() {
            if link == 0 {
                (order[node], low[node]) = (count, count);
                count += 1;
                stack.push(node);
            }
            if let Some(&next) = nodes[node].links.get(link) {
                calls.push((node, link + 1));
                let next = next as usize;
                if next >= nodes.len() {
                } else if order[next] == NONE {
                    calls.push((next, 0));
                } else if part[next] == NONE {
                    low[node] = low[node].min(order[next]);
                }
                continue;
            }
            if low[node] == order[node] {
                while let Some(member) = stack.pop() {
                    part[member] = order[node];
                    if member == node {
                        break;
                    }
                }
            }
            if let Some(&(parent, _)) = calls.last() {
                low[parent] = low[parent].min(low[node]);
            }
        }
    }
    part
}

impl World {
    fn load(geometry: &Path, catalog: &RuntimeCatalog, ways: &[Way]) -> Self {
        let portals = portals(catalog);
        let zones: BTreeSet<i32> = ways
            .iter()
            .flat_map(|way| [way.from.0, way.to.0])
            .chain(
                portals
                    .iter()
                    .flat_map(|portal| [portal.from.0, portal.to.0]),
            )
            .collect();
        Self {
            geometry: geometry.to_owned(),
            maps: zones
                .into_iter()
                .map(|zone| (zone, OnceCell::new()))
                .collect(),
            terrain: WorldTerrain::load(geometry).unwrap(),
            portals,
        }
    }

    fn map(&self, zone: i32) -> Option<&Map> {
        let read = || {
            let file = |part: &str| self.geometry.join(part).join(format!("{zone}.bin"));
            let graph = PathGraph::read(&file("paths")).ok()?;
            let mut cells: HashMap<_, Vec<u32>> = HashMap::new();
            for (index, node) in graph.nodes().iter().enumerate() {
                cells.entry(cell(node.xyz)).or_default().push(index as u32);
            }
            let parts = parts(&graph);
            Some(Map {
                parts,
                collision: ContinentCollision::read(&file("collision")).ok(),
                graph,
                cells,
                reached: RefCell::default(),
            })
        };
        self.maps.get(&zone)?.get_or_init(read).as_ref()
    }

    fn ground(&self, zone: i32) -> Ground<'_> {
        Ground {
            terrain: self.terrain.continent(zone),
            collision: self.map(zone).and_then(|map| map.collision.as_ref()),
        }
    }

    /// How a place lies to the ground: `None` when somebody can stand there.
    fn fault(&self, (zone, xyz): Place) -> Option<String> {
        let ground = self.ground(zone);
        if !ground.known(xyz[0], xyz[1]) {
            return Some("outside of the known ground".into());
        }
        let standing = ground.floor_within(xyz[0], xyz[1], xyz[2] + 15.0, xyz[2] - 50.0);
        let layers = ground.layers(xyz[0], xyz[1]);
        let near = layers
            .iter()
            .min_by(|a, b| (a.0 - xyz[2]).abs().total_cmp(&(b.0 - xyz[2]).abs()));
        match (standing, near) {
            (Some(floor), _) if layers.iter().any(|layer| (layer.0 - floor).abs() < 2.0) => None,
            (Some(_), _) => Some("inside a solid".into()),
            (None, Some(&(floor, _))) if floor > xyz[2] => {
                Some(format!("{:.0} under the floor", floor - xyz[2]))
            }
            (None, Some(&(floor, _))) => Some(format!("{:.0} above the floor", xyz[2] - floor)),
            (None, None) => Some("no floor there".into()),
        }
    }

    /// Whether a player falls or jumps from one point of the graph to another nearby.
    fn leaps(&self, zone: i32, from: [f32; 3], to: [f32; 3], means: Means) -> bool {
        let (up, wide) = (to[2] - from[2], across(from, to));
        if wide > LEAP {
            return false;
        }
        if up < -40.0 && self.ground(zone).walk(from, to, false).reached {
            return true;
        }
        // Down one jumps farther than up.
        let level = (-40.0..=JUMP).contains(&up) && wide <= JUMP_WIDTH;
        if means != Means::Jump || !level && up >= -40.0 {
            return false;
        }
        let top = from[2].max(to[2]) + JUMP;
        let over = |at: [f32; 3]| [at[0], at[1], top];
        let head = [from[0], from[1], from[2] + 20.0];
        let map = self.map(zone).and_then(|map| map.collision.as_ref());
        map.is_none_or(|collision| {
            let feet = [to[0], to[1], to[2] + 20.0];
            collision.cast(over(from), over(to)).is_none()
                && collision.cast(head, over(from)).is_none()
                && collision.cast(over(to), feet).is_none()
        })
    }

    /// The points of the graph a player gets to who may leap near `xyz` and near `goal`.
    fn reach(&self, (zone, xyz): Place, goal: [f32; 3], means: Means) -> Option<Reached> {
        let map = self.map(zone)?;
        let ground = self.ground(zone);
        let starts = map.graph.nearby(&ground, ground.settle(xyz), true);
        let mut from: Vec<u32> = starts
            .iter()
            .map(|&node| map.parts[node as usize])
            .collect();
        from.sort_unstable();
        from.dedup();
        let rough = |at: [f32; 3]| at.map(|value| (value / 100.0) as i32);
        let leaping = (means > Means::Foot).then(|| [rough(xyz), rough(goal)]);
        let key = (means, from, leaping);
        if let Some(known) = map.reached.borrow().get(&key) {
            return Some(known.clone());
        }
        let nodes = map.graph.nodes();
        let mut reached = vec![false; nodes.len()];
        let mut open: VecDeque<u32> = starts.into();
        for &start in &open {
            reached[start as usize] = true;
        }
        // Leaps count only to where no walk leads. A part that some tries do not reach is let be.
        let mut edges = VecDeque::new();
        let mut tries: HashMap<u32, u32> = HashMap::new();
        loop {
            let mut found = Vec::new();
            if let Some(node) = open.pop_front() {
                edges.push_back(node);
                found.extend(nodes[node as usize].links.iter().copied());
            } else if let Some(node) = edges.pop_front().filter(|_| means > Means::Foot) {
                let from = nodes[node as usize].xyz;
                if across(from, xyz).min(across(from, goal)) > LEAPS_WITHIN {
                    continue;
                }
                let near = around(from).filter_map(|key| map.cells.get(&key)).flatten();
                for &to in near.filter(|&&to| !reached[to as usize]) {
                    let to_xyz = nodes[to as usize].xyz;
                    let up = to_xyz[2] - from[2];
                    if up > JUMP || (-40.0..=JUMP).contains(&up) && means != Means::Jump {
                        continue;
                    }
                    let tried = tries.entry(map.parts[to as usize]).or_default();
                    *tried += 1;
                    if *tried <= TRIES && self.leaps(zone, from, to_xyz, means) {
                        found.push(to);
                    }
                }
            } else {
                break;
            }
            for link in found {
                if let Some(seen) = reached.get_mut(link as usize)
                    && !std::mem::replace(seen, true)
                {
                    open.push_back(link);
                }
            }
        }
        let reached = Rc::new(reached);
        map.reached.borrow_mut().insert(key, reached.clone());
        Some(reached)
    }

    /// The place at `goal` a player gets to from `from`.
    fn arrive(&self, from: Place, goal: Goal, means: Means) -> Option<Place> {
        let (Goal::Beside(to) | Goal::Within(to, _)) = goal;
        if from.0 != to.0 {
            return None;
        }
        // Nothing is known about some maps.
        let Some(map) = self.map(from.0) else {
            return Some(to);
        };
        let close = |at: [f32; 3]| across(at, to.1) <= BESIDE && (at[2] - to.1[2]).abs() <= BESIDE;
        if matches!(goal, Goal::Beside(_)) && close(from.1) {
            return Some(to);
        }
        let reached = self.reach(from, to.1, means)?;
        let at = |node: u32| map.graph.nodes()[node as usize].xyz;
        match goal {
            Goal::Beside(_) => {
                let mut near = around(to.1).filter_map(|key| map.cells.get(&key)).flatten();
                near.any(|&node| reached[node as usize] && close(at(node)))
                    .then_some(to)
            }
            Goal::Within(_, nodes) => {
                let node = nodes.iter().find(|&&node| reached[node as usize]);
                node.map(|&node| (to.0, at(node)))
            }
        }
    }

    /// How a player gets there: what it needs and the portals on the way. `None` without a way.
    fn way(
        &self,
        from: Place,
        goal: Goal,
        scrolls: &[(u32, Place)],
    ) -> Option<(Means, Vec<String>, Place)> {
        // What costs nothing comes first, then what the player carries, then the way of the lost.
        for (means, at_times, carried, lost) in [
            (Means::Foot, false, false, false),
            (Means::Fall, false, false, false),
            (Means::Jump, false, false, false),
            (Means::Foot, true, false, false),
            (Means::Jump, true, false, false),
            (Means::Foot, true, true, false),
            (Means::Jump, true, true, false),
            (Means::Foot, true, true, true),
            (Means::Jump, true, true, true),
        ] {
            if let Some(there) = self.arrive(from, goal, means) {
                return Some((means, Vec::new(), there));
            }
            let mut open: VecDeque<(Place, Vec<String>)> = VecDeque::from([(from, Vec::new())]);
            let mut used = HashSet::new();
            while let Some((at, through)) = open.pop_front() {
                if through.len() > 4 {
                    break;
                }
                for &(item, there) in scrolls.iter().filter(|_| carried && through.is_empty()) {
                    let through = vec![format!("scroll {item}")];
                    if let Some(there) = self.arrive(there, goal, means) {
                        return Some((means, through, there));
                    }
                    open.push_back((there, through));
                }
                // "Unstuck" of the system menu leads to a town from everywhere.
                let town = tera_assets::revive_point(at.0, at.1).filter(|_| lost);
                if let Some(town) = town.filter(|_| through.is_empty()) {
                    let there = (town.continent, town.xyz);
                    let through = vec!["Unstuck".to_owned()];
                    if let Some(there) = self.arrive(there, goal, means) {
                        return Some((means, through, there));
                    }
                    open.push_back((there, through));
                }
                for (index, portal) in self.portals.iter().enumerate() {
                    if portal.at_times && !at_times
                        || portal.anywhere && !lost
                        || portal.from.0 != at.0
                        || used.contains(&index)
                        || !portal.anywhere && {
                            let means = if through.is_empty() {
                                means
                            } else {
                                Means::Foot
                            };
                            self.arrive(at, Goal::Beside(portal.from), means).is_none()
                        }
                    {
                        continue;
                    }
                    used.insert(index);
                    let mut through = through.clone();
                    through.push(portal.name.clone());
                    if let Some(there) = self.arrive(portal.to, goal, means) {
                        return Some((means, through, there));
                    }
                    open.push_back((portal.to, through));
                }
            }
        }
        None
    }

    /// Where the ways from `from` end nearest to those that lead to `to`, on one map: the sizes
    /// of both sides and the gap between them.
    fn gap(&self, from: Place, to: Place) -> String {
        let Some(map) = self.map(from.0).filter(|_| from.0 == to.0) else {
            return String::new();
        };
        let Some(reached) = self.reach(from, to.1, Means::Jump) else {
            return String::new();
        };
        let nodes = map.graph.nodes();
        // The parts beside the goal; the largest is the one to get into.
        let mut sizes: HashMap<u32, usize> = HashMap::new();
        for &part in &map.parts {
            *sizes.entry(part).or_default() += 1;
        }
        let near = around(to.1).filter_map(|key| map.cells.get(&key)).flatten();
        let near = near.filter(|&&node| {
            let at = nodes[node as usize].xyz;
            across(at, to.1) <= BESIDE && (at[2] - to.1[2]).abs() <= BESIDE
        });
        let count = reached.iter().filter(|&&reached| reached).count();
        let Some(goal) = near
            .map(|&node| map.parts[node as usize])
            .max_by_key(|part| sizes[part])
        else {
            return format!("{count} points reached, none beside the goal");
        };
        let inside: Vec<usize> = (0..nodes.len())
            .filter(|&at| map.parts[at] == goal)
            .collect();
        let outside: Vec<usize> = (0..nodes.len()).filter(|&at| reached[at]).collect();
        let (few, many) = if inside.len() < outside.len() {
            (&inside, &outside)
        } else {
            (&outside, &inside)
        };
        let distance = |a: usize, b: usize| {
            let (a, b) = (nodes[a].xyz, nodes[b].xyz);
            across(a, b).hypot(a[2] - b[2])
        };
        let mut best: Option<(f32, usize, usize)> = None;
        for &a in few.iter().step_by(few.len().div_ceil(20)) {
            for &b in many {
                if best.is_none_or(|(least, ..)| distance(a, b) < least) {
                    best = Some((distance(a, b), a, b));
                }
            }
        }
        // Then exactly, around there.
        if let Some((_, _, b)) = best {
            for &a in few {
                if distance(a, b) < 3_000.0 {
                    for &b in around(nodes[a].xyz)
                        .filter_map(|key| map.cells.get(&key))
                        .flatten()
                    {
                        let b = b as usize;
                        let other = if inside.len() < outside.len() {
                            reached[b]
                        } else {
                            map.parts[b] == goal
                        };
                        if other && best.is_none_or(|(least, ..)| distance(a, b) < least) {
                            best = Some((distance(a, b), a, b));
                        }
                    }
                }
            }
        }
        let (least, a, b) = best.unwrap_or((f32::INFINITY, 0, 0));
        format!(
            "{count} points reached, {} beside the goal, {least:.0} apart at {:.0?} and {:.0?}",
            inside.len(),
            nodes[a].xyz,
            nodes[b].xyz
        )
    }
}

/// The stretches of `ways` within the map `zone` that nobody gets along on foot, by drops and
/// jumps, and places nobody can stand on. Portals do not count: the walker takes them itself.
pub(super) fn barred(
    geometry: &Path,
    catalog: &RuntimeCatalog,
    ways: &[Way],
    zone: i32,
) -> Vec<String> {
    let ways: Vec<Way> = ways
        .iter()
        .filter(|way| way.to.0 == zone)
        .cloned()
        .collect();
    let world = World::load(geometry, catalog, &ways);
    assert!(world.map(zone).is_some(), "no paths of map {zone}");
    let mut barred = Vec::new();
    for way in ways {
        if let Some(fault) = world.fault(way.to) {
            barred.push(format!("{} {:?}: {fault}", way.what, way.to.1));
        }
        let means = [Means::Foot, Means::Fall, Means::Jump];
        let goal = |means| world.arrive(way.from, Goal::Beside(way.to), means);
        if way.from.0 == zone && !means.into_iter().any(|means| goal(means).is_some()) {
            let gap = world.gap(way.from, way.to);
            let (from, to) = (way.from.1, way.to.1);
            barred.push(format!("{} {from:?} -> {to:?}: {gap}", way.what));
        }
    }
    barred
}

/// Whether one gets from `from` to `to` on the map `zone` by walking and dropping, without jumps.
pub(super) fn walks(
    geometry: &Path,
    catalog: &RuntimeCatalog,
    zone: i32,
    [from, to]: [[f32; 3]; 2],
) -> bool {
    let way = Way {
        at: (0, 0),
        what: String::new(),
        from: (zone, from),
        to: (zone, to),
        area: None,
        scrolls: Vec::new(),
    };
    let world = World::load(geometry, catalog, std::slice::from_ref(&way));
    assert!(world.map(zone).is_some(), "no paths of map {zone}");
    let goal = |means| world.arrive(way.from, Goal::Beside(way.to), means);
    goal(Means::Foot).or_else(|| goal(Means::Fall)).is_some()
}

/// The report on `ways`: targets nobody reaches, those that need more than walking, and places
/// in walls or under the floor.
pub(super) fn judge(geometry: &Path, catalog: &RuntimeCatalog, ways: &[Way]) -> String {
    let world = World::load(geometry, catalog, ways);
    let (mut none, mut hard, mut faults) = (Vec::new(), Vec::new(), Vec::new());
    let (mut unknown, mut faulty) = (BTreeSet::new(), HashSet::new());
    let mut foot = 0;
    let mut judged = HashSet::new();
    let mut spent: HashMap<u32, u32> = HashMap::new();
    // Where it really arrived when the walker stood in the middle of an area.
    let mut arrived: Option<(Place, Place)> = None;
    for way in ways {
        let from = match arrived {
            Some((said, there)) if said == way.from => there,
            _ => way.from,
        };
        let rough = |place: Place| (place.0, place.1.map(|value| value as i32));
        let name = |place: Place| {
            let [x, y, z] = place.1;
            format!("{} ({x:.0}, {y:.0}, {z:.0})", place.0)
        };
        let task = format!("{}/{} {}", way.at.0, way.at.1, way.what);
        let line = format!("{task}: {} -> {}", name(from), name(way.to));
        let Some(map) = world.map(way.to.0) else {
            unknown.insert(way.to.0);
            continue;
        };
        let within: Option<Vec<u32>> = way.area.as_ref().map(|area| {
            let nodes = map.graph.nodes().iter().enumerate();
            nodes
                .filter(|(_, node)| area.contains((way.to.0, node.xyz)))
                .map(|(index, _)| index as u32)
                .collect()
        });
        let goal = match &within {
            Some(nodes) => Goal::Within(way.to, nodes),
            None => Goal::Beside(way.to),
        };
        let fault = match &within {
            Some(nodes) => nodes
                .is_empty()
                .then(|| "an area without ground".to_owned()),
            None => world.fault(way.to),
        };
        if let Some(fault) = fault
            && faulty.insert(rough(way.to))
        {
            faults.push(format!("{task}: {} {fault}", name(way.to)));
        }
        let scrolls: Vec<(u32, Place)> = way
            .scrolls
            .iter()
            .filter(|(item, amount, _)| amount > spent.get(item).unwrap_or(&0))
            .map(|&(item, _, there)| (item, there))
            .collect();
        let found = world.way(from, goal, &scrolls);
        if let Some((_, through, _)) = &found
            && let Some(used) = through.iter().find_map(|name| name.strip_prefix("scroll "))
        {
            *spent.entry(used.parse().unwrap()).or_default() += 1;
        }
        if let Some((.., there)) = &found {
            arrived = Some((way.to, *there));
        }
        if !judged.insert((rough(from), rough(way.to))) {
            continue;
        }
        match found {
            None => {
                let mut gaps = vec![line];
                if from.0 == way.to.0 {
                    gaps.push(world.gap(from, way.to));
                }
                for portal in &world.portals {
                    if portal.from.0 == from.0 && !portal.anywhere && from.0 != way.to.0 {
                        let gap = world.gap(from, portal.from);
                        gaps.push(format!("to {}: {gap}", portal.name));
                    }
                    if portal.to.0 == way.to.0 && portal.from.0 != way.to.0 {
                        let gap = world.gap(portal.to, way.to);
                        gaps.push(format!("from {}: {gap}", portal.name));
                    }
                }
                gaps.dedup();
                gaps.truncate(12);
                none.push(gaps.join("\n    "));
            }
            Some((Means::Foot, through, _)) if through.is_empty() => foot += 1,
            Some((means, through, _)) => {
                hard.push(format!("{means:?} {line} by [{}]", through.join(", ")));
            }
        }
    }
    let unknown: Vec<_> = unknown.iter().map(i32::to_string).collect();
    let flights = world.portals.iter().filter(|portal| {
        let mut name = portal
            .name
            .split(':')
            .filter_map(|part| part.parse::<u32>().ok());
        matches!(
            (name.next(), name.next()),
            (Some(zone), Some(npc)) if matches!(
                tera_assets::travel_menu(zone as u16, npc),
                Some(tera_assets::TravelMenu::Pegasus(_))
            )
        )
    });
    let flights: BTreeSet<String> = flights
        .map(|portal| format!("{} at {} {:.0?}", portal.name, portal.from.0, portal.from.1))
        .collect();
    [
        super::report("flight masters", flights),
        super::report("no way", none),
        super::report("faulty places", faults),
        super::report("ways with portals, falls or jumps", hard),
        super::report("maps without geometry", unknown),
        format!("{foot} ways on foot\n"),
    ]
    .concat()
}
