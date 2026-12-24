// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const PET_ITEM: u32 = 92138;
const PARTNER_ITEM: u32 = 299030;
const TIMED_ITEM: u32 = 92139;
/// Gives a pet that loots, loots gold, gathers, opens the bank and drinks potions.
const HELPER_ITEM: u32 = 202365;
const FOOD: u32 = 206046;
const SWORD: u32 = 30_000;
const GOLD: u32 = 20_000_000;
/// The abilities of the helper.
const LOOTS: i32 = 31;
const LOOTS_GOLD: i32 = 41;
const GATHERS: i32 = 51;

/// A world where Alice holds three pet licenses, a partner, a pet for three days, one that
/// helps, and four meals.
fn companion_world(temp: &tempfile::TempDir, storage: u32) -> (Database, Arc<RuntimeCatalog>) {
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
             VALUES (1,{PET_ITEM},0,0,3),(1,{PARTNER_ITEM},0,1,1),(1,{TIMED_ITEM},0,2,1),
                    (1,{HELPER_ITEM},0,3,1),(1,{FOOD},0,4,4);"
        ))
        .unwrap();
    let file = |name: &str, text: &str| put(temp, name, text);
    file(
        "item_metadata.json",
        &format!(
            r#"{{"equipment":{{}},"categories":{{}},"cooldowns":{{}},"max_stacks":{{"{FOOD}":100,"{PET_ITEM}":10}}}}"#
        ),
    );
    file(
        "item_use.json",
        &format!(
            r#"[{{"TemplateId":{PET_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":84}},
                {{"TemplateId":{TIMED_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":84,"CompanionDays":3}},
                {{"TemplateId":{PARTNER_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":1000}},
                {{"TemplateId":{HELPER_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":80}}]"#
        ),
    );
    file(
        "companions.json",
        &format!(
            r#"{{"Storage":{storage},"Templates":[
                {{"Id":84,"Partner":false,"Npc":{{"HuntingZoneId":1023,"TemplateId":84000}},"MaxEnergy":100,"Name":"@servant:84"}},
                {{"Id":1000,"Partner":true,"Npc":{{"HuntingZoneId":1023,"TemplateId":85000}},"MaxEnergy":300,"Name":"@servant:1003"}},
                {{"Id":80,"Partner":false,"Npc":{{"HuntingZoneId":1023,"TemplateId":84000}},"MaxEnergy":100,"MaxLevel":10,"Name":"Helper"}}],
                "Abilities":[{{"Id":21,"Work":2,"Switch":false,"Kind":0}},{{"Id":31,"Work":3,"Switch":true,"Kind":1}},
                {{"Id":41,"Work":4,"Switch":true,"Kind":1}},{{"Id":51,"Work":5,"Switch":true,"Kind":1}},
                {{"Id":82,"Work":6,"Switch":true,"Kind":2}}],
                "Foods":[{{"Item":{FOOD},"Energy":30,"Partner":false}}],"Levels":[1633,1936]}}"#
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

/// Alice with her helper out, and what it can do.
struct Helped {
    alice: TestClient,
    db: Database,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    pet: ServantInfo,
    actor: u64,
    _temp: tempfile::TempDir,
}

impl Helped {
    async fn new(connections: usize) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let (db, catalog) = companion_world(&temp, 10);
        let (address, server) = host_test_world(db.clone(), catalog, None, connections).await;
        let mut alice = TestClient::connect(address, "first", 1).await;
        let pet = adopt(&mut alice, HELPER_ITEM).await;
        summon(&mut alice, &pet).await;
        let out = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
        let ids: Vec<_> = pet
            .Abilities
            .iter()
            .map(|own| (own.Id, own.Active))
            .collect();
        assert_eq!(ids, [21, 31, 41, 51, 82].map(|id| (id, false)));
        assert_eq!(out.Abilities, pet.Abilities);
        Self {
            alice,
            db,
            address,
            server,
            pet,
            actor: out.GameId,
            _temp: temp,
        }
    }

    async fn press(&mut self, ability: i32) {
        let press = C_SERVANT_ABILITY {
            GameId: self.actor,
            Ability: ability,
        };
        self.alice.send(press).await;
    }

    /// Presses a switch; returns what is on then.
    async fn switch(&mut self, ability: i32) -> Vec<i32> {
        self.press(ability).await;
        let told = self.alice.receive_next::<S_SERVANT_ABILITY>().await;
        assert_eq!(told.GameId, self.actor);
        let on = told.Abilities.iter().filter(|ability| ability.Active);
        on.map(|ability| ability.Id).collect()
    }

    async fn told(&mut self, name: &str) {
        let start = format!("@{}", tera_protocol::sysmsg::id(name).unwrap());
        loop {
            let text = self.alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
            if text.split('\x0b').next() == Some(&start) {
                return;
            }
        }
    }

    /// Something falls where Alice stands.
    async fn put_down(&mut self, item: u32, amount: u32) -> u64 {
        let line = C_CHAT {
            Message: format!("/@dropitem {item} {amount}"),
            Channel: 0,
        };
        self.alice.send(line).await;
        self.alice.receive_next::<S_SPAWN_DROPITEM>().await.GameId
    }

    async fn end(self) {
        drop(self.alice);
        self.server.await.unwrap();
    }
}

#[tokio::test]
async fn a_pet_walks_to_loot_and_takes_it_for_its_owner() {
    let mut helped = Helped::new(1).await;
    let x = helped.alice.entry.X;
    let sword = helped.put_down(SWORD, 1).await;
    // Out of the pet's reach nothing happens.
    move_to(&mut helped.alice, x + 500.0).await;
    assert_eq!(helped.switch(LOOTS).await, [LOOTS]);
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(amount(&helped.db, SWORD), 0);
    move_to(&mut helped.alice, x + 300.0).await;
    let taken = helped.alice.receive_next::<S_LOOT_DROPITEM>().await;
    assert_eq!((taken.DropId, taken.LooterId), (sword, player_game_id(1)));
    assert_eq!(amount(&helped.db, SWORD), 1);

    // Then it leaves the rest and brings gold only.
    assert_eq!(helped.switch(LOOTS_GOLD).await, [LOOTS_GOLD]);
    helped.put_down(SWORD, 1).await;
    let gold = helped.put_down(GOLD, 5).await;
    let before = helped.db.lock().money(1).unwrap();
    let taken = helped.alice.receive_next::<S_LOOT_DROPITEM>().await;
    assert_eq!(taken.DropId, gold);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(helped.db.lock().money(1).unwrap(), before + 5);
    assert_eq!(amount(&helped.db, SWORD), 1);
    assert!(helped.switch(LOOTS_GOLD).await.is_empty());
    helped.end().await;
}

#[tokio::test]
async fn a_full_bag_is_told_once_and_the_loot_stays() {
    let mut helped = Helped::new(1).await;
    while helped
        .db
        .lock()
        .grant_loot(1, SWORD, 1, 0)
        .unwrap()
        .is_some()
    {}
    let held = amount(&helped.db, SWORD);
    for _ in 0..3 {
        helped.put_down(SWORD, 1).await;
    }
    helped.switch(LOOTS).await;
    helped.told("SMT_INVEN_FULL").await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let frames = helped.alice.frames_so_far().await;
    let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    let loud = [opcode::S_SYSTEM_MESSAGE, opcode::S_LOOT_DROPITEM];
    assert_eq!(codes.filter(|code| loud.contains(code)).count(), 0);
    assert_eq!(amount(&helped.db, SWORD), held);
    helped.end().await;
}

#[tokio::test]
async fn switches_are_remembered_and_what_no_pet_does_yet_is_refused() {
    let mut helped = Helped::new(2).await;
    helped.press(GATHERS).await;
    helped.told("SMT_PET_CANT_ACTION_ORDER").await;
    // Neither the bank, which is no switch, nor what it cannot do, nor another actor answer.
    helped.press(21).await;
    helped.press(151).await;
    helped.actor += 1;
    helped.press(LOOTS).await;
    helped.actor -= 1;
    assert_eq!(helped.switch(LOOTS).await, [LOOTS]);
    assert_eq!(helped.switch(LOOTS_GOLD).await, [LOOTS_GOLD]);
    let Helped {
        alice,
        db,
        address,
        server,
        _temp,
        ..
    } = helped;
    drop(alice);
    let mut alice = relog(&db, address, "first", 1).await;
    let back = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    let on = back.Abilities.iter().filter(|ability| ability.Active);
    assert_eq!(on.map(|own| own.Id).collect::<Vec<_>>(), [LOOTS_GOLD]);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_tired_pet_eats_and_works_again() {
    let mut helped = Helped::new(1).await;
    let id = helped.pet.CompanionId;
    let tire = |helped: &Helped, energy: i32| {
        let sql = rusqlite::Connection::open(helped._temp.path().join("test.db")).unwrap();
        let set = "UPDATE owned_companions SET energy=?1";
        sql.execute(set, [energy]).unwrap();
    };
    let meal = |amount: i32| C_USE_SERVANT_FEED_ITEM {
        CompanionId: id,
        Item: i64::from(FOOD),
        Amount: amount,
    };
    helped.alice.send(meal(1)).await;
    helped.told("SMT_CANNOT_USE_PET_FEED_FULL").await;

    // Food that hangs on a letter is not eaten.
    tire(&helped, 50);
    let write = C_REQUEST_CONTRACT {
        Type: 8,
        ..Default::default()
    };
    helped.alice.send(write).await;
    let contract = helped.alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    let kind = C_SET_SEND_PARCEL_TYPE {
        ContractId: contract,
        Type: 1,
    };
    helped.alice.send(kind).await;
    let bag = tera_database::Container::Inventory;
    let bag = helped.db.lock().items(1, bag).unwrap();
    let food = bag.iter().find(|held| held.template == FOOD).unwrap().db_id;
    let attached = mail::attach(contract, food as u64, FOOD, 1);
    helped.alice.send(attached).await;
    let attached = helped.alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await;
    assert!(attached.Success);
    helped.alice.send(meal(1)).await;
    helped.told("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    assert_eq!(amount(&helped.db, FOOD), 4);
    let close = C_CANCEL_CONTRACT {
        Type: 8,
        Id: contract,
    };
    helped.alice.send(close).await;

    // Under a tenth of its energy it does not work.
    summon(&mut helped.alice, &helped.pet).await;
    tire(&helped, 9);
    summon(&mut helped.alice, &helped.pet).await;
    helped.actor = helped
        .alice
        .receive_next::<S_REQUEST_SPAWN_SERVANT>()
        .await
        .GameId;
    helped.press(LOOTS).await;
    helped.told("SMT_PET_CANT_ACTION_NO_ENERGY").await;
    let ask = C_REQUEST_ACTIVE_SERVANT_ENERGY::default();
    helped.alice.send(ask).await;
    let energy = helped
        .alice
        .receive_next::<S_RESPONSE_ACTIVE_SERVANT_ENERGY>()
        .await;
    assert_eq!(
        (energy.CompanionId, energy.Energy, energy.MaxEnergy),
        (id, 9, 100)
    );

    helped.alice.send(meal(2)).await;
    helped.told("SMT_USE_PET_FEED").await;
    helped.told("SMT_PET_LEVELUP").await;
    let told = helped.alice.receive_next::<S_CHANGE_SERVANT_ENERGY>().await;
    assert_eq!((told.CompanionId, told.Energy), (id, 69));
    let shown = helped
        .alice
        .receive_next::<S_REQUEST_SERVANT_INFO_LIST>()
        .await;
    let pet = &shown.Servants[0];
    assert_eq!(
        (pet.Level, pet.Exp, amount(&helped.db, FOOD)),
        (2, 1_367, 2)
    );
    assert_eq!(helped.switch(LOOTS).await, [LOOTS]);

    // Without any energy it does not even come, but it can be fed.
    summon(&mut helped.alice, &helped.pet).await;
    tire(&helped, 0);
    summon(&mut helped.alice, &helped.pet).await;
    helped.told("SMT_CANNOT_SPAWN_PET_LACK_ENERGY").await;
    helped.alice.send(meal(1)).await;
    helped.told("SMT_USE_PET_FEED").await;
    summon(&mut helped.alice, &helped.pet).await;
    let out = helped.alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!(out.Energy, 30);
    helped.end().await;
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

#[tokio::test]
async fn a_companion_gets_a_name_and_is_let_go() {
    const VOUCHER: u32 = 206_910;
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = companion_world(&temp, 10);
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
             VALUES (1,{VOUCHER},0,20,1);"
        ))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let pet = adopt(&mut alice, PET_ITEM).await;
    let rename = |name: &str| C_CHANGE_SERVANT_NAME {
        Name: name.into(),
        CompanionId: pet.CompanionId,
    };
    let said = |name: &str| tera_protocol::sysmsg::format(name, &[]);

    // The first name is free, also while the pet is not out.
    alice.send(rename("Luna")).await;
    let named = alice.receive_next::<S_CHANGE_SERVANT_NAME>().await;
    assert_eq!((named.Name.as_str(), named.GameId), ("Luna", 0));
    assert_eq!(named.CompanionId, pet.CompanionId);
    assert_eq!(amount(&db, VOUCHER), 1);
    alice.send(rename("@servant:1")).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, said("SMT_RE_CONFIG_LETTER_RESTRICTION"));

    // The next one takes the voucher, and everybody near hears it.
    summon(&mut alice, &pet).await;
    let out = boris.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!(out.Name, "Luna");
    boris.send(rename("Mine")).await;
    alice.send(rename("Sol")).await;
    let named = boris.receive_next::<S_CHANGE_SERVANT_NAME>().await;
    assert_eq!((named.Name.as_str(), named.GameId), ("Sol", out.GameId));
    alice.receive_next::<S_CHANGE_SERVANT_NAME>().await;
    assert_eq!(amount(&db, VOUCHER), 0);
    alice.send(rename("Luna")).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    let voucher = said("SMT_CANNOT_SERVANTNAME_CHANGE_NO_ITEM");
    assert_eq!(refused.Message, voucher);

    // It stays while it is out, and with everybody but its owner.
    let release = C_DELETE_SERVANT {
        CompanionId: pet.CompanionId,
    };
    boris.send(release.clone()).await;
    alice.send(release.clone()).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, said("SMT_CANNOT_SERVANT_DELETE_SPAWNED"));
    assert_eq!(list(&mut alice, 0).await.Servants[0].Name, "Sol");
    summon(&mut alice, &pet).await;
    alice.receive_next::<S_REQUEST_DESPAWN_SERVANT>().await;
    alice.send(release).await;
    let gone = alice.receive_next::<S_DELETE_SERVANT>().await;
    assert!(gone.Success && gone.CompanionId == pet.CompanionId);
    assert!(list(&mut alice, 0).await.Servants.is_empty());
    drop((alice, boris));
    server.await.unwrap();
}

/// Which potion a pet uses and when is chosen in a window, and what it eats itself in another.
#[tokio::test]
async fn companions_use_potions_and_food_by_themselves() {
    const NURSE_ITEM: u32 = 299_031;
    const GOURMET_ITEM: u32 = 299_032;
    const POTION: u32 = 6_552;
    const BOX: u32 = 299_040;
    /// What pet 23 and pet 204 can do.
    const POTIONS: i32 = 141;
    const MEALS: i32 = 151;
    let temp = tempfile::tempdir().unwrap();
    let (db, _) = companion_world(&temp, 10);
    let sql = rusqlite::Connection::open(temp.path().join("test.db")).unwrap();
    sql.execute_batch(&format!(
        "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
         VALUES (1,{NURSE_ITEM},0,20,1),(1,{GOURMET_ITEM},0,21,1),(1,{POTION},0,22,3),
                (1,{BOX},0,23,1);
         UPDATE characters SET hp=1 WHERE id=1;"
    ))
    .unwrap();
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    file(
        "item_metadata.json",
        &format!(
            r#"{{"equipment":{{}},"categories":{{}},"cooldowns":{{"{POTION}":60}},
                "max_stacks":{{"{FOOD}":100,"{POTION}":100}}}}"#
        ),
    );
    file(
        "item_use.json",
        &format!(
            r#"[{{"TemplateId":{NURSE_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":23}},
                {{"TemplateId":{GOURMET_ITEM},"Category":"servant","CombatItemType":"GET_SERVANT","CompanionId":204}},
                {{"TemplateId":{POTION},"Category":"combat","CombatItemType":"DISPOSAL","HpDiff":5}}]"#
        ),
    );
    let npc = r#""Npc":{"HuntingZoneId":1023,"TemplateId":84000},"MaxEnergy":100,"MaxLevel":10"#;
    file(
        "companions.json",
        &format!(
            r#"{{"Storage":10,"Templates":[{{"Id":23,"Partner":false,{npc},"Name":"Nurse"}},
                {{"Id":204,"Partner":false,{npc},"Name":"Gourmet"}}],
                "Abilities":[{{"Id":141,"Work":8,"Switch":true,"Kind":4}},
                {{"Id":31,"Work":3,"Switch":true,"Kind":1}},
                {{"Id":151,"Work":10,"Switch":true,"Kind":5}}],
                "Foods":[{{"Item":{FOOD},"Energy":30,"Partner":false}}],"Levels":[1633,1936],
                "AutoMeals":[{{"Items":[{FOOD}],"Least":10,"Most":90}},{{"Items":[5],"Least":10,"Most":90}}],
                "AutoPotions":[{{"Items":[5,{POTION}],"Least":10,"Most":90}},{{"Items":[5],"Least":0,"Most":90}}]}}"#
        ),
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    // Nothing is chosen yet, and a box is no potion.
    alice
        .send(C_REQUEST_SERVANT_AUTO_POTION_INFO::default())
        .await;
    let shown = alice
        .receive_next::<S_REQUEST_SERVANT_AUTO_POTION_INFO>()
        .await;
    let unset = S_REQUEST_SERVANT_AUTO_POTION_INFO {
        FirstItem: 0,
        FirstPercent: 50,
        SecondItem: 0,
        SecondPercent: 50,
    };
    assert_eq!(shown, unset);
    for (item, kept) in [(BOX, 0), (POTION, POTION as i32)] {
        alice
            .send(C_CONFIRM_SERVANT_AUTO_POTION_INFO {
                FirstItem: item as i32,
                FirstPercent: 990,
                SecondItem: -1,
                SecondPercent: 30,
            })
            .await;
        alice
            .receive_next::<S_CONFIRM_SERVANT_AUTO_POTION_INFO>()
            .await;
        alice
            .send(C_REQUEST_SERVANT_AUTO_POTION_INFO::default())
            .await;
        let shown = alice
            .receive_next::<S_REQUEST_SERVANT_AUTO_POTION_INFO>()
            .await;
        let expected = S_REQUEST_SERVANT_AUTO_POTION_INFO {
            FirstItem: kept,
            FirstPercent: 90,
            SecondItem: 0,
            SecondPercent: 30,
        };
        assert_eq!(shown, expected);
    }

    // A potion that hangs on a letter stays there.
    let write = C_REQUEST_CONTRACT {
        Type: 8,
        ..Default::default()
    };
    alice.send(write).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice
        .send(C_SET_SEND_PARCEL_TYPE {
            ContractId: contract,
            Type: 1,
        })
        .await;
    let bag = tera_database::Container::Inventory;
    let bag = db.lock().items(1, bag).unwrap();
    let potion = bag.iter().find(|held| held.template == POTION).unwrap();
    alice
        .send(mail::attach(contract, potion.db_id as u64, POTION, 1))
        .await;
    alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await;
    let nurse = adopt(&mut alice, NURSE_ITEM).await;
    summon(&mut alice, &nurse).await;
    let out = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    let press = |actor: u64, ability: i32| C_SERVANT_ABILITY {
        GameId: actor,
        Ability: ability,
    };
    alice.send(press(out.GameId, POTIONS)).await;
    let on = alice.receive_next::<S_SERVANT_ABILITY>().await.Abilities;
    assert!(on.iter().any(|own| own.Id == POTIONS && own.Active));
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(amount(&db, POTION), 3);
    alice
        .send(C_CANCEL_CONTRACT {
            Type: 8,
            Id: contract,
        })
        .await;
    // Then one is used, and no other while it cools down.
    let cooldown = alice.receive_next::<S_START_COOLTIME_ITEM>().await;
    assert_eq!((cooldown.ItemId, cooldown.Cooldown), (POTION, 60));
    tokio::time::sleep(Duration::from_millis(2_600)).await;
    assert_eq!(amount(&db, POTION), 2);

    // The other pet eats at half its energy, once: then it has enough.
    let gourmet = adopt(&mut alice, GOURMET_ITEM).await;
    alice
        .send(C_CONFIRM_SERVANT_AUTO_FEED_INFO {
            FirstItem: FOOD as i32,
            FirstPercent: 50,
            SecondItem: FOOD as i32,
            SecondPercent: 50,
        })
        .await;
    alice
        .receive_next::<S_CONFIRM_SERVANT_AUTO_FEED_INFO>()
        .await;
    sql.execute("UPDATE owned_companions SET energy=40", [])
        .unwrap();
    summon(&mut alice, &gourmet).await;
    let mut out = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    while out.CompanionId != gourmet.CompanionId {
        out = alice.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    }
    alice.send(press(out.GameId, MEALS)).await;
    let fed = alice.receive_next::<S_CHANGE_SERVANT_ENERGY>().await;
    assert_eq!((fed.CompanionId, fed.Energy), (gourmet.CompanionId, 70));
    tokio::time::sleep(Duration::from_millis(2_600)).await;
    assert_eq!(amount(&db, FOOD), 3);
    // Presents are for partners.
    alice
        .send(C_REQUEST_SERVANT_AUTO_FEED_INFO::default())
        .await;
    let shown = alice
        .receive_next::<S_REQUEST_SERVANT_AUTO_FEED_INFO>()
        .await;
    assert_eq!((shown.FirstItem, shown.SecondItem), (FOOD as i32, 0));
    drop(alice);
    server.await.unwrap();
}
