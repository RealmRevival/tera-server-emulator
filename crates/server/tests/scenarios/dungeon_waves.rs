// SPDX-License-Identifier: AGPL-3.0-only
//! Scripted dungeon events that bring parties and go on when the last member is dead.

use super::*;

/// Zone 5 as a small dungeon: entering a territory brings a party of two; their deaths bring the
/// boss and a message.
fn dungeon(directory: &std::path::Path) -> RuntimeCatalog {
    std::fs::write(
        directory.join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":400.0,"AttackAngle":360.0,
             "DamageMultiplier":1.0,"StageDurationsMs":[150]}]"#,
    )
    .unwrap();
    let npc = |template, name| {
        format!(
            r#"{{"Npc":{{"HuntingZoneId":88,"TemplateId":{template}}},"Name":"{name}","Level":2,
                 "MaxHp":100,"Spawns":[]}}"#
        )
    };
    let npcs = [npc(10, "Guard"), npc(20, "Healer"), npc(30, "Boss")].join(",");
    let rules = directory.join("gameplay.json");
    std::fs::write(&rules, format!(r#"{{"Npcs":[{npcs}]}}"#)).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(directory).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    catalog
        .apply_world_content(
            r#"{"dungeonEvents": [
                {"zoneId": 5, "trigger": "initialize", "tasks": [
                    {"action": {"flag": {"name": "open", "value": 1}}}]},
                {"zoneId": 5, "trigger": {"enterTerritory": {"territory": 1}}, "tasks": [
                    {"action": {"flag": {"name": "entered", "value": 1}}}]},
                {"zoneId": 5, "trigger": {"flag": "open, entered"}, "tasks": [
                    {"action": {"spawn": 2}, "waitCleared": [2]},
                    {"action": {"message": {"text": "@dungeon:1", "style": 42}}}]},
                {"zoneId": 5, "trigger": {"eliminate": 2}, "tasks": [
                    {"action": {"spawn": 3}}]}],
            "eventTerritories": [
                {"id": 1, "fence": [[16350, 1200], [16350, 1300], [16450, 1300], [16450, 1200]],
                    "minZ": -4500, "maxZ": -4300},
                {"id": 2, "eventOnly": true, "npcs": [
                    {"npc": {"huntingZoneId": 88, "templateId": 10}, "party": 7,
                        "x": 16380.0, "y": 1253.0, "z": -4410.0},
                    {"npc": {"huntingZoneId": 88, "templateId": 20}, "party": 7,
                        "x": 16900.0, "y": 1253.0, "z": -4410.0}]},
                {"id": 3, "eventOnly": true, "npcs": [
                    {"npc": {"huntingZoneId": 88, "templateId": 30}, "party": 8,
                        "x": 16880.0, "y": 1253.0, "z": -4410.0}]}]}"#,
        )
        .unwrap();
    catalog
}

fn strike(x: f32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: x,
        Y: 1253.0,
        Z: -4410.0,
        DestX: x + 20.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    }
}

#[tokio::test]
async fn an_event_brings_a_party_and_goes_on_after_its_last_death() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let catalog = Arc::new(dungeon(temp.path()));
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    move_to(&mut client, 16400.0).await;
    let mut party = [
        client.receive_next::<S_SPAWN_NPC>().await,
        client.receive_next::<S_SPAWN_NPC>().await,
    ];
    party.sort_by_key(|npc| npc.TemplateId);
    let [guard, healer] = party;
    assert_eq!((guard.TemplateId, healer.TemplateId), (10, 20));

    client.attack(strike(16400.0)).await;
    let gone = client.receive_next::<S_DESPAWN_NPC>().await;
    assert_eq!(gone.GameId, guard.GameId);
    // One of two is dead: neither the message nor the boss may come.
    tokio::time::sleep(Duration::from_millis(600)).await;
    for frame in client.frames_so_far().await {
        let code = field_u16(&frame, 2).unwrap();
        assert!(code != opcode::S_DUNGEON_EVENT_MESSAGE && code != opcode::S_SPAWN_NPC);
    }

    move_to(&mut client, 16880.0).await;
    client.attack(strike(16880.0)).await;
    let (mut boss, mut message, mut healer_gone) = (None, None, false);
    while boss.is_none() || message.is_none() {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            opcode::S_DESPAWN_NPC => {
                healer_gone |= S_DESPAWN_NPC::decode(&frame).unwrap().GameId == healer.GameId;
            }
            opcode::S_SPAWN_NPC => {
                assert!(healer_gone, "the boss comes after the last death");
                boss = Some(S_SPAWN_NPC::decode(&frame).unwrap());
            }
            opcode::S_DUNGEON_EVENT_MESSAGE => {
                assert!(healer_gone, "the event waits for the last death");
                message = Some(S_DUNGEON_EVENT_MESSAGE::decode(&frame).unwrap());
            }
            _ => {}
        }
    }
    assert_eq!(boss.unwrap().TemplateId, 30);
    assert_eq!(message.unwrap().Message, "@dungeon:1");
    drop(client);
    server.await.unwrap();
}

/// A timer the party sees runs out and brings the boss.
#[tokio::test]
async fn a_timer_counts_down_on_the_screen_and_starts_its_event() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let mut catalog = dungeon(temp.path());
    catalog
        .apply_world_content(
            r#"{"dungeonEvents": [
                {"zoneId": 5, "trigger": {"enterTerritory": {"territory": 1}}, "tasks": [
                    {"action": {"timer": {"name": "gate", "action": "start", "forward": false,
                        "value": 2}}}]},
                {"zoneId": 5, "trigger": {"timer": {"name": "gate", "value": 0}}, "tasks": [
                    {"action": {"spawn": 3}}]}]}"#,
        )
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let entered = tokio::time::Instant::now();
    move_to(&mut client, 16400.0).await;
    let timer = client.receive_next::<S_CONTENTS_TIMER>().await;
    let seen = (timer.Shown, timer.Total, timer.Seconds, timer.Direction);
    assert_eq!(seen, (true, 2, 2, 2));
    let boss = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!(boss.TemplateId, 30);
    assert!(entered.elapsed() >= Duration::from_secs(2));
    drop(client);
    server.await.unwrap();
}
