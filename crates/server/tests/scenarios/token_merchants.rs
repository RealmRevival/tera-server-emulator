// SPDX-License-Identifier: AGPL-3.0-only

//! Merchants that take a token which opens no shop of its own. Fovarth (411:7002) gives ore for
//! Black Core Nodules.

use super::*;

const NODULE: u32 = 98_778;
const ORE: u32 = 98_681;
const FISH: u32 = 204_051;
const TOKEN_SHOP: i32 = 20;
const MENU: i32 = 6115;

/// Alice next to Fovarth and a merchant for Angler Tokens, with the given nodules.
fn fixture(directory: &Path, nodules: u32) -> (Database, Arc<RuntimeCatalog>) {
    let path = directory.join("test.db");
    let db = empty_inventory_fixture(&path);
    let connection = rusqlite::Connection::open(&path).unwrap();
    for (slot, item, amount) in [(0, NODULE, nodules), (1, FISH, 5)] {
        let sql = "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                   VALUES (1,?1,0,?2,?3)";
        connection.execute(sql, (item, slot, amount)).unwrap();
    }
    let write = |name: &str, text: &str| put(directory, name, text);
    write(
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},
            "max_stacks":{"98778":100,"98681":100,"204051":100}}"#,
    );
    write(
        "item_use.json",
        &format!(
            "[{}]",
            [NODULE, FISH]
                .map(|id| format!(
                    r#"{{"TemplateId":{id},"Name":"","Category":"etc","CombatItemType":"MEDAL_USEABLE","LinkSkillId":0,"VehicleId":0}}"#
                ))
                .join(",")
        ),
    );
    write(
        "gameplay.json",
        r#"{"Npcs":[
            {"Npc":{"HuntingZoneId":411,"TemplateId":7002},"Name":"Fovarth",
             "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
             "Spawns":[{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}]},
            {"Npc":{"HuntingZoneId":183,"TemplateId":2061},"Name":"Auralin",
             "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
             "Spawns":[{"ZoneId":5,"X":16230.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(directory).unwrap();
    catalog
        .load_gameplay_rules(&directory.join("gameplay.json"))
        .unwrap();
    (db, Arc::new(catalog))
}

/// Chooses the shop in the menu of `merchant`.
async fn talk(alice: &mut TestClient, merchant: u64) {
    alice.send(C_NPC_CONTACT { GameId: merchant }).await;
    let menu = alice.receive_next::<S_DIALOG>().await;
    let entry = menu.Buttons.iter().find(|entry| entry.Text == "@npc:3");
    alice
        .send(C_DIALOG {
            Id: menu.Id,
            Index: entry.unwrap().Index,
            ..Default::default()
        })
        .await;
}

fn opcodes(frames: &[Vec<u8>]) -> Vec<u16> {
    let kinds = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    kinds.collect()
}

#[tokio::test]
async fn a_merchant_takes_tokens_and_the_token_names_the_merchant() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = fixture(temp.path(), 30);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut merchants = std::collections::HashMap::new();
    while merchants.len() < 2 {
        let npc = alice.receive_next::<S_SPAWN_NPC>().await;
        merchants.insert(npc.TemplateId as u32, npc.GameId);
    }

    // The tokens open nothing by themselves.
    for token in [NODULE, FISH] {
        alice
            .send(C_USE_ITEM {
                OwnerId: player_game_id(1),
                ItemId: token,
                ..Default::default()
            })
            .await;
        let (zone, template) = tera_assets::token_merchant(token).unwrap();
        assert_eq!(
            alice
                .receive_next::<S_DUNGEON_EVENT_MESSAGE>()
                .await
                .Message,
            format!("{{@creature:{zone}#{template}}}: {{@item:{token}}}")
        );
    }
    // Auralin has rods, bait and designs for Angler Tokens.
    talk(&mut alice, merchants[&2061]).await;
    let list = alice.receive_next::<S_MEDAL_STORE_SELL_LIST>().await;
    assert_eq!((list.TokenItemId, list.TokensOwned), (FISH, 5));
    let goods: Vec<usize> = list.Tabs.iter().map(|tab| tab.Items.len()).collect();
    assert_eq!(goods, [3, 6, 4, 5]);

    talk(&mut alice, merchants[&7002]).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, TOKEN_SHOP);
    let list = alice.receive_next::<S_MEDAL_STORE_SELL_LIST>().await;
    assert_eq!((list.MenuId, list.TokenItemId), (MENU, NODULE));
    assert_eq!(list.TokensOwned, 30);
    let goods: Vec<_> = list.Tabs.iter().flat_map(|tab| &tab.Items).collect();
    // The core of mythic gear stands beside the ore.
    let prices = goods.iter().map(|good| (good.ItemId, good.Price));
    assert_eq!(prices.collect::<Vec<_>>(), [(98_777, 10), (ORE, 12)]);

    let add = |contract, amount| C_MEDAL_STORE_BUY_ADD_BASKET {
        GameId: player_game_id(1),
        ContractId: contract,
        ItemId: ORE,
        Amount: amount,
    };
    let commit = |contract| C_MEDAL_STORE_COMMIT {
        GameId: player_game_id(1),
        ContractId: contract,
    };
    // Requests of a shop for points do not reach this one.
    alice
        .send(C_POINT_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(1),
            ContractId: contract.Id,
            ItemId: ORE,
            Amount: 1,
        })
        .await;
    alice.send(commit(contract.Id)).await;
    let answers = opcodes(&alice.frames_so_far().await);
    assert!(!answers.contains(&opcode::S_ACCEPT_CONTRACT));

    alice.send(add(contract.Id, 2)).await;
    let basket = alice.receive_next::<S_MEDAL_STORE_BASKET>().await;
    assert_eq!((basket.Items.len(), basket.Cost), (1, 24));
    alice.send(commit(contract.Id)).await;
    alice.send(commit(contract.Id)).await;
    let answers = opcodes(&alice.frames_so_far().await);
    let accepted = answers
        .iter()
        .filter(|&&kind| kind == opcode::S_ACCEPT_CONTRACT);
    assert_eq!(accepted.count(), 1);
    assert_eq!(bag(&db, 1), [(NODULE, 6), (FISH, 5), (ORE, 2)]);

    alice
        .send(C_REQUEST_CONTRACT {
            Type: TOKEN_SHOP,
            Data: MENU.to_le_bytes().to_vec(),
            Param: MENU,
            ..Default::default()
        })
        .await;
    let list = alice.receive_next::<S_MEDAL_STORE_SELL_LIST>().await;
    assert_eq!(list.TokensOwned, 6);
    alice.send(add(list.ContractId, 1)).await;
    alice.send(commit(list.ContractId)).await;
    let refusal = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert!(refusal.contains("@item:98778"), "{refusal}");
    assert_eq!(bag(&db, 1), [(NODULE, 6), (FISH, 5), (ORE, 2)]);

    drop(alice);
    server.await.unwrap();
}
