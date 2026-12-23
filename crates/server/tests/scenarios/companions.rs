// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const PET_ITEM: u32 = 92138;
const PARTNER_ITEM: u32 = 299030;
const TIMED_ITEM: u32 = 92139;

/// A world where Alice holds three pet licenses, a partner and a pet for three days.
fn companion_world(temp: &tempfile::TempDir, storage: u32) -> (Database, Arc<RuntimeCatalog>) {
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
             VALUES (1,{PET_ITEM},0,0,3),(1,{PARTNER_ITEM},0,1,1),(1,{TIMED_ITEM},0,2,1);"
        ))
        .unwrap();
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    file(
        "item_use.json",
        &format!(
            r#"[{{"TemplateId":{PET_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":84}},
                {{"TemplateId":{TIMED_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":84,"CompanionDays":3}},
                {{"TemplateId":{PARTNER_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":1000}}]"#
        ),
    );
    file(
        "companions.json",
        &format!(
            r#"{{"Storage":{storage},"Templates":[
                {{"Id":84,"Partner":false,"Npc":{{"HuntingZoneId":1023,"TemplateId":84000}},"MaxEnergy":100,"Name":"@servant:84"}},
                {{"Id":1000,"Partner":true,"Npc":{{"HuntingZoneId":1023,"TemplateId":85000}},"MaxEnergy":300,"Name":"@servant:1003"}}]}}"#
        ),
    );
    file(
        "npcs.tsv",
        "header\n\
         1023\t84000\t840\t1\t10\t1\t0\tLuna\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t60\t110\t[]\n\
         1023\t85000\t850\t1\t10\t1\t0\tCoco\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t180\t280\t[]\n",
    );
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    (db, Arc::new(catalog))
}

async fn use_item(client: &mut TestClient, item: u32) {
    client
        .send(C_USE_ITEM {
            OwnerId: player_game_id(1),
            ItemId: item,
            ..Default::default()
        })
        .await;
}

/// Uses an item that must give a companion, and returns that companion's list entry.
async fn adopt(client: &mut TestClient, item: u32) -> ServantInfo {
    use_item(client, item).await;
    let registered = client.receive_next::<S_REGISTER_SERVANT_RESULT>().await;
    assert_eq!((registered.Success, registered.Origin), (true, 0));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let list = client.receive_next::<S_REQUEST_SERVANT_INFO_LIST>().await;
    assert_eq!(list.Mode, 0);
    let entry = list.Servants.last().unwrap().clone();
    assert_eq!(
        (entry.CompanionId, entry.ServantId, entry.Type),
        (
            registered.CompanionId,
            registered.ServantId,
            registered.Type
        )
    );
    entry
}

async fn summon(client: &mut TestClient, companion: &ServantInfo) {
    client
        .send(C_REQUEST_SPAWN_SERVANT {
            ServantId: companion.ServantId,
            CompanionId: companion.CompanionId,
        })
        .await;
}

async fn list(client: &mut TestClient, mode: u8) -> S_REQUEST_SERVANT_INFO_LIST {
    client
        .send(C_REQUEST_SERVANT_INFO_LIST {
            GameId: player_game_id(1),
            Mode: mode,
        })
        .await;
    client.receive().await
}

fn amount(db: &Database, item: u32) -> u32 {
    let bag = db.lock().items(1, tera_database::Container::Inventory);
    let bag = bag.unwrap();
    bag.iter()
        .filter(|held| held.template == item)
        .map(|held| held.amount)
        .sum()
}

#[tokio::test]
async fn items_give_companions_until_the_storage_is_full() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = companion_world(&temp, 4);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let empty = list(&mut alice, 1).await;
    assert_eq!((empty.Servants.len(), empty.Mode, empty.Storage), (0, 1, 4));

    // Two of one kind are two companions.
    let first = adopt(&mut alice, PET_ITEM).await;
    let second = adopt(&mut alice, PET_ITEM).await;
    assert_ne!(first.CompanionId, second.CompanionId);
    assert_eq!(
        (first.ServantId, first.Type, first.Name.as_str()),
        (84, 0, "@servant:84")
    );
    assert_eq!((first.Level, first.Exp, first.Fellowship), (1, 0, 1));
    assert_eq!((first.Energy, first.MaxEnergy), (100, 100));
    assert_eq!((first.SlotOrder, first.ExpiresAt), (-1, 0));
    assert_eq!(first.Gifts.len(), 3);

    let partner = adopt(&mut alice, PARTNER_ITEM).await;
    assert_eq!((partner.Type, partner.MaxEnergy), (1, 300));
    let timed = adopt(&mut alice, TIMED_ITEM).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!((timed.ExpiresAt - now - 3 * 86_400).abs() < 60);

    // A fifth one finds no room and keeps its item.
    use_item(&mut alice, PET_ITEM).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    let full = tera_protocol::sysmsg::format("SMT_CANNOT_GET_SERVANT_FULL_STORAGE", &[]);
    assert_eq!(refused.Message, full);
    assert_eq!(amount(&db, PET_ITEM), 1);
    assert_eq!(list(&mut alice, 1).await.Servants.len(), 4);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_summoned_companion_is_swapped_dismissed_and_seen_by_others() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = companion_world(&temp, 10);
    let (address, server) = host_test_world(db.clone(), catalog, None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let first = adopt(&mut alice, PET_ITEM).await;
    let second = adopt(&mut alice, PET_ITEM).await;
    let partner = adopt(&mut alice, PARTNER_ITEM).await;

    summon(&mut alice, &first).await;
    let out = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!(
        (out.CompanionId, out.ServantId),
        (first.CompanionId, first.ServantId)
    );
    assert_eq!((out.TemplateId, out.HuntingZoneId), (84000, 1023));
    assert_eq!((out.WalkSpeed, out.RunSpeed), (60, 110));
    assert_eq!((out.Owner, out.Fellowship), (player_game_id(1), -1));
    assert_eq!((out.Type, out.Reason, out.Energy), (0, 0, 100));
    let beside = (out.X - alice.entry.X).hypot(out.Y - alice.entry.Y);
    assert!((beside - 20.0).abs() < 0.1, "{beside}");
    let seen = boris.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!((seen.GameId, seen.Name), (out.GameId, out.Name));

    // It walks after its owner, for both players.
    move_to(&mut alice, 16_600.0).await;
    for client in [&mut alice, &mut boris] {
        let step = client.receive_next::<S_NPC_LOCATION>().await;
        assert_eq!(step.GameId, out.GameId);
        assert!(step.DestX > step.X);
    }

    // Another one of the same kind takes its place.
    summon(&mut alice, &second).await;
    let mut swapped = Vec::new();
    for client in [&mut alice, &mut boris] {
        let gone = client.receive_next::<S_REQUEST_DESPAWN_SERVANT>().await;
        assert_eq!((gone.GameId, gone.Reason), (out.GameId, 0));
        let next = client.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
        assert_eq!(next.CompanionId, second.CompanionId);
        swapped.push(next.GameId);
    }
    assert_eq!(swapped[0], swapped[1]);

    // Naming the active one sends it away.
    summon(&mut alice, &second).await;
    for client in [&mut alice, &mut boris] {
        let gone = client.receive_next::<S_REQUEST_DESPAWN_SERVANT>().await;
        assert_eq!(gone.GameId, swapped[0]);
    }

    // So does the dismiss request. A partner shows its fellowship.
    summon(&mut alice, &partner).await;
    let out = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!((out.Type, out.Fellowship, out.MaxEnergy), (1, 1, 300));
    alice.send(C_REQUEST_DESPAWN_SERVANT::default()).await;
    let gone = alice.receive_next::<S_REQUEST_DESPAWN_SERVANT>().await;
    assert_eq!(gone.GameId, out.GameId);

    // Nobody summons a companion of someone else.
    summon(&mut boris, &first).await;
    boris
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let bytes = boris.read().await;
        let code = field_u16(&bytes, 2).unwrap();
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
        if code == opcode::S_REQUEST_SPAWN_SERVANT {
            let seen = S_REQUEST_SPAWN_SERVANT::decode(&bytes).unwrap();
            assert_eq!(seen.Owner, player_game_id(1));
        }
    }

    // A player who arrives later sees the companion that is already out.
    summon(&mut alice, &first).await;
    let out = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    drop(boris);
    let mut boris = relog(&db, address, "second", 2).await;
    let seen = boris.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!((seen.GameId, seen.Reason), (out.GameId, 1));
    drop(alice);
    let gone = boris.receive_next::<S_REQUEST_DESPAWN_SERVANT>().await;
    assert_eq!(gone.GameId, out.GameId);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn the_active_companion_returns_after_a_map_change_and_a_relog() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = companion_world(&temp, 10);
    let (address, server) = host_test_world(db.clone(), catalog, None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let pet = adopt(&mut alice, PET_ITEM).await;
    summon(&mut alice, &pet).await;
    let out = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;

    alice
        .send(C_ADD_TELEPORT_TO_POS_LIST {
            Name: "Here".into(),
        })
        .await;
    alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
    alice.send(C_TELEPORT_TO_POS::default()).await;
    alice.receive_next::<S_LOAD_TOPO>().await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let back = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!(back.CompanionId, pet.CompanionId);
    assert_ne!(back.GameId, out.GameId);
    drop(alice);

    let mut alice = relog(&db, address, "first", 1).await;
    let back = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!(back.CompanionId, pet.CompanionId);
    assert_eq!(list(&mut alice, 1).await.Servants, [pet]);

    // A dismissed one stays away.
    alice.send(C_REQUEST_DESPAWN_SERVANT::default()).await;
    alice.receive_next::<S_REQUEST_DESPAWN_SERVANT>().await;
    drop(alice);
    let mut alice = relog(&db, address, "first", 1).await;
    ping_only(&mut alice).await;
    drop(alice);
    server.await.unwrap();
}

/// The client asks for its companions between the map to load and the loaded map.
#[tokio::test]
async fn the_list_is_answered_while_the_first_map_loads() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = companion_world(&temp, 10);
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let pet = adopt(&mut alice, PET_ITEM).await;
    summon(&mut alice, &pet).await;
    alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    drop(alice);

    left_world(&db, "first", 1).await;
    let mut alice = TestClient::select(address, "first", 1).await;
    // Only the list is ready this early; a summon waits for the world.
    summon(&mut alice, &pet).await;
    let early = list(&mut alice, 1).await;
    assert_eq!((early.Mode, early.Storage), (1, 10));
    assert_eq!(early.Servants, std::slice::from_ref(&pet));
    alice.enter().await;
    let back = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!(back.CompanionId, pet.CompanionId);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_timed_companion_leaves_everyones_sight_when_its_time_is_over() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = companion_world(&temp, 10);
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let timed = adopt(&mut alice, TIMED_ITEM).await;
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute("UPDATE owned_companions SET expires_at=unixepoch()+2", [])
        .unwrap();
    summon(&mut alice, &timed).await;
    let mut out = Vec::new();
    for client in [&mut alice, &mut boris] {
        out.push(client.receive_next::<S_REQUEST_SPAWN_SERVANT>().await);
    }
    for (client, out) in [&mut alice, &mut boris].into_iter().zip(out) {
        let gone = client.receive_next::<S_REQUEST_DESPAWN_SERVANT>().await;
        assert_eq!((gone.GameId, gone.Reason), (out.GameId, 0));
    }
    // Neither the list nor a summon knows it any more.
    assert!(list(&mut alice, 0).await.Servants.is_empty());
    summon(&mut alice, &timed).await;
    ping_only(&mut alice).await;
    drop((alice, boris));
    server.await.unwrap();
}

/// Waits until the previous session has let go of the character.
pub(super) async fn left_world(db: &Database, account: &str, id: i32) {
    while db.lock().select(account, id).unwrap().is_none() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    db.lock().release(id);
}

/// Connects once the previous session has let go of the character.
pub(super) async fn relog(
    db: &Database,
    address: std::net::SocketAddr,
    account: &str,
    id: i32,
) -> TestClient {
    left_world(db, account, id).await;
    TestClient::connect(address, account, id).await
}

/// Reads up to the reply of a ping: no companion may appear before it.
async fn ping_only(client: &mut TestClient) {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let code = field_u16(&client.read().await, 2).unwrap();
        assert_ne!(code, opcode::S_REQUEST_SPAWN_SERVANT);
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            return;
        }
    }
}
