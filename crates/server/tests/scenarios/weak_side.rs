// SPDX-License-Identifier: AGPL-3.0-only
//! Find Weakness of the Archer: the weak side of a monster.

use super::class_mechanics::{blow, learned, world_with_a_target};
use super::*;

const ARCHER: i32 = 5;
const FIND_WEAKNESS: u32 = 320_300;
/// The same with power of its own.
const FIND_AND_HURT: u32 = 330_300;
const ARROW: u32 = 41_200;
/// An arrow that needs time to its target.
const SLOW_ARROW: u32 = 420_300;
/// Makes the monster immune to damage for a moment.
const WARD: u32 = 50_100;
const DEBUFF: u32 = 601_610;
const BUFF: u32 = 601_611;
const IMMUNE: u32 = 7;
const Z: f32 = -4410.0;
/// The monster looks at where the Archer stands first.
const MONSTER: [f32; 2] = [16_180.0, 1_253.0];
const FRONT: [f32; 2] = [16_260.0, 1_253.0];

/// An Archer before a monster, on which the debuff lasts `debuff_ms`. Another monster stands far
/// behind the Archer.
struct World {
    _temp: tempfile::TempDir,
    db: Database,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    client: TestClient,
    monsters: [u64; 2],
}

async fn world(debuff_ms: u32, connections: usize) -> World {
    world_with((4, 3019), debuff_ms, connections).await
}

/// The same with this hunting zone and template as the monster before the Archer.
async fn world_with((zone, template): (u32, u32), debuff_ms: u32, connections: usize) -> World {
    let mark = |json: String| json.replacen('{', r#"{"Categories":[335],"#, 1);
    let find = |id: u32, power: f32| {
        format!(
            r#"{{"TemplateId":10106,"SkillId":{id},"StageDurationsMs":[150],"PhysicalFactor":1.0,
                "Impacts":[{{"DelayMs":30,"Power":{power:.1},"TargetingId":1,"TargetingIndex":0,
                             "Areas":[{{"Radius":200.0,"Angle":360.0,"Atk":1.0}}]}}],
                "TargetAbnormalities":[{{"DelayMs":30,"AbnormalityId":{DEBUFF},"Landing":{{"Rate":10.0}}}}]}}"#
        )
    };
    let ward = find(WARD, 0.0).replace(&DEBUFF.to_string(), &IMMUNE.to_string());
    let slow = format!(
        r#"{{"TemplateId":10106,"SkillId":{SLOW_ARROW},"Categories":[335],"StageDurationsMs":[100],
            "Launches":[{{"SkillId":420310,"Speed":200.0,"Range":600.0,"Radius":60.0}}]}},
           {{"TemplateId":10106,"SkillId":420310,"Categories":[335],"TotalAtk":1000.0,
            "PhysicalFactor":1.0,"MagicalFactor":1.0,"LifeMs":4000,"Collides":true,
            "Impacts":[{{"DelayMs":0,"Power":1000.0,"TargetingId":-1,"TargetingIndex":0,
                         "Areas":[{{"Radius":0.0,"Angle":0.0,"MaxTargets":1,"Atk":1.0}}]}}]}}"#
    );
    let skills = [
        mark(blow(10_106, ARROW)),
        find(FIND_WEAKNESS, 0.0),
        find(FIND_AND_HURT, 10.0),
        ward,
        slow,
    ];
    // 4:3019 and 10:9821 never leave their place.
    let npc = |zone: u32, template: u32| {
        format!(
            "{zone}\t{template}\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t100\t1\t0\t0\t0\t{}\n",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#
        )
    };
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(
            ARCHER,
            &[ARROW, SLOW_ARROW, FIND_WEAKNESS, FIND_AND_HURT, WARD],
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{DEBUFF},"DurationMs":{debuff_ms},"Kind":25016,"BySkillCategory":[335],
                     "TooltipValues":[{{"EffectType":352,"Value":{BUFF}.0}}]}},
                    {{"Id":{BUFF},"DurationMs":60000,"IsBuff":true,"Kind":25018,
                     "BySkillCategory":[335],"WeakArc":30.0,
                     "TooltipValues":[{{"EffectType":357,"Value":335.0}}]}},
                    {{"Id":{IMMUNE},"DurationMs":1500,"Kind":70,"Immunity":2}}]"#
            ),
        ),
        (
            "passivities.json",
            // A strike at the weak side, as 16039 has it, and one from behind.
            r#"[{"Id":1,"Type":152,"Method":3,"Value":1.15,"Condition":40,"ConditionValue":2.0},
                {"Id":2,"Type":152,"Method":3,"Value":1.5,"Condition":24,"ConditionValue":2.0},
                {"Id":3,"Type":6,"Method":3,"Value":0.1,"Condition":0}]"#
                .into(),
        ),
        (
            "npcs.tsv",
            format!("header\n{}{}", npc(zone, template), npc(10, 9821)),
        ),
        (
            "spawns.tsv",
            format!(
                "header\n5\t{zone}\t{template}\t{}\t{}\t{Z}\n5\t10\t9821\t{}\t{}\t{Z}\n",
                MONSTER[0],
                MONSTER[1],
                MONSTER[0] + 600.0,
                MONSTER[1]
            ),
        ),
    ];
    let (temp, db, address, server) = world_with_a_target(ARCHER, &files, connections).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut monsters = [(); 2].map(|()| (0.0, 0));
    for monster in &mut monsters {
        let spawned = client.receive_next::<S_SPAWN_NPC>().await;
        *monster = (spawned.X, spawned.GameId);
    }
    // They come in no order of their own.
    monsters.sort_by(|a, b| a.0.total_cmp(&b.0));
    for id in [1, 2] {
        console(&mut client, &format!("/@passive_on {id}")).await;
    }
    World {
        _temp: temp,
        db,
        address,
        server,
        client,
        monsters: monsters.map(|(_, id)| id),
    }
}

async fn console(client: &mut TestClient, line: &str) {
    client
        .send(C_CHAT {
            Channel: 0,
            Message: line.into(),
        })
        .await;
}

/// What a client sees of weak sides, buffs and hits.
#[derive(Default)]
struct Seen {
    /// Damage of the hits; a critical one counts as an ordinary one.
    hits: Vec<f64>,
    critical: Vec<bool>,
    opened: Vec<S_DIRECTION_WEAKNESS_BEGIN>,
    /// The monsters whose weak side has gone.
    closed: Vec<u64>,
    /// The buff has ended.
    buff_gone: bool,
}

impl Seen {
    fn note(&mut self, packet: &[u8]) {
        match field_u16(packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(packet).unwrap();
                self.critical.push(hit.Crit);
                self.hits
                    .push(hit.Value as f64 / if hit.Crit { 2.0 } else { 1.0 });
            }
            opcode::S_DIRECTION_WEAKNESS_BEGIN => {
                let begun = S_DIRECTION_WEAKNESS_BEGIN::decode(packet).unwrap();
                self.opened.push(begun);
            }
            opcode::S_DIRECTION_WEAKNESS_END => {
                let end = S_DIRECTION_WEAKNESS_END::decode(packet).unwrap();
                assert_eq!(end.Abnormality, BUFF);
                self.closed.push(end.Target);
            }
            opcode::S_CANNOT_START_SKILL => panic!("refused"),
            opcode::S_ABNORMALITY_END => {
                self.buff_gone |= S_ABNORMALITY_END::decode(packet).unwrap().Id == BUFF;
            }
            _ => {}
        }
    }

    /// Reads on until `enough`.
    async fn until(client: &mut TestClient, enough: impl Fn(&Self, &[u8]) -> bool) -> Self {
        let mut seen = Self::default();
        loop {
            let packet = client.read().await;
            seen.note(&packet);
            if enough(&seen, &packet) {
                return seen;
            }
        }
    }
}

async fn start(client: &mut TestClient, skill: u32, [x, y]: [f32; 2]) {
    let toward = MONSTER;
    let heading = (toward[1] - y).atan2(toward[0] - x) * 32_768.0 / std::f32::consts::PI;
    client
        .send(C_START_SKILL {
            SkillId: action(skill),
            Heading: heading as i32 as i16,
            X: x,
            Y: y,
            Z,
            DestX: toward[0],
            DestY: toward[1],
            DestZ: Z,
            ..Default::default()
        })
        .await;
}

/// What `skill` does, used from this place, until its action ends.
async fn from_place(client: &mut TestClient, skill: u32, place: [f32; 2]) -> Seen {
    start(client, skill, place).await;
    let ended = |_: &Seen, packet: &[u8]| field_u16(packet, 2).unwrap() == opcode::S_ACTION_END;
    Seen::until(client, ended).await
}

/// The place `away` units from the first monster, `aside` radians beside the middle of the arc.
fn at(weak: &S_DIRECTION_WEAKNESS_BEGIN, aside: f32, away: f32) -> [f32; 2] {
    let angle = f32::from(weak.Direction) * std::f32::consts::PI / 32_768.0 + aside;
    [
        MONSTER[0] + angle.cos() * away,
        MONSTER[1] + angle.sin() * away,
    ]
}

/// The same, near by.
fn beside(weak: &S_DIRECTION_WEAKNESS_BEGIN, aside: f32) -> [f32; 2] {
    at(weak, aside, 80.0)
}

fn near(value: f64, wanted: f64) {
    assert!((value - wanted).abs() < 0.05, "{value} is not {wanted}");
}

#[tokio::test]
async fn an_archer_strikes_the_weak_side_of_a_monster_once() {
    let mut it = world(60_000, 1).await;
    let (client, target) = (&mut it.client, it.monsters[0]);
    let plain = from_place(client, ARROW, FRONT).await.hits[0];

    let seen = from_place(client, FIND_WEAKNESS, FRONT).await;
    let weak = &seen.opened[0];
    assert_eq!((weak.Target, weak.Abnormality), (target, BUFF));
    // 30 degrees wide, at most 45 to either side of the Archer.
    assert_eq!((weak.HalfWidth, weak.Fixed), (2_730, true));
    assert!(weak.Direction.unsigned_abs() <= 8_192, "{}", weak.Direction);

    // Beside it nothing happens, whatever way the Archer turned.
    let aside = if weak.Direction > 0 { -0.6 } else { 0.6 };
    let seen = from_place(client, ARROW, beside(weak, aside)).await;
    near(seen.hits[0] / plain, 1.0);
    assert!(seen.closed.is_empty() && !seen.buff_gone);
    // A strike that does nothing leaves it open.
    from_place(client, WARD, FRONT).await;
    let seen = from_place(client, ARROW, beside(weak, 0.0)).await;
    near(seen.hits[0], 0.0);
    assert!(seen.closed.is_empty() && !seen.buff_gone);
    let ended = |_: &Seen, packet: &[u8]| {
        field_u16(packet, 2).unwrap() == opcode::S_ABNORMALITY_END
            && S_ABNORMALITY_END::decode(packet).unwrap().Id == IMMUNE
    };
    Seen::until(client, ended).await;

    let seen = from_place(client, ARROW, beside(weak, 0.0)).await;
    near(seen.hits[0] / plain, 1.5 + 0.15);
    assert_eq!((&seen.closed[..], seen.buff_gone), (&[target][..], true));
    let seen = from_place(client, ARROW, beside(weak, 0.0)).await;
    near(seen.hits[0] / plain, 1.0);
    assert!(seen.closed.is_empty());
    drop(it.client);
    it.server.await.unwrap();
}

#[tokio::test]
async fn what_counts_is_where_the_archer_stands_when_the_arrow_lands() {
    let mut it = world(60_000, 1).await;
    let client = &mut it.client;
    let plain = from_place(client, ARROW, FRONT).await.hits[0];
    let landed = |seen: &Seen, _: &[u8]| !seen.hits.is_empty();
    // A skill that hurts opens a weak side as well.
    let weak = from_place(client, FIND_AND_HURT, FRONT).await.opened;
    let weak = weak.first().expect("a weak side");
    let beside_it = at(weak, if weak.Direction > 0 { -0.6 } else { 0.6 }, 300.0);
    let in_it = at(weak, 0.0, 300.0);
    for (from, to, share) in [(in_it, beside_it, 1.0), (beside_it, in_it, 1.65)] {
        start(client, SLOW_ARROW, from).await;
        client.receive_next::<S_ACTION_END>().await;
        client
            .send(C_PLAYER_LOCATION {
                X: to[0],
                Y: to[1],
                Z,
                DestX: to[0],
                DestY: to[1],
                DestZ: Z,
                MoveType: 7,
                ..Default::default()
            })
            .await;
        let seen = Seen::until(client, landed).await;
        near(seen.hits[0] / plain, share);
    }
    drop(it.client);
    it.server.await.unwrap();
}

#[tokio::test]
async fn a_new_weak_side_closes_the_one_before() {
    let mut it = world(60_000, 1).await;
    let (client, [first, second]) = (&mut it.client, it.monsters);
    let seen = from_place(client, FIND_WEAKNESS, FRONT).await;
    assert_eq!(seen.opened[0].Target, first);
    let seen = from_place(client, FIND_WEAKNESS, [MONSTER[0] + 520.0, MONSTER[1]]).await;
    assert_eq!(
        (&seen.closed[..], seen.opened[0].Target),
        (&[first][..], second)
    );
    drop(it.client);
    it.server.await.unwrap();
}

#[tokio::test]
async fn buff_and_weak_side_end_with_the_debuff() {
    let mut it = world(1_000, 1).await;
    let (client, target) = (&mut it.client, it.monsters[0]);
    from_place(client, FIND_WEAKNESS, FRONT).await;
    let gone = |seen: &Seen, _: &[u8]| seen.buff_gone && !seen.closed.is_empty();
    assert_eq!(Seen::until(client, gone).await.closed, [target]);
    drop(it.client);
    it.server.await.unwrap();
}

#[tokio::test]
async fn a_weak_side_is_shown_again_after_a_teleport_and_gone_after_a_relog() {
    let mut it = world(60_000, 2).await;
    let client = &mut it.client;
    let shown = from_place(client, FIND_WEAKNESS, FRONT).await.opened;
    console(client, "/@teleport 5 16250 1253 -4410").await;
    client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let again = Seen::until(client, |seen, _| !seen.opened.is_empty()).await;
    assert_eq!((again.opened, again.closed), (shown, Vec::new()));
    drop(it.client);

    // The buff would show nothing and do nothing.
    let client = super::companions::relog(&it.db, it.address, "first", 1).await;
    let kept: Vec<_> = client.abnormalities.iter().map(|it| it.Id).collect();
    assert!(!kept.contains(&BUFF), "{kept:?}");
    drop(client);
    it.server.await.unwrap();
}

/// A strike at the weak side counts as one from behind for the critical chance too, which is
/// five times as high from there with this monster.
#[tokio::test]
async fn a_strike_at_the_weak_side_is_critical_as_often_as_one_from_behind() {
    const ROUNDS: usize = 8;
    let mut it = world_with((5, 7000), 60_000, 1).await;
    let client = &mut it.client;
    // With a tenth of its critical factor the Archer has a chance of about a third in front and
    // is certain of it from behind.
    console(client, "/@passive_on 3").await;
    let (mut in_front, mut weak) = (Vec::new(), Vec::new());
    for _ in 0..ROUNDS {
        in_front.extend(from_place(client, ARROW, FRONT).await.critical);
        let opened = from_place(client, FIND_WEAKNESS, FRONT).await.opened;
        let place = beside(&opened[0], 0.0);
        weak.extend(from_place(client, ARROW, place).await.critical);
    }
    assert_eq!((in_front.len(), &weak[..]), (ROUNDS, &[true; ROUNDS][..]));
    assert!(in_front.contains(&false), "{in_front:?}");
    drop(it.client);
    it.server.await.unwrap();
}
