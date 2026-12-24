// SPDX-License-Identifier: AGPL-3.0-only
//! Duels between groups: the way into them, the fight, and every way out.

use super::*;
use std::collections::BTreeMap;

const GROUP_DUEL: i32 = 18;
const JAB: u32 = 10_100;
const FINISHER: u32 = 10_200;
/// Heals everybody around who is no enemy.
const HEAL: u32 = 10_300;
/// Leads to a town.
const SCROLL: u32 = 72;

const NAMES: [(&str, &str); 5] = [
    ("first", "Alice"),
    ("second", "Boris"),
    ("third", "Clara"),
    ("fourth", "Dora"),
    ("fifth", "Emil"),
];

/// So many characters who stand together, with a weak skill, a deadly one and one that heals.
async fn crowd(count: usize) -> (tempfile::TempDir, Vec<TestClient>) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    for (account, name) in &NAMES[2..] {
        let new = C_CREATE_USER {
            Name: (*name).into(),
            ..Default::default()
        };
        db.lock().create(account, &new).unwrap();
    }
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(
        "DELETE FROM inventory_items;
         UPDATE characters SET zone_id=5, x=16260, y=1253, z=-4410, heading=0, level=20, hp=1000",
    )
    .unwrap();
    let strike = |id: u32, multiplier: f32| {
        format!(
            r#"{{"TemplateId":10101,"SkillId":{id},"AttackRange":300.0,"AttackAngle":360.0,
                "DamageMultiplier":{multiplier:.3},"MaxTargets":20,"StageDurationsMs":[100]}}"#
        )
    };
    put(
        &temp,
        "player_skills.json",
        format!(
            r#"[{},{},{{"TemplateId":10101,"SkillId":{HEAL},"SparesEnemies":true,"StageDurationsMs":[100],
                "Friendly":[{{"TargetingId":1,"Side":"Allies","Area":{{"Radius":300.0,"MaxTargets":20,
                  "HpChange":{{"Points":50.0}}}}}}]}}]"#,
            strike(JAB, 0.01),
            strike(FINISHER, 1000.0)
        ),
    );
    put(
        &temp,
        "item_use.json",
        format!(
            r#"[{{"TemplateId":{SCROLL},"Category":"magical","LinkSkillId":60130100,
                "Recall":{{"CastMs":400,"Target":"Haven"}}}}]"#
        ),
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, _server) = host_test_world(db, catalog, None, count).await;
    let mut clients = Vec::new();
    for (id, (account, _)) in (1..).zip(&NAMES[..count]) {
        clients.push(TestClient::connect(address, account, id).await);
    }
    (temp, clients)
}

fn open(goal: i32, anybody: bool) -> C_CREATE_GROUP_DUEL {
    C_CREATE_GROUP_DUEL {
        Message: "Come and fight".into(),
        Goal: goal,
        AnybodyMayJoin: anybody,
    }
}

fn join() -> C_JOIN_GROUP_DUEL {
    C_JOIN_GROUP_DUEL {
        Name: "Alice".into(),
    }
}

/// `leader` opens a duel, `other` joins it, and both are ready: the countdown runs.
pub(super) async fn agree(leader: &mut TestClient, name: &str, other: &mut TestClient) {
    ask(leader, open(1, true)).await;
    other.send(C_JOIN_GROUP_DUEL { Name: name.into() }).await;
    ping_through(other).await;
    other.send(ready(true)).await;
    ping_through(other).await;
    leader.send(ready(true)).await;
    for client in [leader, other] {
        client.receive_next::<S_COUNTDOWN_GROUP_DUEL>().await;
    }
}

fn ready(ready: bool) -> C_TOGGLE_GROUP_DUEL_READY {
    C_TOGGLE_GROUP_DUEL_READY { Ready: ready }
}

fn swing(skill: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: action(skill),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    }
}

/// The last picture of the window among `frames`.
fn window(frames: &[Vec<u8>]) -> S_GROUP_DUEL_INIT {
    all::<S_GROUP_DUEL_INIT>(frames).pop().expect("no window")
}

fn names(team: &[GroupDuelSlot]) -> Vec<&str> {
    let taken = team.iter().filter(|slot| !slot.Empty);
    taken.map(|slot| slot.Name.as_str()).collect()
}

/// Alice opens a duel, all others join it in turn, and she starts it. The fight has begun.
async fn begin(clients: &mut [TestClient], goal: i32) {
    ask(&mut clients[0], open(goal, true)).await;
    for client in &mut clients[1..] {
        client.send(join()).await;
        ping_through(client).await;
    }
    for client in &mut clients[1..] {
        client.send(ready(true)).await;
        ping_through(client).await;
    }
    clients[0].send(ready(true)).await;
    for client in clients {
        let count = client.receive_next::<S_COUNTDOWN_GROUP_DUEL>().await;
        assert_eq!((count.Starts, count.Seconds), (true, 5));
        client.receive_next::<S_SHOW_HP>().await;
        client.frames_so_far().await;
    }
}

/// Everybody whose HP changed among `frames`, and what they have left.
fn hurt(frames: &[Vec<u8>]) -> BTreeMap<u64, i64> {
    let changes = all::<S_CREATURE_CHANGE_HP>(frames).into_iter();
    changes.map(|one| (one.Target, one.CurHp)).collect()
}

/// Whom `healer` heals with one cast. Every heal shows, also one that has nothing to restore.
async fn healed_by(healer: &mut TestClient, id: i32) -> Vec<u64> {
    healer.send(swing(HEAL)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let results = all::<S_EACH_SKILL_RESULT>(&healer.frames_so_far().await);
    let own = |hit: &&S_EACH_SKILL_RESULT| {
        hit.Source == player_game_id(id) && hit.SkillId == action(HEAL)
    };
    let healed = results.iter().filter(own);
    let mut healed: Vec<_> = healed.map(|hit| hit.Target).collect();
    healed.sort_unstable();
    healed
}

#[tokio::test]
async fn two_players_go_through_the_window_into_a_fight_that_leaves_one_hp() {
    let (_temp, mut clients) = crowd(2).await;
    let [alice, boris] = &mut clients[..] else {
        unreachable!()
    };
    let opened = window(&ask(alice, open(0, false)).await);
    assert_eq!(names(&opened.First), ["Alice"]);
    assert_eq!((opened.First.len(), opened.Second.len()), (10, 10));
    assert_eq!((opened.MasterTeam, opened.MasterSlot), (0, 0));
    assert_eq!(
        (opened.Message.as_str(), opened.LimitSeconds),
        ("Come and fight", 360)
    );
    // It is not open to everybody, and one player is no duel.
    let refused = ask(boris, join()).await;
    assert!(says(&refused, "SMT_GROUP_DUEL_CANT_JOIN_IS_NOT_PERMIT"));
    let refused = ask(alice, ready(true)).await;
    assert!(says(&refused, "SMT_GROUP_DUEL_CANT_START_NO_READY"));
    // An invitation opens the way.
    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: GROUP_DUEL,
            ..Default::default()
        })
        .await;
    let asked = boris.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(
        (asked.Type, asked.SenderName.as_str()),
        (GROUP_DUEL, "Alice")
    );
    let (kind, id) = (GROUP_DUEL, asked.Id);
    let accept = C_ACCEPT_CONTRACT { Type: kind, Id: id };
    let joined = window(&ask(boris, accept).await);
    assert_eq!((names(&joined.Second), joined.OwnTeam), (vec!["Boris"], 1));
    // Alice cannot start alone; who is ready stays.
    let refused = ask(alice, ready(true)).await;
    assert!(says(&refused, "SMT_GROUP_DUEL_CANT_START_NO_READY"));
    ask(boris, ready(true)).await;
    let refused = ask(boris, C_LEAVE_GROUP_DUEL {}).await;
    assert!(says(&refused, "SMT_GROUP_DUEL_CANNOT_EXIT_IS_READY"));
    let told = alice.frames_so_far().await;
    assert!(says(&told, "SMT_GROUP_DUEL_READY_ALL"));

    alice.send(ready(true)).await;
    for client in [&mut *alice, &mut *boris] {
        client.receive_next::<S_COUNTDOWN_GROUP_DUEL>().await;
    }
    // Nobody is hurt before the countdown is over.
    assert!(hurt(&ask(alice, swing(FINISHER)).await).is_empty());
    for client in [&mut *alice, &mut *boris] {
        assert_eq!(client.receive_next::<S_CHANGE_RELATION>().await.Relation, 5);
        assert!(client.receive_next::<S_SHOW_HP>().await.Enemy);
    }
    // No journey leads out of it.
    let refused = ask(boris, C_TELEPORT_TO_POS::default()).await;
    assert!(says(&refused, "SMT_GROUP_DUEL_CANT_TELEPORT_IS_DUEL"));
    let read = C_USE_ITEM {
        ItemId: SCROLL,
        Amount: 1,
        ..Default::default()
    };
    let refused = ask(boris, read).await;
    assert!(says(&refused, "SMT_GROUP_DUEL_CANT_TELEPORT_IS_DUEL"));
    alice.send(swing(FINISHER)).await;
    let beaten = boris.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!((beaten.Target, beaten.CurHp), (player_game_id(2), 1));
    let end = alice.frames_so_far().await;
    assert!(says(&end, "SMT_GROUP_DUEL_WIN"));
    assert_eq!(all::<S_GROUP_DUEL_FIN>(&end).len(), 1);
    let end = boris.frames_so_far().await;
    let relations = all::<S_CHANGE_RELATION>(&end);
    assert_eq!(relations.last().unwrap().Relation, 1);
    assert_eq!(all::<S_GROUP_DUEL_FIN>(&end).len(), 1);
    // It is over: the next blow hurts nobody, and the window shows who won.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(hurt(&ask(alice, swing(FINISHER)).await).is_empty());
    for client in [alice, boris] {
        client.send(C_GROUP_DUEL_RECORD {}).await;
        let record = client.receive_next::<S_GROUP_DUEL_RECORD>().await;
        assert!(record.Finished && record.FirstWon && !record.SecondWon);
        assert_eq!(record.Second[0].Name, "Boris");
    }
}

#[tokio::test]
async fn teams_strike_each_other_alone_and_nobody_heals_them_from_outside() {
    let (_temp, mut clients) = crowd(5).await;
    // The smaller team takes the next one: Alice and Clara against Boris and Dora.
    begin(&mut clients[..4], 0).await;
    let [alice, _boris, clara, dora, emil] = &mut clients[..] else {
        unreachable!()
    };
    let struck = hurt(&ask(alice, swing(JAB)).await);
    let targets: Vec<_> = struck.keys().copied().collect();
    assert_eq!(targets, [player_game_id(2), player_game_id(4)]);
    // Emil heals neither side, and no blow of his counts.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(healed_by(emil, 5).await, [player_game_id(5)]);
    assert!(hurt(&ask(emil, swing(FINISHER)).await).is_empty());
    // Dora heals herself, Boris and Emil outside, not those she fights.
    let friends = [2, 4, 5].map(player_game_id);
    assert_eq!(healed_by(dora, 4).await, friends);
    // Both of the other team are beaten at once, which decides it.
    clara.frames_so_far().await;
    clara.send(swing(FINISHER)).await;
    ping_through(clara).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let end = alice.frames_so_far().await;
    assert!(says(&end, "SMT_GROUP_DUEL_WIN"));
    assert!(
        !all::<S_LEAVE_PARTY>(&end).is_empty(),
        "the team is still a party"
    );
}

#[tokio::test]
async fn whoever_goes_is_out_and_time_decides_what_is_left() {
    // Two have to be out: one who leaves the game and one who gives up.
    let (_temp, mut clients) = crowd(4).await;
    begin(&mut clients, 2).await;
    let dora = clients.pop().unwrap();
    let clara = clients.pop().unwrap();
    drop(dora);
    clients[0].receive_next::<S_DESPAWN_USER>().await;
    assert!(!says(
        &clients[0].frames_so_far().await,
        "SMT_GROUP_DUEL_WIN"
    ));
    let given_up = ask(&mut clients[1], C_LEAVE_GROUP_DUEL {}).await;
    assert!(says(&given_up, "SMT_GROUP_DUEL_GIVE_UP"));
    assert!(says(
        &clients[0].frames_so_far().await,
        "SMT_GROUP_DUEL_WIN"
    ));
    drop((clara, clients));

    // Nobody strikes: after six minutes it is a draw, and they were warned.
    let (_temp, mut clients) = crowd(2).await;
    begin(&mut clients, 1).await;
    let mut heard = Vec::new();
    for _ in 0..37 {
        tokio::time::sleep(Duration::from_secs(10)).await;
        heard.extend(clients[1].frames_so_far().await);
    }
    let warned = all::<S_COUNTDOWN_GROUP_DUEL>(&heard);
    assert_eq!(
        (warned.len(), warned[0].Starts, warned[0].Seconds),
        (1, false, 10)
    );
    assert!(says(&heard, "SMT_GROUP_DUEL_DRAW"));
}
