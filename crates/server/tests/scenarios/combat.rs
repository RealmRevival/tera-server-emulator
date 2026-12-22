// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use tera_database::{Container, QuestStart};

#[tokio::test]
async fn combat_skills_kill_quests_loot_respawn_and_cooldowns_work_end_to_end() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);

    // Seed an active kill quest (3001) requiring 1 kill of NPC 9:501.
    db.lock()
        .accept_quest(
            1,
            QuestStart {
                id: 3001,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();

    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
            "QuestId": 3001,
            "IsMission": true,
            "Title": "Cull Mobs",
            "Tasks": [{
                "Id": 1,
                "Kind": 2,
                "Objectives": [{
                    "Targets": [{"HuntingZoneId": 9, "TemplateId": 501}],
                    "RequiredCount": 1
                }]
            }]
        }]"#,
    )
    .unwrap();

    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id": 10153150, "DurationMs": 3000, "IsBuff": true}]"#,
    )
    .unwrap();

    // Character 1 is race=0, gender=0, class=0 => template_id = 10101.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {
                "TemplateId": 10101,
                "SkillId": 10100,
                "MpCost": 50,
                "CooldownMs": 4000,
                "AttackRange": 300.0,
                "AttackAngle": 360.0,
                "DamageMultiplier": 1.0,
                "StageDurationsMs": [150]
            },
            {
                "TemplateId": 10101,
                "SkillId": 10200,
                "RedirectSkillId": 10201,
                "CooldownMs": 5000,
                "IsNonDamaging": true
            },
            {
                "TemplateId": 10101,
                "SkillId": 10201,
                "CooldownMs": 0,
                "IsNonDamaging": true,
                "StageDurationsMs": [150, 150]
            },
            {
                "TemplateId": 10101,
                "SkillId": 10300,
                "RedirectSkillId": 10310,
                "IsNonDamaging": true
            },
            {
                "TemplateId": 10101,
                "SkillId": 10310,
                "IsNonDamaging": true,
                "StageDurationsMs": [150]
            },
            {
                "TemplateId": 10101,
                "SkillId": 10400,
                "ShowCooldownMs": 3000,
                "ConnectNextSkillId": 10430,
                "Connections": [{"SkillId": 10430, "RequiredAbnormality": 10153150}],
                "SelfAbnormalities": [{"DelayMs": 0, "AbnormalityId": 10153150}],
                "IsNonDamaging": true,
                "StageDurationsMs": [150]
            },
            {
                "TemplateId": 10101,
                "SkillId": 10430,
                "CooldownMs": 3000,
                "IsNonDamaging": true,
                "StageDurationsMs": [150]
            }
        ]"#,
    )
    .unwrap();

    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 501},
            "Name": "Training Slime",
            "Level": 2,
            "MaxHp": 100,
            "Exp": 120,
            "Behavior": {"RespawnMs": 1500},
            "Loot": [{"ItemId": 777, "MinAmount": 3, "MaxAmount": 3, "ChanceBasisPoints": 10000}],
            "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();

    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let store = db.clone();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // World entry spawns the combat NPC.
    let mob = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!(
        (mob.HuntingZoneId, mob.TemplateId, mob.MaxHp),
        (9, 501, 100)
    );
    assert_eq!(mob.Relation, 10);

    // Target HP query returns current and max HP.
    client.send(C_SET_TARGET_INFO { Target: mob.GameId }).await;
    let target_info = client.receive::<S_TARGET_INFO>().await;
    assert_eq!((target_info.GameId, target_info.Level), (mob.GameId, 2));
    assert!((target_info.HpRatio - 1.0).abs() < 1e-4);

    // Cast skill 10100: consumes 50 MP, starts 4000ms cooldown, kills mob (100 HP),
    // awards 120 XP, advances kill quest 3001 to turn-in, and drops item 777 x3.
    let cast = C_START_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        Target: mob.GameId,
        ..Default::default()
    };
    // On a slow machine the fight may end and the mob respawn while the frames below are read.
    client.may_come_early::<S_SPAWN_NPC>(opcode::S_DESPAWN_NPC, Duration::from_millis(1500));
    client.attack(cast.clone()).await;

    let cd = client.receive::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(cd.Milliseconds, 4000);
    let mp = client.receive::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!(mp.Diff, -50);
    let stance = client.receive::<S_USER_STATUS>().await;
    assert_eq!(stance.Status, 1);
    client.expect(opcode::S_ACTION_STAGE).await;
    let hit = client.receive::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, mob.GameId);
    assert_eq!(hit.Value, 100);
    let mob_hp = client.receive::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!((mob_hp.Target, mob_hp.CurHp), (mob.GameId, 0));
    assert_eq!(mob_hp.Diff, -100);
    let status = client.receive::<S_NPC_STATUS>().await;
    assert_eq!(
        (status.GameId, status.HpLevel, status.Status),
        (mob.GameId, 0, 4)
    );
    let show_hp = client.receive::<S_SHOW_HP>().await;
    assert_eq!((show_hp.GameId, show_hp.CurHp), (mob.GameId, 0));
    let death = client.receive::<S_DESPAWN_NPC>().await;
    assert_eq!((death.GameId, death.Type), (mob.GameId, 5));
    // The landed Combo Attack targeting restores its 19 MP (`combat/skills/mp_on_hit.tsv`).
    let regen = client.receive::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!(regen.Diff, 19);
    let exp = client.receive::<S_PLAYER_CHANGE_EXP>().await;
    assert_eq!(exp.GainedTotalExp, 120);
    assert_eq!(exp.LevelExp, 120);
    assert_eq!(exp.TotalExp, 120);
    assert_eq!(exp.NextLevelExp, tera_assets::exp_to_next(1).unwrap());
    assert_eq!(exp.MonsterGameId, mob.GameId);

    // Kill quest 3001: the final count first, then only the quest whose task changed.
    let update = client.receive::<S_UPDATE_QUEST>().await;
    assert_eq!((update.Id, update.DbId), (3001, 3001));
    assert!(update.StepCompleted && update.Dialogs.is_empty());
    let quest_info = client.receive::<S_QUEST_INFO>().await;
    assert_eq!(quest_info.Quests.len(), 1);
    assert_eq!(quest_info.Quests[0].Id, 3001);

    // Loot drop spawned.
    let drop_pkt = client.receive::<S_SPAWN_DROPITEM>().await;
    assert_eq!((drop_pkt.Item, drop_pkt.Amount), (777, 3));

    // Action ends asynchronously after stage duration (150ms) so the client can play the animation.
    client.expect(opcode::S_ACTION_END).await;

    // Immediate recast is rejected by cooldown.
    client.send(cast).await;
    client.expect(opcode::S_CANNOT_START_SKILL).await;

    // With a full bag the pickup fails and the drop stays on the ground.
    let slots = store
        .lock()
        .container_slots(1, Container::Inventory)
        .unwrap();
    let stock: Vec<_> = (0..slots).map(|slot| (100 + slot, 1)).collect();
    store.lock().exchange(1, &stock, 0).unwrap().unwrap();
    let loot = C_TRY_LOOT_DROPITEM {
        GameId: drop_pkt.GameId,
    };
    client.send(loot.clone()).await;
    assert_eq!(
        client.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        format!("@{}", tera_protocol::sysmsg::id("SMT_INVEN_FULL").unwrap())
    );
    // Free the bag again; the same drop can now be picked up.
    store
        .lock()
        .exchange(
            1,
            &stock
                .iter()
                .map(|&(item, _)| (item, -1))
                .collect::<Vec<_>>(),
            0,
        )
        .unwrap()
        .unwrap();

    // Pick up the loot drop.
    client.send(loot).await;
    let looted = client.receive::<S_LOOT_DROPITEM>().await;
    assert_eq!((looted.DropId, looted.Success), (drop_pkt.GameId, true));
    let drop_gone = client.receive::<S_DESPAWN_DROPITEM>().await;
    assert_eq!(drop_gone.GameId, drop_pkt.GameId);
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount, popup.Show), (777, 3, true));
    // The trailing flag is `awakened`; setting it prefixed every looted item name (#41).
    assert!(!popup.Awakened && !popup.Masterpiece && popup.EnchantCount == 0);
    assert!(popup.SysMessage.contains("@item:777"));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(
        bag.Items
            .iter()
            .map(|i| (i.Id, i.Amount))
            .collect::<Vec<_>>(),
        [(777, 3)]
    );
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    // The new stack's slot is highlighted in the bag.
    let changed = client.receive::<S_INVEN_CHANGEDSLOT>().await;
    assert_eq!(changed.Pocket, 0);
    assert_eq!(
        changed
            .Slots
            .iter()
            .map(|slot| slot.Slot)
            .collect::<Vec<_>>(),
        [bag.Items[0].Slot as i32]
    );

    // Wait for mob respawn (1500ms).
    let respawned = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!((respawned.GameId, respawned.MaxHp), (mob.GameId, 100));

    // Redirected skill 10201 resolves parent 10200's 5000ms cooldown and plays both animation stages.
    let redirected = C_START_SKILL {
        SkillId: (1u64 << 28) | 10201,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    client.attack(redirected.clone()).await;
    let red_cd = client.receive::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(red_cd.SkillId, (1u64 << 28) | 10200);
    assert_eq!(red_cd.Milliseconds, 5000);
    let stage0 = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(stage0.Stage, 0);
    let stage1 = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(stage1.Stage, 1);
    let red_end = client.receive::<S_ACTION_END>().await;
    assert_eq!(red_end.ActionId, stage0.ActionId);
    client.send(redirected).await;
    client.expect(opcode::S_CANNOT_START_SKILL).await;

    // A `change` skill without stages plays its connect skill instead of an empty action.
    let change = C_START_SKILL {
        SkillId: (1u64 << 28) | 10300,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    client.attack(change.clone()).await;
    let changed = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(changed.SkillId, (1u64 << 28) | 10310);
    let changed_end = client.receive::<S_ACTION_END>().await;
    assert_eq!(
        (changed_end.SkillId, changed_end.ActionId),
        (changed.SkillId, changed.ActionId)
    );

    // An evade-redirect opener (Quick Dash 400100 -> 400130 via abnormality 10153150) leaves
    // the first use off cooldown and applies the marker buff; pressing the same hotbar skill
    // again redirects to the follow-up, starts the cooldown on both skills, consumes the buff,
    // and blocks further casts until the cooldown expires.
    let dash = C_START_SKILL {
        SkillId: (1u64 << 28) | 10400,
        ..change
    };
    let dash_follow_up = C_START_SKILL {
        SkillId: (1u64 << 28) | 10430,
        ..dash.clone()
    };
    // The opener only buffs its caster, so it does not prolong the fight.
    client.send(dash.clone()).await;
    let first_dash = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(first_dash.SkillId, dash.SkillId);
    let marker = client.receive::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!(marker.Id, 10153150);
    client.expect(opcode::S_ACTION_END).await;

    client.attack(dash.clone()).await;
    let follow_up_cd = client.receive::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(
        (follow_up_cd.SkillId, follow_up_cd.Milliseconds),
        (dash_follow_up.SkillId, 3000)
    );
    let opener_cd = client.receive::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(
        (opener_cd.SkillId, opener_cd.Milliseconds),
        (dash.SkillId, 3000)
    );
    let second_dash = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(second_dash.SkillId, dash_follow_up.SkillId);
    let marker_end = client.receive::<S_ABNORMALITY_END>().await;
    assert_eq!(marker_end.Id, 10153150);
    client.expect(opcode::S_ACTION_END).await;

    client.send(dash_follow_up).await;
    client.expect(opcode::S_CANNOT_START_SKILL).await;
    client.send(dash).await;
    client.expect(opcode::S_CANNOT_START_SKILL).await;

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let items = store.items(1, Container::Inventory).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!((items[0].template, items[0].amount), (777, 3));
    let journal = store.quest_journal(1).unwrap();
    assert_eq!((journal[0].id, journal[0].step), (3001, 0));
}

#[tokio::test]
async fn loot_bags_drop_motes_that_apply_periodic_recovery_on_pickup() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101,
            "SkillId": 10100,
            "MpCost": 50,
            "CooldownMs": 4000,
            "AttackRange": 300.0,
            "AttackAngle": 360.0,
            "DamageMultiplier": 1.0,
            "StageDurationsMs": [150]
        }]"#,
    )
    .unwrap();
    // MP Replenishment Mote: an `IMMEDIATE` drop whose linked skill applies abnormality 2010.
    std::fs::write(
        temp.path().join("item_use.json"),
        r#"[{"TemplateId": 8002, "Name": "MP Replenishment Mote", "Category": "combat",
            "CombatItemType": "IMMEDIATE", "LinkSkillId": 60080100, "VehicleId": 0,
            "Abnormalities": [2010]}]"#,
    )
    .unwrap();
    // Restores the whole MP bar once, 200 ms after it begins.
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id": 2010, "DurationMs": 200, "IsBuff": true,
            "Ticks": [{"Resource": "Mp", "IntervalMs": 200, "Value": 1.0, "Percent": true}]}]"#,
    )
    .unwrap();
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
            "Name": "Mote Slime",
            "Level": 2,
            "MaxHp": 100,
            "Exp": 10,
            "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    // The configured bag always drops and always picks the mote.
    catalog
        .apply_world_content(
            r#"{"lootBags": [{"id": 1, "items": [
                    {"itemId": 8002, "minAmount": 1, "maxAmount": 1, "weightBp": 10000}]}],
                "npcLoot": [{"npc": {"huntingZoneId": 9, "templateId": 502},
                    "bags": [{"chanceBp": 10000, "bag": 1}]}]}"#,
        )
        .unwrap();
    let (address, _server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mob = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!((mob.HuntingZoneId, mob.TemplateId), (9, 502));

    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16280.0,
            DestY: 1253.0,
            ..Default::default()
        })
        .await;
    let spent = client.receive_next::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!(spent.Diff, -50);
    let drop = client.receive_next::<S_SPAWN_DROPITEM>().await;
    assert_eq!((drop.Item, drop.Amount), (8002, 1));

    client
        .send(C_TRY_LOOT_DROPITEM {
            GameId: drop.GameId,
        })
        .await;
    let looted = client.receive_next::<S_LOOT_DROPITEM>().await;
    assert_eq!((looted.DropId, looted.Success), (drop.GameId, true));
    client.expect(opcode::S_DESPAWN_DROPITEM).await;
    // The mote never enters the bag: its abnormality begins and its tick refills MP.
    let begin = client.receive::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((begin.Id, begin.Duration), (2010, 200));
    // The landed Combo Attack already restored 19 of the 50 MP it cost.
    let refill = client.receive_next::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!((refill.Diff, refill.Current), (31, refill.Max));
    let end = client.receive_next::<S_ABNORMALITY_END>().await;
    assert_eq!(end.Id, 2010);
}

#[tokio::test]
async fn kill_closes_the_old_hunt_before_switching_to_talk_and_keeps_other_hunts() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    for (id, target_count) in [(59903, 1), (3002, 2)] {
        db.lock()
            .accept_quest(
                1,
                QuestStart {
                    id,
                    step: 2,
                    target_count,
                },
            )
            .unwrap();
    }
    std::fs::write(dir.path().join("quests.json"),r#"[
        {"QuestId":59903,"IsMission":true,"Title":"To Protect the Sorrow Tree","Tasks":[
            {"Id":2,"NextId":3,"Kind":2,"Objectives":[{"Targets":[{"HuntingZoneId":827,"TemplateId":5017}],"RequiredCount":1}]},
            {"Id":3,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":827,"TemplateId":222}],"RequiredCount":1}]}]},
        {"QuestId":3002,"IsMission":false,"Tasks":[
            {"Id":2,"Kind":2,"Objectives":[{"Targets":[{"HuntingZoneId":827,"TemplateId":5017}],"RequiredCount":2}]}]}
    ]"#).unwrap();
    std::fs::write(
        dir.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,
        "AttackRange":300.0,"AttackAngle":360.0,"DamageMultiplier":1.0,"StageDurationsMs":[150]}]"#,
    )
    .unwrap();
    let rules = dir.path().join("gameplay.json");
    std::fs::write(&rules,r#"{"Npcs":[{
        "Npc":{"HuntingZoneId":827,"TemplateId":5017},"Name":"Agitated Ghilliedhu","Level":2,"MaxHp":100,"Exp":120,
        "Spawns":[{"ZoneId":5,"X":16280,"Y":1253,"Z":-4410},{"ZoneId":5,"X":17180,"Y":1253,"Z":-4410}]
    }]}"#).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut mobs = [
        client.receive::<S_SPAWN_NPC>().await,
        client.receive::<S_SPAWN_NPC>().await,
    ];
    mobs.sort_by(|a, b| a.X.total_cmp(&b.X));
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.,
            Y: 1253.,
            Z: -4410.,
            DestX: 16280.,
            DestY: 1253.,
            DestZ: -4410.,
            Target: mobs[0].GameId,
            ..Default::default()
        })
        .await;
    assert_eq!(
        client.receive_next::<S_DESPAWN_NPC>().await.GameId,
        mobs[0].GameId
    );
    client.receive::<S_PLAYER_CHANGE_EXP>().await;
    let finished = client.receive::<S_UPDATE_QUEST>().await;
    assert_eq!(
        (finished.Id, finished.DbId, finished.Goals[0].Count),
        (59903, 59903, 1)
    );
    assert!(finished.StepCompleted && finished.Dialogs.is_empty());
    let info = client.receive_next::<S_QUEST_INFO>().await;
    let talk = info.Quests.iter().find(|q| q.Id == 59903).unwrap();
    assert_eq!(talk.Step, 3);
    assert!(talk.Dialogs.iter().all(|d| d.TemplateId != 5017));
    // The other hunt keeps its counters: only the quest whose task changed is resent.
    assert!(info.Quests.iter().all(|q| q.Id != 3002));
    client
        .send(C_SET_TARGET_INFO {
            Target: mobs[1].GameId,
        })
        .await;
    let info = client.receive_next::<S_TARGET_INFO>().await;
    assert_eq!((info.GameId, info.HpRatio), (mobs[1].GameId, 1.0));
    drop(client);
    server.await.unwrap();
}

/// The most HP the data has, ten trillion for barriers and 81 billion for a boss, reaches every
/// packet and the bar whole.
#[tokio::test]
async fn a_boss_with_hp_above_32_bits_shows_and_loses_all_of_it() {
    const MAX: i64 = 9_999_999_827_968;
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    for (name, text) in [
        (
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,
            "AttackRange":300.0,"AttackAngle":360.0,"DamageMultiplier":1.0,"StageDurationsMs":[150]}]"#
                .to_owned(),
        ),
        // A boss whose gauge has 30 bars.
        (
            "npcs.tsv",
            format!("header\n34\t2002\t31\t1\t{MAX}\t1\t0\tBoss\n"),
        ),
        (
            "spawns.tsv",
            "header\n5\t34\t2002\t16300\t1253\t-4410\n".to_owned(),
        ),
    ] {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let boss = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!(boss.MaxHp, MAX);
    client
        .send(C_REQUEST_BOSS_GAGE_INFO {
            GameId: boss.GameId,
        })
        .await;
    let gauge = client.receive_next::<S_BOSS_GAGE_INFO>().await;
    assert_eq!((gauge.CurHp, gauge.MaxHp), (MAX, MAX));
    let bars = client.receive_next::<S_BOSS_GAGE_STACK_INFO>().await;
    assert_eq!(bars.Stack, 30);
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: boss.X,
            DestY: boss.Y,
            DestZ: boss.Z,
            Target: boss.GameId,
            ..Default::default()
        })
        .await;
    let damage = client.receive_next::<S_EACH_SKILL_RESULT>().await.Value;
    assert!(damage > 0);
    let left = MAX - damage;
    let change = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!(
        (change.CurHp, change.MaxHp, change.Diff),
        (left, MAX, -damage)
    );
    let bar = client.receive_next::<S_SHOW_HP>().await;
    assert_eq!((bar.CurHp, bar.MaxHp), (left, MAX));
    let gauge = client.receive_next::<S_BOSS_GAGE_INFO>().await;
    assert_eq!((gauge.CurHp, gauge.MaxHp), (left, MAX));
    drop(client);
    server.await.unwrap();
}
