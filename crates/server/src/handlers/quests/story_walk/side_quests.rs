// SPDX-License-Identifier: AGPL-3.0-only
//! Quests beside the story: whether their people stand somewhere, and whether those whose giver
//! only this server places can be played, each on its own.

use super::*;

/// People of quests that players can take, who stand nowhere.
const NOWHERE: [(u16, u32); 12] = [
    // GF's data has no place for them.
    (2, 256),
    (183, 200_030),
    (1023, 40_009_613),
    (1023, 40_009_614),
    (1023, 40_009_615),
    (1023, 40_009_616),
    (1023, 40_009_617),
    (1023, 40_009_618),
    // GF's data does not have these people at all.
    (445, 122),
    (801, 1502),
    // Left out: nothing leads to map 2501 for 250011, and 250031 has a task nobody knows.
    (2500, 210),
    (2500, 20_102),
];

/// "Santia's Workshop" asks for a recipe and work in the crafting window, which the walker lacks.
const CRAFTING: i32 = 6383;

/// What has to be completed before `id`, first to last, or `None` when nobody can ever take it.
/// The client data withdraws a quest by a prerequisite that does not exist or that asks for a
/// level nobody reaches (9999 and 99999, "Unavailable Quest"). Whoever is needed only for such
/// quests is not missing.
fn way_to(catalog: &RuntimeCatalog, id: i32) -> Option<Vec<i32>> {
    fn add(catalog: &RuntimeCatalog, id: i32, way: &mut Vec<i32>, open: &mut Vec<i32>) -> bool {
        if way.contains(&id) {
            return true;
        }
        let Some(quest) = catalog.quest(id).filter(|_| !open.contains(&id)) else {
            return false;
        };
        if quest.min_level > tera_assets::max_level()
            || quest.festival
            || !quest.has_supported_task()
        {
            return false;
        }
        open.push(id);
        let before: Vec<_> = quest.prerequisites().collect();
        let done: Vec<_> = before
            .into_iter()
            .filter(|&it| add(catalog, it, way, open))
            .collect();
        let met = quest.prerequisites_met(|it| done.contains(&it));
        open.pop();
        if met {
            way.push(id);
        }
        met
    }
    let mut way = Vec::new();
    add(catalog, id, &mut way, &mut Vec::new()).then(|| {
        way.pop();
        way
    })
}

fn all_quests(catalog: &RuntimeCatalog) -> impl Iterator<Item = &tera_datacenter::JournalQuest> {
    (1..1_000_000).filter_map(|id| catalog.quest(id))
}

#[test]
#[ignore = "requires a local GF catalog"]
fn whoever_a_quest_needs_stands_somewhere() {
    let catalog = load_catalog();
    let mut known: std::collections::HashSet<QuestNpc> = placements(&catalog).into_keys().collect();
    let events = catalog.combat.dungeon_events();
    for zone in events.zones() {
        let zones = catalog.combat.hunting_zones(zone);
        for territory in events.event_only_territories(zone) {
            known.extend(territory.npcs_of(zones).map(|npc| npc.npc.key()));
        }
        for &id in events.placed_territories(zone) {
            let territory = events.territory(id).into_iter();
            known.extend(territory.flat_map(|it| it.npcs_of(zones).map(|npc| npc.npc.key())));
        }
    }
    let (mut taken, mut missing) = (0, HashMap::<(u16, u32), Vec<i32>>::new());
    for quest in all_quests(&catalog) {
        if way_to(&catalog, quest.quest_id).is_none() {
            continue;
        }
        taken += 1;
        let mut people: Vec<_> = quest.start_npc.into_iter().collect();
        for task in quest.tasks() {
            people.extend(quest.turn_in_npc_at(task.id));
            let villagers = task.target_npcs().filter(|&npc| {
                let template = catalog.combat.npc(npc);
                task.kind().is_contact() || template.is_some_and(|npc| npc.is_villager)
            });
            people.extend(villagers);
        }
        // The Vanguard's requests name somebody whom nobody ever sees (9999:9999).
        people.retain(|npc| !known.contains(npc) && npc.hunting_zone_id != 9999);
        for npc in people {
            let key = (npc.hunting_zone_id, npc.template_id);
            let quests = missing.entry(key).or_default();
            if !quests.contains(&quest.quest_id) {
                quests.push(quest.quest_id);
            }
        }
    }
    println!("{taken} quests can be taken; nowhere: {missing:?}");
    let missing: BTreeSet<_> = missing.into_keys().collect();
    assert_eq!(missing, BTreeSet::from(NOWHERE));
}

/// Plays every quest whose giver stands only where this server places it, each with a new
/// character: it is taken and handed in where its people stand. Left out are missions, which the
/// story walk plays, and quests of givers in a dungeon that asks for gear.
/// `TERA_SIDE_QUESTS` names other ones.
#[test]
#[ignore = "requires a local GF catalog"]
fn quests_of_placed_givers_can_be_played() {
    let catalog = load_catalog();
    let own = RuntimeCatalog::load(&catalog_path("game_data")).unwrap();
    let own: std::collections::HashSet<_> = own
        .combat
        .all_spawns()
        .map(|(_, spawn)| spawn.npc)
        .collect();
    let placed = catalog.combat.all_spawns();
    let placed = placed.filter(|&(zone, _)| {
        tera_assets::dungeon_rule(zone).is_none_or(|rule| rule.min_item_level == 0)
    });
    let placed = placed.map(|(_, spawn)| spawn.npc);
    let placed: std::collections::HashSet<_> = placed.filter(|npc| !own.contains(npc)).collect();
    let named: Option<Vec<i32>> = std::env::var("TERA_SIDE_QUESTS").ok().map(|text| {
        text.split(',')
            .map(|id| id.trim().parse().unwrap())
            .collect()
    });
    let quests: Vec<(i32, Vec<i32>)> = all_quests(&catalog)
        .filter(|quest| match &named {
            Some(named) => named.contains(&quest.quest_id),
            None => {
                !quest.is_mission
                    && quest.quest_id != CRAFTING
                    && quest.start_npc.is_some_and(|npc| placed.contains(&npc))
            }
        })
        .filter_map(|quest| Some((quest.quest_id, way_to(&catalog, quest.quest_id)?)))
        .collect();
    let places = Arc::new(placements(&catalog));
    let open_maps = Arc::new(open_maps(&catalog));
    let directory = tempfile::tempdir().unwrap();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let blocks = Mutex::new(Vec::new());
    let walkers = std::thread::available_parallelism().map_or(4, |cores| cores.get() / 2);
    std::thread::scope(|scope| {
        for _ in 0..walkers.max(1) {
            scope.spawn(|| {
                while let Some((id, way)) =
                    quests.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let (id, way) = (*id, way.clone());
                    let path = directory.path().join(id.to_string());
                    std::fs::create_dir(&path).unwrap();
                    let quest = catalog.quest(id).unwrap();
                    let who = (0..13).find(|&class| {
                        quest.accepts(tera_datacenter::Applicant {
                            level: quest.min_level,
                            class,
                            race: looks(class).1,
                            item_level: quest.min_item_level as f32,
                        })
                    });
                    let class = who.unwrap_or(0);
                    let walker = run({
                        let world = (places.clone(), open_maps.clone());
                        let catalog = catalog.clone();
                        async move {
                            let mut walker = Walker::new(catalog, world, &path, looks(class)).await;
                            walker.skip_to(&way, id).await;
                            walker.blocks.clear();
                            walker.play(id).await;
                            walker
                        }
                    });
                    // A quest that repeats begins again with every turn-in.
                    let repeats = quest.repeat_limit().is_some();
                    let found = walker.blocks.into_iter();
                    let found = found.filter(|it| !repeats || !it.ends_with("it never ends"));
                    blocks.lock().extend(found);
                }
            });
        }
    });
    let mut blocks = blocks.into_inner();
    blocks.sort();
    println!("{} quests played", quests.len());
    assert!(blocks.is_empty(), "{} blocks: {blocks:#?}", blocks.len());
}
