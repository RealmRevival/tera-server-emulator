// SPDX-License-Identifier: AGPL-3.0-only
//! Skill polishing ("skill advancement"): experience, levels, options and their effects.
use super::*;
use tera_protocol::sysmsg;

const UNLOCK: i32 = 97;
const UPGRADE: i32 = 98;
/// 1,000 experience, used from the bag at level 65.
const EXP_ITEM: u32 = 92132;
const MATERIAL: u32 = 98666;
/// Pays the money of a level or option; the second one its materials too.
const SCROLLS: [u32; 2] = [207613, 207614];

const POLISHINGS: &str = r#"[
    {"Id":101,"CharacterClass":0,"RequiredLevel":66,"SkillCategory":1018,"Option":false,
     "Effects":[
        {"Id":11,"Level":1,"Points":1,"Money":600,"Items":[{"ItemId":98666,"Amount":20}],"Passivities":[1001,1002]},
        {"Id":12,"Level":2,"Points":1,"Money":600,"Items":[{"ItemId":98666,"Amount":20}],"Passivities":[1001,1003]}],
     "Scrolls":[{"ItemId":207613,"NeedsMaterials":true},{"ItemId":207614,"NeedsMaterials":false}]},
    {"Id":102,"CharacterClass":0,"RequiredLevel":66,"SkillCategory":1004,"Option":true,"AbnormalityKinds":[13],
     "Effects":[
        {"Id":21,"Level":1,"Points":0,"Money":100,"Passivities":[1004]},
        {"Id":22,"Level":2,"Points":0,"Money":100,"Passivities":[1005,1006]}]},
    {"Id":103,"CharacterClass":0,"RequiredLevel":66,"SkillCategory":7777,"Option":false,
     "Effects":[{"Id":31,"Level":1,"Points":0,"Money":0,"Passivities":[]}]},
    {"Id":104,"CharacterClass":0,"RequiredLevel":70,"SkillCategory":1018,"Option":false,
     "Effects":[{"Id":41,"Level":1,"Points":0,"Money":0,"Passivities":[]}]},
    {"Id":201,"CharacterClass":1,"RequiredLevel":66,"SkillCategory":1018,"Option":false,
     "Effects":[{"Id":51,"Level":1,"Points":0,"Money":0,"Passivities":[]}]}]"#;

const FILES: [(&str, &str); 7] = [
    ("skill_polishing.json", POLISHINGS),
    (
        "passivities.json",
        r#"[{"Id":1001,"Type":3,"Method":2,"Value":20,"Condition":0},
            {"Id":1002,"Type":161,"Method":3,"Value":10,"Condition":25,"SkillCategory":1018},
            {"Id":1003,"Type":161,"Method":3,"Value":20,"Condition":25,"SkillCategory":1018},
            {"Id":1004,"Type":3,"Method":3,"Value":1,"Condition":0,"ReplacedSkills":[40900],"ReplacementSkill":40930},
            {"Id":1005,"Type":3,"Method":2,"Value":7,"Condition":0},
            {"Id":1006,"Type":163,"Method":3,"Value":1.25,"Condition":25,"SkillCategory":1,"AbnormalityKind":13},
            {"Id":1008,"Type":152,"Method":3,"Value":10,"Condition":24,"ConditionValue":2.0}]"#,
    ),
    (
        "class_skills.json",
        r#"{"0":[{"SkillId":10100,"IsActive":true,"RequiredLevel":1,"Race":-1,"Gender":-1,"AutoLearn":true},
                 {"SkillId":40900,"IsActive":true,"RequiredLevel":1,"Race":-1,"Gender":-1,"AutoLearn":true},
                 {"SkillId":50100,"IsActive":true,"RequiredLevel":1,"Race":-1,"Gender":-1,"AutoLearn":true}]}"#,
    ),
    (
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"Categories":[1018],"PhysicalFactor":1.0,"StageDurationsMs":[100],
             "Impacts":[{"DelayMs":0,"Power":10.0,"Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]},
            {"TemplateId":10101,"SkillId":40900,"Categories":[1004],"IsNonDamaging":true,"CooldownMs":60000,"StageDurationsMs":[50],
             "SelfAbnormalities":[{"AbnormalityId":501,"DelayMs":0}]},
            {"TemplateId":10101,"SkillId":40930,"Categories":[1004],"IsNonDamaging":true,"CooldownMs":60000,"StageDurationsMs":[50],
             "SelfAbnormalities":[{"AbnormalityId":501,"DelayMs":0}]},
            {"TemplateId":10101,"SkillId":50100,"Categories":[1],"IsNonDamaging":true,"StageDurationsMs":[50],
             "SelfAbnormalities":[{"AbnormalityId":500,"DelayMs":0}]}]"#,
    ),
    (
        "abnormalities.json",
        r#"[{"Id":500,"Kind":13,"DurationMs":1000,"IsBuff":true,
             "SkillEffects":[{"Type":316,"Method":1,"Value":0.0,"Target":"Monster"}]},{"Id":501,"Kind":14,"DurationMs":100,"IsBuff":true}]"#,
    ),
    (
        "quests.json",
        r#"[{"QuestId":3002,"IsMission":false,"Tasks":[
             {"Id":1,"Kind":2,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":502}],"RequiredCount":1}]}],
             "Rewards":[{"Exp":0,"Money":0,"SkillPolishingExp":45639,"Items":[]}]}]"#,
    ),
    (
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Dummy","Level":65,"MaxHp":2000000000,
             "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    ),
];

/// A level 66 Warrior with 1,000 gold and the materials of two levels; Boris is a novice.
fn world(temp: &tempfile::TempDir) -> (Database, Arc<RuntimeCatalog>) {
    for (name, data) in FILES {
        put(temp, name, data);
    }
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "UPDATE characters SET level=66, money=1000 WHERE id=1;
             INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount) VALUES
                (100,1,{EXP_ITEM},0,0,2),(101,1,{MATERIAL},0,1,40),(102,1,{},0,2,1),(103,1,{},0,3,1),
                (200,2,{EXP_ITEM},0,0,1);",
            SCROLLS[0], SCROLLS[1]
        ))
        .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    (db, Arc::new(catalog))
}

/// Everything that arrives until a ping sent now is answered.
async fn settle(client: &mut TestClient) -> Vec<Vec<u8>> {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let mut frames = Vec::new();
    loop {
        let bytes = client.read().await;
        if field_u16(&bytes, 2).unwrap() == opcode::S_RESPONSE_GAMESTAT_PONG {
            return frames;
        }
        frames.push(bytes);
    }
}

/// Ends every cooldown, and returns once the server says so. The skills of this world cool down
/// for a minute, so that no step has to come in time.
async fn cool_down(client: &mut TestClient) {
    let line = C_CHAT {
        Channel: 0,
        Message: "/@clearcool".into(),
    };
    client.send(line).await;
    client.receive_next::<S_DECREASE_COOLTIME_SKILL>().await;
}

fn find<P: Packet>(frames: &[Vec<u8>]) -> Option<P> {
    let mut matching = frames
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == P::OPCODE);
    matching.next().map(|frame| P::decode(frame).unwrap())
}

async fn open(client: &mut TestClient, kind: i32) -> i32 {
    client
        .send(C_REQUEST_CONTRACT {
            Type: kind,
            ..Default::default()
        })
        .await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, kind);
    contract.Id
}

async fn use_exp_item(client: &mut TestClient, owner: i32, db_id: u64) -> Vec<Vec<u8>> {
    client
        .send(C_USE_ITEM {
            OwnerId: player_game_id(owner),
            ItemId: EXP_ITEM,
            DbId: db_id,
            Amount: 1,
            ..Default::default()
        })
        .await;
    settle(client).await
}

fn upgrade(polishing: i32, effect: i32, material: i32) -> C_RQ_SKILL_POLISHING_UPGRADE_LEVEL {
    C_RQ_SKILL_POLISHING_UPGRADE_LEVEL {
        Polishing: polishing,
        Effect: effect,
        Material: material,
    }
}

fn unlock(effect: i32) -> C_RQ_SKILL_POLISHING_UNLOCK_OPTION {
    C_RQ_SKILL_POLISHING_UNLOCK_OPTION {
        Polishing: 102,
        Effect: effect,
        Material: 1,
    }
}

fn change(effect: i32, active: bool) -> C_RQ_SKILL_POLISHING_CHANGE_OPTION {
    C_RQ_SKILL_POLISHING_CHANGE_OPTION {
        Polishing: 102,
        Effect: effect,
        Active: active,
    }
}

fn cast(skill: u64) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1 << 28) | skill,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        ..Default::default()
    }
}

/// Damage of one hit of the polished skill.
async fn hit(client: &mut TestClient) -> i64 {
    client.send(cast(10100)).await;
    let result = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    client.receive_next::<S_ACTION_END>().await;
    result.Value
}

fn held(db: &Database, item: u32) -> u32 {
    let items = db.lock().items(1, tera_database::Container::Inventory);
    let of_item = items.unwrap().into_iter().filter(|it| it.template == item);
    of_item.map(|item| item.amount).sum()
}

/// Gold and materials of Alice.
fn wealth(db: &Database) -> (i64, u32) {
    let materials = held(db, MATERIAL);
    (db.lock().money(1).unwrap(), materials)
}

#[tokio::test]
async fn experience_items_give_levels_and_points() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = world(&temp);
    let quest = tera_database::QuestStart {
        id: 3002,
        step: 1,
        target_count: 1,
    };
    assert!(db.lock().accept_quest(1, quest).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    settle(&mut alice).await;

    let gained = use_exp_item(&mut alice, 1, 100).await;
    let info = find::<S_RP_SKILL_POLISHING_EXP_INFO>(&gained).unwrap();
    let raw = info.encode().unwrap();
    let int = |at: usize| i32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
    // Points left and earned, level, experience and the bounds of the level.
    assert_eq!(raw.len(), 40);
    assert_eq!((int(4), int(8), int(12)), (1, 1, 1));
    assert_eq!((int(16), int(24), int(32)), (1_000, 1, 106_662));
    let risen = find::<S_NOTIFY_USER_SKILL_POLISHING_LEVEL_UP>(&gained).unwrap();
    assert_eq!(risen.GameId, player_game_id(1));
    let seen = boris
        .receive_next::<S_NOTIFY_USER_SKILL_POLISHING_LEVEL_UP>()
        .await;
    assert_eq!(seen, risen, "others see the new level");

    // More experience within the level is shown without that effect.
    let gained = use_exp_item(&mut alice, 1, 100).await;
    let info = find::<S_RP_SKILL_POLISHING_EXP_INFO>(&gained).unwrap();
    assert_eq!((info.Exp, info.Level), (2_000, 1));
    assert!(find::<S_NOTIFY_USER_SKILL_POLISHING_LEVEL_UP>(&gained).is_none());
    // The stack is used up, and the item of somebody else is no way around it.
    for db_id in [100, 200] {
        let frames = use_exp_item(&mut alice, 1, db_id).await;
        assert!(find::<S_RP_SKILL_POLISHING_EXP_INFO>(&frames).is_none());
    }
    // A novice keeps the item.
    let frames = use_exp_item(&mut boris, 2, 200).await;
    assert!(find::<S_RP_SKILL_POLISHING_EXP_INFO>(&frames).is_none());
    assert_eq!(db.lock().skill_polishing(2).unwrap().exp, 0);

    // A quest pays it with its other rewards.
    alice
        .send(C_CHAT {
            Message: "/@complete_all_quest".into(),
            Channel: 0,
        })
        .await;
    let info = alice.receive_next::<S_RP_SKILL_POLISHING_EXP_INFO>().await;
    assert_eq!(info.Exp, 47_639);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn levels_cost_points_and_strengthen_the_skill() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = world(&temp);
    db.lock().add_polishing_exp(1, 200_000).unwrap();
    let (address, server) = host_test_world(db.clone(), catalog.clone(), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    settle(&mut client).await;
    let plain = hit(&mut client).await;

    // Nothing happens without a contract of the right type.
    client.send(upgrade(101, 11, 1)).await;
    open(&mut client, UNLOCK).await;
    client.send(upgrade(101, 11, 1)).await;
    let frames = settle(&mut client).await;
    assert!(find::<S_RP_SKILL_POLISHING_UPGRADE_LEVEL>(&frames).is_none());

    // Forged requests end the contract and cost nothing.
    for (polishing, effect, material) in [
        (101, 12, 1),
        (101, 99, 1),
        (101, 21, 1),
        (101, 11, 0),
        (101, 11, 4),
        (102, 21, 1),
        (103, 31, 1),
        (104, 41, 1),
        (201, 51, 1),
        (999, 11, 1),
    ] {
        let id = open(&mut client, UPGRADE).await;
        client.send(upgrade(polishing, effect, material)).await;
        let frames = settle(&mut client).await;
        let end = find::<S_CANCEL_CONTRACT>(&frames).unwrap();
        assert_eq!((end.Type, end.Id), (UPGRADE, id), "{polishing} {effect}");
        assert!(find::<S_RP_SKILL_POLISHING_UPGRADE_LEVEL>(&frames).is_none());
    }
    assert!(db.lock().skill_polishing(1).unwrap().owned.is_empty());
    assert_eq!(wealth(&db), (1000, 40));

    // Of two requests at once only one pays. The request is 24 bytes long.
    open(&mut client, UPGRADE).await;
    let mut request = vec![0; 24];
    request[0] = 24;
    request[2..4].copy_from_slice(&opcode::C_RQ_SKILL_POLISHING_UPGRADE_LEVEL.to_le_bytes());
    for (at, value) in [(12, 101_u8), (16, 11), (20, 1)] {
        request[at] = value;
    }
    client.write(request.clone()).await;
    client.write(request).await;
    let frames = settle(&mut client).await;
    let upgraded = find::<S_RP_SKILL_POLISHING_UPGRADE_LEVEL>(&frames).unwrap();
    assert_eq!((upgraded.Polishing, upgraded.Effect), (101, 11));
    assert!(find::<S_CANCEL_CONTRACT>(&frames).is_some());
    let info = find::<S_RP_SKILL_POLISHING_EXP_INFO>(&frames).unwrap();
    assert_eq!((info.PointsLeft, info.PointsEarned), (1, 2));
    let stats = find::<S_PLAYER_STAT_UPDATE>(&frames).unwrap();
    assert_eq!(stats.PowerBonus, 20);
    let skills = find::<S_SKILL_LIST>(&frames).unwrap().Skills;
    let passive = |id| skills.iter().any(|skill| skill.Id == id && !skill.Active);
    assert!(passive(1001) && passive(1002));
    assert_eq!(wealth(&db), (400, 20));

    // Ten times the skill power, whatever the variance and a critical hit do.
    let strong = hit(&mut client).await;
    assert!(strong > plain * 3, "{plain} -> {strong}");

    // Too little money is left for the listed price, but a scroll pays everything.
    open(&mut client, UPGRADE).await;
    client.send(upgrade(101, 12, 1)).await;
    let frames = settle(&mut client).await;
    assert!(find::<S_CANCEL_CONTRACT>(&frames).is_some());
    open(&mut client, UPGRADE).await;
    client.send(upgrade(101, 12, 3)).await;
    let frames = settle(&mut client).await;
    let upgraded = find::<S_RP_SKILL_POLISHING_UPGRADE_LEVEL>(&frames).unwrap();
    assert_eq!(upgraded.Effect, 12);
    assert_eq!(wealth(&db), (400, 20));
    assert_eq!((held(&db, SCROLLS[0]), held(&db, SCROLLS[1])), (1, 0));
    drop(client);
    server.await.unwrap();

    // The level is still there after the next login.
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    // The client asks once per login, while it still loads its first map.
    let mut client = TestClient::select(address, "first", 1).await;
    client
        .write(frame(opcode::C_RQ_SKILL_POLISHING_LIST, &[]).unwrap())
        .await;
    let list = client.receive_next::<S_RP_SKILL_POLISHING_LIST>().await;
    assert!(list.Options.is_empty());
    assert_eq!((list.Levels[0].Polishing, list.Levels[0].Effect), (101, 12));
    client
        .write(frame(opcode::C_RQ_SKILL_POLISHING_EXP_INFO, &[]).unwrap())
        .await;
    let info = client.receive_next::<S_RP_SKILL_POLISHING_EXP_INFO>().await;
    assert_eq!(
        (info.PointsLeft, info.PointsEarned, info.Exp),
        (0, 2, 200_000)
    );
    client.enter().await;
    assert!(hit(&mut client).await > plain * 3);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn options_replace_skills_and_change_only_at_rest() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = world(&temp);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    settle(&mut client).await;
    let changed = |frames: &[Vec<u8>]| find::<S_RP_SKILL_POLISHING_CHANGE_OPTION>(frames);
    let refused = |frames: &[Vec<u8>], name| {
        let message = find::<S_SYSTEM_MESSAGE>(frames).unwrap().Message;
        assert_eq!(message, sysmsg::format(name, &[]));
        assert!(changed(frames).is_none());
    };

    // Neither the option nor the skill it brings can be had for the asking.
    client.send(change(21, true)).await;
    assert!(changed(&settle(&mut client).await).is_none());
    client.send(cast(40930)).await;
    client.receive_next::<S_CANNOT_START_SKILL>().await;

    // While the skill that an option replaces cools down, the option can neither be bought ...
    const COOLING: &str = "SMT_CANT_DOING_SKILLCOOLTIME_NOTCHANGE_OPTION";
    client.send(cast(40900)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    open(&mut client, UNLOCK).await;
    client.send(unlock(21)).await;
    refused(&settle(&mut client).await, COOLING);
    cool_down(&mut client).await;

    for effect in [22, 21] {
        open(&mut client, UNLOCK).await;
        client.send(unlock(effect)).await;
        let frames = settle(&mut client).await;
        let unlocked = find::<S_RP_SKILL_POLISHING_UNLOCK_OPTION>(&frames).unwrap();
        assert_eq!((unlocked.Polishing, unlocked.Effect), (102, effect));
    }
    // Once is enough.
    open(&mut client, UNLOCK).await;
    client.send(unlock(21)).await;
    let frames = settle(&mut client).await;
    assert!(find::<S_CANCEL_CONTRACT>(&frames).is_some());
    assert_eq!(db.lock().money(1).unwrap(), 800);
    client
        .write(frame(opcode::C_RQ_SKILL_POLISHING_LIST, &[]).unwrap())
        .await;
    let list = client.receive_next::<S_RP_SKILL_POLISHING_LIST>().await;
    let options: Vec<_> = list
        .Options
        .iter()
        .map(|it| (it.Effect, it.Active))
        .collect();
    assert_eq!(options, [(21, true), (22, false)], "the newest one is on");

    // The replacing skill starts now, the replaced one does not; while it cools down the option
    // stays.
    client.send(cast(40900)).await;
    client.receive_next::<S_CANNOT_START_SKILL>().await;
    client.send(cast(40930)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    client.send(change(22, true)).await;
    let frames = settle(&mut client).await;
    refused(&frames, COOLING);
    cool_down(&mut client).await;
    // ... nor turned on.
    client.send(change(21, false)).await;
    assert!(changed(&settle(&mut client).await).is_some());
    client.send(cast(40900)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    client.send(change(21, true)).await;
    refused(&settle(&mut client).await, COOLING);
    client.send(change(22, true)).await;
    let frames = settle(&mut client).await;
    assert_eq!(changed(&frames).unwrap().Effect, 22);
    assert_eq!(find::<S_PLAYER_STAT_UPDATE>(&frames).unwrap().PowerBonus, 7);
    client.send(cast(40930)).await;
    client.receive_next::<S_CANNOT_START_SKILL>().await;

    // An abnormality of a listed kind holds the option; the client shows the message itself.
    client.send(cast(50100)).await;
    let begin = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!(begin.Duration, 1_250, "the option stretches it by 25%");
    client.send(change(22, false)).await;
    let frames = settle(&mut client).await;
    assert!(changed(&frames).is_none() && find::<S_SYSTEM_MESSAGE>(&frames).is_none());
    while client.receive_next::<S_ABNORMALITY_END>().await.Id != 500 {}
    client.send(change(22, false)).await;
    let frames = settle(&mut client).await;
    assert_eq!(changed(&frames).unwrap().Effect, 22);
    // The end of the abnormality has sent its own stats before.
    let latest: Vec<_> = frames.into_iter().rev().collect();
    assert_eq!(find::<S_PLAYER_STAT_UPDATE>(&latest).unwrap().PowerBonus, 0);
    assert_eq!(db.lock().skill_polishing(1).unwrap().active(102), None);

    cool_down(&mut client).await;
    hit(&mut client).await;
    client.send(change(21, true)).await;
    let frames = settle(&mut client).await;
    refused(&frames, "SMT_SKILL_POLISHING_OPTION_CHANGE_FAIL_ON_BATTLE");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn experience_drops_work_on_pickup_and_may_be_for_the_party() {
    /// The experience of this one is for the whole party.
    const SHARED: u32 = 209_721;
    let gives = tera_assets::skill_polishing_item(SHARED).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let (db, _) = world(&temp);
    let rules = temp.path().join("gameplay.json");
    std::fs::write(&rules, FILES[6].1.replace("2000000000", "10")).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    catalog
        .apply_world_content(&format!(
            r#"{{"lootBags":[{{"id":1,"items":[{{"itemId":{SHARED},"minAmount":6,"maxAmount":6,"weightBp":10000}}]}}],
                "npcLoot":[{{"npc":{{"huntingZoneId":9,"templateId":502}},"bags":[{{"chanceBp":10000,"bag":1}}]}}]}}"#
        ))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice
        .send(C_CHAT {
            Message: "/@make_party Boris".into(),
            Channel: 0,
        })
        .await;
    boris.receive_next::<S_PARTY_MEMBER_LIST>().await;
    alice.send(cast(10100)).await;
    let drop_packet = alice.receive_next::<S_SPAWN_DROPITEM>().await;
    assert_eq!((drop_packet.Item, drop_packet.Amount), (SHARED, 6));
    alice
        .send(C_TRY_LOOT_DROPITEM {
            GameId: drop_packet.GameId,
        })
        .await;
    assert!(alice.receive_next::<S_LOOT_DROPITEM>().await.Success);
    for client in [&mut alice, &mut boris] {
        let info = client.receive_next::<S_RP_SKILL_POLISHING_EXP_INFO>().await;
        assert_eq!(info.Exp, 6 * gives.exp, "every one of the six counts");
    }
    assert_eq!(held(&db, SHARED), 0, "it never enters the bag");
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_buff_makes_every_hit_on_a_monster_one_from_behind() {
    let temp = tempfile::tempdir().unwrap();
    let (db, _) = world(&temp);
    let write = |name: &str, data: String| put(&temp, name, data);
    // A passivity for hits from behind, and a monster that looks at the Warrior.
    let passive =
        r#"{"0":[{"SkillId":1008,"IsActive":false,"RequiredLevel":1,"Race":-1,"Gender":-1},"#;
    write(
        "class_skills.json",
        FILES[2].1.replace(r#"{"0":["#, passive),
    );
    let rules = temp.path().join("gameplay.json");
    write("gameplay.json", FILES[6].1.replace("16280.0", "16240.0"));
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    settle(&mut client).await;
    let front = hit(&mut client).await;
    client.send(cast(50100)).await;
    client.receive_next::<S_ABNORMALITY_BEGIN>().await;
    let behind = hit(&mut client).await;
    assert!(behind > front * 3, "{front} -> {behind}");
    drop(client);
    server.await.unwrap();
}

/// The effect that option 22 gives the party, by an aura its skill 50100 brings for `lasts`
/// milliseconds. The aura is of the kind that holds the option.
const EFFECT: u32 = 503;

/// Alice with that option on, and Boris in her party.
async fn party_with_an_aura(
    temp: &tempfile::TempDir,
    lasts: u32,
) -> (TestClient, TestClient, tokio::task::JoinHandle<()>) {
    let (db, _) = world(temp);
    let write = |name: &str, data: String| put(temp, name, data);
    // Like Titansbane: the skill brings its caster an aura that works on the others alone.
    let given =
        r#"[{"Id":1009,"Type":209,"Method":4,"Value":502,"Condition":0,"SkillCategory":1},"#;
    write("passivities.json", FILES[1].1.replacen('[', given, 1));
    let polishings = POLISHINGS.replace("[1005,1006]", "[1009]");
    write(
        "skill_polishing.json",
        polishings.replace(r#""AbnormalityKinds":[13]"#, r#""AbnormalityKinds":[15]"#),
    );
    let auras = format!(
        r#"[{{"Id":502,"Kind":15,"DurationMs":{lasts},"IsBuff":true,
            "Auras":[{{"AbnormalityId":{EFFECT},"Radius":250.0,"Interval":1,"Own":false}}]}},
        {{"Id":{EFFECT},"Kind":16,"DurationMs":4000,"IsBuff":true}},"#
    );
    write("abnormalities.json", FILES[4].1.replacen('[', &auras, 1));
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    console(&mut alice, "/@make_party Boris").await;
    boris.receive_next::<S_PARTY_MEMBER_LIST>().await;
    open(&mut alice, UNLOCK).await;
    alice.send(unlock(22)).await;
    alice
        .receive_next::<S_RP_SKILL_POLISHING_UNLOCK_OPTION>()
        .await;
    (alice, boris, server)
}

/// Waits until the effect begins (`true`) or ends for Boris; it never comes to anybody else.
async fn effect(boris: &mut TestClient, begins: bool) {
    loop {
        let bytes = boris.read().await;
        let (began, target, id) = match field_u16(&bytes, 2).unwrap() {
            opcode::S_ABNORMALITY_BEGIN => {
                let begin = S_ABNORMALITY_BEGIN::decode(&bytes).unwrap();
                (true, begin.Target, begin.Id)
            }
            opcode::S_ABNORMALITY_END => {
                let end = S_ABNORMALITY_END::decode(&bytes).unwrap();
                (false, end.Target, end.Id)
            }
            _ => continue,
        };
        if id == EFFECT {
            assert_eq!((began, target), (begins, player_game_id(2)));
            return;
        }
    }
}

#[tokio::test]
async fn an_option_gives_the_party_an_aura_until_it_is_off() {
    let temp = tempfile::tempdir().unwrap();
    let (mut alice, mut boris, server) = party_with_an_aura(&temp, 2_500).await;
    let changed = |frames: &[Vec<u8>]| find::<S_RP_SKILL_POLISHING_CHANGE_OPTION>(frames);
    alice.send(cast(50100)).await;
    effect(&mut boris, true).await;
    // The aura itself holds the option, so nobody has the effect without it.
    alice.send(change(22, false)).await;
    assert!(changed(&settle(&mut alice).await).is_none());
    effect(&mut boris, false).await;
    settle(&mut alice).await;
    alice.send(change(22, false)).await;
    assert!(changed(&settle(&mut alice).await).is_some());
    // Without the option the skill brings no aura any more.
    alice.send(cast(50100)).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let frames = settle(&mut boris).await;
    let begins = frames
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_ABNORMALITY_BEGIN)
        .map(|frame| S_ABNORMALITY_BEGIN::decode(frame).unwrap().Id);
    assert!(!begins.collect::<Vec<_>>().contains(&EFFECT));
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn the_aura_of_an_option_ends_for_the_others_when_its_holder_teleports() {
    let temp = tempfile::tempdir().unwrap();
    // It would go on for a minute.
    let (mut alice, mut boris, server) = party_with_an_aura(&temp, 60_000).await;
    alice.send(cast(50100)).await;
    effect(&mut boris, true).await;
    console(&mut alice, "/@teleport 9017 0 0 0").await;
    effect(&mut boris, false).await;
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_replacing_skill_pays_the_cooldown_of_its_chain_itself() {
    const LEARNED: u32 = 40_900;
    const REPLACING: u32 = 40_930;
    /// Its end starts the cooldown of category 1040.
    const READY: u32 = 104_100;
    let temp = tempfile::tempdir().unwrap();
    let (db, _) = world(&temp);
    let edit = |name: &str, change: &dyn Fn(String) -> String| {
        let path = temp.path().join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, change(text)).unwrap();
    };
    // The replacing skill turns into one that opens a chain, like Arcane Barrage.
    let first = format!(
        r#"[{{"TemplateId":10101,"SkillId":40931,"Categories":[1040],"IsNonDamaging":true,
              "IsConnect":true,"StageDurationsMs":[50],
              "StartAbnormalities":[{{"AbnormalityId":{READY},"DelayMs":0}}]}},"#
    );
    edit("player_skills.json", &|text| {
        let turned = format!(r#""SkillId":{REPLACING},"RedirectSkillId":40931,"#);
        text.replace("\"Categories\":[1004]", "\"Categories\":[1004,1040]")
            .replacen(&format!(r#""SkillId":{REPLACING},"#), &turned, 1)
            .replacen('[', &first, 1)
    });
    edit("abnormalities.json", &|text| {
        let mark = format!(r#"[{{"Id":{READY},"DurationMs":200,"IsBuff":true,"Kind":77}},"#);
        text.replacen('[', &mark, 1)
    });
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    settle(&mut client).await;
    open(&mut client, UNLOCK).await;
    client.send(unlock(21)).await;
    let frames = settle(&mut client).await;
    let message = find::<S_SYSTEM_MESSAGE>(&frames).map(|it| it.Message);
    assert!(
        find::<S_RP_SKILL_POLISHING_UNLOCK_OPTION>(&frames).is_some(),
        "{message:?}"
    );

    client.send(cast(REPLACING as _)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    let started = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    let id = |skill: u32| (1u64 << 28) | u64::from(skill);
    assert_eq!(
        (started.SkillId, started.Milliseconds),
        (id(REPLACING), 60_000)
    );
    assert_ne!(started.SkillId, id(LEARNED));
    client.send(cast(REPLACING as _)).await;
    client.receive_next::<S_CANNOT_START_SKILL>().await;
    drop(client);
    server.await.unwrap();
}
