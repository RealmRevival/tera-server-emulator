// SPDX-License-Identifier: AGPL-3.0-only
//! What gets through a held block, what it costs, and whom it shelters.
use super::*;

const HELD: u32 = 20100;
const WALL: u32 = 290_100;
const DEBUFF: u32 = 62_000;
const BITE: u32 = 1106;

/// Gives every Warrior and Lancer of the world a passivity with this block value.
pub(super) fn grant_block_value(temp: &tempfile::TempDir, value: u32) {
    let grant = r#"[{"SkillId":1,"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true}]"#;
    std::fs::write(
        temp.path().join("class_skills.json"),
        format!(r#"{{"0":{grant},"1":{grant}}}"#),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("passivities.json"),
        format!(r#"[{{"Id":1,"Type":109,"Method":2,"Value":{value}.0,"Condition":16}}]"#),
    )
    .unwrap();
}

/// A wolf beside two characters of `class`. Its bite strikes everyone around it, pushes them and
/// leaves a debuff that halves the block value. `bite` adds fields to the bite, `block_value` is what a block absorbs.
async fn pack(
    temp: &tempfile::TempDir,
    class: i32,
    (attack_damage, bite): (u32, &str),
    block_value: u32,
    clients: usize,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    let db: Database = Arc::new(Mutex::new(
        Store::open(&temp.path().join("test.db")).unwrap(),
    ));
    for (account, name) in [("first", "Alice"), ("second", "Boris")] {
        db.lock()
            .create(
                account,
                &C_CREATE_USER {
                    Name: name.into(),
                    Class: class,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    write(
        "gameplay.json",
        &format!(
            r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":502}},"Name":"Wolf","Level":5,
                "MaxHp":5000,"Behavior":{{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
                "AttackDamage":{attack_damage},"AttackCooldownMs":500}},
                "Spawns":[{{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}}]}}]}}"#
        ),
    );
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":9,"TemplateId":502,"Skills":[{{"SkillId":{BITE},"DurationMs":1400,
                "AttackRange":250.0,"Impacts":[{{"DelayMs":0,"Areas":[
                    {{"Radius":250.0,"Reaction":{{"MiniRate":1000000.0,"MiniMotion":1}}}}]}}],"TargetAbnormalities":[
                {{"DelayMs":0,"AbnormalityId":{DEBUFF},"Landing":{{"Rate":10.0}}}}]{bite}}}]}}]"#
        ),
    );
    let template = 10_101 + class;
    write(
        "player_skills.json",
        &format!(
            r#"[{{"TemplateId":{template},"SkillId":{HELD},"Defence":{{"AllyZone":{{"Radius":125.0,"Exact":true}}}}}},
                {{"TemplateId":{template},"SkillId":{WALL},"Defence":{{"AllyZone":
                    {{"Radius":1550.0,"MinRadius":1200.0,"Angle":9.0,"Offset":-1450.0,"Exact":true}}}}}}]"#
        ),
    );
    write(
        "abnormalities.json",
        &format!(
            r#"[{{"Id":{DEBUFF},"DurationMs":60000,"BlockScale":0.5}},{{"Id":201811,"DurationMs":10000}}]"#
        ),
    );
    write(
        "reactions.json",
        &format!(r#"[{{"Body":{template},"Motion":1,"ReactionId":1,"DurationMs":100}}]"#),
    );
    grant_block_value(temp, block_value);
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    host_test_world(db, Arc::new(catalog), None, clients).await
}

fn hold(skill: u32) -> C_PRESS_SKILL {
    C_PRESS_SKILL {
        SkillId: (1u64 << 28) | u64::from(skill),
        Press: true,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        Heading: 0,
    }
}

/// Holds the block `skill`. A bite staggers for a moment in which no skill starts, so a refused
/// press is repeated until the block stands.
async fn raise(client: &mut TestClient, skill: u32) {
    loop {
        client.send(hold(skill)).await;
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_ACTION_STAGE
                    if S_ACTION_STAGE::decode(&packet).unwrap().SkillId == hold(skill).SkillId =>
                {
                    return;
                }
                opcode::S_CANNOT_START_SKILL => break,
                _ => {}
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// What one bite did to a player.
#[derive(Debug, Default, PartialEq)]
struct Bite {
    damage: i64,
    pushed: bool,
    debuffed: bool,
    /// Stamina named by `S_DEFEND_SUCCESS`.
    defended: Option<u32>,
    protected: bool,
}

/// Reads until a bite on `player` is over: the next one starts.
async fn bite(client: &mut TestClient, player: u64) -> Bite {
    let mut seen = Bite::default();
    let mut struck = false;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ACTION_STAGE => {
                let stage = S_ACTION_STAGE::decode(&packet).unwrap();
                if stage.SkillId & 0xffff == u64::from(BITE) && struck {
                    return seen;
                }
            }
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                if hit.Target == player {
                    (seen.damage, seen.pushed, struck) = (hit.Value, hit.ReactionEnable, true);
                }
            }
            opcode::S_ABNORMALITY_BEGIN => {
                let begun = S_ABNORMALITY_BEGIN::decode(&packet).unwrap();
                seen.debuffed |= (begun.Target, begun.Id) == (player, DEBUFF);
            }
            opcode::S_ABNORMALITY_REFRESH => {
                let begun = S_ABNORMALITY_REFRESH::decode(&packet).unwrap();
                seen.debuffed |= (begun.Target, begun.Id) == (player, DEBUFF);
            }
            opcode::S_DEFEND_SUCCESS => {
                let defended = S_DEFEND_SUCCESS::decode(&packet).unwrap();
                if defended.GameId == player {
                    assert!(!defended.Perfect && seen.damage == 0, "sent before the hit");
                    (seen.defended, struck) = (Some(defended.Stamina), true);
                }
            }
            opcode::S_PROTECT => {
                assert_eq!(S_PROTECT::decode(&packet).unwrap().GameId, player);
                (seen.protected, struck) = (true, true);
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn what_leaks_through_a_block_neither_pushes_nor_debuffs() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack(&temp, 0, (300, ""), 100, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let player = player_game_id(1);

    let open = bite(&mut client, player).await;
    assert!(
        open.damage > 100 && open.pushed && open.debuffed,
        "{open:?}"
    );
    let open_damage = open.damage;
    raise(&mut client, HELD).await;
    // Bites from before the block are still queued.
    let mut blocked = open;
    while blocked.defended.is_none() {
        assert!(blocked.pushed, "{blocked:?}");
        blocked = bite(&mut client, player).await;
    }
    assert_eq!(
        blocked,
        Bite {
            // The debuff of the open bite halves the block value.
            damage: open_damage - 50,
            defended: Some(0),
            ..Default::default()
        }
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_block_without_a_value_costs_the_damage_in_stamina_and_breaks() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack(&temp, 0, (950, ""), 0, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let player = player_game_id(1);
    raise(&mut client, HELD).await;

    // The first bite is paid for; the second one costs more than what is left.
    client.receive_next::<S_DEFEND_SUCCESS>().await;
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert!(hit.Value > 750 && !hit.ReactionEnable, "{}", hit.Value);
    let stamina = client.receive_next::<S_PLAYER_CHANGE_STAMINA>().await;
    assert_eq!(i64::from(stamina.Current), 1500 - hit.Value);

    let mut emptied = false;
    let mut broken = None;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_DEFEND_SUCCESS => panic!("a broken guard reported a success"),
            opcode::S_ABNORMALITY_BEGIN => panic!("a broken guard let the debuff through"),
            opcode::S_EACH_SKILL_RESULT => {
                broken = Some(S_EACH_SKILL_RESULT::decode(&packet).unwrap());
            }
            opcode::S_PLAYER_CHANGE_STAMINA => {
                // It recovers a tenth on its own clock, on a slow machine even before the hit
                // is booked. The guard began with more than that.
                let stamina = S_PLAYER_CHANGE_STAMINA::decode(&packet).unwrap();
                emptied |= stamina.Current <= stamina.Max / 10;
            }
            opcode::S_ACTION_END => {
                let end = S_ACTION_END::decode(&packet).unwrap();
                if end.GameId == player {
                    assert_eq!(end.SkillId, hold(HELD).SkillId);
                    break;
                }
            }
            _ => {}
        }
    }
    let broken = broken.expect("the block ended without a hit");
    assert!(!broken.ReactionEnable && broken.Value > 0 && broken.Value < hit.Value);
    assert!(emptied, "the broken guard left stamina");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn an_ally_beside_a_blocker_takes_a_share_and_the_debuff() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack(&temp, 0, (300, ""), 1_000_000, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let ally = player_game_id(2);

    let open = bite(&mut boris, ally).await;
    assert!(open.pushed, "{open:?}");
    raise(&mut alice, HELD).await;
    assert_eq!(
        alice.receive_next::<S_DEFEND_SUCCESS>().await.GameId,
        player_game_id(1)
    );
    // The bites before the block are still queued for the ally.
    let share = open.damage * 3 / 10;
    loop {
        let mut sheltered = bite(&mut boris, ally).await;
        if sheltered.damage == open.damage {
            continue;
        }
        // His session puts the debuff on, on a slow machine only after the next bite began.
        sheltered.debuffed |= bite(&mut boris, ally).await.debuffed;
        assert_eq!(
            sheltered,
            Bite {
                damage: share,
                debuffed: true,
                ..Default::default()
            }
        );
        break;
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_shield_wall_stops_an_unblockable_attack_once() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack(&temp, 1, (300, r#","IgnoreDefence":true"#), 100, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let (lancer, ally) = (player_game_id(1), player_game_id(2));

    raise(&mut alice, WALL).await;
    let defended = alice.receive_next::<S_DEFEND_SUCCESS>().await;
    assert_eq!((defended.GameId, defended.Stamina), (lancer, 0));
    let end = loop {
        let end = alice.receive_next::<S_ACTION_END>().await;
        if end.GameId == lancer {
            break end;
        }
    };
    assert_eq!((end.SkillId, end.Type), (hold(WALL).SkillId, 55));
    assert_eq!(
        alice.receive_next::<S_ABNORMALITY_BEGIN>().await.Id,
        201_811
    );
    // The ally behind the wall is spared by the same bite, and by that one only.
    loop {
        let sheltered = bite(&mut boris, ally).await;
        if sheltered.protected {
            assert_eq!(
                sheltered,
                Bite {
                    protected: true,
                    ..Default::default()
                }
            );
            break;
        }
    }
    let after = bite(&mut boris, ally).await;
    assert!(after.damage > 0 && !after.protected, "{after:?}");
    drop((alice, boris));
    server.await.unwrap();
}
