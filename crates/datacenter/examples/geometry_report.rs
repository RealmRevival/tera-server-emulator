// SPDX-License-Identifier: AGPL-3.0-only
//! Checks places of the world against the extracted geometry: whether NPCs and players stand on
//! a floor and can leave it, whether patrols can walk their legs, and whether a monster finds
//! home after a chase around walls.
//!
//! `cargo run --release -p tera-datacenter --example geometry_report -- CATALOG [EXAMPLES]`

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

use rayon::prelude::*;
use tera_datacenter::{
    RuntimeCatalog,
    terrain::{
        ContinentTerrain,
        collision::ContinentCollision,
        ground::{ARRIVE, CLIMB, Ground},
        paths::PathGraph,
    },
};

/// A walk this long counts as leaving a place.
const LEAVE: f32 = 100.0;
/// Seconds of one simulation step, and steps after which a monster counts as stuck.
const TICK: f32 = 0.2;
const TICKS: usize = 600;
/// How far monsters are led away from home, and to how many places each.
const CHASE: std::ops::Range<f32> = 300.0..1_200.0;
const CHASES: usize = 3;

#[derive(Default)]
struct Report {
    counts: BTreeMap<String, usize>,
    examples: BTreeMap<String, Vec<String>>,
    /// Milliseconds of each search on the path graph and on the grid.
    searches: [Vec<f32>; 2],
}

impl Report {
    fn add(&mut self, group: &str, finding: &str, example: impl FnOnce() -> String) {
        let key = format!("{group}: {finding}");
        *self.counts.entry(key.clone()).or_default() += 1;
        self.examples.entry(key).or_default().push(example());
    }
}

/// How a place stands to the floor there.
fn standing(ground: &Ground<'_>, [x, y, z]: [f32; 3]) -> &'static str {
    if !ground.known(x, y) {
        return "outside the data";
    }
    match ground.floor_below(x, y, z + CLIMB) {
        Some(floor) if z - floor <= ARRIVE => "on the floor",
        Some(floor) if z - floor <= 100.0 => "up to 100 above the floor",
        Some(_) => "over 100 above the floor",
        None if ground.floor_within(x, y, z + 300.0, z).is_some() => "below the floor",
        None => "no floor",
    }
}

/// Whether a walk leads away in any of 16 directions.
fn can_leave(ground: &Ground<'_>, [x, y, z]: [f32; 3]) -> bool {
    (0..16).any(|step| {
        let angle = step as f32 * std::f32::consts::TAU / 16.0;
        let to = [x + LEAVE * angle.cos(), y + LEAVE * angle.sin(), z];
        let end = ground.walk([x, y, z], to, true).end;
        (end[0] - x).hypot(end[1] - y) > LEAVE * 0.6
    })
}

fn place(report: &mut Report, ground: &Ground<'_>, group: &str, xyz: [f32; 3], name: &str) {
    let standing = standing(ground, xyz);
    let example = || format!("{name} at {xyz:.0?}");
    report.add(group, standing, example);
    if standing != "outside the data" && !can_leave(ground, xyz) {
        report.add(group, &format!("cannot leave ({standing})"), example);
    }
}

/// Goes home as the server does, straight and along a path once something stands in the way;
/// whether it arrives.
fn finds_home(
    ground: &Ground<'_>,
    graph: &PathGraph,
    mut at: [f32; 3],
    home: [f32; 3],
    length: f32,
) -> bool {
    let across = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let mut path = Vec::new();
    for _ in 0..TICKS {
        if path.is_empty() && across(at, home) <= length {
            return true;
        }
        let step = |target: [f32; 3]| {
            let remaining = (0..3)
                .map(|i| (target[i] - at[i]).powi(2))
                .sum::<f32>()
                .sqrt();
            let ratio = (length / remaining.max(1.0)).min(1.0);
            let next: [f32; 3] = std::array::from_fn(|i| at[i] + (target[i] - at[i]) * ratio);
            let end = ground.walk(at, next, true).end;
            (across(end, next) <= 1.0).then_some((target, end))
        };
        let mut taken = step(path.first().copied().unwrap_or(home));
        if taken.is_none() {
            path = graph.find(ground, at, home).unwrap_or_default();
            taken = path.first().and_then(|&waypoint| step(waypoint));
        }
        let Some((target, end)) = taken else {
            return false;
        };
        if path.first() == Some(&target) && across(target, end) <= 1.0 {
            path.remove(0);
        }
        at = end;
    }
    false
}

/// Steps straight home; whether it arrives.
fn walks_home(ground: &Ground<'_>, mut at: [f32; 3], home: [f32; 3], step: f32) -> bool {
    for _ in 0..TICKS {
        let remaining = (0..3)
            .map(|i| (home[i] - at[i]).powi(2))
            .sum::<f32>()
            .sqrt();
        if remaining <= step {
            return true;
        }
        let next = std::array::from_fn(|i| at[i] + (home[i] - at[i]) * step / remaining);
        let end = ground.walk(at, next, true).end;
        if end == at {
            return false;
        }
        at = end;
    }
    false
}

/// Leads a monster along the graph to some nodes around its home and lets it go back.
fn chase(
    report: &mut Report,
    ground: &Ground<'_>,
    graph: &PathGraph,
    home: [f32; 3],
    step: f32,
    name: &str,
) {
    let far = |node: &[f32; 3]| CHASE.contains(&(node[0] - home[0]).hypot(node[1] - home[1]));
    let nodes: Vec<_> = graph
        .nodes()
        .iter()
        .map(|node| node.xyz)
        .filter(far)
        .collect();
    // Spread over the nodes, the same in every run.
    let picks = (0..CHASES * 3).filter_map(|i| nodes.get((i * 7_919 + 13) % nodes.len().max(1)));
    let reached = picks.filter(|&&to| graph.find(ground, home, to).is_some());
    for &to in reached.take(CHASES) {
        let example = || format!("{name} from {to:.0?} to {home:.0?}");
        let timed = |search: &dyn Fn() -> bool| {
            let started = std::time::Instant::now();
            std::hint::black_box(search());
            started.elapsed().as_secs_f32() * 1_000.0
        };
        report.searches[0].push(timed(&|| graph.find(ground, to, home).is_some()));
        report.searches[1].push(timed(&|| ground.grid_path(to, home).is_some()));
        if walks_home(ground, to, home, step) {
            report.add("return", "walks straight home", example);
        } else if finds_home(ground, graph, to, home, step) {
            report.add("return", "goes home around a wall", example);
        } else {
            report.add("return", "is put home, without a way", example);
        }
    }
}

/// The rows of a table with a continent and a position in the given columns.
fn table(path: &Path, continent: usize, x: usize) -> io::Result<Vec<(i32, [f32; 3])>> {
    let text = std::fs::read_to_string(path)?;
    let mut rows: Vec<(i32, [f32; 3])> = text
        .lines()
        .skip(1)
        .filter_map(|line| {
            let cells: Vec<_> = line.split('\t').collect();
            let number = |at: usize| cells.get(at)?.parse::<f32>().ok();
            Some((
                number(continent)? as i32,
                [number(x)?, number(x + 1)?, number(x + 2)?],
            ))
        })
        .collect();
    rows.sort_by(|a, b| a.partial_cmp(b).unwrap());
    rows.dedup();
    Ok(rows)
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let directory = PathBuf::from(args.next().unwrap_or_else(|| "data/game_data".into()));
    let examples = args
        .next()
        .and_then(|count| count.parse().ok())
        .unwrap_or(3);
    let mut catalog = RuntimeCatalog::load(&directory)?;
    catalog.load_embedded_world_content()?;

    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut places: BTreeMap<i32, Vec<(&str, [f32; 3])>> = BTreeMap::new();
    for (group, file, continent, x) in [
        ("revive point", "game/area/revive_points.tsv", 6, 7),
        ("scroll", "game/area/scroll_points.tsv", 2, 3),
        ("camp", "game/area/camps.tsv", 1, 2),
        ("fall recall", "game/area/fall_teleport.tsv", 2, 3),
        ("teleport", "world/teleports.tsv", 3, 0),
    ] {
        for (zone, xyz) in table(&assets.join(file), continent, x)? {
            places.entry(zone).or_default().push((group, xyz));
        }
    }
    for village in catalog.villages() {
        places
            .entry(village.continent)
            .or_default()
            .push(("village", village.xyz));
    }
    let mut spawns: BTreeMap<i32, Vec<_>> = BTreeMap::new();
    for (zone, spawn) in catalog.combat.all_spawns() {
        spawns.entry(zone).or_default().push(spawn);
    }
    let zones: std::collections::BTreeSet<i32> =
        spawns.keys().chain(places.keys()).copied().collect();

    let total = Mutex::new(Report::default());
    zones.into_par_iter().for_each(|zone| {
        let started = std::time::Instant::now();
        let file = |part: &str| directory.join(part).join(format!("{zone}.bin"));
        let terrain = ContinentTerrain::read(&file("terrain")).ok();
        let collision = ContinentCollision::read(&file("collision")).ok();
        let loading = started.elapsed();
        if loading.as_millis() > 250 {
            println!("{zone}: terrain and collision load in {loading:.0?}");
        }
        let graph = PathGraph::read(&file("paths")).unwrap_or_default();
        let ground = Ground {
            terrain: terrain.as_ref(),
            collision: collision.as_ref(),
        };
        let mut report = Report::default();
        for &(group, xyz) in places.get(&zone).into_iter().flatten() {
            place(
                &mut report,
                &ground,
                group,
                xyz,
                &format!("{group} on {zone}"),
            );
        }
        for (index, spawn) in spawns.get(&zone).into_iter().flatten().enumerate() {
            let key = (spawn.npc.hunting_zone_id, spawn.npc.template_id);
            let name = format!("{key:?} on {zone}");
            let Some(npc) = catalog.combat.npc(spawn.npc) else {
                continue;
            };
            let group = if npc.is_villager || spawn.passive {
                "villager"
            } else {
                "monster"
            };
            place(&mut report, &ground, group, spawn.xyz, &name);
            let settled = if group == "monster" {
                ground.settle(spawn.xyz)
            } else {
                spawn.xyz
            };
            if group == "monster" && !can_leave(&ground, settled) {
                report.add("settled monster", "cannot leave", || {
                    format!("{name} at {settled:.0?}")
                });
            }
            for leg in spawn.patrol_points.windows(2) {
                let walks = walks_home(&ground, leg[0], leg[1], 20.0);
                let finding = if walks { "leg walks" } else { "leg blocked" };
                report.add("patrol", finding, || {
                    format!("{name}: {:.0?} to {:.0?}", leg[0], leg[1])
                });
            }
            // Every tenth monster is led away.
            if group == "monster" && index % 10 == 0 && !graph.is_empty() {
                let step = (npc.run_speed.max(100) as f32) * TICK;
                chase(&mut report, &ground, &graph, settled, step, &name);
            }
        }
        let mut total = total.lock().unwrap();
        for (key, count) in report.counts {
            *total.counts.entry(key).or_default() += count;
        }
        for (all, found) in total.searches.iter_mut().zip(report.searches) {
            all.extend(found);
        }
        for (key, found) in report.examples {
            total.examples.entry(key).or_default().extend(found);
        }
    });
    let mut total = total.into_inner().unwrap();
    for (name, times) in ["path graph", "grid"].iter().zip(&mut total.searches) {
        times.sort_unstable_by(f32::total_cmp);
        let at = |share: f32| times.get((times.len() as f32 * share) as usize).copied();
        let [half, most, longest] =
            [at(0.5), at(0.99), times.last().copied()].map(Option::unwrap_or_default);
        println!(
            "search on the {name}: median {half:.1} ms, 99% below {most:.0} ms, longest {longest:.0} ms"
        );
    }
    for (key, count) in &total.counts {
        println!("{count:7}  {key}");
        let found = total.examples.get_mut(key).unwrap();
        found.sort();
        let step = (found.len() / examples.max(1)).max(1);
        for example in found.iter().step_by(step).take(examples) {
            println!("           {example}");
        }
    }
    Ok(())
}
