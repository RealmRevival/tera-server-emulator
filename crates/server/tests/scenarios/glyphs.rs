// SPDX-License-Identifier: AGPL-3.0-only

//! Glyphs: how a character comes by them, what it may switch on, and what never works.

use super::*;
use tera_protocol::sysmsg;

/// Of the Warrior: two that come with levels 20 and 22, and one with 21 that costs too much for
/// anybody.
const FIRST: i32 = 100;
const SECOND: i32 = 101;
const RETIRED: i32 = 102;
/// Those that items teach. Two improve the first one, one asks for level 65, and one belongs to
/// Lancers.
const BETTER: i32 = 110;
const BEST: i32 = 111;
/// The best of them all, from level 22 on. No item here teaches it.
const WAITING: i32 = 112;
const OWN: i32 = 120;
const LATE: i32 = 121;
const LANCER: i32 = 130;
/// The item that teaches a glyph.
const fn item(glyph: i32) -> u32 {
    90_000 + glyph as u32
}
/// Five points for good.
const POINTS: u32 = 91_000;
const LATE_POINTS: u32 = 91_001;
/// A box, which the server cannot open.
const BOX: u32 = 92_000;

struct World {
    path: PathBuf,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

/// Alice, a Warrior of `level` with `active` glyphs in the store and two of each item.
async fn world(level: i32, active: &[i32], connections: usize) -> World {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute("UPDATE characters SET level=?1", [level])
        .unwrap();
    db.lock().activate_crests(1, active).unwrap();
    let glyphs = [BETTER, BEST, OWN, LATE, LANCER];
    let items = glyphs.map(item).into_iter();
    for (slot, item) in items.chain([POINTS, LATE_POINTS, BOX]).enumerate() {
        sql.execute(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (?1,1,?1,0,?2,2)",
            (item, slot as i32),
        )
        .unwrap();
    }
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    let glyph = |id: i32, class: i32, level: i32, cost: i32, more: &str| {
        format!(
            r#"{{"Id":{id},"CharacterClass":{class},"RequiredLevel":{level},"CostPoints":{cost},
                "PassivityId":{id}{more}}}"#
        )
    };
    let taught = r#","ByItem":true"#;
    let better = |grade| format!(r#"{taught},"Grade":{grade},"ParentId":{FIRST}"#);
    let crests = [
        glyph(FIRST, 0, 20, 4, ""),
        glyph(SECOND, 0, 22, 3, ""),
        glyph(RETIRED, 0, 21, 1_000, ""),
        glyph(BETTER, 0, 20, 5, &better(1)),
        glyph(BEST, 0, 20, 6, &better(2)),
        glyph(WAITING, 0, 22, 6, &better(3)),
        glyph(OWN, 0, 20, 7, taught),
        glyph(LATE, 0, 65, 1, taught),
        glyph(LANCER, 1, 1, 1, taught),
    ];
    write("crests.json", &format!("[{}]", crests.join(",")));
    write("crest_max_points.json", r#"{"20":10,"21":11,"22":12}"#);
    write(
        "passivities.json",
        &format!(r#"[{{"Id":{FIRST},"Type":3,"Method":2,"Value":20,"Condition":0}}]"#),
    );
    let teaches: Vec<String> = glyphs
        .iter()
        .map(|&glyph| format!(r#""{}":{glyph}"#, item(glyph)))
        .collect();
    write(
        "item_metadata.json",
        &format!(
            r#"{{"equipment":{{}},"categories":{{}},"cooldowns":{{}},"crests":{{{}}},
                "crest_points":{{"{POINTS}":[5,20],"{LATE_POINTS}":[5,65]}}}}"#,
            teaches.join(",")
        ),
    );
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
            "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, connections).await;
    World {
        path,
        address,
        server,
        _temp: temp,
    }
}

impl World {
    /// Enters the world and returns all frames up to the greeting, which comes last.
    async fn enter(&self) -> (TestClient, Vec<Vec<u8>>) {
        let mut client = TestClient::select(self.address, "first", 1).await;
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        let mut frames = Vec::new();
        loop {
            let packet = client.read().await;
            let greets = chats(std::slice::from_ref(&packet))
                .iter()
                .any(|text| text.contains("TERA Server Emulator"));
            frames.push(packet);
            if greets {
                return (client, frames);
            }
        }
    }

    fn store(&self) -> tera_database::Crests {
        Store::open(&self.path).unwrap().crests(1).unwrap()
    }

    fn left(&self, item: u32) -> i32 {
        let sql = "SELECT COALESCE(SUM(amount),0) FROM inventory_items WHERE item_id=?1";
        rusqlite::Connection::open(&self.path)
            .unwrap()
            .query_row(sql, [item], |row| row.get(0))
            .unwrap()
    }
}

fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
    let kind = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == P::OPCODE;
    let packets = frames.iter().filter(kind);
    packets.map(|frame| P::decode(frame).unwrap()).collect()
}

fn chats(frames: &[Vec<u8>]) -> Vec<String> {
    let said: Vec<S_CHAT> = all(frames);
    said.into_iter().map(|chat| chat.Message).collect()
}

fn says(frames: &[Vec<u8>], message: &str) -> bool {
    let wanted = format!("@{}", sysmsg::id(message).unwrap());
    all::<S_SYSTEM_MESSAGE>(frames)
        .iter()
        .any(|said| said.Message.split('\x0b').next() == Some(wanted.as_str()))
}

/// The last list of glyphs in `frames`, each with whether it is on, and the points: how many
/// there are and how many are spent.
fn listed(frames: &[Vec<u8>]) -> (Vec<(i32, bool)>, i32, i32) {
    let mut lists: Vec<S_CREST_INFO> = all(frames);
    let list = lists.pop().expect("a list of glyphs");
    let glyphs = list.Crests.iter().map(|glyph| (glyph.Id, glyph.Enable));
    (glyphs.collect(), list.Points, list.PointsActive)
}

fn quiet(frames: &[Vec<u8>]) -> bool {
    all::<S_CREST_INFO>(frames).is_empty() && all::<S_CREST_APPLY>(frames).is_empty()
}

async fn ask(client: &mut TestClient, request: impl Packet) -> Vec<Vec<u8>> {
    client.send(request).await;
    client.frames_so_far().await
}

async fn switch(client: &mut TestClient, glyph: i32, on: bool) -> Vec<Vec<u8>> {
    let request = C_CREST_APPLY {
        Id: glyph,
        Enable: on,
    };
    ask(client, request).await
}

async fn choose(client: &mut TestClient, glyphs: &[i32]) -> Vec<Vec<u8>> {
    let glyphs = glyphs.iter().map(|&glyph| CrestApplyEntry { Id: glyph });
    let request = C_CREST_APPLY_LIST {
        Glyphs: glyphs.collect(),
        UseResetItem: false,
    };
    ask(client, request).await
}

async fn consume(client: &mut TestClient, item: u32) -> Vec<Vec<u8>> {
    let request = C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item,
        DbId: item.into(),
        Amount: 1,
        ..Default::default()
    };
    ask(client, request).await
}

async fn console(client: &mut TestClient, line: &str) -> Vec<Vec<u8>> {
    let chat = C_CHAT {
        Message: line.into(),
        Channel: 0,
    };
    ask(client, chat).await
}

#[tokio::test]
async fn levels_teach_glyphs_and_bring_points() {
    let world = world(19, &[], 2).await;
    let (mut alice, frames) = world.enter().await;
    assert_eq!(listed(&frames), (vec![], 0, 0));

    let frames = console(&mut alice, "/@level 20").await;
    assert_eq!(listed(&frames), (vec![(FIRST, false)], 10, 0));
    assert_eq!(all::<S_SHOW_CREST_LEARN>(&frames).len(), 1);
    // Another point, but the glyph of this level is out of use.
    let frames = console(&mut alice, "/@level 21").await;
    assert_eq!(listed(&frames), (vec![(FIRST, false)], 11, 0));
    assert!(all::<S_SHOW_CREST_LEARN>(&frames).is_empty());
    let frames = console(&mut alice, "/@level 22").await;
    assert_eq!(all::<S_SHOW_CREST_LEARN>(&frames).len(), 1);
    let both = vec![(FIRST, false), (SECOND, false)];
    assert_eq!(listed(&frames), (both, 12, 0));

    // A lower level takes the glyph and what it did.
    let frames = switch(&mut alice, SECOND, true).await;
    assert_eq!(listed(&frames).2, 3);
    let frames = console(&mut alice, "/@level 21").await;
    assert_eq!(listed(&frames), (vec![(FIRST, false)], 11, 0));
    assert!(world.store().active.is_empty());
    drop(alice);

    // A character that had its level before has them on entry, with nothing in the store.
    rusqlite::Connection::open(&world.path)
        .unwrap()
        .execute("UPDATE characters SET level=30 WHERE id=2", [])
        .unwrap();
    let boris = TestClient::select(world.address, "second", 2).await;
    let mut boris = boris;
    boris
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let known = boris.receive_next::<S_CREST_INFO>().await;
    let known: Vec<_> = known.Crests.iter().map(|glyph| glyph.Id).collect();
    assert_eq!(known, [FIRST, SECOND]);
    drop(boris);
    world.server.await.unwrap();
}

#[tokio::test]
async fn items_teach_improve_and_stay_when_they_cannot() {
    let world = world(20, &[FIRST], 2).await;
    let (mut alice, frames) = world.enter().await;
    assert_eq!(listed(&frames), (vec![(FIRST, true)], 10, 4));

    // One of its own.
    let frames = consume(&mut alice, item(OWN)).await;
    assert_eq!(listed(&frames).0, [(FIRST, true), (OWN, false)]);
    let news: Vec<S_CREST_MESSAGE> = all(&frames);
    assert_eq!((news[0].CrestId, news[0].Type), (OWN, 5));
    assert!(all::<S_CREST_UPGRADE_INFO>(&frames).is_empty());
    assert_eq!(world.left(item(OWN)), 1);

    // A better one takes the place of the one it improves, and is on as that was.
    let frames = consume(&mut alice, item(BETTER)).await;
    let list = (vec![(BETTER, true), (OWN, false)], 10, 5);
    assert_eq!(listed(&frames), list);
    let upgraded: Vec<S_CREST_UPGRADE_INFO> = all(&frames);
    assert_eq!((upgraded[0].Old, upgraded[0].New), (FIRST, BETTER));

    // Known already, for another class, for a higher level: the item stays.
    let frames = consume(&mut alice, item(BETTER)).await;
    let news: Vec<S_CREST_MESSAGE> = all(&frames);
    assert_eq!((news[0].CrestId, news[0].Type), (BETTER, 3));
    let frames = consume(&mut alice, item(LANCER)).await;
    assert!(says(&frames, "SMT_BATTLE_USE_ITEM_DISABLE_CLASS"));
    for late in [item(LATE), LATE_POINTS] {
        let frames = consume(&mut alice, late).await;
        assert!(says(&frames, "SMT_BATTLE_USE_ITEM_DISABLE_LEVEL"));
        assert!(quiet(&frames));
        assert_eq!(world.left(late), 2);
    }
    assert_eq!((world.left(item(BETTER)), world.left(item(LANCER))), (1, 2));

    // The best one is on as well; a lower one teaches nothing any more.
    let frames = consume(&mut alice, item(BEST)).await;
    assert_eq!(listed(&frames), (vec![(BEST, true), (OWN, false)], 10, 6));
    let frames = consume(&mut alice, item(BETTER)).await;
    assert!(says(&frames, "SMT_CREST_OVERLAPPING_LOWGRADE"));
    assert_eq!(world.left(item(BETTER)), 1);

    // Points for good make room for both.
    let frames = switch(&mut alice, OWN, true).await;
    assert!(says(&frames, "SMT_CREST_INSUFFICIENCY"));
    let frames = consume(&mut alice, POINTS).await;
    assert!(says(&frames, "SMT_CREST_INCREATE_POINT"));
    assert_eq!((listed(&frames).1, world.left(POINTS)), (15, 1));
    let frames = switch(&mut alice, OWN, true).await;
    let both = (vec![(BEST, true), (OWN, true)], 15, 13);
    assert_eq!(listed(&frames), both);

    // An item it does not have teaches nothing.
    let forged = C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item(OWN) + 1_000,
        DbId: 5,
        ..Default::default()
    };
    assert!(quiet(&ask(&mut alice, forged).await));
    drop(alice);

    let (alice, frames) = loop {
        // The last session may still be saving.
        if Store::open(&world.path)
            .unwrap()
            .select("first", 1)
            .is_ok_and(|character| character.is_some())
        {
            break world.enter().await;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(listed(&frames), both);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_better_glyph_that_waits_for_its_level_leaves_the_lower_one_at_work() {
    let world = world(22, &[], 1).await;
    let (mut alice, _) = world.enter().await;
    consume(&mut alice, item(BETTER)).await;
    switch(&mut alice, BETTER, true).await;
    console(&mut alice, "/@level 21").await;
    let line = format!("/@crest {WAITING}");
    let frames = console(&mut alice, &line).await;
    assert_eq!(listed(&frames).0, [(BETTER, true)]);
    // With its level it takes the place, and is on.
    let frames = console(&mut alice, "/@level 22").await;
    assert_eq!(listed(&frames).0, [(SECOND, false), (WAITING, true)]);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn only_known_glyphs_within_the_points_and_outside_a_fight_are_switched() {
    let world = world(22, &[], 1).await;
    let (mut alice, _) = world.enter().await;
    let power = alice_power(&switch(&mut alice, FIRST, true).await);
    // Not known, of another class, for a higher level, out of use, or none at all.
    for glyph in [OWN, BETTER, LANCER, LATE, RETIRED, 0, -1, i32::MAX] {
        for on in [true, false] {
            assert!(quiet(&switch(&mut alice, glyph, on).await), "{glyph}");
        }
    }
    assert_eq!(world.store().active, [FIRST]);

    // Twice the same counts once, and what it does not know is left out.
    let frames = choose(&mut alice, &[SECOND, SECOND, FIRST, BETTER, LANCER]).await;
    let told = chats(&frames);
    assert!(
        told.iter()
            .any(|text| text.contains("2 glyphs of this set")),
        "{told:?}"
    );
    let both = vec![(FIRST, true), (SECOND, true)];
    assert_eq!(listed(&frames), (both.clone(), 12, 7));
    consume(&mut alice, item(OWN)).await;
    // Fourteen points of twelve: all stays as it is.
    let frames = choose(&mut alice, &[FIRST, SECOND, OWN]).await;
    assert!(says(&frames, "SMT_CREST_INSUFFICIENCY"));
    let mut unchanged = both;
    unchanged.push((OWN, false));
    assert_eq!(listed(&frames), (unchanged, 12, 7));
    let frames = switch(&mut alice, OWN, true).await;
    assert!(says(&frames, "SMT_CREST_INSUFFICIENCY"));
    let state: Vec<S_CREST_APPLY> = all(&frames);
    assert_eq!((state[0].Id, state[0].Enable), (OWN, false));

    // All off, but only when the player has said yes.
    let frames = ask(&mut alice, C_CREST_DISAPPLY_ALL { Confirmed: false }).await;
    assert!(quiet(&frames));
    let frames = ask(&mut alice, C_CREST_DISAPPLY_ALL { Confirmed: true }).await;
    assert_eq!(listed(&frames).2, 0);
    assert_eq!(alice_power(&frames), power - 20);

    let swing = C_START_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    ask(&mut alice, swing).await;
    let frames = switch(&mut alice, FIRST, true).await;
    assert!(says(&frames, "SMT_CANT_CHANGE_CREST_INCOMBAT"));
    let state: Vec<S_CREST_APPLY> = all(&frames);
    assert_eq!((state[0].Id, state[0].Enable), (FIRST, false));
    let frames = choose(&mut alice, &[FIRST]).await;
    assert!(says(&frames, "SMT_CANT_CHANGE_CREST_INCOMBAT"));
    // Nor does an item teach one now, and it stays.
    let taught = consume(&mut alice, item(BETTER)).await;
    assert!(says(&taught, "SMT_CANT_CHANGE_CREST_INCOMBAT"));
    assert_eq!(world.left(item(BETTER)), 2);
    assert_eq!(listed(&frames).2, 0);
    assert!(world.store().active.is_empty());
    drop(alice);
    world.server.await.unwrap();
}

/// Power with its bonus, as the last stat update shows it.
fn alice_power(frames: &[Vec<u8>]) -> i32 {
    let stats = all::<S_PLAYER_STAT_UPDATE>(frames).pop();
    let stats = stats.expect("new stats");
    stats.Power + stats.PowerBonus
}

#[tokio::test]
async fn saved_glyphs_that_break_the_rules_go_off_once_and_the_player_is_told() {
    // Two it does not know, one of another class, and one that costs too much for anybody.
    let world = world(22, &[SECOND, BETTER, LATE, LANCER, RETIRED], 2).await;
    let told = |frames: &[Vec<u8>]| {
        let chats = chats(frames);
        let told = chats.into_iter().find(|text| text.contains("glyphs"));
        told.map(|text| text.contains("4 of your"))
    };
    let (alice, frames) = world.enter().await;
    assert_eq!(told(&frames), Some(true));
    assert_eq!(
        listed(&frames),
        (vec![(FIRST, false), (SECOND, true)], 12, 3)
    );
    assert_eq!(world.store().active, [SECOND]);
    drop(alice);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (alice, frames) = world.enter().await;
    assert_eq!(told(&frames), None);
    assert_eq!(listed(&frames).2, 3);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_glyph_ends_the_cooldown_of_another_skill() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    db.lock().activate_crests(1, &[7]).unwrap();
    for (name, data) in [
        (
            "crests.json",
            r#"[{"Id":7,"CharacterClass":0,"RequiredLevel":1,"CostPoints":1,"PassivityId":7}]"#,
        ),
        (
            "passivities.json",
            r#"[{"Id":7,"Type":209,"Method":4,"Value":900.0,"Condition":0,"SkillCategory":2}]"#,
        ),
        (
            "abnormalities.json",
            r#"[{"Id":900,"DurationMs":10000,"IsBuff":true,"CooldownResets":[1]}]"#,
        ),
        (
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"Categories":[1],"IsNonDamaging":true,
                 "CooldownMs":60000,"StageDurationsMs":[50]},
                {"TemplateId":10101,"SkillId":20100,"Categories":[2],"IsNonDamaging":true,
                 "CooldownMs":60000,"StageDurationsMs":[50]}]"#,
        ),
    ] {
        std::fs::write(temp.path().join(name), data).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |skill: u64| C_START_SKILL {
        SkillId: (1 << 28) | skill,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(10_100)).await;
    let first = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(first.Milliseconds, 60_000);
    client.receive_next::<S_ACTION_END>().await;
    client.send(cast(20_100)).await;
    let own = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(own.Milliseconds, 60_000);
    let ended = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!((ended.SkillId, ended.Milliseconds), (first.SkillId, 0));
    let banner = client.receive_next::<S_CREST_MESSAGE>().await;
    assert_eq!((banner.Type, banner.SkillId), (6, 10_100));
    client.receive_next::<S_ACTION_END>().await;
    // It can be used again at once.
    client.send(cast(10_100)).await;
    let again = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!((again.SkillId, again.Milliseconds), (first.SkillId, 60_000));
    drop(client);
    server.await.unwrap();
}

/// Alice at level 1 with one glyph on, or without it, and `skill` as 10100. A monster stands 450
/// units ahead.
async fn with_glyph(
    on: bool,
    passivity: &str,
    skill: &str,
) -> (TestClient, tokio::task::JoinHandle<()>, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    if on {
        db.lock().activate_crests(1, &[7]).unwrap();
    }
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "crests.json",
        r#"[{"Id":7,"CharacterClass":0,"RequiredLevel":1,"CostPoints":1,"PassivityId":7}]"#,
    );
    write(
        "passivities.json",
        &format!(r#"[{{"Id":7,"Condition":0,"SkillCategory":1,{passivity}}}]"#),
    );
    write(
        "player_skills.json",
        &format!(r#"[{{"TemplateId":10101,"SkillId":10100,"Categories":[1],{skill}}}]"#),
    );
    write(
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16710.0\t1253.0\t-4410.0\n",
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let client = TestClient::connect(address, "first", 1).await;
    (client, server, temp)
}

#[tokio::test]
async fn a_glyph_lets_a_projectile_fly_farther() {
    // Three metres more than its 400 units.
    let farther = r#""Type":217,"Method":2,"Value":75.0"#;
    let bolt = r#""AttackRange":400.0,"AttackAngle":0.0,"StageDurationsMs":[300],"TotalAtk":10.0,
        "Impacts":[{"DelayMs":100,"Power":200.0,
            "Areas":[{"Radius":400.0,"Angle":0.0,"MaxTargets":1,"Atk":1.0}]}],
        "Projectile":{"Speed":2000.0,"Range":400.0,"Radius":10.0,"LaunchDelayMs":50}"#;
    for on in [true, false] {
        let (mut client, server, _temp) = with_glyph(on, farther, bolt).await;
        client
            .send(C_START_INSTANCE_SKILL {
                SkillId: (1u64 << 28) | 10100,
                X: 16260.0,
                Y: 1253.0,
                Z: -4410.0,
                Endpoints: vec![SkillEndpoint {
                    X: 16900.0,
                    Y: 1253.0,
                    Z: -4380.0,
                }],
                ..Default::default()
            })
            .await;
        if on {
            let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
            assert_ne!(hit.Target, player_game_id(1));
        } else {
            // Its way and the action are over long before.
            tokio::time::sleep(Duration::from_millis(1_000)).await;
            let frames = client.frames_so_far().await;
            assert_eq!(all::<S_ACTION_STAGE>(&frames).len(), 1);
            assert!(all::<S_EACH_SKILL_RESULT>(&frames).is_empty());
        }
        drop(client);
        server.await.unwrap();
    }
}

/// Thunder Strike of the Berserker with its three strikes, as the client data has them: a charge
/// that names no stages.
const THUNDER_STRIKE: &str = r#"[{"TemplateId": 10104, "SkillId": 30300, "Categories": [4003, 157, 13, 102, 9011, 10000, 9999], "RedirectSkillId": 0, "MpCost": 90, "MaxChargeMs": 8273, "CooldownMs": 3000, "MaxStacks": 1, "CooldownGroup": 0, "SharedCooldownMs": 0, "InvincibleMs": 4584, "HitDelayMs": 455, "AttackRange": 100.0, "AttackAngle": 360.0, "OffsetDistance": 0.0, "IsNonDamaging": false, "HitOnRelease": true, "MovesCaster": false, "RootMotionDistance": -0.0, "DamageMultiplier": 1.0, "PhysicalFactor": 1.77, "MagicalFactor": 0.3, "CriticalChanceBasisPoints": 2500, "TotalAtk": 0.0, "DamageType": "Physical", "StageDurationsMs": [], "NextSkillId": 0, "IsHeld": true, "ChainFromMs": 0, "LeadsTo": [30310, 30311, 30312], "Opens": [30310, 30311, 30312]},
    {"TemplateId": 10104, "SkillId": 30310, "Categories": [4003, 157, 13, 133, 102, 9011, 10001, 9999], "RedirectSkillId": 0, "MpCost": 0, "CooldownMs": 0, "MaxStacks": 1, "CooldownGroup": 0, "SharedCooldownMs": 0, "InvincibleMs": 4584, "HitDelayMs": 348, "AttackRange": 220.0, "AttackAngle": 15.0, "OffsetDistance": -145.0, "IsNonDamaging": false, "HitOnRelease": false, "MovesCaster": false, "RootMotionDistance": 69.704, "DamageMultiplier": 1.0, "PhysicalFactor": 1.77, "MagicalFactor": 0.3, "CriticalChanceBasisPoints": 2500, "TotalAtk": 83.197, "DamageType": "Physical", "StageDurationsMs": [1848], "NextSkillId": 0, "RearCancelMs": 909, "ChainFromMs": 455},
    {"TemplateId": 10104, "SkillId": 30311, "Categories": [4003, 157, 13, 133, 102, 9011, 10002, 9999], "RedirectSkillId": 0, "MpCost": 0, "CooldownMs": 0, "MaxStacks": 1, "CooldownGroup": 0, "SharedCooldownMs": 0, "InvincibleMs": 4584, "HitDelayMs": 348, "AttackRange": 220.0, "AttackAngle": 15.0, "OffsetDistance": -145.0, "IsNonDamaging": false, "HitOnRelease": false, "MovesCaster": false, "RootMotionDistance": 69.704, "DamageMultiplier": 1.0, "PhysicalFactor": 1.77, "MagicalFactor": 0.3, "CriticalChanceBasisPoints": 2500, "TotalAtk": 153.6075, "DamageType": "Physical", "StageDurationsMs": [1848], "NextSkillId": 0, "RearCancelMs": 909, "ChainFromMs": 455},
    {"TemplateId": 10104, "SkillId": 30312, "Categories": [4003, 157, 13, 133, 102, 9011, 10003, 9999], "RedirectSkillId": 0, "MpCost": 0, "CooldownMs": 0, "MaxStacks": 1, "CooldownGroup": 0, "SharedCooldownMs": 0, "InvincibleMs": 4584, "HitDelayMs": 348, "AttackRange": 220.0, "AttackAngle": 15.0, "OffsetDistance": -145.0, "IsNonDamaging": false, "HitOnRelease": false, "MovesCaster": false, "RootMotionDistance": 69.704, "DamageMultiplier": 1.0, "PhysicalFactor": 1.77, "MagicalFactor": 0.3, "CriticalChanceBasisPoints": 2500, "TotalAtk": 234.6811, "DamageType": "Physical", "StageDurationsMs": [1848], "NextSkillId": 0, "RearCancelMs": 909, "ChainFromMs": 455},
    {"TemplateId": 10104, "SkillId": 30313, "Categories": [4003, 157, 13, 133, 102, 9011, 10004, 9999], "RedirectSkillId": 0, "MpCost": 0, "CooldownMs": 0, "MaxStacks": 1, "CooldownGroup": 0, "SharedCooldownMs": 0, "InvincibleMs": 4584, "HitDelayMs": 348, "AttackRange": 220.0, "AttackAngle": 15.0, "OffsetDistance": -145.0, "IsNonDamaging": false, "HitOnRelease": false, "MovesCaster": false, "RootMotionDistance": 69.704, "DamageMultiplier": 1.0, "PhysicalFactor": 1.77, "MagicalFactor": 0.3, "CriticalChanceBasisPoints": 2500, "TotalAtk": 166.064301, "DamageType": "Physical", "StageDurationsMs": [1848], "NextSkillId": 0, "RearCancelMs": 455, "ChainFromMs": 455}]"#;

/// Alice as a Berserker who has the glyph 7 with `passivity` on, and a client that holds Thunder
/// Strike.
async fn berserker(
    on: bool,
    passivity: &str,
) -> (TestClient, tokio::task::JoinHandle<()>, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let db: Database = Arc::new(Mutex::new(
        Store::open(&temp.path().join("test.db")).unwrap(),
    ));
    let hero = C_CREATE_USER {
        Name: "Alice".into(),
        Class: 3,
        ..Default::default()
    };
    db.lock().create("first", &hero).unwrap();
    if on {
        db.lock().activate_crests(1, &[7]).unwrap();
    }
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write("player_skills.json", THUNDER_STRIKE);
    write(
        "crests.json",
        r#"[{"Id":7,"CharacterClass":3,"RequiredLevel":1,"CostPoints":1,"PassivityId":7}]"#,
    );
    write(
        "passivities.json",
        &format!(r#"[{{"Id":7,"Condition":0,"SkillCategory":4003,{passivity}}}]"#),
    );
    write(
        "abnormalities.json",
        r#"[{"Id":900300,"DurationMs":2147483647,"Infinite":true,"IsBuff":true,
             "StatEffects":[{"Type":5,"Method":4,"Value":0.5}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let client = TestClient::connect(address, "first", 1).await;
    (client, server, temp)
}

fn thunder_strike(press: bool) -> C_PRESS_SKILL {
    C_PRESS_SKILL {
        SkillId: (1u64 << 28) | 30_300,
        Press: press,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        Heading: 0,
    }
}

#[tokio::test]
async fn a_glyph_charges_a_real_skill_faster() {
    let faster = r#""Type":220,"Method":3,"Value":1.5"#;
    for (on, speed, strike) in [(true, 1.5, 30_311), (false, 1.0, 30_310)] {
        let (mut client, server, _temp) = berserker(on, faster).await;
        client.send(thunder_strike(true)).await;
        let stage = client.receive_next::<S_ACTION_STAGE>().await;
        assert!((stage.Speed - speed).abs() < 1e-4, "{}", stage.Speed);
        // Half a second is short of the second strike, unless it charges faster.
        tokio::time::sleep(Duration::from_millis(450)).await;
        client.send(thunder_strike(false)).await;
        let stage = client.receive_next::<S_ACTION_STAGE>().await;
        assert_eq!(stage.SkillId & 0xfff_ffff, strike);
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_charge_slows_its_caster_until_it_ends_unless_a_glyph_says_no() {
    let slowed = |frames: &[Vec<u8>]| {
        let begun: Vec<S_ABNORMALITY_BEGIN> = all(frames);
        begun.iter().filter(|it| it.Id == 900_300).count()
    };
    let freed = |frames: &[Vec<u8>]| {
        let ended: Vec<S_ABNORMALITY_END> = all(frames);
        ended.iter().filter(|it| it.Id == 900_300).count()
    };
    let bonus = |frames: &[Vec<u8>]| {
        let stats = all::<S_PLAYER_STAT_UPDATE>(frames).pop().expect("stats");
        (stats.RunSpeed, stats.RunSpeedBonus)
    };
    for on in [false, true] {
        let (mut client, server, _temp) =
            berserker(on, r#""Type":219,"Method":0,"Value":0.0"#).await;
        let held = ask(&mut client, thunder_strike(true)).await;
        assert_eq!((slowed(&held), freed(&held)), (usize::from(!on), 0));
        let let_go = ask(&mut client, thunder_strike(false)).await;
        assert_eq!((slowed(&let_go), freed(&let_go)), (0, usize::from(!on)));
        if !on {
            let (slow, fast) = (bonus(&held), bonus(&let_go));
            assert_eq!(slow.0, fast.0);
            assert!(slow.1 < fast.1, "{slow:?} {fast:?}");
        }
        drop(client);
        server.await.unwrap();
    }
}

/// The damage of a strike of the same monster at a Warrior who does nothing, and at one who plays
/// `skill` of `category`. A glyph halves the damage while a skill of category 3002 runs.
async fn struck_while_casting(skill: u32, category: i32) -> (i64, i64) {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock().activate_crests(1, &[7]).unwrap();
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "crests.json",
        r#"[{"Id":7,"CharacterClass":0,"RequiredLevel":1,"CostPoints":1,"PassivityId":7}]"#,
    );
    write(
        "passivities.json",
        r#"[{"Id":7,"Type":75,"Method":3,"Value":0.5,"Condition":0,"SkillCategory":3002}]"#,
    );
    write(
        "player_skills.json",
        &format!(
            r#"[{{"TemplateId":10101,"SkillId":{skill},"Categories":[{category}],
                 "IsNonDamaging":true,"StageDurationsMs":[9000]}}]"#
        ),
    );
    write(
        "npcs.tsv",
        "header\n9\t92\t31\t1\t100000000\t1\t0\tHunter\t0\t0\t0\t0\t0\t0\t0\t1000\t0\n",
    );
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":92},"Name":"Hunter","Level":1,
             "MaxHp":100000000,"Behavior":{"Aggressive":true,"AggroRadius":900.0,"LeashRange":3000.0,
             "AttackRange":100.0,"AttackCooldownMs":100},
             "Spawns":[{"ZoneId":5,"X":16300.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":9,"TemplateId":92,"Skills":[{"SkillId":1101,"DurationMs":300,
             "AttackRange":100.0,"Impacts":[{"DelayMs":100,"Power":200.0,"Areas":[{"Radius":150.0}]}]}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    /// The damage of the next strike that is not critical.
    async fn struck(client: &mut TestClient) -> i64 {
        loop {
            let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
            if hit.Target == player_game_id(1) && !hit.Crit {
                return hit.Value;
            }
        }
    }
    let whole = struck(&mut client).await;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | u64::from(skill),
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    loop {
        let stage = client.receive_next::<S_ACTION_STAGE>().await;
        if stage.GameId == player_game_id(1) {
            break;
        }
    }
    let meanwhile = struck(&mut client).await;
    drop(client);
    server.await.unwrap();
    (whole, meanwhile)
}

#[tokio::test]
async fn glyphs_and_skills_lower_the_damage_while_a_skill_runs() {
    // Neither, the glyph, a skill that halves it by itself, and both.
    for (skill, category, parts) in [
        (10100, 1, 1),
        (10100, 3002, 2),
        (30100, 1, 2),
        (30100, 3002, 4),
    ] {
        let (whole, meanwhile) = struck_while_casting(skill, category).await;
        assert!(
            whole > 10 && (whole - parts * meanwhile).abs() < parts,
            "{skill} {category}: {whole} {meanwhile}"
        );
    }
}

#[tokio::test]
async fn a_glyph_gives_hp_for_the_strike_that_follows() {
    // Evasive Roll and Poison Blade of the Warrior, with the buff of the client data.
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    db.lock().activate_crests(1, &[7]).unwrap();
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute("UPDATE characters SET hp=10", [])
        .unwrap();
    for (name, text) in [
        (
            "crests.json",
            r#"[{"Id":7,"CharacterClass":0,"RequiredLevel":1,"CostPoints":1,"PassivityId":7}]"#,
        ),
        (
            "passivities.json",
            r#"[{"Id":7,"Type":209,"Method":4,"Value":21140.0,"Condition":0,"SkillCategory":1002}]"#,
        ),
        (
            "abnormalities.json",
            r#"[{"Id":21140,"DurationMs":30000,"IsBuff":true,"BySkillCategory":[1011],
                 "SkillEffects":[{"Type":151,"Method":3,"Value":1.03}]}]"#,
        ),
        (
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":20100,"Categories":[1002],"IsNonDamaging":true,
                 "StageDurationsMs":[50]},
                {"TemplateId":10101,"SkillId":110100,"Categories":[1011],"AttackRange":300.0,
                 "AttackAngle":360.0,"DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
        ),
        (
            "npcs.tsv",
            "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
             827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
        ),
        (
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
             5\t827\t5017\t16290.0\t1253.0\t-4410.0\n\
             5\t827\t5017\t16230.0\t1253.0\t-4410.0\n",
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |skill: u64| C_START_SKILL {
        SkillId: (1 << 28) | skill,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16290.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    // Without the buff a strike gives nothing.
    for (first, healed) in [(None, false), (Some(20_100), true)] {
        if let Some(first) = first {
            client.send(cast(first)).await;
            client.receive_next::<S_ACTION_END>().await;
        }
        client.send(cast(110_100)).await;
        let mut frames = Vec::new();
        loop {
            let frame = client.read().await;
            let ends = field_u16(&frame, 2).unwrap() == opcode::S_ACTION_END;
            frames.push(frame);
            if ends {
                break;
            }
        }
        frames.extend(client.frames_so_far().await);
        let own: Vec<S_CREATURE_CHANGE_HP> = all(&frames);
        let own = own
            .iter()
            .filter(|it| it.Target == player_game_id(1) && it.Diff > 0);
        let gains: Vec<_> = own.map(|it| (it.Diff, it.MaxHp)).collect();
        // Both monsters together give the 3% once.
        let share = |max: i64| (max as f64 * 0.03).round() as i64;
        assert_eq!(!gains.is_empty(), healed, "{gains:?}");
        assert!(
            gains
                .iter()
                .all(|&(gain, max)| (gain - share(max)).abs() <= 1),
            "{gains:?}"
        );
        assert!(gains.len() <= 1, "{gains:?}");
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn glyphs_halve_a_flat_hp_cost() {
    let half = r#""Type":73,"Method":3,"Value":0.5"#;
    let strike = r#""IsNonDamaging":true,"HpCost":74,"StageDurationsMs":[50]"#;
    for (on, cost) in [(true, 37), (false, 74)] {
        let (mut client, server, _temp) = with_glyph(on, half, strike).await;
        client
            .send(C_START_SKILL {
                SkillId: (1u64 << 28) | 10100,
                X: 16260.0,
                Y: 1253.0,
                Z: -4410.0,
                ..Default::default()
            })
            .await;
        let paid = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
        assert_eq!(paid.CurHp, paid.MaxHp - cost);
        drop(client);
        server.await.unwrap();
    }
}

/// Everything that begins on `target` in `frames`.
fn begun_on(frames: &[Vec<u8>], target: u64) -> Vec<u32> {
    let begun: Vec<S_ABNORMALITY_BEGIN> = all(frames);
    let begun = begun.iter().filter(|it| it.Target == target);
    let mut ids: Vec<_> = begun.map(|it| it.Id).collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn glyphs_of_a_party_buff_help_its_caster_and_everybody_it_reaches() {
    // Kaia's Shield of the Priest as the client data has it: for the caster by itself, and for
    // the others of its party around it.
    const SHIELD: u32 = 800_300;
    const FOR_CASTER: u32 = 28_030;
    const FOR_ALL: u32 = 28_100;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db: Database = Arc::new(Mutex::new(Store::open(&path).unwrap()));
    for (account, name, class) in [("first", "Alice", 6), ("second", "Boris", 0)] {
        let hero = C_CREATE_USER {
            Name: name.into(),
            Class: class,
            ..Default::default()
        };
        db.lock().create(account, &hero).unwrap();
    }
    // A passive skill of a crystal's kind, which wants a hit as well, stays silent.
    db.lock().activate_crests(1, &[1, 2]).unwrap();
    for (name, text) in [
        (
            "crests.json",
            r#"[{"Id":1,"CharacterClass":6,"RequiredLevel":1,"CostPoints":1,"PassivityId":1},
                {"Id":2,"CharacterClass":6,"RequiredLevel":1,"CostPoints":1,"PassivityId":2}]"#,
        ),
        (
            "class_skills.json",
            r#"{"6":[{"SkillId":3,"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,
                 "AutoLearn":true}]}"#,
        ),
        (
            "passivities.json",
            r#"[{"Id":1,"Type":157,"Method":4,"Value":28030.0,"Condition":25,"SkillCategory":7022},
                {"Id":2,"Type":156,"Method":4,"Value":28100.0,"Condition":25,"SkillCategory":7022},
                {"Id":3,"Type":157,"Method":4,"Value":900.0,"Condition":25}]"#,
        ),
        (
            "abnormalities.json",
            r#"[{"Id":800300,"DurationMs":20000,"IsBuff":true},{"Id":900,"DurationMs":20000,"IsBuff":true},
                {"Id":28030,"DurationMs":12000,"IsBuff":true},{"Id":28100,"DurationMs":6000,"IsBuff":true}]"#,
        ),
        (
            "player_skills.json",
            r#"[{"TemplateId":10107,"SkillId":220100,"Categories":[7022],"SparesEnemies":true,
                 "StageDurationsMs":[300],"SelfAbnormalities":[{"DelayMs":100,"AbnormalityId":800300}],
                 "Friendly":[{"TargetingId":1,"DelayMs":100,"Side":"Party","OthersOnly":true,
                     "Area":{"Radius":450.0,"Angle":360.0,"MaxTargets":4},"Abnormalities":[800300]}]}]"#,
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let shield = || C_START_SKILL {
        SkillId: (1 << 28) | 220_100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    // Alone it has both, and the stranger beside it nothing.
    alice.send(shield()).await;
    alice.receive_next::<S_ACTION_END>().await;
    let seen = boris.frames_after(&mut alice).await;
    assert_eq!(
        begun_on(&seen, player_game_id(1)),
        [FOR_CASTER, FOR_ALL, SHIELD]
    );
    assert!(begun_on(&seen, player_game_id(2)).is_empty());
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(shield()).await;
    alice.receive_next::<S_ACTION_END>().await;
    let seen = boris.frames_after(&mut alice).await;
    assert_eq!(begun_on(&seen, player_game_id(2)), [FOR_ALL, SHIELD]);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_shout_without_power_brings_the_debuff_of_its_glyph() {
    // Infuriate of the Warrior as the client data has it.
    let slow = r#""Type":156,"Method":4,"Value":21200.0,"Once":true"#;
    let infuriate = |on: bool| async move {
        let temp = tempfile::tempdir().unwrap();
        let db = test_store(&temp.path().join("test.db"));
        if on {
            db.lock().activate_crests(1, &[7]).unwrap();
        }
        for (name, text) in [
            (
                "crests.json",
                r#"[{"Id":7,"CharacterClass":0,"RequiredLevel":1,"CostPoints":1,"PassivityId":7}]"#
                    .to_string(),
            ),
            (
                "passivities.json",
                format!(r#"[{{"Id":7,"Condition":25,"SkillCategory":1035,{slow}}}]"#),
            ),
            (
                "abnormalities.json",
                r#"[{"Id":21200,"DurationMs":60000,
                     "StatEffects":[{"Type":5,"Method":4,"Value":0.5}]}]"#
                    .to_string(),
            ),
            (
                "player_skills.json",
                r#"[{"TemplateId":10101,"SkillId":350100,"Categories":[1035],"AttackRange":250.0,
                     "AttackAngle":360.0,"StageDurationsMs":[300],
                     "Impacts":[{"DelayMs":100,"Power":0.0,"TargetingId":1,"TargetingIndex":0,
                         "Areas":[{"Radius":250.0,"Angle":360.0,"MaxTargets":20,"Atk":0.0}]}]}]"#
                    .to_string(),
            ),
            (
                "npcs.tsv",
                "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
                 827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n"
                    .to_string(),
            ),
            (
                "spawns.tsv",
                "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
                 5\t827\t5017\t16360.0\t1253.0\t-4410.0\n"
                    .to_string(),
            ),
        ] {
            std::fs::write(temp.path().join(name), text).unwrap();
        }
        let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
        let (address, server) = host_test_world(db, catalog, None, 1).await;
        let mut client = TestClient::connect(address, "first", 1).await;
        let monster = client.receive_next::<S_SPAWN_NPC>().await.GameId;
        // The debuff may be resisted.
        let mut landed = 0;
        for _ in 0..12 {
            client
                .send(C_START_SKILL {
                    SkillId: (1 << 28) | 350_100,
                    X: 16260.0,
                    Y: 1253.0,
                    Z: -4410.0,
                    ..Default::default()
                })
                .await;
            let mut frames = Vec::new();
            loop {
                let frame = client.read().await;
                let ended = field_u16(&frame, 2).unwrap() == opcode::S_ACTION_END
                    && S_ACTION_END::decode(&frame).unwrap().GameId == player_game_id(1);
                frames.push(frame);
                if ended {
                    break;
                }
            }
            landed += begun_on(&frames, monster).len();
            if landed > 0 {
                break;
            }
        }
        drop(client);
        server.await.unwrap();
        landed
    };
    assert_eq!(infuriate(true).await, 1);
    assert_eq!(infuriate(false).await, 0);
}

#[tokio::test]
async fn an_item_without_an_answer_says_so_and_stays() {
    let world = world(20, &[], 1).await;
    let (mut alice, _) = world.enter().await;
    let frames = consume(&mut alice, BOX).await;
    assert!(says(&frames, "SMT_CANT_USE_ITEM_NOW"));
    assert_eq!(world.left(BOX), 2);
    drop(alice);
    world.server.await.unwrap();
}
