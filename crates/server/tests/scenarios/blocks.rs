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
    put(
        temp,
        "class_skills.json",
        format!(r#"{{"0":{grant},"1":{grant}}}"#),
    );
    put(
        temp,
        "passivities.json",
        format!(
            r#"[{{"Id":1,"Type":109,"Method":2,"Value":{value}.0,"Condition":16}},
                {{"Id":2,"Type":210,"Method":2,"Value":0.03,"Condition":0,"SkillCategory":9999}},
                {{"Id":3,"Type":210,"Method":4,"Value":201811.0,"Condition":0,"SkillCategory":9999}}]"#
        ),
    );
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
    pack_with(
        temp,
        class,
        (attack_damage, bite),
        block_value,
        clients,
        &[],
    )
    .await
}

/// [`pack`] with other catalog files.
async fn pack_with(
    temp: &tempfile::TempDir,
    class: i32,
    (attack_damage, bite): (u32, &str),
    block_value: u32,
    clients: usize,
    files: &[(&str, String)],
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let write = |name: &str, text: &str| put(temp, name, text);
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
    for (name, text) in files {
        write(name, text);
    }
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
async fn raise(client: &mut TestClient, skill: u32) -> Vec<Vec<u8>> {
    let mut before = Vec::new();
    loop {
        client.send(hold(skill)).await;
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_ACTION_STAGE
                    if S_ACTION_STAGE::decode(&packet).unwrap().SkillId == hold(skill).SkillId =>
                {
                    return before;
                }
                opcode::S_CANNOT_START_SKILL => break,
                _ => before.push(packet),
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
    /// Stamina named by `S_DEFEND_SUCCESS`, which comes before the hit.
    defended: Option<u32>,
    /// A Shield Wall kept it off (`S_PROTECT`), so there was no hit.
    protected: bool,
}

/// The bites on `player` in `frames`, and how many debuffs it got. The session of the player
/// puts those on, on a slow machine only after the next bite, so they are counted.
fn bites_in(frames: &[Vec<u8>], player: u64) -> (Vec<Bite>, usize) {
    let (mut bites, mut debuffs, mut defended) = (Vec::new(), 0, None);
    for packet in frames {
        match field_u16(packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(packet).unwrap();
                if hit.Target == player {
                    bites.push(Bite {
                        damage: hit.Value,
                        pushed: hit.ReactionEnable,
                        defended: defended.take(),
                        protected: false,
                    });
                }
            }
            opcode::S_ABNORMALITY_BEGIN => {
                let begun = S_ABNORMALITY_BEGIN::decode(packet).unwrap();
                debuffs += usize::from((begun.Target, begun.Id) == (player, DEBUFF));
            }
            opcode::S_ABNORMALITY_REFRESH => {
                let begun = S_ABNORMALITY_REFRESH::decode(packet).unwrap();
                debuffs += usize::from((begun.Target, begun.Id) == (player, DEBUFF));
            }
            opcode::S_DEFEND_SUCCESS => {
                let success = S_DEFEND_SUCCESS::decode(packet).unwrap();
                if success.GameId == player {
                    assert!(!success.Perfect && defended.is_none());
                    defended = Some(success.Stamina);
                }
            }
            opcode::S_PROTECT => {
                assert_eq!(S_PROTECT::decode(packet).unwrap().GameId, player);
                bites.push(Bite {
                    protected: true,
                    ..Default::default()
                });
            }
            _ => {}
        }
    }
    (bites, debuffs)
}

/// Adds to `frames` what `client` reads until `enough` of the bites on `player` and its debuffs
/// is there, and everything these cause. Returns all bites, and the debuffs with how many of
/// the bites have certainly had theirs by then.
async fn read_bites(
    client: &mut TestClient,
    player: u64,
    frames: &mut Vec<Vec<u8>>,
    enough: impl Fn(&[Bite], usize) -> bool,
) -> (Vec<Bite>, usize, usize) {
    let sure = loop {
        let (bites, debuffs) = bites_in(frames, player);
        if enough(&bites, debuffs) {
            break bites.len();
        }
        frames.push(client.read().await);
    };
    frames.extend(client.frames_so_far().await);
    let (bites, debuffs) = bites_in(frames, player);
    (bites, debuffs, sure)
}

#[tokio::test]
async fn a_monsters_hit_is_answered_and_a_perfect_block_as_well() {
    const STAND_FAST: u32 = 20_200;
    const THORNS: u32 = 201_820;
    const WOUND: u32 = 401_704;
    let grant = |id: u32| {
        format!(
            r#"{{"SkillId":{id},"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true}}"#
        )
    };
    let files = [
        (
            "class_skills.json",
            format!(
                r#"{{"1":[{},{},{}]}}"#,
                grant(1),
                grant(12_026),
                grant(14_102)
            ),
        ),
        (
            "player_skills.json",
            format!(r#"[{{"TemplateId":10102,"SkillId":{STAND_FAST},"Defence":{{}}}}]"#),
        ),
        // Both as GF has them: they answer monsters only.
        (
            "passivities.json",
            r#"[{"Id":1,"Type":109,"Method":2,"Value":1000000.0,"Condition":16},
                {"Id":12026,"Type":252,"Method":4,"Value":201820.0,"Condition":0,"MobSize":"Monster"},
                {"Id":14102,"Type":106,"Method":4,"Value":401704.0,"Condition":15,
                 "ConditionValue":3.0,"MobSize":"Monster"}]"#
                .into(),
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{THORNS},"DurationMs":100,"IsBuff":true}},
                    {{"Id":{WOUND},"DurationMs":100,"IsBuff":true}}]"#
            ),
        ),
    ];
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack_with(&temp, 1, (30, ""), 1_000_000, 1, &files).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, WOUND);
    // The wolf bites every two seconds or so; a block is perfect for half a second.
    loop {
        raise(&mut client, STAND_FAST).await;
        let perfect = client.receive_next::<S_DEFEND_SUCCESS>().await.Perfect;
        if perfect {
            break;
        }
        let release = C_PRESS_SKILL {
            Press: false,
            ..hold(STAND_FAST)
        };
        client.send(release).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    loop {
        let begun = client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id;
        if begun == THORNS {
            break;
        }
        assert_eq!(begun, WOUND);
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn what_leaks_through_a_block_neither_pushes_nor_debuffs() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack(&temp, 0, (300, ""), 100, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let player = player_game_id(1);

    let mut frames = Vec::new();
    let debuffed = |bites: &[Bite], debuffs| !bites.is_empty() && debuffs > 0;
    read_bites(&mut client, player, &mut frames, debuffed).await;
    frames.extend(raise(&mut client, HELD).await);
    let blocked = |bites: &[Bite], _| bites.iter().any(|bite| bite.defended.is_some());
    let (bites, debuffs, _) = read_bites(&mut client, player, &mut frames, blocked).await;
    let (blocked, open): (Vec<_>, Vec<_>) = bites.iter().partition(|bite| bite.defended.is_some());
    let damage = open[0].damage;
    // One that follows at once, as on a slow machine, does not push again.
    assert!(damage > 100 && open[0].pushed, "{open:?}");
    assert!(open.iter().all(|bite| bite.damage == damage), "{open:?}");
    for bite in blocked {
        let leak = Bite {
            // The debuff of the open bites halves the block value.
            damage: damage - 50,
            defended: Some(0),
            ..Default::default()
        };
        assert_eq!(*bite, leak);
    }
    assert_eq!(debuffs, open.len(), "one for each open bite only");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn glyphs_give_mp_and_a_buff_for_a_blocked_attack() {
    let temp = tempfile::tempdir().unwrap();
    put(
        &temp,
        "crests.json",
        r#"[{"Id":12,"CharacterClass":0,"RequiredLevel":1,"CostPoints":2,"PassivityId":2},
            {"Id":13,"CharacterClass":0,"RequiredLevel":1,"CostPoints":2,"PassivityId":3}]"#,
    );
    let (address, server) = pack(&temp, 0, (100, ""), 1_000_000, 1).await;
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute_batch(
            "UPDATE characters SET mp=1;
             INSERT INTO character_active_crests (character_id,crest_id) VALUES (1,12),(1,13);",
        )
        .unwrap();
    let mut client = TestClient::connect(address, "first", 1).await;
    let given = |frame: &Vec<u8>| {
        field_u16(frame, 2).unwrap() == opcode::S_ABNORMALITY_BEGIN
            && S_ABNORMALITY_BEGIN::decode(frame).unwrap().Id == 201_811
    };
    let open = raise(&mut client, HELD).await;
    assert!(!open.iter().any(given), "nothing was blocked yet");
    let share = (client.stats.MaxMp as f32 * 0.03).round() as i32;
    let mut restored = false;
    loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).unwrap() == opcode::S_PLAYER_CHANGE_MP {
            restored |= S_PLAYER_CHANGE_MP::decode(&packet).unwrap().Diff == share;
        }
        if given(&packet) {
            break;
        }
    }
    assert!(share > 0 && restored, "{share}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_block_without_a_value_costs_the_damage_in_stamina_and_goes_on() {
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

    // Neither this one nor the next, which finds nothing left to take, ends the block.
    let mut emptied = false;
    let mut broken = Vec::new();
    while broken.len() < 2 {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_DEFEND_SUCCESS => panic!("a broken guard reported a success"),
            opcode::S_ABNORMALITY_BEGIN => panic!("a broken guard let the debuff through"),
            opcode::S_EACH_SKILL_RESULT => {
                broken.push(S_EACH_SKILL_RESULT::decode(&packet).unwrap());
            }
            opcode::S_PLAYER_CHANGE_STAMINA => {
                // It recovers a tenth on its own clock, on a slow machine even before the hit
                // is booked. The guard began with more than that.
                let stamina = S_PLAYER_CHANGE_STAMINA::decode(&packet).unwrap();
                emptied |= stamina.Current <= stamina.Max / 10;
            }
            opcode::S_ACTION_END => {
                let end = S_ACTION_END::decode(&packet).unwrap();
                assert_ne!(end.GameId, player, "the block goes on");
            }
            _ => {}
        }
    }
    assert!(broken.iter().all(|bite| !bite.ReactionEnable));
    assert!((1..hit.Value).contains(&broken[0].Value));
    assert!(emptied, "the broken guard left stamina");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn an_ally_beside_a_blocker_takes_a_share_and_the_debuff() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack(&temp, 0, (100, ""), 1_000_000, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let ally = player_game_id(2);

    let mut frames = Vec::new();
    let (open, ..) = read_bites(&mut boris, ally, &mut frames, |bites, _| !bites.is_empty()).await;
    let whole = open[0].damage;
    assert!(open[0].pushed, "{open:?}");
    raise(&mut alice, HELD).await;
    assert_eq!(
        alice.receive_next::<S_DEFEND_SUCCESS>().await.GameId,
        player_game_id(1)
    );
    // The bites before the block are still queued for the ally.
    let sheltered = |bites: &[Bite], _| bites.iter().any(|bite| bite.damage != whole);
    let (bites, debuffs, sure) = read_bites(&mut boris, ally, &mut frames, sheltered).await;
    for bite in bites.iter().filter(|bite| bite.damage != whole) {
        let share = Bite {
            damage: whole * 3 / 10,
            ..Default::default()
        };
        assert_eq!(*bite, share);
    }
    assert!((sure..=bites.len()).contains(&debuffs), "one for each bite");
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_shield_wall_stops_an_unblockable_attack_once() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack(&temp, 1, (100, r#","IgnoreDefence":true"#), 100, 2).await;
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
    let spared_and_bitten = |bites: &[Bite], _| {
        let spared = bites.iter().position(|bite| bite.protected);
        spared.is_some_and(|spared| spared + 1 < bites.len())
    };
    let mut frames = Vec::new();
    let (bites, debuffs, sure) = read_bites(&mut boris, ally, &mut frames, spared_and_bitten).await;
    let codes: Vec<_> = frames.iter().map(|it| field_u16(it, 2).unwrap()).collect();
    let wall = codes.iter().position(|&code| code == opcode::S_PROTECT);
    let next = codes[wall.unwrap()..]
        .iter()
        .find(|code| [opcode::S_ACTION_STAGE, opcode::S_EACH_SKILL_RESULT].contains(code));
    assert_eq!(
        next,
        Some(&opcode::S_ACTION_STAGE),
        "no hit before the next bite"
    );
    let (spared, bitten): (Vec<_>, Vec<_>) = bites.iter().partition(|bite| bite.protected);
    assert_eq!(spared.len(), 1, "{bites:?}");
    assert!(bitten.iter().all(|bite| bite.damage > 0), "{bites:?}");
    let each = sure - spared.len()..=bitten.len();
    assert!(each.contains(&debuffs), "one for each bite but that");
    drop((alice, boris));
    server.await.unwrap();
}

/// Counter and Ground Pounder of the Brawler, which block while they strike, and Punch, which
/// does not.
const COUNTER: u32 = 20_101;
const POUNDER: u32 = 40_100;
const PUNCH: u32 = 10_100;
const BRAWLER: i32 = 10;
/// Lets Punch block (Growing Fury).
const FURY: u32 = 10_153_040;
/// How many bites a scenario waits for one that comes at the right moment.
const TRIES: usize = 10;
/// `S_ACTION_END` type of an action that a stagger ends.
const STAGGERED: u32 = 9;
/// What a perfect block gives.
const RAGE: u32 = 10_153_507;

fn brawler_files() -> Vec<(&'static str, String)> {
    let skill = |id: u32, rest: &str| {
        format!(
            r#"{{"TemplateId":10111,"SkillId":{id},"StageDurationsMs":[1200],"TotalAtk":100.0,"Categories":[9001],{rest}}}"#
        )
    };
    let area = |power: f32, rest: &str| {
        format!(
            r#"{{"DelayMs":0,"Power":{power:.1},"TargetingId":-1,"Areas":[{{"Radius":100.0,"Angle":360.0,"Atk":1.0}}]{rest}}}"#
        )
    };
    let back = area(40.0, r#","TargetingIndex":1,"SuperArmorReflect":true"#);
    let grant = |id: u32, active: bool| {
        format!(
            r#"{{"SkillId":{id},"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":{active},"AutoLearn":true}}"#
        )
    };
    let skills = [
        skill(
            COUNTER,
            &format!(r#""Defence":{{"Striking":true}},"Impacts":[{back}]"#),
        ),
        skill(
            POUNDER,
            r#""Defence":{"Striking":true},"IsNonDamaging":true"#,
        ),
        skill(PUNCH, &format!(r#""Impacts":[{}]"#, area(1.0, ""))),
    ];
    vec![
        ("player_skills.json", format!("[{}]", skills.join(","))),
        (
            "class_skills.json",
            format!(
                r#"{{"10":[{},{},{},{}]}}"#,
                grant(1, false),
                grant(COUNTER, true),
                grant(POUNDER, true),
                grant(PUNCH, true)
            ),
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{RAGE},"DurationMs":100,"IsBuff":true}},
                    {{"Id":{FURY},"DurationMs":60000,"IsBuff":true,"BySkillCategory":[9001],
                      "TooltipValues":[{{"EffectType":283,"Value":0.0}}]}}]"#
            ),
        ),
    ]
}

async fn strike(client: &mut TestClient, skill: u32, heading: i16) {
    let press = hold(skill);
    client
        .send(C_START_SKILL {
            SkillId: press.SkillId,
            Heading: heading,
            X: press.X,
            Y: press.Y,
            Z: press.Z,
            ..Default::default()
        })
        .await;
}

/// What happens to `player` during `skill`, which it starts shortly before a bite: whether the
/// bite was blocked and if so perfectly, whether the player struck the wolf hard, and whether a
/// perfect block brought something.
async fn bitten_during(
    client: &mut TestClient,
    skill: u32,
    player: u64,
) -> (Option<bool>, bool, bool) {
    let (mut blocked, mut struck, mut given) = (None, false, false);
    // The skill has been asked for, and it has started.
    let (mut asked, mut playing) = (false, false);
    loop {
        if !asked {
            // The wolf bites every 1.5 seconds; a block is perfect for half a second.
            while client.receive_next::<S_EACH_SKILL_RESULT>().await.Target != player {}
            tokio::time::sleep(Duration::from_millis(1200)).await;
            strike(client, skill, 0).await;
            (asked, playing) = (true, false);
        }
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            // What came before the skill does not count, such as the end of a stagger.
            opcode::S_ACTION_STAGE if S_ACTION_STAGE::decode(&packet).unwrap().GameId == player => {
                (blocked, struck, given) = (None, false, false);
                playing = true;
            }
            opcode::S_DEFEND_SUCCESS => {
                blocked = Some(S_DEFEND_SUCCESS::decode(&packet).unwrap().Perfect);
            }
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                struck |= hit.Source == player && hit.Value > 1;
            }
            opcode::S_ABNORMALITY_BEGIN => {
                given |= S_ABNORMALITY_BEGIN::decode(&packet).unwrap().Id == RAGE;
            }
            // A bite that staggers comes in between.
            opcode::S_CANNOT_START_SKILL => asked = false,
            opcode::S_ACTION_END if playing => {
                let end = S_ACTION_END::decode(&packet).unwrap();
                if end.GameId != player {
                    continue;
                }
                // A bite that comes through staggers, which ends the skill before the hit is
                // told.
                if end.Type == STAGGERED || blocked.is_some() {
                    return (blocked, struck, given);
                }
                asked = false;
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_brawler_blocks_while_it_strikes_and_a_perfect_block_strikes_back() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) =
        pack_with(&temp, BRAWLER, (30, ""), 1_000_000, 1, &brawler_files()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let player = player_game_id(1);
    // A bite may come a little too late or too early.
    let mut perfect = false;
    for _ in 0..TRIES {
        let (blocked, struck, given) = bitten_during(&mut alice, COUNTER, player).await;
        perfect = blocked == Some(true);
        assert_eq!((struck, given), (perfect, perfect));
        if perfect {
            break;
        }
    }
    assert!(perfect, "no bite came in the first half second");
    // Punch blocks only under Growing Fury.
    let (blocked, ..) = bitten_during(&mut alice, PUNCH, player).await;
    assert_eq!(blocked, None);
    alice
        .send(C_CHAT {
            Channel: 0,
            Message: format!("/@abnormality {FURY} 60000"),
        })
        .await;
    let mut blocked = None;
    for _ in 0..TRIES {
        blocked = bitten_during(&mut alice, PUNCH, player).await.0;
        if blocked.is_some() {
            break;
        }
    }
    assert!(blocked.is_some());
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn counter_stops_no_player_and_ground_pounder_does() {
    let temp = tempfile::tempdir().unwrap();
    let mut files = brawler_files();
    files.push(("gameplay.json", r#"{"Npcs":[]}"#.into()));
    let (address, server) = pack_with(&temp, BRAWLER, (30, ""), 1_000_000, 2, &files).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    super::duels::begin(&mut alice, &mut boris).await;
    let target = player_game_id(1);
    // Growing Fury lets every punch block, and changes nothing about Counter.
    alice
        .send(C_CHAT {
            Channel: 0,
            Message: format!("/@abnormality {FURY} 60000"),
        })
        .await;
    while alice.receive_next::<S_ABNORMALITY_BEGIN>().await.Id != FURY {}
    for (skill, blocks) in [(COUNTER, false), (POUNDER, true)] {
        strike(&mut alice, skill, 0).await;
        while boris.receive_next::<S_ACTION_STAGE>().await.GameId != target {}
        strike(&mut boris, PUNCH, 0).await;
        let blocked = loop {
            let packet = alice.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_DEFEND_SUCCESS => break true,
                opcode::S_EACH_SKILL_RESULT => {
                    let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                    if hit.Target == target {
                        break false;
                    }
                }
                _ => {}
            }
        };
        assert_eq!(blocked, blocks, "{skill}");
        for client in [&mut alice, &mut boris] {
            let mut ends = 0;
            while ends < 2 {
                client.receive_next::<S_ACTION_END>().await;
                ends += 1;
            }
        }
    }
    drop((alice, boris));
    server.await.unwrap();
}

/// Skills with a strike of their own on targeting 1 after 700 ms, and a strike back of the same
/// ID; the second has a second hit too, which comes half a second after what it follows.
const HOOK: u32 = 60_947;
const INCH: u32 = 240_131;
/// The factors of their damage. A second hit multiplies that of the hit it follows.
const BACK: f32 = 1.0;
const OWN: f32 = 4.0;
const AFTER: f32 = 2.0;

fn hook_files(passivities: &str) -> Vec<(&'static str, String)> {
    let impact = |factor: f32, rest: &str| {
        format!(
            r#"{{"Power":100.0,"DamageMultiplier":{factor:.1},"TargetingId":1,"Areas":[{{"Radius":150.0,"Angle":360.0,"MaxTargets":5,"Atk":1.0}}],{rest}}}"#
        )
    };
    let own = impact(OWN, r#""DelayMs":700,"TargetingIndex":0"#);
    let back = impact(
        BACK,
        r#""DelayMs":0,"TargetingIndex":1,"SuperArmorReflect":true"#,
    );
    let after = impact(AFTER, r#""DelayMs":0,"TargetingIndex":2,"SecondHit":true"#);
    let skill = |id: u32, impacts: &str| {
        format!(
            r#"{{"TemplateId":10111,"SkillId":{id},"StageDurationsMs":[1300],"TotalAtk":100.0,
                "Categories":[9001],"Defence":{{"Striking":true}},"Impacts":[{impacts}]}}"#
        )
    };
    let grant = |id: u32, active: bool| {
        format!(
            r#"{{"SkillId":{id},"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":{active},"AutoLearn":true}}"#
        )
    };
    let punch = r#"{"TemplateId":10111,"SkillId":10100,"StageDurationsMs":[300],"TotalAtk":100.0,
        "Impacts":[{"DelayMs":0,"Power":1.0,"TargetingId":-1,
            "Areas":[{"Radius":150.0,"Angle":360.0,"Atk":1.0}]}]}"#;
    vec![
        (
            "player_skills.json",
            format!(
                "[{},{},{punch}]",
                skill(HOOK, &format!("{own},{back}")),
                skill(INCH, &format!("{own},{back},{after}"))
            ),
        ),
        (
            "class_skills.json",
            format!(
                r#"{{"10":[{},{},{},{},{},{}]}}"#,
                grant(1, false),
                grant(7, false),
                grant(8, false),
                grant(HOOK, true),
                grant(INCH, true),
                grant(PUNCH, true)
            ),
        ),
        (
            "passivities.json",
            format!(
                r#"[{{"Id":1,"Type":109,"Method":2,"Value":1000000.0,"Condition":16}}{passivities}]"#
            ),
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{RAGE},"DurationMs":100,"IsBuff":true,
                      "TooltipValues":[{{"EffectType":280,"Value":200.0}}]}}]"#
            ),
        ),
    ]
}

/// The strikes of `player` during one use of `skill` that began `after` ms after a bite, without
/// the extra of critical ones, whether the block was perfect, and the Rage that came at once with
/// a perfect block.
async fn answered(
    client: &mut TestClient,
    (skill, after): (u32, u64),
    player: u64,
) -> (Vec<i64>, Option<bool>, Vec<i32>) {
    loop {
        while client.receive_next::<S_EACH_SKILL_RESULT>().await.Target != player {}
        tokio::time::sleep(Duration::from_millis(after)).await;
        client.frames_so_far().await;
        strike(client, skill, 0).await;
        if let Some(seen) = to_the_end(client, player).await {
            return seen;
        }
    }
}

/// [`answered`] for a skill just asked for; `None` if a bite came before it.
async fn to_the_end(
    client: &mut TestClient,
    player: u64,
) -> Option<(Vec<i64>, Option<bool>, Vec<i32>)> {
    let (mut hits, mut perfect, mut rage) = (Vec::new(), None, Vec::new());
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_DEFEND_SUCCESS => {
                let this = S_DEFEND_SUCCESS::decode(&packet).unwrap().Perfect;
                perfect = perfect.max(Some(this));
            }
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                if hit.Source == player {
                    let plain = if hit.Crit { hit.Value / 2 } else { hit.Value };
                    hits.push(plain);
                }
            }
            opcode::S_PLAYER_CHANGE_STAMINA => {
                rage.push(S_PLAYER_CHANGE_STAMINA::decode(&packet).unwrap().Current);
            }
            opcode::S_CANNOT_START_SKILL => return None,
            opcode::S_ACTION_END => {
                let end = S_ACTION_END::decode(&packet).unwrap();
                if end.GameId == player {
                    return (end.Type != STAGGERED).then_some((hits, perfect, rage));
                }
            }
            _ => {}
        }
    }
}

/// A Brawler of level 65 beside a wolf that lives long.
async fn seasoned(
    temp: &tempfile::TempDir,
    passivities: &str,
    block_value: Option<u32>,
) -> (TestClient, tokio::task::JoinHandle<()>) {
    let mut files = hook_files(passivities);
    if let Some(value) = block_value {
        files[2].1 = files[2].1.replace("1000000.0", &format!("{value}.0"));
    }
    let wolf = r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":5,
        "MaxHp":2000000000,"Behavior":{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
        "AttackDamage":30,"AttackCooldownMs":500},
        "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#;
    files.push(("gameplay.json", wolf.into()));
    let (address, server) = pack_with(temp, BRAWLER, (30, ""), 0, 1, &files).await;
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute_batch("UPDATE characters SET level=65")
        .unwrap();
    (TestClient::connect(address, "first", 1).await, server)
}

/// Uses `skill` until a bite meets it in its first half second.
async fn perfectly(
    client: &mut TestClient,
    skill: u32,
    player: u64,
) -> (Vec<i64>, Option<bool>, Vec<i32>) {
    for _ in 0..TRIES {
        let seen = answered(client, (skill, 1_200), player).await;
        if seen.1 == Some(true) {
            return seen;
        }
    }
    panic!("no bite came in the first half second");
}

/// How often each of `hits` holds the smallest one, rounded.
fn shares(hits: &[i64]) -> Vec<i64> {
    let least = *hits.iter().min().unwrap() as f64;
    hits.iter()
        .map(|&hit| (hit as f64 / least).round() as i64)
        .collect()
}

#[tokio::test]
async fn a_strike_back_leaves_the_attacker_to_the_skills_own_strike() {
    let temp = tempfile::tempdir().unwrap();
    let (mut alice, server) = seasoned(&temp, "", None).await;
    let player = player_game_id(1);
    // The strike back comes first, then the four times stronger strike of the skill itself,
    // although both have the same number.
    let (hits, _, rage) = perfectly(&mut alice, HOOK, player).await;
    assert_eq!(shares(&hits), [1, 4], "{hits:?}");
    assert!(rage.iter().any(|&rage| rage >= 200), "{rage:?}");
    // A second hit follows each of them half a second later.
    let (hits, ..) = perfectly(&mut alice, INCH, player).await;
    let mut found = shares(&hits);
    found.sort_unstable();
    assert_eq!(found, [1, 2, 4, 8], "{hits:?}");
    // Later in the skill a block is an ordinary one, which strikes nobody.
    let (hits, perfect, _) = answered(&mut alice, (HOOK, 600), player).await;
    assert_eq!((hits.len(), perfect), (1, Some(false)));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn passivities_lengthen_the_time_for_a_perfect_block_and_strengthen_the_strike() {
    let temp = tempfile::tempdir().unwrap();
    let more = r#",{"Id":7,"Type":261,"Method":2,"Value":700.0,"Condition":0,"SkillCategory":9001},
        {"Id":8,"Type":252,"Method":1,"Value":2.0,"Condition":0}"#;
    let (mut alice, server) = seasoned(&temp, more, None).await;
    // The bite comes after the strike of the skill, too late for others.
    let (hits, perfect, _) = answered(&mut alice, (HOOK, 600), player_game_id(1)).await;
    assert_eq!(perfect, Some(true));
    assert_eq!(shares(&hits), [2, 1], "{hits:?}");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_block_that_cannot_pay_does_not_end_the_skill() {
    let temp = tempfile::tempdir().unwrap();
    let (mut alice, server) = seasoned(&temp, "", Some(0)).await;
    let begun = tokio::time::Instant::now();
    let (hits, ..) = answered(&mut alice, (HOOK, 1_200), player_game_id(1)).await;
    assert!(begun.elapsed() >= Duration::from_millis(2_500));
    assert!(!hits.is_empty(), "its own strike comes");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_perfect_block_strikes_a_duelist_back() {
    let temp = tempfile::tempdir().unwrap();
    let mut files = hook_files("");
    files.push(("gameplay.json", r#"{"Npcs":[]}"#.into()));
    let (address, server) = pack_with(&temp, BRAWLER, (30, ""), 0, 2, &files).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    super::duels::begin(&mut alice, &mut boris).await;
    let (blocker, striker) = (player_game_id(1), player_game_id(2));
    strike(&mut alice, HOOK, 0).await;
    while boris.receive_next::<S_ACTION_STAGE>().await.GameId != blocker {}
    strike(&mut boris, PUNCH, 0).await;
    assert!(alice.receive_next::<S_DEFEND_SUCCESS>().await.Perfect);
    let mut hits = Vec::new();
    while hits.len() < 2 {
        let hit = alice.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Source == blocker && hit.Target == striker {
            hits.push(if hit.Crit { hit.Value / 2 } else { hit.Value });
        }
    }
    assert!(hits[1] > hits[0], "{hits:?}");
    drop((alice, boris));
    server.await.unwrap();
}

/// Onslaught of the Lancer, which blocks while it strikes, and Shield Counter, which only follows
/// a block.
const ONSLAUGHT: u32 = 30_100;
const SHIELD_COUNTER: u32 = 80_100;

#[tokio::test]
async fn a_block_during_a_strike_opens_shield_counter() {
    let temp = tempfile::tempdir().unwrap();
    let skill = |id: u32, rest: &str| {
        format!(
            r#"{{"TemplateId":10102,"SkillId":{id},"StageDurationsMs":[2500],"IsNonDamaging":true,{rest}}}"#
        )
    };
    let grant = |id: u32, active: bool| {
        format!(
            r#"{{"SkillId":{id},"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":{active},"AutoLearn":true}}"#
        )
    };
    let files = [
        (
            "player_skills.json",
            format!(
                "[{},{}]",
                skill(ONSLAUGHT, r#""Defence":{"Striking":true}"#),
                skill(SHIELD_COUNTER, r#""OnlyAfterDefence":true"#)
            ),
        ),
        (
            "class_skills.json",
            format!(
                r#"{{"1":[{},{},{}]}}"#,
                grant(1, false),
                grant(ONSLAUGHT, true),
                grant(SHIELD_COUNTER, true)
            ),
        ),
    ];
    let (address, server) = pack_with(&temp, 1, (30, ""), 1_000_000, 1, &files).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let counter = hold(SHIELD_COUNTER).SkillId;
    strike(&mut alice, SHIELD_COUNTER, 0).await;
    let refused = alice.receive_next::<S_CANNOT_START_SKILL>().await;
    assert_eq!(refused.SkillId, counter, "nothing was blocked yet");
    // A bite may stagger before the skill has begun.
    loop {
        strike(&mut alice, ONSLAUGHT, 0).await;
        let blocked = loop {
            let packet = alice.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_DEFEND_SUCCESS => break true,
                opcode::S_CANNOT_START_SKILL => break false,
                _ => {}
            }
        };
        if blocked {
            break;
        }
    }
    strike(&mut alice, SHIELD_COUNTER, 0).await;
    while alice.receive_next::<S_ACTION_STAGE>().await.SkillId != counter {}
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_block_pays_what_has_waited_for_it() {
    const STAND_FAST: u32 = 20_200;
    const WAITS: u32 = 201_700;
    const HELD_LINE: u32 = 201_701;
    let files = [
        (
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10102,"SkillId":{STAND_FAST},"Defence":{{}},
                     "StartAbnormalities":[{{"DelayMs":0,"AbnormalityId":{WAITS}}}]}}]"#
            ),
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{WAITS},"DurationMs":30000,"IsBuff":true,"StaminaOnBegin":50,
                     "TooltipValues":[{{"EffectType":181,"Value":50.0}},
                       {{"EffectType":182,"Value":{HELD_LINE}.0}}]}},
                    {{"Id":{HELD_LINE},"DurationMs":50000,"IsBuff":true}}]"#
            ),
        ),
    ];
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = pack_with(&temp, 1, (30, ""), 1_000_000, 1, &files).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    raise(&mut client, STAND_FAST).await;
    // Raising the shield brings nothing yet, the first blocked bite does.
    let mut before = Vec::new();
    let blocked = loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).unwrap() == S_DEFEND_SUCCESS::OPCODE {
            break S_DEFEND_SUCCESS::decode(&packet).unwrap();
        }
        before.push(packet);
    };
    assert!(blocked.Stamina < 1_000);
    let begun = |frames: &[Vec<u8>], id| {
        let begun = all::<S_ABNORMALITY_BEGIN>(frames);
        begun.iter().filter(|begun| begun.Id == id).count()
    };
    assert_eq!(begun(&before, HELD_LINE), 0);
    let after = client.frames_so_far().await;
    assert_eq!(begun(&after, HELD_LINE), 1);
    drop(client);
    server.await.unwrap();
}
