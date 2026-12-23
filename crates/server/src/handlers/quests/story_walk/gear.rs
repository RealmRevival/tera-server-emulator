// SPDX-License-Identifier: AGPL-3.0-only
//! What the quest of level 65 gives a character to wear, and what that opens.

use tera_protocol::wire::Record;

use super::*;

/// "The Well-meaning Barakas" begins by itself and pays with boxes of gear.
pub(super) const BARAKAS: i32 = 50549;
/// One class for each kind of armour: leather, mail and robe.
const CLASSES: [i32; 3] = [0, 1, 4];

/// What enchants Frost Flower, but for 9462, which only crafts.
const MATERIALS: std::ops::RangeInclusive<u32> = 9_456..=9_463;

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
    pub(super) async fn unbox(&mut self, item: u32) {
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
        self.gear(opcode::C_USE_ITEM, using.encode().unwrap()).await;
        if self.held(item).position.container == Container::Equipment {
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

    /// Enchants `item` to `goal`. Returns the attempts; the materials and the money are there.
    async fn enchant(&mut self, item: &tera_database::Item, goal: u32) -> u32 {
        let attempts = self.enchant_within(item, goal, 500).await;
        let (template, reached) = (item.template, self.held(item).enchant);
        assert_eq!(reached, goal, "{template} after {attempts} attempts");
        attempts
    }

    /// Tries once to enchant `item`, and returns its level then.
    pub(super) async fn try_enchant(&mut self, item: &tera_database::Item) -> u32 {
        self.enchant_within(item, u32::MAX, 1).await;
        self.held(item).enchant
    }

    /// Takes `item` off, enchants it in the window for it until it has reached `goal` or after
    /// `most` attempts, and wears it again. Returns the attempts.
    async fn enchant_within(&mut self, item: &tera_database::Item, goal: u32, most: u32) -> u32 {
        let taking = C_UNEQUIP_ITEM {
            GameId: self.visit.game_id(),
            ProfileSlot: item.position.slot,
            ItemId: item.template,
            InvenSlot: u32::MAX,
            ..Default::default()
        };
        self.gear(opcode::C_UNEQUIP_ITEM, taking.encode().unwrap())
            .await;
        let asking = C_REQUEST_CONTRACT {
            Type: 88,
            ..Default::default()
        };
        self.merge = None;
        self.enchanting(opcode::C_REQUEST_CONTRACT, asking.encode())
            .await;
        let contract = self.merge.take().expect("the window for enchanting");
        let (id, template) = (item.db_id as u64, item.template as i32);
        let listing = C_REGISTER_ENCHANT_ITEM {
            ContractId: contract,
            DbId: id,
            ItemId: template,
        };
        self.enchanting(opcode::C_REGISTER_ENCHANT_ITEM, listing.encode())
            .await;
        let mut attempts = 0;
        while attempts < most && self.held(item).enchant < goal {
            attempts += 1;
            let trying = C_REQUEST_ENCHANT {
                ContractId: contract,
                DbId: id,
                ItemId: template,
            };
            self.enchanting(opcode::C_REQUEST_ENCHANT, trying.encode())
                .await;
        }
        let closing = C_CANCEL_CONTRACT {
            Type: 88,
            Id: contract,
        };
        self.enchanting(opcode::C_CANCEL_CONTRACT, closing.encode())
            .await;
        self.wear(item).await;
        attempts
    }

    /// Enchants the worn weapon and armour to `goal`.
    pub(super) async fn enchant_all(&mut self, goal: u32) {
        let worn = self.db.lock().items(1, Container::Equipment).unwrap();
        for item in worn.iter().filter(|it| (1..=5).contains(&it.position.slot)) {
            self.enchant(item, goal).await;
        }
    }

    /// Materials and gold to enchant with, enough for any luck. Not all of it can be had in the
    /// world yet (`docs/STATUS.md`).
    fn supply(&self) {
        let mut store = self.db.lock();
        for item in MATERIALS.filter(|item| *item != 9_462) {
            store.grant_loot(1, item, 5_000, 0).unwrap();
        }
        for _ in 0..3 {
            store
                .grant_loot(1, 20_000_000, 2_000_000_000, 20_000_000)
                .unwrap();
        }
    }

    fn held(&self, item: &tera_database::Item) -> tera_database::Item {
        self.db.lock().item(1, item.db_id).unwrap().unwrap()
    }

    async fn enchanting(&mut self, code: u16, request: std::io::Result<Vec<u8>>) {
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let request = request.unwrap();
        let answer =
            crate::handlers::enchanting::dispatch(db, catalog, &mut self.visit, code, &request);
        let answer = answer.await.unwrap();
        self.read(answer.unwrap_or_default());
    }

    async fn gear(&mut self, code: u16, request: Vec<u8>) {
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let update = crate::inventory::dispatch(db, catalog, &self.visit, code, request);
        let frames = update.await.unwrap().apply(&mut self.visit).await.unwrap();
        self.read(frames);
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

            walker.supply();
            let gold = |walker: &Walker| walker.db.lock().money(1).unwrap();
            for (goal, asked) in [(3, 517.0), (6, 522.0), (9, 526.0), (12, 532.0)] {
                let before = gold(&walker);
                let mut attempts = 0;
                for item in worn.iter().filter(|it| (1..=5).contains(&it.position.slot)) {
                    attempts += walker.enchant(item, goal).await;
                }
                let level = walker.visit.item_level();
                let spent = (before - gold(&walker)) / 10_000;
                println!("  +{goal}: item level {level}, {attempts} attempts, {spent} gold");
                assert!(level >= asked, "+{goal}: {level}");
            }
            for item in MATERIALS.filter(|item| *item != 9_462) {
                println!("  {} of {item}", 5_000 - walker.holds(item));
            }
        });
    }
    // Before the end sets had levels the same gear counted as 76.
    for level in [65, 68, 70] {
        let (before, now) = (open(&catalog, level, 75.8), open(&catalog, level, 512.0));
        let steps = [517.1, 522.1, 527.2].map(|reached| open(&catalog, level, reached));
        println!("level {level}\n  before {before:?}\n  +0 {now:?}\n  +3, +6, +9 {steps:?}");
        let best = &steps[2];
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

/// A character of `level` that wears all that the quest gives, at `enchant`.
pub(super) async fn dressed(
    catalog: &Arc<RuntimeCatalog>,
    ways: (Arc<Placements>, Arc<BTreeSet<i32>>),
    dir: &std::path::Path,
    (class, level, enchant): (i32, i32, u32),
) -> Walker {
    let mut walker = Walker::new(catalog.clone(), ways, dir, looks(class)).await;
    // As the server does when it starts.
    let rules = catalog.clone();
    let rules = move |level| crate::handlers::coins::rules(&rules, level);
    walker.db.lock().grow_coins(rules).unwrap();
    walker.reach_level(BARAKAS, 65).await;
    walker.play(BARAKAS).await;
    for item in 207_741..=207_749 {
        if walker.holds(item) > 0 {
            walker.unbox(item).await;
        }
    }
    let bag = walker.db.lock().items(1, Container::Inventory).unwrap();
    for held in bag {
        if catalog.items.item_level(held.template).is_some() {
            walker.wear(&held).await;
        }
    }
    if level > 65 {
        walker.reach_level(BARAKAS, level).await;
    }
    if enchant > 0 {
        walker.supply();
        walker.enchant_all(enchant).await;
    }
    walker
}

/// One player alone in Macellarius Catacombs gets all that its boss drops, as often as the
/// adventure coins last and no oftener.
#[test]
#[ignore = "requires a local GF catalog"]
fn a_player_alone_gets_dungeon_loot_only_for_adventure_coins() {
    const DUNGEON: i32 = 9809;
    const BOSS: QuestNpc = QuestNpc {
        hunting_zone_id: 809,
        template_id: 6001,
    };
    let catalog = load_catalog();
    let ways = (
        Arc::new(placements(&catalog)),
        Arc::new(BTreeSet::from([DUNGEON, 7031])),
    );
    let dir = tempfile::tempdir().unwrap();
    run(async move {
        let mut walker = dressed(&catalog, ways, dir.path(), (0, 65, 0)).await;
        let place = tera_assets::dungeon_place(DUNGEON).unwrap();
        let (outside, exit, _) = place.exit.unwrap();
        let price = catalog.adventure_coins.price(DUNGEON);
        let coins = |walker: &Walker| walker.visit.purse.coins.amount;
        let before = coins(&walker);
        let mut kills = 0;
        // More often than the coins allow, each time in a dungeon that has started over.
        for _ in 0..before / price + 3 {
            walker.drops.clear();
            let arrived = walker.go((DUNGEON, place.start.unwrap().0)).await;
            if let Err(reason) = arrived {
                println!("{reason}, item level {}", walker.visit.item_level());
                break;
            }
            let killed = walker.kill(BOSS).await;
            let stays = walker.visit.location().0 == DUNGEON;
            println!("kill {killed:?}, stays {stays}, {} coins", coins(&walker));
            if !stays {
                break;
            }
            killed.unwrap();
            kills += 1;
            let of = |item| walker.drops.values().filter(|&&it| it == item).count();
            assert_eq!([9_456, 98_666, 98_668, 98_670].map(of), [3, 1, 1, 1]);
            for id in walker.drops.keys().copied().collect::<Vec<_>>() {
                let taking = C_TRY_LOOT_DROPITEM { GameId: id }.encode().unwrap();
                let frames = crate::combat::dispatch(
                    walker.db.clone(),
                    catalog.clone(),
                    walker.npcs.clone(),
                    &mut walker.visit,
                    opcode::C_TRY_LOOT_DROPITEM,
                    &taking,
                );
                let frames = frames.await.unwrap();
                walker.read(frames);
            }
            walker.go((outside, exit)).await.unwrap();
            walker.wait_outside().await;
        }
        let fragments = walker.holds(9_456);
        println!("{before} coins: {kills} kills, {fragments} fragments");
        // Coins grow a little meanwhile.
        assert!((before / price..=before / price + 1).contains(&kills));
        assert_eq!(fragments, i64::from(kills) * 3);
        assert!(coins(&walker) < price);
    });
}
