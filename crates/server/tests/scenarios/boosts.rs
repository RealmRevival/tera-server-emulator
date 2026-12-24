// SPDX-License-Identifier: AGPL-3.0-only
//! Scrolls, food and other boosts: more experience, gold and points, and likelier loot.
use super::*;

/// Two of different kinds for experience, one for gold of monsters and one for gold of quests.
const HUNTER: u32 = 901;
const MENTOR: u32 = 902;
const GOLD: u32 = 903;
const QUESTER: u32 = 904;
/// Makes the rarest loot certain, even for a party in which only one has it.
const LUCK: u32 = 905;
const RARE: u32 = 777;
const MONEY: u32 = 20_000_000;
/// Ends with a word to Santia and pays 1,001 copper.
const QUEST: i32 = 3001;

const ABNORMALITIES: &str = r#"[
    {"Id":901,"Kind":1,"DurationMs":3600000,"IsBuff":true,"TooltipValues":[{"EffectType":23,"Value":1.2}]},
    {"Id":902,"Kind":2,"DurationMs":3600000,"IsBuff":true,"TooltipValues":[{"EffectType":23,"Value":2.0}]},
    {"Id":903,"Kind":3,"DurationMs":3600000,"IsBuff":true,"TooltipValues":[{"EffectType":40,"Value":1.3}]},
    {"Id":904,"Kind":4,"DurationMs":3600000,"IsBuff":true,"TooltipValues":[{"EffectType":41,"Value":1.5}]},
    {"Id":905,"Kind":5,"DurationMs":3600000,"IsBuff":true,"TooltipValues":[{"EffectType":255,"Value":40000.0}]}]"#;

/// A slime that one swing kills. It always has 101 copper, and hardly ever anything else.
const RULES: &str = r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},"Name":"Slime",
    "Level":1,"MaxHp":1,"Exp":100,"Behavior":{"RespawnMs":600000},
    "Loot":[{"ItemId":20000000,"MinAmount":101,"MaxAmount":101,"ChanceBasisPoints":10000},
            {"ItemId":777,"MinAmount":1,"MaxAmount":1,"ChanceBasisPoints":1}],
    "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}],
    "QuestActors":[{"Name":"Santia","Template":{"HuntingZoneId":63,"TemplateId":1098},
        "Position":{"ZoneId":5,"X":16250,"Y":1253,"Z":-4410},"Radius":350}]}"#;

async fn world(connections: usize) -> World {
    let setup = Setup::new()
        .file("abnormalities.json", ABNORMALITIES)
        .file("gameplay.json", RULES)
        .file(
            "quests.json",
            r#"[{"QuestId":3001,"IsMission":false,
                "Rewards":[{"Exp":0,"Money":1001,"Items":[]}],
                "Tasks":[{"Id":1,"Kind":1,"Objectives":[
                    {"Targets":[{"HuntingZoneId":63,"TemplateId":1098}],"RequiredCount":1}]}]}]"#,
        )
        .file(
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
                "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
        );
    setup.host(connections).await
}

async fn boost(client: &mut TestClient, id: u32) {
    console(client, &format!("/@abnormality {id} 3600000")).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, id);
}

/// Kills the slime and returns all that comes of it.
async fn kill(client: &mut TestClient) -> Vec<Vec<u8>> {
    let swing = C_START_SKILL {
        SkillId: action(10_100),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    client.send(swing).await;
    let mut frames = Vec::new();
    while all::<S_PLAYER_CHANGE_EXP>(&frames).is_empty() {
        frames.push(client.read().await);
    }
    frames.extend(client.frames_so_far().await);
    frames
}

/// Picks up the money among `frames`.
async fn collect(client: &mut TestClient, frames: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let drops = all::<S_SPAWN_DROPITEM>(frames);
    let money = drops.iter().find(|drop| drop.Item == MONEY).unwrap();
    let id = money.GameId;
    ask(client, C_TRY_LOOT_DROPITEM { GameId: id }).await
}

#[tokio::test]
async fn boosts_add_to_the_experience_and_gold_of_a_kill() {
    let world = world(1).await;
    let mut alice = world.alice().await;
    let money = || world.db.lock().money(1).unwrap();
    for id in [HUNTER, MENTOR, GOLD, QUESTER] {
        boost(&mut alice, id).await;
    }
    let before = money();
    let frames = kill(&mut alice).await;
    // 20% and 100% add up. The boost for quests does nothing here.
    assert_eq!(all::<S_PLAYER_CHANGE_EXP>(&frames)[0].GainedTotalExp, 220);
    assert!(says(
        &collect(&mut alice, &frames).await,
        "SMT_LOOTED_MONEY"
    ));
    assert_eq!(money() - before, 131);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_boost_for_quests_adds_to_their_gold_alone() {
    let world = world(1).await;
    let start = tera_database::QuestStart {
        id: QUEST,
        step: 1,
        target_count: 1,
    };
    world.db.lock().accept_quest(1, start).unwrap();
    let mut alice = world.alice().await;
    let mut santia = alice.receive_next::<S_SPAWN_NPC>().await;
    while santia.TemplateId != 1098 {
        santia = alice.receive_next().await;
    }
    boost(&mut alice, QUESTER).await;
    let before = world.db.lock().money(1).unwrap();
    super::crafting::talk(&mut alice, santia.GameId).await;
    assert_eq!(world.db.lock().money(1).unwrap() - before, 1501);
    let frames = kill(&mut alice).await;
    collect(&mut alice, &frames).await;
    assert_eq!(world.db.lock().money(1).unwrap() - before, 1501 + 101);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_party_shares_the_luck_of_one_member_and_each_has_its_own_experience_and_gold() {
    let world = world(2).await;
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    boost(&mut boris, LUCK).await;
    boost(&mut boris, MENTOR).await;
    boost(&mut boris, GOLD).await;
    let frames = kill(&mut alice).await;
    let drops = all::<S_SPAWN_DROPITEM>(&frames);
    assert!(drops.iter().any(|drop| drop.Item == RARE));
    let own = all::<S_PLAYER_CHANGE_EXP>(&frames)[0].GainedTotalExp;
    let his = all::<S_PLAYER_CHANGE_EXP>(&boris.frames_so_far().await);
    assert_eq!((own, his[0].GainedTotalExp), (60, 120));

    let purses = || [1, 2].map(|id| world.db.lock().money(id).unwrap());
    let before = purses();
    collect(&mut alice, &frames).await;
    boris.frames_so_far().await;
    let now = purses();
    let gained = [now[0] - before[0], now[1] - before[1]];
    // 50 and 51 copper, at random; 30% more for Boris.
    assert!([[50, 66], [51, 65]].contains(&gained), "{gained:?}");
    drop((alice, boris));
    world.end().await;
}
