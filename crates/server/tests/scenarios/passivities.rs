// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities that answer hits, reactions and the start of combat.

use super::*;

const SWING: u32 = 10_100;
const ME: u64 = 0x0000_8000_0000_0001;

fn swing() -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | u64::from(SWING),
        X: 17260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    }
}

/// Gives a Warrior the `passivities` (rows of `passivities.json`) as class passives and the
/// catalog minute-long abnormalities: `buffs` and `debuffs`.
fn grant(temp: &tempfile::TempDir, passivities: &[(i32, &str)], buffs: &[u32], debuffs: &[u32]) {
    let write = |name: &str, text: String| std::fs::write(temp.path().join(name), text).unwrap();
    let list = |rows: Vec<String>| format!("[{}]", rows.join(","));
    write(
        "class_skills.json",
        format!(
            r#"{{"0":{}}}"#,
            list(
                passivities
                    .iter()
                    .map(|(id, _)| format!(
                        r#"{{"SkillId":{id},"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true}}"#
                    ))
                    .collect()
            )
        ),
    );
    write(
        "passivities.json",
        list(
            passivities
                .iter()
                .map(|(id, row)| format!(r#"{{"Id":{id},{row}}}"#))
                .collect(),
        ),
    );
    let abnormality = |id: &u32, buff: bool| {
        format!(r#"{{"Id":{id},"DurationMs":60000,"IsBuff":{buff},"Kind":{id}}}"#)
    };
    write(
        "abnormalities.json",
        list(
            buffs
                .iter()
                .map(|id| abnormality(id, true))
                .chain(debuffs.iter().map(|id| abnormality(id, false)))
                .collect(),
        ),
    );
}

/// The abnormalities that have begun or started again so far, as target and ID.
async fn brought(client: &mut TestClient) -> Vec<(u64, u32)> {
    begun_in(&client.frames_so_far().await)
}

/// [`brought`], once the skill the Warrior has started is over.
async fn brought_by_skill(client: &mut TestClient) -> Vec<(u64, u32)> {
    let mut frames = Vec::new();
    loop {
        let packet = client.read().await;
        let over = field_u16(&packet, 2).unwrap() == opcode::S_ACTION_END
            && S_ACTION_END::decode(&packet).unwrap().GameId == ME;
        frames.push(packet);
        if over {
            break;
        }
    }
    frames.extend(client.frames_so_far().await);
    begun_in(&frames)
}

fn begun_in(frames: &[Vec<u8>]) -> Vec<(u64, u32)> {
    let mut brought = Vec::new();
    for packet in frames {
        match field_u16(packet, 2).unwrap() {
            opcode::S_ABNORMALITY_BEGIN => {
                let begin = S_ABNORMALITY_BEGIN::decode(packet).unwrap();
                brought.push((begin.Target, begin.Id));
            }
            opcode::S_ABNORMALITY_REFRESH => {
                let again = S_ABNORMALITY_REFRESH::decode(packet).unwrap();
                brought.push((again.Target, again.Id));
            }
            _ => {}
        }
    }
    brought
}

#[tokio::test]
async fn critical_hits_and_knockdowns_bring_abnormalities() {
    let temp = tempfile::tempdir().unwrap();
    grant(
        &temp,
        &[
            // Every hit is critical.
            (1, r#""Type":155,"Method":2,"Value":10.0,"Condition":25"#),
            // On the attacker: after a knockdown, after a stagger, after crits from behind and
            // from the front.
            (
                2,
                r#""Type":208,"Method":4,"Value":902,"Condition":1,"ConditionValue":2.0"#,
            ),
            (
                3,
                r#""Type":208,"Method":4,"Value":903,"Condition":1,"ConditionValue":1.0"#,
            ),
            (
                4,
                r#""Type":224,"Method":4,"Value":904,"Condition":1,"ConditionValue":2.0"#,
            ),
            (
                5,
                r#""Type":224,"Method":4,"Value":905,"Condition":1,"ConditionValue":1.0"#,
            ),
            // On a target that lies on the ground.
            (
                6,
                r#""Type":225,"Method":4,"Value":906,"Condition":1,"ConditionValue":2.0"#,
            ),
            // Kaia's Soul: "The cooldown of the effect is 60 seconds."
            (
                5012237,
                r#""Type":224,"Method":4,"Value":907,"Condition":0"#,
            ),
            // When combat starts.
            (8, r#""Type":207,"Method":4,"Value":908,"Condition":0"#),
        ],
        &[902, 903, 904, 905, 907, 908],
        &[906],
    );
    // The monster faces away from the Warrior.
    let (mut client, npc, server) = reactions::beside_a_monster(&temp, (9, 92)).await;
    client.send(swing()).await;
    let mut first = brought(&mut client).await;
    first.sort_unstable();
    assert_eq!(
        first,
        [(ME, 902), (ME, 904), (ME, 907), (ME, 908), (npc, 906)]
    );
    // The next one finds the last passivity at rest, and combat already begun.
    tokio::time::sleep(Duration::from_millis(150)).await;
    client.send(swing()).await;
    let second = brought(&mut client).await;
    // On a slow machine the monster has got up and faces the Warrior by then.
    let critical = |&(_, id): &(u64, u32)| matches!(id, 904 | 905);
    assert!(second.iter().any(critical), "{second:?}");
    assert!(!second.iter().any(|&(_, id)| matches!(id, 907 | 908)));
    drop(client);
    server.await.unwrap();
}

/// A Warrior beside a wolf with `max_hp` that bites once, 600 ms after it began, for 40 damage or
/// so and with this `reaction`. The catalog may hold more already.
async fn beside_a_wolf(
    temp: &tempfile::TempDir,
    max_hp: u32,
    reaction: &str,
) -> (TestClient, tokio::task::JoinHandle<()>) {
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "gameplay.json",
        &format!(
            r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":502}},"Name":"Wolf","Level":1,
            "MaxHp":{max_hp},"Behavior":{{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
            "AttackDamage":40,"AttackCooldownMs":60000}},
            "Spawns":[{{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}}]}}]}}"#
        ),
    );
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":9,"TemplateId":502,"Skills":[{{"SkillId":1106,"DurationMs":1400,
                "AttackRange":250.0,
                "Impacts":[{{"DelayMs":600,"Areas":[{{"Radius":250.0,"Reaction":{reaction}}}]}}]}}]}}]"#
        ),
    );
    write(
        "reactions.json",
        r#"[{"Body":10101,"Motion":1,"ReactionId":1010101,"DurationMs":300,"FrontMs":300},
            {"Body":10101,"Motion":2,"ReactionId":1010102,"DurationMs":700,"FrontMs":200}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let client = TestClient::connect(address, "first", 1).await;
    (client, server)
}

/// The next hit on the Warrior.
async fn bitten(client: &mut TestClient) -> S_EACH_SKILL_RESULT {
    loop {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Target == ME {
            return hit;
        }
    }
}

#[tokio::test]
async fn a_player_who_is_thrown_down_gets_what_its_passivities_promise() {
    let temp = tempfile::tempdir().unwrap();
    grant(
        &temp,
        &[
            // "Applies Replenishment I when knocked down", and rows for other cases.
            (
                1,
                r#""Type":201,"Method":2,"Value":901,"Condition":1,"ConditionValue":2.0"#,
            ),
            (
                2,
                r#""Type":201,"Method":2,"Value":902,"Condition":1,"ConditionValue":1.0"#,
            ),
            (
                3,
                r#""Type":201,"Method":4,"Value":903,"Condition":9,"ConditionValue":9.0"#,
            ),
        ],
        &[901, 902, 903],
        &[],
    );
    let knockdown = r#"{"BasicRate":1000000.0,"BasicMotion":2}"#;
    let (mut client, server) = beside_a_wolf(&temp, 5_000, knockdown).await;
    assert!(bitten(&mut client).await.ReactionEnable);
    assert_eq!(
        client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id,
        901,
        "after the hit that did it"
    );
    assert_eq!(brought(&mut client).await, []);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn gear_gives_hp_and_mp_back_at_its_own_pace() {
    let temp = tempfile::tempdir().unwrap();
    grant(
        &temp,
        &[
            // "Recovers ... of total HP every ... seconds", "Replenishes ... MP every ...".
            (
                1,
                r#""Type":51,"Method":3,"Value":0.05,"Condition":0,"TickInterval":2"#,
            ),
            (
                2,
                r#""Type":52,"Method":2,"Value":18.0,"Condition":0,"TickInterval":1"#,
            ),
        ],
        &[],
        &[],
    );
    std::fs::write(
        temp.path().join("player_skills.json"),
        format!(
            r#"[{{"TemplateId":10101,"SkillId":{SWING},"IsNonDamaging":true,"HpCost":400,"MpCost":50,
                "StageDurationsMs":[50]}}]"#
        ),
    )
    .unwrap();
    let (mut client, server) = enter(&temp).await;
    client.send(swing()).await;
    // Both are full until the skill has its price; then each gain comes at its own beat.
    let mut gains = Vec::new();
    while gains.len() < 5 {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_CREATURE_CHANGE_HP => {
                let change = S_CREATURE_CHANGE_HP::decode(&packet).unwrap();
                if change.Diff > 0 {
                    assert_eq!(change.Diff, change.MaxHp / 20);
                    gains.push('h');
                }
            }
            opcode::S_PLAYER_CHANGE_MP => {
                let change = S_PLAYER_CHANGE_MP::decode(&packet).unwrap();
                if change.Diff > 0 {
                    gains.push(if change.Diff == 18 { 'm' } else { 'r' });
                }
            }
            _ => {}
        }
    }
    // 18 twice and the 14 that are left of the 50, with HP at every second beat. The skill came
    // before an odd or an even one.
    let order: String = gains.iter().collect();
    assert!(["mhmrh", "hmmhr"].contains(&order.as_str()), "{order}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_monster_takes_its_share_of_the_damage_back_and_can_die_of_it() {
    for max_hp in [5_000, 3] {
        let temp = tempfile::tempdir().unwrap();
        // Half of the damage, in two parts, and more against players.
        let rows = [
            (1, r#""Type":203,"Method":3,"Value":0.3,"Condition":0"#),
            (2, r#""Type":203,"Method":3,"Value":0.2,"Condition":0"#),
            (
                3,
                r#""Type":203,"Method":3,"Value":0.9,"Condition":0,"MobSize":"Player""#,
            ),
        ];
        grant(&temp, &rows, &[], &[]);
        let (mut client, server) = beside_a_wolf(&temp, max_hp, "null").await;
        let bite = bitten(&mut client).await;
        let recoil = loop {
            let change = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
            if change.Target == bite.Source {
                break change;
            }
        };
        let taken = (bite.Value / 2).min(i64::from(max_hp));
        assert!(taken > 0, "the bite did {}", bite.Value);
        assert_eq!((recoil.Diff, recoil.Source), (-taken, ME));
        assert_eq!(recoil.CurHp, i64::from(max_hp) - taken);
        if recoil.CurHp == 0 {
            let gone = client.receive_next::<S_DESPAWN_NPC>().await;
            assert_eq!((gone.GameId, gone.Type), (bite.Source, 5));
        }
        drop(client);
        server.await.unwrap();
    }
}

/// Hosts a world without monsters with what `temp` holds and enters it.
async fn enter(temp: &tempfile::TempDir) -> (TestClient, tokio::task::JoinHandle<()>) {
    let db = test_store(&temp.path().join("test.db"));
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    (TestClient::connect(address, "first", 1).await, server)
}

/// The next gain of HP comes from ticks of `each`: a session that is late gives several at once.
async fn heals_by(client: &mut TestClient, each: i64) {
    let healed = loop {
        let change = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
        if change.Diff > 0 {
            break change;
        }
    };
    assert!(healed.CurHp < healed.MaxHp, "it may have given more");
    assert_eq!(healed.Diff % each, 0, "{} by {each}", healed.Diff);
}

#[tokio::test]
async fn passivities_strengthen_healing_skills_but_not_other_healing() {
    let temp = tempfile::tempdir().unwrap();
    grant(
        &temp,
        &[
            // 20% more by this skill, and 8.6% more received.
            (
                1,
                r#""Type":165,"Method":3,"Value":1.2,"Condition":25,"SkillCategory":7018"#,
            ),
            (2, r#""Type":110,"Method":3,"Value":1.086,"Condition":15"#),
        ],
        &[],
        &[],
    );
    let write = |name: &str, text: String| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "abnormalities.json",
        r#"[{"Id":900,"DurationMs":60000,"IsBuff":true,"Kind":900,
             "Ticks":[{"Resource":"Hp","IntervalMs":1000,"Value":100.0,"Percent":false}]}]"#
            .into(),
    );
    write(
        "player_skills.json",
        format!(
            r#"[{{"TemplateId":10101,"SkillId":{SWING},"IsNonDamaging":true,"HpCost":1900,
                "Categories":[7018],"StageDurationsMs":[50],
                "SelfAbnormalities":[{{"AbnormalityId":900,"DelayMs":0}}]}}]"#
        ),
    );
    let (mut client, server) = enter(&temp).await;
    client.send(swing()).await;
    heals_by(&mut client, 129).await;
    // The same effect from elsewhere takes its place with its own strength.
    client
        .send(C_CHAT {
            Channel: 0,
            Message: "/@abnormality 900 60000".into(),
        })
        .await;
    client.receive_next::<S_ABNORMALITY_REFRESH>().await;
    heals_by(&mut client, 100).await;
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn glyphs_strengthen_and_stretch_what_a_skill_applies() {
    let temp = tempfile::tempdir().unwrap();
    grant(
        &temp,
        &[
            // For the skill's abnormality of kind 9: a tenth stronger, half as long again.
            (
                1,
                r#""Type":162,"Method":3,"Value":1.1,"Condition":25,"SkillCategory":1009,"AbnormalityKind":9"#,
            ),
            (
                2,
                r#""Type":163,"Method":3,"Value":1.5,"Condition":25,"SkillCategory":1009,"AbnormalityKind":9"#,
            ),
            // The character takes 30% less from kind 13.
            (
                3,
                r#""Type":228,"Method":1,"Value":0.7,"Condition":0,"AbnormalityKind":13"#,
            ),
            (4, r#""Type":1003,"Method":2,"Value":10000.0,"Condition":0"#),
        ],
        &[],
        &[],
    );
    let write = |name: &str, text: String| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "abnormalities.json",
        r#"[{"Id":900,"DurationMs":20000,"IsBuff":true,"Kind":9,
             "StatEffects":[{"Type":3,"Method":2,"Value":50.0,
                             "StatLink":{"SourceType":1003,"Ratio":0.001}}]},
            {"Id":901,"DurationMs":20000,"IsBuff":true,"Kind":10,
             "StatEffects":[{"Type":3,"Method":2,"Value":50.0}]},
            {"Id":902,"DurationMs":20000,"Kind":13,
             "Ticks":[{"Resource":"Hp","IntervalMs":1000,"Value":-40.0,"Percent":false}]}]"#
            .into(),
    );
    write(
        "player_skills.json",
        format!(
            r#"[{{"TemplateId":10101,"SkillId":{SWING},"IsNonDamaging":true,"Categories":[1009],
                "StageDurationsMs":[50],"SelfAbnormalities":[
                    {{"AbnormalityId":900,"DelayMs":0}},{{"AbnormalityId":901,"DelayMs":0}}]}}]"#
        ),
    );
    let (mut client, server) = enter(&temp).await;
    client.send(swing()).await;
    let mut bonus = 0;
    // The first also draws 10 from the caster's 10,000 physical resistance, whatever its glyph.
    for (id, duration, power) in [(900, 30_000, 65), (901, 20_000, 50)] {
        let begin = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
        assert_eq!((begin.Id, begin.Duration), (id, duration));
        bonus += power;
        let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
        assert_eq!(stats.PowerBonus, bonus);
    }
    client
        .send(C_CHAT {
            Channel: 0,
            Message: "/@abnormality 902 20000".into(),
        })
        .await;
    let poison = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
    // 40 less 30%, for each second a slow machine is late.
    assert!(poison.Diff < 0 && poison.Diff % 28 == 0, "{}", poison.Diff);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_hit_shortens_the_cooldown_of_another_skill() {
    const SLASH: u32 = 10_200;
    let temp = tempfile::tempdir().unwrap();
    // Slayer passives in the table: 1.5 s less for category 3023, 5 s for 3028.
    grant(
        &temp,
        &[
            (
                13_040,
                r#""Type":182,"Method":2,"Value":1500.0,"Condition":25,"SkillCategory":3024"#,
            ),
            (
                13_051,
                r#""Type":182,"Method":3,"Value":5000.0,"Condition":25,"SkillCategory":3024"#,
            ),
        ],
        &[],
        &[],
    );
    let (mut client, npc, server) = reactions::beside_a_monster_with(
        &temp,
        (9, 92),
        &format!(
            r#",{{"TemplateId":10101,"SkillId":{SLASH},"IsNonDamaging":true,"Categories":[3023],
                "CooldownMs":10000,"StageDurationsMs":[50]}}"#
        ),
        "[3024]",
    )
    .await;
    let mut slash = swing();
    slash.SkillId = (1u64 << 28) | u64::from(SLASH);
    client.send(slash).await;
    let cooldown = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(cooldown.Milliseconds, 10_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    client.send(swing()).await;
    assert_eq!(
        client.receive_next::<S_EACH_SKILL_RESULT>().await.Target,
        npc
    );
    // Only the skill in the named category, and by the time that has passed besides.
    let left = client.receive_next::<S_DECREASE_COOLTIME_SKILL>().await;
    assert_eq!(left.SkillId, cooldown.SkillId);
    assert!((7_500..8_450).contains(&left.Cooldown), "{}", left.Cooldown);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn some_passivities_judge_a_target_once_per_skill_use() {
    const FLURRY: u32 = 10_300;
    let temp = tempfile::tempdir().unwrap();
    grant(
        &temp,
        &[
            // On the target and on the attacker, once per use and with every hit.
            (
                1,
                r#""Type":156,"Method":4,"Value":901,"Condition":25,"Once":true"#,
            ),
            (2, r#""Type":156,"Method":4,"Value":902,"Condition":25"#),
            (
                3,
                r#""Type":157,"Method":4,"Value":903,"Condition":25,"Once":true"#,
            ),
            (4, r#""Type":157,"Method":4,"Value":904,"Condition":25"#),
        ],
        &[903, 904],
        &[901, 902],
    );
    // One use strikes twice.
    let (mut client, npc, server) = reactions::beside_a_monster_with(
        &temp,
        (9, 92),
        &format!(
            r#",{{"TemplateId":10101,"SkillId":{FLURRY},"StageDurationsMs":[200],"TotalAtk":1.0,
                "Impacts":[{{"DelayMs":0,"Power":1.0,"TargetingId":-1,"Areas":[{{"Radius":250.0,"Atk":1.0}}]}},
                           {{"DelayMs":60,"Power":1.0,"TargetingId":-1,"Areas":[{{"Radius":250.0,"Atk":1.0}}]}}]}}"#
        ),
        "[]",
    )
    .await;
    for _ in 0..2 {
        let mut flurry = swing();
        flurry.SkillId = (1u64 << 28) | u64::from(FLURRY);
        client.send(flurry).await;
        let mut all = brought_by_skill(&mut client).await;
        all.sort_unstable();
        assert_eq!(
            all,
            [
                (ME, 903),
                (ME, 904),
                (ME, 904),
                (npc, 901),
                (npc, 902),
                (npc, 902)
            ]
        );
    }
    drop(client);
    server.await.unwrap();
}
