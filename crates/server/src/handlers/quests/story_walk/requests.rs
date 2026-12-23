// SPDX-License-Identifier: AGPL-3.0-only
//! Vanguard requests for plants, from the first pick to the pay.

use tera_datacenter::PayKind;

use super::*;

/// Every request for plants that is handed out: picks what it asks for where the client has it
/// grow, and reports. The report takes all of it.
#[test]
#[ignore = "requires a local GF catalog"]
fn requests_for_plants_can_be_finished() {
    let catalog = load_catalog();
    let gathers = |request: &&tera_datacenter::VanguardRequest| {
        let quest = catalog.quest(request.quest_id).unwrap();
        quest.tasks()[0].kind() == TaskKind::Gather
    };
    let requests: Vec<_> = catalog.open_requests().filter(gathers).cloned().collect();
    assert_eq!(requests.len(), 1, "the others belong to festivals");
    let ways = (
        Arc::new(placements(&catalog)),
        Arc::new((1..10_000).collect::<BTreeSet<i32>>()),
    );
    for request in requests {
        let dir = tempfile::tempdir().unwrap();
        let (catalog, ways) = (catalog.clone(), ways.clone());
        run(async move {
            let (id, quest) = (request.id, request.quest_id);
            let mut walker = Walker::new(catalog.clone(), ways, dir.path(), looks(0)).await;
            let rules = catalog.clone();
            let rules = move |level| crate::handlers::coins::rules(&rules, level);
            walker.db.lock().grow_coins(rules).unwrap();
            walker.reach_level(quest, request.min_level).await;
            let work = &catalog.quest(quest).unwrap().tasks()[0];
            let wanted = work.target_count().unwrap();
            let start = QuestStart {
                id: quest,
                step: work.id,
                target_count: wanted,
            };
            walker.db.lock().accept_quest(1, start).unwrap();
            let place = request.places[0];
            walker
                .go((place.zone_id, [place.x, place.y, place.z]))
                .await
                .unwrap();
            let plant = work.collection_ids().next().unwrap();
            for picked in 1..=wanted {
                walker.gather(plant).await.unwrap();
                let row = walker.row(quest).unwrap();
                assert_eq!(row.step != work.id, picked == wanted, "{id}: {picked}");
            }
            let item = work.granted_items[0];
            assert_eq!(walker.holds(item.item_id), i64::from(item.amount), "{id}");
            let money = walker.db.lock().money(1).unwrap();
            let (db, code) = (walker.db.clone(), opcode::C_COMPLETE_DAILY_EVENT);
            let reported = C_COMPLETE_DAILY_EVENT { Request: id }.encode().unwrap();
            let visit = &mut walker.visit;
            let frames =
                crate::handlers::vanguard::dispatch(db, catalog.clone(), visit, code, &reported);
            let frames = frames.await.unwrap();
            assert!(!frames.is_empty(), "{id}");
            walker.read(frames);
            assert!(
                walker.row(quest).is_none_or(|row| row.step == work.id),
                "{id}"
            );
            assert_eq!(walker.holds(item.item_id), 0, "{id}");
            let pay = request.pay.iter().filter(|pay| pay.kind == PayKind::Money);
            let pay: i64 = pay.map(|pay| pay.amount).sum();
            assert_eq!(walker.db.lock().money(1).unwrap(), money + pay, "{id}");
            println!("{id}: {wanted} of plant {plant}");
            assert_eq!(walker.blocks, [""; 0], "{id}");
        });
    }
}
