// SPDX-License-Identifier: AGPL-3.0-only
//! Players a monster throws down or staggers.

use super::*;

const SWING: u32 = 10_100;
const RETALIATE: u32 = 130_100;
const BLOCK: u32 = 20_100;
/// The knockdown of a male human Warrior.
const KNOCKDOWN: u64 = (1 << 32) | (2 << 28) | 1_010_102;
const START: [f32; 3] = [16260.0, 1253.0, -4410.0];

fn skill(id: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | u64::from(id),
        X: START[0],
        Y: START[1],
        Z: START[2],
        ..Default::default()
    }
}

/// A Warrior beside a wolf that bites once, 400 ms after it began, with an area that has this
/// `reaction`. A knockdown takes `lasts` ms, of which 200 to fall.
async fn beside_a_wolf(
    temp: &tempfile::TempDir,
    reaction: &str,
    lasts: u32,
) -> (TestClient, tokio::task::JoinHandle<()>) {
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
                    {{"DelayMs":400,"AbnormalityId":900,"Landing":{{"Rate":10.0}}}}],
                "Impacts":[{{"DelayMs":400,"Areas":[{{"Radius":250.0,"Reaction":{reaction}}}]}}]}}]}}]"#
        ),
    );
    write(
        "abnormalities.json",
        r#"[{"Id":900,"DurationMs":60000,"TooltipValues":[{"EffectType":211,"Value":0.0}]}]"#,
    );
    write(
        "player_skills.json",
        &format!(
            r#"[{{"TemplateId":10101,"SkillId":{SWING},"StageDurationsMs":[5000]}},
                {{"TemplateId":10101,"SkillId":{RETALIATE},"GetsUp":true,"StageDurationsMs":[300]}},
                {{"TemplateId":10101,"SkillId":{BLOCK},"Defence":{{}}}}]"#
        ),
    );
    write(
        "reactions.json",
        &format!(
            r#"[{{"Body":10101,"Motion":1,"ReactionId":1010101,"DurationMs":300,"FrontMs":300}},
                {{"Body":10101,"Motion":2,"ReactionId":1010102,"DurationMs":{lasts},"FrontMs":200,
                  "Distance":-100.0}}]"#
        ),
    );
    blocks::grant_block_value(temp, 1_000_000);
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let client = TestClient::connect(address, "first", 1).await;
    (client, server)
}

/// Reads up to the bite and returns it, with what else happened before.
async fn bitten(client: &mut TestClient) -> (S_EACH_SKILL_RESULT, Vec<Vec<u8>>) {
    let mut before = Vec::new();
    loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).unwrap() == opcode::S_EACH_SKILL_RESULT {
            let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
            if hit.Target == player_game_id(1) {
                return (hit, before);
            }
        }
        before.push(packet);
    }
}

async fn own_end(client: &mut TestClient) -> S_ACTION_END {
    loop {
        let end = client.receive_next::<S_ACTION_END>().await;
        if end.GameId == player_game_id(1) {
            return end;
        }
    }
}

const CERTAIN: &str =
    r#"{"BasicRate":1000000.0,"BasicMotion":2,"MiniRate":1000000.0,"MiniMotion":1}"#;

#[tokio::test]
async fn a_player_thrown_down_cannot_act_until_the_reaction_ends() {
    let temp = tempfile::tempdir().unwrap();
    let (mut client, server) = beside_a_wolf(&temp, CERTAIN, 700).await;
    client.send(skill(SWING)).await;
    let (hit, before) = bitten(&mut client).await;
    // The swing ends first, for the reason of a reaction.
    let cut = before
        .iter()
        .filter(|packet| field_u16(packet, 2).unwrap() == opcode::S_ACTION_END)
        .map(|packet| S_ACTION_END::decode(packet).unwrap())
        .next_back()
        .expect("the swing goes on");
    assert_eq!((cut.SkillId, cut.Type), (skill(SWING).SkillId, 9));
    assert!(hit.ReactionEnable && !hit.ReactionPush);
    assert_eq!(hit.ReactionSkillId, KNOCKDOWN);
    // It turns to the wolf, which stands ahead in the direction of heading zero.
    assert_eq!((hit.ReactionHeading, hit.ReactionX), (0, START[0]));

    // Nothing starts and nobody walks while it lies there.
    client.send(skill(SWING)).await;
    assert_eq!(
        client.receive_next::<S_CANNOT_START_SKILL>().await.SkillId,
        skill(SWING).SkillId
    );
    let up = own_end(&mut client).await;
    assert_eq!((up.SkillId, up.Type), (KNOCKDOWN, 0));
    assert_eq!(up.ActionId, hit.ReactionId);
    client.send(skill(SWING)).await;
    let played = client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(played.SkillId, skill(SWING).SkillId);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_player_gets_up_with_a_skill_or_by_moving() {
    // Retaliate gets up at once; moving does once it has lain there for half a second.
    for by_skill in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let (mut client, server) = beside_a_wolf(&temp, CERTAIN, 60_000).await;
        // Nobody can get up who does not lie on the ground.
        client.send(skill(RETALIATE)).await;
        client.receive_next::<S_CANNOT_START_SKILL>().await;
        let (hit, _) = bitten(&mut client).await;
        assert_eq!(hit.ReactionSkillId, KNOCKDOWN);
        let end = if by_skill {
            client.send(skill(RETALIATE)).await;
            own_end(&mut client).await
        } else {
            let cancel = C_CANCEL_SKILL {
                SkillId: KNOCKDOWN,
                Type: 2,
                ..Default::default()
            };
            client.send(cancel.clone()).await;
            tokio::time::sleep(std::time::Duration::from_millis(750)).await;
            client.send(cancel).await;
            own_end(&mut client).await
        };
        assert_eq!(end.SkillId, KNOCKDOWN);
        assert_eq!(end.Type, if by_skill { 5 } else { 7 });
        if by_skill {
            let played = client.receive_next::<S_ACTION_STAGE>().await;
            assert_eq!(played.SkillId, skill(RETALIATE).SkillId);
        }
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_knockdown_keeps_the_stun_of_its_hit_away_and_a_stun_the_stagger() {
    // The hit authors a knockdown, a stun and a stagger.
    let stagger = r#"{"MiniRate":1000000.0,"MiniMotion":1}"#;
    for (reaction, down, stunned) in [(CERTAIN, true, false), (stagger, false, true)] {
        let temp = tempfile::tempdir().unwrap();
        let (mut client, server) = beside_a_wolf(&temp, reaction, 700).await;
        let (hit, _) = bitten(&mut client).await;
        assert_eq!(hit.ReactionEnable, down);
        client
            .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
            .await;
        let mut begun = false;
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_ABNORMALITY_BEGIN => begun = true,
                opcode::S_RESPONSE_GAMESTAT_PONG => break,
                _ => {}
            }
        }
        assert_eq!(begun, stunned, "{reaction}");
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_block_prevents_the_knockdown() {
    let temp = tempfile::tempdir().unwrap();
    let (mut client, server) = beside_a_wolf(&temp, CERTAIN, 700).await;
    client
        .send(C_PRESS_SKILL {
            SkillId: (1u64 << 28) | u64::from(BLOCK),
            Press: true,
            X: START[0],
            Y: START[1],
            Z: START[2],
            Heading: 0,
        })
        .await;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_DEFEND_SUCCESS => break,
            opcode::S_EACH_SKILL_RESULT => panic!("the bite got through"),
            _ => {}
        }
    }
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => panic!("the block let a reaction through"),
            opcode::S_RESPONSE_GAMESTAT_PONG => break,
            _ => {}
        }
    }
    drop(client);
    server.await.unwrap();
}
