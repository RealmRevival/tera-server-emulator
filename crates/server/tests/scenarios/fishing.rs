// SPDX-License-Identifier: AGPL-3.0-only
//! Fishing: bait, rod, cast, bite, the catch with and without the minigame, and what ends it.
use super::*;
use tera_database::{Container, NewParcel, QuestStart};

const ROD: u32 = 206_700;
const BAIT: u32 = 206_000;
const TOKEN: u32 = 204_051;
const BAIT_ON: u32 = 70_271;
const ROD_OUT: u32 = 70_330;
const STONE: u32 = 5_000;
/// The bait of a quest: its fish bites for certain.
const LURE: u32 = 206_834;
const LURE_ON: u32 = 70_289;
const MUSHFISH: u32 = 206_835;
/// Wants two fish, and then a word with somebody.
const QUEST: i32 = 61_901;
/// In Vexatus Swamp, with water all around, and the height of the water.
const SWAMP: (i32, [f32; 3]) = (7004, [86_300.0, 63_700.0, 1_100.0]);
const WATER: f32 = 1_010.0;
/// Nothing lives here.
const DRY: [f32; 3] = [80_000.0, 65_000.0, 1_100.0];

struct Scene {
    alice: TestClient,
    db: Database,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

/// Alice stands in the swamp with a rod, three pieces of bait, the bait of a quest and a quest for
/// two fish. A bite takes the share `bite`
/// of its time, and the catch without the minigame the share `caught`.
async fn scene((bite, caught): (f32, f32), wolf: bool, connections: usize) -> Scene {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| put(&temp, name, text);
    write(
        "item_metadata.json",
        &format!(
            r#"{{"equipment":{{}},"categories":{{}},"cooldowns":{{}},
                "max_stacks":{{"{BAIT}":60,"{TOKEN}":10000}}}}"#
        ),
    );
    write(
        "item_use.json",
        &format!(
            r#"[{{"TemplateId":{BAIT},"Name":"Bait I","Category":"fishing","VehicleId":0,
                "CombatItemType":"DISPOSAL","LinkSkillId":61905040,"Abnormalities":[{BAIT_ON}]}},
                {{"TemplateId":{LURE},"Name":"Lure","Category":"fishing","VehicleId":0,
                "CombatItemType":"DISPOSAL","LinkSkillId":61905040,"Abnormalities":[{LURE_ON}]}}]"#
        ),
    );
    write(
        "abnormalities.json",
        &format!(
            r#"[{{"Id":{BAIT_ON},"DurationMs":2147483647,"IsBuff":true,"Infinite":true,"TooltipValues":[
                    {{"EffectType":362,"Value":{BAIT}.0}},{{"EffectType":360,"Value":{bite}}},
                    {{"EffectType":359,"Value":{caught}}}]}},
                {{"Id":{LURE_ON},"DurationMs":2147483647,"IsBuff":true,"Infinite":true,"TooltipValues":[
                    {{"EffectType":362,"Value":{LURE}.0}}]}},
                {{"Id":{ROD_OUT},"DurationMs":2147483647,"IsBuff":true,"Infinite":true}}]"#
        ),
    );
    let [x, y, z] = SWAMP.1;
    let spawns = if wolf {
        format!(
            r#"{{"ZoneId":{},"X":{},"Y":{y},"Z":{z}}}"#,
            SWAMP.0,
            x + 60.0
        )
    } else {
        String::new()
    };
    write(
        "gameplay.json",
        &format!(
            r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":502}},"Name":"Wolf","Level":5,
                "MaxHp":5000,"Behavior":{{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
                "AttackDamage":1,"AttackCooldownMs":500}},"Spawns":[{spawns}]}}]}}"#
        ),
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[{"SkillId":1106,"DurationMs":1400,
            "HitDelayMs":100,"AttackRange":250.0}]}]"#,
    );
    write(
        "quests.json",
        &format!(
            r#"[{{"QuestId":{QUEST},"IsMission":true,"Title":"Let's Go Fishing","Tasks":[
                {{"Id":1,"NextId":2,"Kind":25,"Objectives":[{{"RequiredCount":2}}]}},
                {{"Id":2,"Kind":1,"Objectives":[
                    {{"Targets":[{{"HuntingZoneId":207,"TemplateId":9904}}],"RequiredCount":1}}]}}]}}]"#
        ),
    );
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let start = QuestStart {
        id: QUEST,
        step: 1,
        target_count: 2,
    };
    db.lock().accept_quest(1, start).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let hosted = host_test_world(db.clone(), Arc::new(catalog), None, connections);
    let (address, server) = hosted.await;
    for (item, amount) in [(ROD, 1), (BAIT, 3), (LURE, 1)] {
        let granted = db.lock().grant_loot(1, item, amount, 0).unwrap();
        assert!(granted.is_some());
    }
    let mut alice = TestClient::connect(address, "first", 1).await;
    go(&mut alice, SWAMP).await;
    Scene {
        alice,
        db,
        address,
        server,
        _temp: temp,
    }
}

async fn go(client: &mut TestClient, (zone, [x, y, z]): (i32, [f32; 3])) {
    console(client, &format!("/@teleport {zone} {x} {y} {z}")).await;
    assert_eq!(client.receive_next::<S_LOAD_TOPO>().await.Zone, zone);
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    while field_u16(&client.read().await, 2).unwrap() != opcode::S_SPAWN_ME {}
}

/// The next system message called `name`.
async fn told(client: &mut TestClient, name: &str) {
    let start = format!("@{}", tera_protocol::sysmsg::id(name).unwrap());
    loop {
        let text = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        if text.split('\x0b').next() == Some(&start) {
            return;
        }
    }
}

fn uses(item: u32) -> C_USE_ITEM {
    C_USE_ITEM {
        ItemId: item,
        ..Default::default()
    }
}

impl Scene {
    fn held(&self, item: u32) -> u32 {
        let bag = self.db.lock().items(1, Container::Inventory).unwrap();
        let of = bag.iter().filter(|held| held.template == item);
        of.map(|held| held.amount).sum()
    }

    /// Everything in the bag but the tackle.
    fn catch(&self) -> Vec<(u32, u32)> {
        let bag = self.db.lock().items(1, Container::Inventory).unwrap();
        let of = bag.iter().map(|held| (held.template, held.amount));
        of.filter(|(item, _)| ![ROD, BAIT, LURE, STONE].contains(item))
            .collect()
    }

    /// The step of the quest and the fish that count for it.
    fn quest(&self) -> (i32, i32) {
        let journal = self.db.lock().quest_journal(1).unwrap();
        let quest = journal.iter().find(|row| row.id == QUEST).unwrap();
        (quest.step, quest.progress)
    }

    fn rod(&self) -> u64 {
        let bag = self.db.lock().items(1, Container::Inventory).unwrap();
        let rod = bag.iter().find(|held| held.template == ROD).unwrap();
        rod.db_id as u64
    }

    /// Fills the bag until `free` slots are left.
    fn fill(&self, free: usize) {
        while self.db.lock().grant_loot(1, STONE, 1, 0).unwrap().is_some() {}
        self.empty(free);
    }

    /// Takes `free` stones out of the bag.
    fn empty(&self, free: usize) {
        let bag = self.db.lock().items(1, Container::Inventory).unwrap();
        let stones = bag.iter().filter(|held| held.template == STONE);
        let sql = rusqlite::Connection::open(self._temp.path().join("test.db")).unwrap();
        for stone in stones.take(free) {
            sql.execute("DELETE FROM inventory_items WHERE db_id=?1", [stone.db_id])
                .unwrap();
        }
    }

    async fn turn_bait_on(&mut self) {
        self.alice.send(uses(BAIT)).await;
        let on = self.alice.receive_next::<S_ABNORMALITY_BEGIN>().await;
        assert_eq!(on.Id, BAIT_ON);
    }

    async fn charge(&mut self) {
        self.alice.send(uses(ROD)).await;
        let charge = self.alice.receive_next::<S_START_FISHING_CHARGE>().await;
        assert!(charge.Started && charge.Rod == ROD);
    }

    fn throw(&self, charge: i32) -> C_CAST_FISHING_ROD {
        C_CAST_FISHING_ROD {
            Skill: 99_004,
            Rod: ROD,
            DbId: self.rod(),
            Charge: charge,
        }
    }

    /// Bait, rod and cast, until the bait lies in the water.
    async fn cast(&mut self) -> S_CAST_FISHING_ROD {
        self.turn_bait_on().await;
        self.charge().await;
        self.alice.send(self.throw(0)).await;
        let cast = self.alice.receive_next::<S_CAST_FISHING_ROD>().await;
        assert!(cast.Cast);
        cast
    }

    async fn bitten(&mut self) -> S_FISHING_BITE {
        self.alice.receive_next::<S_FISHING_BITE>().await
    }

    async fn play(&mut self) -> S_START_FISHING_MINIGAME {
        self.alice.send(C_START_FISHING_MINIGAME::default()).await;
        self.alice.receive_next::<S_START_FISHING_MINIGAME>().await
    }

    async fn end_game(&mut self, won: bool) {
        self.alice.send(C_END_FISHING_MINIGAME { Won: won }).await;
    }

    /// Wins as fast as the game allows.
    async fn win(&mut self, game: &S_START_FISHING_MINIGAME) {
        let least = tera_assets::fishing_least_games()[game.Level as usize];
        tokio::time::sleep(Duration::from_millis(least + 50)).await;
        self.end_game(true).await;
    }

    async fn turn_lure_on(&mut self) {
        self.alice.send(uses(LURE)).await;
        while self.alice.receive_next::<S_ABNORMALITY_BEGIN>().await.Id != LURE_ON {}
    }

    async fn end(self) {
        drop(self.alice);
        self.server.await.unwrap();
    }
}

#[tokio::test]
async fn a_fish_is_caught_without_the_player() {
    let mut scene = scene((0.0, 0.0), false, 2).await;
    let mut boris = TestClient::connect(scene.address, "second", 2).await;
    go(&mut boris, SWAMP).await;
    boris.receive_next::<S_SPAWN_USER>().await;

    // Bait is a switch: it costs nothing to turn it on, off and on again.
    scene.turn_bait_on().await;
    scene.alice.send(uses(BAIT)).await;
    let off = scene.alice.receive_next::<S_ABNORMALITY_END>().await;
    assert_eq!((off.Id, scene.held(BAIT)), (BAIT_ON, 3));

    let cast = scene.cast().await;
    let [x, y, _] = SWAMP.1;
    let away = (cast.X - x).hypot(cast.Y - y);
    assert!((away - 200.0).abs() < 1.0 && cast.Z == WATER, "{away}");
    let bite = scene.bitten().await;
    assert_eq!((bite.Rod, bite.WaitMs, scene.held(BAIT)), (ROD, 0, 2));
    let caught = scene.alice.receive_next::<S_FISHING_CATCH>().await;
    assert!(caught.Rod == ROD && caught.Effect != 0);
    told(&mut scene.alice, "SMT_FISHING_RESULT_SUCCESS").await;
    scene.alice.receive_next::<S_PLAYER_CHANGE_EXP>().await;
    assert!(!scene.catch().is_empty());
    assert_eq!(scene.quest(), (1, 1));

    // Boris has seen all of it.
    assert_eq!(boris.receive_next::<S_CAST_FISHING_ROD>().await, cast);
    assert_eq!(boris.receive_next::<S_FISHING_BITE>().await, bite);
    assert_eq!(boris.receive_next::<S_FISHING_CATCH>().await, caught);

    // The bait stays on until it is used up, and then goes with the last fish.
    for left in [1, 0] {
        scene.charge().await;
        scene.alice.send(scene.throw(0)).await;
        scene.alice.receive_next::<S_FISHING_CATCH>().await;
        assert_eq!(scene.held(BAIT), left);
        // The second fish was the last one the quest wanted.
        assert_eq!(scene.quest(), (2, 0));
    }
    while scene.alice.receive_next::<S_ABNORMALITY_END>().await.Id != BAIT_ON {}
    scene.alice.send(uses(ROD)).await;
    told(&mut scene.alice, "SMT_CANNOT_FISHING_NON_BAIT").await;
    drop(boris);
    scene.end().await;
}

#[tokio::test]
async fn a_fish_counts_for_the_quest_of_the_guild() {
    let mut scene = scene((0.0, 0.0), false, 2).await;
    let sql = rusqlite::Connection::open(scene._temp.path().join("test.db")).unwrap();
    sql.execute_batch(
        "INSERT INTO guilds(id, name, name_key, leader_id, founded) VALUES (7, 'Fishers', 'fishers', 1, 5);
         INSERT INTO guild_ranks(guild_id, id, name) VALUES (7, 1, 'Master');
         INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (1, 7, 1);",
    )
    .unwrap();
    // The session learns of its guild at the login.
    drop(scene.alice);
    scene.alice = TestClient::connect(scene.address, "first", 1).await;
    let now = scene.db.lock().clock().now();
    let accepted = scene.db.lock().accept_guild_quest(1, 10_004, |_| 0, now);
    assert_eq!(accepted.unwrap(), Ok(7));
    scene.cast().await;
    let status = scene
        .alice
        .receive_next::<S_UPDATE_GUILD_QUEST_STATUS>()
        .await;
    assert_eq!((status.QuestId, status.Status), (10_004, 1));
    assert_eq!((status.Goals[0].Value, status.Goals[0].Goal), (1, 50));
    scene.end().await;
}

#[tokio::test]
async fn the_minigame_decides_and_nobody_wins_it_at_once() {
    let mut scene = scene((0.0, 1.0), false, 1).await;
    // Before the bite there is nothing to play for.
    scene.turn_bait_on().await;
    scene.charge().await;
    scene.alice.send(C_START_FISHING_MINIGAME::default()).await;
    scene.end_game(true).await;
    scene.alice.send(scene.throw(0)).await;
    assert_eq!(scene.bitten().await.WaitMs, 180_000);
    let game = scene.play().await;
    assert!((0..=11).contains(&game.Level) && game.Script != 0);
    // Playing again would be another draw.
    scene.alice.send(C_START_FISHING_MINIGAME::default()).await;
    scene.end_game(false).await;
    scene.alice.receive_next::<S_FISHING_CATCH_FAIL>().await;
    told(&mut scene.alice, "SMT_FISHING_RESULT_FAIL").await;
    assert_eq!((scene.held(BAIT), scene.catch().len()), (2, 0));

    scene.charge().await;
    scene.alice.send(scene.throw(0)).await;
    scene.bitten().await;
    scene.play().await;
    // Less than the easiest game takes.
    tokio::time::sleep(Duration::from_millis(2_100)).await;
    scene.end_game(true).await;
    scene.alice.receive_next::<S_FISHING_STOP>().await;
    assert_eq!((scene.held(BAIT), scene.catch().len()), (1, 0));
    assert_eq!(scene.quest(), (1, 0), "only a catch counts");

    scene.charge().await;
    scene.alice.send(scene.throw(0)).await;
    scene.bitten().await;
    let game = scene.play().await;
    scene.win(&game).await;
    scene.alice.receive_next::<S_FISHING_CATCH>().await;
    let catch = scene.catch();
    assert!(!catch.is_empty());
    // Once is enough.
    scene.end_game(true).await;
    scene.alice.frames_so_far().await;
    assert_eq!((scene.catch(), scene.quest()), (catch, (1, 1)));
    scene.end().await;
}

#[tokio::test]
async fn better_bait_after_the_bite_changes_nothing() {
    // The fish comes 1.8 seconds after the bite.
    let mut scene = scene((0.0, 0.01), false, 1).await;
    for by_hand in [true, false] {
        // This takes the lure off again.
        scene.cast().await;
        scene.bitten().await;
        scene.turn_lure_on().await;
        if by_hand {
            let game = scene.play().await;
            scene.win(&game).await;
        }
        scene.alice.receive_next::<S_FISHING_CATCH>().await;
        assert_eq!((scene.held(MUSHFISH), scene.held(LURE)), (0, 1));
    }
    assert_eq!(scene.held(BAIT), 1);
    scene.end().await;
}

#[tokio::test]
async fn other_bait_before_the_bite_ends_it() {
    let mut scene = scene((0.05, 1.0), false, 1).await;
    scene.cast().await;
    scene.turn_lure_on().await;
    scene.alice.receive_next::<S_FISHING_STOP>().await;
    assert_eq!((scene.held(BAIT), scene.held(LURE)), (3, 1));
    scene.end().await;
}

#[tokio::test]
async fn a_duel_ends_it_and_nobody_casts_while_walking() {
    const NOT_NOW: &str = "SMT_BATTLE_CANT_USE_ITEM_THIS_STATUS";
    let mut scene = scene((1.0, 1.0), false, 2).await;
    let mut boris = TestClient::connect(scene.address, "second", 2).await;
    go(&mut boris, SWAMP).await;

    scene.turn_bait_on().await;
    scene.charge().await;
    let [x, y, z] = SWAMP.1;
    let step = C_PLAYER_LOCATION {
        X: x + 10.0,
        Y: y,
        Z: z,
        DestX: x + 20.0,
        DestY: y,
        DestZ: z,
        ..Default::default()
    };
    scene.alice.send(step).await;
    scene.alice.send(scene.throw(0)).await;
    assert!(!scene.alice.receive_next::<S_CAST_FISHING_ROD>().await.Cast);
    told(&mut scene.alice, NOT_NOW).await;

    tokio::time::sleep(Duration::from_millis(1_100)).await;
    scene.charge().await;
    scene.alice.send(scene.throw(0)).await;
    assert!(scene.alice.receive_next::<S_CAST_FISHING_ROD>().await.Cast);
    duels::begin(&mut scene.alice, &mut boris).await;
    // Somebody who still fished would hear nothing.
    scene.alice.send(uses(ROD)).await;
    told(&mut scene.alice, NOT_NOW).await;
    assert_eq!((scene.held(BAIT), scene.catch().len()), (3, 0));
    drop(boris);
    scene.end().await;
}

#[tokio::test]
async fn who_lacks_something_cannot_cast() {
    let mut scene = scene((1.0, 1.0), false, 1).await;
    scene.alice.send(uses(ROD)).await;
    told(&mut scene.alice, "SMT_CANNOT_FISHING_NON_BAIT").await;
    // Without the rod's request there is nothing to throw, and only the own rod counts.
    scene.alice.send(scene.throw(0)).await;
    scene.turn_bait_on().await;
    scene.charge().await;
    let mut other = scene.throw(0);
    other.DbId += 1;
    scene.alice.send(other).await;
    let frames = scene.alice.frames_so_far().await;
    let casts = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == S_CAST_FISHING_ROD::OPCODE;
    assert_eq!(frames.iter().filter(casts).count(), 0);

    // Room for three things, as a catch may bring as many.
    scene.fill(2);
    scene.alice.send(uses(ROD)).await;
    told(&mut scene.alice, "SMT_CANNOT_FISHING_FULL_INVEN").await;

    // Bait does not work on land, and the bait turned on before ends with the way there.
    go(&mut scene.alice, (SWAMP.0, DRY)).await;
    scene.alice.send(uses(BAIT)).await;
    told(&mut scene.alice, "SMT_CANT_USE_ITEM_MISS_AREA").await;
    assert_eq!(scene.held(BAIT), 3);
    scene.end().await;
}

/// Alice has cast and waits for a bite; `begins` comes between.
async fn is_ended_by(wolf: bool, begins: impl AsyncFnOnce(&mut Scene)) {
    let mut scene = scene((1.0, 1.0), wolf, 1).await;
    scene.cast().await;
    begins(&mut scene).await;
    // Death takes the abnormalities before.
    let (mut stopped, mut rod_away) = (false, false);
    while !(stopped && rod_away) {
        let frame = scene.alice.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_FISHING_STOP::OPCODE => stopped = true,
            S_ABNORMALITY_END::OPCODE => {
                rod_away |= S_ABNORMALITY_END::decode(&frame).unwrap().Id == ROD_OUT;
            }
            _ => {}
        }
    }
    // Nothing is lost, and nothing comes any more.
    assert_eq!((scene.held(BAIT), scene.catch().len()), (3, 0));
    scene.end().await;
}

#[tokio::test]
async fn the_player_or_a_step_ends_it() {
    is_ended_by(false, async |scene| {
        scene.alice.send(C_STOP_FISHING::default()).await;
        told(&mut scene.alice, "SMT_FISHING_RESULT_CANCLE").await;
        scene.charge().await;
        scene.alice.send(scene.throw(0)).await;
        let [x, y, z] = SWAMP.1;
        let step = C_PLAYER_LOCATION {
            X: x + 50.0,
            Y: y,
            Z: z,
            DestX: x + 50.0,
            DestY: y,
            DestZ: z,
            ..Default::default()
        };
        scene.alice.send(step).await;
    })
    .await;
}

#[tokio::test]
async fn a_hit_ends_it() {
    is_ended_by(true, async |_| {}).await;
}

#[tokio::test]
async fn death_ends_it() {
    is_ended_by(false, async |scene| {
        console(&mut scene.alice, "/@killme").await;
    })
    .await;
}

#[tokio::test]
async fn travel_ends_it() {
    is_ended_by(false, async |scene| {
        console(&mut scene.alice, "/@teleport 5 16260 1253 -4410").await;
    })
    .await;
}

#[tokio::test]
async fn a_contract_ends_it() {
    is_ended_by(false, async |scene| {
        let mailbox = C_REQUEST_CONTRACT {
            Type: 8,
            ..Default::default()
        };
        scene.alice.send(mailbox).await;
    })
    .await;
}

#[tokio::test]
async fn a_rod_that_is_gone_catches_nothing() {
    let mut scene = scene((0.0, 1.0), false, 1).await;
    scene.cast().await;
    scene.bitten().await;
    let game = scene.play().await;
    let bag = scene.db.lock().items(1, Container::Inventory).unwrap();
    let slot = bag.iter().find(|held| held.template == ROD).unwrap();
    scene
        .alice
        .send(C_DEL_ITEM {
            Slot: slot.position.slot,
            Amount: 1,
            ..Default::default()
        })
        .await;
    scene.alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!(scene.held(ROD), 0);
    scene.win(&game).await;
    scene.alice.receive_next::<S_FISHING_STOP>().await;
    assert!(scene.catch().is_empty());
    scene.end().await;
}

#[tokio::test]
async fn a_full_bag_neither_loses_a_catch_in_silence_nor_draws_again() {
    let mut scene = scene((0.0, 1.0), false, 1).await;
    scene.cast().await;
    scene.bitten().await;
    let game = scene.play().await;
    // The bag fills up while she plays: the mailman brings the catch.
    scene.fill(0);
    scene.win(&game).await;
    scene.alice.receive_next::<S_FISHING_CATCH>().await;
    scene
        .alice
        .receive_next::<S_PARCEL_READ_RECV_STATUS>()
        .await;
    assert!(scene.catch().is_empty());
    let mails = scene.db.lock().list_parcels(1).unwrap().len();
    assert!(mails > 0);

    // Without room she cannot even begin again.
    scene.alice.send(uses(ROD)).await;
    told(&mut scene.alice, "SMT_CANNOT_FISHING_FULL_INVEN").await;
    // A mailbox that is full as well: she hears it, and the bait is gone.
    scene.empty(3);
    scene.charge().await;
    scene.alice.send(scene.throw(0)).await;
    scene.bitten().await;
    let game = scene.play().await;
    scene.fill(0);
    let letter = NewParcel {
        sender: "",
        title: "",
        body: "",
        money: 1,
        item_id: 0,
        item_amount: 0,
    };
    for _ in mails..100 {
        scene.db.lock().create_parcel(1, &letter).unwrap();
    }
    scene.win(&game).await;
    told(&mut scene.alice, "SMT_CANNOT_FISHING_FULL_INVEN").await;
    scene.alice.receive_next::<S_FISHING_CATCH_FAIL>().await;
    assert_eq!((scene.held(BAIT), scene.catch().len()), (1, 0));
    scene.end().await;
}
