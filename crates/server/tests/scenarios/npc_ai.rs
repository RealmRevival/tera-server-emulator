// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn a_monster_hit_puts_a_peaceful_player_into_combat_stance() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
            "Name": "Wolf",
            "Level": 5,
            "MaxHp": 5000,
            "Behavior": {"Aggressive": true, "AggroRadius": 300.0, "AttackRange": 250.0,
                "AttackDamage": 1, "AttackCooldownMs": 500},
            "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();
    put(
        &temp,
        "npc_skills.json",
        r#"[{"HuntingZoneId": 9, "TemplateId": 502, "Skills": [{"SkillId": 1106, "DurationMs": 1400, "AttackRange": 250.0}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // The player never casts: the status update starts the stance on PvE damage
    // taken, and the stance follows the hit.
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, player_game_id(1));
    let stance = client.receive_next::<S_USER_STATUS>().await;
    assert_eq!(
        (stance.GameId, stance.Status, stance.BySkill),
        (player_game_id(1), 1, false)
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_hit_on_a_party_member_puts_the_whole_party_into_combat() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
            "Name": "Wolf",
            "Level": 5,
            "MaxHp": 5000,
            "Behavior": {"Aggressive": true, "AggroRadius": 300.0, "AttackRange": 250.0,
                "AttackDamage": 1, "AttackCooldownMs": 500},
            "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();
    put(
        &temp,
        "npc_skills.json",
        r#"[{"HuntingZoneId": 9, "TemplateId": 502, "Skills": [{"SkillId": 1106, "DurationMs": 1400, "AttackRange": 250.0}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    // Boris walks far out of the wolf's sight; only Alice can be bitten.
    boris
        .send(C_PLAYER_LOCATION {
            X: 19260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 19260.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: 4,
            ..Default::default()
        })
        .await;
    let invite = boris.receive_next::<S_REQUEST_CONTRACT>().await;
    boris
        .send(C_ACCEPT_CONTRACT {
            Type: 4,
            Id: invite.Id,
        })
        .await;
    let hit = alice.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, player_game_id(1));
    // Boris enters combat from Alice's damage, without a bite of his own.
    loop {
        let frame = boris.read().await;
        let code = field_u16(&frame, 2).unwrap();
        if code == opcode::S_EACH_SKILL_RESULT {
            assert_ne!(
                S_EACH_SKILL_RESULT::decode(&frame).unwrap().Target,
                player_game_id(2),
                "Boris was bitten himself"
            );
        }
        if code == opcode::S_USER_STATUS {
            let stance = S_USER_STATUS::decode(&frame).unwrap();
            if stance.GameId == player_game_id(2) {
                assert_eq!(stance.Status, 1);
                break;
            }
        }
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn aggressive_npc_kills_player_and_revive_restores_vitals() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
            "Name": "Fierce Wolf",
            "Level": 5,
            "MaxHp": 5000,
            "Behavior": {
                "Aggressive": true,
                "AggroRadius": 300.0,
                "AlertRadius": 350.0,
                "AttackRange": 250.0,
                "AttackDamage": 99999,
                "AttackCooldownMs": 500
            },
            "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();
    put(
        &temp,
        "npc_skills.json",
        r#"[{"HuntingZoneId": 9, "TemplateId": 502, "Skills": [{"SkillId": 1106, "DurationMs": 1400, "AttackRange": 250.0}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    let wolf = client.receive::<S_SPAWN_NPC>().await;
    assert!(wolf.Aggressive);

    // The first tick that spots the player turns the wolf toward it in the caution state (the
    // `!` marker), even though the player already stands inside its aggro radius.
    let turn = client.receive::<S_NPC_LOCATION>().await;
    assert_eq!(turn.GameId, wolf.GameId);
    let caution = client.receive::<S_NPC_STATUS>().await;
    assert_eq!(
        (caution.GameId, caution.Target != 0, caution.Status),
        (wolf.GameId, true, 1)
    );
    let event = client.receive::<S_NPC_AI_EVENT>().await;
    assert_eq!((event.GameId, event.Event), (wolf.GameId, 4));

    // A later tick enters the combat state, marks aggro, attacks, and kills the player.
    let combat = client.receive::<S_NPC_STATUS>().await;
    assert_eq!(
        (combat.GameId, combat.Target != 0, combat.Status),
        (wolf.GameId, true, 2)
    );
    let aggro = client.receive::<S_NPC_TARGET_USER>().await;
    assert_eq!((aggro.Target, aggro.Status), (wolf.GameId, 1));
    let mob_stage = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(mob_stage.SkillId & 0xFFFF, 1106);
    assert_eq!(mob_stage.Speed, 1.0);
    let hit = client.receive::<S_EACH_SKILL_RESULT>().await;
    assert_eq!((hit.Source, hit.Target), (wolf.GameId, player_game_id(1)));
    let hp = client.receive::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!((hp.Target, hp.CurHp), (player_game_id(1), 0));
    let dead = client.receive::<S_CREATURE_LIFE>().await;
    assert!(!dead.Alive);
    // The revive choice, not another player's resurrection offer (`S_SHOW_REVIVE_UI`).
    // It names the village as the place to return to.
    let panel = client.receive::<S_SHOW_DEAD_UI>().await;
    assert_eq!((panel.MinutesRemaining, panel.Destination), (30, 599_002));
    let clear = client.receive_next::<S_NPC_TARGET_USER>().await;
    assert_eq!((clear.Target, clear.Status), (wolf.GameId, 0));
    let over = client.receive_next::<S_ACTION_END>().await;
    assert_eq!(over.GameId, wolf.GameId);

    // The wolf goes home meanwhile.
    client.send(C_CANCEL_REVIVE {}).await;
    let panel = client.receive_next::<S_SHOW_DEAD_UI>().await;
    assert!(!panel.AlternateRevive);

    // The wolf is still there: without this it bites again before the client is gone, and the
    // character is saved dead.
    client
        .send(C_CHAT {
            Channel: 0,
            Message: "/@invincible on".into(),
        })
        .await;
    client.receive_next::<S_CHAT>().await;

    // Revival restores `Revival@recoveryRateHp` of maximum HP and leaves MP alone.
    client.send(C_REVIVE_NOW { Type: 0, Id: 0 }).await;
    let revived_hp = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
    let expected = revived_hp.MaxHp * 3 / 10;
    assert_eq!(revived_hp.CurHp, expected);
    client.expect(opcode::S_PLAYER_CHANGE_MP).await;
    let alive = client.receive::<S_CREATURE_LIFE>().await;
    assert!(alive.Alive);
    assert!(!alive.RelativePosition && !alive.RevivedByItem && !alive.RevivedByPassive);
    let stats = client.receive::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(stats.Hp, expected);
    let village = client.receive::<S_LOAD_TOPO>().await;
    assert_eq!(
        (village.Zone, village.X, village.Y, village.Z),
        (5, 16260.0, 1253.0, -4410.0)
    );

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let progression = store.progression(1).unwrap().unwrap();
    assert_eq!(progression.hp, expected);
}

#[tokio::test]
async fn ambient_critters_world_npc_dialogs_held_skills_and_logout_ui_settings_work() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);

    // 1 villager NPC (599:121) from spawns.tsv + 1 ambient critter (599:700) from ambient_npcs.json.
    put(
        &temp,
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         599\t121\t100\t1\t5000\t1.0\t1\tGuide\n\
         599\t700\t200\t1\t100\t1.0\t0\tMole\n",
    );
    put(
        &temp,
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t599\t121\t16290.0\t1253.0\t-4410.0\n",
    );
    put(
        &temp,
        "ambient_npcs.json",
        r#"[{"Spawn":{"ContinentId":5,"HuntingZoneId":599,"TemplateId":700,"X":16310.0,"Y":1253.0,"Z":-4410.0},"Heading":0,"PatrolPoints":[]}]"#,
    );
    put(
        &temp,
        "quests.json",
        r#"[{
            "QuestId": 4001,
            "IsMission": true,
            "Title": "Meet Guide",
            "StartNpc": {"HuntingZoneId": 599, "TemplateId": 121},
            "Tasks": [{"Id": 1, "Kind": 1, "Objectives": [{"Targets": [{"HuntingZoneId": 599, "TemplateId": 121}], "RequiredCount": 1}]}]
        }]"#,
    );
    put(
        &temp,
        "player_skills.json",
        r#"[{
            "TemplateId": 10101,
            "SkillId": 20100,
            "AttackRange": 250.0,
            "AttackAngle": 360.0,
            "HitOnRelease": true,
            "StageDurationsMs": [200]
        }]"#,
    );

    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Both the spawns.tsv villager (with quest marker) and the ambient_npcs.json critter spawn.
    let mut guide_id = 0u64;
    let mut mole_id = 0u64;
    let mut saw_villager_marker = false;
    let mut saw_world_marker = false;
    for _ in 0..4 {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_SPAWN_NPC => {
                let npc = S_SPAWN_NPC::decode(&packet).unwrap();
                if npc.TemplateId == 121 {
                    guide_id = npc.GameId;
                    assert_eq!(npc.QuestInfo, 13); // AVAILABLE_MISSION_MARKER
                } else if npc.TemplateId == 700 {
                    mole_id = npc.GameId;
                }
            }
            opcode::S_QUEST_VILLAGER_INFO => saw_villager_marker = true,
            opcode::S_WORLD_QUEST_VILLAGER_INFO => saw_world_marker = true,
            other => panic!("unexpected packet {other}"),
        }
    }
    assert!(guide_id != 0 && mole_id != 0 && saw_villager_marker && saw_world_marker);

    // Contacting the real spawns.tsv villager opens S_DIALOG with quest 4001 offered.
    client.send(C_NPC_CONTACT { GameId: guide_id }).await;
    let dialog = client.receive::<S_DIALOG>().await;
    assert_eq!(dialog.GameId, guide_id);
    assert!(dialog.Buttons.iter().any(|b| b.Text.starts_with("@quest:")));

    // Held skill (C_PRESS_SKILL Press=true -> hold 300ms > 200ms stage -> Press=false resolves hit & ends).
    client
        .send(C_PRESS_SKILL {
            SkillId: (1u64 << 28) | 20100,
            Press: true,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            Heading: 0,
        })
        .await;
    client.expect(opcode::S_USER_STATUS).await;
    client.expect(opcode::S_ACTION_STAGE).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    client
        .send(C_PRESS_SKILL {
            SkillId: (1u64 << 28) | 20100,
            Press: false,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            Heading: 0,
        })
        .await;
    let hit = client.receive::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, mole_id);
    client.expect(opcode::S_CREATURE_CHANGE_HP).await;
    client.expect(opcode::S_NPC_STATUS).await;
    let mole_hp = client.receive::<S_SHOW_HP>().await;
    assert_eq!(
        (mole_hp.GameId, mole_hp.CurHp, mole_hp.Enemy),
        (mole_id, 0, true)
    );
    client.expect(opcode::S_DESPAWN_NPC).await;
    client.expect(opcode::S_PLAYER_CHANGE_EXP).await;
    client.expect(opcode::S_ACTION_END).await;
    // The bar over the dead critter goes away: it respawns with the same game ID.
    assert_eq!(client.receive_next::<S_HIDE_HP>().await.GameId, mole_id);

    // Return to lobby, then send C_SAVE_CLIENT_USER_SETTING (as GF client does on logout).
    client
        .write(frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap())
        .await;
    // The combat stance ends on its own clock.
    client.receive_next::<S_PREPARE_RETURN_TO_LOBBY>().await;
    client.expect(opcode::S_RETURN_TO_LOBBY).await;
    client
        .send(C_SAVE_CLIENT_USER_SETTING {
            Data: vec![1, 2, 3, 4, 5],
        })
        .await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    assert_eq!(
        store
            .client_settings(tera_database::SettingsOwner::Character(1))
            .unwrap(),
        Some(vec![1, 2, 3, 4, 5])
    );
}

#[tokio::test]
async fn npc_perception_turns_to_watch_axe_block_deals_no_damage_and_melee_hits_once() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);

    put(
        &temp,
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t5000\t1.0\t0\tGhilliedhu\n",
    );
    put(
        &temp,
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16360.0\t1253.0\t-4410.0\n",
    );
    put(
        &temp,
        "player_skills.json",
        r#"[
            {
                "TemplateId": 10101,
                "SkillId": 20100,
                "IsNonDamaging": false,
                "HitOnRelease": false,
                "AttackRange": 280.0,
                "AttackAngle": 360.0
            },
            {
                "TemplateId": 10101,
                "SkillId": 10100,
                "AttackRange": 250.0,
                "AttackAngle": 360.0,
                "StageDurationsMs": [240],
                "Impacts": [
                    {"DelayMs": 0, "DamageMultiplier": 1.0},
                    {"DelayMs": 80, "DamageMultiplier": 1.0},
                    {"DelayMs": 140, "DamageMultiplier": 1.0}
                ]
            }
        ]"#,
    );
    let world_content = temp.path().join("world_content.json");
    std::fs::write(
        &world_content,
        r#"{
            "npcPerceptions": [
                {"npc": {"huntingZoneId": 827, "templateId": 5017}, "shapeId": 300930, "perception": {"alertRadius": 200, "alertAngle": 360, "viewRadius": 150, "viewAngle": 360, "aggressive": false, "leashRange": 2000}}
            ]
        }"#,
    )
    .unwrap();

    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_world_content(&world_content).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    let mob = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!(mob.TemplateId, 5017);

    // Non-aggressive mob with alertRadius=200 turns to watch the player (S_NPC_LOCATION + S_NPC_STATUS Status=1).
    let turn = client.receive::<S_NPC_LOCATION>().await;
    assert_eq!(turn.GameId, mob.GameId);
    let alert = client.receive::<S_NPC_STATUS>().await;
    assert_eq!(
        (alert.GameId, alert.Target, alert.Status),
        (mob.GameId, player_game_id(1), 1)
    );
    let event = client.receive::<S_NPC_AI_EVENT>().await;
    assert_eq!((event.GameId, event.Event), (mob.GameId, 4));

    // Axe Block (C_PRESS_SKILL 20100, hit_on_release=false) deals ZERO damage on press and release.
    client
        .send(C_PRESS_SKILL {
            SkillId: (1u64 << 28) | 20100,
            Press: true,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            Heading: 0,
        })
        .await;
    client.expect(opcode::S_USER_STATUS).await;
    client.expect(opcode::S_ACTION_STAGE).await;
    client
        .send(C_PRESS_SKILL {
            SkillId: (1u64 << 28) | 20100,
            Press: false,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            Heading: 0,
        })
        .await;
    client.expect(opcode::S_ACTION_END).await;

    // Basic attack 10100 with Impacts [0, 80, 140] skips t=0 and hits mob ONCE (not 3 times!).
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16360.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            Target: mob.GameId,
            ..Default::default()
        })
        .await;
    client.expect(opcode::S_ACTION_STAGE).await;
    let hit = client.receive::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, mob.GameId);
    client.expect(opcode::S_CREATURE_CHANGE_HP).await;
    client.expect(opcode::S_NPC_STATUS).await;
    client.expect(opcode::S_SHOW_HP).await;
    client.expect(opcode::S_NPC_TARGET_USER).await;
    // Wait for player's S_ACTION_END and verify no second hit from the player occurred.
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => {
                let r = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                assert_ne!(r.Source, player_game_id(1), "melee swing hit twice!");
            }
            opcode::S_ACTION_END => {
                let end = S_ACTION_END::decode(&packet).unwrap();
                if end.GameId == player_game_id(1) {
                    break;
                }
            }
            _ => {}
        }
    }

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn chasing_npc_sends_the_end_of_its_approach_as_destination() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 503},
            "Name": "Runner",
            "Level": 5,
            "MaxHp": 5000,
            "Behavior": {
                "Aggressive": true,
                "AggroRadius": 1000.0,
                "AlertRadius": 1100.0,
                "AttackRange": 100.0,
                "AttackDamage": 1,
                "AttackCooldownMs": 500
            },
            "Spawns": [{"ZoneId": 5, "X": 16860.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let runner = client.receive::<S_SPAWN_NPC>().await;
    let step = loop {
        let movement = client.receive_next::<S_NPC_LOCATION>().await;
        if movement.GameId == runner.GameId && movement.MoveType == 0 {
            break movement;
        }
    };
    let travel = ((step.DestX - step.X).powi(2) + (step.DestY - step.Y).powi(2)).sqrt();
    // One 200 ms tick covers at most a few dozen units; the destination is the approach end.
    assert!(travel > 300.0, "destination only {travel} units ahead");
    assert!(step.DestX > 16260.0 && step.DestX < step.X);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn shield_abnormality_absorbs_npc_damage_before_hp() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
            "Name": "Fierce Wolf",
            "Level": 5,
            "MaxHp": 5000,
            "Behavior": {
                "Aggressive": true,
                "AggroRadius": 300.0,
                "AttackRange": 250.0,
                "AttackDamage": 500,
                "AttackCooldownMs": 500
            },
            "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();
    put(
        &temp,
        "npc_skills.json",
        r#"[{"HuntingZoneId": 9, "TemplateId": 502, "Skills": [{"SkillId": 1106, "DurationMs": 1400, "AttackRange": 250.0}]}]"#,
    );
    // Shields (`AbnormalityEffect` type 227): one far above a bite, one below it.
    put(
        &temp,
        "abnormalities.json",
        r#"[{"Id": 2060, "DurationMs": 60000, "Kind": 1, "IsBuff": true, "Shield": 1000000},
            {"Id": 2081, "DurationMs": 60000, "Kind": 1, "IsBuff": true, "Shield": 1}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client
        .send(C_CHAT {
            Channel: 0,
            Message: "/@abnormality 2060 60000".into(),
        })
        .await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 2060);

    let absorbed = client.receive_next::<S_ABNORMALITY_DAMAGE_ABSORB>().await;
    assert_eq!(absorbed.Target, player_game_id(1));
    assert!(absorbed.Damage > 0);
    // The bite lands for zero damage and HP stays full.
    let hit = client.receive::<S_EACH_SKILL_RESULT>().await;
    assert_eq!((hit.Target, hit.Value), (player_game_id(1), 0));
    let hp = client.receive::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!((hp.CurHp, hp.Diff), (hp.MaxHp, 0));

    // A new shield takes the place of the old pool; used up, it ends at once.
    client
        .send(C_CHAT {
            Channel: 0,
            Message: "/@abnormality 2081 60000".into(),
        })
        .await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_END>().await.Id, 2060);
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 2081);
    let absorbed = client.receive_next::<S_ABNORMALITY_DAMAGE_ABSORB>().await;
    assert_eq!(absorbed.Damage, 1);
    assert!(client.receive_next::<S_CREATURE_CHANGE_HP>().await.Diff < 0);
    assert_eq!(client.receive_next::<S_ABNORMALITY_END>().await.Id, 2081);
    drop(client);
    server.await.unwrap();
}

/// A world with one aggressive wolf in front of the test player (who faces it at heading 0),
/// the wolf attack `npc_skill` and the player skills `player_skills` (JSON).
async fn wolf_world(
    temp: &tempfile::TempDir,
    npc_skill: &str,
    player_skills: &str,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    wolf_world_as(temp, 502, npc_skill, player_skills).await
}

/// [`wolf_world`] with a wolf of the given NPC template.
async fn wolf_world_as(
    temp: &tempfile::TempDir,
    template: u32,
    npc_skill: &str,
    player_skills: &str,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let db = test_store(&temp.path().join("test.db"));
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
            "Name": "Fierce Wolf",
            "Level": 5,
            "MaxHp": 5000,
            "Behavior": {
                "Aggressive": true,
                "AggroRadius": 300.0,
                "AttackRange": 250.0,
                "AttackDamage": 500,
                "AttackCooldownMs": 500
            },
            "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#
            .replace("502", &template.to_string()),
    )
    .unwrap();
    put(
        temp,
        "npc_skills.json",
        format!(r#"[{{"HuntingZoneId": 9, "TemplateId": {template}, "Skills": [{npc_skill}]}}]"#),
    );
    put(temp, "player_skills.json", player_skills);
    blocks::grant_block_value(temp, 1_000_000);
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    host_test_world(db, Arc::new(catalog), None, 1).await
}

const WOLF_BITE: &str = r#"{"SkillId": 1106, "DurationMs": 1400, "AttackRange": 250.0}"#;
/// A frontal block, like the Lancer's Shield Defence (`Property@defence`, no `allDirection`).
const PLAIN_BLOCK: &str = r#"[{"TemplateId": 10101, "SkillId": 20100, "Defence": {}}]"#;
const BLOCK: u64 = (1u64 << 28) | 20100;

fn press_block(press: bool, heading: i16) -> C_PRESS_SKILL {
    C_PRESS_SKILL {
        SkillId: BLOCK,
        Press: press,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        Heading: heading,
    }
}

/// Reads until the wolf's next bite lands on or is blocked by `player`; true when blocked.
async fn next_bite_blocked(client: &mut TestClient, player: u64) -> bool {
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_DEFEND_SUCCESS => {
                let defended = S_DEFEND_SUCCESS::decode(&packet).unwrap();
                assert_eq!(defended.GameId, player);
                // The packet names the attacking skill, not the block.
                assert_eq!(defended.SkillId & 0xffff, 1106);
                return true;
            }
            opcode::S_CREATURE_CHANGE_HP => {
                let hp = S_CREATURE_CHANGE_HP::decode(&packet).unwrap();
                if hp.Target == player && hp.Diff < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn held_defence_skill_blocks_frontal_npc_attacks_only() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = wolf_world(&temp, WOLF_BITE, PLAIN_BLOCK).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let player = player_game_id(1);

    // Facing the wolf (heading 0 points along +X), its bites are blocked and deal no damage.
    client.send(press_block(true, 0)).await;
    assert!(
        next_bite_blocked(&mut client, player).await,
        "a blocked bite hurt"
    );
    // The arc ends 60° to each side: the wolf at 75° and the one behind are not covered.
    for heading in [0x3555, i16::MIN] {
        client.send(press_block(false, 0)).await;
        client.receive_next::<S_ACTION_END>().await;
        client.send(press_block(true, heading)).await;
        assert!(
            !next_bite_blocked(&mut client, player).await,
            "a bite from outside the front arc was blocked"
        );
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn some_npc_attacks_can_be_blocked_from_behind() {
    let temp = tempfile::tempdir().unwrap();
    // Skill 1106 of 9:5006 is listed in `combat/npc/blockable_all_around.tsv`.
    let (address, server) = wolf_world_as(&temp, 5006, WOLF_BITE, PLAIN_BLOCK).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.send(press_block(true, i16::MIN)).await;
    assert!(
        next_bite_blocked(&mut client, player_game_id(1)).await,
        "the bite passed a block that covers every side"
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn ignore_defence_npc_attack_passes_through_a_block() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = wolf_world(
        &temp,
        r#"{"SkillId": 1106, "DurationMs": 1400, "AttackRange": 250.0, "IgnoreDefence": true}"#,
        PLAIN_BLOCK,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.send(press_block(true, 0)).await;
    assert!(
        !next_bite_blocked(&mut client, player_game_id(1)).await,
        "an unblockable bite was blocked"
    );
    drop(client);
    server.await.unwrap();
}

/// Reads until the server starts or refuses `skill`; true when it started.
async fn skill_started(client: &mut TestClient, skill: u64) -> bool {
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_CANNOT_START_SKILL => {
                assert_eq!(
                    S_CANNOT_START_SKILL::decode(&packet).unwrap().SkillId,
                    skill
                );
                return false;
            }
            opcode::S_ACTION_STAGE if S_ACTION_STAGE::decode(&packet).unwrap().SkillId == skill => {
                return true;
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn block_follow_up_needs_the_successful_block_still_held() {
    let temp = tempfile::tempdir().unwrap();
    // Riposte (`afterDefenceSuccess="onlyAfter"`) answers a block.
    let (address, server) = wolf_world(
        &temp,
        WOLF_BITE,
        r#"[{"TemplateId": 10101, "SkillId": 20100, "Defence": {}},
            {"TemplateId": 10101, "SkillId": 80100, "OnlyAfterDefence": true, "StageDurationsMs": [300]}]"#,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let riposte = (1u64 << 28) | 80100;
    let cast = || C_START_SKILL {
        SkillId: riposte,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };

    client.send(cast()).await;
    assert!(
        !skill_started(&mut client, riposte).await,
        "Riposte without a block"
    );
    // Letting go of the block closes the follow-up, however recent the blocked bite is.
    client.send(press_block(true, 0)).await;
    assert!(next_bite_blocked(&mut client, player_game_id(1)).await);
    client.send(press_block(false, 0)).await;
    client.receive_next::<S_ACTION_END>().await;
    client.send(cast()).await;
    assert!(
        !skill_started(&mut client, riposte).await,
        "Riposte after releasing the block"
    );
    // A new block has to stop an attack of its own.
    client.send(press_block(true, 0)).await;
    client.send(cast()).await;
    assert!(
        !skill_started(&mut client, riposte).await,
        "Riposte from a block that stopped nothing"
    );
    assert!(next_bite_blocked(&mut client, player_game_id(1)).await);
    client.send(cast()).await;
    assert!(
        skill_started(&mut client, riposte).await,
        "Riposte during a successful block"
    );
    client.send(cast()).await;
    assert!(
        !skill_started(&mut client, riposte).await,
        "one block allowed two Ripostes"
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn held_block_spends_stamina_until_it_breaks() {
    let temp = tempfile::tempdir().unwrap();
    // Warrior RE: 1,500 maximum. Each charge of 500 also holds regeneration for 3 s, so the
    // third charge empties the pool and the fourth breaks the block.
    let (address, server) = wolf_world(
        &temp,
        r#"{"SkillId": 1106, "DurationMs": 1400, "AttackRange": 10.0}"#,
        r#"[{"TemplateId": 10101, "SkillId": 20100, "StaminaRecoveryDelayMs": 3000,
             "Defence": {"StaminaDrain": {"Amount": 500, "FirstMs": 100, "IntervalMs": 200}}}]"#,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.send(press_block(true, 0)).await;
    let mut stamina = Vec::new();
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_PLAYER_CHANGE_STAMINA => {
                stamina.push(S_PLAYER_CHANGE_STAMINA::decode(&packet).unwrap().Current);
            }
            opcode::S_ACTION_END => {
                let end = S_ACTION_END::decode(&packet).unwrap();
                if end.GameId == player_game_id(1) {
                    assert_eq!(end.SkillId, BLOCK);
                    break;
                }
            }
            _ => {}
        }
    }
    assert_eq!(stamina, [1000, 500, 0]);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn configured_push_accepts_only_the_active_path_and_sequence() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    put(
        &temp,
        "npc_skills.json",
        r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[{"SkillId":1106,"DurationMs":1400,
        "AttackRange":250.0,"Impacts":[{"DelayMs":0,"Areas":[{"Radius":250.0,"Reaction":{"BasicRate":1000000.0,"BasicMotion":2}}]}]}]}]"#,
    );
    put(
        &temp,
        "reactions.json",
        r#"[{"Body":10101,"Motion":2,"ReactionId":1010102,"DurationMs":3000,"Distance":-100.0}]"#,
    );
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(&rules_path,
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":1,"MaxHp":5000,
        "Behavior":{"Aggressive":true,"AggroRadius":300.0,"AlertRadius":350.0,"AttackRange":250.0,"AttackDamage":10,"AttackCooldownMs":5000},
        "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    ).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert!(hit.ReactionEnable);
    // Reports name the reaction as a skill, not its action.
    let id = hit.ReactionSkillId;
    client
        .send(C_NOTIFY_LOCATION_IN_REACTION {
            BehaviorId: id,
            X: 16250.0,
            Y: 1253.0,
            Z: -4410.0,
        })
        .await;
    for (behavior, x, seq) in [
        (id, 16240.0, 1),
        (id, 16230.0, 1),
        (id + 1, 16225.0, 2),
        (id, 15000.0, 3),
        (id, 16255.0, 4),
    ] {
        client
            .send(C_UPDATE_REACTION_POS {
                BehaviorId: behavior,
                Sequence: seq,
                X: x,
                Y: 1253.0,
                Z: -4410.0,
                ..Default::default()
            })
            .await;
    }
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
    drop(client);
    server.await.unwrap();
    let saved = Store::open(&path)
        .unwrap()
        .select("first", 1)
        .unwrap()
        .unwrap();
    assert_eq!(saved.xyz, [16240.0, 1253.0, -4410.0]);
}

#[tokio::test]
async fn server_dialog_close_resumes_patrol_without_a_client_close_event() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n207\t6006\t100\t1\t5000\t1.0\t1\tGuide\n",
    );
    put(
        &temp,
        "ambient_npcs.json",
        r#"[{
        "Spawn":{"ContinentId":5,"HuntingZoneId":207,"TemplateId":6006,"X":16290,"Y":1253,"Z":-4410},
        "PatrolPoints":[{"ZoneId":5,"X":16900,"Y":1253,"Z":-4410}]
    }]"#,
    );
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":4001,"IsMission":true,"Title":"Meet Guide",
        "StartNpc":{"HuntingZoneId":207,"TemplateId":6006},
        "Tasks":[{"Id":1,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":207,"TemplateId":6006}],"RequiredCount":1}]}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    // This one walks 20 units a second, so it stays in reach, 350 units, on a slow machine too.
    let mut client = TestClient::connect(address, "first", 1).await;
    let walk = client.receive_next::<S_NPC_LOCATION>().await;
    assert_eq!(walk.MoveType, 0);
    client
        .send(C_NPC_CONTACT {
            GameId: walk.GameId,
        })
        .await;
    let dialog = client.receive_next::<S_DIALOG>().await;
    assert!(!dialog.Buttons.is_empty());
    let open = C_DIALOG_EVENT {
        DialogId: dialog.Id as i32,
        Type: 0,
        Value: 0,
    };
    client.send(open.clone()).await;
    // Opening the dialog interrupts the patrol.
    let (mut stop, mut opened) = (None, false);
    while stop.is_none() || !opened {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_NPC_LOCATION => {
                let movement = S_NPC_LOCATION::decode(&packet).unwrap();
                assert!(stop.is_none(), "it goes on during the dialog");
                stop = (movement.MoveType == 7).then_some(movement);
            }
            opcode::S_DIALOG_EVENT => {
                assert_eq!(S_DIALOG_EVENT::decode(&packet).unwrap().Npc, walk.GameId);
                opened = true;
            }
            _ => {}
        }
    }
    let stop = stop.unwrap();
    client
        .send(C_DIALOG {
            Id: dialog.Id,
            Index: dialog.Buttons.len() as u32 + 1,
            ..Default::default()
        })
        .await;
    // Session replies and simulation broadcasts can interleave.
    let mut closed = false;
    let mut cancelled = false;
    let mut acknowledged = false;
    let mut resumed = None;
    tokio::time::timeout(Duration::from_secs(30), async {
        while !acknowledged || !closed || !cancelled || resumed.is_none() {
            let bytes = client.read().await;
            match field_u16(&bytes, 2).unwrap() {
                opcode::S_DIALOG_CLOSE => {
                    assert_eq!(S_DIALOG_CLOSE::decode(&bytes).unwrap().Id, dialog.Id);
                    closed = true;
                    // A delayed page event cannot restart the closed conversation.
                    client.send(open.clone()).await;
                    client
                        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
                        .await;
                }
                opcode::S_RESPONSE_GAMESTAT_PONG => acknowledged = true,
                opcode::S_DIALOG_EVENT => panic!("closed dialog reopened"),
                opcode::S_SOCIAL_CANCEL => {
                    assert_eq!(S_SOCIAL_CANCEL::decode(&bytes).unwrap().Target, walk.GameId);
                    cancelled = true;
                }
                opcode::S_NPC_LOCATION => {
                    assert!(cancelled);
                    resumed.get_or_insert(S_NPC_LOCATION::decode(&bytes).unwrap());
                }
                _ => {}
            }
        }
    })
    .await
    .expect("server close should release the patrol");
    let resumed = resumed.unwrap();
    assert_eq!((resumed.GameId, resumed.MoveType), (walk.GameId, 0));
    assert_eq!((resumed.X, resumed.DestX), (stop.X, walk.DestX));
    drop(client);
    server.await.unwrap();
}

/// A death in the shrine instance leads back to the village on the island, on another continent.
#[tokio::test]
async fn reviving_returns_the_player_to_the_point_of_the_section() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    db.lock()
        .save_location(1, 9827, [30_000.0, 2_000.0, -4_000.0], 0)
        .unwrap();
    let catalog = Arc::new(RuntimeCatalog::default());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client
        .send(C_CHAT {
            Message: "/@killme".into(),
            Channel: 0,
        })
        .await;
    let panel = client.receive_next::<S_SHOW_DEAD_UI>().await;
    assert_eq!((panel.MinutesRemaining, panel.Destination), (30, 599_002));
    client.send(C_REVIVE_NOW { Type: 0, Id: 0 }).await;
    assert!(client.receive_next::<S_CREATURE_LIFE>().await.Alive);
    let village = client.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!((village.Zone, village.X), (5, 16260.0));
    drop(client);
    server.await.unwrap();
}

/// A monster whose bite also shields itself: the client sees the shield, what it takes and that
/// it breaks, and the next bite brings a new one.
#[tokio::test]
async fn a_monster_shields_itself_with_its_skill() {
    let temp = tempfile::tempdir().unwrap();
    put(
        &temp,
        "abnormalities.json",
        r#"[{"Id":2060,"DurationMs":60000,"IsBuff":true,"Shield":25}]"#,
    );
    let (address, server) = wolf_world(
        &temp,
        r#"{"SkillId":1106,"DurationMs":1400,"AttackRange":250.0,
            "Gifts":[{"DelayMs":300,"Side":"Caster","Area":{"Radius":0},"Abnormalities":[{"AbnormalityId":2060}]}]}"#,
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
             "StageDurationsMs":[100],"Impacts":[{"DelayMs":0,"Power":10.0,
             "Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]}]"#,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let wolf = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    for _ in 0..2 {
        let shield = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
        assert_eq!(
            (shield.Id, shield.Target, shield.Source),
            (2060, wolf, wolf)
        );
        client
            .send(C_START_SKILL {
                SkillId: (1u64 << 28) | 10100,
                X: 16260.0,
                Y: 1253.0,
                Z: -4410.0,
                ..Default::default()
            })
            .await;
        let absorbed = client.receive_next::<S_ABNORMALITY_DAMAGE_ABSORB>().await;
        assert_eq!((absorbed.Target, absorbed.Damage), (wolf, 25));
        let ended = client.receive_next::<S_ABNORMALITY_END>().await;
        assert_eq!((ended.Id, ended.Target), (2060, wolf));
    }
    drop(client);
    server.await.unwrap();
}

/// A wolf that a player has wounded kills him and is whole again before it turns home.
#[tokio::test]
async fn a_monster_is_whole_again_once_it_has_won() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = wolf_world(
        &temp,
        WOLF_BITE,
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
             "StageDurationsMs":[100],"Impacts":[{"DelayMs":0,"Power":10.0,
             "Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]}]"#,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let wolf = client.receive_next::<S_SPAWN_NPC>().await;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    let (mut wounds, mut dead) = (0, false);
    let healed = loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_CREATURE_LIFE => {
                dead |= !S_CREATURE_LIFE::decode(&packet).unwrap().Alive;
            }
            opcode::S_CREATURE_CHANGE_HP => {
                let hp = S_CREATURE_CHANGE_HP::decode(&packet).unwrap();
                if hp.Target == wolf.GameId && hp.Diff > 0 {
                    break hp;
                }
                wounds -= if hp.Target == wolf.GameId { hp.Diff } else { 0 };
            }
            _ => {}
        }
    };
    assert!(dead && wounds > 0);
    assert_eq!((healed.CurHp, healed.Diff), (healed.MaxHp, wounds));
    drop(client);
    server.await.unwrap();
}

/// A long attack aimed at Alice ends when Boris hurts the monster far more.
#[tokio::test]
async fn a_new_target_cuts_the_attack_of_a_monster_for_everyone() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
            "Name": "Wolf", "Level": 5, "MaxHp": 5000000,
            "Behavior": {"AttackRange": 250.0, "AttackDamage": 1, "AttackCooldownMs": 500},
            "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();
    put(
        &temp,
        "npc_skills.json",
        r#"[{"HuntingZoneId": 9, "TemplateId": 502, "Skills": [
            {"SkillId": 1106, "DurationMs": 10000, "AttackRange": 250.0, "MotionOnly": true}]}]"#,
    );
    let skill = |id: u32, power: f32| {
        format!(
            r#"{{"TemplateId": 10101, "SkillId": {id}, "AttackRange": 300.0,
                "AttackAngle": 360.0, "DamageMultiplier": {power}, "StageDurationsMs": [150]}}"#
        )
    };
    put(
        &temp,
        "player_skills.json",
        format!("[{},{}]", skill(10100, 1.0), skill(10200, 500.0)),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    catalog
        .apply_world_content(
            r#"{"npcCombatAi": [{"npc": {"huntingZoneId": 9, "templateId": 502}, "flee": null,
                "attacks": [{"id": 1, "action": {"skill": 1106}, "probability": 1.0,
                    "distanceRate": 1.0, "cooldownMs": 0, "conditions": []}]}]}"#,
        )
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let strike = |skill: u64| C_START_SKILL {
        SkillId: (1u64 << 28) | skill,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    let wolf = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    alice.send(strike(10100)).await;
    let attack = loop {
        let stage = alice.receive_next::<S_ACTION_STAGE>().await;
        if stage.GameId == wolf {
            break stage;
        }
    };
    assert_eq!(attack.SkillId & 0xFFFF, 1106);
    boris.send(strike(10200)).await;
    for client in [&mut alice, &mut boris] {
        let end = loop {
            let end = client.receive_next::<S_ACTION_END>().await;
            if end.GameId == wolf {
                break end;
            }
        };
        assert_eq!((end.Type, end.ActionId), (15, attack.ActionId));
        // It turns to Boris and starts over.
        let next = loop {
            let stage = client.receive_next::<S_ACTION_STAGE>().await;
            if stage.GameId == wolf {
                break stage;
            }
        };
        assert_ne!(next.ActionId, attack.ActionId);
    }
    drop((alice, boris));
    server.await.unwrap();
}

/// Writes the ground of `continent`, which has a floor at height 0 and a wall across `x = 200`
/// from `y = -150` to 150, for all servers of this process. The folder has to stay until
/// somebody has entered the continent.
fn install_wall(continent: i32) -> tempfile::TempDir {
    use tera_datacenter::terrain::collision::{CollisionMesh, ContinentCollision, Placement};
    let quad = |vertices: [[f32; 3]; 4]| CollisionMesh {
        vertices: vertices.to_vec(),
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        invisible: false,
    };
    let floor = [
        [-1_500.0, 1_500.0, 0.0],
        [1_500.0, 1_500.0, 0.0],
        [1_500.0, -1_500.0, 0.0],
        [-1_500.0, -1_500.0, 0.0],
    ];
    let wall = [
        [200.0, -150.0, 0.0],
        [200.0, 150.0, 0.0],
        [200.0, 150.0, 400.0],
        [200.0, -150.0, 400.0],
    ];
    let placed = |mesh| Placement {
        mesh,
        matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0; 3],
    };
    let directory = tempfile::tempdir().unwrap();
    let catalog = directory.path();
    std::fs::create_dir(catalog.join("collision")).unwrap();
    ContinentCollision::new(vec![quad(floor), quad(wall)], vec![placed(0), placed(1)])
        .write(&catalog.join(format!("collision/{continent}.bin")))
        .unwrap();
    assert_eq!(tera_server::install_geometry(catalog).unwrap(), (0, 1, 0));
    directory
}

#[tokio::test]
async fn a_monster_comes_around_a_wall_and_goes_home_around_it() {
    const CONTINENT: i32 = 990_002;
    let _ground = install_wall(CONTINENT);
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    db.lock()
        .save_location(1, CONTINENT, [100.0, 0.0, 0.0], 0)
        .unwrap();
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        format!(
            r#"{{"Npcs":[{{
            "Npc": {{"HuntingZoneId": 9, "TemplateId": 502}},
            "Name": "Fierce Wolf", "Level": 5, "MaxHp": 5000,
            "Behavior": {{"Aggressive": true, "AggroRadius": 400.0, "AttackRange": 80.0,
                "AttackDamage": 99999, "AttackCooldownMs": 500}},
            "Spawns": [{{"ZoneId": {CONTINENT}, "X": -280.0, "Y": 0.0, "Z": 0.0}}]
        }}]}}"#
        ),
    )
    .unwrap();
    put(
        &temp,
        "npc_skills.json",
        r#"[{"HuntingZoneId": 9, "TemplateId": 502, "Skills": [{"SkillId": 1106, "DurationMs": 1400, "AttackRange": 80.0}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // The wolf has noticed the player, who gets behind the wall long before it could bite.
    let aggro = client.receive_next::<S_NPC_TARGET_USER>().await;
    assert_eq!(aggro.Status, 1);
    client
        .send(C_PLAYER_LOCATION {
            X: 300.0,
            DestX: 300.0,
            ..Default::default()
        })
        .await;

    // It comes around the wall, bites once and goes back, seen by the dead player.
    let (mut widest, mut dead, mut from) = ([0.0f32; 2], false, None::<[f32; 2]>);
    let home = loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_CREATURE_LIFE => {
                dead |= !S_CREATURE_LIFE::decode(&packet).unwrap().Alive;
            }
            opcode::S_NPC_LOCATION => {
                let step = S_NPC_LOCATION::decode(&packet).unwrap();
                assert_eq!(step.GameId, aggro.Target);
                if let Some([x, y]) = from {
                    let crossed = (x < 200.0) != (step.X < 200.0);
                    assert!(!crossed || y.abs() > 140.0, "through the wall at {y}");
                }
                from = Some([step.X, step.Y]);
                let side = &mut widest[usize::from(dead)];
                *side = side.max(step.Y.abs());
                if dead && step.MoveType == 7 && step.DestX == -280.0 {
                    break step;
                }
            }
            _ => {}
        }
    };
    assert_eq!([home.DestX, home.DestY, home.DestZ], [-280.0, 0.0, 0.0]);
    assert!(widest.iter().all(|&side| side > 150.0), "{widest:?}");
    drop(client);
    server.await.unwrap();
}

/// #24: an NPC with ambient lines says them to whoever stands near, without being spoken to.
#[tokio::test]
async fn an_idle_npc_says_its_lines_in_a_speech_bubble() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "npcs.tsv",
        "header\n777\t77723\t100\t1\t5000\t1.0\t1\tSpeaker\n",
    );
    put(
        &temp,
        "spawns.tsv",
        "header\n5\t777\t77723\t16300\t1253\t-4410\n",
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let speaker = client.receive_next::<S_SPAWN_NPC>().await;
    for _ in 0..2 {
        let line = client.receive_next::<S_QUEST_BALLOON>().await;
        assert_eq!(line.Source, speaker.GameId);
        // The client looks the text up by this reference.
        assert_eq!(line.Message, "@monsterBehavior:777002");
    }
    drop(client);
    server.await.unwrap();
}

/// #25: a guard, like Emun in Shadetree, attacks the monster in its view, and players see its
/// swings and the damage. The player does nothing.
#[tokio::test]
async fn an_allied_guard_fights_the_monster_beside_it() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    for (name, text) in [
        (
            "npc_skills.json",
            r#"[{"HuntingZoneId":99,"TemplateId":165,"Skills":[
                {"SkillId":1101,"DurationMs":700,"HitDelayMs":300,"AttackRange":200.0,"TotalAtk":0.0,
                 "MotionOnly":true,"Impacts":[{"DelayMs":300,"Areas":[{"Radius":250.0}]}]}]}]"#,
        ),
        (
            "npcs.tsv",
            "header\n99\t165\t61\t20\t4000\t1\t1\tGuard\n99\t5022\t62\t5\t3000\t1\t0\tRaider\n",
        ),
        (
            "spawns.tsv",
            "header\n5\t99\t165\t16300\t1253\t-4410\n5\t99\t5022\t16450\t1253\t-4410\n",
        ),
        (
            "content.json",
            r#"{"npcPerceptions":[{"npc":{"huntingZoneId":99,"templateId":165},"shapeId":61,
                "perception":{"aggressive":true,"alertAngle":360,"alertRadius":300,
                    "leashRange":2000,"viewAngle":360,"viewRadius":300}}],
              "npcCombatAi":[{"npc":{"huntingZoneId":99,"templateId":165},
                "attacks":[{"id":101,"action":{"skill":1101},"probability":1.0,
                    "distanceRate":1.0,"cooldownMs":0,"conditions":[]}],"flee":null}]}"#,
        ),
    ] {
        put(&temp, name, text);
    }
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_world_content(&temp.path().join("content.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut ids = std::collections::HashMap::new();
    while ids.len() < 2 {
        let npc = client.receive_next::<S_SPAWN_NPC>().await;
        ids.insert(npc.TemplateId, npc.GameId);
    }
    let (guard, raider) = (ids[&165], ids[&5022]);
    assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.GameId, guard);
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!((hit.Source, hit.Target), (guard, raider));
    assert!(hit.Value > 0);
    let hurt = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!(hurt.Target, raider);
    // It may have struck before the player came into the world.
    assert!(hurt.CurHp <= 3_000 - hit.Value, "{}", hurt.CurHp);
    drop(client);
    server.await.unwrap();
}

/// The skill 1102 of 24:9979 calls 24:9978 at once, which nobody places.
#[tokio::test]
async fn a_skill_calls_a_monster_that_strikes_the_same_player() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[
            {"Npc": {"HuntingZoneId": 24, "TemplateId": 9979}, "Name": "Caller", "Level": 5,
                "MaxHp": 5000, "Behavior": {"Aggressive": true, "AggroRadius": 300.0,
                "AttackRange": 250.0, "AttackDamage": 1, "AttackCooldownMs": 60000},
                "Spawns": [{"ZoneId": 5, "X": 16380.0, "Y": 1253.0, "Z": -4410.0}]},
            {"Npc": {"HuntingZoneId": 24, "TemplateId": 9978}, "Name": "Called", "Level": 5,
                "MaxHp": 5000, "Behavior": {"Aggressive": true, "AggroRadius": 300.0,
                "AttackRange": 250.0, "AttackDamage": 1, "AttackCooldownMs": 500},
                "Spawns": []}
        ]}"#,
    )
    .unwrap();
    put(
        &temp,
        "npc_skills.json",
        r#"[{"HuntingZoneId": 24, "TemplateId": 9979, "Skills": [{"SkillId": 1102,
                "DurationMs": 1400, "AttackRange": 250.0}]},
            {"HuntingZoneId": 24, "TemplateId": 9978, "Skills": [{"SkillId": 1101,
                "DurationMs": 1400, "AttackRange": 250.0}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    let cast = client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(cast.TemplateId, 9979);
    let called = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!((called.HuntingZoneId, called.TemplateId), (24, 9978));
    assert!((called.X - 16_380.0).abs() < 1.0 && (called.Y - 1_253.0).abs() < 1.0);
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!((hit.Source, hit.Target), (called.GameId, player_game_id(1)));
    drop(client);
    server.await.unwrap();
}

/// The client's map shows a pack as one point; its monsters stand around it, villagers stay.
#[tokio::test]
async fn monsters_of_a_pack_do_not_stand_in_each_other() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "npcs.tsv",
        "header\n9\t92\t31\t1\t100\t1\t0\tPixie\n9\t93\t31\t1\t100\t1\t1\tElleon\n",
    );
    let pixies = "5\t9\t92\t16300\t1253\t-4410\n".repeat(10);
    let villagers = "5\t9\t93\t16300\t1253\t-4410\n".repeat(2);
    put(&temp, "spawns.tsv", format!("header\n{pixies}{villagers}"));
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut pack = Vec::new();
    let mut villagers = 0;
    while pack.len() + villagers < 12 {
        let npc = client.receive_next::<S_SPAWN_NPC>().await;
        if npc.TemplateId == 93 {
            assert_eq!((npc.X, npc.Y), (16_300.0, 1_253.0), "a villager moved");
            villagers += 1;
        } else {
            pack.push((npc.X, npc.Y));
        }
    }
    let far = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
    assert!(pack.contains(&(16_300.0, 1_253.0)), "one keeps the point");
    for (index, &one) in pack.iter().enumerate() {
        assert!(far(one, (16_300.0, 1_253.0)) < 300.0);
        for &other in &pack[..index] {
            assert!(far(one, other) > 80.0, "{one:?} and {other:?}");
        }
    }
    drop(client);
    server.await.unwrap();
}

/// A Barrel (760:1010) bursts when it breaks: it casts 1101 and is gone when that is over.
#[tokio::test]
async fn an_object_casts_its_last_skill_before_it_is_gone() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc": {"HuntingZoneId": 760, "TemplateId": 1010}, "Name": "Barrel",
            "Level": 5, "MaxHp": 1, "Behavior": {"AttackDamage": 0},
            "Spawns": [{"ZoneId": 5, "X": 16330.0, "Y": 1253.0, "Z": -4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId": 760, "TemplateId": 1010, "Skills": [{"SkillId": 1101,
            "DurationMs": 700, "AttackRange": 100.0, "MotionOnly": true, "Impacts": [
                {"DelayMs": 10, "TargetingId": -1, "Areas": [{"Radius": 100.0, "Angle": 360.0,
                    "HpChange": {"Points": -7.0}}]}]}]}]"#,
    );
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":150,"AttackAngle":90}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let rules_path = temp.path().join("gameplay.json");
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let barrel = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16_260.0,
            Y: 1_253.0,
            Z: -4_410.0,
            ..Default::default()
        })
        .await;
    let mut seen = Vec::new();
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ACTION_STAGE => {
                let stage = S_ACTION_STAGE::decode(&packet).unwrap();
                if stage.GameId == barrel {
                    seen.push("casts");
                }
            }
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                if hit.Source == barrel {
                    assert_eq!((hit.Target, hit.Value), (player_game_id(1), 7));
                    seen.push("strikes");
                }
            }
            opcode::S_ACTION_END => {
                if S_ACTION_END::decode(&packet).unwrap().GameId == barrel {
                    seen.push("ends");
                }
            }
            opcode::S_NPC_STATUS => {
                let status = S_NPC_STATUS::decode(&packet).unwrap();
                if status.GameId == barrel {
                    assert_eq!(status.Status, 4, "it says nothing but that it is dead");
                    seen.push("is dead");
                }
            }
            opcode::S_DESPAWN_NPC => {
                let gone = S_DESPAWN_NPC::decode(&packet).unwrap();
                assert_eq!((gone.GameId, gone.Type), (barrel, 5));
                break;
            }
            _ => {}
        }
    }
    assert_eq!(seen, ["casts", "strikes", "ends", "is dead"]);
    drop(client);
    server.await.unwrap();
}

/// Only the client's texts say who talks: a click on anybody else opens no empty window.
#[tokio::test]
async fn a_villager_without_a_dialogue_stays_silent() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    for (file, data) in [
        (
            "npcs.tsv",
            "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
             599\t121\t100\t1\t5000\t1.0\t1\tGuide\n\
             599\t122\t100\t1\t5000\t1.0\t1\tGuard\n",
        ),
        (
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
             5\t599\t121\t16290.0\t1253.0\t-4410.0\n\
             5\t599\t122\t16230.0\t1253.0\t-4410.0\n",
        ),
        (
            "villager_dialogues.json",
            r#"[{"HuntingZoneId":599,"TemplateId":121,"TextId":1}]"#,
        ),
    ] {
        std::fs::write(temp.path().join(file), data).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut ids = std::collections::HashMap::new();
    while ids.len() < 2 {
        let npc = client.receive_next::<S_SPAWN_NPC>().await;
        ids.insert(npc.TemplateId, npc.GameId);
    }
    // The first dialog after both clicks is the one of the guide.
    client.send(C_NPC_CONTACT { GameId: ids[&122] }).await;
    client.send(C_NPC_CONTACT { GameId: ids[&121] }).await;
    let dialog = client.receive_next::<S_DIALOG>().await;
    assert_eq!((dialog.GameId, dialog.Key1), (ids[&121], 121));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_party_sees_under_whom_a_boss_hates_most() {
    // An ordinary monster, apart from the last two columns.
    let names = "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname";
    let blank = "\t".repeat(20);
    let npcs = format!(
        "{names}{blank}\tshows_target\tshows_pick\n9\t502\t300\t5\t90000\t1\t0\tBoss{blank}\t1\t0\n"
    );
    let world = Setup::new()
        .file("npcs.tsv", npcs)
        .file(
            "npc_skills.json",
            r#"[{"HuntingZoneId": 9, "TemplateId": 502, "Skills": [
                {"SkillId": 1106, "DurationMs": 1400, "AttackRange": 250.0}]}]"#,
        )
        .file(
            "gameplay.json",
            r#"{"Npcs":[{
                "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
                "Name": "Boss", "Level": 5, "MaxHp": 90000,
                "Behavior": {"Aggressive": true, "AggroRadius": 300.0, "AttackRange": 250.0,
                    "AttackDamage": 1, "AttackCooldownMs": 500},
                "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0, "Z": -4410.0}]
            }]}"#,
        )
        .host(2)
        .await;
    let mut alice = world.alice().await;
    let boss = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let ring = |change| (player_game_id(1), boss, 2, change);
    let next = async |client: &mut TestClient| {
        let ring = client.receive_next::<S_USER_EFFECT>().await;
        (ring.Player, ring.Npc, ring.Kind, ring.Change)
    };
    assert_eq!(next(&mut alice).await, ring(1));
    // Who joins the party sees the ring that is there already, and only as long as it stays.
    let mut boris = world.boris().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    assert_eq!(next(&mut boris).await, ring(1));
    send_empty(&mut boris, opcode::C_LEAVE_PARTY).await;
    assert_eq!(next(&mut boris).await, ring(2));
    let quiet = frames_within(&mut alice, Duration::from_secs(5)).await;
    assert!(all::<S_USER_EFFECT>(&quiet).is_empty());
    drop((alice, boris));
    world.end().await;
}

/// A boss that marks whom its skill is about and kills everybody near with one blow.
#[tokio::test]
async fn hits_count_up_until_a_blow_which_the_party_hears_of_when_it_kills() {
    let world = Setup::new()
        .file(
            "npc_skills.json",
            r#"[{"HuntingZoneId": 10, "TemplateId": 9816, "Skills": [
                {"SkillId": 1106, "DurationMs": 1400, "HitDelayMs": 500,
                 "AttackRange": 250.0, "StageDurationsMs": [1400],
                 "StageAnimSeqs": [[]]}]}]"#,
        )
        .file(
            "player_skills.json",
            r#"[{"TemplateId": 10101, "SkillId": 10100, "AttackRange": 300.0,
                 "AttackAngle": 360.0, "DamageMultiplier": 1.0,
                 "StageDurationsMs": [100]}]"#,
        )
        .file(
            "gameplay.json",
            r#"{"Npcs":[{
                    "Npc": {"HuntingZoneId": 10, "TemplateId": 9816},
                    "Name": "Marker", "Level": 5, "MaxHp": 9000000,
                    "Behavior": {"Aggressive": false, "AttackRange": 250.0,
                        "AttackDamage": 100000000, "AttackCooldownMs": 60000},
                    "Spawns": [{"ZoneId": 5, "X": 16280.0, "Y": 1253.0,
                        "Z": -4410.0}]
                }]}"#,
        )
        .host(2)
        .await;
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    for _ in 0..2 {
        alice
            .send(C_START_SKILL {
                SkillId: action(10_100),
                X: 16_260.0,
                Y: 1_253.0,
                Z: -4_410.0,
                ..Default::default()
            })
            .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let seen = frames_within(&mut alice, Duration::from_secs(3)).await;
    let combo = all::<S_HIT_COMBO>(&seen);
    let combo: Vec<i32> = combo.iter().map(|combo| combo.Hits).collect();
    assert_eq!(combo, [1, 2, 0]);
    let marks = all::<S_SKILL_ATTENTION_TARGET>(&seen);
    assert_eq!((marks[0].Target, marks[0].Stage), (player_game_id(1), 0));
    // The blow struck both of them, and both hear of both.
    let told = frames_within(&mut boris, Duration::from_secs(1)).await;
    for frames in [seen, told] {
        let deaths = all::<S_USER_DEATH>(&frames);
        let mut names: Vec<_> = deaths.iter().map(|death| death.Name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Alice", "Boris"]);
        assert!(deaths.iter().all(|death| death.Killer == "Marker"));
    }
    drop((alice, boris));
    world.end().await;
}
