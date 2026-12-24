// SPDX-License-Identifier: AGPL-3.0-only

//! Adventure coins: what a run in a dungeon takes and when, and where coins come from.

use super::*;
use tera_database::Container;

/// Bastion of Lok, where its list of an NPC leads to, and its last monster.
const LOK: i32 = 9087;
/// A dungeon that takes neither coins nor an entry of the day.
const FREE: i32 = 3017;
/// The last dungeon of the main story. An event brings its boss.
const END: i32 = 3011;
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
/// One that nothing is paid for.
const OTHER: (u16, u32) = (487, 102);
const REQUEST: i32 = 800_001;
/// Celestial Arena is paid on entry, twice a day at most.
const ARENA: i32 = 9830;
const CHAMPION: (u16, u32) = (830, 2_000_104);
/// Paid on entry as well.
const CANYON: i32 = 9887;
const GUARDIAN: (u16, u32) = (887, 3006);
/// A place in it whose revive point is inside as well.
const DEEP: [f32; 3] = [71_500.0, 11_500.0, 0.0];
/// Every monster drops one.
const DROP: i32 = 777;

const QUESTS: &str = r#"[{"QuestId":800001,"IsMission":false,"Title":"Bastion of Lok","Tasks":[
    {"Id":1,"NextId":2,"Kind":2,"Objectives":[
        {"Targets":[{"HuntingZoneId":487,"TemplateId":101}],"RequiredCount":1}]},
    {"Id":2,"Kind":1,"Objectives":[
        {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":5003,"IsMission":false,"Title":"Guards","Tasks":[
    {"Id":1,"NextId":2,"Kind":2,"Objectives":[
        {"Targets":[{"HuntingZoneId":487,"TemplateId":102}],"RequiredCount":4}]},
    {"Id":2,"Kind":1,"Objectives":[
        {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":5004,"IsMission":false,"Title":"Free Guards","Tasks":[
    {"Id":1,"NextId":2,"Kind":2,"Objectives":[
        {"Targets":[{"HuntingZoneId":3017,"TemplateId":102}],"RequiredCount":4}]},
    {"Id":2,"Kind":1,"Objectives":[
        {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":5002,"IsMission":true,"Title":"An End to War","Tasks":[
    {"Id":11,"Kind":2,"Objectives":[
        {"Targets":[{"HuntingZoneId":3011,"TemplateId":2007}],"RequiredCount":1}]}]}]"#;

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
            put(&temp, name, text);
        };
        write(
            "adventure_coins.json",
            &format!(
                r#"{{"Levels":[{{"Level":1,"Most":{MOST},"Growth":3}}],
                    "Prices":{{"{LOK}":{PRICE},"{ARENA}":{PRICE},"{CANYON}":{PRICE}}}}}"#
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
                    "Name":"Guardian","Level":20,"MaxHp":{hp},"Exp":5,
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
        let events = format!(
            r#"{{"dungeonEvents": [
                {{"zoneId": {LOK}, "trigger": "initialize", "tasks": [
                    {{"action": {{"flag": {{"name": "open", "value": 1}}}}}}]}},
                {{"zoneId": {ARENA}, "trigger": "initialize", "tasks": [
                    {{"action": {{"flag": {{"name": "open", "value": 1}}}}}}]}},
                {{"zoneId": {CANYON}, "trigger": "initialize", "tasks": [
                    {{"action": {{"flag": {{"name": "open", "value": 1}}}}}}]}},
                {{"zoneId": {FREE}, "trigger": "initialize", "tasks": [
                    {{"action": {{"flag": {{"name": "open", "value": 1}}}}}}]}},
                {{"zoneId": {END}, "trigger": "initialize", "tasks": [
                    {{"action": {{"spawn": 77}}}}]}}],
              "eventTerritories": [{{"id": 77, "eventOnly": true, "npcs": [
                {{"npc": {{"huntingZoneId": 3011, "templateId": 2007}},
                    "x": {}, "y": {y}, "z": {z}}}]}}]}}"#,
            x + 20.0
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

/// Lets all dungeons of a player without a party begin anew.
async fn reset(client: &mut TestClient) {
    client.send(C_RESET_ALL_DUNGEON {}).await;
    let done = tera_protocol::sysmsg::format("SMT_RESET_DUNGEON_GET_OUT", &[]);
    while client.receive_next::<S_SYSTEM_MESSAGE>().await.Message != done {}
}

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

    // The monster does not stand up again, however long somebody waits for it.
    tokio::time::sleep(Duration::from_millis(500)).await;
    for _ in 0..3 {
        let frames = swing_until(&mut alice, opcode::S_ACTION_END).await;
        assert_eq!(told(&frames), []);
        assert!(all::<S_EACH_SKILL_RESULT>(&frames).is_empty());
    }
    assert_eq!((clears(&world), world.entries()), (vec![(LOK, 1)], 1));

    // The next one is in the next dungeon, and that is another run.
    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    reset(&mut alice).await;
    enter(&mut alice).await;
    let frames = swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!(told(&frames), [(20, 100)]);
    assert_eq!((clears(&world), world.entries()), (vec![(LOK, 2)], 2));

    // With too few nobody comes in.
    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    reset(&mut alice).await;
    go(&mut alice, LOK, DOOR).await;
    alice.receive_next::<S_PLAYER_LACK_OF_ACTPOINT>().await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, EXIT);
    assert_eq!((world.coins(), world.entries()), (20, 2));
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_relog_and_a_way_outside_cost_no_second_time() {
    let world = World::new(MOST, 100_000_000, 2).await;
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

    // Another dungeon is another run.
    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    reset(&mut alice).await;
    enter(&mut alice).await;
    let frames = swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!(told(&frames), [(20, 100)]);

    drop(alice);
    world.server.await.unwrap();
}

/// 9047 may be entered three times a day. It ends with the last step out of it, and the next one,
/// with all its monsters, takes another entry.
#[tokio::test]
async fn a_dungeon_that_is_not_kept_is_another_run_each_time() {
    const SHORT: i32 = 9047;
    let world = World::with(MOST, &[(SHORT, OTHER)], 100_000_000, 1).await;
    let mut alice = world.alice().await;
    for entry in 1..=3 {
        go(&mut alice, SHORT, DOOR).await;
        alice.receive_next::<S_ENTER_DUNGEON>().await;
        swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
        alice.frames_so_far().await;
        assert_eq!(world.entries(), entry);
        go(&mut alice, 5, OUTSIDE).await;
        alice.receive_next::<S_SPAWN_ME>().await;
    }
    go(&mut alice, SHORT, DOOR).await;
    assert_ne!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, SHORT);
    drop(alice);
    world.server.await.unwrap();
}

/// She has killed the last boss of the main story before her quest was that far. It comes back for
/// that, but the clear and what it drops are given once for a copy.
#[tokio::test]
async fn a_boss_that_comes_back_for_a_quest_brings_no_second_clear() {
    let world = World::with(MOST, &[(END, (3011, 2007))], 1, 1).await;
    let guild = "INSERT INTO guilds(id, name, name_key, leader_id, founded)
             VALUES (7, 'Hunters', 'hunters', 1, 5);
         INSERT INTO guild_ranks(guild_id, id, name) VALUES (7, 1, 'Master');
         INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (1, 7, 1);";
    world.sql.execute_batch(guild).unwrap();
    // The quest of her guild counts dead monsters.
    let now = world.db.lock().clock().now();
    let accepted = world.db.lock().accept_guild_quest(1, 10_002, |_| 0, now);
    assert_eq!(accepted.unwrap(), Ok(7));
    let counted = || {
        let board = world.db.lock().guild_quest_board(7, 1, now).unwrap();
        board.running[0].value
    };
    let mut alice = world.alice().await;
    go(&mut alice, END, DOOR).await;
    let frames = swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(all::<S_PLAYER_CHANGE_EXP>(&frames).len(), 1);
    let mut drops = all::<S_SPAWN_DROPITEM>(&frames).len();
    drops += all::<S_SPAWN_DROPITEM>(&alice.frames_so_far().await).len();
    let clears = || world.db.lock().dungeon_clears(1).unwrap();
    assert_eq!((drops, clears()), (1, vec![(END, 1)]));
    assert_eq!(counted(), 1);

    let quest = tera_database::QuestStart {
        id: 5002,
        step: 11,
        target_count: 1,
    };
    assert!(world.db.lock().accept_quest(1, quest).unwrap());
    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    go(&mut alice, END, DOOR).await;
    // It takes a moment to come back.
    alice.frames_so_far().await;
    let frames = swing_until(&mut alice, opcode::S_ACTION_END).await;
    assert!(all::<S_EACH_SKILL_RESULT>(&frames).is_empty());
    tokio::time::sleep(Duration::from_millis(5_300)).await;
    let frames = swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert!(all::<S_SPAWN_DROPITEM>(&frames).is_empty());
    assert!(all::<S_PLAYER_CHANGE_EXP>(&frames).is_empty());
    let frames = alice.frames_so_far().await;
    // The drop of the first kill may still lie there; there is no other.
    assert!(all::<S_SPAWN_DROPITEM>(&frames).len() <= 1);
    assert_eq!((clears(), counted()), (vec![(END, 1)], 1));
    let journal = world.db.lock().quest_journal(1).unwrap();
    assert!(
        journal
            .iter()
            .all(|row| row.id != 5002 || row.completed || row.step != 11)
    );
    drop(alice);
    world.server.await.unwrap();
}

/// Her hunt asks for four, and one stands in the dungeon: it comes back until she has them, and not
/// again. Boris stands by. The first kill he shares would begin his run, but this one pays nobody
/// anything, so it costs him nothing.
#[tokio::test]
async fn one_that_comes_back_for_a_hunt_costs_who_stands_by_nothing() {
    let world = World::with(MOST, &[(LOK, OTHER)], 1, 2).await;
    let quest = tera_database::QuestStart {
        id: 5003,
        step: 1,
        target_count: 4,
    };
    assert!(world.db.lock().accept_quest(1, quest).unwrap());
    let mut alice = world.alice().await;
    let mut boris = world.enter("second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    go(&mut alice, LOK, DOOR).await;
    swing_until(&mut alice, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    go(&mut boris, LOK, DOOR).await;
    boris.frames_so_far().await;
    let step = || {
        let journal = world.db.lock().quest_journal(1).unwrap();
        let row = journal.into_iter().find(|row| row.id == 5003).unwrap();
        (row.step, row.progress)
    };
    assert_eq!(step(), (1, 1));
    for now in [(1, 2), (1, 3), (2, 0)] {
        tokio::time::sleep(Duration::from_millis(5_300)).await;
        swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
        alice.frames_so_far().await;
        assert_eq!(step(), now);
    }
    tokio::time::sleep(Duration::from_millis(5_300)).await;
    let frames = swing_until(&mut alice, opcode::S_ACTION_END).await;
    assert!(all::<S_EACH_SKILL_RESULT>(&frames).is_empty());
    let frames = boris.frames_so_far().await;
    assert!(told(&frames).is_empty());
    assert_eq!(world.db.lock().coins(2).unwrap().amount, MOST);
    drop((alice, boris));
    world.server.await.unwrap();
}

/// Alice hunts in a dungeon that costs nothing. Boris comes after the first kill and only stands by:
/// one that comes back counts for his hunt as well.
#[tokio::test]
async fn who_stands_by_in_a_free_dungeon_has_a_share_in_one_that_comes_back() {
    let world = World::with(MOST, &[(FREE, (3017, 102))], 1, 2).await;
    let quest = tera_database::QuestStart {
        id: 5004,
        step: 1,
        target_count: 4,
    };
    for owner in [1, 2] {
        assert!(world.db.lock().accept_quest(owner, quest).unwrap());
    }
    let progress = |owner| {
        let journal = world.db.lock().quest_journal(owner).unwrap();
        journal.iter().find(|row| row.id == 5004).unwrap().progress
    };
    let mut alice = world.alice().await;
    let mut boris = world.enter("second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    go(&mut alice, FREE, DOOR).await;
    swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    alice.frames_so_far().await;
    assert_eq!((progress(1), progress(2)), (1, 0));
    go(&mut boris, FREE, DOOR).await;
    tokio::time::sleep(Duration::from_millis(5_300)).await;
    swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    alice.frames_so_far().await;
    boris.frames_so_far().await;
    assert_eq!((progress(1), progress(2)), (2, 1));
    drop((alice, boris));
    world.server.await.unwrap();
}

/// Alice has paid alone and stands outside when Boris takes her into his party. They play what she
/// has paid.
#[tokio::test]
async fn who_joins_a_party_from_outside_does_not_pay_again() {
    let world = World::with(MOST, &[(CANYON, GUARDIAN)], 100_000_000, 2).await;
    let mut alice = world.alice().await;
    let mut boris = world.enter("second", 2).await;
    go(&mut alice, CANYON, DOOR).await;
    alice.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    form_party_of(&mut boris, "Boris", &mut alice, "Alice").await;
    go(&mut boris, CANYON, DOOR).await;
    boris.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    go(&mut alice, CANYON, DOOR).await;
    let spawned = all::<S_SPAWN_USER>(&alice.frames_so_far().await);
    assert_eq!(spawned.len(), 1, "both are in one");
    assert_eq!((world.coins(), world.entries()), (60, 2));
    drop((alice, boris));
    world.server.await.unwrap();
}

/// What Alice has cleared stays behind: the new party gets a dungeon with all its monsters.
#[tokio::test]
async fn a_cleared_run_does_not_come_along_into_a_party() {
    let world = World::with(MOST, &[(CANYON, GUARDIAN)], 1, 2).await;
    let mut alice = world.alice().await;
    let mut boris = world.enter("second", 2).await;
    go(&mut alice, CANYON, DOOR).await;
    swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    assert_eq!(world.db.lock().dungeon_clears(1).unwrap(), [(CANYON, 1)]);
    form_party_of(&mut boris, "Boris", &mut alice, "Alice").await;
    go(&mut boris, CANYON, DOOR).await;
    swing_until(&mut boris, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(world.db.lock().dungeon_clears(2).unwrap(), [(CANYON, 1)]);
    drop((alice, boris));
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

/// What somebody has cleared is as new for everybody else, and pays for each of them once.
#[tokio::test]
async fn everybody_clears_a_dungeon_of_its_own() {
    let world = World::with(MOST, &[(CANYON, GUARDIAN)], 1, 2).await;
    let mut alice = world.alice().await;
    go(&mut alice, CANYON, DOOR).await;
    alice.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(world.db.lock().dungeon_clears(1).unwrap(), [(CANYON, 1)]);
    assert_eq!((world.coins(), world.entries()), (60, 1));

    let mut boris = world.enter("second", 2).await;
    // A GM who looks after her pays nothing.
    console(&mut boris, "/@goto Alice").await;
    assert_eq!(boris.receive_next::<S_LOAD_TOPO>().await.Zone, CANYON);
    arrive(&mut boris).await;
    boris.receive_next::<S_ENTER_DUNGEON>().await;
    assert!(told(&boris.frames_so_far().await).is_empty());
    assert_eq!(world.entries(), 1);
    go(&mut boris, 5, OUTSIDE).await;
    console(&mut boris, &format!("/@teleport {CANYON} 76339 583 310")).await;
    assert_eq!(boris.receive_next::<S_LOAD_TOPO>().await.Zone, CANYON);
    arrive(&mut boris).await;
    boris.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    swing_until(&mut boris, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(world.db.lock().dungeon_clears(2).unwrap(), [(CANYON, 1)]);
    assert_eq!(world.db.lock().coins(2).unwrap().amount, 60);

    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    go(&mut alice, CANYON, DOOR).await;
    alice.receive_next::<S_ENTER_DUNGEON>().await;
    let frames = alice.frames_so_far().await;
    assert_eq!(told(&frames), []);
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
    // One entry each.
    assert_eq!((world.coins(), world.entries()), (60, 2));
    drop((alice, boris));
    world.server.await.unwrap();
}

/// The copy has ended with the server, and nobody stands among its new monsters. Whoever had
/// paid for it and not cleared it gets one more for that.
#[tokio::test]
async fn a_restart_of_the_server_costs_nobody_a_run() {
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
    let frames = swing_until(&mut alice, opcode::S_EACH_SKILL_RESULT).await;
    assert_eq!(told(&frames), []);
    assert_eq!((world.coins(), world.entries()), (60, 1));
    // Once: the next dungeon is paid like any other.
    go(&mut alice, 5, OUTSIDE).await;
    alice.frames_so_far().await;
    reset(&mut alice).await;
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
async fn a_request_for_a_monster_that_clears_nothing_is_done_once_in_a_run() {
    let world = World::with(MOST, &[(LOK, ASKED)], 1, 1).await;
    let mut alice = world.alice().await;
    enter(&mut alice).await;
    for (left, entries) in [(60, 1), (20, 2)] {
        let frames = swing_until(&mut alice, opcode::S_COMPLETE_EVENT_MATCHING_QUEST).await;
        assert_eq!(told(&frames), [(left, 100)]);
        assert_eq!((world.coins(), world.entries()), (left, entries));
        assert!(report(&mut alice).await);
        // It does not stand up again: the next one is in the next dungeon.
        tokio::time::sleep(Duration::from_millis(500)).await;
        for _ in 0..3 {
            let frames = swing_until(&mut alice, opcode::S_ACTION_END).await;
            assert!(all::<S_EACH_SKILL_RESULT>(&frames).is_empty());
        }
        go(&mut alice, 5, OUTSIDE).await;
        alice.frames_so_far().await;
        reset(&mut alice).await;
        if left > PRICE {
            enter(&mut alice).await;
        }
    }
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

    // Its arena is still there, and so it is after a way outside. Nothing is taken for it.
    let mut alice = world.alice().await;
    assert_eq!(alice.entry.Zone, ARENA);
    go(&mut alice, 5, OUTSIDE).await;
    go(&mut alice, ARENA, DOOR).await;
    alice.receive_next::<S_ENTER_DUNGEON>().await;
    let frames = alice.frames_so_far().await;
    assert!(all::<S_PLAYER_LACK_OF_ACTPOINT>(&frames).is_empty());
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
    assert_eq!((world.coins(), world.entries()), (20, 1));
    // Another run needs another arena, and Alice is too poor for it.
    go(&mut alice, 5, OUTSIDE).await;
    reset(&mut alice).await;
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

/// Boris has paid his dungeon alone and brings it into the party, and Alice pays in it too. Then
/// he leaves the party, but neither of them the dungeon.
#[tokio::test]
async fn who_has_paid_in_a_dungeon_stays_when_its_bringer_leaves_the_party() {
    let world = World::with(MOST, &[(CANYON, GUARDIAN)], 100_000_000, 2).await;
    let mut alice = world.alice().await;
    let mut boris = world.enter("second", 2).await;
    go(&mut boris, CANYON, DOOR).await;
    boris.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    go(&mut alice, CANYON, DOOR).await;
    alice.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
    boris.send(C_LEAVE_PARTY::default()).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    // Four seconds after the word whoever has to go is outside.
    tokio::time::sleep(Duration::from_secs(6)).await;
    for client in [&mut alice, &mut boris] {
        let frames = client.frames_so_far().await;
        assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
        assert!(!says(&frames, "SMT_LOST_DUNGEON_OWNERSHIP"));
    }
    assert_eq!((world.coins(), world.entries()), (60, 2));
    drop((alice, boris));
    world.server.await.unwrap();
}

/// Boris has been in the dungeon when the party ends, and may stay. He pays his own run all the
/// same, before anything counts.
#[tokio::test]
async fn who_stays_when_the_party_ends_still_pays_its_own_run() {
    let world = World::new(MOST, 1, 2).await;
    let mut alice = world.alice().await;
    let mut boris = world.enter("second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    enter(&mut alice).await;
    enter(&mut boris).await;
    assert_eq!(world.entries(), 0);
    alice
        .write(frame(opcode::C_DISMISS_PARTY, &[]).unwrap())
        .await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    go(&mut alice, 5, OUTSIDE).await;
    let frames = swing_until(&mut boris, opcode::S_PLAYER_CHANGE_ACTPOINT).await;
    assert_eq!(told(&frames), [(60, 100)]);
    assert_eq!(world.db.lock().dungeon_clears(2).unwrap(), [(LOK, 1)]);
    // She comes back into the same one: the monster is dead, and nothing is taken for that.
    enter(&mut alice).await;
    for _ in 0..3 {
        let frames = swing_until(&mut alice, opcode::S_ACTION_END).await;
        assert!(all::<S_EACH_SKILL_RESULT>(&frames).is_empty());
    }
    assert!(world.db.lock().dungeon_clears(1).unwrap().is_empty());
    drop((alice, boris));
    world.server.await.unwrap();
}

/// The revive point lies in the dungeon. Whoever has left the party while dead gets up there only
/// in the same dungeon and on a run it has paid, never in a new one.
#[tokio::test]
async fn who_leaves_the_party_while_dead_finds_no_new_dungeon() {
    // 3025 takes its price with the first fight, and there is none.
    const COVE: i32 = 3025;
    for (dungeon, place, exit) in [
        (CANYON, DEEP, CANYON),
        (COVE, [50_520.0, 160_844.0, 1_948.0], 7031),
    ] {
        let world = World::with(MOST, &[(CANYON, GUARDIAN)], 100_000_000, 2).await;
        let mut alice = world.alice().await;
        let mut boris = world.enter("second", 2).await;
        form_party(&mut alice, &mut boris, "Boris").await;
        for client in [&mut alice, &mut boris] {
            go(client, dungeon, place).await;
            client.receive_next::<S_ENTER_DUNGEON>().await;
            client.frames_so_far().await;
        }
        let paid = (world.coins(), world.entries());
        let revive = async |client: &mut TestClient| {
            console(client, "/@killme").await;
            client.receive_next::<S_SHOW_DEAD_UI>().await;
            client.send(C_REVIVE_NOW::default()).await;
            let zone = client.receive_next::<S_LOAD_TOPO>().await.Zone;
            arrive(client).await;
            client.frames_so_far().await;
            if zone != CANYON {
                return (zone, None);
            }
            // Whether it is the same one, its monster tells.
            go(client, CANYON, DOOR).await;
            let monsters: Vec<S_SPAWN_NPC> = all(&client.frames_so_far().await);
            go(client, CANYON, DEEP).await;
            client.frames_so_far().await;
            let guardian = |npc: &&S_SPAWN_NPC| (npc.HuntingZoneId, npc.TemplateId) == GUARDIAN;
            (zone, monsters.iter().find(guardian).map(|npc| npc.GameId))
        };
        // As a member of the party she gets up inside.
        let (zone, guardian) = revive(&mut alice).await;
        assert_eq!((zone, guardian.is_some()), (dungeon, dungeon == CANYON));
        alice.send(C_LEAVE_PARTY::default()).await;
        alice.receive_next::<S_LEAVE_PARTY>().await;
        let (zone, same) = revive(&mut alice).await;
        assert_eq!(zone, exit);
        if zone == dungeon {
            assert_eq!(same, guardian);
        }
        assert_eq!((world.coins(), world.entries()), paid);
        drop((alice, boris));
        world.server.await.unwrap();
    }
}

#[tokio::test]
async fn after_a_refused_kill_the_next_of_the_swing_counts_nothing_and_the_party_gets_the_drops() {
    let world = World::with(PRICE, &[(LOK, LAST), (LOK, ASKED)], 1, 2).await;
    let mut alice = world.alice().await;
    let mut boris = world.enter("second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    enter(&mut alice).await;
    enter(&mut boris).await;
    // Her coins are gone before the fight. One swing kills both: she cannot pay for the first, and
    // the second is no gift.
    world.db.lock().add_coins(1, -PRICE).unwrap();
    let frames = swing_until(&mut alice, opcode::S_PLAYER_LACK_OF_ACTPOINT).await;
    assert!(all::<S_COMPLETE_EVENT_MATCHING_QUEST>(&frames).is_empty());
    assert!(all::<S_SPAWN_DROPITEM>(&frames).is_empty());
    arrive(&mut alice).await;
    assert!(!report(&mut alice).await);
    assert!(world.db.lock().dungeon_clears(1).unwrap().is_empty());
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
    // Boris shares the kills and pays one run for both.
    assert_eq!((world.coins(), world.entries()), (0, 1));
    assert_eq!(world.db.lock().dungeon_clears(2).unwrap(), [(LOK, 1)]);
    assert!(all::<S_SPAWN_DROPITEM>(&alice.frames_so_far().await).is_empty());
    drop(alice);
    drop(boris);
    world.server.await.unwrap();
}
