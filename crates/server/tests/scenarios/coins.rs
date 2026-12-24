// SPDX-License-Identifier: AGPL-3.0-only

//! Adventure coins: what a run in a dungeon takes and when, and where coins come from.

use super::*;
use tera_database::Container;
use tera_protocol::sysmsg;

/// Bastion of Lok, where its list of an NPC leads to, and its last monster.
const LOK: i32 = 9087;
const DOOR: [f32; 3] = [76_339.0, 583.0, 310.0];
const DESTINATION: i32 = 2031501;
const PRICE: i32 = 40;
const MOST: i32 = 100;
const SWORD: i32 = 30_000;
/// 100 coins.
const COIN: i32 = 160_865;
/// Where the dungeons let out whoever cannot pay.
const EXIT: i32 = 7001;
const ARENA_EXIT: i32 = 7031;
/// What clears the dungeon, and what [`REQUEST`] asks for: two monsters.
const LAST: (u16, u32) = (487, 3006);
const ASKED: (u16, u32) = (487, 101);
const REQUEST: i32 = 800_001;
/// Celestial Arena is paid on entry, twice a day at most.
const ARENA: i32 = 9830;
const CHAMPION: (u16, u32) = (830, 2_000_104);
/// Paid on entry as well, but everybody shares it.
const SHARED: i32 = 9887;
const GUARDIAN: (u16, u32) = (887, 3006);
/// Every monster drops one.
const DROP: i32 = 777;

const QUESTS: &str = r#"[{"QuestId":800001,"IsMission":false,"Title":"Bastion of Lok","Tasks":[
    {"Id":1,"NextId":2,"Kind":2,"Objectives":[
        {"Targets":[{"HuntingZoneId":487,"TemplateId":101}],"RequiredCount":1}]},
    {"Id":2,"Kind":1,"Objectives":[
        {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]}]"#;

/// One request, which comes back after each report and leads into the dungeon.
fn vanguard() -> String {
    let letter = r#"{"Sender":"","Title":"","Body":""}"#;
    let [x, y, z] = DOOR;
    format!(
        r#"{{"FromLevel":20,"Reputation":609,"ResetWeekday":2,
        "Limits":[{{"MinLevel":10,"MaxLevel":70,
            "Total":16,"Dungeons":16,"Battlegrounds":16,"Fields":16}}],
        "WeeklyBonuses":[],"PayLetter":{letter},"BonusLetter":{letter},
        "Requests":[{{"Id":{REQUEST},"Kind":"Dungeon","QuestId":{REQUEST},"Category":1,
            "FullPay":true,"Repeats":true,"ItemLevel":0.0,"MinLevel":20,"MaxLevel":25,
            "KeepLevel":0,"Places":[{{"Id":1,"ZoneId":{LOK},"X":{x:?},"Y":{y:?},"Z":{z:?}}}],
            "Pay":[{{"Kind":"Money","ItemId":20000000,"Amount":1000}}]}}]}}"#
    )
}

struct World {
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    sql: rusqlite::Connection,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

impl World {
    /// Alice at level 20 with `coins`, next to an NPC that offers the dungeon. Its last monster
    /// has `hp` and stands up again at once.
    async fn new(coins: i32, hp: i64, connections: usize) -> Self {
        Self::with(coins, &[(LOK, LAST)], hp, connections).await
    }

    /// The same with `monsters` at the doors of their dungeons, each with a drop.
    async fn with(coins: i32, monsters: &[(i32, (u16, u32))], hp: i64, connections: usize) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        let sql = rusqlite::Connection::open(&path).unwrap();
        sql.busy_timeout(Duration::from_secs(5)).unwrap();
        sql.execute("UPDATE characters SET level=20", []).unwrap();
        for (owner, item, container, slot, amount) in [
            (1, SWORD, Container::Equipment, 1, 1),
            (2, SWORD, Container::Equipment, 1, 1),
            (1, COIN, Container::Inventory, 0, 2),
        ] {
            sql.execute(
                "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                 VALUES (?1,?2,?3,?4,?5)",
                (owner, item, container as u32, slot, amount),
            )
            .unwrap();
        }
        let write = |name: &str, text: &str| {
            std::fs::write(temp.path().join(name), text).unwrap();
        };
        write(
            "adventure_coins.json",
            &format!(
                r#"{{"Levels":[{{"Level":1,"Most":{MOST},"Growth":3}}],
                    "Prices":{{"{LOK}":{PRICE},"{ARENA}":{PRICE},"{SHARED}":{PRICE}}}}}"#
            ),
        );
        write(
            "teleport_destinations.json",
            &format!(
                r#"[{{"Id":{DESTINATION},"Continent":{LOK},"Name":"@dungeon:{LOK}",
                    "Dungeon":true,"Conditions":[]}}]"#
            ),
        );
        write(
            "item_use.json",
            &format!(
                r#"[{{"TemplateId":{COIN},"Name":"Adventure Coin (100)","Category":"coin","VehicleId":0,
                    "CombatItemType":"DISPOSAL","LinkSkillId":63005654}}]"#
            ),
        );
        write(
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
                "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
        );
        write("quests.json", QUESTS);
        write("vanguard.json", &vanguard());
        let [x, y, z] = DOOR;
        let monsters: Vec<String> = monsters
            .iter()
            .map(|(dungeon, (zone, template))| {
                format!(
                    r#"{{"Npc":{{"HuntingZoneId":{zone},"TemplateId":{template}}},
                    "Name":"Guardian","Level":20,"MaxHp":{hp},"Exp":0,
                    "Behavior":{{"RespawnMs":100}},
                    "Loot":[{{"ItemId":{DROP},"MinAmount":1,"MaxAmount":1,
                        "ChanceBasisPoints":10000}}],
                    "Spawns":[{{"ZoneId":{dungeon},"X":{},"Y":{y},"Z":{z}}}]}}"#,
                    x + 20.0
                )
            })
            .collect();
        write(
            "gameplay.json",
            &format!(
                r#"{{"Npcs":[{},
                    {{"Npc":{{"HuntingZoneId":203,"TemplateId":1501}},"Name":"Guide",
                    "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
                    "Spawns":[{{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}}]}}]}}"#,
                monsters.join(",")
            ),
        );
        write(
            "dungeon_matching.json",
            &format!(
                r#"{{"Dungeons":[{{"Id":{LOK},"Composition":1,"MinLevel":1,"MaxLevel":70,
                        "MinItemLevel":0.0,"Coins":{PRICE}}}],
                    "Compositions":[{{"Id":1,"Members":1,"Least":[0,0,0],"Most":[1,1,1]}}],
                    "ClassRoles":[{{"Class":0,"Role":"Damage"}}]}}"#
            ),
        );
        let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        catalog
            .load_gameplay_rules(&temp.path().join("gameplay.json"))
            .unwrap();
        // An event makes the dungeon one that starts over.
        let events = format!(
            r#"{{"dungeonEvents": [
                {{"zoneId": {LOK}, "trigger": "initialize", "tasks": [
                    {{"action": {{"flag": {{"name": "open", "value": 1}}}}}}]}},
                {{"zoneId": {ARENA}, "trigger": "initialize", "tasks": [
                    {{"action": {{"flag": {{"name": "open", "value": 1}}}}}}]}},
                {{"zoneId": {SHARED}, "trigger": "initialize", "tasks": [
                    {{"action": {{"flag": {{"name": "open", "value": 1}}}}}}]}}]}}"#
        );
        catalog.apply_world_content(&events).unwrap();
        let catalog = Arc::new(catalog);
        let (address, server) =
            host_test_world(db.clone(), catalog.clone(), None, connections).await;
        db.lock().add_coins(1, coins - MOST).unwrap();
        Self {
            db,
            catalog,
            sql,
            address,
            server,
            _temp: temp,
        }
    }

    /// The same store in a server that starts anew, once the last client of this one has left.
    async fn started_again(self, connections: usize) -> Self {
        self.server.await.unwrap();
        let (address, server) =
            host_test_world(self.db.clone(), self.catalog.clone(), None, connections).await;
        Self {
            address,
            server,
            ..self
        }
    }

    /// Alice in the world, once her last session has ended.
    async fn alice(&self) -> TestClient {
        self.wait_for_alice().await;
        self.enter("first", 1).await
    }

    /// Enters the world. What comes on entry depends on the request the character has.
    async fn enter(&self, account: &str, id: i32) -> TestClient {
        let mut client = TestClient::select(self.address, account, id).await;
        arrive(&mut client).await;
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                // The greeting comes last.
                opcode::S_CHAT => return client,
                opcode::S_PLAYER_STAT_UPDATE => {
                    client.stats = S_PLAYER_STAT_UPDATE::decode(&packet).unwrap();
                }
                _ => {}
            }
        }
    }

    async fn wait_for_alice(&self) {
        loop {
            {
                let mut store = self.db.lock();
                if store.select("first", 1).unwrap().is_some() {
                    store.release(1);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn coins(&self) -> i32 {
        self.db.lock().coins(1).unwrap().amount
    }

    /// Entries into the dungeon, on whatever day.
    fn entries(&self) -> u32 {
        let sql = "SELECT COALESCE(SUM(entries),0) FROM character_dungeon_entries";
        self.sql.query_row(sql, [], |row| row.get(0)).unwrap()
    }
}

async fn console(client: &mut TestClient, line: &str) {
    client
        .send(C_CHAT {
            Message: line.into(),
            Channel: 0,
        })
        .await;
}

async fn arrive(client: &mut TestClient) {
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
}

/// Goes to a place by console and loads it.
async fn go(client: &mut TestClient, zone: i32, [x, y, z]: [f32; 3]) {
    console(client, &format!("/@teleport {zone} {x} {y} {z}")).await;
    assert_eq!(client.receive_next::<S_LOAD_TOPO>().await.Zone, zone);
    arrive(client).await;
}

async fn enter(client: &mut TestClient) {
    go(client, LOK, DOOR).await;
    assert_eq!(
        client.receive_next::<S_ENTER_DUNGEON>().await.Id,
        LOK as u32
    );
}

const OUTSIDE: [f32; 3] = [16_260.0, 1_253.0, -4_410.0];

async fn swing(client: &mut TestClient) {
    let [x, y, z] = DOOR;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: x,
            Y: y,
            Z: z,
            DestX: x + 20.0,
            DestY: y,
            DestZ: z,
            ..Default::default()
        })
        .await;
}

fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
    let kind = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == P::OPCODE;
    let packets = frames.iter().filter(kind);
    packets.map(|frame| P::decode(frame).unwrap()).collect()
}

fn says(frames: &[Vec<u8>], message: &str) -> bool {
    let wanted = format!("@{}", sysmsg::id(message).unwrap());
    all::<S_SYSTEM_MESSAGE>(frames)
        .iter()
        .any(|said| said.Message.split('\x0b').next() == Some(wanted.as_str()))
}

/// What the client is told about coins, as `(current, maximum)`.
fn told(frames: &[Vec<u8>]) -> Vec<(i32, i32)> {
    let coins: Vec<S_PLAYER_CHANGE_ACTPOINT> = all(frames);
    coins
        .iter()
        .map(|coins| (coins.Current, coins.Max))
        .collect()
}

/// Swings until a frame of `kind` has come; returns all until the end of that swing, or until
/// the player is taken elsewhere.
async fn swing_until(client: &mut TestClient, kind: u16) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    for _ in 0..100 {
        swing(client).await;
        loop {
            let packet = client.read().await;
            let code = field_u16(&packet, 2).unwrap();
            frames.push(packet);
            if [opcode::S_ACTION_END, opcode::S_LOAD_TOPO].contains(&code) {
                break;
            }
        }
        if frames
            .iter()
            .any(|frame| field_u16(frame, 2).unwrap() == kind)
        {
            return frames;
        }
    }
    let kinds = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    panic!(
        "no {kind} among {:?}",
        kinds.collect::<std::collections::BTreeSet<_>>()
    );
}

#[tokio::test]
async fn a_run_costs_coins_when_its_fight_begins_and_every_clear_ends_one() {
    let world = World::new(MOST, 1, 1).await;
    let mut alice = world.alice().await;
    let entry = alice.stats.clone();
    assert_eq!((entry.AdventureCoins, entry.AdventureCoinsMax), (100, 100));
    enter(&mut alice).await;
    // A look inside costs nothing.
    assert!(told(&alice.frames_so_far().await).is_empty());
    assert_eq!((world.coins(), world.entries()), (MOST, 0));

    // The first strike kills already, and the clear belongs to the run it pays for.
    let frames = swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!(told(&frames), [(60, 100)]);
    assert!(says(&frames, "SMT_GRANT_DUNGEON_COOLTIME_AND_COUNT"));
    assert_eq!((world.coins(), world.entries()), (60, 1));
    let clears = |world: &World| world.db.lock().dungeon_clears(1).unwrap();
    assert_eq!(clears(&world), [(LOK, 1)]);

    // Whoever waits for the monster to stand up again pays for the next run.
    let frames = swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!(told(&frames), [(20, 100)]);
    assert_eq!((clears(&world), world.entries()), (vec![(LOK, 2)], 2));

    // With too few it is out, and the kill counts for nothing.
    let frames = swing_until(&mut alice, opcode::S_PLAYER_LACK_OF_ACTPOINT).await;
    assert_eq!(told(&frames), []);
    assert_eq!(all::<S_LOAD_TOPO>(&frames)[0].Zone, EXIT);
    assert_eq!((clears(&world), world.entries()), (vec![(LOK, 2)], 2));
    assert_eq!(world.coins(), 20);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_relog_and_a_way_outside_cost_no_second_time() {
    let world = World::new(MOST, 100_000_000, 3).await;
    let mut alice = world.alice().await;
    enter(&mut alice).await;
    swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    drop(alice);

    let mut alice = world.alice().await;
    assert_eq!(alice.stats.AdventureCoins, 60);
    let frames = swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(told(&frames), []);
    go(&mut alice, 5, OUTSIDE).await;
    enter(&mut alice).await;
    let frames = swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(told(&frames), []);
    assert_eq!((world.coins(), world.entries()), (60, 1));
    // Nor does a look into another dungeon.
    go(&mut alice, 2100, DOOR).await;
    alice.receive_next::<S_ENTER_DUNGEON>().await;
    enter(&mut alice).await;
    let frames = swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(told(&frames), []);

    // After a long time outside it is another run.
    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    let sql = "UPDATE character_dungeon_runs SET left_at=left_at-1000";
    assert_eq!(world.sql.execute(sql, []).unwrap(), 2);
    enter(&mut alice).await;
    let frames = swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!(told(&frames), [(20, 100)]);

    // Three hours end it inside as well. The next fight cannot be paid.
    drop(alice);
    world.wait_for_alice().await;
    let sql = "UPDATE character_dungeon_runs SET paid_at=paid_at-10800";
    world.sql.execute(sql, []).unwrap();
    let mut alice = world.alice().await;
    alice.receive_next::<S_PLAYER_LACK_OF_ACTPOINT>().await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, EXIT);
    drop(alice);
    world.server.await.unwrap();
}

/// Asks the guide for the way into the dungeon.
async fn ask(client: &mut TestClient, guide: u64) {
    client.send(C_NPC_CONTACT { GameId: guide }).await;
    for page in 0..2 {
        let menu = client.receive_next::<S_DIALOG>().await;
        let index = menu.Buttons[0].Index;
        client
            .send(C_DIALOG {
                Id: menu.Id,
                Index: if page == 0 { 1 } else { index },
                ..Default::default()
            })
            .await;
    }
}

#[tokio::test]
async fn an_npc_leads_back_into_the_paid_copy_of_the_party() {
    let world = World::new(PRICE, 100_000_000, 1).await;
    let mut alice = world.alice().await;
    let request = C_MATCH_ADD {
        Contents: vec![MatchRequest {
            Id: LOK,
            ..Default::default()
        }],
        Members: vec![MatchRequestMember {
            PlayerId: 1,
            Role: 1,
        }],
        ..Default::default()
    };
    alice.send(request).await;
    alice.receive_next::<S_FIN_INTER_PARTY_MATCH>().await;
    let now = C_ENTER_DUNGEON {
        Id: LOK,
        ..Default::default()
    };
    alice.send(now).await;
    alice.receive_next::<S_LOAD_TOPO>().await;
    arrive(&mut alice).await;
    swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!((world.coins(), world.entries()), (0, 1));

    go(&mut alice, 5, OUTSIDE).await;
    let guide = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    // Nobody is teleported out of a fight.
    while alice.receive_next::<S_USER_STATUS>().await.Status != 0 {}
    ask(&mut alice, guide).await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, LOK);
    arrive(&mut alice).await;
    // Another strike costs nothing.
    let frames = swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert!(all::<S_PLAYER_LACK_OF_ACTPOINT>(&frames).is_empty());
    assert_eq!((world.coins(), world.entries()), (0, 1));
    drop(alice);
    world.server.await.unwrap();
}

/// A cleared dungeon takes nothing from anybody any more: who cleared it goes out and in, and
/// others are turned away at the door.
#[tokio::test]
async fn nobody_pays_for_a_dungeon_that_others_have_cleared() {
    let world = World::with(MOST, &[(SHARED, GUARDIAN)], 1, 2).await;
    let mut alice = world.alice().await;
    go(&mut alice, SHARED, DOOR).await;
    alice.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(world.db.lock().dungeon_clears(1).unwrap(), [(SHARED, 1)]);
    assert_eq!((world.coins(), world.entries()), (60, 1));

    let mut boris = world.enter("second", 2).await;
    console(&mut boris, &format!("/@teleport {SHARED} 76339 583 310")).await;
    assert_eq!(boris.receive_next::<S_LOAD_TOPO>().await.Zone, SHARED);
    arrive(&mut boris).await;
    assert_eq!(boris.receive_next::<S_LOAD_TOPO>().await.Zone, EXIT);
    assert_eq!(world.db.lock().coins(2).unwrap().amount, MOST);

    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    go(&mut alice, SHARED, DOOR).await;
    alice.receive_next::<S_ENTER_DUNGEON>().await;
    let frames = alice.frames_so_far().await;
    assert_eq!(told(&frames), []);
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
    assert_eq!((world.coins(), world.entries()), (60, 1));
    drop((alice, boris));
    world.server.await.unwrap();
}

/// Everybody is gone and the dungeon has started over: nobody stands among its new monsters, and
/// nobody plays them for the price of the last run.
#[tokio::test]
async fn a_dungeon_that_started_over_is_another_run() {
    let world = World::new(MOST, 100_000_000, 1).await;
    let mut alice = world.alice().await;
    enter(&mut alice).await;
    swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    drop(alice);

    let world = world.started_again(1).await;
    let mut alice = world.alice().await;
    assert_eq!(alice.entry.Zone, EXIT);
    assert_eq!((world.coins(), world.entries()), (60, 1));
    enter(&mut alice).await;
    let frames = swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!(told(&frames), [(20, 100)]);
    assert_eq!((world.coins(), world.entries()), (20, 2));
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn who_has_too_few_coins_stays_outside_until_an_item_gives_more() {
    let world = World::new(PRICE - 1, 1, 1).await;
    let mut alice = world.alice().await;
    let guide = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    ask(&mut alice, guide).await;
    alice.receive_next::<S_PLAYER_LACK_OF_ACTPOINT>().await;
    assert!(all::<S_LOAD_TOPO>(&alice.frames_so_far().await).is_empty());
    // By another way it is sent out again.
    go(&mut alice, LOK, DOOR).await;
    alice.receive_next::<S_PLAYER_LACK_OF_ACTPOINT>().await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, EXIT);
    arrive(&mut alice).await;
    alice.frames_so_far().await;
    assert_eq!((world.coins(), world.entries()), (PRICE - 1, 0));

    // An item goes above the maximum; the next one finds no place.
    let item = C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: COIN as u32,
        ..Default::default()
    };
    alice.send(item.clone()).await;
    let frames = alice.frames_so_far().await;
    assert_eq!(told(&frames), [(139, 100)]);
    assert!(says(&frames, "SMT_ACTPOINT_LOOTING"));
    alice.send(item).await;
    let frames = alice.frames_so_far().await;
    assert!(says(&frames, "SMT_ALREADY_MAXIMUM_ACTPOINT"));
    let bag = world.db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!((bag[0].amount, world.coins()), (1, 139));
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn coins_grow_in_the_world_and_in_the_lobby_and_a_level_fills_them() {
    let world = World::new(10, 1, 2).await;
    // The next three are due in seven seconds, once she is in the world.
    let sql = "UPDATE character_coins SET since=since-173";
    assert_eq!(world.sql.execute(sql, []).unwrap(), 1);
    let mut alice = world.alice().await;
    let grown = alice.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    assert_eq!((grown.Current, grown.Max), (13, 100));
    console(&mut alice, "/@level 21").await;
    let full = alice.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    assert_eq!((full.Current, world.coins()), (100, 100));
    drop(alice);

    let mut lobby = TestClient::handshake(world.address).await;
    let mut login = vec![10, 0, 0, 0, 0, 0];
    login.extend("first".encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    lobby
        .write(frame(opcode::C_LOGIN_ARBITER, &login).unwrap())
        .await;
    world.db.lock().add_coins(1, -70).unwrap();
    lobby
        .write(frame(opcode::C_GET_USER_LIST, &[]).unwrap())
        .await;
    let list = lobby.receive_next::<S_GET_USER_LIST>().await;
    let entry = list.Characters.iter().find(|entry| entry.Id == 1).unwrap();
    assert_eq!((entry.AdventureCoins, entry.MaxAdventureCoins), (30, 100));
    let sql = "UPDATE character_coins SET since=since-3*180";
    world.sql.execute(sql, []).unwrap();
    lobby
        .write(frame(opcode::C_LOBBY_REFRESH_ACTPOINT, &[]).unwrap())
        .await;
    let coins = lobby.receive_next::<S_LOBBY_REFRESH_ACTPOINT>().await;
    let entry = &coins.Characters[0];
    assert_eq!((entry.CharacterId, entry.Current, entry.Max), (1, 39, 100));
    drop(lobby);
    world.server.await.unwrap();
}

/// Reports the request; whether it was paid.
async fn report(client: &mut TestClient) -> bool {
    client
        .send(C_COMPLETE_DAILY_EVENT { Request: REQUEST })
        .await;
    let frames = client.frames_so_far().await;
    !all::<S_REMOVE_EVENT_MATCHING_QUEST>(&frames).is_empty()
}

#[tokio::test]
async fn a_request_for_a_monster_that_clears_nothing_costs_a_run_each_time() {
    let world = World::with(MOST, &[(LOK, ASKED)], 1, 1).await;
    let mut alice = world.alice().await;
    enter(&mut alice).await;
    for (left, entries) in [(60, 1), (20, 2)] {
        let frames = swing_until(&mut alice, opcode::S_COMPLETE_EVENT_MATCHING_QUEST).await;
        assert_eq!(told(&frames), [(left, 100)]);
        assert_eq!((world.coins(), world.entries()), (left, entries));
        assert!(report(&mut alice).await);
    }
    // It has come back a third time, but there is nothing left to pay the run with.
    let frames = swing_until(&mut alice, opcode::S_PLAYER_LACK_OF_ACTPOINT).await;
    assert!(all::<S_COMPLETE_EVENT_MATCHING_QUEST>(&frames).is_empty());
    arrive(&mut alice).await;
    assert!(!report(&mut alice).await);
    assert!(world.db.lock().dungeon_clears(1).unwrap().is_empty());
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_relog_after_the_clear_costs_nothing() {
    let world = World::with(60, &[(ARENA, CHAMPION)], 1, 2).await;
    let mut alice = world.alice().await;
    go(&mut alice, ARENA, DOOR).await;
    // Paid at the door.
    let paid = alice.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    assert_eq!((paid.Current, world.entries()), (20, 1));
    let frames = swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(told(&frames), []);
    assert_eq!(world.db.lock().dungeon_clears(1).unwrap(), [(ARENA, 1)]);
    drop(alice);

    // Its copy of the arena is gone: it comes out at the exit, and nothing is taken.
    let mut alice = world.alice().await;
    let frames = alice.frames_so_far().await;
    assert!(all::<S_PLAYER_LACK_OF_ACTPOINT>(&frames).is_empty());
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
    assert_eq!(alice.entry.Zone, ARENA_EXIT);
    assert_eq!((world.coins(), world.entries()), (20, 1));
    // Too poor for another run.
    go(&mut alice, ARENA, DOOR).await;
    alice.receive_next::<S_PLAYER_LACK_OF_ACTPOINT>().await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, ARENA_EXIT);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_stance_brought_along_is_no_fight_of_the_run() {
    let world = World::new(MOST, 100_000_000, 1).await;
    let mut alice = world.alice().await;
    let [x, y, z] = OUTSIDE;
    alice
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: x,
            Y: y,
            Z: z,
            DestX: x,
            DestY: y,
            DestZ: z,
            ..Default::default()
        })
        .await;
    assert_eq!(alice.receive_next::<S_USER_STATUS>().await.Status, 1);
    // Else she would swing in the very moment she enters.
    tokio::time::sleep(Duration::from_millis(1)).await;
    enter(&mut alice).await;
    for _ in 0..3 {
        assert_eq!(told(&alice.frames_so_far().await), []);
    }
    assert_eq!((world.coins(), world.entries()), (MOST, 0));
    let frames = swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!(told(&frames), [(60, 100)]);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn after_a_refused_kill_the_next_of_the_swing_counts_nothing_and_the_party_gets_the_drops() {
    let world = World::with(60, &[(LOK, LAST), (LOK, ASKED)], 1, 2).await;
    let mut alice = world.alice().await;
    let mut boris = world.enter("second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    enter(&mut alice).await;
    enter(&mut boris).await;
    // One swing kills both and pays one run.
    let frames = swing_until(&mut alice, opcode::S_COMPLETE_EVENT_MATCHING_QUEST).await;
    assert_eq!(told(&frames), [(20, 100)]);
    assert!(report(&mut alice).await);
    assert_eq!(world.db.lock().dungeon_clears(1).unwrap(), [(LOK, 1)]);
    boris.frames_after(&mut alice).await;

    // The next swing kills both again. She cannot pay for the first, and the second is no gift.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let frames = swing_until(&mut alice, opcode::S_PLAYER_LACK_OF_ACTPOINT).await;
    assert!(all::<S_COMPLETE_EVENT_MATCHING_QUEST>(&frames).is_empty());
    assert!(all::<S_SPAWN_DROPITEM>(&frames).is_empty());
    arrive(&mut alice).await;
    assert!(!report(&mut alice).await);
    assert_eq!(world.db.lock().dungeon_clears(1).unwrap(), [(LOK, 1)]);
    // Both drops lie where the monsters fell and belong to Boris too.
    let mut drops: Vec<S_SPAWN_DROPITEM> = Vec::new();
    while drops.len() < 2 {
        drops.extend(all::<S_SPAWN_DROPITEM>(&boris.frames_so_far().await));
    }
    for drop in &drops {
        assert_eq!(drop.Item, DROP as u32);
        let owners: Vec<_> = drop.Owners.iter().map(|owner| owner.PlayerId).collect();
        assert!(owners.contains(&2), "{owners:?}");
    }
    // Boris shares both kills and can pay for a second run.
    assert_eq!((world.coins(), world.entries()), (20, 1 + 2));
    assert!(all::<S_SPAWN_DROPITEM>(&alice.frames_so_far().await).is_empty());
    drop(alice);
    drop(boris);
    world.server.await.unwrap();
}
