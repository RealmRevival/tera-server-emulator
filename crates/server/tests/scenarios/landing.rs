// SPDX-License-Identifier: AGPL-3.0-only
//! Whether debuffs land on what a skill strikes, and what both sides are told.

use super::*;

const SURE: u32 = 62_000;
const HOPELESS: u32 = 62_001;
/// A weakening effect of the client (category 1).
const WEAKENING: u32 = 101_200;

fn begins(client_frame: &[u8]) -> Option<u32> {
    (field_u16(client_frame, 2).unwrap() == opcode::S_ABNORMALITY_BEGIN)
        .then(|| S_ABNORMALITY_BEGIN::decode(client_frame).unwrap().Id)
}

/// What a Combo Attack with three debuffs does to a monster: those that began, and the notices.
async fn struck(hunting_zone: u16, template: u32) -> (Vec<u32>, Vec<(u32, u16)>) {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "player_skills.json",
        &format!(
            r#"[{{"TemplateId":10101,"SkillId":10100,"AttackRange":150,"AttackAngle":90,
                 "TargetAbnormalities":[
                    {{"DelayMs":0,"AbnormalityId":{SURE},"Landing":{{"Rate":10.0}}}},
                    {{"DelayMs":0,"AbnormalityId":{HOPELESS},"Landing":{{"Rate":0.000001}}}},
                    {{"DelayMs":0,"AbnormalityId":{WEAKENING},"Landing":{{"Rate":10.0}}}}]}}]"#
        ),
    );
    let slow = r#""DurationMs":10000,"StatEffects":[{"Type":5,"Method":3,"Value":0.5}]"#;
    write(
        "abnormalities.json",
        &format!(
            r#"[{{"Id":{SURE},{slow}}},{{"Id":{HOPELESS},{slow}}},{{"Id":{WEAKENING},{slow}}}]"#
        ),
    );
    write(
        "npcs.tsv",
        &format!(
            "header\n{hunting_zone}\t{template}\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t{}\n",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#
        ),
    );
    write(
        "spawns.tsv",
        &format!("header\n5\t{hunting_zone}\t{template}\t16300\t1253\t-4410\n"),
    );
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let (mut begun, mut failed) = (Vec::new(), Vec::new());
    loop {
        let packet = client.read().await;
        begun.extend(begins(&packet));
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_FAIL => {
                let notice = S_ABNORMALITY_FAIL::decode(&packet).unwrap();
                assert_eq!(notice.Target, hit.Target);
                failed.push((notice.Id, notice.Reason));
            }
            opcode::S_RESPONSE_GAMESTAT_PONG => break,
            _ => {}
        }
    }
    drop(client);
    server.await.unwrap();
    (begun, failed)
}

#[tokio::test]
async fn a_debuff_lands_or_is_resisted_and_the_attacker_is_told() {
    let (begun, failed) = struck(9, 92).await;
    assert_eq!(begun, [SURE, WEAKENING]);
    assert_eq!(failed, [(HOPELESS, 2)]);
}

#[tokio::test]
async fn a_boss_is_immune_to_categories_of_debuffs() {
    // Immune to the categories 1, 2, 3 and 20.
    let (begun, failed) = struck(759, 75_941).await;
    assert_eq!(begun, [SURE]);
    assert_eq!(failed, [(HOPELESS, 2), (WEAKENING, 3)]);
}

#[tokio::test]
async fn a_player_is_told_what_it_resisted() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":1,"MaxHp":5000,
            "Behavior":{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,"AttackDamage":10,
            "AttackCooldownMs":60000},
            "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":9,"TemplateId":502,"Skills":[{{"SkillId":1106,"DurationMs":1400,
                "AttackRange":250.0,"TargetAbnormalities":[
                    {{"DelayMs":0,"AbnormalityId":{HOPELESS},"Landing":{{"Rate":0.000001}}}},
                    {{"DelayMs":0,"AbnormalityId":{WEAKENING},"Landing":{{"Rate":0.0}}}},
                    {{"DelayMs":0,"AbnormalityId":{SURE},"Landing":{{"Rate":0.0,"Forced":true,
                        "Time":[0.0,0.0,0.0,0.5]}}}}]}}]}}]"#
        ),
    );
    write(
        "abnormalities.json",
        &format!(
            r#"[{{"Id":{SURE},"DurationMs":10000}},{{"Id":{HOPELESS},"DurationMs":10000}},
                {{"Id":{WEAKENING},"DurationMs":10000}}]"#
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut resisted = Vec::new();
    // One without a rate never lands and nobody is told; a forced one needs no rate.
    let forced = loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_RESIST => {
                resisted.push(S_ABNORMALITY_RESIST::decode(&packet).unwrap().Id);
            }
            opcode::S_ABNORMALITY_BEGIN => break S_ABNORMALITY_BEGIN::decode(&packet).unwrap(),
            _ => {}
        }
    };
    assert_eq!((forced.Id, forced.Duration), (SURE, 5_000));
    if resisted.is_empty() {
        resisted.push(client.receive_next::<S_ABNORMALITY_RESIST>().await.Id);
    }
    assert_eq!(resisted, [HOPELESS]);
    drop(client);
    server.await.unwrap();
}
