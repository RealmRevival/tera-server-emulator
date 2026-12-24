// SPDX-License-Identifier: AGPL-3.0-only
//! The way from +9 to +10: mythical gear is crafted, dismantled, and its pollen enchants or
//! makes more of it.

use super::*;

/// A song from Luminous Pollen, and one from a crystal.
const DESIGNS: [u32; 2] = [9_464, 9_465];
const CRYSTAL: u32 = 9_462;
const KIT: u32 = 90_186;
const LUMINOUS: u32 = 9_460;
const MAGNIFICENT: u32 = 9_461;
const SONG: u32 = 9_466;
/// A box of mythical hand armour, for one song.
const BOX: u32 = 9_470;
/// The smith of Highwatch.
const SILMAD: QuestNpc = QuestNpc {
    hunting_zone_id: 183,
    template_id: 2_007,
};

impl Walker {
    /// What the bag holds of `item`, as one stack.
    fn stack(&self, item: u32) -> Option<tera_database::Item> {
        let bag = self.db.lock().items(1, Container::Inventory).unwrap();
        bag.into_iter().find(|held| held.template == item)
    }

    /// Buys `goods` in the shop of `merchant`, which its conversation opens.
    async fn buy(&mut self, merchant: QuestNpc, goods: &[(u32, u32)]) {
        let actor = self.approach(merchant).await.unwrap();
        // The shop is one of the lines of its conversation.
        for index in 1..=4 {
            self.merge = None;
            self.contact(actor).await;
            let page = self.dialog.take().expect("a conversation");
            let choice = C_DIALOG {
                Id: page.Id,
                Index: index,
                ..Default::default()
            };
            self.say(opcode::C_DIALOG, &choice.encode().unwrap()).await;
            if self.visit.contracts.merchant.is_some() {
                break;
            }
        }
        let (contract, user) = (self.merge.take().expect("the shop"), self.visit.game_id());
        let mut requests: Vec<_> = goods
            .iter()
            .map(|&(item, amount)| {
                let adding = C_STORE_BUY_ADD_BASKET {
                    GameId: user,
                    ContractId: contract,
                    ItemId: item,
                    Amount: amount,
                };
                (opcode::C_STORE_BUY_ADD_BASKET, adding.encode().unwrap())
            })
            .collect();
        let buying = C_STORE_COMMIT {
            GameId: user,
            ContractId: contract,
        };
        requests.push((opcode::C_STORE_COMMIT, buying.encode().unwrap()));
        for (code, request) in requests {
            let (db, catalog) = (self.db.clone(), self.catalog.clone());
            let answer =
                crate::handlers::merchant::dispatch(db, catalog, &mut self.visit, code, &request)
                    .await;
            self.read(answer.unwrap().unwrap_or_default());
        }
    }

    /// Makes a song by `design` and waits until it is done. Returns what went of `material` and
    /// of the kits.
    async fn craft(&mut self, design: u32, material: u32) -> [i64; 2] {
        let before = [material, KIT].map(|item| self.holds(item));
        let asking = C_START_PRODUCE {
            Recipe: design as i32,
            Additive: 0,
        };
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let (code, asking) = (opcode::C_START_PRODUCE, asking.encode().unwrap());
        let begun = consumables::dispatch(db, catalog, &mut self.visit, code, &asking).await;
        self.read(begun.unwrap().unwrap());
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let done = crate::handlers::crafting::finish(db, catalog, &mut self.visit).await;
        self.read(done.unwrap());
        assert_eq!(self.holds(SONG), 1, "{design}");
        let after = [material, KIT].map(|item| self.holds(item));
        [before[0] - after[0], before[1] - after[1]]
    }

    /// Trades the song in for a box, opens it and takes the piece apart for its pollen.
    async fn pollen_for_song(&mut self) {
        let before = self.holds(MAGNIFICENT);
        self.trade_in(SONG, BOX).await;
        assert_eq!((self.holds(SONG), self.holds(BOX)), (0, 1));
        self.unbox(BOX).await;
        let piece = (9_446..=9_450).find_map(|item| self.stack(item));
        self.dismantle(&piece.expect("mythical hand armour")).await;
        assert_eq!(self.holds(MAGNIFICENT), before + 1);
    }

    /// Opens the exchange of `token` and takes one `good` for it.
    async fn trade_in(&mut self, token: u32, good: u32) {
        self.use_item(token).await.unwrap();
        let contract = self.merge.take().expect("the exchange");
        let user = self.visit.game_id();
        let adding = C_MEDAL_STORE_BUY_ADD_BASKET {
            GameId: user,
            ContractId: contract,
            ItemId: good,
            Amount: 1,
        };
        let buying = C_MEDAL_STORE_COMMIT {
            GameId: user,
            ContractId: contract,
        };
        for (code, request) in [
            (opcode::C_MEDAL_STORE_BUY_ADD_BASKET, adding.encode()),
            (opcode::C_MEDAL_STORE_COMMIT, buying.encode()),
        ] {
            let (db, catalog) = (self.db.clone(), self.catalog.clone());
            let request = request.unwrap();
            let answer = crate::handlers::currency_shop::dispatch(
                db,
                catalog,
                &mut self.visit,
                code,
                &request,
            );
            let answer = answer.await.unwrap();
            self.read(answer.unwrap_or_default());
        }
    }

    /// Takes `item` apart in the window for it.
    async fn dismantle(&mut self, item: &tera_database::Item) {
        let asking = C_REQUEST_CONTRACT {
            Type: 90,
            ..Default::default()
        };
        self.merge = None;
        self.dismantling(opcode::C_REQUEST_CONTRACT, asking.encode())
            .await;
        let contract = self.merge.take().expect("the window for dismantling");
        let listing = C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT {
            ContractId: contract,
            Items: vec![DismantleItem {
                DbId: item.db_id as u64,
                ItemId: item.template as i32,
                Amount: 1,
            }],
        };
        let committing = C_RQ_COMMIT_DECOMPOSITION_CONTRACT {
            ContractId: contract,
        };
        self.dismantling(
            opcode::C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT,
            listing.encode(),
        )
        .await;
        self.dismantling(
            opcode::C_RQ_COMMIT_DECOMPOSITION_CONTRACT,
            committing.encode(),
        )
        .await;
    }

    async fn dismantling(&mut self, code: u16, request: std::io::Result<Vec<u8>>) {
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let request = request.unwrap();
        let answer =
            crate::handlers::dismantling::dispatch(db, catalog, &mut self.visit, code, &request);
        let answer = answer.await.unwrap();
        self.read(answer.unwrap_or_default());
    }
}

/// Learns both designs and crafts songs from Luminous Pollen. The pollen of three pieces becomes a
/// crystal and the crystal a song, and what further pieces give brings the hand armour to +10.
#[test]
#[ignore = "requires a local GF catalog"]
fn crafted_mythical_gear_opens_the_way_to_plus_ten() {
    let catalog = load_catalog();
    let places = Arc::new(placements(&catalog));
    assert!(places.contains_key(&SILMAD), "the smith stands");
    let ways = (places, Arc::new(open_maps(&catalog)));
    let dir = tempfile::tempdir().unwrap();
    run(async move {
        let mut walker = gear::dressed(&catalog, ways, dir.path(), (0, 70, 9)).await;
        // Only what the crafted gear gives counts here.
        let given = walker.stack(MAGNIFICENT).unwrap();
        let given = tera_database::SaleStack {
            container: Container::Inventory,
            db_id: given.db_id,
            slot: given.position.slot,
            item: MAGNIFICENT,
            amount: given.amount,
        };
        let sold = walker.db.lock().commit_storefront(1, &[], &[given], 1);
        sold.unwrap();
        let goods = [(DESIGNS[0], 1), (DESIGNS[1], 1), (KIT, 400)];
        let before = walker.db.lock().money(1).unwrap();
        walker.buy(SILMAD, &goods).await;
        for (item, amount) in goods {
            assert_eq!(walker.holds(item), i64::from(amount), "{item}");
        }
        let paid = before - walker.db.lock().money(1).unwrap();
        println!("designs and kits for {} gold", paid / 10_000);
        for design in DESIGNS {
            walker.use_item(design).await.unwrap();
            assert_eq!(walker.holds(design), 0, "{design}");
        }
        // Rested until no more production points fit.
        let rules = crate::handlers::gathering::production_rules(true);
        let rest = tera_database::ProductionRules {
            first: rules.most,
            growth: rules.most,
            every_s: 1,
            ..rules
        };
        let points = walker.db.lock().change_production(1, rest, rules.every_s);
        assert_eq!(points.unwrap(), rules.most);

        assert_eq!(walker.holds(CRYSTAL), 0);
        for _ in 0..3 {
            assert_eq!(walker.craft(DESIGNS[0], LUMINOUS).await, [7, 20]);
            walker.pollen_for_song().await;
        }
        walker.use_item(MAGNIFICENT).await.unwrap();
        assert_eq!((walker.holds(MAGNIFICENT), walker.holds(CRYSTAL)), (0, 1));
        assert_eq!(walker.craft(DESIGNS[1], CRYSTAL).await, [1, 8]);

        let worn = walker.db.lock().items(1, Container::Equipment).unwrap();
        let hands = worn.iter().find(|item| {
            let row = catalog.items.enchant_row(item.template);
            row.is_some_and(|(row, _)| row == 1_138)
        });
        let hands = hands.expect("hand armour").clone();
        assert_eq!(hands.enchant, 9);
        let mut songs = 1;
        loop {
            walker.pollen_for_song().await;
            if walker.try_enchant(&hands).await == 10 {
                break;
            }
            assert_eq!(walker.holds(MAGNIFICENT), 0, "an attempt takes it");
            songs += 1;
            assert_eq!(walker.craft(DESIGNS[0], LUMINOUS).await, [7, 20]);
        }
        println!("{songs} songs for one step");
    });
}
