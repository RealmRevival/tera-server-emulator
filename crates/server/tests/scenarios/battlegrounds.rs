// SPDX-License-Identifier: AGPL-3.0-only
//! Battlegrounds from the window to the reward: Champions' Skyring in small teams.
use super::{
    kit::{Setup, World, action, all, bag, frames_within, heard, message_id, text},
    *,
};

const TEAMS: i32 = 37;
pub(super) const ALONE: i32 = 38;
const SITES: i32 = 30;
const RING: i32 = 115;
const BOX: u32 = 9_368;
const CREDITS: i32 = 901;
/// Hurts, and kills.
const JAB: u32 = 10_100;
const FINISHER: u32 = 10_200;
const DESERTER: u32 = 999_998;
const FOOD: u32 = 70_001;
/// Where everybody begins in the world.
const OUTSIDE: (i32, [f32; 3]) = (5, [16_260.0, 1_253.0, -4_410.0]);

fn base(team: i32) -> [f32; 3] {
    tera_assets::battleground(ALONE).unwrap().bases[team as usize - 1].xyz
}

/// Alice and Boris, Warriors of level 70.
pub(super) fn setup() -> Setup {
    let skill = |id: u32, multiplier: f32| {
        format!(
            r#"{{"TemplateId":10101,"SkillId":{id},"AttackRange":300.0,"AttackAngle":360.0,
                "DamageMultiplier":{multiplier:.1},"StageDurationsMs":[100]}}"#
        )
    };
    Setup::new()
        .file(
            "player_skills.json",
            format!("[{},{}]", skill(JAB, 0.1), skill(FINISHER, 100_000.0)),
        )
        .file(
            "reputations.json",
            format!(
                r#"[{{"Id":{CREDITS},"Group":5,"Grade":5,"MostPoints":2000000,"Goods":{{}}}}]"#
            ),
        )
        .file(
            "abnormalities.json",
            format!(
                r#"[{{"Id":{DESERTER},"DurationMs":900000,"IsBuff":false,"Kind":22438,"Level":98,
                     "Priority":1,"KeptOnDeath":true}},
                    {{"Id":{FOOD},"DurationMs":900000,"IsBuff":true,"Kind":5}},
                    {{"Id":2112,"DurationMs":180000,"IsBuff":true,"Kind":9624}},
                    {{"Id":999009731,"DurationMs":15000,"IsBuff":true,"Kind":3226}},
                    {{"Id":999009732,"DurationMs":15000,"IsBuff":true,"Kind":47}}]"#
            ),
        )
        .level(70)
}

fn wish(field: i32, members: &[u32]) -> C_MATCH_ADD {
    C_MATCH_ADD {
        Contents: vec![MatchRequest {
            Id: field,
            Type: 1,
            ..Default::default()
        }],
        Members: members
            .iter()
            .map(|&player| MatchRequestMember {
                PlayerId: player,
                Role: 1,
            })
            .collect(),
        ..Default::default()
    }
}

async fn stand(client: &mut TestClient, [x, y, z]: [f32; 3]) {
    client
        .send(C_PLAYER_LOCATION {
            X: x,
            Y: y,
            Z: z,
            DestX: x,
            DestY: y,
            DestZ: z,
            ..Default::default()
        })
        .await;
}

async fn swing(client: &mut TestClient, skill: u32, [x, y, z]: [f32; 3]) {
    client
        .send(C_START_SKILL {
            SkillId: action(skill),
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

/// The map the client is sent to, once it has loaded it.
pub(super) async fn travels(client: &mut TestClient) -> (i32, [f32; 3]) {
    let map = client.receive_next::<S_LOAD_TOPO>().await;
    kit::arrive(client).await;
    (map.Zone, [map.X, map.Y, map.Z])
}

/// "Enter now"; returns the team.
pub(super) async fn enter(client: &mut TestClient, field: i32) -> i32 {
    assert_eq!(
        client
            .receive_next::<S_BATTLE_FIELD_ENTRANCE_INFO>()
            .await
            .Id,
        field
    );
    client.send(C_ENTER_BATTLE_FIELD {}).await;
    let (zone, xyz) = travels(client).await;
    let begun = client.receive_next::<S_INIT_ROUND_PVP_BATTLE_FIELD>().await;
    assert_eq!((zone, begun.Id, begun.RoundSeconds), (RING, field, 360));
    assert_eq!(xyz, base(begun.Team));
    begun.Team
}

/// "Enter now" once the other one has ended their duel.
async fn enter_after(client: &mut TestClient, other: &mut TestClient) -> i32 {
    client.receive_next::<S_BATTLE_FIELD_ENTRANCE_INFO>().await;
    other.send(C_DUEL_CANCEL {}).await;
    client.receive_next::<S_DUEL_END>().await;
    client.send(C_ENTER_BATTLE_FIELD {}).await;
    assert_eq!(travels(client).await.0, RING);
    let begun = client.receive_next::<S_INIT_ROUND_PVP_BATTLE_FIELD>().await;
    begun.Team
}

async fn state(client: &mut TestClient, wanted: i32) {
    while client.receive_next::<S_BATTLE_FIELD_STATE>().await.State != wanted {}
}

/// Alice and Boris wait until nobody else has come for long enough.
pub(super) async fn wait_together(alice: &mut TestClient, boris: &mut TestClient) {
    alice.send(wish(ALONE, &[1])).await;
    alice.receive_next::<S_ADD_INTER_PARTY_MATCH_POOL>().await;
    boris.send(wish(ALONE, &[2])).await;
    tokio::time::sleep(Duration::from_secs(62)).await;
}

/// Alice and Boris in a match one against one, the first round about to begin.
async fn pair_up(alice: &mut TestClient, boris: &mut TestClient) {
    wait_together(alice, boris).await;
    assert_eq!(enter(alice, ALONE).await, 1);
    assert_eq!(enter(boris, ALONE).await, 2);
}

/// `winner` walks over to `loser` and kills it.
async fn kill(winner: &mut TestClient, loser: &mut TestClient, at: [f32; 3]) {
    stand(winner, at).await;
    swing(winner, FINISHER, at).await;
    loop {
        let life = loser.receive_next::<S_CREATURE_LIFE>().await;
        if !life.Alive {
            break;
        }
    }
    let death = loser.receive_next::<S_USER_DEATH>().await;
    assert!(!death.Killer.is_empty() && death.Killer != death.Name);
}

fn credits(world: &World, owner: i32) -> i32 {
    let known = world.db.lock().reputations(owner).unwrap();
    known.iter().find(|it| it.0 == CREDITS).map_or(0, |it| it.1)
}

#[tokio::test]
async fn two_lone_players_fight_a_match_from_the_window_to_the_reward() {
    let world = setup().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    alice
        .send(C_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST {})
        .await;
    let list = alice
        .receive_next::<S_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST>()
        .await;
    let shown = list.Battlegrounds.iter();
    let shown: Vec<_> = shown.map(|it| (it.Id, it.Type, it.Status)).collect();
    assert_eq!(shown, [(SITES, 6, -1), (TEAMS, 3, -1), (ALONE, 3, -1)]);

    alice.send(wish(ALONE, &[1])).await;
    let pool = alice.receive_next::<S_ADD_INTER_PARTY_MATCH_POOL>().await;
    assert_eq!((pool.Contents[0].Id, pool.Contents[0].Type), (ALONE, 1));
    boris.send(wish(ALONE, &[2])).await;
    // Nobody else comes, so two are enough after a minute.
    tokio::time::sleep(Duration::from_secs(57)).await;
    let early = alice.frames_so_far().await;
    assert!(all::<S_DEL_INTER_PARTY_MATCH_POOL>(&early).is_empty());
    tokio::time::sleep(Duration::from_secs(5)).await;
    alice.receive_next::<S_DEL_INTER_PARTY_MATCH_POOL>().await;
    assert_eq!(enter(&mut alice, ALONE).await, 1);
    assert_eq!(enter(&mut boris, ALONE).await, 2);
    let rival = boris.receive_next::<S_SPAWN_USER>().await;
    assert_eq!((rival.Name.as_str(), rival.Relation), ("Alice", 8));

    // Behind the doors nobody is hurt.
    let doors = |frames: &[Vec<u8>]| -> Vec<bool> {
        let doors = all::<S_SPAWN_DOOR>(frames);
        doors.iter().map(|door| door.Open).collect()
    };
    let before = frames_within(&mut alice, Duration::from_secs(3)).await;
    assert!(!doors(&before).is_empty() && !doors(&before).contains(&true));
    stand(&mut alice, base(2)).await;
    swing(&mut alice, FINISHER, base(2)).await;
    let closed = tokio::time::Instant::now();
    state(&mut boris, 1).await;
    assert!(closed.elapsed() >= Duration::from_secs(35));
    boris.receive_next::<S_ROUND_START>().await;

    kill(&mut alice, &mut boris, base(2)).await;
    // No window and no time, but the client may watch the others.
    let prompt = boris.receive_next::<S_SHOW_DEAD_UI>().await;
    assert_eq!((prompt.ProceedType, prompt.MinutesRemaining), (1, 0));
    let event = boris.receive_next::<S_BATTLE_FIELD_USER_KILL_EVENT>().await;
    assert_eq!((&*event.KillerName, &*event.VictimName), ("Alice", "Boris"));
    assert_eq!((event.KillerTeam, event.VictimTeam), (1, 2));
    let result = boris.receive_next::<S_ROUND_RESULT>().await;
    assert_eq!((result.Winner, result.Round), (1, 1));
    // The dead do not get up on their own.
    boris.send(C_REVIVE_NOW::default()).await;
    assert_eq!(travels(&mut boris).await, (RING, base(2)));
    assert_eq!(travels(&mut alice).await, (RING, base(1)));
    state(&mut alice, 1).await;
    assert_eq!(
        boris.receive_next::<S_ROUND_START>().await,
        S_ROUND_START {}
    );

    kill(&mut alice, &mut boris, base(2)).await;
    for (client, points, rating) in [(&mut alice, 13_500, 37), (&mut boris, 4_500, -33)] {
        let result = client.receive_next::<S_BATTLE_FIELD_RESULT>().await;
        assert_eq!(result.Winners[0].Team, 1);
        assert_eq!(result.Rewards[0].Result, points);
        assert_eq!(result.RatingChange, rating);
    }
    alice
        .send(C_BATTLE_FIELD_BOARD_REQUEST { Open: true })
        .await;
    let board = alice.receive_next::<S_ROUND_PVP_BATTLE_FIELD_BOARD>().await;
    let row = &board.Players[0];
    assert_eq!((row.Kills, row.Deaths, row.Points), (2, 0, 10));
    assert_eq!(row.Rating, 1_000, "as it was before the match");
    assert_eq!(
        (board.Players[1].Deaths, board.Winner, board.Over),
        (2, 1, true)
    );
    assert_eq!((credits(&world, 1), credits(&world, 2)), (13_500, 4_500));
    assert_eq!(bag(&world.db, 1), [(BOX, 4)]);
    assert_eq!(bag(&world.db, 2), [(BOX, 2)]);

    // One leaves by the button, the other is sent out after two minutes.
    alice.send(C_BATTLE_FIELD_REWARD {}).await;
    assert_eq!(travels(&mut alice).await, OUTSIDE);
    assert_eq!(travels(&mut boris).await, OUTSIDE);
    assert!(credits(&world, 1) == 13_500);
    for (client, rating) in [(&mut alice, 1_037), (&mut boris, 967)] {
        client
            .send(C_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST {})
            .await;
        let list = client
            .receive_next::<S_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST>()
            .await;
        let shown = list.Ratings.iter().map(|it| (it.Id, it.Rating));
        assert_eq!(shown.collect::<Vec<_>>(), [(ALONE, rating)]);
    }
    // Both have to rest for a while.
    alice.send(wish(ALONE, &[1])).await;
    let told = heard(&mut alice).await;
    assert!(told.starts_with(&message_id("SMT_CANT_ENTER_BATTLEFIELD_COOLTIME")));
    drop((alice, boris));
    world.end().await;
}

/// "Enter now" for Shore Hold; returns the team.
async fn enter_sites(client: &mut TestClient) -> i32 {
    let ready = client.receive_next::<S_BATTLE_FIELD_ENTRANCE_INFO>().await;
    assert_eq!(ready.Id, SITES);
    client.send(C_ENTER_BATTLE_FIELD {}).await;
    let (zone, _) = travels(client).await;
    let begun = client
        .receive_next::<S_INIT_BASE_POINT_BATTLE_FIELD>()
        .await;
    assert_eq!((zone, begun.Id, begun.EnemyLeader.len()), (1_200, SITES, 1));
    begun.Team
}

#[tokio::test]
async fn two_players_fight_for_the_sites_of_shore_hold() {
    let world = setup()
        .file(
            "gameplay.json",
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":1200,"TemplateId":6011},"Name":"Seer","Level":70,
                "MaxHp":50,"Exp":0,"Spawns":[]},{"Npc":{"HuntingZoneId":1200,"TemplateId":6021},
                "Name":"Pirate","Level":70,"MaxHp":50,"Exp":0,"Spawns":[]}]}"#,
        )
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    alice.send(wish(SITES, &[1])).await;
    alice.receive_next::<S_ADD_INTER_PARTY_MATCH_POOL>().await;
    boris.send(wish(SITES, &[2])).await;
    tokio::time::sleep(Duration::from_secs(62)).await;
    assert_eq!(enter_sites(&mut alice).await, 1);
    let info = alice
        .receive_next::<S_BASE_POINT_BATTLE_FIELD_NODEPOINT_INFO>()
        .await;
    let shown = info
        .Sites
        .iter()
        .map(|site| (site.Id, site.NameId, site.State));
    assert_eq!(
        shown.collect::<Vec<_>>(),
        [(1, 10_053, 0), (2, 10_054, 0), (3, 10_055, 0)]
    );
    assert_eq!(enter_sites(&mut boris).await, 2);
    state(&mut alice, 1).await;
    state(&mut boris, 1).await;

    let field = tera_assets::battleground(SITES).unwrap();
    let pyre = field.sites.as_ref().unwrap().sites[0].xyz;
    stand(&mut alice, pyre).await;
    assert_eq!(
        alice
            .receive_next::<S_BATTLE_FIELD_USER_OCCUPIABLE_ENTER>()
            .await
            .Id,
        1
    );
    let gauge = &boris
        .receive_next::<S_BATTLE_FIELD_NODEPOINT_GAUGE_INFO>()
        .await
        .Sites[0];
    assert_eq!((gauge.Id, gauge.First, gauge.Second), (1, 1, 0));
    assert_eq!((gauge.Gauge, gauge.Change), (-8, -8));
    for client in [&mut alice, &mut boris] {
        let taken = client.receive_next::<S_BATTLE_FIELD_END_OCCUPATION>().await;
        assert_eq!((taken.Id, taken.NameId, taken.First), (1, 10_053, true));
        assert_eq!((taken.State, taken.Kind), (1, 2));
    }

    // The enemy dies there and gets up at its base three seconds later, on its own.
    stand(&mut boris, pyre).await;
    boris
        .receive_next::<S_BATTLE_FIELD_USER_OCCUPIABLE_ENTER>()
        .await;
    kill(&mut alice, &mut boris, pyre).await;
    let died = tokio::time::Instant::now();
    let window = boris.receive_next::<S_SHOW_DEAD_UI>().await;
    assert_eq!((window.ProceedType, window.MinutesRemaining), (1, 3));
    boris.send(C_REVIVE_NOW::default()).await;
    assert_eq!(travels(&mut boris).await, (1_200, field.bases[1].xyz));
    assert!((2..6).contains(&died.elapsed().as_secs()));

    // Whoever has just got up is protected.
    for effect in [999_009_731, 999_009_732] {
        assert_eq!(boris.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, effect);
    }

    // The pirate comes, and Alice kills it for its points.
    let pirate = tera_assets::battleground_monsters(SITES).nth(1).unwrap();
    let mut coming = Vec::new();
    while !all::<S_QUEST_BALLOON>(&coming)
        .iter()
        .any(|it| it.Message == "@monsterBehavior:110008")
    {
        coming.extend(frames_within(&mut alice, Duration::from_secs(10)).await);
        stand(
            &mut boris,
            field.bases[1].xyz.map(|at| at + coming.len() as f32 % 7.0),
        )
        .await;
        frames_within(&mut boris, Duration::from_millis(100)).await;
    }
    stand(&mut alice, pirate.xyz).await;
    coming.extend(frames_within(&mut alice, Duration::from_secs(1)).await);
    let mut seen = all::<S_SPAWN_NPC>(&coming).into_iter();
    let seen = seen
        .find(|npc| npc.TemplateId == pirate.template_id)
        .unwrap();
    let before = alice.receive_next::<S_BATTLE_FIELD_SCORE>().await.First;
    swing(&mut alice, FINISHER, [seen.X, seen.Y, seen.Z]).await;
    let after = frames_within(&mut alice, Duration::from_secs(4)).await;
    let names = [("UserName", "Alice"), ("NpcName", "Pirate")];
    let told = tera_protocol::sysmsg::format("SMT_BATTLEFIELD_OUR_KILL_MONSTER", &names);
    let mut heard = all::<S_SYSTEM_MESSAGE>(&after).into_iter();
    assert!(heard.any(|said| said.Message == told));
    let gained = all::<S_BATTLE_FIELD_SCORE>(&after).last().unwrap().First - before;
    assert!((400..=430).contains(&gained), "{gained}");
    let effects = all::<S_ABNORMALITY_BEGIN>(&after);
    assert!(effects.iter().any(|effect| effect.Id == pirate.effect));
    stand(&mut alice, pyre).await;

    // Alice holds on. Boris keeps moving, or it would have deserted.
    let [x, y, z] = field.bases[1].xyz;
    let mut frames = Vec::new();
    for step in 0..20 {
        stand(&mut boris, [x + 50.0 * (step % 2) as f32, y, z]).await;
        frames.extend(frames_within(&mut alice, Duration::from_secs(50)).await);
        frames_within(&mut boris, Duration::from_millis(100)).await;
        if !all::<S_BATTLE_FIELD_RESULT>(&frames).is_empty() {
            break;
        }
    }
    let scores = all::<S_BATTLE_FIELD_SCORE>(&frames);
    let last = scores.last().unwrap();
    assert_eq!((last.First, last.Second, last.Target), (5_000, 0, 5_000));
    assert_eq!(all::<S_FIN_BASE_POINT_BATTLE_FIELD>(&frames).len(), 1);
    let result = &all::<S_BATTLE_FIELD_RESULT>(&frames)[0];
    assert_eq!(
        (result.Winners[0].Team, result.Rewards[0].Result),
        (1, 135_000)
    );
    let milestone = |points: &str| {
        let params = [("TensionPoint", points)];
        tera_protocol::sysmsg::format("SMT_BF_REACH_TENSION_POINT_OUR_TEAM", &params)
    };
    let said: Vec<_> = all::<S_SYSTEM_MESSAGE>(&frames);
    for points in ["2500", "4000"] {
        let told = said.iter().filter(|it| it.Message == milestone(points));
        assert_eq!(told.count(), 1, "{points}");
    }
    let board = all::<S_STRONGHOLD_OCCUPATION_BATTLE_FIELD_BOARD>(&frames);
    let board = board.last().unwrap();
    let row = &board.Players[0];
    assert_eq!(
        (row.Kills, row.Captures, row.Points, row.Rating),
        (1, 1, 350, 1_000)
    );
    assert_eq!(
        (board.Players[1].Deaths, board.Winner, board.Over),
        (1, 1, true)
    );
    assert_eq!((credits(&world, 1), credits(&world, 2)), (135_000, 45_000));
    assert_eq!(bag(&world.db, 1), [(9_367, 4)]);
    alice.send(C_BATTLE_FIELD_REWARD {}).await;
    assert_eq!(travels(&mut alice).await, OUTSIDE);
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn who_gives_up_is_a_deserter_and_gets_nothing() {
    let world = setup().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    pair_up(&mut alice, &mut boris).await;
    state(&mut boris, 1).await;
    alice.send(C_BATTLE_FIELD_REWARD {}).await;
    alice.receive_next::<S_ROUND_START>().await;
    alice.send(C_BATTLE_FIELD_REWARD {}).await;
    let refused = text("SMT_BF_CANT_EXIT_BATTLEFIELD_IN_PLAY");
    while heard(&mut alice).await != refused {}

    boris.send(C_LEAVE_PARTY {}).await;
    assert_eq!(travels(&mut boris).await, OUTSIDE);
    let label = boris.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!(label.Id, DESERTER);
    let result = alice.receive_next::<S_BATTLE_FIELD_RESULT>().await;
    assert_eq!(result.Winners[0].Team, 1);
    assert_eq!((credits(&world, 1), credits(&world, 2)), (13_500, 0));
    let rating = |owner| world.db.lock().battleground_ratings(owner).unwrap();
    assert_eq!(
        (rating(1), rating(2)),
        (vec![(ALONE, 1_037)], vec![(ALONE, 967)])
    );
    boris.send(wish(ALONE, &[2])).await;
    let deserter = text("SMT_BATTLE_FIELD_DESERTER_WARNING");
    while heard(&mut boris).await != deserter {}
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn a_match_that_never_begins_pays_nobody() {
    let world = setup().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    wait_together(&mut alice, &mut boris).await;
    enter(&mut alice, ALONE).await;
    let entered = tokio::time::Instant::now();
    let warning = text("SMT_BF_ENEMY_NOTENTER_BFEND");
    while heard(&mut alice).await != warning {}
    assert!((58..63).contains(&entered.elapsed().as_secs()));
    let result = alice.receive_next::<S_BATTLE_FIELD_RESULT>().await;
    assert_eq!(result.Rewards[0].Result, 0);
    assert_eq!(credits(&world, 1), 0);
    // The match is gone for the one who has not come, without any blame.
    boris.receive_next::<S_BATTLE_FIELD_ENTRANCE_INFO>().await;
    boris.send(C_ENTER_BATTLE_FIELD {}).await;
    let finished = text("SMT_BATTLE_FIELD_ALREADY_FINISHED");
    while heard(&mut boris).await != finished {}
    boris.send(wish(ALONE, &[2])).await;
    boris.receive_next::<S_ADD_INTER_PARTY_MATCH_POOL>().await;
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn a_lost_connection_finds_back_into_the_match() {
    let world = setup().host(3).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    pair_up(&mut alice, &mut boris).await;
    frames_within(&mut alice, Duration::from_secs(3)).await;
    drop(boris);
    // The match goes on without it, and its round is lost.
    alice.receive_next::<S_ROUND_START>().await;
    let result = alice.receive_next::<S_ROUND_RESULT>().await;
    assert_eq!((result.Winner, result.Round), (1, 1));
    let mut boris = world.boris().await;
    let begun = boris.receive_next::<S_INIT_ROUND_PVP_BATTLE_FIELD>().await;
    assert_eq!((begun.Team, begun.Rounds.len()), (2, 1));
    assert_eq!(travels(&mut alice).await, (RING, base(1)));
    assert_eq!(travels(&mut boris).await, (RING, base(2)));
    boris.receive_next::<S_ROUND_START>().await;
    alice.receive_next::<S_ROUND_START>().await;
    kill(&mut boris, &mut alice, base(1)).await;
    let result = alice.receive_next::<S_ROUND_RESULT>().await;
    assert_eq!((result.Winner, result.Round), (2, 2));
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn parties_fight_as_teams_and_only_hurt_each_other() {
    let more = setup()
        .character("third", "Clara", 0)
        .character("fourth", "Doran", 0)
        .level(70);
    let world = more.host(4).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let mut clara = TestClient::connect(world.address, "third", 3).await;
    let mut doran = TestClient::connect(world.address, "fourth", 4).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    form_party_of(&mut clara, "Clara", &mut doran, "Doran").await;

    // A party cannot go where everybody comes alone, and only its leader asks.
    alice.send(wish(ALONE, &[1, 2])).await;
    let full = text("SMT_BATTLE_FIELD_TOO_MANY_USER_IN_TEAM");
    while heard(&mut alice).await != full {}
    boris.send(wish(TEAMS, &[1, 2])).await;
    let member = text("SMT_CANT_DUNGEONMATCHING_PARTY_MEMBER");
    while heard(&mut boris).await != member {}
    alice.send(wish(TEAMS, &[1, 2])).await;
    boris.receive_next::<S_ADD_INTER_PARTY_MATCH_POOL>().await;
    clara.send(wish(TEAMS, &[3, 4])).await;
    tokio::time::sleep(Duration::from_secs(62)).await;
    assert_eq!(enter(&mut alice, TEAMS).await, 1);
    assert_eq!(enter(&mut boris, TEAMS).await, 1);
    assert_eq!(enter(&mut clara, TEAMS).await, 2);
    assert_eq!(enter(&mut doran, TEAMS).await, 2);
    // Friends see each other as before.
    let spawned = all::<S_SPAWN_USER>(&boris.frames_so_far().await);
    let relation = |name: &str| {
        spawned
            .iter()
            .find(|it| it.Name == name)
            .map(|it| it.Relation)
    };
    assert_eq!((relation("Alice"), relation("Clara")), (Some(1), Some(8)));

    state(&mut boris, 1).await;
    stand(&mut boris, base(2)).await;
    stand(&mut alice, base(2)).await;
    // One blow meets the whole other team, and nobody of the own one.
    swing(&mut alice, FINISHER, base(2)).await;
    let first = doran.receive_next::<S_BATTLE_FIELD_USER_KILL_EVENT>().await;
    let second = doran.receive_next::<S_BATTLE_FIELD_USER_KILL_EVENT>().await;
    let mut victims = [first.VictimName, second.VictimName];
    victims.sort_unstable();
    assert_eq!(victims, ["Clara", "Doran"]);
    let row = doran
        .receive_next::<S_BATTLE_FIELD_USER_KILL_MESSAGE>()
        .await;
    assert_eq!((row.Name.as_str(), row.Kind, row.Team), ("Alice", 0, 1));
    let result = doran.receive_next::<S_ROUND_RESULT>().await;
    assert_eq!((result.Winner, result.Round), (1, 1));
    let board = doran.receive_next::<S_ROUND_PVP_BATTLE_FIELD_BOARD>().await;
    let alive: Vec<_> = board.Players.iter().map(|player| player.Alive).collect();
    assert_eq!(alive, [true, true, false, false]);
    drop((alice, boris, clara, doran));
    world.end().await;
}

#[tokio::test]
async fn whoever_is_busy_when_the_match_opens_is_asked_again() {
    let world = setup().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    alice.send(wish(ALONE, &[1])).await;
    alice.receive_next::<S_ADD_INTER_PARTY_MATCH_POOL>().await;
    boris.send(wish(ALONE, &[2])).await;
    tokio::time::sleep(Duration::from_secs(50)).await;
    duels::begin(&mut alice, &mut boris).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    alice.receive_next::<S_BATTLE_FIELD_ENTRANCE_INFO>().await;
    alice.send(C_ENTER_BATTLE_FIELD {}).await;
    let busy = text("SMT_CANT_BATTLEFIELDMATCHING_CURRENT_SITUATION");
    while heard(&mut alice).await != busy {}
    assert_eq!(enter_after(&mut alice, &mut boris).await, 1);
    // Nobody fights a duel in a match.
    enter(&mut boris, ALONE).await;
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn whoever_stands_still_for_a_whole_round_has_deserted() {
    let world = setup().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    pair_up(&mut alice, &mut boris).await;
    state(&mut boris, 1).await;
    let [x, y, z] = base(2);
    let begun = tokio::time::Instant::now();
    let warning = message_id("SMT_BF_BAN_GUIDE_MESSAGE");
    for step in 1..=5 {
        frames_within(&mut boris, Duration::from_secs(58)).await;
        stand(&mut boris, [x - step as f32 * 30.0, y, z]).await;
    }
    while !heard(&mut alice).await.starts_with(&warning) {}
    let banned = text("SMT_BF_BAN_MESSAGE");
    while heard(&mut alice).await != banned {}
    assert_eq!(travels(&mut alice).await, OUTSIDE);
    assert!((358..364).contains(&begun.elapsed().as_secs()));
    let label = alice.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!(label.Id, DESERTER);
    let result = boris.receive_next::<S_BATTLE_FIELD_RESULT>().await;
    assert_eq!(result.Winners[0].Team, 2);
    assert_eq!((credits(&world, 1), credits(&world, 2)), (0, 13_500));
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn small_matches_against_the_same_player_pay_three_times_a_day() {
    let world = setup().host(2).await;
    // The matches take a quarter of an hour, so none may begin on the next day.
    {
        let clock = world.db.lock().clock();
        clock.set(clock.now() / 86_400 * 86_400 + 43_200);
    }
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    for number in 1..=4 {
        pair_up(&mut alice, &mut boris).await;
        for round in 0..2 {
            if round > 0 {
                travels(&mut alice).await;
                travels(&mut boris).await;
            }
            state(&mut boris, 1).await;
            boris.receive_next::<S_ROUND_START>().await;
            kill(&mut alice, &mut boris, base(2)).await;
        }
        let result = alice.receive_next::<S_BATTLE_FIELD_RESULT>().await;
        let points = if number > 3 { 0 } else { 13_500 };
        assert_eq!(result.Rewards[0].Result, points, "match {number}");
        boris.receive_next::<S_BATTLE_FIELD_RESULT>().await;
        for client in [&mut alice, &mut boris] {
            client.send(C_BATTLE_FIELD_REWARD {}).await;
            assert_eq!(travels(client).await, OUTSIDE);
        }
        // Until both have rested.
        tokio::time::sleep(Duration::from_secs(301)).await;
        alice.frames_so_far().await;
        boris.frames_so_far().await;
    }
    assert_eq!(credits(&world, 1), 3 * 13_500);
    drop((alice, boris));
    world.end().await;
}

/// The request to win alone in the Skyring, and one for a battleground nobody runs.
const REQUEST: i32 = 2205;
const KUMAS: i32 = 800_050;

fn requests() -> (String, String) {
    let quest = |id: i32, battleground: i32| {
        format!(
            r#"{{"QuestId":{id},"IsMission":false,"Title":"Win","Tasks":[
                {{"Id":1,"NextId":2,"Kind":28,"Objectives":[
                    {{"RequiredCount":1,"BattlegroundId":{battleground}}}]}},
                {{"Id":2,"Kind":1,"Objectives":[
                    {{"Targets":[{{"HuntingZoneId":9999,"TemplateId":9999}}],"RequiredCount":1}}]}}]}}"#
        )
    };
    let request = |id: i32| {
        format!(
            r#"{{"Id":{id},"Kind":"Battleground","QuestId":{id},"Category":{id},"FullPay":true,
                "Repeats":true,"ItemLevel":0.0,"MinLevel":70,"MaxLevel":0,"KeepLevel":0,"Places":[],
                "Pay":[{{"Kind":"Money","ItemId":20000000,"Amount":5000000}}]}}"#
        )
    };
    let letter = r#"{"Sender":"Vanguard Request","Title":"Rewards","Body":""}"#;
    let rules = format!(
        r#"{{"FromLevel":20,"Reputation":609,"ResetWeekday":2,
            "Limits":[{{"MinLevel":10,"MaxLevel":70,
                "Total":16,"Dungeons":16,"Battlegrounds":16,"Fields":16}}],
            "WeeklyBonuses":[],"PayLetter":{letter},"BonusLetter":{letter},
            "Requests":[{},{}]}}"#,
        request(REQUEST),
        request(KUMAS)
    );
    (
        format!("[{},{}]", quest(REQUEST, ALONE), quest(KUMAS, 118)),
        rules,
    )
}

#[tokio::test]
async fn a_victory_finishes_the_request_for_it() {
    let (quests, rules) = requests();
    let world = setup()
        .file("quests.json", quests)
        .file("vanguard.json", rules)
        .host(2)
        .await;
    let mut alice = TestClient::select(world.address, "first", 1).await;
    let mut boris = TestClient::select(world.address, "second", 2).await;
    for client in [&mut alice, &mut boris] {
        kit::arrive(client).await;
        // The greeting comes last.
        client.receive_next::<S_CHAT>().await;
    }
    alice
        .send(C_AVAILABLE_EVENT_MATCHING_LIST { Show: true })
        .await;
    let list = alice
        .receive_next::<S_AVAILABLE_EVENT_MATCHING_LIST>()
        .await;
    let held: Vec<_> = list
        .Requests
        .iter()
        .map(|request| request.Request)
        .collect();
    assert_eq!(held, [REQUEST], "only what can be won here");

    boris.send(wish(ALONE, &[2])).await;
    boris.receive_next::<S_ADD_INTER_PARTY_MATCH_POOL>().await;
    let page = C_EVENT_MATCHING_BATTLEFIELD_DETAIL_INFO { Request: REQUEST };
    alice.send(page).await;
    let page = alice
        .receive_next::<S_EVENT_MATCHING_BATTLEFIELD_DETAIL_INFO>()
        .await;
    assert_eq!((page.Request, page.Players), (REQUEST, 1));
    boris
        .send(C_MATCH_DEL {
            Contents: vec![MatchContent {
                Id: ALONE,
                Type: 1,
                ..Default::default()
            }],
        })
        .await;
    boris.receive_next::<S_DEL_INTER_PARTY_MATCH_POOL>().await;

    pair_up(&mut alice, &mut boris).await;
    for round in 0..2 {
        if round > 0 {
            travels(&mut alice).await;
            travels(&mut boris).await;
        }
        boris.receive_next::<S_ROUND_START>().await;
        kill(&mut alice, &mut boris, base(2)).await;
    }
    let ready = alice
        .receive_next::<S_COMPLETE_EVENT_MATCHING_QUEST>()
        .await;
    assert_eq!(ready.Request, REQUEST);
    boris.receive_next::<S_BATTLE_FIELD_RESULT>().await;
    let lost = boris.frames_so_far().await;
    assert!(all::<S_COMPLETE_EVENT_MATCHING_QUEST>(&lost).is_empty());
    drop((alice, boris));
    world.end().await;
}

/// A GM looks at a match and is part of it as little as of a dungeon.
#[tokio::test]
async fn a_gm_visits_a_player_in_a_match() {
    let world = setup()
        .character("third", "Clara", 0)
        .level(70)
        .host(3)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let mut clara = TestClient::connect(world.address, "third", 3).await;
    pair_up(&mut alice, &mut boris).await;
    let (_, message) = gm::run(&mut clara, "/@goto Alice").await;
    assert!(message.contains("Teleporting to Alice"), "{message}");
    kit::arrive(&mut clara).await;
    let frames = frames_within(&mut clara, Duration::from_secs(2)).await;
    let seen = all::<S_SPAWN_USER>(&frames);
    assert!(seen.iter().any(|user| user.GameId == player_game_id(1)));
    assert!(all::<S_ENTER_DUNGEON>(&frames).is_empty());
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty(), "she stays");
    drop((alice, boris, clara));
    world.end().await;
}
