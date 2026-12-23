// SPDX-License-Identifier: AGPL-3.0-only
//! Players a monster throws down or staggers.

use super::*;

const SWING: u32 = 10_100;
const RETALIATE: u32 = 130_100;
const BLOCK: u32 = 20_100;
/// Skills that carry the caster 200 units ahead within five seconds: by its clip, and as a dash.
const LUNGE: u32 = 30_100;
const DASH: u32 = 27_000;
/// Calls a mount.
const RIDE: u32 = 111_100;
/// The knockdown of a male human Warrior.
const KNOCKDOWN: u64 = (1 << 32) | (2 << 28) | 1_010_102;
/// A boss of the client that nothing throws down.
const BOSS: (u16, u32) = (126, 5000);
const START: [f32; 3] = [17260.0, 1253.0, -4410.0];
/// Where characters enter the world, out of the monster's sight.
const ENTRY_X: f32 = 16260.0;

fn skill(id: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | u64::from(id),
        X: START[0],
        Y: START[1],
        Z: START[2],
        ..Default::default()
    }
}

/// An object nobody passes, 60 wide and `x` along the row the tests stand in.
pub fn put_gate(temp: &tempfile::TempDir, x: f32) {
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "npcs.tsv",
        "header\n9\t300\t31\t1\t100000\t1\t0\tGate\t0\t0\t0\t0\t0\t0\t0\t10\t1\t0\t0\t0\t\
         [{\"radius\":30,\"angle\":0,\"distance\":0,\"z\":0,\"height\":200}]\t0\t0\t0\t1\t0\n",
    );
    write(
        "spawns.tsv",
        &format!("header\n5\t9\t300\t{x}\t1253\t-4410\n"),
    );
}

/// A Warrior and a wolf 1,000 units away. Its first skill at `START` or a step there brings the
/// Warrior beside the wolf, which then bites once, 400 ms after it began, with an area that has this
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
            "Spawns":[{"ZoneId":5,"X":17280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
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
        r#"[{"Id":900,"DurationMs":60000,"TooltipValues":[{"EffectType":211,"Value":0.0}]},
            {"Id":21100,"DurationMs":60000,"IsBuff":true},
            {"Id":301,"DurationMs":60000,"IsBuff":true},{"Id":7,"DurationMs":60000,"IsBuff":true},
            {"Id":500800,"DurationMs":60000},
            {"Id":8,"DurationMs":60000,"TooltipValues":[{"EffectType":232,"Value":0.0}]}]"#,
    );
    write(
        "player_skills.json",
        &format!(
            r#"[{{"TemplateId":10101,"SkillId":{SWING},"StageDurationsMs":[5000]}},
                {{"TemplateId":10101,"SkillId":{RETALIATE},"GetsUp":true,"StageDurationsMs":[300]}},
                {{"TemplateId":10101,"SkillId":{BLOCK},"Defence":{{}}}},
                {{"TemplateId":10101,"SkillId":{LUNGE},"RootMotionDistance":200.0,
                  "StageDurationsMs":[5000]}},
                {{"TemplateId":10101,"SkillId":{DASH},"AttackRange":200.0,
                  "Dash":{{"Speed":40.0}},"StageDurationsMs":[5000]}}]"#
        ),
    );
    write(
        "item_use.json",
        &format!(
            r#"[{{"TemplateId":77,"Category":"skillbook","LinkSkillId":{RIDE},"VehicleId":261}}]"#
        ),
    );
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute(
            "INSERT INTO character_learned_skills VALUES (1, ?1)",
            [RIDE],
        )
        .unwrap();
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
    let (mut client, server) = beside_a_wolf(&temp, CERTAIN, 2_000).await;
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
async fn a_hit_finds_the_player_on_the_way_of_its_skill() {
    for way in [LUNGE, DASH] {
        let temp = tempfile::tempdir().unwrap();
        let (mut client, server) = beside_a_wolf(&temp, CERTAIN, 300).await;
        // Away from the wolf, which would stop a dash.
        let away = C_START_SKILL {
            Heading: i16::MIN,
            ..skill(way)
        };
        client.send(away).await;
        let (hit, before) = bitten(&mut client).await;
        let cut = before
            .iter()
            .filter(|packet| field_u16(packet, 2).unwrap() == opcode::S_ACTION_END)
            .map(|packet| S_ACTION_END::decode(packet).unwrap())
            .next_back()
            .expect("the skill goes on");
        assert_eq!((cut.SkillId, cut.Type), (skill(way).SkillId, 9));
        // Neither back at the start nor at the end already.
        let covered = START[0] - cut.X;
        assert!((5.0..195.0).contains(&covered), "{way} covered {covered}");
        assert_eq!(hit.ReactionX, cut.X);
        let up = own_end(&mut client).await;
        assert_eq!((up.SkillId, up.X), (KNOCKDOWN, cut.X));
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_rider_gets_off_by_a_skill_or_a_knockdown_but_not_by_a_refused_skill() {
    for by_skill in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let (mut client, server) = beside_a_wolf(&temp, CERTAIN, 700).await;
        let far = |id| C_START_SKILL {
            X: ENTRY_X,
            ..skill(id)
        };
        client.send(far(RIDE)).await;
        assert_eq!(client.receive_next::<S_MOUNT_VEHICLE>().await.Id, 261);
        // Nobody can get up who stands: the rider stays on.
        client.send(far(RETALIATE)).await;
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_UNMOUNT_VEHICLE => panic!("a refused skill took the mount away"),
                opcode::S_CANNOT_START_SKILL => break,
                _ => {}
            }
        }
        if by_skill {
            client.send(skill(SWING)).await;
        } else {
            move_to(&mut client, START[0]).await;
        }
        // The client learns of it before the skill, or after the hit, and of its speed.
        let (mut hit, mut off) = (false, false);
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_EACH_SKILL_RESULT => hit = true,
                opcode::S_ACTION_STAGE
                    if S_ACTION_STAGE::decode(&packet).unwrap().GameId == player_game_id(1) =>
                {
                    panic!("the skill begins on the mount")
                }
                opcode::S_UNMOUNT_VEHICLE => off = true,
                opcode::S_PLAYER_STAT_UPDATE if off => break,
                _ => {}
            }
        }
        assert_eq!(hit, !by_skill);
        drop(client);
        server.await.unwrap();
    }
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
        move_to(&mut client, START[0]).await;
        let (hit, _) = bitten(&mut client).await;
        assert_eq!(hit.ReactionSkillId, KNOCKDOWN);
        let end = if by_skill {
            client.send(skill(RETALIATE)).await;
            own_end(&mut client).await
        } else {
            let cancel = C_CANCEL_SKILL {
                SkillId: KNOCKDOWN,
                Type: 2,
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
        move_to(&mut client, START[0]).await;
        let (hit, before) = bitten(&mut client).await;
        assert_eq!(hit.ReactionEnable, down);
        // Whatever the hit causes follows it.
        assert!(
            before
                .iter()
                .all(|packet| field_u16(packet, 2).unwrap() != opcode::S_ABNORMALITY_BEGIN)
        );
        if stunned {
            client.receive_next::<S_ABNORMALITY_BEGIN>().await;
        } else {
            // The knockdown is over long after a stun would have begun.
            loop {
                let packet = client.read().await;
                match field_u16(&packet, 2).unwrap() {
                    opcode::S_ABNORMALITY_BEGIN => panic!("a stun on top of the knockdown"),
                    opcode::S_ACTION_END
                        if S_ACTION_END::decode(&packet).unwrap().SkillId == KNOCKDOWN =>
                    {
                        break;
                    }
                    _ => {}
                }
            }
        }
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
    // The end of the bite takes the same way as its results, after them.
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => panic!("the block let a reaction through"),
            opcode::S_ACTION_END
                if S_ACTION_END::decode(&packet).unwrap().GameId != player_game_id(1) =>
            {
                break;
            }
            _ => {}
        }
    }
    drop(client);
    server.await.unwrap();
}

/// A monster that a Warrior beside it can throw down, with an attack that strikes late.
pub(super) async fn beside_a_monster(
    temp: &tempfile::TempDir,
    key: (u16, u32),
) -> (TestClient, u64, tokio::task::JoinHandle<()>) {
    beside_a_monster_with(temp, key, "", "[]").await
}

/// [`beside_a_monster`] with `more` skills, and `categories` for the ordinary one.
pub(super) async fn beside_a_monster_with(
    temp: &tempfile::TempDir,
    (hunting_zone, template): (u16, u32),
    more: &str,
    categories: &str,
) -> (TestClient, u64, tokio::task::JoinHandle<()>) {
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "npcs.tsv",
        &format!(
            "header\n{hunting_zone}\t{template}\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t10\t0\t0\t0\t0\t{}\t0\t0\t0\t0\t42\n",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#
        ),
    );
    write(
        "spawns.tsv",
        &format!("header\n5\t{hunting_zone}\t{template}\t17300\t1253\t-4410\n"),
    );
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":{hunting_zone},"TemplateId":{template},"Skills":[{{"SkillId":1106,
                "DurationMs":9000,"AttackRange":250.0,
                "Impacts":[{{"DelayMs":8000,"Areas":[{{"Radius":250.0}}]}}]}}]}}]"#
        ),
    );
    write(
        "player_skills.json",
        &format!(
            r#"[{{"TemplateId":10101,"SkillId":{SWING},"StageDurationsMs":[100],"TotalAtk":1.0,
                "Categories":{categories},
                "Impacts":[{{"DelayMs":0,"Power":1.0,"TargetingId":-1,"Areas":[{{"Radius":250.0,"Atk":1.0,
                    "Reaction":{{"BasicRate":100000.0,"BasicMotion":2}}}}]}}]}}{more}]"#
        ),
    );
    write(
        "reactions.json",
        r#"[{"Npc":true,"Body":42,"Motion":2,"ReactionId":4202,"DurationMs":500,"FrontMs":200},
            {"Npc":true,"Body":42,"Motion":1,"ReactionId":4201,"DurationMs":500}]"#,
    );
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let npc = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    (client, npc, server)
}

#[tokio::test]
async fn a_thrown_down_monster_breaks_off_its_attack_and_a_boss_does_not() {
    let fallen = (1 << 32) | (2 << 28) | 4202;
    // An ordinary monster, and a boss of the client whose balance nothing moves.
    for (key, falls) in [((9, 92), true), (BOSS, false)] {
        let temp = tempfile::tempdir().unwrap();
        let (mut client, npc, server) = beside_a_monster(&temp, key).await;
        // The first hit provokes it; the second one falls into its attack.
        client.send(skill(SWING)).await;
        let first = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        assert_eq!((first.Target, first.ReactionEnable), (npc, falls));
        if falls {
            assert_eq!(first.ReactionSkillId, fallen);
            let up = loop {
                let end = client.receive_next::<S_ACTION_END>().await;
                if end.GameId == npc {
                    break end;
                }
            };
            assert_eq!(
                (up.SkillId, up.ActionId, up.Type),
                (fallen, first.ReactionId, 0)
            );
        }
        let attack = loop {
            let stage = client.receive_next::<S_ACTION_STAGE>().await;
            if stage.GameId == npc {
                break stage;
            }
        };
        client.send(skill(SWING)).await;
        let mut broken_off = None;
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_ACTION_END => {
                    let end = S_ACTION_END::decode(&packet).unwrap();
                    if end.GameId == npc {
                        broken_off = Some((end.SkillId, end.Type));
                    }
                }
                opcode::S_EACH_SKILL_RESULT => break,
                _ => {}
            }
        }
        assert_eq!(broken_off, falls.then_some((attack.SkillId, 9)));
        drop(client);
        server.await.unwrap();
    }
}

/// Abnormality 21100 ends with a knockdown (condition 2 with value 2), 301 with any reaction, 7
/// with nothing.
#[tokio::test]
async fn a_knockdown_ends_the_buffs_that_ask_for_it() {
    let temp = tempfile::tempdir().unwrap();
    let (mut client, server) = beside_a_wolf(&temp, CERTAIN, 700).await;
    for id in [21_100, 301, 7] {
        client
            .send(C_CHAT {
                Channel: 0,
                Message: format!("/@abnormality {id} 60000"),
            })
            .await;
        assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, id);
    }
    move_to(&mut client, START[0]).await;
    let (hit, mut packets) = bitten(&mut client).await;
    assert!(hit.ReactionEnable);
    // Up to the end of the reaction.
    loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).unwrap() == opcode::S_ACTION_END
            && S_ACTION_END::decode(&packet).unwrap().GameId == player_game_id(1)
        {
            break;
        }
        packets.push(packet);
    }
    let ends: Vec<_> = packets
        .iter()
        .filter(|packet| field_u16(packet, 2).unwrap() == opcode::S_ABNORMALITY_END)
        .map(|packet| S_ABNORMALITY_END::decode(packet).unwrap().Id)
        .collect();
    assert_eq!(ends, [301, 21_100]);
    drop(client);
    server.await.unwrap();
}

/// Sleep (500800) ends with any hit that costs HP, before the debuff of that hit begins; fear
/// (effect 232) with any reaction, though its own rule names none.
#[tokio::test]
async fn a_bite_wakes_a_sleeper_and_a_knockdown_ends_fear() {
    for (reaction, over) in [("null", vec![500_800]), (CERTAIN, vec![500_800, 8])] {
        let temp = tempfile::tempdir().unwrap();
        let (mut client, server) = beside_a_wolf(&temp, reaction, 700).await;
        for id in [500_800, 8, 7] {
            client
                .send(C_CHAT {
                    Channel: 0,
                    Message: format!("/@abnormality {id} 60000"),
                })
                .await;
            assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, id);
        }
        move_to(&mut client, START[0]).await;
        let (hit, mut packets) = bitten(&mut client).await;
        assert_eq!(hit.ReactionEnable, reaction == CERTAIN);
        // The stun of the bite comes last; a knockdown keeps it away.
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_ABNORMALITY_BEGIN => {
                    assert_eq!(S_ABNORMALITY_BEGIN::decode(&packet).unwrap().Id, 900);
                    break;
                }
                opcode::S_ACTION_END if hit.ReactionEnable => {
                    if S_ACTION_END::decode(&packet).unwrap().GameId == player_game_id(1) {
                        break;
                    }
                }
                _ => packets.push(packet),
            }
        }
        let mut ends: Vec<_> = packets
            .iter()
            .filter(|packet| field_u16(packet, 2).unwrap() == opcode::S_ABNORMALITY_END)
            .map(|packet| S_ABNORMALITY_END::decode(packet).unwrap().Id)
            .collect();
        ends.sort_unstable_by_key(|&id| std::cmp::Reverse(id));
        assert_eq!(ends, over);
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_pull_moves_a_monster_that_a_second_strike_then_finds() {
    // The monster stands 200 units ahead. The first strike pulls it by 150; the second reaches
    // no farther than 60 units.
    const PULL: u32 = 390_100;
    let more = format!(
        r#",{{"TemplateId":10101,"SkillId":{PULL},"StageDurationsMs":[900],"TotalAtk":1.0,"Impacts":[
            {{"DelayMs":100,"Power":1.0,"TargetingId":-1,"Areas":[{{"Radius":300.0,"Atk":1.0,
              "Reaction":{{"MiniRate":100000.0,"MiniMotion":1,"Push":{{"Pull":true,"Value":150.0,
                "Speed":300.0,"EndSpeed":300.0}}}}}}]}},
            {{"DelayMs":400,"Power":1.0,"TargetingId":-1,"Areas":[{{"Radius":60.0,"Atk":1.0}}]}}]}}"#
    );
    // An ordinary monster, and a boss that nothing moves.
    for (key, pulled) in [((9, 92), true), (BOSS, false)] {
        let temp = tempfile::tempdir().unwrap();
        let (mut client, npc, server) = beside_a_monster_with(&temp, key, &more, "[]").await;
        let request = C_START_SKILL {
            X: 17_100.0,
            ..skill(PULL)
        };
        client.send(request).await;
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        assert_eq!((hit.Target, hit.ReactionPush), (npc, pulled));
        let mut hits = 1;
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_EACH_SKILL_RESULT => hits += 1,
                opcode::S_ACTION_END
                    if S_ACTION_END::decode(&packet).unwrap().GameId == player_game_id(1) =>
                {
                    break;
                }
                _ => {}
            }
        }
        if pulled {
            assert_eq!((hit.ReactionX, hit.ReactionY), (17_150.0, 1_253.0));
            assert_eq!(hits, 2);
        }
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_monster_pulls_a_player_who_ends_beside_it() {
    let pull = r#"{"BasicRate":1000000.0,"BasicMotion":1,
        "Push":{"Pull":true,"Relative":true,"Value":50.0,"Speed":600.0,"EndSpeed":600.0}}"#;
    let temp = tempfile::tempdir().unwrap();
    let (mut client, server) = beside_a_wolf(&temp, pull, 300).await;
    // 180 units in front of the wolf.
    client
        .send(C_START_SKILL {
            X: 17_100.0,
            ..skill(SWING)
        })
        .await;
    let (hit, _) = bitten(&mut client).await;
    assert!(hit.ReactionEnable && hit.ReactionPush);
    assert_eq!(hit.ReactionHeading, 0, "it does not turn");
    assert!((hit.ReactionX - 17_230.0).abs() < 2.0, "{}", hit.ReactionX);
    // The client has not told anything of its way: it is there all the same.
    let end = own_end(&mut client).await;
    let end = if end.Type == 9 {
        own_end(&mut client).await
    } else {
        end
    };
    assert_eq!((end.ActionId, end.X), (hit.ReactionId, hit.ReactionX));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_gate_stops_a_pulled_player() {
    let pull = r#"{"BasicRate":1000000.0,"BasicMotion":1,
        "Push":{"Pull":true,"Relative":true,"Value":50.0,"Speed":600.0,"EndSpeed":600.0}}"#;
    let temp = tempfile::tempdir().unwrap();
    // Between the player at 17,100 and the wolf at 17,280.
    put_gate(&temp, 17_180.0);
    let (mut client, server) = beside_a_wolf(&temp, pull, 300).await;
    client
        .send(C_START_SKILL {
            X: 17_100.0,
            ..skill(SWING)
        })
        .await;
    let (hit, _) = bitten(&mut client).await;
    assert!(hit.ReactionPush);
    // Its 30 and the player's own 10 before the middle of the gate.
    assert!((hit.ReactionX - 17_140.0).abs() < 1.0, "{}", hit.ReactionX);
    drop(client);
    server.await.unwrap();
}
