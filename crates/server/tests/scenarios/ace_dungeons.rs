// SPDX-License-Identifier: AGPL-3.0-only

//! Ace dungeons: a player goes in alone with tasks and gets medals by how well it did them.
use super::*;

/// Akasha's Hideout, where it begins, where it lets out, and the boss whose death clears it.
const HIDEOUT: i32 = 9031;
const DOOR: [f32; 3] = [68_482.0, 125_779.0, 776.0];
const EXIT: i32 = 7031;
const MEDALS: i32 = 610;
const HITS: i32 = 1;
const TIME: i32 = 2;
const COMBO: i32 = 3;

/// The hideout with its boss at the door, which strikes whoever comes near about once a second,
/// if it is `fierce`. The timer starts with the flags of the dungeon and of the task.
async fn world(fierce: bool, connections: usize) -> World {
    let [x, y, z] = DOOR;
    let body = r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#;
    let boss = format!(
        "header\n431\t5005\t300843\t1\t100000\t1\t0\tAce Akasha\t0\t0\t0\t0\t0\t0\t0\t0\t2\t0\t60\t110\t\
         {body}\n"
    );
    let behavior = format!(
        r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":431,"TemplateId":5005}},"Name":"Ace Akasha",
            "Level":1,"MaxHp":100000,"Behavior":{{"Aggressive":{fierce},"AggroRadius":500.0,
            "AttackRange":300.0,"AttackDamage":1,"AttackCooldownMs":500}},
            "Spawns":[{{"ZoneId":{HIDEOUT},"X":{},"Y":{y},"Z":{z}}}]}}]}}"#,
        x + 20.0
    );
    let content = format!(
        r#"{{"dungeonEvents": [
            {{"zoneId": {HIDEOUT}, "trigger": "initialize", "tasks": [
                {{"action": {{"flag": {{"name": "open", "value": 1}}}}}}]}},
            {{"zoneId": {HIDEOUT}, "trigger": {{"flag": "dwTimer,open"}}, "tasks": [
                {{"action": {{"timer": {{"name": "dwTimer", "action": "start", "forward": true,
                    "value": 0}}}}}}]}}]}}"#
    );
    let skill = r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
        "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#;
    let attack = r#"[{"HuntingZoneId":431,"TemplateId":5005,"Skills":[
        {"SkillId":1106,"DurationMs":400,"AttackRange":300.0}]}]"#;
    let points = r#"[{"Id":610,"Group":9,"Grade":6,"MostPoints":999999,"Goods":{}}]"#;
    Setup::new()
        .level(65)
        .file("quests.json", "[]")
        .file("player_skills.json", skill)
        .file("npc_skills.json", if fierce { attack } else { "[]" })
        .file("reputations.json", points)
        .file("npcs.tsv", boss)
        .file("gameplay.json", behavior)
        .file("content.json", content)
        .host(connections)
        .await
}

fn request(tasks: &[i32], random: bool) -> C_DUNGEON_WORK_ENTER {
    let tasks = tasks.iter().map(|&task| DungeonWorkTask { Task: task });
    C_DUNGEON_WORK_ENTER {
        Tasks: tasks.collect(),
        Dungeon: HIDEOUT,
        Random: random,
    }
}

/// Goes in from the window; returns what came with the arrival.
async fn enter(client: &mut TestClient, tasks: &[i32]) -> Vec<Vec<u8>> {
    client.send(request(tasks, false)).await;
    assert_eq!(client.receive_next::<S_LOAD_TOPO>().await.Zone, HIDEOUT);
    arrive(client).await;
    client.frames_so_far().await
}

/// The tasks the window inside shows.
fn shown(frames: &[Vec<u8>]) -> Vec<i32> {
    let window = all::<S_DUNGEON_WORK_ENTER>(frames).pop();
    window.map_or_else(Vec::new, |window| {
        window.Tasks.into_iter().map(|task| task.Task).collect()
    })
}

/// The last value it shows for `task`.
fn progress(frames: &[Vec<u8>], task: i32) -> Option<i32> {
    let updates = all::<S_DUNGEON_WORK_UPDATE>(frames).into_iter();
    let mut updates = updates.filter(|update| update.Task == task);
    updates.next_back().map(|update| update.Value)
}

async fn strike(client: &mut TestClient) -> Vec<Vec<u8>> {
    let [x, y, z] = DOOR;
    client
        .send(C_START_SKILL {
            SkillId: action(10_100),
            X: x,
            Y: y,
            Z: z,
            DestX: x + 20.0,
            DestY: y,
            DestZ: z,
            ..Default::default()
        })
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.frames_so_far().await
}

/// Strikes the boss down; returns everything that happened on the way.
async fn clear(client: &mut TestClient) -> Vec<Vec<u8>> {
    let mut seen = Vec::new();
    for _ in 0..200 {
        seen.extend(strike(client).await);
        let mut lines = all::<S_CHAT>(&seen).into_iter();
        if lines.any(|line| line.Message.contains("Dungeon cleared")) {
            return seen;
        }
    }
    panic!("the boss stands");
}

/// Out of the dungeon with the button, once the fight is over.
async fn leave(client: &mut TestClient) {
    send_empty(client, opcode::C_DUNGEON_WORK_LEAVE).await;
    assert_eq!(client.receive_next::<S_LOAD_TOPO>().await.Zone, EXIT);
    arrive(client).await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    client.frames_so_far().await;
}

fn result(frames: &[Vec<u8>]) -> Option<S_DUNGEON_WORK_RESULT> {
    all::<S_DUNGEON_WORK_RESULT>(frames).pop()
}

fn medals(world: &World, owner: i32) -> i32 {
    let held = world.db.lock().reputations(owner).unwrap();
    let held = held.into_iter().find(|(id, _)| *id == MEDALS);
    held.map_or(0, |(_, points)| points)
}

fn refused(frames: &[Vec<u8>], reason: &str) -> bool {
    all::<S_LOAD_TOPO>(frames).is_empty()
        && all::<S_CHAT>(frames)
            .iter()
            .any(|line| line.Message.contains(reason))
}

#[tokio::test]
async fn a_clear_pays_medals_by_the_grade_of_each_task_once_per_copy() {
    let world = world(false, 1).await;
    let mut alice = world.alice().await;
    let list = async |client: &mut TestClient| {
        send_empty(client, opcode::C_REQUEST_DUNGEON_WORK_LIST).await;
        client.receive_next::<S_DUNGEON_WORK_LIST>().await
    };
    let window = list(&mut alice).await;
    let ids: Vec<i32> = window.Dungeons.iter().map(|it| it.Dungeon).collect();
    assert_eq!(ids, [9031, 9032, 3016], "the others have no way in");
    let hideout = &window.Dungeons[0];
    assert_eq!((hideout.Entered, hideout.Entries), (0, 2));
    assert_eq!((hideout.Tasks.len(), window.Medals), (3, 0));

    let frames = enter(&mut alice, &[COMBO, TIME]).await;
    assert_eq!(shown(&frames), [TIME, COMBO]);
    let seen = clear(&mut alice).await;
    let combo = progress(&seen, COMBO).unwrap();
    let ended = result(&seen).expect("a result");
    // It fell within three minutes, and nobody ended the combo.
    let time = ended.Tasks.iter().find(|task| task.Task == TIME).unwrap();
    assert_eq!((time.Grade, time.Medals), (5, 110));
    assert!((1..180).contains(&time.Value), "{} seconds", time.Value);
    let best = ended.Tasks.iter().find(|task| task.Task == COMBO).unwrap();
    assert_eq!(best.Value, combo);
    let won = ended.Medals;
    assert_eq!(won, time.Medals + best.Medals);
    assert_eq!(medals(&world, 1), won);
    let told = all::<S_DUNGEON_WORK_UPDATE_MEDAL_COUNT>(&seen);
    assert_eq!(told.last().unwrap().Medals, won);

    // The copy is still there, and has nothing left to give.
    leave(&mut alice).await;
    let frames = ask(&mut alice, request(&[TIME], false)).await;
    assert!(refused(&frames, "Reset your dungeons"));

    // A new copy costs the second entry of the day, and there is no third.
    alice.send(C_RESET_ALL_DUNGEON {}).await;
    told_reset(&mut alice).await;
    assert_eq!(shown(&enter(&mut alice, &[TIME]).await), [TIME]);
    clear(&mut alice).await;
    assert_eq!(medals(&world, 1), won + 110);
    leave(&mut alice).await;
    alice.send(C_RESET_ALL_DUNGEON {}).await;
    told_reset(&mut alice).await;
    let frames = ask(&mut alice, request(&[TIME], false)).await;
    assert!(refused(&frames, "No entries left"));
    let window = list(&mut alice).await;
    assert_eq!(window.Dungeons[0].Entered, 2);
    assert_eq!(window.Medals, won + 110);
    drop(alice);
    world.end().await;
}

async fn told_reset(client: &mut TestClient) {
    told(client, "SMT_RESET_DUNGEON_GET_OUT").await;
}

#[tokio::test]
async fn hits_of_large_monsters_count_and_leaving_does_not_forget_them() {
    let world = world(true, 1).await;
    let mut alice = world.alice().await;
    enter(&mut alice, &[HITS]).await;
    let mut seen = Vec::new();
    while progress(&seen, HITS).is_none_or(|hits| hits < 3) {
        seen.extend(strike(&mut alice).await);
    }
    // Each blow that hurts counts once.
    let mut values: Vec<i32> = all::<S_DUNGEON_WORK_UPDATE>(&seen)
        .into_iter()
        .map(|update| update.Value)
        .collect();
    let hits = *values.last().unwrap();
    values.dedup();
    assert_eq!(values, (1..=hits).collect::<Vec<_>>());

    // Out and in again with another task: the first one goes on.
    leave(&mut alice).await;
    let frames = enter(&mut alice, &[TIME]).await;
    assert_eq!(shown(&frames), [HITS]);
    assert!(progress(&frames, HITS).unwrap() >= hits);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn nobody_picks_tasks_for_a_fight_that_has_begun() {
    let world = world(false, 2).await;
    let mut alice = world.alice().await;
    enter(&mut alice, &[HITS]).await;
    strike(&mut alice).await;
    leave(&mut alice).await;
    drop(alice);

    // The login has ended the task, and the copy knows that she has fought.
    let mut alice = world.alice().await;
    let frames = ask(&mut alice, request(&[HITS], false)).await;
    assert!(refused(&frames, "Reset your dungeons"));
    console(&mut alice, "/@teleport 9031 68482 125779 776").await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, HIDEOUT);
    arrive(&mut alice).await;
    assert!(shown(&alice.frames_so_far().await).is_empty());
    let seen = clear(&mut alice).await;
    assert!(result(&seen).is_none());
    assert_eq!(medals(&world, 1), 0);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn random_tasks_are_two_and_forged_requests_lead_nowhere() {
    let world = world(false, 1).await;
    let mut alice = world.alice().await;
    for forged in [&[][..], &[HITS, HITS], &[HITS, TIME, COMBO], &[7]] {
        let frames = ask(&mut alice, request(forged, false)).await;
        assert!(all::<S_LOAD_TOPO>(&frames).is_empty(), "{forged:?}");
    }
    alice.send(request(&[], true)).await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, HIDEOUT);
    arrive(&mut alice).await;
    assert_eq!(shown(&alice.frames_so_far().await).len(), 2);
    // Not from the inside of a dungeon.
    let frames = ask(&mut alice, request(&[HITS], false)).await;
    assert!(says(&frames, "SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION"));
    let ended = result(&clear(&mut alice).await).unwrap();
    for task in &ended.Tasks {
        let paid = [(1, 39), (2, 104), (3, 130), (4, 136), (5, 143)];
        assert!(paid.contains(&(task.Grade, task.Medals)), "{task:?}");
    }
    assert_eq!(medals(&world, 1), ended.Medals);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn an_ace_dungeon_wants_its_level() {
    let world = world(false, 1).await;
    world
        .sql
        .execute("UPDATE characters SET level=64 WHERE id=1", [])
        .unwrap();
    let mut alice = world.alice().await;
    let frames = ask(&mut alice, request(&[HITS], false)).await;
    assert!(says(&frames, "SMT_CANT_ENTER_TO_RESTRICTED_DUNGEON"));
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
    drop(alice);
    world.end().await;
}
