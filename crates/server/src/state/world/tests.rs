// SPDX-License-Identifier: AGPL-3.0-only
//! White-box visit lifecycle checks: they drive a `Visit` directly, without a client, to
//! observe interaction and reservation state that never reaches the wire.

mod riding;

use super::Visit;
use crate::{gathering, online, party, persistence::Database};
use parking_lot::Mutex;
use std::{path::Path, sync::Arc};
use tera_database::Store;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{frame, opcode, packets::*, wire::Packet};

fn test_store(path: &Path) -> Database {
    let db = Arc::new(Mutex::new(Store::open(path).unwrap()));
    db.lock()
        .create(
            "first",
            &C_CREATE_USER {
                Name: "Alice".into(),
                ..Default::default()
            },
        )
        .unwrap();
    db
}

// This character has already used or discarded the starter loadout.
fn empty_inventory_fixture(path: &Path) -> Database {
    let store = test_store(path);
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(
            "INSERT INTO equipment_seeded SELECT id FROM characters;
         INSERT INTO inventory_seeded SELECT id FROM characters;",
        )
        .unwrap();
    store
}

fn rules(temp: &tempfile::TempDir, json: &str) -> Arc<RuntimeCatalog> {
    let path = temp.path().join("gameplay.json");
    std::fs::write(&path, json).unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&path).unwrap();
    Arc::new(catalog)
}

async fn select_first(db: &Database, players: online::Players) -> std::io::Result<Option<Visit>> {
    Visit::select(
        db.clone(),
        players,
        party::Parties::default(),
        Arc::default(),
        Arc::default(),
        "first".into(),
        &frame(opcode::C_SELECT_USER, &1i32.to_le_bytes()).unwrap(),
    )
    .await
}

#[tokio::test(start_paused = true)]
async fn a_companion_loses_energy_only_while_it_is_out_and_leaves_without_any() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql =
        "INSERT INTO owned_companions (id,character_id,template,energy,active) VALUES (7,1,1,3,1)";
    let direct = rusqlite::Connection::open(&path).unwrap();
    direct.execute(sql, []).unwrap();
    let file = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    file(
        "companions.json",
        r#"{"Storage":10,"Templates":[{"Id":1,"Partner":false,"MaxEnergy":100,"Name":"Fetch",
            "Npc":{"HuntingZoneId":1023,"TemplateId":84000}}]}"#,
    );
    file(
        "npcs.tsv",
        "header\n1023\t84000\t840\t1\t10\t1\t0\tFetch\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t60\t110\t[]\n",
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let come = async |visit: &mut Visit| {
        let come = crate::companions::enter(db.clone(), &catalog, visit).await;
        assert_eq!(come.unwrap().len(), 1);
    };
    let wait = async |visit: &mut Visit, seconds: u64| {
        tokio::time::advance(std::time::Duration::from_secs(seconds)).await;
        let npcs = Default::default();
        let tick = crate::companions::tick(db.clone(), catalog.clone(), npcs, visit);
        tick.await.unwrap()
    };
    come(&mut visit).await;
    assert!(wait(&mut visit, 59).await.is_empty());
    let frames = wait(&mut visit, 1).await;
    assert_eq!(frames.len(), 1);
    let told = S_CHANGE_SERVANT_ENERGY::decode(&frames[0]).unwrap();
    assert_eq!((told.CompanionId, told.Energy), (7, 2));
    assert_eq!(visit.companion().unwrap().Energy, 2);

    // An hour at home costs nothing, but going home does not start the minute anew.
    assert!(wait(&mut visit, 50).await.is_empty());
    crate::companions::hide(&mut visit).unwrap();
    assert!(wait(&mut visit, 3_600).await.is_empty());
    come(&mut visit).await;
    assert_eq!(visit.companion().unwrap().Energy, 2);
    assert_eq!(wait(&mut visit, 10).await.len(), 1);

    let last = wait(&mut visit, 60).await;
    let codes: Vec<_> = last
        .iter()
        .map(|frame| tera_protocol::field_u16(frame, 2).unwrap())
        .collect();
    assert_eq!(
        codes,
        [
            opcode::S_CHANGE_SERVANT_ENERGY,
            opcode::S_SYSTEM_MESSAGE,
            opcode::S_REQUEST_DESPAWN_SERVANT
        ]
    );
    assert!(visit.companion().is_none());
    // It does not come back by itself.
    let come = crate::companions::enter(db.clone(), &catalog, &mut visit).await;
    assert!(come.unwrap().is_empty());
}

/// Alice at x 0 with a pet beside her that loots everything.
async fn with_a_looting_pet(dir: &Path) -> (Visit, Database, Arc<RuntimeCatalog>) {
    let path = dir.join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql =
        "INSERT INTO owned_companions (id,character_id,template,energy,active) VALUES (7,1,1,99,1);
        INSERT INTO companion_switches VALUES (7,31);";
    let direct = rusqlite::Connection::open(&path).unwrap();
    direct.execute_batch(sql).unwrap();
    let file = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    file(
        "companions.json",
        r#"{"Storage":10,"Templates":[{"Id":1,"Partner":false,"MaxEnergy":100,"Name":"Fetch",
            "Npc":{"HuntingZoneId":1023,"TemplateId":84000}}],
            "Abilities":[{"Id":31,"Work":3,"Switch":true,"Kind":1}]}"#,
    );
    file(
        "npcs.tsv",
        "header\n1023\t84000\t840\t1\t10\t1\t0\tFetch\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t60\t110\t[]\n",
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir).unwrap());
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.begin_at(5, [0.0; 3], 0);
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let come = crate::companions::enter(db.clone(), &catalog, &mut visit).await;
    assert_eq!(come.unwrap().len(), 1);
    (visit, db, catalog)
}

/// Half a second in which the pet looks around, and the steps it takes in it. Returns the frames
/// of the look.
async fn looks(
    visit: &mut Visit,
    (db, catalog, npcs): (&Database, &Arc<RuntimeCatalog>, &crate::npcs::WorldNpcs),
) -> Vec<Vec<u8>> {
    tokio::time::advance(std::time::Duration::from_millis(500)).await;
    for _ in 0..5 {
        visit.move_followers().unwrap();
    }
    let tick = crate::companions::tick(db.clone(), catalog.clone(), npcs.clone(), visit);
    tick.await.unwrap()
}

/// Something of Alice's falls at `x`.
fn falls(visit: &Visit, npcs: &crate::npcs::WorldNpcs, x: f32) -> u64 {
    let owners = party::DropOwners {
        players: vec![1],
        party: None,
    };
    let (space, item) = (visit.world_space(), (30_000, 1));
    let shown = npcs
        .lock()
        .place_drop(space, [x, 0.0, 0.0], (&owners, "Alice"), item, 0);
    S_SPAWN_DROPITEM::decode(&shown.unwrap()).unwrap().GameId
}

#[test]
fn what_binds_and_what_is_rare_lies_longer_on_the_ground() {
    assert_eq!(tera_assets::drop_times(30_000, false), (60.0, 45.0));
    // It stays the finder's as long as it lies there.
    assert_eq!(tera_assets::drop_times(30_000, true), (300.0, 400.0));
    // Kumas Rock Candy, and a healing mote.
    assert_eq!(tera_assets::drop_times(45_411, false).0, 900.0);
    assert_eq!(tera_assets::drop_times(8_008, true).0, 180.0);
}

#[tokio::test(start_paused = true)]
async fn a_pet_brings_only_what_its_owner_could_get_and_no_heap_hides_the_rest() {
    use crate::game::terrain::WALL;
    let dir = tempfile::tempdir().unwrap();
    let (mut visit, db, catalog) = with_a_looting_pet(dir.path()).await;
    let npcs = crate::npcs::WorldNpcs::default();
    let all = (&db, &catalog, &npcs);
    WALL.set(Some(50.0));
    // More lies behind the wall than one look considers, and all of it nearer.
    for _ in 0..12 {
        falls(&visit, &npcs, 60.0);
    }
    let mine = falls(&visit, &npcs, -200.0);
    looks(&mut visit, all).await;
    assert_eq!(visit.outing.goal(), None);
    looks(&mut visit, all).await;
    assert_eq!(visit.outing.goal(), Some([-200.0, 0.0, 0.0]));
    for _ in 0..4 {
        looks(&mut visit, all).await;
    }
    let left = |id| npcs.lock().drop_place(visit.world_space(), id);
    assert_eq!(left(mine), None);
    assert_eq!(
        db.lock()
            .items(1, tera_database::Container::Inventory)
            .unwrap()
            .len(),
        1
    );

    // A pet that has followed through the wall starts from its owner's side.
    visit.put_companion([300.0, 0.0, 0.0]).unwrap();
    let next = falls(&visit, &npcs, -150.0);
    let frames = looks(&mut visit, all).await;
    let pet = visit.companion().unwrap();
    assert!(pet.X.hypot(pet.Y) < 30.0, "{}", pet.X);
    assert_eq!(
        frames.len(),
        2,
        "it goes and comes for everybody who sees it"
    );
    assert_eq!(visit.outing.goal(), Some([-150.0, 0.0, 0.0]));
    // Nobody else's hand is faster: it is gone when the pet arrives, and the pet comes back.
    npcs.lock()
        .claim_drop(visit.world_space(), next, 1, [-150.0, 0.0, 0.0]);
    visit.follower_tick = None;
    looks(&mut visit, all).await;
    assert!(visit.outing.goal().is_none() && visit.follower_tick.is_some());
    WALL.set(None);
}

/// Alice has lost most of her HP, holds `potions`, and her pet gives her one below 90 percent.
async fn with_a_nurse(
    dir: &std::path::Path,
    potions: &[(u32, u32)],
) -> (Visit, Database, Arc<RuntimeCatalog>) {
    let path = dir.join("test.db");
    let db = empty_inventory_fixture(&path);
    let direct = rusqlite::Connection::open(&path).unwrap();
    direct
        .execute_batch(
            "INSERT INTO owned_companions (id,character_id,template,energy,active)
             VALUES (7,1,1,100,1);
             INSERT INTO companion_switches VALUES (7,61);
             UPDATE characters SET hp=1 WHERE id=1;",
        )
        .unwrap();
    for (slot, (item, amount)) in potions.iter().enumerate() {
        let sql = "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                   VALUES (1,?1,0,?2,?3)";
        direct.execute(sql, (item, slot, amount)).unwrap();
    }
    let file = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    let ids: Vec<u32> = potions.iter().map(|&(item, _)| item).collect();
    file(
        "companions.json",
        &format!(
            r#"{{"Storage":10,"Templates":[{{"Id":204,"Partner":false,"MaxEnergy":100,"Name":"Nurse",
                "Npc":{{"HuntingZoneId":1023,"TemplateId":84000}}}}],
                "Abilities":[{{"Id":31,"Work":6,"Switch":true,"Kind":2,"Potions":{ids:?},"Below":0.9}}]}}"#
        ),
    );
    let uses: Vec<String> = ids
        .iter()
        .map(|id| {
            format!(
                r#"{{"TemplateId":{id},"Category":"combat","CombatItemType":"DISPOSAL","HpDiff":2}}"#
            )
        })
        .collect();
    file("item_use.json", &format!("[{}]", uses.join(",")));
    file(
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{"6552":10},"max_stacks":{"6552":100}}"#,
    );
    file(
        "npcs.tsv",
        "header\n1023\t84000\t840\t1\t10\t1\t0\tNurse\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t60\t110\t[]\n",
    );
    direct
        .execute_batch(
            "UPDATE owned_companions SET template=204;
             UPDATE companion_switches SET ability=31;",
        )
        .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir).unwrap());
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let come = crate::companions::enter(db.clone(), &catalog, &mut visit).await;
    assert_eq!(come.unwrap().len(), 1);
    (visit, db, catalog)
}

fn held(db: &Database, item: u32) -> u32 {
    let bag = db.lock().items(1, tera_database::Container::Inventory);
    let bag = bag.unwrap().into_iter();
    bag.filter(|held| held.template == item)
        .map(|held| held.amount)
        .sum()
}

/// Lets `seconds` go by in steps of half a second; returns the frames the companion caused.
async fn nursed(
    visit: &mut Visit,
    (db, catalog): (&Database, &Arc<RuntimeCatalog>),
    seconds: u64,
) -> usize {
    let mut frames = 0;
    for _ in 0..seconds * 2 {
        tokio::time::advance(std::time::Duration::from_millis(500)).await;
        let npcs = Default::default();
        let tick = crate::companions::tick(db.clone(), catalog.clone(), npcs, visit);
        frames += tick.await.unwrap().len();
    }
    frames
}

#[tokio::test(start_paused = true)]
async fn the_last_potion_is_used_once_and_a_click_at_the_same_moment_counts() {
    const POTION: u32 = 6_552;
    let dir = tempfile::tempdir().unwrap();
    let (mut visit, db, catalog) = with_a_nurse(dir.path(), &[(POTION, 2)]).await;
    let all = (&db, &catalog);
    // The player clicks in the very moment in which the pet would use one.
    tokio::time::advance(std::time::Duration::from_millis(500)).await;
    let before = visit.vitals().hp;
    let click =
        crate::handlers::consumables::use_one(db.clone(), catalog.clone(), &mut visit, POTION);
    assert!(!click.await.unwrap().is_empty());
    let after = visit.vitals().hp;
    assert!(after > before);
    nursed(&mut visit, all, 3).await;
    assert_eq!((held(&db, POTION), visit.vitals().hp), (1, after));
    // Ten seconds later the pet uses the last one, and then there is nothing left to use.
    visit.forget_item_cooldowns();
    nursed(&mut visit, all, 10).await;
    assert_eq!(held(&db, POTION), 0);
    let hp = visit.vitals().hp;
    assert!(hp > after);
    visit.forget_item_cooldowns();
    nursed(&mut visit, all, 30).await;
    assert_eq!(visit.vitals().hp, hp);
}

#[tokio::test(start_paused = true)]
async fn a_companion_gives_no_potion_to_the_dead_on_the_way_or_where_it_is_forbidden() {
    /// Disabled in the first section of continent 3026.
    const FORBIDDEN: u32 = 204_479;
    let dir = tempfile::tempdir().unwrap();
    let (mut visit, db, catalog) = with_a_nurse(dir.path(), &[(FORBIDDEN, 3)]).await;
    let all = (&db, &catalog);
    let there = tera_assets::item_sections(3026)
        .iter()
        .position(|section| section.disabled.contains(&FORBIDDEN))
        .unwrap();
    visit.item_sections = vec![(3026, there)];
    // Not even a word about it, which a click would get.
    assert_eq!(nursed(&mut visit, all, 20).await, 0);
    visit.item_sections.clear();

    // Sent away in the moment in which it would have used one.
    tokio::time::advance(std::time::Duration::from_secs(6)).await;
    crate::companions::hide(&mut visit).unwrap();
    assert_eq!(nursed(&mut visit, all, 10).await, 0);
    assert_eq!(held(&db, FORBIDDEN), 3);
    let come = crate::companions::enter(db.clone(), &catalog, &mut visit).await;
    assert_eq!(come.unwrap().len(), 1);

    visit.change_vitals(|vitals| vitals.hp = 0).unwrap();
    nursed(&mut visit, all, 10).await;
    assert_eq!((held(&db, FORBIDDEN), visit.vitals().hp), (3, 0));

    // While the next map loads nobody is there to help.
    let dir = tempfile::tempdir().unwrap();
    let (mut visit, db, catalog) = with_a_nurse(dir.path(), &[(FORBIDDEN, 3)]).await;
    visit.teleport_to(7001, [0.0; 3], 0).unwrap();
    assert!(!visit.entered());
    assert_eq!(nursed(&mut visit, (&db, &catalog), 10).await, 0);
    assert_eq!(held(&db, FORBIDDEN), 3);
}

/// What several hundred companions cost that have nothing to do, and that have.
#[tokio::test(start_paused = true)]
#[ignore = "measures time"]
async fn the_cost_of_companions_that_look_after_their_owners() {
    let dir = tempfile::tempdir().unwrap();
    let (mut visit, db, catalog) = with_a_nurse(dir.path(), &[(6_552, 90)]).await;
    let npcs = crate::npcs::WorldNpcs::default();
    let measure = async |visit: &mut Visit, what: &str| {
        let mut spent = std::time::Duration::ZERO;
        for _ in 0..5_000 {
            tokio::time::advance(std::time::Duration::from_millis(500)).await;
            let tick = crate::companions::tick(db.clone(), catalog.clone(), npcs.clone(), visit);
            let start = std::time::Instant::now();
            tick.await.unwrap();
            spent += start.elapsed();
        }
        let each = spent.as_secs_f64() * 1e6 / 5_000.0;
        let share = each * 2.0 * 500.0 / 1e6 * 100.0;
        println!("{what}: {each:.1} us a look, 500 companions take {share:.2}% of a core");
    };
    // The energy would run out meanwhile.
    let rich = "UPDATE owned_companions SET energy=1000000";
    let path = dir.path().join("test.db");
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(rich, [])
        .unwrap();
    let forever = tokio::time::Duration::from_secs(1_000_000);
    visit.start_item_cooldown(super::ItemCooldown::Item(6_552), forever);
    measure(&mut visit, "wounded, potion cooling down").await;
    visit
        .change_vitals(|vitals| vitals.hp = vitals.max_hp)
        .unwrap();
    measure(&mut visit, "healthy").await;
    crate::companions::hide(&mut visit).unwrap();
    measure(&mut visit, "no companion").await;
}

#[tokio::test(start_paused = true)]
async fn a_pet_leaves_motes_to_the_players() {
    let dir = tempfile::tempdir().unwrap();
    let mote = r#"[{"TemplateId":8008,"Name":"Mote","Category":"combat","LinkSkillId":61180100,
        "CombatItemType":"IMMEDIATE","VehicleId":0,"Abnormalities":[701500]}]"#;
    std::fs::write(dir.path().join("item_use.json"), mote).unwrap();
    let (mut visit, db, catalog) = with_a_looting_pet(dir.path()).await;
    let npcs = crate::npcs::WorldNpcs::default();
    let owners = visit.drop_owners();
    let space = visit.world_space();
    let put = |item, x| {
        let mut npcs = npcs.lock();
        npcs.place_drop(space, [x, 0.0, 0.0], (&owners, "Alice"), (item, 1), 0)
            .unwrap();
    };
    put(8_008, 50.0);
    looks(&mut visit, (&db, &catalog, &npcs)).await;
    assert_eq!(visit.outing.goal(), None);
    put(30_000, 90.0);
    looks(&mut visit, (&db, &catalog, &npcs)).await;
    assert_eq!(visit.outing.goal(), Some([90.0, 0.0, 0.0]));
}

#[tokio::test(start_paused = true)]
async fn a_pet_lets_go_of_loot_that_its_owner_has_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let (mut visit, db, catalog) = with_a_looting_pet(dir.path()).await;
    let npcs = crate::npcs::WorldNpcs::default();
    let all = (&db, &catalog, &npcs);
    let drop = falls(&visit, &npcs, 390.0);
    looks(&mut visit, all).await;
    assert!(visit.outing.goal().is_some());
    visit.begin_at(5, [-60.0, 0.0, 0.0], 0);
    looks(&mut visit, all).await;
    assert!(visit.outing.goal().is_some(), "a few steps change nothing");
    visit.begin_at(5, [-300.0, 0.0, 0.0], 0);
    visit.follower_tick = None;
    looks(&mut visit, all).await;
    assert!(visit.outing.goal().is_none() && visit.follower_tick.is_some());
    assert!(npcs.lock().drop_place(visit.world_space(), drop).is_some());
}

#[tokio::test]
async fn a_reaction_that_found_the_mailbox_full_still_ends_the_skill() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    crate::combat::play_item_skill(&mut visit, 60_401_100).unwrap();
    assert!(visit.combat.active_skill_id().is_some());
    let id = visit.character().Id;
    let body = tera_datacenter::BodyReaction {
        npc: false,
        body: 10101,
        motion: 2,
        reaction_id: 1_010_102,
        duration_ms: 200,
        front_ms: 100,
        distance: 0.0,
    };
    {
        let mut online = visit.online().lock();
        let player = online.players.get_mut(&id).unwrap();
        while player
            .work_mailbox
            .try_send(online::WorkEvent::RefreshNpcs)
            .is_ok()
        {}
        let cause = crate::game::reactions::Cause {
            slide: None,
            by: Default::default(),
            id: 7,
            knockdown: true,
            at: [player.x, player.y, player.z],
            heading: player.heading,
            from: [0.0; 3],
            attacker_heading: 0,
            direction: 1,
        };
        let now = tokio::time::Instant::now();
        player.reaction = Some(crate::game::reactions::Reaction::new(&body, &cause, now));
        player.interrupt();
        assert!(
            player
                .work_mailbox
                .try_send(online::WorkEvent::Reacted)
                .is_err()
        );
    }
    // Its event could still be among the waiting ones.
    assert!(!visit.missed_reaction());
    while visit.work_inbox.try_recv().is_ok() {}
    assert!(visit.missed_reaction());
    let npcs = crate::npcs::WorldNpcs::default();
    let mut frames = Vec::new();
    while visit
        .last_reaction(false)
        .unwrap()
        .is_running(tokio::time::Instant::now())
    {
        let catalog = Arc::new(RuntimeCatalog::default());
        frames.extend(
            crate::combat::tick(db.clone(), catalog, npcs.clone(), &mut visit, None)
                .await
                .unwrap(),
        );
        assert!(visit.combat.active_skill_id().is_none());
        assert!(!visit.missed_reaction());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let catalog = Arc::new(RuntimeCatalog::default());
    frames.extend(
        crate::combat::tick(db, catalog, npcs, &mut visit, None)
            .await
            .unwrap(),
    );
    // The hit has told of the skill's end; what is left is the end of the reaction, once.
    let ends: Vec<_> = frames
        .iter()
        .filter(|frame| tera_protocol::field_u16(frame, 2).unwrap() == opcode::S_ACTION_END)
        .map(|frame| S_ACTION_END::decode(frame).unwrap())
        .map(|end| (end.ActionId, end.Type))
        .collect();
    assert_eq!(ends, [(7, 0)]);
}

/// Something pushes the player 500 units along x, for `lasts_ms`, and the session knows.
fn push_along(visit: &mut Visit, lasts_ms: u64) -> [f32; 3] {
    let body = tera_datacenter::BodyReaction {
        npc: false,
        body: 10101,
        motion: 1,
        reaction_id: 1_010_101,
        duration_ms: 50,
        front_ms: 50,
        distance: 0.0,
    };
    let at = {
        let mut online = visit.online().lock();
        let player = online.players.get_mut(&1).unwrap();
        let at = [player.x, player.y, player.z];
        let cause = crate::game::reactions::Cause {
            slide: Some(crate::game::reactions::Slide {
                to: [at[0] + 500.0, at[1], at[2]],
                lasts: std::time::Duration::from_millis(lasts_ms),
            }),
            id: 7,
            knockdown: false,
            by: Default::default(),
            at,
            heading: player.heading,
            from: [0.0; 3],
            attacker_heading: 0,
            direction: 0,
        };
        let now = tokio::time::Instant::now();
        player.reaction = Some(crate::game::reactions::Reaction::new(&body, &cause, now));
        at
    };
    crate::combat::reacted(visit).unwrap();
    at
}

#[tokio::test]
async fn the_end_of_a_push_moves_only_who_is_still_where_it_began() {
    let away = [93_000.0, -105_000.0, 3_500.0];
    for what in ["nothing", "moved", "recalled", "died"] {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut visit) = entered_with(&dir, &Default::default(), "[]").await;
        let [x, y, z] = push_along(&mut visit, 60);
        let expected = match what {
            "nothing" => [x + 500.0, y, z],
            "moved" => {
                visit.set_action_position([x, y + 300.0, z], 0);
                [x, y + 300.0, z]
            }
            "recalled" => {
                // Below a floating island.
                visit.state.zone = 2_000;
                let moved = visit.fall_recall(away).unwrap();
                assert!(!moved.is_empty() && visit.last_reaction(false).is_none());
                [93_020.0, -105_168.0, 13_381.0]
            }
            _ => {
                let full = visit.vitals();
                visit
                    .apply_vitals(crate::vitals::Vitals { hp: 0, ..full })
                    .unwrap();
                visit.show_death().unwrap();
                assert!(visit.last_reaction(false).is_none());
                [x, y, z]
            }
        };
        tokio::time::sleep(std::time::Duration::from_millis(90)).await;
        let npcs = crate::npcs::WorldNpcs::default();
        crate::combat::tick(db, Arc::default(), npcs, &mut visit, None)
            .await
            .unwrap();
        assert_eq!(visit.location().1, expected, "{what}");
        assert_eq!(visit.published_place(), expected, "{what}");
    }
}

#[tokio::test]
async fn a_skill_a_hit_has_cut_does_not_end_again_before_the_session_hears_of_the_hit() {
    let dir = tempfile::tempdir().unwrap();
    let (db, mut visit) = entered_with(&dir, &Default::default(), "[]").await;
    // The session is late: the skill is over by its own time as well.
    let reading = crate::combat::Reading {
        item: 160,
        db_id: None,
        effect: crate::combat::ScrollEffect::Teleport(tera_datacenter::RecallTarget::Haven),
    };
    crate::combat::read_scroll(&mut visit, 60_130_100, 0, reading).unwrap();
    let body = tera_datacenter::BodyReaction {
        npc: false,
        body: 10101,
        motion: 2,
        reaction_id: 1_010_102,
        duration_ms: 60_000,
        front_ms: 100,
        distance: 0.0,
    };
    {
        let mut online = visit.online().lock();
        let player = online.players.get_mut(&1).unwrap();
        let cause = crate::game::reactions::Cause {
            slide: None,
            id: 7,
            knockdown: true,
            by: Default::default(),
            at: [player.x, player.y, player.z],
            heading: player.heading,
            from: [0.0; 3],
            attacker_heading: 0,
            direction: 1,
        };
        let now = tokio::time::Instant::now();
        player.reaction = Some(crate::game::reactions::Reaction::new(&body, &cause, now));
        player.interrupt();
        let told = player.work_mailbox.try_send(online::WorkEvent::Reacted);
        assert!(told.is_ok());
    }
    let npcs = crate::npcs::WorldNpcs::default();
    let frames = crate::combat::tick(db, Arc::default(), npcs, &mut visit, None)
        .await
        .unwrap();
    assert!(frames.is_empty(), "the hit has told of the end");
    while visit.work_inbox.try_recv().is_ok() {}
    assert!(crate::combat::reacted(&mut visit).unwrap().is_empty());
    assert!(visit.combat.active_skill_id().is_none());
}

#[tokio::test]
async fn travel_clears_old_interactions_before_topology_acknowledgement() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let catalog = rules(
        &dir,
        r#"{"GatheringNodes":[{
        "Id":4,"TemplateId":90,"Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},
        "Reward":{"ItemId":500,"Amount":2},"PrepareMs":350,"RespawnMs":1800
    }]}"#,
    );
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    visit.gathering = gathering::Gathering::load(db.clone(), &catalog, 1, 5)
        .await
        .unwrap();
    let frames = visit
        .gathering
        .spawn_ready(tokio::time::Instant::now())
        .unwrap();
    let node = S_SPAWN_COLLECTION::decode(&frames[0]).unwrap();
    let pick = C_COLLECTION_PICKSTART {
        GameId: node.GameId,
    }
    .encode()
    .unwrap();
    let started = gathering::dispatch(&mut visit, opcode::C_COLLECTION_PICKSTART, &pick).unwrap();
    assert_eq!(started.len(), 1);
    assert!(visit.gathering.deadline().is_some());
    visit.contracts.enchant = Some(crate::enchanting::ItemContract { id: 11, item: None });
    visit.follower_tick = Some(tokio::time::Instant::now());
    let owner = visit.game_id();
    let letter = tera_datacenter::DocumentPage {
        text_id: 2,
        close_button: None,
    };
    let first = visit.dialogs.read_document(owner, 1, &letter).unwrap();
    let page = S_DIALOG::decode(&first[0]).unwrap();
    // A document page has no speaker, uses the item dialog type (#29), and provides an explicit
    // close button with `AutoClose` so clicking it closes the window and sends `C_DIALOG`.
    assert_eq!(
        (
            page.GameId,
            page.Type,
            page.Key1,
            page.TextId,
            page.AutoClose
        ),
        (0, 4, 1, 2, true)
    );
    assert_eq!(page.Buttons.len(), 1);
    assert_eq!((page.Buttons[0].Index, page.Buttons[0].Type), (1, 1));
    let id = page.Id;
    visit.teleport_to(5, [16260.0, 1253.0, -4410.0], 0).unwrap();
    assert!(visit.gathering.deadline().is_none());
    assert!(visit.contracts.enchant.is_none());
    assert!(visit.follower_tick.is_none());
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let second = visit.dialogs.read_document(owner, 1, &letter).unwrap();
    assert_eq!(second.len(), 1, "no stale document close after reentry");
    assert_ne!(S_DIALOG::decode(&second[0]).unwrap().Id, id);
}

#[tokio::test]
async fn windows_that_work_on_items_open_only_for_an_idle_player() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let refused = |frames: &[Vec<u8>]| {
        S_SYSTEM_MESSAGE::decode(&frames[0]).unwrap().Message
            == tera_protocol::sysmsg::format("SMT_CANNOT_CONTINUE_CONTRACT", &[])
    };
    async fn send(db: &Database, visit: &mut Visit, code: u16, packet: &[u8]) -> Vec<Vec<u8>> {
        let answer =
            crate::enchanting::dispatch(db.clone(), Arc::default(), visit, code, packet).await;
        answer.unwrap().unwrap()
    }
    let open = C_REQUEST_CONTRACT {
        Type: 88,
        ..Default::default()
    }
    .encode()
    .unwrap();

    visit.mount_id = 12;
    assert!(refused(
        &send(&db, &mut visit, opcode::C_REQUEST_CONTRACT, &open).await
    ));
    visit.mount_id = 0;
    let report = |kind| {
        C_PLAYER_LOCATION {
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16300.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            MoveType: kind,
            ..Default::default()
        }
        .encode()
        .unwrap()
    };
    visit.handle(opcode::C_PLAYER_LOCATION, &report(0)).unwrap();
    assert!(refused(
        &send(&db, &mut visit, opcode::C_REQUEST_CONTRACT, &open).await
    ));
    assert!(visit.contracts.enchant.is_none());
    visit.handle(opcode::C_PLAYER_LOCATION, &report(7)).unwrap();
    let opened = send(&db, &mut visit, opcode::C_REQUEST_CONTRACT, &open).await;
    let id = S_REQUEST_CONTRACT::decode(&opened[0]).unwrap().Id;

    // A skill in the open window refuses the attempt and closes it.
    crate::combat::play_item_skill(&mut visit, 60_401_100).unwrap();
    visit.contracts.enchant = Some(crate::enchanting::ItemContract {
        id,
        item: Some((100, 1)),
    });
    let request = C_REQUEST_ENCHANT {
        ContractId: id,
        DbId: 100,
        ItemId: 1,
    }
    .encode()
    .unwrap();
    let answer = send(&db, &mut visit, opcode::C_REQUEST_ENCHANT, &request).await;
    assert!(refused(&answer));
    assert_eq!(S_CANCEL_CONTRACT::decode(&answer[1]).unwrap().Id, id);
    assert!(visit.contracts.enchant.is_none());
    assert!(refused(
        &send(&db, &mut visit, opcode::C_REQUEST_CONTRACT, &open).await
    ));
}

#[tokio::test]
async fn failed_character_setup_releases_only_its_own_reservation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let db = test_store(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(
        "CREATE TRIGGER reject_starter BEFORE INSERT ON inventory_items
        BEGIN SELECT RAISE(ABORT, 'starter insertion failed'); END;",
    )
    .unwrap();
    assert!(select_first(&db, Default::default()).await.is_err());
    sql.execute_batch("DROP TRIGGER reject_starter").unwrap();
    let visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    assert!(!visit.entered());
    assert!(
        select_first(&db, Default::default())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        select_first(&db, Default::default())
            .await
            .unwrap()
            .is_none()
    );
    // An unacknowledged initial selection has no live world snapshot to save.
    db.lock().save_vitals(1, 21, 12).unwrap();
    drop(visit);
    let selected = db.lock().select("first", 1).unwrap().unwrap();
    assert_eq!((selected.character.Hp, selected.character.Mp), (21, 12));
    db.lock().release(1);
}

#[tokio::test]
async fn disconnect_during_transfer_preserves_live_pools_and_destination() {
    verify_departure(false).await;
    verify_departure(true).await;
}

async fn verify_departure(during_script: bool) {
    let db = test_store(Path::new(":memory:"));
    let players = online::Players::default();
    let mut visit = select_first(&db, players.clone()).await.unwrap().unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    {
        let mut online = players.lock();
        let player = online.players.get_mut(&1).unwrap();
        player.hp = 41;
        player.mp = 17;
    }
    let destination = [111.0, 222.0, 333.0];
    db.lock().save_location(1, 13, destination, 45).unwrap();
    if during_script {
        visit
            .work_objects
            .schedule_departure(1, 13, destination, 45);
        assert!(visit.entered());
    } else {
        visit.teleport_to(13, destination, 45).unwrap();
        assert!(!visit.entered());
    }
    drop(visit);
    assert!(!players.lock().players.contains_key(&1));
    let mut store = db.lock();
    let selected = store.select("first", 1).unwrap().unwrap();
    assert_eq!((selected.character.Hp, selected.character.Mp), (41, 17));
    assert_eq!(
        (selected.zone, selected.xyz, selected.heading),
        (13, destination, 45)
    );
    store.release(1);
}

#[tokio::test]
async fn a_dead_player_revives_alone_after_thirty_minutes() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    assert_eq!(visit.revival_deadline(), None);

    let mut vitals = visit.vitals();
    (vitals.hp, vitals.mp) = (0, 7);
    visit.apply_vitals(vitals).unwrap();
    let before = tokio::time::Instant::now();
    let deadline = visit.revival_deadline().unwrap();
    let half_an_hour = std::time::Duration::from_secs(1_800);
    assert!(deadline >= before + half_an_hour);
    assert!(deadline <= tokio::time::Instant::now() + half_an_hour);
    // Looking again, or closing a resurrection offer, does not start the time anew.
    assert_eq!(visit.revival_deadline(), Some(deadline));
    assert_eq!(visit.death_window().MinutesRemaining, 30);
    visit.revives_at = Some(before + std::time::Duration::from_secs(150));
    assert_eq!(visit.death_window().MinutesRemaining, 2);

    assert!(visit.settle_death(), "as the session does at once");
    // A resurrection nobody answers does not hold it up.
    let offer = tera_assets::Resurrection { hp: 1.0, mp: 1.0 };
    let id = visit.character().Id;
    let asked = |visit: &Visit| {
        let mut online = visit.online().lock();
        crate::combat::offer_resurrection(&mut online, id, "Boris", offer).unwrap()
    };
    // Whoever is about to get up is not asked any more, so no scroll is used up for it.
    visit.set_getting_up(true);
    assert!(!asked(&visit));
    visit.set_getting_up(false);
    assert!(asked(&visit) && !asked(&visit), "one at a time");
    assert!(visit.revival_deadline().is_some());
    crate::combat::return_and_revive(db.clone(), Default::default(), &mut visit)
        .await
        .unwrap();
    let vitals = visit.vitals();
    assert_eq!((vitals.hp, vitals.mp), (vitals.max_hp * 3 / 10, 7));
    assert_eq!(visit.revival_deadline(), None);
    assert!(visit.take_resurrection().is_none(), "the living have none");
    assert!(!asked(&visit));
}

#[tokio::test]
async fn only_real_time_abnormalities_run_while_offline() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    std::fs::write(
        dir.path().join("abnormalities.json"),
        r#"[{"Id":28,"DurationMs":100000},{"Id":29,"DurationMs":100000},
            {"Id":46750,"DurationMs":100000}]"#,
    )
    .unwrap();
    visit.catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    let saved = |id, remaining_ms| tera_database::SavedAbnormality {
        id,
        remaining_ms,
        stacks: 1,
    };
    // 28 and 29 run in real time (`combat/abnormality_rules.tsv`).
    visit.restore_abnormalities(vec![
        (saved(28, 90_000), 50_000),
        (saved(29, 40_000), 50_000),
        (saved(46750, 40_000), 50_000),
    ]);
    let left: Vec<_> = visit
        .active_abnormalities()
        .iter()
        .map(|&(id, ms)| (id, ms.div_ceil(1000)))
        .collect();
    assert_eq!(left, [(28, 40), (46750, 40)]);
}

/// The first character inside the world, with these abnormalities (JSON).
async fn entered_with(
    dir: &tempfile::TempDir,
    players: &online::Players,
    abnormalities: &str,
) -> (Database, Visit) {
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let mut visit = select_first(&db, players.clone()).await.unwrap().unwrap();
    std::fs::write(dir.path().join("abnormalities.json"), abnormalities).unwrap();
    visit.catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    (db, visit)
}

fn carried(visit: &Visit) -> Vec<u32> {
    let active = visit.active_abnormalities();
    active.into_iter().map(|(id, _)| id).collect()
}

#[tokio::test]
async fn a_territory_abnormality_stays_in_its_zone() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(
        &dir,
        &Default::default(),
        r#"[{"Id":1,"DurationMs":60000},{"Id":2,"DurationMs":60000}]"#,
    )
    .await;
    let here = visit.location().0;
    visit.apply_abnormality(1, 60_000).unwrap();
    visit.enter_abnormal_territory(2, 60_000).unwrap();
    visit.teleport_to(here, [0.0; 3], 0).unwrap();
    assert_eq!(carried(&visit), [1, 2]);
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    visit.teleport_to(9017, [0.0; 3], 0).unwrap();
    assert_eq!(carried(&visit), [1]);
    // Neither does a logout keep it.
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    visit.enter_abnormal_territory(2, 60_000).unwrap();
    let saved = visit.abnormalities_to_save();
    assert_eq!(saved.iter().map(|saved| saved.id).collect::<Vec<_>>(), [1]);
}

#[tokio::test]
async fn a_logout_right_after_a_killing_hit_saves_only_what_survives_death() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (db, mut visit) = entered_with(
        &dir,
        &players,
        r#"[{"Id":1,"DurationMs":60000},{"Id":2,"DurationMs":60000,"KeptOnDeath":true}]"#,
    )
    .await;
    visit.apply_abnormality(1, 60_000).unwrap();
    visit.apply_abnormality(2, 60_000).unwrap();
    players.lock().players.get_mut(&1).unwrap().hp = 0;
    drop(visit);
    let saved = db.lock().abnormalities(1).unwrap();
    assert_eq!(
        saved.iter().map(|(saved, _)| saved.id).collect::<Vec<_>>(),
        [2]
    );
}

/// A revival the client sent before it could know of its death waits for the loss.
#[tokio::test]
async fn nobody_revives_before_the_death_is_settled() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (db, mut visit) = entered_with(&dir, &players, "[]").await;
    async fn revive(db: &Database, visit: &mut Visit) -> bool {
        let request = C_REVIVE_NOW::default().encode().unwrap();
        let answer = crate::combat::dispatch(
            db.clone(),
            Arc::default(),
            Default::default(),
            visit,
            opcode::C_REVIVE_NOW,
            &request,
        )
        .await
        .unwrap();
        assert_eq!(answer.is_empty(), visit.vitals().hp <= 0);
        !answer.is_empty()
    }
    for _ in 0..2 {
        players.lock().players.get_mut(&1).unwrap().hp = 0;
        assert!(!revive(&db, &mut visit).await && visit.death_pending());
        assert!(visit.settle_death());
        assert!(revive(&db, &mut visit).await && !visit.death_pending());
        // At the revive point of its section, once that has loaded.
        visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    }
}

#[tokio::test]
async fn a_rider_of_a_pegasus_changes_no_gear_and_no_crystals() {
    const ITEMS: &str = r#"{"equipment":{},"cooldowns":{},"sockets":{"10":4},
        "categories":{"10":"dual","31":"customize_weapon"},
        "crystals":{"31":{"Part":"Weapon","Passivities":[1]}}}"#;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("item_metadata.json"), ITEMS).unwrap();
    let (db, mut visit) = entered_with(&dir, &Default::default(), "[]").await;
    rusqlite::Connection::open(dir.path().join("test.db"))
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (500,1,10,14,1,1),(501,1,31,0,0,3),(502,1,10,0,1,1);",
        )
        .unwrap();
    let game_id = visit.game_id();
    let attach = |from| {
        let request = C_MOVE_ITEM {
            GameId: game_id,
            FromSlot: from,
            ToContainer: 14,
            ToSlot: 1,
            ..Default::default()
        };
        (opcode::C_MOVE_ITEM, request.encode().unwrap())
    };
    let detach = |item| {
        let request = C_UNEQUIP_ITEM {
            GameId: game_id,
            ProfileSlot: 1,
            ItemId: item,
            ..Default::default()
        };
        (opcode::C_UNEQUIP_ITEM, request.encode().unwrap())
    };
    async fn change(db: &Database, visit: &Visit, (code, packet): (u16, Vec<u8>)) -> bool {
        let catalog = visit.catalog.clone();
        let update = crate::inventory::dispatch(db.clone(), catalog, visit, code, packet).await;
        !update.unwrap().frames.is_empty()
    }
    assert!(change(&db, &visit, attach(0)).await);
    visit.take_off(super::flight::Flight {
        path: 1,
        pegasus: 1,
        stage: 0,
        started: None,
        next_sync: None,
        landing: (5, [0.0; 3], 0),
    });
    for request in [attach(0), attach(1), detach(31), detach(10), detach(0)] {
        assert!(!change(&db, &visit, request).await);
    }
    visit.touch_down();
    assert!(change(&db, &visit, detach(31)).await);
    assert_eq!(db.lock().item(1, 501).unwrap().unwrap().amount, 3);
}

/// Whoever leaves between the killing hit and the next look of the session pays as well, with a
/// crystal or a stack of crystalbind, but only once and not after a fall.
#[tokio::test]
async fn leaving_in_the_moment_of_death_saves_no_crystal() {
    use tera_database::{Container, Crystal, ItemState};
    const ITEMS: &str = r#"{"equipment":{},"cooldowns":{},"categories":{"11":"ring"},
        "crystals":{"33":{"Part":"Accessory","Passivities":[1],"DeathChance":1.0}},
        "battlefields":[102]}"#;
    const BIND: &str = r#"[{"Id":4600,"DurationMs":60000,"KeptOnDeath":true,
        "TooltipValues":[{"EffectType":237,"Value":1.0}]}]"#;
    // Stacks of crystalbind before, whether the session has seen the death, the zone; what is
    // left of both.
    for (stacks, seen, zone, crystals, left) in [
        (0, false, 5, 0, None),
        (0, true, 5, 1, None),
        (0, false, 102, 1, None),
        (1, false, 5, 1, None),
        (3, false, 5, 1, Some(2)),
        (3, true, 5, 1, Some(3)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("item_metadata.json"), ITEMS).unwrap();
        let players = online::Players::default();
        let (db, mut visit) = entered_with(&dir, &players, BIND).await;
        rusqlite::Connection::open(dir.path().join("test.db"))
            .unwrap()
            .execute_batch(
                "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
                 VALUES (500,1,11,14,8,1)",
            )
            .unwrap();
        let state = ItemState {
            crystals: vec![Crystal {
                socket: 0,
                item: 33,
                bound: false,
            }],
            ..Default::default()
        };
        assert!(db.lock().set_item_state(1, 500, &state).unwrap());
        for _ in 0..stacks {
            visit.apply_abnormality(4600, 60_000).unwrap();
        }
        visit.state.zone = zone;
        assert!(!visit.settle_death(), "alive");
        players.lock().players.get_mut(&1).unwrap().hp = 0;
        assert!(visit.death_pending());
        if seen {
            assert!(visit.settle_death() && !visit.settle_death(), "once");
        }
        visit.close(crate::party::Departure::Meant).await;
        let store = db.lock();
        let ring = store.items(1, Container::Equipment).unwrap().remove(0);
        assert_eq!(
            ring.state.crystals.len(),
            crystals,
            "{stacks} {seen} {zone}"
        );
        let saved = store.abnormalities(1).unwrap();
        let saved = saved.first().map(|(saved, _)| saved.stacks);
        assert_eq!(saved, left, "{stacks} {seen} {zone}");
    }
}

#[tokio::test]
async fn a_change_of_vitals_builds_on_hits_in_between_and_never_revives() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (_, mut visit) = entered_with(&dir, &players, "[]").await;
    players.lock().players.get_mut(&1).unwrap().hp = 100;
    let heal = |vitals: &mut crate::vitals::Vitals| vitals.hp += 50;
    assert!(visit.change_vitals(heal).unwrap().is_some());
    assert_eq!(visit.vitals().hp, 150);
    players.lock().players.get_mut(&1).unwrap().hp = 0;
    assert!(visit.change_vitals(heal).unwrap().is_none());
    assert_eq!(visit.vitals().hp, 0);
}

#[tokio::test]
async fn a_restored_abnormality_changes_mp_costs_again() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(
        &dir,
        &Default::default(),
        r#"[{"Id":801,"DurationMs":60000,"BySkillCategory":[1004],
             "SkillEffects":[{"Type":230,"Method":2,"Value":-60.0}],
             "TooltipValues":[{"EffectType":230,"Value":-60.0}]}]"#,
    )
    .await;
    assert_eq!(visit.abnormality_mp_cost(&[1004], 100), 100);
    let saved = tera_database::SavedAbnormality {
        id: 801,
        remaining_ms: 60_000,
        stacks: 1,
    };
    visit.restore_abnormalities(vec![(saved, 0)]);
    assert_eq!(visit.abnormality_mp_cost(&[1004], 100), 40);
}

#[tokio::test]
async fn a_delayed_end_also_takes_an_abnormality_that_began_again() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(
        &dir,
        &Default::default(),
        r#"[{"Id":1,"DurationMs":60000}]"#,
    )
    .await;
    visit.apply_abnormality(1, 60_000).unwrap();
    visit
        .abnormalities
        .ending
        .push((tokio::time::Instant::now(), 1));
    visit.end_abnormalities(|id| id == 1).unwrap();
    visit.apply_abnormality(1, 60_000).unwrap();
    visit.expire_abnormalities().unwrap();
    assert!(carried(&visit).is_empty());
}

#[tokio::test]
async fn periodic_damage_drains_the_shield_of_an_immune_player() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (_, mut visit) = entered_with(
        &dir,
        &players,
        r#"[{"Id":2060,"DurationMs":60000,"Shield":100},{"Id":1,"DurationMs":60000,"Immunity":2},
            {"Id":2,"DurationMs":60000,
             "Ticks":[{"Resource":"Hp","IntervalMs":2000,"Value":-70.0,"Percent":false}]}]"#,
    )
    .await;
    for id in [2060, 1, 2] {
        visit.apply_abnormality(id, 60_000).unwrap();
    }
    let hp = visit.vitals().hp;
    for left in [30, 0] {
        for due in visit.abnormalities.ticks.values_mut() {
            *due = tokio::time::Instant::now();
        }
        visit.expire_abnormalities().unwrap();
        assert_eq!(players.lock().players[&1].shield, left);
        assert_eq!(visit.vitals().hp, hp);
    }
}

#[tokio::test]
async fn a_follower_waits_at_the_landing_of_a_flight() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    assert!(visit.fetch_followers().unwrap().is_empty());
    let companion = S_SPAWN_NPC {
        GameId: 77,
        ..Default::default()
    };
    let kind = crate::followers::FollowerKind::Escort;
    visit
        .set_follower(kind, Some(crate::followers::Follower::Escort(companion)))
        .unwrap();
    visit.fly_to([900.0, 800.0, 700.0], 0).unwrap();
    let frames = visit.fetch_followers().unwrap();
    assert_eq!(S_DESPAWN_NPC::decode(&frames[0]).unwrap().GameId, 77);
    let shown = S_SPAWN_NPC::decode(&frames[1]).unwrap();
    assert_eq!((shown.GameId, shown.X, shown.Y), (77, 900.0, 800.0));
    assert_eq!(visit.escorted(), Some(shown));
}

#[tokio::test]
async fn a_scroll_read_to_its_end_leaves_no_action_behind() {
    let dir = tempfile::tempdir().unwrap();
    let (db, mut visit) = entered_with(&dir, &Default::default(), "[]").await;
    // The reader has no such scroll any more and stays.
    let reading = crate::combat::Reading {
        item: 160,
        db_id: None,
        effect: crate::combat::ScrollEffect::Teleport(tera_datacenter::RecallTarget::Haven),
    };
    crate::combat::read_scroll(&mut visit, 60_130_100, 0, reading).unwrap();
    assert!(visit.published_action().is_some());
    let npcs = crate::npcs::WorldNpcs::default();
    let frames = crate::combat::tick(db, Arc::default(), npcs, &mut visit, None)
        .await
        .unwrap();
    let ends = frames
        .iter()
        .filter(|frame| tera_protocol::field_u16(frame, 2).unwrap() == opcode::S_ACTION_END);
    assert_eq!(ends.count(), 1);
    assert!(visit.entered());
    assert!(visit.published_action().is_none());
}

#[tokio::test]
async fn a_player_who_flies_out_of_a_fight_is_at_peace_for_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (db, mut visit) =
        entered_with(&dir, &players, r#"[{"Id":201809,"DurationMs":60000}]"#).await;
    let struck = Some(tokio::time::Instant::now());
    players.lock().players.get_mut(&1).unwrap().pve_damaged_at = struck;
    let npcs = crate::npcs::WorldNpcs::default();
    crate::combat::tick(db, Arc::default(), npcs, &mut visit, None)
        .await
        .unwrap();
    assert!(players.lock().players[&1].in_combat);
    visit.apply_abnormality(201_809, 60_000).unwrap();
    crate::combat::leave_fight(&mut visit).unwrap();
    assert!(!players.lock().players[&1].in_combat);
    assert!(carried(&visit).is_empty());
}

/// Casts Healing Circle (30730) of a Priest, which heals the five allies with the fewest HP by 100 within
/// 125 units, among copies of the caster changed by `prepare`, who have 100 HP and IDs from 2.
/// Returns the HP they gained, and what a monster that hates player 2 feels for the caster.
async fn heal_among(
    count: i32,
    prepare: impl Fn(&mut online::Player),
) -> (std::collections::BTreeMap<i32, i64>, f64) {
    let circle = r#"{"Side":"Allies","OthersOnly":true,"Area":{"Radius":125.0,"MaxTargets":5,
        "HpChange":{"Points":100.0}}}"#;
    support_among(circle, count, prepare).await
}

/// [`heal_among`] with another friendly area.
async fn support_among(
    friendly: &str,
    count: i32,
    prepare: impl Fn(&mut online::Player),
) -> (std::collections::BTreeMap<i32, i64>, f64) {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Mutex::new(
        Store::open(&dir.path().join("test.db")).unwrap(),
    ));
    db.lock()
        .create(
            "first",
            &C_CREATE_USER {
                Name: "Alice".into(),
                Class: 6,
                ..Default::default()
            },
        )
        .unwrap();
    std::fs::write(
        dir.path().join("player_skills.json"),
        format!(
            r#"[{{"TemplateId":10107,"SkillId":30730,"SparesEnemies":true,"StageDurationsMs":[300],
                 "Friendly":[{friendly}]}}]"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("rules.json"),
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},"MaxHp":1000,"Spawns":[
            {"ZoneId":5,"X":16260,"Y":1253,"Z":-4410}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog
        .load_gameplay_rules(&dir.path().join("rules.json"))
        .unwrap();
    let catalog = Arc::new(catalog);
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let npcs = crate::npcs::WorldNpcs::default();
    npcs.lock().ensure_space(visit.world_space(), &catalog);
    npcs.lock().provoke_all(2, 1.0);
    visit.visible_npcs = npcs.lock().ids();
    let own_id = visit.character().Id;
    {
        let mut online = visit.online().lock();
        let own = online.players[&own_id].clone();
        for id in 2..2 + count {
            let mut other = own.clone();
            (other.id, other.hp) = (id, 100);
            prepare(&mut other);
            online.players.insert(id, other);
        }
        if online.players[&2].duel.is_some() {
            let opponent = crate::duel::Duel::under_way(2);
            online.players.get_mut(&own_id).unwrap().duel = Some(opponent);
        }
    }
    let (_, [x, y, z]) = visit.location();
    let cast = C_START_SKILL {
        SkillId: (1 << 28) | 30_730,
        X: x,
        Y: y,
        Z: z,
        ..Default::default()
    };
    crate::combat::dispatch(
        db.clone(),
        catalog.clone(),
        npcs.clone(),
        &mut visit,
        opcode::C_START_SKILL,
        &cast.encode().unwrap(),
    )
    .await
    .unwrap();
    // What follows a strike comes with the next tick.
    for _ in 0..2 {
        crate::combat::tick(db.clone(), catalog.clone(), npcs.clone(), &mut visit, None)
            .await
            .unwrap();
    }
    let online = visit.online().lock();
    let gained = online
        .players
        .values()
        .filter(|player| player.id != own_id)
        .map(|player| (player.id, player.hp - 100))
        .filter(|&(_, gained)| gained != 0)
        .collect();
    let hatred = npcs.lock().hatred(own_id);
    (gained, hatred)
}

#[tokio::test]
async fn a_heal_reaches_only_living_allies_in_the_same_place() {
    let (gained, hatred) = heal_among(7, |player| match player.id {
        3 => player.zone = 6,
        4 => player.x += 200.0,
        // On a Pegasus.
        8 => player.flying = true,
        6 => (player.x, player.y) = (player.x + 90.0, player.y + 90.0),
        // Two near one another, one of them close to full HP.
        7 => player.hp = player.max_hp - 10,
        _ => {}
    })
    .await;
    let healed: Vec<i32> = gained.keys().copied().filter(|&id| id != 7).collect();
    // 6 stands on the edge.
    assert_eq!(healed, [2, 5, 6]);
    assert!(
        gained
            .values()
            .take(1)
            .all(|&gained| [100, 150].contains(&gained))
    );
    // Healing Circle VII has a fixed amount for each it reaches, and the monster hates one of
    // them. It turns to the healer, which adds 99.
    assert_eq!(hatred, 12_163.0 + 99.0);
}

#[tokio::test(start_paused = true)]
async fn a_heal_after_a_hit_needs_an_enemy_and_lies_around_it() {
    let after = |offset: f32| {
        format!(
            r#"{{"TargetingId":1,"AfterHit":1,"Side":"Allies","OthersOnly":true,
                "Area":{{"Radius":50.0,"MaxTargets":5,"HpChange":{{"Points":100.0}}}},
                "Strikes":[{{"Area":{{"Radius":60.0,"Offset":{offset},"MaxTargets":1}}}}]}}"#
        )
    };
    let aside = |player: &mut online::Player| {
        if player.id == 3 {
            player.x += 90.0;
        }
    };
    let (gained, _) = support_among(&after(0.0), 2, aside).await;
    assert_eq!(gained.keys().copied().collect::<Vec<_>>(), [2]);
    let (gained, _) = support_among(&after(300.0), 2, aside).await;
    assert!(gained.is_empty(), "{gained:?}");
}

#[tokio::test]
async fn passivities_of_healer_and_healed_count_in_heals() {
    // 110 of the healed adds half, 50 points or 75 of a critical heal.
    let (gained, _) = heal_among(1, |player| player.incoming_stats.healing_share = 0.5).await;
    assert!([150, 225].contains(&gained[&2]), "{gained:?}");

    let dir = tempfile::tempdir().unwrap();
    let grant = |id: i32| {
        format!(r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":false,"Race":-1,"Gender":-1}}"#)
    };
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    write(
        "class_skills.json",
        &format!(r#"{{"0":[{}]}}"#, [1, 2, 3].map(grant).join(",")),
    );
    write(
        "passivities.json",
        r#"[{"Id":1,"Type":168,"Method":2,"Value":1000.0,"Condition":0},
            {"Id":2,"Type":169,"Method":3,"Value":1.2,"Condition":25,"SkillCategory":31},
            {"Id":3,"Type":110,"Method":3,"Value":1.5,"Condition":15}]"#,
    );
    let (_, mut visit) = entered_with(
        &dir,
        &Default::default(),
        r#"[{"Id":4,"DurationMs":5000,"IsBuff":true,
             "Ticks":[{"Resource":"Hp","IntervalMs":1000,"Value":10.0,"Percent":false}]}]"#,
    )
    .await;
    // 169 raises the heal power of the skills it names.
    let powers = [&[31][..], &[7]].map(|categories| visit.healer(categories).heal_power);
    assert!((powers[0] - 1_200.0).abs() < 0.01 && (powers[1] - 1_000.0).abs() < 0.01);
    assert!((visit.incoming_stats().healing_share - 0.5).abs() < 1e-6);
    // The same share counts in what an ally's skill heals over time.
    let own = visit.character().Id;
    let potency = Default::default();
    visit
        .receive_support(4, 5_000, Vec::new(), potency)
        .unwrap();
    visit.online().lock().players.get_mut(&own).unwrap().hp = 1;
    for due in visit.abnormalities.ticks.values_mut() {
        *due = tokio::time::Instant::now();
    }
    visit.expire_abnormalities().unwrap();
    assert_eq!(visit.vitals().hp, 1 + 15);
}

#[tokio::test]
async fn healing_over_time_grows_with_its_healer() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(
        &dir,
        &Default::default(),
        r#"[{"Id":801400,"DurationMs":5000,"IsBuff":true,
             "Ticks":[{"Resource":"Hp","IntervalMs":1000,"Value":10.0,"Percent":false,
                       "Limits":[0.0,180.0]}],
             "Companions":[{"AbnormalityId":2,"EndsWithOwner":true}]},
            {"Id":2,"DurationMs":5000,"IsBuff":true,
             "Ticks":[{"Resource":"Hp","IntervalMs":1000,"Value":1.0,"Percent":false}]}]"#,
    )
    .await;
    let mut gains = |factor: Option<f64>| {
        match factor {
            Some(healer) => {
                let potency = crate::world::Potency {
                    healer,
                    ..Default::default()
                };
                visit.receive_support(801_400, 5_000, Vec::new(), potency)
            }
            None => visit.apply_abnormality(801_400, 5_000),
        }
        .unwrap();
        let own = visit.character().Id;
        visit.online().lock().players.get_mut(&own).unwrap().hp = 1;
        for due in visit.abnormalities.ticks.values_mut() {
            *due = tokio::time::Instant::now();
        }
        visit.expire_abnormalities().unwrap();
        visit.vitals().hp - 1
    };
    // Its companion keeps its own value.
    assert_eq!(gains(Some(2.6)), 26 + 1);
    // No healer goes beyond the limit.
    assert_eq!(gains(Some(30.0)), 180 + 1);
    // Whoever gave it last counts.
    assert_eq!(gains(None), 10 + 1);
}

#[tokio::test]
async fn help_is_hated_even_when_it_heals_nothing_but_not_from_afar() {
    let (gained, hatred) = heal_among(1, |player| player.hp = player.max_hp).await;
    // Only the test's own count from 100 HP shows here.
    assert!(gained[&2] > 100);
    assert_eq!(hatred, 12_163.0 + 99.0);

    let dir = tempfile::tempdir().unwrap();
    let rules = dir.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},"MaxHp":1000,"Spawns":[
            {"ZoneId":5,"X":0,"Y":0,"Z":0}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut npcs = crate::npcs::NpcRegistry::default();
    let space = crate::npcs::WorldSpace::Shared(5);
    npcs.ensure_space(space, &Arc::new(catalog));
    npcs.provoke_all(2, 1_000.0);
    // The helped player is too far away, then somebody the monster does not know.
    npcs.record_support_aggro(space, 1, (2, [1_501.0, 0.0, 0.0]), 100.0);
    npcs.record_support_aggro(space, 1, (3, [0.0; 3]), 100.0);
    assert_eq!(npcs.hatred(1), 0.0);
    npcs.record_support_aggro(space, 1, (2, [1_499.0, 0.0, 0.0]), 100.0);
    assert_eq!(npcs.hatred(1), 100.0);
}

#[tokio::test]
async fn a_blocked_recovery_keeps_gains_away_but_no_losses() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (_, mut visit) = entered_with(
        &dir,
        &players,
        r#"[{"Id":1,"DurationMs":60000,"SkillEffects":[{"Type":202,"Method":1,"Value":0.0}]},
            {"Id":2,"DurationMs":60000,"SkillEffects":[{"Type":202,"Method":2,"Value":0.0}]},
            {"Id":3,"DurationMs":60000,"IsBuff":true,"Ticks":[
              {"Resource":"Hp","IntervalMs":100,"Value":30.0,"Percent":false}]},
            {"Id":4,"DurationMs":60000,"Ticks":[
              {"Resource":"Hp","IntervalMs":100,"Value":-10.0,"Percent":false}]}]"#,
    )
    .await;
    let set = |hp: i64, mp: i32| {
        let mut online = players.lock();
        let player = online.players.get_mut(&1).unwrap();
        (player.hp, player.mp) = (hp, mp);
    };
    let give = |vitals: &mut crate::vitals::Vitals| {
        vitals.hp += 50;
        vitals.mp += 20;
    };
    visit.apply_abnormality(1, 60_000).unwrap();
    set(100, 10);
    visit.change_vitals(give).unwrap();
    assert_eq!((visit.vitals().hp, visit.vitals().mp), (100, 30));
    let restored = players.lock().players.get_mut(&1).unwrap().restore(50, 20);
    assert_eq!(restored, (0, 20));
    visit.apply_abnormality(2, 60_000).unwrap();
    set(100, 10);
    visit.change_vitals(give).unwrap();
    assert_eq!((visit.vitals().hp, visit.vitals().mp), (100, 10));
    visit.change_vitals(|vitals| vitals.hp -= 30).unwrap();
    assert_eq!(visit.vitals().hp, 70);
    // A gain does not make up for a loss at the same time.
    visit.apply_abnormality(3, 60_000).unwrap();
    visit.apply_abnormality(4, 60_000).unwrap();
    set(100, 10);
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    visit.expire_abnormalities().unwrap();
    let hp = visit.vitals().hp;
    assert!(hp < 100 && hp % 10 == 0, "{hp}");
    visit.end_abnormalities(|_| true).unwrap();
    set(70, 10);
    visit.change_vitals(give).unwrap();
    assert_eq!((visit.vitals().hp, visit.vitals().mp), (120, 30));
}

#[tokio::test]
async fn the_dead_stay_dead_and_a_duel_opponent_is_no_ally() {
    let (gained, _) = heal_among(2, |player| {
        if player.id == 2 {
            player.duel = Some(crate::duel::Duel::under_way(1));
        }
    })
    .await;
    assert_eq!(gained.keys().copied().collect::<Vec<_>>(), [3]);
    let (gained, hatred) = heal_among(1, |player| player.hp = 0).await;
    assert_eq!((gained.get(&2), hatred), (Some(&-100), 0.0));
}

#[tokio::test]
async fn those_with_the_fewest_hp_are_healed_first() {
    let (gained, _) = heal_among(7, |player| player.hp = 109 - i64::from(player.id)).await;
    let healed: Vec<i32> = gained
        .iter()
        .filter(|&(&id, &gained)| gained > 9 - i64::from(id))
        .map(|(&id, _)| id)
        .collect();
    assert_eq!(healed, [4, 5, 6, 7, 8]);
}

/// Every class with everything it can learn: the server lets it start each skill of its list and
/// whatever one of these leads to, and none of the skills nobody learns.
#[tokio::test]
#[ignore = "requires a local GF catalog"]
async fn every_class_may_start_all_its_skills() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
    });
    let catalog = Arc::new(RuntimeCatalog::load(&path).unwrap());
    let free = [
        (4, 150_200),
        (1, 140_200),
        (2, 110_200),
        (7, 190_200),
        (5, 130_100),
        (6, 240_200),
        (7, 423_120),
    ];
    let mut variants = 0;
    for class in 0..13 {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Mutex::new(
            Store::open(&dir.path().join("test.db")).unwrap(),
        ));
        let (race, gender) = match class {
            8 | 11 => (4, 1),
            9 => (2, 1),
            _ => (0, i32::from(class == 12)),
        };
        db.lock()
            .create(
                "first",
                &C_CREATE_USER {
                    Name: "Alice".into(),
                    Class: class,
                    Race: race,
                    Gender: gender,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut visit = select_first(&db, Default::default())
            .await
            .unwrap()
            .unwrap();
        visit.state.character.Level = 70;
        let mut learned = catalog.granted_skills(class, 70, visit.template_id(), race, gender);
        for skill in catalog.learnable_skills(class, race, gender) {
            db.lock().learn_skill(1, skill.skill_id).unwrap();
            learned.push((skill.skill_id, skill.is_active));
        }
        let mut checked = 0;
        for (id, active) in tera_datacenter::current_ranks(learned) {
            if !active {
                continue;
            }
            let id = id as u32;
            let mut wanted = vec![id];
            if let Some(skill) = catalog.combat.player_skill(visit.template_id(), id) {
                wanted.extend(skill.connections.iter().map(|rule| rule.skill_id));
                wanted.extend([skill.next_skill_id, skill.redirect_skill_id]);
                wanted.extend(&skill.opens);
            }
            for id in wanted.into_iter().filter(|&id| id != 0) {
                let may =
                    crate::quests::skills::may_start(db.clone(), &catalog, &mut visit, id).await;
                assert!(may.unwrap(), "class {class}, skill {id}");
                checked += 1;
            }
        }
        println!("class {class}: {checked} skills");
        assert!(checked > 20, "class {class}: {checked}");
        for (_, id) in free.iter().filter(|(owner, _)| *owner == class) {
            let may = crate::quests::skills::may_start(db.clone(), &catalog, &mut visit, *id).await;
            assert!(!may.unwrap(), "class {class}, skill {id}");
        }
        // An option of skill polishing opens the skills it brings, and only as long as it is on.
        visit.catalog = catalog.clone();
        for polishing in catalog.class_polishings(class).filter(|it| it.option) {
            for effect in &polishing.effects {
                let brought = effect.passivities.iter();
                let brought: Vec<u32> = brought
                    .filter_map(|&id| catalog.replacement_skill(id))
                    .collect();
                for on in [false, true] {
                    let option = tera_database::PolishingPurchase {
                        polishing: polishing.id,
                        effect: effect.id,
                        option: true,
                        price: 0,
                        materials: &[],
                    };
                    if on {
                        db.lock().buy_polishing(1, &option, |_| true).unwrap();
                    }
                    visit.refresh_stat_inputs().await.unwrap();
                    crate::quests::skills::skills(db.clone(), catalog.clone(), &mut visit)
                        .await
                        .unwrap();
                    for &id in &brought {
                        let may =
                            crate::quests::skills::may_start(db.clone(), &catalog, &mut visit, id);
                        assert_eq!(may.await.unwrap(), on, "class {class}, skill {id}");
                        assert_eq!(catalog.learn_level(visit.template_id(), id), None);
                        variants += 1;
                    }
                }
            }
        }
    }
    assert_eq!(variants, 2 * 73);
}

#[test]
fn two_heals_at_once_add_up_and_stop_at_the_maximum() {
    let mut player = crate::npcs::bench_player(1, 5);
    (player.hp, player.max_hp) = (10, 100);
    (player.mp, player.max_mp) = (95, 100);
    assert_eq!(player.restore(40, 0), (40, 0));
    assert_eq!(player.restore(70, 10), (50, 5));
    assert_eq!((player.hp, player.mp), (100, 100));
}

#[tokio::test]
async fn strength_and_links_count_in_the_own_sheet_and_for_the_hits_of_others() {
    use crate::stat_sheet::{Stat, StatSheet, linked_stats};
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(
        &dir,
        &Default::default(),
        r#"[{"Id":1,"DurationMs":60000,"StatEffects":[{"Type":1003,"Method":2,"Value":-1000.0,
              "StatLink":{"SourceType":1003,"Ratio":-0.2}}]}]"#,
    )
    .await;
    let mut lancer = StatSheet::default();
    lancer.set(Stat::PhysicalDefence, 100_000.0);
    for (strength, cut) in [(1.5, -21_500.0), (1.0, -21_000.0)] {
        let potency = crate::world::Potency {
            strength,
            ..Default::default()
        };
        let links = linked_stats(visit.catalog.abnormality_stat_effects(1), || lancer);
        visit
            .receive_abnormality(1, 60_000, potency, links)
            .unwrap();
        for sheet in [visit.stat_sheet(), visit.incoming_stats().sheet()] {
            assert_eq!(sheet.get(Stat::PhysicalDefence).round(), cut);
        }
    }
}

#[tokio::test]
async fn a_passivity_goes_on_resting_after_a_new_login() {
    // Kaia's Soul rests for 60 s, a Berserker passive for 100 ms.
    const KAIA: i32 = 5_012_237;
    const BRIEF: i32 = 14_070;
    let dir = tempfile::tempdir().unwrap();
    let (db, mut visit) = entered_with(&dir, &Default::default(), "[]").await;
    assert!(visit.combat.passivity_works(KAIA) && visit.combat.passivity_works(BRIEF));
    assert!(!visit.combat.passivity_works(KAIA));
    drop(visit);
    let saved = db.lock().passivity_cooldowns(1).unwrap();
    let kaia = saved.iter().find(|(id, _)| *id == KAIA).unwrap();
    assert!((50_000..=60_000).contains(&kaia.1), "{saved:?}");
    db.lock()
        .save_passivity_cooldowns(1, &[*kaia, (BRIEF, 0)])
        .unwrap();

    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    assert!(!visit.combat.passivity_works(KAIA));
    assert!(visit.combat.passivity_works(BRIEF));
    // Leaving without having entered keeps what was saved.
    drop(visit);
    assert_eq!(db.lock().passivity_cooldowns(1).unwrap()[1], *kaia);
}

#[tokio::test]
async fn what_comes_with_runemarks_is_not_kept_for_the_next_login() {
    let dir = tempfile::tempdir().unwrap();
    let abnormalities = r#"[{"Id":1,"DurationMs":60000},{"Id":10155200,"DurationMs":60000},
                            {"Id":10155201,"DurationMs":60000}]"#;
    let (_, mut visit) = entered_with(&dir, &Default::default(), abnormalities).await;
    for id in [1, 10_155_200, 10_155_201] {
        visit.apply_abnormality(id, 60_000).unwrap();
    }
    let saved: Vec<_> = visit
        .abnormalities_to_save()
        .iter()
        .map(|it| it.id)
        .collect();
    assert_eq!(saved, [1]);
}

#[tokio::test]
async fn an_ally_ends_a_knockdown() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(&dir, &Default::default(), "[]").await;
    let body = tera_datacenter::BodyReaction {
        npc: false,
        body: 10101,
        motion: 2,
        reaction_id: 1_010_102,
        duration_ms: 60_000,
        front_ms: 100,
        distance: 0.0,
    };
    let arise = tera_assets::cleanse(10_107, 60_100, 1).unwrap();
    assert!(
        crate::combat::cleanse(&mut visit, arise)
            .unwrap()
            .is_empty()
    );
    {
        let mut online = visit.online().lock();
        let player = online.players.get_mut(&1).unwrap();
        let cause = crate::game::reactions::Cause {
            slide: None,
            by: Default::default(),
            id: 7,
            knockdown: true,
            at: [player.x, player.y, player.z],
            heading: player.heading,
            from: [0.0; 3],
            attacker_heading: 0,
            direction: 1,
        };
        let now = tokio::time::Instant::now();
        player.reaction = Some(crate::game::reactions::Reaction::new(&body, &cause, now));
    }
    crate::combat::reacted(&mut visit).unwrap();
    // Skills that take debuffs off leave it down.
    let circle = tera_assets::cleanse(10_107, 100_100, 1).unwrap();
    assert!(
        crate::combat::cleanse(&mut visit, circle)
            .unwrap()
            .is_empty()
    );
    assert!(visit.reacting().is_some());
    let frames = crate::combat::cleanse(&mut visit, arise).unwrap();
    assert_eq!(S_ACTION_END::decode(&frames[0]).unwrap().Type, 8);
    assert!(visit.reacting().is_none());
}

const AURAS: &str = r#"[
    {"Id":1,"DurationMs":31536000000,"IsBuff":true,"Infinite":true,"KeptOnDeath":true,
     "Auras":[{"AbnormalityId":2,"Radius":0.0,"Interval":1,"Own":true}]},
    {"Id":2,"DurationMs":31536000000,"IsBuff":true,"Infinite":true}]"#;

#[tokio::test]
async fn the_dead_do_not_look_around_with_their_auras() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(&dir, &Default::default(), AURAS).await;
    visit.apply_abnormality(1, 60_000_000).unwrap();
    let second = std::time::Duration::from_millis(1_050);
    tokio::time::sleep(second).await;
    visit.expire_abnormalities().unwrap();
    assert_eq!(carried(&visit), [1, 2]);

    let full = visit.vitals();
    visit
        .apply_vitals(crate::vitals::Vitals { hp: 0, ..full })
        .unwrap();
    visit.show_death().unwrap();
    assert_eq!(carried(&visit), [1]);
    tokio::time::sleep(second).await;
    visit.expire_abnormalities().unwrap();
    // The session sleeps until the next deadline: one in the past would keep it awake for good.
    let now = tokio::time::Instant::now();
    assert!(visit.abnormality_deadline().is_none_or(|due| due > now));
    visit.apply_vitals(full).unwrap();
    visit.expire_abnormalities().unwrap();
    assert_eq!(carried(&visit), [1, 2]);
    assert!(visit.abnormality_deadline().unwrap() > now);
}

#[tokio::test]
async fn an_aura_effect_lasts_as_long_as_somebody_gives_it() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(&dir, &Default::default(), AURAS).await;
    let lasts = std::time::Duration::from_millis(300);
    let second = std::time::Duration::from_millis(1_050);
    let stand_in = |visit: &mut Visit, holder| {
        visit
            .receive_aura(holder, 2, Some(lasts), Vec::new())
            .unwrap()
    };
    stand_in(&mut visit, 8);
    stand_in(&mut visit, 9);
    visit.aura_gone(8, 2).unwrap();
    assert_eq!(carried(&visit), [2], "the other one goes on");
    visit.aura_gone(9, 2).unwrap();
    assert!(carried(&visit).is_empty());

    // Its end got lost on the way.
    stand_in(&mut visit, 9);
    tokio::time::sleep(lasts).await;
    visit.expire_abnormalities().unwrap();
    assert!(carried(&visit).is_empty());

    // The character's own aura gives the same.
    visit.apply_abnormality(1, 60_000_000).unwrap();
    tokio::time::sleep(second).await;
    visit.expire_abnormalities().unwrap();
    stand_in(&mut visit, 9);
    visit.end_abnormalities(|id| id == 1).unwrap();
    assert_eq!(carried(&visit), [2]);

    // Nobody hears of its end between two zones.
    let here = visit.location().0;
    let frames = visit.teleport_to(here, [0.0; 3], 0).unwrap();
    let ended = frames
        .iter()
        .filter(|frame| tera_protocol::field_u16(frame, 2).unwrap() == opcode::S_ABNORMALITY_END);
    assert_eq!(ended.count(), 1);
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    assert!(carried(&visit).is_empty());
}

#[tokio::test]
async fn party_experience_on_its_way_survives_a_logout() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let mailbox = visit.online().lock().players[&1].work_mailbox.clone();
    for exp in [500, 700] {
        let gained = online::WorkEvent::PolishingExp(exp);
        assert!(mailbox.try_send(gained).is_ok());
    }
    visit.close(crate::party::Departure::Meant).await;
    assert_eq!(db.lock().skill_polishing(1).unwrap().exp, 1_200);
}

#[tokio::test]
async fn cards_join_the_scrolls_for_polishing_experience() {
    use tera_assets::effects::AbnormalityEffectType::{EpExp, PolishingExp};
    let dir = tempfile::tempdir().unwrap();
    for (file, text) in [
        (
            "abnormalities.json",
            r#"[{"Id":999,"Kind":1,"DurationMs":60000,"IsBuff":true,
                "TooltipValues":[{"EffectType":47,"Value":2.0},{"EffectType":289,"Value":2.0}]}]"#,
        ),
        (
            "passivities.json",
            r#"[{"Id":7,"Type":47,"Method":3,"Value":1.01,"Condition":0},
                {"Id":8,"Type":47,"Method":3,"Value":1.02,"Condition":0}]"#,
        ),
    ] {
        std::fs::write(dir.path().join(file), text).unwrap();
    }
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let selected = select_first(&db, Default::default()).await;
    let mut visit = selected.unwrap().unwrap();
    visit.catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    visit.stat_inputs.card_passives = vec![7, 8];
    assert_eq!(visit.boosted(10_000, PolishingExp), 10_300);
    // The scroll doubles the experience alone, not what the cards add.
    visit.apply_abnormality(999, 60_000).unwrap();
    assert_eq!(visit.boosted(10_000, PolishingExp), 20_300);
    assert_eq!(visit.boosted(10_000, EpExp), 20_000, "no card for this");
}

#[tokio::test]
async fn a_mana_barrier_takes_damage_after_the_shield_and_ends_when_it_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("abnormalities.json"),
        r#"[{"Id":503081,"DurationMs":5000,"IsBuff":true,"Kind":1,
             "Barrier":{"Pool":40000,"MpRate":0.02}},
            {"Id":600900,"DurationMs":5000,"IsBuff":true,"Kind":2,"Shield":1000}]"#,
    )
    .unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    let selected = select_first(&db, Default::default()).await;
    let mut visit = selected.unwrap().unwrap();
    visit.catalog = catalog;
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    for id in [503_081, 600_900] {
        visit.apply_abnormality(id, 5_000).unwrap();
    }
    let players = visit.online().clone();
    let full = {
        let mut online = players.lock();
        let player = online.players.get_mut(&1).unwrap();
        (player.mp, player.max_mp) = (2_000, 2_000);
        player.mp
    };
    let strike = |damage| {
        let mut online = players.lock();
        let player = online.players.get_mut(&1).unwrap();
        (player.absorb(damage), player.mp)
    };
    assert_eq!(strike(11_000), (11_000, full - 200));
    visit.shield_broken().unwrap();
    visit.barrier_broken().unwrap();
    assert!(
        visit.abnormalities.active.contains_key(&503_081),
        "only one pool is empty"
    );
    assert_eq!(strike(50_000), (30_000, full - 800));
    visit.barrier_broken().unwrap();
    assert!(!visit.abnormalities.active.contains_key(&503_081));
    assert_eq!(strike(100), (0, full - 800));
}

/// Every passive skill that somebody has to learn, one at a time: what it changes stays within
/// reason. Prints the list.
#[tokio::test]
#[ignore = "requires a local GF catalog"]
async fn no_learned_passive_changes_a_character_beyond_reason() {
    use crate::stat_sheet::Stat;
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
    });
    let catalog = Arc::new(RuntimeCatalog::load(&path).unwrap());
    const SHEET: [(Stat, &str); 19] = [
        (Stat::MaxHp, "HP"),
        (Stat::MaxMp, "MP"),
        (Stat::Power, "power"),
        (Stat::Endurance, "endurance"),
        (Stat::CritFactor, "crit factor"),
        (Stat::CritResist, "crit resist"),
        (Stat::Impact, "impact"),
        (Stat::Balance, "balance"),
        (Stat::AttackSpeed, "attack speed"),
        (Stat::RunSpeed, "run speed"),
        (Stat::PeaceSpeed, "peace speed"),
        (Stat::CombatSpeed, "combat speed"),
        (Stat::CritPower, "crit power"),
        (Stat::PhysicalAttack, "physical attack"),
        (Stat::MagicalAttack, "magical attack"),
        (Stat::PhysicalDefence, "physical defence"),
        (Stat::MagicalDefence, "magical defence"),
        (Stat::PhysicalPiercing, "physical piercing"),
        (Stat::PhysicalIgnoreDefence, "physical ignore"),
    ];
    let mut checked = 0;
    for class in 0..13 {
        let dir = tempfile::tempdir().unwrap();
        let db = test_store(&dir.path().join("test.db"));
        let mut visit = select_first(&db, Default::default())
            .await
            .unwrap()
            .unwrap();
        (visit.state.character.Class, visit.state.character.Level) = (class, 70);
        visit.catalog = catalog.clone();
        let categories: std::collections::BTreeSet<Vec<i32>> = catalog
            .learnable_skills(class, 0, 0)
            .iter()
            .chain(&catalog.learnable_skills(class, 4, 1))
            .filter_map(|skill| {
                let id = skill.skill_id as u32;
                [visit.template_id(), 11_001 + class as u32]
                    .into_iter()
                    .find_map(|template| catalog.combat.player_skill(template, id))
            })
            .map(|skill| skill.categories.clone())
            .collect();
        visit.stat_inputs.learned = Vec::new();
        let before = visit.base_stat_sheet();
        let known = visit.active_passivity_ids();
        for skill in catalog.learnable_skills(class, 0, 0) {
            if skill.is_active {
                continue;
            }
            checked += 1;
            visit.stat_inputs.learned = vec![skill.skill_id];
            let sheet = visit.base_stat_sheet();
            let mut found = Vec::new();
            for (stat, name) in SHEET {
                let (was, is) = (before.get(stat), sheet.get(stat));
                if was != is {
                    assert!(
                        was <= 0.0
                            || (0.9..=1.35).contains(&(is / was))
                            || (is - was).abs() <= 20.0,
                        "class {class}, {}: {name} {was} to {is}",
                        skill.skill_id
                    );
                    found.push(format!("{name} {was} to {is}"));
                }
            }
            let ids = visit.active_passivity_ids();
            let new: Vec<_> = ids.iter().filter(|id| !known.contains(id)).collect();
            for passive in new
                .iter()
                .filter_map(|&&id| catalog.conditional_passive(id))
            {
                found.push(format!("{passive:?}"));
            }
            for categories in &categories {
                let costs = visit.skill_costs(categories);
                let speed = catalog.passive_skill_speed(&ids, categories);
                assert!((0.5..=1.0).contains(&costs.cooldown), "{}", skill.skill_id);
                assert!((0.8..=1.35).contains(&speed), "{}", skill.skill_id);
                if costs.stamina != 0 {
                    found.push(format!(
                        "{:?}: stamina {}",
                        categories.first(),
                        costs.stamina
                    ));
                }
                for cut in catalog.passive_cooldown_cuts(&ids, categories) {
                    let from = categories.first();
                    found.push(format!(
                        "{from:?}: -{} ms of {}",
                        cut.milliseconds, cut.category
                    ));
                }
                let resets = catalog.passive_cooldown_reset_categories(&ids, categories);
                if !resets.is_empty() {
                    found.push(format!("{:?}: resets {resets:?}", categories.first()));
                }
            }
            found.dedup();
            println!("{class}\t{}\t{}", skill.skill_id, found.join("; "));
        }
    }
    assert!(checked > 80, "{checked}");
}

/// Hammered (10153140) stacks three times.
#[tokio::test]
async fn a_monster_takes_marks_off_a_player() {
    use tera_assets::Removal;
    let dir = tempfile::tempdir().unwrap();
    let (_, mut visit) = entered_with(
        &dir,
        &Default::default(),
        r#"[{"Id":1,"DurationMs":60000,"Kind":7,"Level":5},{"Id":2,"DurationMs":60000,"Kind":8},
            {"Id":10153140,"DurationMs":60000,"Kind":9}]"#,
    )
    .await;
    for id in [1, 2, 10_153_140, 10_153_140] {
        visit.apply_abnormality(id, 60_000).unwrap();
    }
    let kind = |level| Removal::Kind { kind: 7, level };
    assert!(visit.apply_removal(kind(4)).unwrap().is_empty());
    let gone = visit.apply_removal(kind(5)).unwrap();
    assert_eq!(S_ABNORMALITY_END::decode(&gone[0]).unwrap().Id, 1);
    visit.apply_removal(Removal::Whole(2)).unwrap();
    assert_eq!(carried(&visit), [10_153_140]);
    let less = visit.apply_removal(Removal::Stack(10_153_140)).unwrap();
    let left = S_ABNORMALITY_REFRESH::decode(&less[0]).unwrap();
    assert_eq!((left.Id, left.Stacks), (10_153_140, 1));
    visit.apply_removal(Removal::Stack(10_153_140)).unwrap();
    assert!(carried(&visit).is_empty());
}

/// Abnormality 2105 ends after a loss of 49,800 HP, 501300 after 2% of the maximum.
#[tokio::test]
async fn damage_ends_a_root_of_a_player() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (_, mut visit) = entered_with(
        &dir,
        &players,
        r#"[{"Id":2105,"DurationMs":60000},{"Id":501300,"DurationMs":60000},
            {"Id":2,"DurationMs":60000,
             "Ticks":[{"Resource":"Hp","IntervalMs":2000,"Value":-1.0,"Percent":false}]}]"#,
    )
    .await;
    for id in [2_105, 501_300] {
        visit.apply_abnormality(id, 60_000).unwrap();
    }
    let max_hp = players.lock().players[&1].abnormality_damage[&501_300].max_hp;
    let limit = (max_hp as f64 * 0.02).ceil() as i64;
    players
        .lock()
        .players
        .get_mut(&1)
        .unwrap()
        .suffer(limit - 1);
    // A refresh does not start the count anew.
    visit.apply_abnormality(501_300, 60_000).unwrap();
    assert!(visit.wear_off().unwrap().is_empty());

    // Periodic damage counts as well.
    visit.apply_abnormality(2, 60_000).unwrap();
    for due in visit.abnormalities.ticks.values_mut() {
        *due = tokio::time::Instant::now();
    }
    visit.expire_abnormalities().unwrap();
    let ended = visit.wear_off().unwrap();
    assert_eq!(S_ABNORMALITY_END::decode(&ended[0]).unwrap().Id, 501_300);
    assert_eq!(carried(&visit), [2, 2_105]);
}

#[tokio::test]
async fn a_session_looks_for_ended_lifetimes_every_ten_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let (db, mut visit) = entered_with(&dir, &Default::default(), "[]").await;
    for _ in 0..2 {
        let before = tokio::time::Instant::now();
        crate::inventory::lifetimes::tick(db.clone(), Arc::default(), &mut visit)
            .await
            .unwrap();
        let after = tokio::time::Instant::now();
        let look = std::time::Duration::from_secs(10);
        assert!((before + look..=after + look).contains(&visit.lifetimes.deadline()));
    }
}

#[tokio::test]
async fn an_item_that_ends_in_a_fight_stays_until_the_fight_is_over() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (db, mut visit) = entered_with(&dir, &players, "[]").await;
    rusqlite::Connection::open(dir.path().join("test.db"))
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,10001,0,0,1);
             INSERT INTO item_ends VALUES (100,1);",
        )
        .unwrap();
    let held = || {
        let bag = tera_database::Container::Inventory;
        db.lock().items(1, bag).unwrap().len()
    };
    assert!(crate::handlers::guild::skills::may_be_summoned(&visit));
    // Nor does it call anybody to or from its own copy of a map.
    let copy = (visit.location().0, crate::party::CopyId::private(1));
    players.lock().instances.insert(1, copy);
    assert!(!crate::handlers::guild::skills::may_be_summoned(&visit));
    players.lock().instances.remove(&1);
    let struck = Some(tokio::time::Instant::now());
    players.lock().players.get_mut(&1).unwrap().pve_damaged_at = struck;
    let npcs = crate::npcs::WorldNpcs::default();
    crate::combat::tick(db.clone(), Arc::default(), npcs, &mut visit, None)
        .await
        .unwrap();
    assert!(visit.combat.in_combat());
    // The guild master calls nobody out of a fight.
    assert!(!crate::handlers::guild::skills::may_be_summoned(&visit));
    crate::inventory::lifetimes::tick(db.clone(), Arc::default(), &mut visit)
        .await
        .unwrap();
    assert_eq!(held(), 1);
    // It looks again soon, not only after ten seconds.
    let soon = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
    assert!(visit.lifetimes.deadline() <= soon);
    crate::combat::leave_fight(&mut visit).unwrap();
    crate::inventory::lifetimes::tick(db.clone(), Arc::default(), &mut visit)
        .await
        .unwrap();
    assert_eq!(held(), 0);
}

#[tokio::test]
async fn a_flight_reports_its_time_every_three_seconds_and_at_its_end() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("flight_paths.json"),
        r#"[{"Id":1,"Stages":[{"Continent":5,"Heading":0,"Steps":[
              {"TimeMs":0,"Xyz":[16290.0,1253.0,-4400.0]},
              {"TimeMs":5000,"Xyz":[17290.0,1253.0,-4400.0]}]}]}]"#,
    )
    .unwrap();
    let (_db, mut visit) = entered_with(&dir, &Default::default(), "[]").await;
    let catalog = visit.catalog.clone();
    visit.take_off(crate::world::Flight {
        path: 1,
        pegasus: 1,
        stage: 0,
        started: None,
        next_sync: None,
        landing: (5, [17290.0, 1253.0, -4400.0], 0),
    });
    crate::handlers::travel::pegasus::begin_stage(&catalog, &mut visit).unwrap();
    let started = visit.flight.unwrap().started.unwrap();
    let seconds = std::time::Duration::from_secs;
    assert_eq!(visit.flight_deadline(), Some(started + seconds(3)));
    // Three seconds later the next report would come after the landing.
    let earlier = started - seconds(3);
    visit.flight.as_mut().unwrap().started = Some(earlier);
    let progress = crate::handlers::travel::pegasus::tick(&catalog, &mut visit).unwrap();
    assert!(!progress.landed);
    assert_eq!(visit.flight_deadline(), Some(earlier + seconds(5)));
}

#[tokio::test]
async fn a_box_without_a_window_waits_for_a_running_skill() {
    const BOON_BOX: u32 = 97_010;
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let boxes = format!(r#"[{{"Id":{BOON_BOX},"Kind":"Direct"}}]"#);
    std::fs::write(dir.path().join("boxes.json"), boxes).unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    let players = online::Players::default();
    let mut visit = select_first(&db, players).await.unwrap().unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let owner = visit.character().Id;
    for _ in 0..2 {
        let given = db.lock().grant_loot(owner, BOON_BOX, 1, 0).unwrap();
        assert!(given.is_some());
    }
    let left = || {
        let bag = db.lock().items(owner, tera_database::Container::Inventory);
        let bag = bag.unwrap();
        bag.iter().filter(|held| held.template == BOON_BOX).count()
    };
    let open = crate::handlers::boxes::use_item;
    let opened = open(db.clone(), catalog.clone(), &mut visit, BOON_BOX, None).await;
    assert!(opened.unwrap().is_some() && left() == 1);

    crate::combat::play_item_skill(&mut visit, 60_401_100).unwrap();
    let skill = visit.combat.active_skill_id();
    let refused = open(db.clone(), catalog, &mut visit, BOON_BOX, None).await;
    let busy = crate::social::system_message("SMT_BATTLE_CANT_USE_ITEM_THIS_STATUS", &[]);
    assert_eq!(refused.unwrap(), Some(busy.unwrap()));
    assert!(skill.is_some() && visit.combat.active_skill_id() == skill);
    assert_eq!(left(), 1);
}

#[tokio::test]
async fn passives_draw_piercing_from_critical_power_but_never_take_any() {
    use crate::stat_sheet::Stat;
    let temp = tempfile::tempdir().unwrap();
    // Shrieking Arrow asks for more than the 2.0 of the class; Strong Blade takes 4% of the
    // physical attack. The other two raise what they draw on.
    std::fs::write(
        temp.path().join("passivities.json"),
        r#"[{"Id":16026,"Type":1007,"Method":2,"Value":-5000.0,"Condition":25},
            {"Id":13062,"Type":1009,"Method":2,"Value":0.1,"Condition":0},
            {"Id":900,"Type":1005,"Method":2,"Value":0.5,"Condition":0},
            {"Id":901,"Type":1001,"Method":2,"Value":1000.0,"Condition":0}]"#,
    )
    .unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let mut with = |passives: &[i32]| {
        visit.stat_inputs.passives = passives.to_vec();
        let (sheet, strike) = (visit.stat_sheet(), visit.strike_sheet(&[]));
        [
            sheet.get(Stat::PhysicalPiercing),
            strike.get(Stat::PhysicalPiercing),
            sheet.get(Stat::PhysicalIgnoreDefence),
        ]
        .map(f64::round)
    };
    assert_eq!(with(&[16_026]), [0.0; 3]);
    // 2,500 x 2.5 - 5,000, with hits alone.
    assert_eq!(with(&[16_026, 900]), [0.0, 1250.0, 0.0]);
    assert_eq!(with(&[13_062, 901]), [0.0, 0.0, 40.0]);
}
