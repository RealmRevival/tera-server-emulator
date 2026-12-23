// SPDX-License-Identifier: AGPL-3.0-only
//! Plays the main story of the real catalog from its first quest to its last, for one class. The
//! walker answers the server's own frames with the client's requests: it goes to the places the
//! catalog names, talks, kills, gathers, works and uses items. Where that leads nowhere it notes
//! the block and moves the quest on by hand, so one run finds every block of the chain.
//!
//! What it does not check:
//! - ways on foot, unless `TERA_STORY_GEOMETRY` names a catalog with terrain, collision and paths
//!   ([`ways`]); a change of map needs somebody or something that leads there, and is listed;
//! - fights: nothing hurts the character, one blow kills, and in the open a monster stands up at
//!   once instead of after its respawn;
//! - emotes: it reports them to the quest engine instead of sending the client's request;
//! - items of quests a stretch skips: it gets them as they are.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::Arc,
};

use parking_lot::Mutex;
use tera_database::{CharacterProgression, Container, QuestStart, SavedQuest, Store};
use tera_datacenter::{DungeonEventAction, QuestNpc, RuntimeCatalog, TaskKind};
use tera_protocol::{field_u16, frame, opcode, packets::*, wire::Packet};

mod side_quests;

mod crafting;
mod gear;
mod portals;
mod requests;
mod tasks;
mod walker;
mod ways;

use walker::{Placements, Walker};

use crate::{
    consumables, dialog, gathering, npcs::WorldNpcs, online, party, persistence::Database, quests,
    territory, work_objects, world::Visit,
};

/// The last quests of the story's parts, in order. What comes before them follows from their
/// prerequisites.
const PARTS: [i32; 4] = [2505, 49302, 5205, 5002];
/// The Reaper's own part, which stands in for the first three.
const REAPER_PARTS: [i32; 2] = [8709, 5002];
const REAPER: i32 = 8;

/// The quests that lead to `last`, first to last. Of alternative prerequisites the one from the
/// story so far counts.
fn part(catalog: &RuntimeCatalog, last: i32) -> Vec<i32> {
    let mut quests = vec![last];
    while let Some(before) = catalog
        .quest(quests[quests.len() - 1])
        .and_then(|quest| quest.prerequisites().max())
    {
        quests.push(before);
    }
    quests.reverse();
    quests
}

fn catalog_path(name: &str) -> PathBuf {
    std::env::var_os("TERA_TEST_CATALOG").map_or_else(
        || {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../data")
                .join(name)
        },
        PathBuf::from,
    )
}

/// The maps players get to by themselves: from an NPC that is placed, or through a door.
fn open_maps(catalog: &RuntimeCatalog) -> BTreeSet<i32> {
    let mut open: BTreeSet<_> = tera_assets::doors()
        .iter()
        .map(|door| door.to_zone)
        .collect();
    for (_, spawn) in catalog.combat.all_spawns() {
        match tera_assets::travel_menu(spawn.npc.hunting_zone_id, spawn.npc.template_id) {
            Some(tera_assets::TravelMenu::Teleport(list)) => open.extend(
                tera_assets::teleport_list(list)
                    .iter()
                    .filter(|entry| entry.place.is_some())
                    .filter_map(|entry| catalog.teleport_destination(entry.destination))
                    .map(|destination| destination.continent),
            ),
            Some(tera_assets::TravelMenu::Pegasus(menu)) => open.extend(
                tera_assets::pegasus_routes()
                    .iter()
                    .filter(|route| route.menu == menu)
                    .filter_map(|route| catalog.flight_path(route.path)?.stages.last())
                    .map(|stage| stage.continent),
            ),
            _ => {}
        }
    }
    open
}

/// Every place an NPC may stand, by template.
fn placements(catalog: &RuntimeCatalog) -> Placements {
    let mut places = Placements::new();
    for (zone, spawn) in catalog.combat.all_spawns() {
        places.entry(spawn.npc).or_default().push((zone, spawn.xyz));
    }
    for zone in catalog.encounter_zones() {
        for spawn in catalog
            .encounter_stages(zone)
            .flat_map(|(_, spawns)| spawns)
        {
            let at = spawn.position;
            places
                .entry(spawn.npc)
                .or_default()
                .push((at.zone_id, [at.x, at.y, at.z]));
        }
    }
    places
}

/// The quests of a class in the order it plays them.
fn story(catalog: &RuntimeCatalog, class: i32) -> Vec<i32> {
    let parts: &[i32] = if class == REAPER {
        &REAPER_PARTS
    } else {
        &PARTS
    };
    parts.iter().flat_map(|&last| part(catalog, last)).collect()
}

fn load_catalog() -> Arc<RuntimeCatalog> {
    let mut catalog = RuntimeCatalog::load(&catalog_path("game_data")).unwrap();
    catalog.load_embedded_world_content().unwrap();
    Arc::new(catalog)
}

fn run<T: Send + 'static>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(future)
}

fn report(title: &str, lines: impl IntoIterator<Item = String>) -> String {
    let lines: Vec<_> = lines.into_iter().collect();
    format!("-- {title} ({})\n{}\n", lines.len(), lines.join("\n"))
}

/// Plays the story of one class (`TERA_STORY_CLASS`, the Warrior unless given) and prints every
/// block. Several walkers share the way: each starts where the one before it ends.
/// `TERA_STORY_REPORT` names a file for the report, `TERA_STORY_QUESTS` picks quests.
#[test]
#[ignore = "requires a local GF catalog"]
fn the_main_story_can_be_played() {
    let started = tokio::time::Instant::now();
    let catalog = load_catalog();
    let places = Arc::new(placements(&catalog));
    let number = |name| std::env::var(name).ok().and_then(|text| text.parse().ok());
    let class: i32 = number("TERA_STORY_CLASS").unwrap_or(0);
    let mut open_maps = open_maps(&catalog);
    open_maps.extend(tera_assets::creation(class).map(|creation| creation.zone));
    let open_maps = Arc::new(open_maps);
    let story = story(&catalog, class);
    let only: Option<Vec<i32>> = std::env::var("TERA_STORY_QUESTS").ok().map(|text| {
        text.split(',')
            .map(|id| id.trim().parse().unwrap())
            .collect()
    });
    let directory = tempfile::tempdir().unwrap();
    let next = std::sync::atomic::AtomicUsize::new(0);
    // One walker for the whole way shows levels and bags as a player has them.
    let stretch_length = number("TERA_STORY_STRETCH").map_or(6, |length: i32| length as usize);
    let walkers = std::thread::available_parallelism().map_or(4, |cores| cores.get() / 2);
    let mut stretches: Vec<(usize, Walker)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..walkers.max(1))
            .map(|_| {
                scope.spawn(|| {
                    let mut walked = Vec::new();
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let from = index * stretch_length;
                        if from >= story.len() {
                            return walked;
                        }
                        let stretch = &story[from..(from + stretch_length).min(story.len())];
                        let wanted = |id: &i32| only.as_ref().is_none_or(|only| only.contains(id));
                        if !stretch.iter().any(wanted) {
                            continue;
                        }
                        let path = directory.path().join(index.to_string());
                        std::fs::create_dir(&path).unwrap();
                        let walker = run(async {
                            let mut walker = Walker::new(
                                catalog.clone(),
                                (places.clone(), open_maps.clone()),
                                &path,
                                looks(class),
                            )
                            .await;
                            if from > 0 {
                                walker.skip_to(&story[..from], stretch[0]).await;
                                walker.hunts.clear();
                            }
                            for &id in stretch {
                                walker.play(id).await;
                            }
                            walker
                        });
                        walked.push((index, walker));
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    stretches.sort_by_key(|(index, _)| *index);
    let all = |pick: fn(&Walker) -> Vec<String>| {
        stretches
            .iter()
            .flat_map(|(_, walker)| pick(walker))
            .collect::<Vec<_>>()
    };
    let blocks = all(|walker| walker.blocks.clone());
    let text = [
        report("blocks", blocks.clone()),
        report(
            "notes",
            all(|walker| walker.notes.iter().cloned().collect()),
        ),
        report("maps", all(|walker| walker.trips.clone())),
        report("slow", all(|walker| walker.slow.clone())),
        report("levels to hunt for", all(|walker| walker.hunts.clone())),
        report("bags to empty", all(|walker| walker.sales.clone())),
        report("levels", all(|walker| vec![walker.levels.join(" ")])),
    ]
    .concat();
    let text = match std::env::var_os("TERA_STORY_GEOMETRY") {
        Some(geometry) => {
            // A stretch begins where the one before it ends.
            let mut ways = Vec::new();
            let mut end = None;
            for (_, walker) in &stretches {
                let mut own = walker.ways.clone();
                if let (Some(first), Some(end)) = (own.first_mut(), end) {
                    first.from = end;
                }
                ways.extend(own);
                end = Some(walker.visit.location());
            }
            text + &ways::judge(std::path::Path::new(&geometry), &catalog, &ways)
        }
        None => text,
    };
    if let Some(path) = std::env::var_os("TERA_STORY_REPORT") {
        std::fs::write(path, &text).unwrap();
    }
    eprintln!("{text}finished after {:?}", started.elapsed());
    assert!(blocks.is_empty(), "{} blocks", blocks.len());
}

/// A race and gender the class exists for.
fn looks(class: i32) -> (i32, i32, i32) {
    let (race, gender) = match class {
        8 | 11 => (4, 1),
        9 | 12 => (3, 1),
        10 => (0, 1),
        _ => (0, 0),
    };
    (class, race, gender)
}
