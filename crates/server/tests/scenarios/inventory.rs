// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use tera_database::Container;

#[tokio::test]
async fn inventory_mutations_persist_and_publish_equipment_to_peers() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    {
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection
            .execute_batch(
                "INSERT INTO inventory_items
             (db_id, character_id, item_id, container, slot, amount, enchant, soulbound)
             VALUES (100, 1, 299001, 0, 0, 1, 2, 1),
                    (101, 1, 299002, 0, 1, 4, 0, 0),
                    (200, 2, 299003, 0, 0, 1, 0, 0);",
            )
            .unwrap();
    }
    put(
        &temp,
        "item_metadata.json",
        r#"{"equipment":{"299001":50},"categories":{"299001":"staff"},"cooldowns":{}}"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    let actor = boris.receive::<S_SPAWN_USER>().await;
    assert_eq!(actor.Weapon, 0);

    alice
        .send(C_SHOW_ITEM_TOOLTIP_EX {
            DbId: 200,
            ..Default::default()
        })
        .await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    alice.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    alice
        .send(C_SHOW_ITEM_TOOLTIP_EX {
            DbId: 100,
            ..Default::default()
        })
        .await;
    let tooltip = alice.receive::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!(
        (tooltip.Id, tooltip.SoulboundName.as_str()),
        (299001, "Alice")
    );

    alice
        .send(C_MOVE_ITEM {
            GameId: actor.GameId,
            FromSlot: 1,
            ToSlot: 0,
            ..Default::default()
        })
        .await;
    let bag = alice.receive::<S_ITEMLIST>().await;
    assert_eq!(
        bag.Items.iter().map(|item| item.DbId).collect::<Vec<_>>(),
        [101, 100]
    );

    alice
        .send(C_APPLY_INVEN_POCKET_SORT {
            Items: vec![InventorySortEntry { DbId: 100, Slot: 0 }],
            ..Default::default()
        })
        .await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    alice.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    alice
        .send(C_APPLY_INVEN_POCKET_SORT {
            Items: vec![
                InventorySortEntry { DbId: 100, Slot: 0 },
                InventorySortEntry { DbId: 101, Slot: 1 },
            ],
            ..Default::default()
        })
        .await;
    let bag = alice.receive::<S_ITEMLIST>().await;
    assert_eq!(
        bag.Items.iter().map(|item| item.DbId).collect::<Vec<_>>(),
        [100, 101]
    );

    alice
        .send(C_USE_ITEM {
            OwnerId: actor.GameId,
            ItemId: 299001,
            DbId: 100,
            ..Default::default()
        })
        .await;
    let expected_ilvl = 54.0 * 1.85 / 6.75;
    assert_eq!(alice.receive::<S_EQUIP_ITEM>().await.ItemDbId, 100);
    assert!((alice.receive::<S_INVEN_USERDATA>().await.ItemLevel - expected_ilvl).abs() < 1e-4);
    alice.expect(opcode::S_ITEMLIST).await;
    let gear = alice.receive::<S_ITEMLIST>().await;
    assert_eq!((gear.Container, gear.Items[0].Slot), (14, 1));
    assert!(
        (alice.receive::<S_USER_ITEMLEVEL_INFO>().await.ItemLevel - expected_ilvl).abs() < 1e-4
    );
    let appearance = alice.receive::<S_USER_EXTERNAL_CHANGE>().await;
    assert_eq!(appearance.Weapon, 299001);
    assert!((alice.receive::<S_PLAYER_STAT_UPDATE>().await.ItemLevel - expected_ilvl).abs() < 1e-4);
    assert_eq!(appearance, boris.receive::<S_USER_EXTERNAL_CHANGE>().await);

    alice
        .send(C_UNEQUIP_ITEM {
            GameId: actor.GameId,
            ProfileSlot: 1,
            InvenSlot: u32::MAX,
            ..Default::default()
        })
        .await;
    assert_eq!(alice.receive::<S_UNEQUIP_ITEM>().await.ItemDbId, 100);
    alice.expect(opcode::S_INVEN_USERDATA).await;
    let unequipped = alice.receive::<S_ITEMLIST>().await;
    assert_eq!(unequipped.Items[0].Slot, 0);
    assert_eq!(
        unequipped.Items[0].BoundToPlayer,
        if unequipped.Items[0].SoulboundStatus != 0 {
            1
        } else {
            0
        }
    );
    assert!(alice.receive::<S_ITEMLIST>().await.Items.is_empty());
    assert_eq!(
        alice.receive::<S_USER_ITEMLEVEL_INFO>().await.ItemLevel,
        0.0
    );
    assert_eq!(alice.receive::<S_USER_EXTERNAL_CHANGE>().await.Weapon, 0);
    assert_eq!(alice.receive::<S_PLAYER_STAT_UPDATE>().await.ItemLevel, 0.0);
    assert_eq!(boris.receive::<S_USER_EXTERNAL_CHANGE>().await.Weapon, 0);

    alice
        .send(C_REQUEST_CONTRACT {
            Type: 26,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    assert_eq!(alice.receive::<S_REQUEST_CONTRACT>().await.Type, 26);
    let empty = alice.receive::<S_VIEW_WARE_EX>().await;
    assert!(empty.Items.is_empty());
    assert_eq!(
        (empty.Container, empty.NumUsedSlots, empty.MaxUsedSlot),
        (1, 0, 0)
    );
    assert_eq!(empty.encode().unwrap().len(), 46);
    alice
        .send(C_PUT_WARE_ITEM {
            GameId: actor.GameId,
            FromSlot: 0,
            DbId: 100,
            Offset: 7,
            ..Default::default()
        })
        .await;
    assert_eq!(alice.receive::<S_ITEMLIST>().await.Items[0].DbId, 101);
    let vault = alice.receive::<S_VIEW_WARE_EX>().await;
    assert_eq!(
        (vault.Container, vault.Offset, vault.Items[0].DbId),
        (1, 7, 100)
    );
    alice
        .send(C_VIEW_WARE {
            GameId: actor.GameId,
            Type: 1,
            Offset: 72,
        })
        .await;
    assert_eq!(alice.receive::<S_VIEW_WARE_EX>().await.Offset, 72);

    // Invalid amounts must leave the stack untouched and send no inventory refresh.
    for amount in [0, 5] {
        alice
            .send(C_DEL_ITEM {
                GameId: actor.GameId,
                Slot: 1,
                Amount: amount,
                ..Default::default()
            })
            .await;
        ping(&mut alice).await;
    }

    alice
        .send(C_DEL_ITEM {
            GameId: actor.GameId,
            Slot: 1,
            Amount: 2,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_INVEN_USERDATA).await;
    assert_eq!(alice.receive::<S_ITEMLIST>().await.Items[0].Amount, 2);
    alice.expect(opcode::S_ITEMLIST).await;
    drop(alice);
    boris.expect(opcode::S_DESPAWN_USER).await;

    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    boris.expect(opcode::S_SPAWN_USER).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 26,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    alice.expect(opcode::S_REQUEST_CONTRACT).await;
    alice.expect(opcode::S_VIEW_WARE_EX).await;
    alice
        .send(C_GET_WARE_ITEM {
            GameId: actor.GameId,
            FromSlot: 0,
            DbId: 100,
            ItemId: vault.Items[0].Id as u32,
            Amount: vault.Items[0].Amount,
            ToPocket: -1,
            ..Default::default()
        })
        .await;
    let bag = alice.receive::<S_ITEMLIST>().await;
    assert_eq!((bag.Items[0].DbId, bag.Items[1].Amount), (100, 2));
    assert!(alice.receive::<S_VIEW_WARE_EX>().await.Items.is_empty());
    drop(alice);
    boris.expect(opcode::S_DESPAWN_USER).await;
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn potions_consume_owned_stacks_persist_vitals_and_enforce_session_cooldown() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = test_store(&database);
    {
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection
            .execute_batch(
                "UPDATE characters SET hp=1000,mp=100 WHERE id=1;
                 INSERT INTO inventory_items (db_id,character_id,item_id,slot,amount)
                 VALUES (100,1,6550,0,2),(101,1,6560,1,1),(102,1,6552,2,1),(200,2,6550,0,1);",
            )
            .unwrap();
    }
    // Minor Recovery Potable heals through its linked skill's HpDiff; the Minor Replenishment
    // Potable restores MpDiff plus a caster-only bonus that a Warrior does not receive.
    put(
        &temp,
        "item_use.json",
        r#"[{"TemplateId":6550,"Category":"combat","HpDiff":2500},
            {"TemplateId":6552,"Category":"combat","HpDiff":2500},
            {"TemplateId":6560,"Category":"combat","MpDiff":205,"MpBonus":164,"MpBonusClasses":[4]}]"#,
    );
    put(&temp, "equipment_stats.json", "[]");
    put(
        &temp,
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{"6550":10,"6552":10,"6560":10},
            "cooldown_groups":{"6550":66,"6552":66,"6560":67}}"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let use_potion = |item, id| C_USE_ITEM {
        ItemId: item,
        DbId: id,
        ..Default::default()
    };
    alice.send(use_potion(6550, 200)).await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    alice.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    alice.send(use_potion(6550, 100)).await;
    let hp = alice.receive::<S_CREATURE_CHANGE_HP>().await;
    let max_hp = tera_database::class_max_vitals(0, 1).0;
    let healed = (1000 + 2500).min(max_hp);
    assert_eq!(
        (hp.CurHp, hp.MaxHp, hp.Diff),
        (healed, max_hp, healed - 1000)
    );
    alice.expect(opcode::S_PLAYER_CHANGE_MP).await;
    assert_eq!(alice.receive::<S_START_COOLTIME_ITEM>().await.Cooldown, 10);
    alice.expect(opcode::S_INVEN_USERDATA).await;
    assert_eq!(alice.receive::<S_ITEMLIST>().await.Items[0].Amount, 1);
    alice.expect(opcode::S_ITEMLIST).await;
    alice.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    alice.send(use_potion(6550, 100)).await;
    alice.send(use_potion(6552, 102)).await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    alice.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    alice.send(use_potion(6560, 101)).await;
    let mp = alice.receive::<S_PLAYER_CHANGE_MP>().await;
    let max_mp = tera_database::class_max_vitals(0, 1).1;
    let restored = (100 + 205).min(max_mp);
    assert_eq!(
        (mp.Current, mp.Max, mp.Diff),
        (restored, max_mp, restored - 100)
    );
    alice.expect(opcode::S_START_COOLTIME_ITEM).await;
    alice.expect(opcode::S_INVEN_USERDATA).await;
    let bag = alice.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Items.len(), 2);
    assert_eq!((bag.Items[0].DbId, bag.Items[0].Amount), (100, 1));
    assert_eq!((bag.Items[1].DbId, bag.Items[1].Amount), (102, 1));
    alice.expect(opcode::S_ITEMLIST).await;
    alice.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    drop(alice);
    server.await.unwrap();
    let connection = rusqlite::Connection::open(&database).unwrap();
    let saved: (i64, i32) = connection
        .query_row("SELECT hp,mp FROM characters WHERE id=1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(saved, (healed, restored));
}

#[tokio::test]
async fn catalog_consumable_restores_both_pools_and_uses_configured_cooldown() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = test_store(&database);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4014,
                step: 1,
                target_count: 2,
            },
        )
        .unwrap();
    {
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection
            .execute_batch(
                "UPDATE characters SET hp=1000,mp=100 WHERE id=1;
                 INSERT INTO inventory_items (db_id,character_id,item_id,slot,amount)
                 VALUES (100,1,7000,0,2);",
            )
            .unwrap();
    }
    put(
        &temp,
        "item_use.json",
        r#"[{"TemplateId":7000,"Category":"cooking","HpDiff":300,"MpDiff":50}]"#,
    );
    put(
        &temp,
        "equipment_stats.json",
        r#"[{"ItemId":7000,"ItemLevel":0,"CoolTimeSec":25}]"#,
    );
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":4014,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":14,"Objectives":[{"ItemId":7000,"RequiredCount":2}]}
        ]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let request = C_USE_ITEM {
        ItemId: 7000,
        DbId: 100,
        ..Default::default()
    };
    alice.send(request.clone()).await;
    let max_hp = tera_database::class_max_vitals(0, 1).0;
    assert_eq!(
        alice.receive::<S_CREATURE_CHANGE_HP>().await.CurHp,
        (1000 + 300).min(max_hp)
    );
    let max_mp = tera_database::class_max_vitals(0, 1).1;
    assert_eq!(
        alice.receive::<S_PLAYER_CHANGE_MP>().await.Current,
        (100 + 50).min(max_mp)
    );
    assert_eq!(alice.receive::<S_START_COOLTIME_ITEM>().await.Cooldown, 25);
    alice.expect(opcode::S_INVEN_USERDATA).await;
    assert_eq!(alice.receive::<S_ITEMLIST>().await.Items[0].Amount, 1);
    alice.expect(opcode::S_ITEMLIST).await;
    alice.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    // The condition counts once; the task stays, so only the counter is updated.
    alice.expect(opcode::S_UPDATE_QUEST).await;
    alice.send(request).await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    alice.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    drop(alice);
    server.await.unwrap();
    let store = Store::open(&database).unwrap();
    let quest = &store.quest_journal(1).unwrap()[0];
    assert_eq!((quest.step, quest.progress), (1, 1));
}

#[tokio::test]
async fn enchanting_and_wearing_sets_change_the_stat_update() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (100,1,299001,14,1,1,2),(101,1,299002,0,0,1,0),(102,1,94101,0,1,16,0);",
        )
        .unwrap();
    let write = |name: &str, text: &str| put(&temp, name, text);
    // The staff has 3 power of its own, 20 more from +3 and 40 from +4; staff and ring are
    // two pieces of a set that adds 5 endurance, and 50 for a third piece.
    write(
        "item_metadata.json",
        r#"{"equipment":{"299001":50,"299002":50},"cooldowns":{},
            "categories":{"299001":"staff","299002":"ring"},"passivities":{"299001":[1]},
            "enchant_rows":{"299001":10100},"enchant_limits":{"10100":12},
            "enchant_profiles":{"299001":70000},"equipment_sets":{"299001":7,"299002":7}}"#,
    );
    write(
        "enchant_profiles.json",
        r#"[{"Id":70000,"Effects":[{"Step":3,"PassivityId":2},{"Step":4,"PassivityId":3}]}]"#,
    );
    write(
        "equipment_sets.json",
        r#"[{"Id":7,"Effects":[{"Pieces":2,"Passivities":[4]},{"Pieces":3,"Passivities":[5]}]}]"#,
    );
    write(
        "passivities.json",
        r#"[{"Id":1,"Type":3,"Method":2,"Value":3,"Condition":0},
            {"Id":2,"Type":3,"Method":2,"Value":20,"Condition":0},
            {"Id":3,"Type":3,"Method":2,"Value":40,"Condition":0},
            {"Id":4,"Type":4,"Method":2,"Value":5,"Condition":0},
            {"Id":5,"Type":4,"Method":2,"Value":50,"Condition":0}]"#,
    );
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let bonuses = |stats: &S_PLAYER_STAT_UPDATE| (stats.PowerBonus, stats.EnduranceBonus);
    assert_eq!(bonuses(&alice.stats), (3, 0));

    // +3 adds its effect; +4 adds another and keeps the first.
    for expected in [(23, 0), (63, 0)] {
        let stats = super::enchanting::enchant_worn_weapon(&mut alice, 100, 299001).await;
        assert_eq!(bonuses(&stats), expected);
    }

    // The second piece completes the pair, and taking the staff off ends everything.
    alice
        .send(C_USE_ITEM {
            OwnerId: player_game_id(1),
            ItemId: 299002,
            DbId: 101,
            ..Default::default()
        })
        .await;
    let stats = alice.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(bonuses(&stats), (63, 5));
    alice
        .send(C_UNEQUIP_ITEM {
            GameId: player_game_id(1),
            ProfileSlot: 1,
            InvenSlot: u32::MAX,
            ..Default::default()
        })
        .await;
    let stats = alice.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(bonuses(&stats), (0, 0));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn gear_reaches_the_stat_update_and_damage_by_its_authored_rates() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (100,1,299001,14,1,1,2),(101,1,299002,14,3,1,0),(102,1,94101,0,1,8,0);",
        )
        .unwrap();
    let write = |name: &str, text: &str| put(&temp, name, text);
    write(
        "equipment_stats.json",
        r#"[{"ItemId":299001,"MinAtk":899,"MaxAtk":999,"Impact":500,"PhysicalAttack":20003,"ItemLevel":50},
            {"ItemId":299002,"Defense":100,"PhysicalDefence":500,"MagicalDefence":300,"ItemLevel":50}]"#,
    );
    write(
        "item_metadata.json",
        r#"{"equipment":{"299001":50,"299002":50},"cooldowns":{},
            "categories":{"299001":"dual","299002":"bodyLeather"},
            "enchant_rows":{"299001":10100},"enchant_limits":{"10100":12},
            "enchant_profiles":{"299001":70000}}"#,
    );
    write(
        "enchant_profiles.json",
        r#"[{"Id":70000,"Rates":[{"Stat":"Attack","Rate":1.03},{"Stat":"PhysicalAttack","Rate":1.05},
            {"Stat":"PhysicalAttack","Step":3,"Rate":1.1}]}]"#,
    );
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
             "PhysicalFactor":1.0,"MagicalFactor":1.0,"StageDurationsMs":[100],
             "Impacts":[{"DelayMs":0,"Power":10.0,"Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]}]"#,
    );
    write(
        "npcs.tsv",
        "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t100\t1\n",
    );
    write("spawns.tsv", "header\n5\t9\t92\t16300\t1253\t-4410\n");
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let attack = |stats: &S_PLAYER_STAT_UPDATE| {
        (
            [stats.AttackMin, stats.AttackMax],
            [stats.AttackPhysicalMin, stats.AttackPhysicalMax],
            stats.AttackMagicalMax,
        )
    };
    // +2: (1 + 952) and (1 + 1,058) x 3 x 1.58; 20,003 x 1.1.
    assert_eq!(attack(&alice.stats), ([4517, 5019], [22_003, 22_003], 0));
    // (1 + 100 + 1) x 1.3.
    assert_eq!(
        [
            alice.stats.Defense,
            alice.stats.DefensePhysical,
            alice.stats.DefenseMagical
        ],
        [132, 500, 300]
    );
    // The factors belong to the class, whatever the gear's impact.
    assert_eq!(
        (alice.stats.ImpactFactor, alice.stats.BalanceFactor),
        (40, 60)
    );

    let target = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    // +3: attack gains another 3%, physical attack the 10% authored for this step.
    let stats = super::enchanting::enchant_worn_weapon(&mut alice, 100, 299001).await;
    assert_eq!(attack(&stats), ([4645, 5161], [24_003, 24_003], 0));

    alice
        .send(C_START_SKILL {
            SkillId: (1 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16300.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            Target: target,
            ..Default::default()
        })
        .await;
    // Attack 980 to 1,089 x 3 x 1.58 x 10 / 100 defence, raised by 24,003 / 100,000, times 1.2
    // against ordinary monsters and 1.44 at this level.
    let hit = alice.receive_next::<S_EACH_SKILL_RESULT>().await;
    let (low, high) = if hit.Crit {
        (1_797, 1_998)
    } else {
        (995, 1_106)
    };
    assert!((low..=high).contains(&hit.Value), "{}", hit.Value);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn only_fitting_items_come_onto_the_paperdoll() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    // Alice is a human male warrior of level 1.
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,299001,14,1,1),(101,1,299002,0,0,1),(102,1,299003,0,1,5),
                    (103,1,299004,0,2,1),(104,1,299005,0,3,1),(105,1,299006,0,4,1),
                    (106,1,299007,0,5,1),(107,1,299008,0,6,1),(108,1,299008,0,7,1),
                    (109,1,299009,0,8,1),(110,1,299010,0,9,2);",
        )
        .unwrap();
    put(
        &temp,
        "item_metadata.json",
        r#"{"equipment":{},"cooldowns":{},
            "categories":{"299001":"dual","299002":"custom","299003":"combat","299004":"lance",
                "299005":"bodyLeather","299006":"style_body","299007":"dual","299008":"ring",
                "299009":"dual","299010":"dual"},
            "wearers":{"299001":[1,0,0,0],"299004":[2,0,0,0],"299005":[1,2,0,0],
                "299006":[0,1,2,0],"299007":[1,0,0,2],"299009":[1,1,1,1]}}"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let place = |id: i64| {
        let item = db.lock().item(1, id).unwrap().unwrap();
        (item.position.container as u32, item.position.slot)
    };
    let drag = |from: (u32, u32), to: (u32, u32)| C_MOVE_ITEM {
        GameId: player_game_id(1),
        FromContainer: from.0,
        FromSlot: from.1,
        ToContainer: to.0,
        ToSlot: to.1,
        ..Default::default()
    };
    // A crystal, a potion and a stack of weapons change nothing, whatever slot they name.
    for slot in [0, 1, 9] {
        for to in [0, 1, 3, 8] {
            alice.send(drag((0, slot), (14, to))).await;
        }
    }
    ping(&mut alice).await;
    assert_eq!(
        [100, 101, 102, 110].map(place),
        [(14, 1), (0, 0), (0, 1), (0, 9)]
    );
    // Other classes, races, levels and genders, by dragging and by using.
    for (slot, db_id, item, refusal) in [
        (2, 103, 299004, "SMT_BATTLE_USE_ITEM_DISABLE_CLASS"),
        (3, 104, 299005, "SMT_BATTLE_USE_ITEM_DISABLE_RACE"),
        (4, 105, 299006, "SMT_CANNOT_USE_CHANGE_GENDER_ITEM"),
        (5, 106, 299007, "SMT_BATTLE_WEAR_ITEM_DISABLE_LEVEL"),
    ] {
        let name = format!("@item:{item}");
        let refusal = tera_protocol::sysmsg::format(refusal, &[("ItemName", &name)]);
        alice.send(drag((0, slot), (14, 1))).await;
        let message = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        assert_eq!(message, refusal);
        alice
            .send(C_USE_ITEM {
                ItemId: item,
                DbId: db_id,
                ..Default::default()
            })
            .await;
        let message = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        assert_eq!(message, refusal);
        assert_eq!(place(db_id as i64), (0, slot));
    }
    // A weapon goes to its own slot, also when it is dropped on another one.
    alice.send(drag((0, 8), (14, 3))).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!([109, 100].map(place), [(14, 1), (0, 8)]);
    // Rings: the slot the player names, then the free one, and back between the two.
    alice.send(drag((0, 6), (14, 9))).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    alice.send(drag((0, 7), (14, 0))).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!([107, 108].map(place), [(14, 9), (14, 8)]);
    alice.send(drag((14, 9), (14, 8))).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!([107, 108].map(place), [(14, 8), (14, 9)]);
    // A weapon dropped on a potion comes off; the potion does not take its place.
    alice.send(drag((14, 1), (0, 1))).await;
    alice.receive_next::<S_UNEQUIP_ITEM>().await;
    assert_eq!([109, 102].map(place), [(0, 6), (0, 1)]);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn unique_rings_full_bags_and_odd_categories() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    // A mask of category `magical`, two copies of a unique ring, three weapons (one for level
    // 50), one more in slot 0 from an older version, and potions in the rest of the bag.
    let mut rows = String::from(
        "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
         VALUES (100,1,299001,0,0,1),(101,1,299002,0,1,1),(102,1,299002,0,2,1),
                (103,1,299003,14,1,1),(104,1,299003,0,3,1),(105,1,299004,0,4,1),
                (106,1,299003,14,0,1)",
    );
    for slot in 5..72 {
        rows.push_str(&format!(",({},1,299005,0,{slot},1)", 200 + slot));
    }
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(&rows)
        .unwrap();
    put(
        &temp,
        "equipment_stats.json",
        r#"[{"ItemId":299003,"MinAtk":100,"MaxAtk":100,"Defense":0,"Impact":0,"Balance":0,"ItemLevel":50}]"#,
    );
    put(
        &temp,
        "item_metadata.json",
        r#"{"equipment":{},"cooldowns":{},"slots":{"299001":15},"unique":[299002],
            "categories":{"299001":"magical","299002":"ring","299003":"dual","299004":"dual",
                "299005":"combat"},
            "wearers":{"299004":[0,0,0,50]}}"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let place = |id: i64| {
        let item = db.lock().item(1, id).unwrap().unwrap();
        (item.position.container as u32, item.position.slot)
    };
    let drag = |from: (u32, u32), to: (u32, u32)| C_MOVE_ITEM {
        GameId: player_game_id(1),
        FromContainer: from.0,
        FromSlot: from.1,
        ToContainer: to.0,
        ToSlot: to.1,
        ..Default::default()
    };
    let text = |name: &str| tera_protocol::sysmsg::format(name, &[]);
    // Of the two weapons only the one in the weapon slot counts: (1 + 100) x 3 x 1.58.
    assert_eq!(alice.stats.AttackMax, 478);

    // The bag is full: a worn item changes places with one that fits instead of it, and with
    // nothing else.
    for to in [5, 4, 0, 99] {
        alice.send(drag((14, 1), (0, to))).await;
        let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        assert_eq!(refused, text("SMT_INVEN_FULL"), "onto {to}");
    }
    assert_eq!(place(103), (14, 1));
    alice.send(drag((14, 1), (0, 3))).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!([103, 104].map(place), [(0, 3), (14, 1)]);

    // The equipment part decides, not the category, whatever slot the player names.
    alice.send(drag((0, 0), (14, 14))).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!(place(100), (14, 15));

    // One unique ring, in either slot.
    alice.send(drag((0, 1), (14, 8))).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    let refusal = tera_protocol::sysmsg::format(
        "SMT_ALREADY_EQUIP_UNIQUE_ITEM",
        &[("ItemName", "@item:299002")],
    );
    for to in [9, 8, 0] {
        alice.send(drag((0, 2), (14, to))).await;
        let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        assert_eq!(refused, refusal);
    }
    alice.send(drag((14, 8), (14, 9))).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!([101, 102].map(place), [(14, 9), (0, 2)]);

    // The dead change nothing.
    alice
        .send(C_CHAT {
            Message: "/@killme".into(),
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    alice.expect(opcode::S_CHAT).await;
    alice.send(drag((14, 9), (0, 0))).await;
    alice.send(drag((0, 3), (14, 1))).await;
    ping(&mut alice).await;
    assert_eq!([101, 104].map(place), [(14, 9), (14, 1)]);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn an_item_keeps_its_state_and_refuses_ways_that_would_lose_it() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,299001,0,0,1),(101,1,19698,0,1,1);
             UPDATE inventory_items SET soulbound=1 WHERE db_id=101;",
        )
        .unwrap();
    let crystal = tera_database::Crystal {
        socket: 1,
        item: 299002,
        bound: false,
    };
    let state = tera_database::ItemState {
        crystals: vec![crystal],
        options: [vec![7], vec![8]],
        ..Default::default()
    };
    for id in [100, 101] {
        assert!(db.lock().set_item_state(1, id, &state).unwrap());
    }
    put(
        &temp,
        "item_metadata.json",
        r#"{"equipment":{},"cooldowns":{},"categories":{"299001":"dual"}}"#,
    );
    put(
        &temp,
        "gameplay.json",
        r#"{"Storefronts":[{"Name":"Supplies","ZoneId":5,"Position":[16260.0,1253.0,-4410.0],
            "Radius":250.0,"Offers":[{"ItemId":299001,"SellPrice":40}]}]}"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let open = |kind| C_REQUEST_CONTRACT {
        Type: kind,
        ..Default::default()
    };
    let message = |name: &str| tera_protocol::sysmsg::format(name, &[]);

    // The merchant refuses it: its crystal would be lost.
    alice.send(open(9)).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    alice.receive_next::<S_STORE_BASKET>().await;
    alice
        .send(C_STORE_SELL_ADD_BASKET {
            Items: vec![SellBasketItem {
                ItemId: 299001,
                Amount: 1,
                Pocket: 0,
                Slot: 0,
            }],
            GameId: player_game_id(1),
            ContractId: contract.Id,
        })
        .await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_YOU_MUST_DETACH_CRYSTAL"));
    // Mail takes it as this instance, but not the bound one.
    alice.send(open(8)).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    alice
        .send(C_SET_SEND_PARCEL_TYPE {
            ContractId: contract.Id,
            Type: 1,
        })
        .await;
    alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await;
    for (id, item, taken) in [(100, 299001, true), (101, 19698, false)] {
        alice
            .send(C_SET_SEND_PARCEL_ITEM {
                ContractId: contract.Id,
                DbId: id,
                ItemId: item,
                Amount: 1,
            })
            .await;
        let answer = alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await;
        assert_eq!((answer.Success, answer.DbId), (taken, id as i64));
    }
    alice
        .send(C_CANCEL_CONTRACT {
            Type: 8,
            Id: contract.Id,
        })
        .await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    // Gear evolves only without crystals.
    alice.send(open(89)).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    alice
        .send(C_REGISTER_EVOLUTION_ITEM {
            ContractId: contract.Id,
            DbId: 101,
            ItemId: 19698,
        })
        .await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_YOU_MUST_DETACH_CRYSTAL"));

    // On, off, into the bank and back, and through a new login.
    alice
        .send(C_USE_ITEM {
            ItemId: 299001,
            DbId: 100,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    alice
        .send(C_UNEQUIP_ITEM {
            GameId: player_game_id(1),
            ProfileSlot: 1,
            InvenSlot: 0,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_UNEQUIP_ITEM>().await;
    alice.send(open(26)).await;
    alice.receive_next::<S_VIEW_WARE_EX>().await;
    alice
        .send(C_PUT_WARE_ITEM {
            ItemId: 299001,
            DbId: 100,
            Amount: 1,
            ToSlot: 3,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_VIEW_WARE_EX>().await;
    alice
        .send(C_GET_WARE_ITEM {
            FromSlot: 3,
            DbId: 100,
            Amount: 1,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_VIEW_WARE_EX>().await;
    drop(alice);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alice = TestClient::connect(address, "first", 1).await;
    drop(alice);
    server.await.unwrap();
    let store = db.lock();
    for id in [100, 101] {
        let item = store.item(1, id).unwrap().unwrap();
        assert_eq!(item.state, state);
        assert!(item.position.container == tera_database::Container::Inventory);
    }
    assert_eq!(store.money(1).unwrap(), 100_000);
}

#[tokio::test]
async fn accessories_have_the_client_slots_and_swapped_belts_are_corrected() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    // Belt 1 and brooch 2 were stored in each other's slot, and so was the saved preset.
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (101,1,1,14,20,1),(102,1,2,14,19,1),(103,1,3,0,0,1),(104,1,4,0,1,1),
                    (105,1,5,0,2,1),(106,1,6,0,3,1);
             INSERT INTO equipment_presets (owner,preset,slot,instance)
             VALUES (1,1,20,101),(1,1,19,102);",
        )
        .unwrap();
    put(
        &temp,
        "item_metadata.json",
        r#"{"equipment":{"1":50,"2":50,"3":50,"4":50,"5":50,"6":50},"cooldowns":{},
            "categories":{"1":"belt","2":"brooch","3":"accessoryHair","4":"accessoryFace",
                          "5":"holyThing","6":"relic"}}"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    for (item, db_id) in [(3, 103), (4, 104), (5, 105), (6, 106)] {
        alice
            .send(C_USE_ITEM {
                ItemId: item,
                DbId: db_id,
                ..Default::default()
            })
            .await;
        alice.receive_next::<S_EQUIP_ITEM>().await;
    }
    alice
        .send(C_SHOW_ITEMLIST {
            Container: 14,
            ..Default::default()
        })
        .await;
    let worn = loop {
        let list = alice.receive_next::<S_ITEMLIST>().await;
        if list.Open {
            break list;
        }
    };
    assert_eq!(
        worn.Items
            .iter()
            .map(|item| (item.Id, item.Slot))
            .collect::<Vec<_>>(),
        [(3, 12), (4, 13), (1, 19), (2, 20), (5, 22), (6, 23)]
    );
    drop(alice);
    server.await.unwrap();
    let preset: Vec<(i64, u32)> = rusqlite::Connection::open(&database)
        .unwrap()
        .prepare("SELECT instance,slot FROM equipment_presets ORDER BY slot")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(preset, [(101, 19), (102, 20)]);
}

#[tokio::test]
async fn warehouse_contract_transfers_sort_and_reject_stale_requests() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("vault.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .exchange(1, &[(800, 8), (500, 3)], 0)
        .unwrap()
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let deposit = |money| C_PUT_WARE_ITEM {
        Money: money,
        FromPocket: -1,
        FromSlot: -1,
        ItemId: u32::MAX,
        ..Default::default()
    };
    alice.send(deposit(100)).await;
    ping(&mut alice).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 26,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    let contract = alice.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(alice.receive::<S_VIEW_WARE_EX>().await.Money, 0);
    alice.send(deposit(-1)).await;
    alice.send(deposit(100001)).await;
    alice
        .send(C_PUT_WARE_ITEM {
            Container: 9,
            ..deposit(100)
        })
        .await;
    alice
        .send(C_PUT_WARE_ITEM {
            GameId: u64::MAX,
            ..deposit(100)
        })
        .await;
    alice
        .send(C_PUT_WARE_ITEM {
            Amount: 1,
            ..deposit(100)
        })
        .await;
    alice
        .send(C_PUT_WARE_ITEM {
            ItemId: 800,
            ..deposit(100)
        })
        .await;
    alice
        .send(C_PUT_WARE_ITEM {
            DbId: 1,
            ..deposit(100)
        })
        .await;
    ping(&mut alice).await;
    alice.send(deposit(750)).await;
    let bag = alice.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Money, 99250);
    assert_eq!(alice.receive::<S_VIEW_WARE_EX>().await.Money, 750);
    let withdraw = |money| C_GET_WARE_ITEM {
        Money: money,
        FromSlot: -1,
        DbId: u64::MAX,
        Amount: -1,
        ..Default::default()
    };
    assert_eq!(withdraw(250).encode().unwrap().len(), 64);
    alice
        .send(C_GET_WARE_ITEM {
            ItemId: 800,
            ..withdraw(100)
        })
        .await;
    alice.send(withdraw(751)).await;
    ping(&mut alice).await;
    alice.send(withdraw(250)).await;
    assert_eq!(alice.receive::<S_ITEMLIST>().await.Money, 99500);
    assert_eq!(alice.receive::<S_VIEW_WARE_EX>().await.Money, 500);
    let put = |amount| C_PUT_WARE_ITEM {
        ItemId: 800,
        DbId: bag.Items[0].DbId,
        Amount: amount,
        ToSlot: 5,
        ..Default::default()
    };
    alice.send(put(9)).await;
    alice
        .send(C_PUT_WARE_ITEM {
            ItemId: 501,
            ..put(3)
        })
        .await;
    alice
        .send(C_PUT_WARE_ITEM {
            ToSlot: 72,
            ..put(3)
        })
        .await;
    ping(&mut alice).await;
    alice.send(put(3)).await;
    assert_eq!(alice.receive::<S_ITEMLIST>().await.Items[0].Amount, 5);
    let vault = alice.receive::<S_VIEW_WARE_EX>().await;
    let split = vault.Items[0].DbId;
    assert_eq!((vault.NumUsedSlots, vault.MaxUsedSlot), (1, 5));
    assert_eq!(
        (vault.Items[0].Container, vault.Items[0].AmountTotal),
        (1, 3)
    );
    assert_ne!(split, bag.Items[0].DbId);
    assert_eq!((vault.Items[0].Slot, vault.Items[0].Amount), (5, 3));
    alice
        .send(C_PUT_WARE_ITEM {
            FromSlot: 1,
            ToSlot: 2,
            Amount: 3,
            ItemId: 500,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_ITEMLIST).await;
    alice.expect(opcode::S_VIEW_WARE_EX).await;
    let relocate = |id, from, to| C_MOVE_WARE_POS {
        DbId: id,
        FromSlot: from,
        ToSlot: to,
        ..Default::default()
    };
    alice.send(relocate(split, 5, 29)).await;
    let relocated = alice.receive::<S_VIEW_WARE_EX>().await;
    assert_eq!(
        (relocated.Items[1].Slot, relocated.Items[1].DbId),
        (29, split)
    );
    alice.send(relocate(split, 2, 29)).await;
    alice.send(relocate(0, 29, 2)).await;
    ping(&mut alice).await;
    alice
        .send(C_MOVE_WARE_POS {
            DbId: split,
            FromSlot: 29,
            ToSlot: 2,
            ..Default::default()
        })
        .await;
    let moved = alice.receive::<S_VIEW_WARE_EX>().await;
    assert_eq!((moved.Items[0].DbId, moved.Items[1].Slot), (split, 29));
    alice
        .send(C_WAREHOUSE_AUTO_SORT {
            Unk1: 1,
            ..Default::default()
        })
        .await;
    ping(&mut alice).await;
    alice
        .send(C_WAREHOUSE_AUTO_SORT {
            PageSize: 73,
            ..Default::default()
        })
        .await;
    ping(&mut alice).await;
    alice
        .send(C_WAREHOUSE_AUTO_SORT {
            PageSize: 72,
            ..Default::default()
        })
        .await;
    let sorted = alice.receive::<S_VIEW_WARE_EX>().await;
    assert_eq!((sorted.Items[0].Slot, sorted.Items[0].Id), (0, 500));
    assert_eq!((sorted.Items[1].Slot, sorted.Items[1].DbId), (1, split));
    let take = |slot| C_GET_WARE_ITEM {
        FromSlot: slot,
        DbId: split,
        ItemId: 800,
        Amount: 2,
        ToSlot: 0,
        ..Default::default()
    };
    let stock: Vec<_> = (1..db.lock().container_slots(1, Container::Inventory).unwrap())
        .map(|slot| (100 + slot, 1))
        .collect();
    db.lock().exchange(1, &stock, 0).unwrap().unwrap();
    // Nothing in the bag that this could join.
    alice
        .send(C_GET_WARE_ITEM {
            ToSlot: -1,
            ToPocket: -1,
            DbId: sorted.Items[0].DbId,
            ItemId: 500,
            Amount: 1,
            ..take(0)
        })
        .await;
    assert_eq!(
        alice.receive::<S_SYSTEM_MESSAGE>().await.Message,
        format!("@{}", tera_protocol::sysmsg::id("SMT_INVEN_FULL").unwrap())
    );
    assert_eq!(db.lock().items(1, Container::Vault).unwrap()[1].amount, 3);
    alice.send(take(0)).await;
    alice
        .send(C_GET_WARE_ITEM {
            ItemId: 501,
            ..take(1)
        })
        .await;
    ping(&mut alice).await;
    alice.send(take(1)).await;
    let updated = alice.receive::<S_ITEMLIST>().await;
    assert_eq!(
        (updated.Items[0].DbId, updated.Items[0].Amount),
        (bag.Items[0].DbId, 7)
    );
    assert_eq!(alice.receive::<S_VIEW_WARE_EX>().await.Items[1].Amount, 1);
    alice
        .send(C_PUT_WARE_ITEM {
            ToSlot: 0,
            ..put(7)
        })
        .await;
    let after = alice.receive::<S_ITEMLIST>().await;
    assert!(
        !after
            .Items
            .iter()
            .any(|item| item.DbId == bag.Items[0].DbId)
    );
    let deposited = alice.receive::<S_VIEW_WARE_EX>().await;
    assert_eq!(deposited.Items[0].DbId, sorted.Items[0].DbId);
    // The client names the first slot, where something else lies: it joins its own kind.
    let joined = &deposited.Items[1];
    assert_eq!((joined.Slot, joined.DbId, joined.Amount), (1, split, 8));
    assert_eq!(deposited.Items.len(), 2);
    alice
        .send(C_CANCEL_CONTRACT {
            Type: 26,
            Id: contract.Id,
        })
        .await;
    alice.expect(opcode::S_CANCEL_CONTRACT).await;
    alice.send(withdraw(500)).await;
    ping(&mut alice).await;
    drop(alice);
    server.await.unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.vault_money(1).unwrap(), 500);
    assert_eq!(store.money(1).unwrap(), 99500);
    assert_eq!(store.vault_money(2).unwrap(), 0);
    assert_eq!(store.money(2).unwrap(), 100000);
}

#[tokio::test]
async fn a_dead_character_cannot_use_a_potion() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = test_store(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,slot,amount)
             VALUES (100,1,6550,0,2);",
        )
        .unwrap();
    put(
        &temp,
        "item_use.json",
        r#"[{"TemplateId":6550,"Category":"combat","HpDiff":2500}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client
        .send(C_CHAT {
            Channel: 0,
            Message: "/@killme".into(),
        })
        .await;
    client.receive_next::<S_SHOW_DEAD_UI>().await;
    client.expect(opcode::S_CHAT).await;
    client
        .send(C_USE_ITEM {
            ItemId: 6550,
            DbId: 100,
            ..Default::default()
        })
        .await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    let left: i32 = rusqlite::Connection::open(&database)
        .unwrap()
        .query_row(
            "SELECT amount FROM inventory_items WHERE db_id = 100",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 2);
    drop(client);
    server.await.unwrap();
}

/// The client shows no tooltip for goods, links and rewards before this answer comes.
#[tokio::test]
async fn an_item_nobody_owns_is_described_by_its_kind() {
    const STAFF: u32 = 299_001;
    const ENIGMATIC: u32 = 299_002;
    const FOR_A_DAY: u32 = 299_003;
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    file(
        "item_metadata.json",
        r#"{"equipment":{},"cooldowns":{},"lifetimes":{"299003":1440},
            "categories":{"299001":"staff","299002":"bodymail"},
            "unidentified":{"299001":4,"299002":3},"option_pools":{"299002":[1]}}"#,
    );
    file(
        "passivity_pools.json",
        r#"[{"Id":1,"Passivities":[11,12]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let about = |item: u32| C_REQUEST_NONDB_ITEM_INFO {
        ItemId: item,
        ..Default::default()
    };
    let none = S_REPLY_NONDB_ITEM_INFO::default();
    // A kind that does not exist gets an answer too.
    for (item, grade, left) in [
        (STAFF, 0, -2),
        (ENIGMATIC, 3, -2),
        (FOR_A_DAY, 0, 86_400),
        (0, 0, -2),
        (u32::MAX, 0, -2),
    ] {
        alice.send(about(item)).await;
        let told = alice.receive_next::<S_REPLY_NONDB_ITEM_INFO>().await;
        let expected = S_REPLY_NONDB_ITEM_INFO {
            ItemId: item,
            Enigma: grade,
            SecRemaining: left,
            ..none.clone()
        };
        assert_eq!(told, expected);
    }
    // Whoever asks without end gets no answer after a while, and everything else goes on.
    for _ in 0..500 {
        alice.send(about(STAFF)).await;
    }
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let mut answers = 0;
    loop {
        let packet = alice.read().await;
        match u16::from_le_bytes([packet[2], packet[3]]) {
            opcode::S_REPLY_NONDB_ITEM_INFO => answers += 1,
            opcode::S_RESPONSE_GAMESTAT_PONG => break,
            _ => {}
        }
    }
    assert!((40..300).contains(&answers), "{answers}");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn an_item_linked_in_the_chat_can_be_looked_at() {
    const STAFF: u32 = 299_001;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let clara = C_CREATE_USER {
        Name: "Clara".into(),
        ..Default::default()
    };
    assert!(db.lock().create("third", &clara).unwrap());
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant,soulbound)
             VALUES (100,1,299001,0,0,1,7,1),(101,1,299001,0,1,1,0,0),(102,1,299001,0,2,1,2,0),
                    (103,1,299001,0,3,1,3,0),(200,2,299001,0,0,1,0,0);
             INSERT INTO guilds(id, name, name_key, leader_id, founded)
             VALUES (9, 'Linkers', 'linkers', 1, 0);
             INSERT INTO guild_ranks(guild_id, id, name) VALUES (9, 1, 'Master');
             INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (1,9,1),(2,9,1);",
        )
        .unwrap();
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{"299001":"staff"},"cooldowns":{}}"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 4).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let clara = TestClient::connect(address, "third", 3).await;
    alice.frames_so_far().await;
    let look = |item: u64| C_SHOW_ITEM_TOOLTIP_EX {
        Type: 20,
        DbId: item,
        Name: "Alice".into(),
        ..Default::default()
    };
    let link = |item: u64| {
        format!(r#"<ChatLinkAction param="1#####{STAFF}@{item}@Alice">[Staff]</ChatLinkAction>"#)
    };
    // Not before it is linked, and nobody opens the bag of somebody else with a link of their own.
    boris.send(look(100)).await;
    boris
        .send(C_CHAT {
            Channel: 0,
            Message: link(101),
        })
        .await;
    boris.receive_next::<S_CHAT>().await;
    alice.receive_next::<S_CHAT>().await;
    boris.send(look(101)).await;
    // What Alice links where Boris does not read it stays closed to Boris.
    for elsewhere in ["Alice", "Nobody", "Clara"] {
        alice
            .send(C_WHISPER {
                Target: elsewhere.into(),
                Message: link(101),
            })
            .await;
    }
    alice.frames_so_far().await;
    boris.send(look(101)).await;
    alice
        .send(C_WHISPER {
            Target: "Boris".into(),
            Message: format!("<FONT>{}</FONT>", link(100)),
        })
        .await;
    alice.receive_next::<S_WHISPER>().await;
    boris.receive_next::<S_WHISPER>().await;
    boris.send(look(100)).await;
    // The first answer is the one for the linked item.
    let shown = boris.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!((shown.DbId, shown.Id, shown.Enchant), (100, STAFF, 7));
    assert_eq!(
        (shown.Soulbound, shown.SoulboundName.as_str()),
        (true, "Alice")
    );
    assert_eq!(shown.OwnerId, player_game_id(1));
    // Guild and party read links as well.
    form_party(&mut alice, &mut boris, "Boris").await;
    for (channel, item, enchant) in [(2, 102, 2), (1, 103, 3)] {
        alice
            .send(C_CHAT {
                Channel: channel,
                Message: link(item),
            })
            .await;
        while boris.receive_next::<S_CHAT>().await.Channel != channel {}
        boris.send(look(item)).await;
        let shown = boris.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
        assert_eq!((shown.DbId, shown.Enchant), (item, enchant));
    }
    // Once it is gone, so is the tooltip.
    assert!(
        db.lock()
            .remove_bag_amount(
                1,
                tera_database::ItemSlot {
                    container: tera_database::Container::Inventory,
                    slot: 0
                },
                1
            )
            .unwrap()
    );
    boris.send(look(100)).await;
    boris.send(look(200)).await;
    let shown = boris.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!(shown.DbId, 200);
    // The chat that showed the link is gone with a logout.
    drop(boris);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    boris.send(look(103)).await;
    boris.send(look(200)).await;
    let shown = boris.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!(shown.DbId, 200);
    drop((alice, boris, clara));
    server.await.unwrap();
}

const GEAR: &str = r#"{"equipment":{"1":50,"2":50,"3":50,"4":50,"5":50,"6":50},"cooldowns":{},
    "categories":{"1":"belt","2":"belt","3":"brooch","4":"brooch","5":"accessoryHair","6":"accessoryFace"},
    "bind_on_equip":[6]}"#;

fn set(pieces: &[(i32, i64)]) -> C_CHANGE_EQUIP_PRESET {
    let pieces = pieces.iter();
    C_CHANGE_EQUIP_PRESET {
        Items: pieces
            .map(|&(slot, id)| GearSetItem {
                Slot: slot,
                DbId: id,
                Options: 0,
            })
            .collect(),
        GameId: player_game_id(1),
        ..Default::default()
    }
}

/// Everything Alice has, worn (14) or in the bag (0), by instance.
fn places(world: &World) -> Vec<(i64, u32, u32)> {
    let sql =
        "SELECT db_id,container,slot FROM inventory_items WHERE character_id=1 ORDER BY db_id";
    let mut rows = world.sql.prepare(sql).unwrap();
    let rows = rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
    rows.unwrap().collect::<Result<_, _>>().unwrap()
}

#[tokio::test]
async fn a_gear_set_goes_on_at_once_even_with_a_full_bag() {
    let bag: Vec<_> = (3..40)
        .map(|slot| (200 + i64::from(slot), 1, 777, 0, slot, 1))
        .collect();
    let world = Setup::new()
        .file("item_metadata.json", GEAR)
        .items(&[
            (101, 1, 1, 14, 19, 1),
            (102, 1, 3, 14, 20, 1),
            (103, 1, 2, 0, 0, 1),
            (104, 1, 4, 0, 1, 1),
            (105, 1, 5, 0, 2, 1),
            (900, 2, 5, 0, 0, 1),
        ])
        .items(&bag)
        .host(1)
        .await;
    let mut alice = world.alice().await;
    let frames = ask(&mut alice, set(&[(19, 103), (20, 104), (12, 105)])).await;
    // The gear is shown once, not once for every piece.
    assert_eq!(all::<S_USER_EXTERNAL_CHANGE>(&frames).len(), 1);
    assert_eq!(all::<S_INVEN_USERDATA>(&frames).len(), 1);
    let own = |places: Vec<(i64, u32, u32)>| Vec::from(&places[..5]);
    let changed = [
        (101, 0, 0),
        (102, 0, 1),
        (103, 14, 19),
        (104, 14, 20),
        (105, 14, 12),
    ];
    assert_eq!(own(places(&world)), changed);

    // Forged ones: gear of Boris, a wrong slot, an item twice, slots that do not exist.
    for pieces in [
        &[(12, 900)][..],
        &[(1, 101), (20, 101)],
        &[(19, 103), (20, 103)],
        &[(-1, 101), (99, 101), (i32::MAX, 101)],
        &[(19, i64::MIN), (20, -1)],
    ] {
        ask(&mut alice, set(pieces)).await;
        assert_eq!(own(places(&world)), changed, "{pieces:?}");
    }
    // One place is free now, so of two pieces only one comes off, and the other stays on.
    let frames = ask(&mut alice, set(&[(12, 0), (19, 0)])).await;
    assert!(says(&frames, "SMT_INVEN_FULL"));
    assert_eq!(
        own(places(&world)),
        [
            (101, 0, 0),
            (102, 0, 1),
            (103, 14, 19),
            (104, 14, 20),
            (105, 0, 2)
        ]
    );
    assert_eq!(
        places(&world).len(),
        5 + bag.len(),
        "nothing is lost or doubled"
    );
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_pocket_gets_a_name_for_money() {
    const PRICE: i64 = 300_000_000;
    let world = Setup::new()
        .sql(&format!("UPDATE characters SET money={}", PRICE + 5))
        .host(3)
        .await;
    let name = |name: &str, pocket| C_CHANGE_POCKET_NAME {
        Name: name.into(),
        Pocket: pocket,
    };
    let mut alice = world.alice().await;
    // There is no pocket yet.
    let frames = ask(&mut alice, name("Herbs", 1)).await;
    assert!(all::<S_CHANGE_POCKET_NAME>(&frames).is_empty());
    let pocket = "INSERT INTO bag_pockets(owner,pocket) VALUES (1,1),(2,1)";
    world.sql.execute_batch(pocket).unwrap();
    for (bad, pocket) in [
        ("", 1),
        ("<>", 1),
        ("thirteen-long", 1),
        ("Herbs", 0),
        ("Herbs", 2),
    ] {
        let frames = ask(&mut alice, name(bad, pocket)).await;
        assert!(all::<S_CHANGE_POCKET_NAME>(&frames).is_empty(), "{bad}");
    }
    assert_eq!(world.db.lock().money(1).unwrap(), PRICE + 5);
    let frames = ask(&mut alice, name("<b>Herbs", 1)).await;
    let names = &all::<S_CHANGE_POCKET_NAME>(&frames)[0].Names;
    assert_eq!((names[0].Name.as_str(), names[0].Pocket), ("bHerbs", 1));
    assert_eq!(world.db.lock().money(1).unwrap(), 5);
    let frames = ask(&mut alice, name("Ore", 1)).await;
    assert!(says(&frames, "SMT_INVEN_NOT_ENOUGH_MONEY"));
    drop(alice);

    // It is still there at the next login, and Boris has none.
    let mut alice = world.alice().await;
    let names = alice.pocket_names.clone();
    assert_eq!(names.len(), 1);
    ping_through(&mut alice).await;
    let boris = world.boris().await;
    assert!(boris.pocket_names.is_empty());
    drop((alice, boris));
    world.end().await;
}
