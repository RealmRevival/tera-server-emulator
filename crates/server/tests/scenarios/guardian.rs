// SPDX-License-Identifier: AGPL-3.0-only

//! Guardian Legion missions as a player meets them: points for right answers, the lock against
//! idle players, rewards, and the way there by the map.

use super::*;
use tera_database::Container;

const MISSION: (i32, i32) = (5, 2);
const MIDDLE: [f32; 3] = [16_280.0, 1_253.0, -4_410.0];
/// Where the dead of the mission get up.
const RESTING: [f32; 3] = [15_480.0, 1_253.0, -4_410.0];
const BOX: u32 = 98_582;
const LEGION: i32 = 611;
/// Asks for four claimed rewards, like the quests of the missions.
const CLAIMS: i32 = 50_540;
/// Asks for points, whatever mission they come from.
const EARNS: i32 = 98_332;
/// Asks for points of two missions elsewhere.
const ELSEWHERE: i32 = 983_302;
const DAY: i64 = 86_400;
/// 2026-12-22, 12:00 UTC.
const NOON: i64 = 1_797_940_800;

/// The marks of the training as the client has them: a right answer (623004) and one more of its
/// kind (623010), whose third takes the lock and its stacks away, and the stacks of wrong ones
/// (623008), whose eighth is the lock (623009).
const MARKS: &str = r#"[
    {"Id":623004,"DurationMs":10,"IsBuff":true,"Kind":47033,"Level":97,"KeptOnDeath":true},
    {"Id":623008,"DurationMs":120000,"IsBuff":true,"Kind":47036,"Level":98,"KeptOnDeath":true,
        "StackTriggers":[{"AbnormalityId":623009,"Threshold":8,"Method":1}]},
    {"Id":623009,"DurationMs":108000000,"IsBuff":true,"Kind":47033,"Level":98,"KeptOnDeath":true},
    {"Id":623010,"DurationMs":10000,"IsBuff":true,"Kind":47037,"Level":99,"KeptOnDeath":true,
        "StackTriggers":[{"AbnormalityId":623011,"Threshold":3,"Method":1}]},
    {"Id":623011,"DurationMs":10,"IsBuff":true,"Kind":47033,"Level":99,"KeptOnDeath":true,
        "Companions":[{"AbnormalityId":623012,"EndsWithOwner":false}]},
    {"Id":623012,"DurationMs":10,"IsBuff":true,"Kind":47036,"Level":99,"KeptOnDeath":true}]"#;

const QUESTS: &str = r#"[
    {"QuestId":50540,"IsMission":false,"Title":"Guardian Legion","Tasks":[
        {"Id":1,"NextId":2,"Kind":26,"Objectives":[{"RequiredCount":4}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":983302,"IsMission":false,"Title":"For the Legion","Tasks":[
        {"Id":1,"NextId":2,"Kind":27,"Objectives":[{"RequiredCount":900000}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":98332,"IsMission":false,"Title":"For the Legion","Tasks":[
        {"Id":1,"NextId":2,"Kind":27,"Objectives":[{"RequiredCount":900000}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]}]"#;

/// The floor answers with this: `true` for right.
fn answers(answers: &[(bool, usize)]) -> String {
    let every = answers
        .iter()
        .flat_map(|&(right, times)| std::iter::repeat_n(right, times));
    let steps: Vec<String> = every
        .map(|right| {
            let skill = if right { 1_102 } else { 1_101 };
            format!(
                r#"{{"action":{{"npcSkill":{{"npc":{{"huntingZoneId":623,"templateId":1005}},
                    "skill":{skill}}}}},"waitMs":1000}}"#
            )
        })
        .collect();
    steps.join(",")
}

/// A mission around [`MIDDLE`], with somebody of the map standing beside its area, that a GM has to start, for it has its first turn after a year. A
/// right answer gives 100,000 points, what one reward costs.
fn mission(steps: &str) -> String {
    let (x, y, z) = (MIDDLE[0], MIDDLE[1], MIDDLE[2]);
    let (west, east, south, north) = (x - 900.0, x + 900.0, y - 900.0, y + 900.0);
    let resting = RESTING[0];
    format!(
        r#"{{"fieldMissions":[{{"zoneId":5,"id":2,"area":70,"minLevel":65,"maxLevel":70,
            "members":15,"teleportMembers":10,"lastsS":330,"staysS":30,
            "schedule":{{"group":1,"place":0,"places":1,"everyS":990,"firstS":31536000}},
            "start":{{"x":{x:?},"y":{y:?},"z":{z:?}}},
            "revive":{{"x":{resting:?},"y":{y:?},"z":{z:?}}},
            "points":[{{"id":1,"abnormality":623004,"points":100000}}],
            "events":[{{"zoneId":5,"trigger":"initialize","tasks":[
                {{"action":{{"missionPoint":{{"id":1,"on":true}}}}}},
                {{"action":{{"spawn":71}},"waitMs":3000}},{steps}]}}],
            "territories":[
                {{"id":70,"fence":[[{west:?},{south:?}],[{east:?},{south:?}],[{east:?},{north:?}],
                    [{west:?},{north:?}]],"minZ":-9000.0,"maxZ":9000.0,"eventOnly":true}},
                {{"id":71,"npcs":[{{"npc":{{"huntingZoneId":623,"templateId":1005}},
                    "x":{x:?},"y":{y:?},"z":{z:?}}}],"eventOnly":true}}]}}]}}"#
    )
}

fn world(steps: &str) -> Setup {
    let mark = |id: u32| {
        format!(
            r#"{{"DelayMs":100,"AbnormalityId":{id},
            "Landing":{{"Rate":2.0,"Forced":true,"Time":[1.0,1.0,1.0,1.0]}}}}"#
        )
    };
    let skill = |id: u32, marks: &[u32]| {
        let marks: Vec<String> = marks.iter().map(|&id| mark(id)).collect();
        format!(
            r#"{{"SkillId":{id},"DurationMs":500,"HitDelayMs":100,"AttackRange":750.0,
            "TotalAtk":0.0,"MotionOnly":true,"Impacts":[{{"DelayMs":100,"Power":0.0,
            "Areas":[{{"Radius":750.0,"Angle":360.0,"MaxTargets":30,"Atk":0.0}}]}}],
            "TargetAbnormalities":[{}]}}"#,
            marks.join(",")
        )
    };
    let setup = Setup::new()
        .level(65)
        .file("abnormalities.json", MARKS)
        .file("quests.json", QUESTS)
        .file(
            "reputations.json",
            r#"[{"Id":611,"Group":3,"Grade":6,"MostPoints":20000}]"#,
        )
        .file(
            "npcs.tsv",
            "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
             623\t1005\t611410\t68\t1400000\t1\t1\tFloor\n\
             5\t7\t51\t60\t4000\t1\t1\tNeighbour\n",
        )
        .file(
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
             5\t5\t7\t17780\t1253\t-4410\n",
        )
        .file(
            "npc_skills.json",
            format!(
                r#"[{{"HuntingZoneId":623,"TemplateId":1005,"Skills":[{},{}]}}]"#,
                skill(1_101, &[623_008]),
                skill(1_102, &[623_004, 623_010])
            ),
        )
        .file("content.json", mission(steps));
    setup.sql(&format!(
        "INSERT INTO character_quests (character_id,quest_id,step,progress)
         VALUES (1,{CLAIMS},1,0),(1,{EARNS},1,0),(1,{ELSEWHERE},1,0)"
    ))
}

/// Enters the world as Alice (1) or Boris (2). At this level the login tells of the points, so
/// it has more to say than [`TestClient::connect`] expects.
async fn enter(world: &World, id: i32) -> (TestClient, Vec<Vec<u8>>) {
    let account = if id == 1 { "first" } else { "second" };
    let mut client = TestClient::select(world.address, account, id).await;
    arrive(&mut client).await;
    let mut frames = Vec::new();
    // The greeting comes last.
    loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).unwrap() == opcode::S_CHAT {
            break;
        }
        frames.push(packet);
    }
    frames.extend(client.frames_so_far().await);
    (client, frames)
}

async fn go(client: &mut TestClient, zone: i32, [x, y, z]: [f32; 3]) {
    console(client, &format!("/@teleport {zone} {x} {y} {z}")).await;
    client.receive_next::<S_LOAD_TOPO>().await;
    arrive(client).await;
    client.frames_so_far().await;
}

/// Starts the mission around the player and lets `seconds` of it pass.
async fn play(client: &mut TestClient, seconds: u64) -> Vec<Vec<u8>> {
    console(client, "/@startfieldevent 5 2").await;
    frames_within(client, Duration::from_secs(seconds)).await
}

fn told(frames: &[Vec<u8>]) -> Vec<S_FIELD_POINT_INFO> {
    all(frames)
}

/// Points toward the next reward, the claimed and the reached ones.
fn last(frames: &[Vec<u8>]) -> (i32, i32, i32) {
    let info = told(frames).pop().unwrap();
    (info.Points, info.Claimed + 1, info.Reached)
}

async fn claim(client: &mut TestClient) -> Vec<Vec<u8>> {
    ask(client, C_REQUEST_FIELD_POINT_REWARD {}).await
}

fn progress(world: &World, quest: i32) -> i32 {
    let found = world.sql.query_row(
        "SELECT IFNULL(SUM(progress),0) FROM quest_objective_progress WHERE quest_id=?1",
        [quest],
        |row| row.get(0),
    );
    found.unwrap()
}

#[tokio::test]
async fn eight_wrong_answers_lock_the_points_until_three_right_ones_in_a_row() {
    // Eight are wrong, three pay nothing and take the lock away, one pays.
    let steps = answers(&[(false, 8), (true, 3), (true, 1)]);
    let world = world(&steps).host(1).await;
    let (mut alice, _) = enter(&world, 1).await;
    go(&mut alice, 5, MIDDLE).await;
    let frames = play(&mut alice, 25).await;
    assert_eq!(all::<S_FIELD_EVENT_ON_ENTER>(&frames).len(), 1);
    let reached: Vec<i32> = told(&frames).iter().map(|info| info.Reached).collect();
    assert_eq!(reached, [1]);
    assert!(says(&frames, "SMT_FIELD_EVENT_REWARD_AVAILABLE"));
    assert_eq!(progress(&world, EARNS), 100_000);
    assert_eq!(progress(&world, ELSEWHERE), 0);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn the_lock_outlasts_a_new_login() {
    let steps = answers(&[(false, 8), (true, 2)]);
    let world = world(&steps).host(2).await;
    let (mut alice, _) = enter(&world, 1).await;
    go(&mut alice, 5, MIDDLE).await;
    play(&mut alice, 12).await;
    drop(alice);
    // Too late for the mission's last answers to count in a row with the new ones.
    let (mut alice, frames) = enter(&world, 1).await;
    let carried = all::<S_ABNORMALITY_BEGIN>(&frames);
    assert!(carried.iter().any(|it| it.Id == 623_009));
    frames_within(&mut alice, Duration::from_secs(20)).await;
    let frames = play(&mut alice, 20).await;
    assert!(told(&frames).is_empty(), "locked");
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn rewards_are_claimed_one_by_one_and_unclaimed_ones_stay_over_the_day() {
    let world = world(&answers(&[(true, 3)])).host(2).await;
    let clock = world.db.lock().clock();
    clock.stop(NOON);
    let (mut alice, _) = enter(&world, 1).await;
    go(&mut alice, 5, MIDDLE).await;
    let frames = play(&mut alice, 12).await;
    assert_eq!(last(&frames), (0, 0, 3));

    // Two claims in one breath are two rewards.
    alice.send(C_REQUEST_FIELD_POINT_REWARD {}).await;
    let frames = claim(&mut alice).await;
    assert_eq!(last(&frames), (0, 2, 3));
    assert_eq!(bag(&world.db, 1), [(BOX, 2)]);
    assert_eq!(world.db.lock().reputations(1).unwrap(), [(LEGION, 500)]);
    assert_eq!(progress(&world, CLAIMS), 2);
    drop(alice);

    // The next day takes the claimed ones off, also from somebody who was away.
    clock.stop(NOON + DAY);
    let (mut alice, frames) = enter(&world, 1).await;
    assert_eq!(last(&frames), (0, 0, 1));
    let frames = claim(&mut alice).await;
    assert_eq!(last(&frames), (0, 1, 1));
    // Nothing is left: the button only shows where the account stands.
    let frames = claim(&mut alice).await;
    assert_eq!(last(&frames), (0, 1, 1));
    assert_eq!(bag(&world.db, 1), [(BOX, 3)]);
    assert_eq!(progress(&world, CLAIMS), 3);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_full_bag_leaves_the_reward_for_later() {
    let world = world(&answers(&[(true, 1)])).host(1).await;
    {
        let mut store = world.db.lock();
        let mut filler = 500;
        while store.grant_loot(1, filler, 1, 0).unwrap().is_some() {
            filler += 1;
        }
    }
    let (mut alice, _) = enter(&world, 1).await;
    go(&mut alice, 5, MIDDLE).await;
    play(&mut alice, 10).await;
    let frames = claim(&mut alice).await;
    assert!(says(&frames, "SMT_INVEN_FULL"));
    assert!(told(&frames).is_empty());
    assert_eq!(progress(&world, CLAIMS), 0);
    assert!(world.db.lock().reputations(1).unwrap().is_empty());
    assert!(world.db.lock().list_parcels(1).unwrap().is_empty());

    world
        .sql
        .execute("DELETE FROM inventory_items WHERE item_id=500", [])
        .unwrap();
    assert_eq!(last(&claim(&mut alice).await), (0, 1, 1));
    let items = world.db.lock().items(1, Container::Inventory).unwrap();
    assert!(items.iter().any(|row| row.template == BOX));
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn who_dies_in_a_mission_gets_up_whole_at_its_place() {
    let world = world(&answers(&[(true, 1)])).host(1).await;
    let (mut alice, _) = enter(&world, 1).await;
    go(&mut alice, 5, MIDDLE).await;
    play(&mut alice, 5).await;
    console(&mut alice, "/@killme").await;
    frames_within(&mut alice, Duration::from_secs(5)).await;
    alice.send(C_REVIVE_NOW::default()).await;
    let stats = alice.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(stats.Hp, stats.MaxHp);
    let place = alice.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!((place.Zone, [place.X, place.Y, place.Z]), (5, RESTING));
    // It takes part again from there.
    arrive(&mut alice).await;
    let frames = frames_within(&mut alice, Duration::from_secs(2)).await;
    assert_eq!(all::<S_FIELD_EVENT_ON_ENTER>(&frames).len(), 1);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn the_map_leads_to_a_running_mission_but_not_out_of_a_dungeon() {
    let world = world(&answers(&[(true, 1)])).host(2).await;
    let (mut alice, _) = enter(&world, 1).await;
    let (mut boris, _) = enter(&world, 2).await;
    let there = C_TRY_TELEPORT_FIELD_EVENT {
        Map: MISSION.0,
        Mission: MISSION.1,
    };

    // Nothing runs: an empty list, and no way there.
    let frames = ask(&mut alice, C_REQUEST_ONGOING_FIELD_EVENT_LIST {}).await;
    let list = all::<S_ONGOING_FIELD_EVENT_LIST>(&frames).pop().unwrap();
    assert!(list.Missions.is_empty());
    let frames = ask(&mut alice, there.clone()).await;
    assert!(says(
        &frames,
        "SMT_FIELD_EVENT_TELEPORT_FAIL_NONEXISTENT_EVENT"
    ));

    go(&mut boris, 5, MIDDLE).await;
    play(&mut boris, 3).await;
    let frames = ask(&mut alice, C_REQUEST_ONGOING_FIELD_EVENT_LIST {}).await;
    let list = all::<S_ONGOING_FIELD_EVENT_LIST>(&frames).pop().unwrap();
    assert_eq!((list.Missions[0].Map, list.Missions[0].Mission), MISSION);

    go(&mut alice, 9017, [22_984.0, -130_320.0, 12_251.0]).await;
    // Her place in the mission is free after a moment.
    frames_within(&mut alice, Duration::from_secs(1)).await;
    let frames = ask(&mut alice, there.clone()).await;
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty(), "from a dungeon");

    go(&mut alice, 7001, [48_962.0, -10_284.0, -190.0]).await;
    alice.send(there.clone()).await;
    let place = alice.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!((place.Zone, [place.X, place.Y, place.Z]), (5, MIDDLE));
    arrive(&mut alice).await;
    let frames = frames_within(&mut alice, Duration::from_secs(2)).await;
    assert_eq!(all::<S_FIELD_EVENT_ON_ENTER>(&frames).len(), 1);
    let frames = ask(&mut alice, there).await;
    assert!(says(&frames, "SMT_FIELD_EVENT_TELEPORT_FAIL_ENTERED_EVENT"));

    // Nobody at the keyboard for too long: out of the mission. Outside of one it does nothing.
    alice.send(C_FIELD_EVENT_BAN {}).await;
    let frames = frames_within(&mut alice, Duration::from_secs(1)).await;
    assert!(says(&frames, "SMT_FIELD_EVENT_BAN_MESSAGE"));
    assert_eq!(all::<S_LOAD_TOPO>(&frames).len(), 1);
    arrive(&mut alice).await;
    alice.frames_so_far().await;
    let frames = ask(&mut alice, C_FIELD_EVENT_BAN {}).await;
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
    drop((alice, boris));
    world.end().await;
}

/// Five green eggs hang in a row in the air, and a red ghost behind them. The points count four
/// times, so that they are enough for the mail.
fn sky() -> Setup {
    let [x, y, z] = MIDDLE;
    let egg = |place: u8| {
        let (x, z) = (x + 150.0 * f32::from(place), z + 300.0);
        format!(
            r#"{{"npc":{{"huntingZoneId":630,"templateId":2000}},"x":{x:?},"y":{y:?},"z":{z:?},
                "interaction":100}}"#
        )
    };
    let eggs: Vec<String> = (1..=5).map(egg).collect();
    let (ghost, high) = (x + 900.0, z + 300.0);
    let content = format!(
        r#"{{"fieldMissions":[{{"zoneId":5,"id":2,"kind":1,"area":70,"minLevel":65,"maxLevel":70,
            "members":50,"teleportMembers":40,"lastsS":60,"staysS":30,"clearReward":70030201,
            "schedule":{{"group":1,"place":0,"places":1,"everyS":990,"firstS":31536000}},
            "start":{{"x":{x:?},"y":{y:?},"z":{z:?}}},
            "points":[{{"id":1,"interaction":4.0}}],
            "events":[
                {{"zoneId":5,"trigger":"initialize","tasks":[
                    {{"action":{{"missionPoint":{{"id":1,"on":true}}}}}},
                    {{"action":{{"spawn":71}}}}]}},
                {{"zoneId":5,"trigger":{{"npcGone":{{"npc":{{"huntingZoneId":630,"templateId":2104}},
                    "flag":""}}}},"tasks":[{{"action":{{"missionProgress":100000}}}}]}}],
            "territories":[
                {{"id":70,"fence":[[{:?},{:?}],[{:?},{:?}],[{:?},{:?}],[{:?},{:?}]],
                    "minZ":-9000.0,"maxZ":9000.0,"eventOnly":true}},
                {{"id":71,"eventOnly":true,"npcs":[{},
                    {{"npc":{{"huntingZoneId":630,"templateId":2104}},"x":{ghost:?},"y":{y:?},
                        "z":{high:?},"interaction":201,"flight":63}}]}}]}}]}}"#,
        x - 2_000.0,
        y - 2_000.0,
        x + 2_000.0,
        y - 2_000.0,
        x + 2_000.0,
        y + 2_000.0,
        x - 2_000.0,
        y + 2_000.0,
        eggs.join(",")
    );
    Setup::new()
        .level(65)
        .file("item_use.json", riding::books(1_000_000.0))
        .file(
            "abnormalities.json",
            format!(
                r#"[{{"Id":{},"DurationMs":2147483647,"IsBuff":true,"Kind":48010,"Infinite":true}},
                {{"Id":630400,"DurationMs":60000,"IsBuff":true,"Kind":999,"Level":1,
                    "StackTriggers":[{{"AbnormalityId":630410,"Threshold":5,"Method":0}}]}},
                {{"Id":630410,"DurationMs":60000,"IsBuff":true,"Kind":1001,"Level":1}},
                {{"Id":630515,"DurationMs":100,"IsBuff":true,"Kind":1001,"Level":99}}]"#,
                riding::SOARING
            ),
        )
        .file(
            "npc_interactions.json",
            r#"[{"Id":100,"Points":1250,"Distance":100.0,"IntervalMs":10000,"InMission":true,"Flight":"Moving"},
                {"Id":201,"Points":10000,"Distance":500.0,"IntervalMs":1000,"Needs":630410,"InMission":true,"Flight":"Flying"}]"#,
        )
        .file(
            "npc_flights.json",
            r#"[{"Id":63,"Repeats":true,"Moves":[{"Accel":[0.0,0.0,0.0],"Limit":[0.0,0.0,0.0],"Seconds":30.0}]}]"#,
        )
        .file(
            "npcs.tsv",
            "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
             630\t2000\t6310001\t59\t5\t2\t0\tEgg\n\
             630\t2104\t6300002\t59\t1000000000\t10\t0\tGhost\n\
             5\t7\t51\t60\t4000\t1\t1\tNeighbour\n",
        )
        .file(
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
             5\t5\t7\t18780\t1253\t-4410\n",
        )
        .file("content.json", content)
}

/// The NPCs of a kind that the client has been told of.
fn sights(frames: &[Vec<u8>], template: u32) -> Vec<S_SPAWN_NPC> {
    let mut there = all::<S_SPAWN_NPC>(frames);
    there.retain(|npc| npc.TemplateId == template);
    there.sort_by(|a, b| a.X.total_cmp(&b.X));
    there
}

async fn pass(client: &mut TestClient, npc: &S_SPAWN_NPC, [x, y, z]: [f32; 3]) -> Vec<Vec<u8>> {
    let request = C_TRY_NPC_INTERACTION {
        Npc: npc.GameId,
        X: x,
        Y: y,
        Z: z,
    };
    ask(client, request).await
}

#[tokio::test]
async fn riders_collect_eggs_in_the_air_and_shoot_a_ghost_with_their_colour() {
    let world = sky().host(2).await;
    let book = (riding::WINGS_BOOK, 1);
    world.db.lock().exchange(1, &[book], 0).unwrap().unwrap();
    let (mut alice, _) = enter(&world, 1).await;
    let (mut boris, _) = enter(&world, 2).await;
    riding::read(&mut alice, riding::WINGS_BOOK).await;
    go(&mut alice, 5, MIDDLE).await;
    go(&mut boris, 5, MIDDLE).await;
    let frames = play(&mut alice, 3).await;
    assert_eq!(all::<S_FIELD_EVENT_ON_ENTER>(&frames)[0].Kind, 1);
    let (eggs, ghosts) = (sights(&frames, 2_000), sights(&frames, 2_104));
    assert_eq!((eggs.len(), ghosts.len()), (5, 1));
    assert!(eggs.iter().all(|egg| egg.FlightInteractionType == 100));
    let flights = all::<S_SET_FLY_MOVE_INFO>(&frames);
    assert_eq!((flights.len(), flights[0].Npc), (1, ghosts[0].GameId));
    assert_eq!((flights[0].Flight, flights[0].Starts.len()), (63, 1));
    let asked = C_REQUEST_FLY_MOVE_INFO {
        Npc: ghosts[0].GameId,
    };
    let now = all::<S_CURR_FLY_MOVE_INFO>(&ask(&mut alice, asked).await);
    assert_eq!((now[0].Npc, now[0].X), (ghosts[0].GameId, ghosts[0].X));
    boris.frames_so_far().await;

    // Without wings nobody takes anything.
    let result = |frames: &[Vec<u8>]| {
        let results = all::<S_INTERACTION_RESULT>(frames);
        (results[0].Taken, results[0].Result)
    };
    assert_eq!(
        result(&pass(&mut boris, &eggs[0], MIDDLE).await),
        (false, 3)
    );

    riding::ride(&mut alice, riding::WINGS).await;
    riding::until(&mut alice, opcode::S_MOUNT_VEHICLE).await;
    let [x, y, z] = MIDDLE;
    let mut at = [x, y, z + 300.0];
    riding::fly_to(&mut alice, MIDDLE, at).await;
    alice.frames_so_far().await;
    assert_eq!(result(&pass(&mut alice, &ghosts[0], at).await), (false, 5));
    for (count, egg) in (1..).zip(&eggs) {
        let to = [egg.X, egg.Y, egg.Z];
        riding::fly_to(&mut alice, at, to).await;
        at = to;
        let mut frames = pass(&mut alice, egg, at).await;
        assert_eq!(result(&frames), (true, 0));
        let row = &all::<S_NPC_INTERACTION_COMBO_INFO>(&frames)[0];
        let extra = 125 * (i64::from(count) - 1);
        assert_eq!((row.Count, row.Points, row.Extra), (count, 1_250, extra));
        assert_eq!(all::<S_PLAYER_CHANGE_FLIGHT_ENERGY>(&frames).len(), 1);
        // The same egg is gone for her until it is back.
        frames.extend(pass(&mut alice, egg, at).await);
        assert_eq!(all::<S_INTERACTION_RESULT>(&frames)[1].Result, 6);
    }
    let to = [at[0] + 50.0, at[1], at[2]];
    riding::fly_to(&mut alice, at, to).await;
    let frames = alice.frames_so_far().await;
    let gone = all::<S_DESPAWN_NPC>(&frames);
    assert!(gone.iter().any(|npc| npc.GameId == eggs[4].GameId));

    let frames = pass(&mut alice, &ghosts[0], to).await;
    assert_eq!(result(&frames), (true, 0));
    let begun = all::<S_ABNORMALITY_BEGIN>(&frames);
    assert!(begun.iter().any(|it| it.Id == 630_515));
    let ended = all::<S_ABNORMALITY_END>(&frames);
    assert!(ended.iter().any(|it| it.Id == 630_410));
    let frames = frames_within(&mut alice, Duration::from_secs(3)).await;
    // Five eggs with 1,250 for the row, and the ghost.
    assert_eq!(last(&frames).0, 4 * (5 * 1_250 + 1_250 + 10_000));
    assert!(says(&frames, "SMT_FIELD_EVENT_COMPLETE"));

    // Whoever only watched sees the eggs all the time, but the ghost is gone for everybody.
    let frames = boris.frames_so_far().await;
    let gone = all::<S_DESPAWN_NPC>(&frames);
    assert!(gone.iter().any(|npc| npc.GameId == ghosts[0].GameId));
    assert!(
        gone.iter()
            .all(|npc| eggs.iter().all(|egg| egg.GameId != npc.GameId))
    );

    // At the end she finds something in her mail, and he does not.
    let frames = frames_within(&mut alice, Duration::from_secs(60)).await;
    assert!(says(&frames, "SMT_FIELD_EVENT_CLEAR_REWARD_SENT"));
    let mails = |id| world.db.lock().list_parcels(id).unwrap().len();
    assert_eq!((mails(1), mails(2)), (1, 0));
    drop((alice, boris));
    world.end().await;
}
