// SPDX-License-Identifier: AGPL-3.0-only
//! Players who raise the dead, and skills that take debuffs off.

use super::*;
use tera_database::Container;
use tera_protocol::sysmsg;

const PRIEST: i32 = 6;
const MYSTIC: i32 = 7;
const AT: [f32; 3] = [16260.0, 1253.0, -4410.0];
/// Resurrect of the Priest, with half of the HP and MP, and of the Mystic, with a fifth.
const PRIEST_RAISES: u32 = 120_100;
const MYSTIC_RAISES: u32 = 100_100;
/// Purifying Circle of the Priest; the Mystic's Resurrect has the same number.
const CIRCLE: u32 = 100_100;
/// Scroll of Resurrection and its common skill.
const SCROLL: u32 = 7_214;
const SCROLL_SKILL: u32 = 60_410_100;
/// The abnormality of Vow of Rebirth.
const VOW: u32 = 700_100;
const POISON: u32 = 10_300;
const IMMUNE: u32 = 10_301;
const BLESSING: u32 = 10_302;
/// A debuff of low level that no skill takes off.
const CURSE: u32 = 8_000_684;

fn action(id: u32) -> u64 {
    (1u64 << 28) | u64::from(id)
}

fn skill(template: i32, id: u32, friendly: &str) -> String {
    format!(
        r#"{{"TemplateId":{template},"SkillId":{id},"SparesEnemies":true,"StageDurationsMs":[250],
            "Friendly":[{friendly}]}}"#
    )
}

/// Alice the Priest and Clara the Mystic, with Boris the Warrior `ahead` of both. Alice has two
/// scrolls that raise the dead.
async fn world(
    ahead: f32,
    solo_zone: Option<i32>,
    connections: usize,
) -> (
    tempfile::TempDir,
    Database,
    std::net::SocketAddr,
    tokio::task::JoinHandle<()>,
) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db: Database = Arc::new(Mutex::new(Store::open(&path).unwrap()));
    let players = [
        ("first", "Alice", PRIEST),
        ("second", "Boris", 0),
        ("third", "Clara", MYSTIC),
    ];
    for (account, name, class) in players {
        let new = C_CREATE_USER {
            Name: name.into(),
            Class: class,
            ..Default::default()
        };
        db.lock().create(account, &new).unwrap();
    }
    let [x, y, z] = AT;
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "UPDATE characters SET zone_id=5,x={x},y={y},z={z},heading=0,level=65;
             UPDATE characters SET x={} WHERE id=2;
             INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (900,1,{SCROLL},0,30,2);",
            x + ahead
        ))
        .unwrap();
    let dead = |delay: u32, radius: f32| {
        format!(
            r#"{{"TargetingId":1,"DelayMs":{delay},"Side":"Dead","OthersOnly":true,
                "Area":{{"Radius":{radius:.1},"Offset":{radius:.1},"MaxTargets":1}}}}"#
        )
    };
    let circle = r#"{"TargetingId":1,"DelayMs":50,"Side":"Allies",
        "Area":{"Radius":250.0,"Offset":175.0,"MaxTargets":15}}"#;
    let skills = [
        skill(10_107, PRIEST_RAISES, &dead(50, 70.0)),
        skill(10_107, CIRCLE, circle),
        skill(10_108, MYSTIC_RAISES, &dead(50, 70.0)),
        skill(9_999, SCROLL_SKILL, &dead(150, 60.0)),
    ];
    let learned = |ids: &[u32]| {
        let rows: Vec<_> = ids
            .iter()
            .map(|id| {
                format!(
                    r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1}}"#
                )
            })
            .collect();
        rows.join(",")
    };
    for (name, text) in [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        (
            "class_skills.json",
            format!(
                r#"{{"{PRIEST}":[{}],"{MYSTIC}":[{}]}}"#,
                learned(&[PRIEST_RAISES, CIRCLE]),
                learned(&[MYSTIC_RAISES])
            ),
        ),
        (
            "item_use.json",
            format!(
                r#"[{{"TemplateId":{SCROLL},"Category":"magical","CombatItemType":"DISPOSAL",
                    "LinkSkillId":{SCROLL_SKILL}}}]"#
            ),
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{VOW},"DurationMs":600000,"IsBuff":true,"Level":10,
                      "Rebirth":{{"Share":1.0,"Mp":true}}}},
                    {{"Id":{POISON},"DurationMs":600000,"Level":30}},
                    {{"Id":{IMMUNE},"DurationMs":600000,"Level":31}},
                    {{"Id":{CURSE},"DurationMs":600000,"Level":1}},
                    {{"Id":{BLESSING},"DurationMs":600000,"IsBuff":true,"Level":1}}]"#
            ),
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) =
        host_test_world(db.clone(), Arc::new(catalog), solo_zone, connections).await;
    (temp, db, address, server)
}

async fn console(client: &mut TestClient, line: &str) {
    client
        .send(C_CHAT {
            Message: line.into(),
            ..Default::default()
        })
        .await;
}

async fn die(client: &mut TestClient) {
    console(client, "/@killme").await;
    client.receive_next::<S_SHOW_DEAD_UI>().await;
    told(client).await;
}

/// Casts `skill` where the caster stands and waits for its end.
async fn cast(client: &mut TestClient, skill: u32) {
    client
        .send(C_START_SKILL {
            SkillId: action(skill),
            X: AT[0],
            Y: AT[1],
            Z: AT[2],
            ..Default::default()
        })
        .await;
    client.receive_next::<S_ACTION_END>().await;
}

/// The offers and system messages `client` got until now.
async fn told(client: &mut TestClient) -> (Vec<S_SHOW_REVIVE_UI>, Vec<String>) {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let (mut offers, mut messages) = (Vec::new(), Vec::new());
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_SHOW_REVIVE_UI => offers.push(S_SHOW_REVIVE_UI::decode(&packet).unwrap()),
            opcode::S_SYSTEM_MESSAGE => {
                messages.push(S_SYSTEM_MESSAGE::decode(&packet).unwrap().Message);
            }
            opcode::S_RESPONSE_GAMESTAT_PONG => return (offers, messages),
            _ => {}
        }
    }
}

fn accept() -> C_REVIVE_NOW {
    C_REVIVE_NOW { Type: 1, Id: -1 }
}

/// The dead `client` accepts and gets up where it lies. Returns its HP and MP as shares.
async fn gets_up(client: &mut TestClient) -> (f64, f64) {
    client.send(accept()).await;
    let alive = client.receive_next::<S_CREATURE_LIFE>().await;
    assert!(alive.Alive);
    let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    (
        stats.Hp as f64 / stats.MaxHp as f64,
        f64::from(stats.Mp) / f64::from(stats.MaxMp),
    )
}

fn close(share: (f64, f64), expected: f64) {
    let near = |part: f64| (part - expected).abs() < 0.01;
    assert!(near(share.0) && near(share.1), "{share:?} for {expected}");
}

#[tokio::test]
async fn a_priest_raises_a_party_member_where_it_lies() {
    let (_temp, _db, address, server) = world(100.0, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    // Nobody is dead yet.
    cast(&mut alice, PRIEST_RAISES).await;
    assert!(told(&mut boris).await.0.is_empty());
    boris.send(accept()).await;
    let refused = sysmsg::format("SMT_BATTLE_CANNOT_RESURRECT", &[]);
    assert_eq!(told(&mut boris).await.1, [refused]);

    die(&mut boris).await;
    // Without an offer there is nothing to accept.
    boris.send(accept()).await;
    let refused = sysmsg::format("SMT_CANNOT_RESURRECT", &[]);
    assert_eq!(told(&mut boris).await.1, [refused]);
    cast(&mut alice, PRIEST_RAISES).await;
    let (offers, _) = told(&mut boris).await;
    let [offer] = &offers[..] else {
        panic!("{offers:?}")
    };
    assert_eq!((offer.Name.as_str(), offer.Kind), ("Alice", 0));
    told(&mut alice).await;
    close(gets_up(&mut boris).await, 0.5);
    let raised = sysmsg::format("SMT_BATTLE_RESURRECT", &[("UserName", "Boris")]);
    // It did not travel: the next answer comes at once, without a zone to load.
    assert_eq!(told(&mut boris).await.1, [raised]);
    let told_party = sysmsg::format(
        "SMT_BATTLE_PARTY_RESURRECT",
        &[("PartyPlayerName", "Boris")],
    );
    assert_eq!(told(&mut alice).await.1, [told_party]);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn an_offer_can_be_refused_and_the_safe_place_ends_it() {
    let (_temp, _db, address, server) = world(100.0, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    die(&mut boris).await;
    cast(&mut alice, PRIEST_RAISES).await;
    assert_eq!(told(&mut boris).await.0.len(), 1);
    boris.send(C_CANCEL_REVIVE {}).await;
    assert_eq!(
        boris
            .receive_next::<S_SHOW_DEAD_UI>()
            .await
            .MinutesRemaining,
        30
    );
    boris.send(accept()).await;
    let refused = sysmsg::format("SMT_CANNOT_RESURRECT", &[]);
    assert_eq!(told(&mut boris).await.1, [refused]);

    // Somebody may ask again. This time the player rather goes to the safe place.
    cast(&mut alice, PRIEST_RAISES).await;
    assert_eq!(told(&mut boris).await.0.len(), 1);
    boris.send(C_REVIVE_NOW::default()).await;
    assert!(boris.receive_next::<S_CREATURE_LIFE>().await.Alive);
    boris.receive_next::<S_LOAD_TOPO>().await;
    boris
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    told(&mut boris).await;
    boris.send(accept()).await;
    let refused = sysmsg::format("SMT_BATTLE_CANNOT_RESURRECT", &[]);
    assert_eq!(told(&mut boris).await.1, [refused]);
    // Nor does the old offer wait for the next death.
    die(&mut boris).await;
    boris.send(accept()).await;
    let refused = sysmsg::format("SMT_CANNOT_RESURRECT", &[]);
    assert_eq!(told(&mut boris).await.1, [refused]);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn the_first_of_two_offers_counts_even_without_its_caster() {
    let (_temp, _db, address, server) = world(90.0, None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let mut clara = TestClient::connect(address, "third", 3).await;
    die(&mut boris).await;
    cast(&mut clara, MYSTIC_RAISES).await;
    cast(&mut alice, PRIEST_RAISES).await;
    let (offers, _) = told(&mut boris).await;
    let names: Vec<_> = offers.iter().map(|offer| offer.Name.as_str()).collect();
    assert_eq!(names, ["Clara"]);
    drop(clara);
    tokio::time::sleep(Duration::from_millis(200)).await;
    close(gets_up(&mut boris).await, 0.2);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn nobody_is_raised_out_of_reach_or_in_another_instance() {
    for (ahead, solo_zone) in [(300.0, None), (100.0, Some(5))] {
        let (_temp, db, address, server) = world(ahead, solo_zone, 2).await;
        let mut alice = TestClient::connect(address, "first", 1).await;
        let mut boris = TestClient::connect(address, "second", 2).await;
        die(&mut boris).await;
        cast(&mut alice, PRIEST_RAISES).await;
        alice.send(use_scroll()).await;
        alice.receive_next::<S_ACTION_END>().await;
        assert!(told(&mut boris).await.0.is_empty(), "{ahead} {solo_zone:?}");
        assert_eq!(scrolls(&db), 2, "nobody was asked");
        drop((alice, boris));
        server.await.unwrap();
    }
}

fn use_scroll() -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: SCROLL,
        ..Default::default()
    }
}

fn scrolls(db: &Database) -> u32 {
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    bag.iter()
        .filter(|held| held.template == SCROLL)
        .map(|held| held.amount)
        .sum()
}

#[tokio::test]
async fn a_scroll_is_used_up_only_when_somebody_is_asked() {
    let (_temp, db, address, server) = world(100.0, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    die(&mut boris).await;
    alice.send(use_scroll()).await;
    alice.receive_next::<S_ACTION_END>().await;
    told(&mut alice).await;
    let (offers, _) = told(&mut boris).await;
    assert_eq!(offers.len(), 1);
    assert_eq!(scrolls(&db), 1);
    // While the player thinks about it, a second scroll does nothing and stays whole.
    alice.send(use_scroll()).await;
    alice.receive_next::<S_ACTION_END>().await;
    told(&mut alice).await;
    assert!(told(&mut boris).await.0.is_empty());
    assert_eq!(scrolls(&db), 1);
    close(gets_up(&mut boris).await, 0.2);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_vow_of_rebirth_offers_its_holder_to_get_up_once() {
    let (_temp, _db, address, server) = world(100.0, None, 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    console(&mut boris, &format!("/@abnormality {VOW} 600000")).await;
    boris.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert!(told(&mut boris).await.0.is_empty(), "alive");
    console(&mut boris, "/@killme").await;
    boris.receive_next::<S_SHOW_DEAD_UI>().await;
    let offer = boris.receive_next::<S_SHOW_REVIVE_UI>().await;
    assert_eq!(offer.Name, "");
    close(gets_up(&mut boris).await, 1.0);
    die(&mut boris).await;
    assert!(told(&mut boris).await.0.is_empty(), "it is used up");
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn a_circle_takes_debuffs_off_but_neither_buffs_nor_immune_ones() {
    let (_temp, _db, address, server) = world(200.0, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    for client in [&mut alice, &mut boris] {
        for id in [POISON, IMMUNE, BLESSING, CURSE] {
            console(client, &format!("/@abnormality {id} 600000")).await;
        }
        told(client).await;
    }
    told(&mut boris).await;
    cast(&mut alice, CIRCLE).await;
    boris
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let mut ended = Vec::new();
    loop {
        let packet = boris.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_END => {
                let end = S_ABNORMALITY_END::decode(&packet).unwrap();
                ended.push((end.Target, end.Id));
            }
            opcode::S_RESPONSE_GAMESTAT_PONG => break,
            _ => {}
        }
    }
    ended.sort_unstable();
    // Both stand in the circle.
    assert_eq!(
        ended,
        [(player_game_id(1), POISON), (player_game_id(2), POISON)]
    );
    drop((alice, boris));
    server.await.unwrap();
}
