// SPDX-License-Identifier: AGPL-3.0-only
//! What the quest of level 65 gives a character to wear, and what that opens.

use tera_protocol::wire::Record;

use super::*;

/// "The Well-meaning Barakas" begins by itself and pays with boxes of gear.
const BARAKAS: i32 = 50549;
/// One class for each kind of armour: leather, mail and robe.
const CLASSES: [i32; 3] = [0, 1, 4];

/// What asks for an item level that a character has.
#[derive(Debug, PartialEq)]
struct Open {
    /// Dungeons that let it in, by their entry rules.
    dungeons: Vec<i32>,
    /// Those group matching has for it.
    matched: Vec<i32>,
    /// Vanguard requests it gets, by quest.
    requests: Vec<i32>,
}

fn open(catalog: &RuntimeCatalog, level: i32, item_level: f32) -> Open {
    let rules = tera_assets::dungeon_rules().iter();
    let dungeons = rules
        .filter(|rule| rule.min_level >= 65 && rule.min_level <= level)
        .filter(|rule| rule.min_item_level as f32 <= item_level);
    let matched = catalog.offered_dungeons().filter(|dungeon| {
        dungeon.min_level >= 65
            && (dungeon.min_level..=dungeon.max_level).contains(&level)
            && dungeon.min_item_level <= item_level
    });
    let state = tera_database::RequestState::default();
    let requests = catalog.open_requests();
    let standing = (level, item_level);
    let given =
        crate::game::vanguard::settle(catalog.vanguard(), requests, &state, standing, &[], |_| 0);
    Open {
        dungeons: dungeons.map(|rule| rule.continent_id).collect(),
        matched: matched.map(|dungeon| dungeon.id).collect(),
        requests: given.added,
    }
}

impl Walker {
    /// Opens the box `item` in its window.
    async fn unbox(&mut self, item: u32) {
        let using = C_USE_ITEM {
            ItemId: item,
            ..Default::default()
        };
        self.merge = None;
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let code = opcode::C_USE_ITEM;
        let using = using.encode().unwrap();
        let shown = consumables::dispatch(db, catalog, &mut self.visit, code, &using).await;
        self.read(shown.unwrap().expect("a box"));
        let id = self.merge.take().expect("the window of a box");
        let requests = [
            (
                opcode::C_GACHA_TRY,
                C_GACHA_TRY {
                    ContractId: id,
                    Count: 1,
                }
                .encode(),
            ),
            (
                opcode::C_GACHA_CANCEL,
                C_GACHA_CANCEL { ContractId: id }.encode(),
            ),
        ];
        for (code, request) in requests {
            let (db, catalog) = (self.db.clone(), self.catalog.clone());
            let request = request.unwrap();
            let answer =
                crate::handlers::boxes::dispatch(db, catalog, &mut self.visit, code, &request);
            let answer = answer.await.unwrap();
            self.read(answer.unwrap_or_default());
        }
        assert_eq!(self.holds(item), 0, "box {item}");
    }

    /// Wears `item` from the bag, and agrees to bind it if it asks for that.
    async fn wear(&mut self, item: &tera_database::Item) {
        let using = C_USE_ITEM {
            ItemId: item.template,
            DbId: item.db_id as u64,
            ..Default::default()
        };
        let update = crate::inventory::dispatch(
            self.db.clone(),
            self.catalog.clone(),
            &self.visit,
            opcode::C_USE_ITEM,
            using.encode().unwrap(),
        );
        let frames = update.await.unwrap().apply(&mut self.visit).await.unwrap();
        self.read(frames);
        let now = self.db.lock().item(1, item.db_id).unwrap().unwrap();
        if now.position.container == Container::Equipment {
            return;
        }
        let asked = BindItemContract {
            DbId: item.db_id as u64,
            ..Default::default()
        };
        let mut data = Vec::new();
        asked.write(&mut data).unwrap();
        let asking = C_REQUEST_CONTRACT {
            Type: 32,
            Data: data,
            ..Default::default()
        };
        self.merge = None;
        self.bind(opcode::C_REQUEST_CONTRACT, asking.encode().unwrap())
            .await;
        if let Some(id) = self.merge.take() {
            let agreed = C_BIND_ITEM_EXECUTE { ContractId: id };
            self.bind(opcode::C_BIND_ITEM_EXECUTE, agreed.encode().unwrap())
                .await;
        }
    }

    async fn bind(&mut self, code: u16, request: Vec<u8>) {
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let answer =
            crate::handlers::binding::dispatch(db, catalog, &mut self.visit, code, &request);
        let answer = answer.await.unwrap();
        self.read(answer.unwrap_or_default());
    }
}

#[test]
#[ignore = "requires a local GF catalog"]
fn the_quest_gear_of_level_65_opens_what_asks_for_it() {
    let catalog = load_catalog();
    let places = Arc::new(placements(&catalog));
    let open_maps = Arc::new(open_maps(&catalog));
    for class in CLASSES {
        let dir = tempfile::tempdir().unwrap();
        let (catalog, ways) = (catalog.clone(), (places.clone(), open_maps.clone()));
        run(async move {
            let mut walker = Walker::new(catalog.clone(), ways, dir.path(), looks(class)).await;
            walker.reach_level(BARAKAS, 65).await;
            assert!(walker.row(BARAKAS).is_some(), "it begins by itself");
            walker.play(BARAKAS).await;
            assert_eq!(walker.blocks, [""; 0], "class {class}");

            // 207748 holds the masks once more.
            let boxes = (207_741..=207_749).filter(|&item| walker.holds(item) > 0);
            let boxes: Vec<u32> = boxes.collect();
            assert_eq!(boxes.len(), 8, "class {class}");
            for item in boxes {
                walker.unbox(item).await;
            }
            let bag = walker.db.lock().items(1, Container::Inventory).unwrap();
            walker.chat.clear();
            for held in bag {
                if catalog.items.item_level(held.template).is_some() {
                    walker.wear(&held).await;
                }
            }
            let worn = walker.db.lock().items(1, Container::Equipment).unwrap();
            let without = |item: &&tera_database::Item| {
                let level = tera_assets::equipment_item_level(item.template, 0);
                level.is_none() && !matches!(item.position.slot, 12 | 13)
            };
            let without: Vec<_> = worn.iter().filter(without).collect();
            let reached = walker.visit.item_level();
            println!("class {class}: item level {reached}, {} pieces", worn.len());
            assert!(without.is_empty(), "class {class}: {without:?}");
            assert!(
                (512.0..513.0).contains(&reached),
                "class {class}: {reached}"
            );
        });
    }
    // Before the end sets had levels the same gear counted as 76.
    for level in [65, 68, 70] {
        let (before, now) = (open(&catalog, level, 75.8), open(&catalog, level, 512.0));
        let best = open(&catalog, level, 526.0);
        println!("level {level}\n  before {before:?}\n  now {now:?}\n  +12 {best:?}");
        for (few, more) in [
            (&before.dungeons, &now.dungeons),
            (&before.matched, &now.matched),
            (&now.matched, &best.matched),
            (&before.requests, &now.requests),
            (&now.requests, &best.requests),
        ] {
            assert!(few.iter().all(|id| more.contains(id)), "level {level}");
        }
        assert!(!now.dungeons.is_empty() && now.requests.len() > before.requests.len());
    }
}
