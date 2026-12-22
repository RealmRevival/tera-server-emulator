// SPDX-License-Identifier: AGPL-3.0-only
//! Teleport scrolls.

use super::*;
use tera_database::Container;

const SCROLL: u32 = 143;
const HAVEN_SCROLL: u32 = 160;
/// Velika.
const TOWN: [f32; 3] = [-2496.0, 9380.0, 2765.0];

/// Alice with two Velika scrolls (item instance 100) and a Safe Haven scroll.
fn bag(path: &Path) -> Database {
    let db = empty_inventory_fixture(path);
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id, character_id, item_id, container, slot, amount)
             VALUES (100, 1, 143, 0, 0, 2), (101, 1, 160, 0, 1, 1);",
        )
        .unwrap();
    db
}

fn scrolls(temp: &tempfile::TempDir) -> Arc<RuntimeCatalog> {
    std::fs::write(
        temp.path().join("item_use.json"),
        r#"[{"TemplateId":143,"Name":"","Category":"magical","CombatItemType":"DISPOSAL",
             "LinkSkillId":60130111,"Recall":{"CastMs":400,"Target":{"Place":
             {"Continent":7005,"Xyz":[-2496.0,9380.0,2765.0],"Region":63001}}}},
            {"TemplateId":160,"Name":"","Category":"magical","CombatItemType":"DISPOSAL",
             "LinkSkillId":60130100,"Recall":{"CastMs":400,"Target":"Haven"}}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{"143":30}}"#,
    )
    .unwrap();
    Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap())
}

async fn ask(client: &mut TestClient, item: u32, kind: i32) -> S_REPLY_RET_VILLAGE_INFO {
    client
        .send(C_REQUEST_RET_VILLAGE_INFO {
            ItemId: item,
            DbId: 100,
            Kind: kind,
            // A forged place: the server only looks at the item.
            Continent: 9827,
            ..Default::default()
        })
        .await;
    client.receive_next().await
}

fn use_item(item: u32) -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item,
        ..Default::default()
    }
}

fn message(name: &str) -> String {
    format!("@{}", tera_protocol::sysmsg::id(name).unwrap())
}

fn amount(db: &Database, item: u32) -> Option<u32> {
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    bag.iter()
        .find(|held| held.template == item)
        .map(|held| held.amount)
}

#[tokio::test]
async fn a_scroll_names_its_town_and_is_used_up_only_by_the_teleport() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let (address, server) = host_test_world(db.clone(), scrolls(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    let reply = ask(&mut alice, SCROLL, 2).await;
    assert_eq!((reply.ItemId, reply.DbId, reply.Kind), (SCROLL, 100, 2));
    assert_eq!((reply.Allowed, reply.Region), (true, 63_001));
    alice
        .send(C_REQUEST_RET_VILLAGE_INFO {
            ItemId: 144,
            ..Default::default()
        })
        .await;
    let refusal = alice.receive::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_NO_ITEM"));

    // Moving breaks the cast off: the player stays and keeps the scroll.
    alice.send(use_item(SCROLL)).await;
    let cast = alice.receive_next::<S_ACTION_STAGE>().await;
    alice
        .send(C_CANCEL_SKILL {
            SkillId: cast.SkillId,
            Type: 2,
        })
        .await;
    alice.receive_next::<S_ACTION_END>().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    ping(&mut alice).await;
    assert_eq!(amount(&db, SCROLL), Some(2));

    // Read to the end it teleports and takes one scroll.
    alice.send(use_item(SCROLL)).await;
    alice.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(amount(&db, SCROLL), Some(2));
    alice.receive_next::<S_ACTION_END>().await;
    assert_eq!(alice.receive::<S_START_COOLTIME_ITEM>().await.Cooldown, 30);
    let topo = alice.receive::<S_LOAD_TOPO>().await;
    assert_eq!((topo.Zone, [topo.X, topo.Y, topo.Z]), (7005, TOWN));
    assert_eq!(amount(&db, SCROLL), Some(1));

    // The cooldown runs on in the other town.
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    alice.receive_next::<S_SPAWN_ME>().await;
    alice.send(use_item(SCROLL)).await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let code = field_u16(&alice.read().await, 2).unwrap();
        assert_ne!(code, opcode::S_ACTION_STAGE);
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
    }
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_safe_haven_scroll_leads_to_the_town_of_the_section_but_not_from_there() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let (address, server) = host_test_world(db.clone(), scrolls(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    // A new character stands in the village the scroll would lead to.
    assert!(!ask(&mut alice, HAVEN_SCROLL, 1).await.Allowed);
    alice.send(use_item(HAVEN_SCROLL)).await;
    let refusal = alice.receive::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_TOWN_TELEPORT_CANT_USE"));

    move_to(&mut alice, 16_510.0).await;
    let reply = ask(&mut alice, HAVEN_SCROLL, 1).await;
    assert_eq!((reply.Allowed, reply.Region), (true, 599_002));
    alice.send(use_item(HAVEN_SCROLL)).await;
    let topo = alice.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!((topo.Zone, topo.X), (5, 16_260.0));
    assert_eq!(amount(&db, HAVEN_SCROLL), None);
    drop(alice);
    server.await.unwrap();
}
