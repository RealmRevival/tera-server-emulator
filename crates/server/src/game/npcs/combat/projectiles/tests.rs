// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::online::Player;
use tokio::sync::mpsc;

const DRAKE: u32 = 501;
const BLAST: u32 = 1102;

/// A drake at the origin that faces along X and launches its projectile `launch` at once.
/// `blast` is the projectile: it takes 10 points each time it strikes.
struct Lair {
    registry: NpcRegistry,
    players: Players,
    drake: u64,
    began: Instant,
}

impl Lair {
    fn new(launch: &str, blast: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let rules = directory.path().join("rules.json");
        std::fs::write(
            &rules,
            format!(
                r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":{DRAKE}}},"MaxHp":1000,
                "Spawns":[{{"ZoneId":5,"X":0,"Y":0,"Z":0}}]}}]}}"#
            ),
        )
        .unwrap();
        let mut catalog = tera_datacenter::RuntimeCatalog::default();
        catalog.load_gameplay_rules(&rules).unwrap();
        let mut registry = NpcRegistry::default();
        registry.enable_impact_deadlines();
        registry.ensure_space(WorldSpace::Shared(5), &catalog);
        let drake = *registry.npcs.keys().next().unwrap();
        let mut skill: NpcAttackSkill = serde_json::from_str(&format!(
            r#"{{"SkillId":1101,"Launches":[{{"SkillId":{BLAST},{launch}}}]}}"#
        ))
        .unwrap();
        let areas = r#"[{"Radius":40.0,"Angle":360.0,"HpChange":{"Points":-10.0}}]"#;
        let blast = blast.replace("AREAS", areas);
        let projectile = format!(r#"{{"Skill":{{"SkillId":{BLAST},"Impacts":[{blast}}}"#);
        skill
            .projectiles
            .push(Arc::new(serde_json::from_str(&projectile).unwrap()));
        let npc = registry.npcs.get_mut(&drake).unwrap();
        npc.template.is_villager = false;
        npc.attack_skills = vec![skill].into();
        Self {
            registry,
            players: Players::default(),
            drake,
            began: Instant::now(),
        }
    }

    fn player(&self, id: i32, at: [f32; 3]) -> mpsc::Receiver<Vec<u8>> {
        let mut player = crate::npcs::tick_bench::player(id, 5, HashSet::from([self.drake]));
        [player.x, player.y, player.z] = at;
        let (mailbox, inbox) = mpsc::channel(256);
        player.mailbox = mailbox;
        self.players.lock().players.insert(id, player);
        inbox
    }

    fn change(&self, id: i32, change: impl FnOnce(&mut Player)) {
        let mut online = self.players.lock();
        let mut player = online.players.remove(&id).unwrap();
        change(&mut player);
        online.players.insert(id, player);
    }

    /// The drake sends its projectile towards where player 1 stands.
    fn launch(&mut self) {
        let npc = &self.registry.npcs[&self.drake];
        let skill = &npc.attack_skills[0];
        let launch = skill.launches[0];
        let online = self.players.lock();
        let target = &online.players[&1];
        self.registry.launched.push(Launched {
            npc: self.drake,
            launch,
            projectile: skill.projectile(launch.skill_id).unwrap().clone(),
            skill: (9, DRAKE, skill.skill_id),
            at: self.began,
            xyz: npc.xyz,
            heading: 0,
            aim: middle(player_body([target.x, target.y, target.z])),
            target: Some(Target(1, None)),
        });
        drop(online);
        self.until(0);
    }

    fn until(&mut self, ms: u64) {
        let now = self.began + Duration::from_millis(ms);
        let mut online = self.players.lock();
        self.registry.advance_projectiles(&mut online, now);
    }

    fn hp(&self, id: i32) -> i64 {
        self.players.lock().players[&id].hp
    }

    fn places(&self) -> Vec<[f32; 3]> {
        let live = self.registry.projectiles.live.values();
        live.map(|it| it.strike.start_xyz).collect()
    }
}

/// The packets of type `P` a player got.
fn packets<P: Packet>(inbox: &mut mpsc::Receiver<Vec<u8>>, opcode: u16) -> Vec<P> {
    let mut found = Vec::new();
    while let Ok(frame) = inbox.try_recv() {
        if u16::from_le_bytes([frame[2], frame[3]]) == opcode {
            found.push(P::decode(&frame).unwrap());
        }
    }
    found
}

/// Strikes ten times a second as long as it flies, each target once, and ends with a hit.
const BOLT: &str = r#"{"DelayMs":0,"IntervalMs":100,"UntilMs":100,"TargetingId":1,"Areas":AREAS}]},"Vanishes":true"#;

#[test]
fn a_straight_projectile_strikes_whoever_is_in_its_way_and_ends() {
    let mut lair = Lair::new(r#""Speed":1000.0,"Range":800.0,"Height":20.0"#, BOLT);
    let mut inbox = lair.player(1, [500.0, 0.0, 0.0]);
    lair.launch();
    let spawn = packets::<S_SPAWN_PROJECTILE>(&mut inbox, S_SPAWN_PROJECTILE::OPCODE);
    let [spawn] = &spawn[..] else {
        panic!("{} projectiles", spawn.len());
    };
    assert_eq!((spawn.HuntingZone, spawn.Owner), (9, lair.drake));
    assert_eq!(spawn.SkillId, 0x1_1009_0000 | u64::from(BLAST));
    assert!(spawn.Moving && (spawn.DestX - 800.0).abs() < 1.0);
    lair.until(350);
    assert_eq!(lair.hp(1), 100, "it is still on its way");
    assert!(!lair.registry.npcs[&lair.drake].combat_ai.has_hit());
    lair.until(1_000);
    assert_eq!(lair.hp(1), 90);
    // It counts as a hit of the drake.
    assert!(lair.registry.npcs[&lair.drake].combat_ai.has_hit());
    assert!(lair.places().is_empty());
    let end = packets::<S_DESPAWN_PROJECTILE>(&mut inbox, S_DESPAWN_PROJECTILE::OPCODE);
    assert_eq!(end.len(), 1);
    assert_eq!((end[0].Id, end[0].Hit), (spawn.Id, true));
}

#[test]
fn who_walks_out_of_the_line_is_missed() {
    let mut lair = Lair::new(r#""Speed":1000.0,"Range":800.0"#, BOLT);
    let mut inbox = lair.player(1, [500.0, 0.0, 0.0]);
    lair.launch();
    lair.change(1, |player| player.y = 150.0);
    lair.until(700);
    assert_eq!(lair.places().len(), 1);
    lair.until(900);
    assert_eq!(lair.hp(1), 100);
    assert!(lair.places().is_empty());
    let end = packets::<S_DESPAWN_PROJECTILE>(&mut inbox, S_DESPAWN_PROJECTILE::OPCODE);
    assert_eq!(end.iter().map(|end| end.Hit).collect::<Vec<_>>(), [false]);
}

#[test]
fn a_homing_projectile_follows_its_target() {
    let launch = r#""Speed":400.0,"Range":4000.0,"Homing":true"#;
    let mut lair = Lair::new(launch, BOLT);
    let mut inbox = lair.player(1, [500.0, 0.0, 0.0]);
    lair.launch();
    lair.change(1, |player| [player.x, player.y] = [0.0, 500.0]);
    lair.until(500);
    let turns =
        packets::<S_CHANGE_DESTPOS_PROJECTILE>(&mut inbox, S_CHANGE_DESTPOS_PROJECTILE::OPCODE);
    assert_eq!(turns.len(), 1, "one turn is told once");
    assert_eq!((turns[0].X, turns[0].Y), (0.0, 500.0));
    lair.until(3_000);
    assert_eq!(lair.hp(1), 90);
    assert!(lair.places().is_empty());
}

#[test]
fn a_wall_stops_a_projectile_unless_it_ignores_walls() {
    for (launch, passes) in [("", false), (r#","ThroughWalls":true"#, true)] {
        let launch = format!(r#""Speed":1000.0,"Range":800.0{launch}"#);
        let mut lair = Lair::new(&launch, BOLT);
        lair.player(1, [500.0, 0.0, 0.0]);
        lair.launch();
        let at = lair.began + Duration::from_millis(300);
        let projectile = lair.registry.projectiles.live.values_mut().next().unwrap();
        // A wall stands 200 units away.
        let sees = |from: [f32; 3], to: [f32; 3]| (from[0] < 200.0) == (to[0] < 200.0);
        assert_eq!(projectile.advance(at, sees), passes);
    }
}

#[test]
fn what_flies_arrives_after_its_caster_died_and_what_lies_goes_with_it() {
    let mist = r#"{"DelayMs":100,"IntervalMs":100,"UntilMs":100,"TargetingId":-1,"Areas":AREAS}]},"LifeMs":5000"#;
    let cases = [
        (r#""Speed":1000.0,"Range":800.0"#, BOLT, 90),
        (r#""Homing":true"#, mist, 100),
    ];
    for (launch, blast, left) in cases {
        let mut lair = Lair::new(launch, blast);
        lair.player(1, [500.0, 0.0, 0.0]);
        lair.launch();
        lair.registry
            .npcs
            .get_mut(&lair.drake)
            .unwrap()
            .die(lair.began);
        let online = lair.players.lock();
        lair.registry.drop_abandoned_projectiles(&online);
        drop(online);
        lair.until(1_000);
        assert_eq!(lair.hp(1), left, "{launch}");
    }
}

#[test]
fn one_that_lies_strikes_again_and_again_where_its_target_stood() {
    // The second targeting begins at 1 s and ends the first; it lies for 1.5 s.
    let mist = r#"{"DelayMs":0,"IntervalMs":200,"UntilMs":200,"TargetingId":-1,"Areas":AREAS},
        {"DelayMs":1000,"TargetingId":-1,"Areas":AREAS}]},"LifeMs":1500"#;
    let mut lair = Lair::new(r#""Homing":true"#, mist);
    let mut inbox = lair.player(1, [500.0, 0.0, 0.0]);
    lair.launch();
    let spawn = packets::<S_SPAWN_PROJECTILE>(&mut inbox, S_SPAWN_PROJECTILE::OPCODE);
    assert_eq!((spawn[0].X, spawn[0].Moving), (500.0, false));
    assert_eq!(lair.hp(1), 90);
    lair.until(900);
    assert_eq!(lair.hp(1), 50, "at 200, 400, 600 and 800 ms");
    lair.until(1_400);
    assert_eq!(lair.hp(1), 40);
    lair.until(1_500);
    assert!(lair.places().is_empty());
}

#[test]
fn projectiles_for_everyone_spare_riders_the_dead_and_other_spaces() {
    let blast = r#"{"DelayMs":100,"TargetingId":-1,"Areas":AREAS}]},"LifeMs":100"#;
    let mut lair = Lair::new(r#""Homing":true,"EveryoneWithin":1000.0"#, blast);
    let mut inbox = lair.player(1, [500.0, 0.0, 0.0]);
    for id in 2..=6 {
        lair.player(id, [0.0, 150.0 * id as f32, 0.0]);
    }
    lair.change(3, |rider| rider.flying = true);
    lair.change(4, |dead| dead.hp = 0);
    lair.change(5, |elsewhere| elsewhere.zone = 6);
    lair.change(6, |far| far.y = 1_100.0);
    lair.launch();
    let spawns = packets::<S_SPAWN_PROJECTILE>(&mut inbox, S_SPAWN_PROJECTILE::OPCODE);
    assert_eq!(spawns.len(), 2);
    // The rider and the dead lie in the area of another player's blast all the same.
    lair.change(3, |rider| [rider.x, rider.y] = [500.0, 0.0]);
    lair.change(4, |dead| [dead.x, dead.y] = [500.0, 0.0]);
    lair.until(100);
    assert_eq!(
        [1, 2, 3, 4, 5, 6].map(|id| lair.hp(id)),
        [90, 90, 100, 0, 100, 100]
    );
}

#[test]
fn what_follows_a_player_lets_go_of_a_flier_out_of_reach() {
    let soar = |lair: &Lair, up: f32| {
        lair.change(1, |flier| {
            flier.soaring = Some(Vec::new());
            flier.z = up;
        });
    };
    let highest = |lair: &Lair| lair.places().iter().map(|at| at[2]).fold(0.0, f32::max);
    for (up, follows) in [(20.0, true), (3_000.0, false)] {
        // What appears at its target does not appear at one up there.
        let blast = r#"{"DelayMs":100,"TargetingId":-1,"Areas":AREAS}]},"LifeMs":100"#;
        let mut lair = Lair::new(r#""Homing":true"#, blast);
        let _inbox = lair.player(1, [100.0, 0.0, 0.0]);
        soar(&lair, up);
        lair.launch();
        assert_eq!(!lair.places().is_empty(), follows, "{up} above");
    }
    // What is under way flies straight on when its target rises.
    let mut lair = Lair::new(
        r#""Homing":true,"Speed":200.0,"Range":3000.0,"Height":20.0"#,
        BOLT,
    );
    let _inbox = lair.player(1, [900.0, 0.0, 0.0]);
    lair.launch();
    lair.until(500);
    soar(&lair, 3_000.0);
    lair.until(3_000);
    assert!(highest(&lair) < 100.0, "{:?}", lair.places());
    assert_eq!(lair.places().len(), 1);
}

#[test]
fn what_lies_is_shown_again_to_who_comes_back() {
    let mist = r#"{"DelayMs":0,"TargetingId":-1,"Areas":AREAS}]},"LifeMs":60000"#;
    let mut lair = Lair::new(r#""Homing":true"#, mist);
    let mut inbox = lair.player(1, [500.0, 0.0, 0.0]);
    lair.launch();
    let drake = HashSet::from([lair.drake]);
    let mut shown = |lair: &mut Lair| {
        let online = lair.players.lock();
        lair.registry.show_lying_projectiles(&online);
        drop(online);
        let (mut came, mut went) = (0, 0);
        while let Ok(frame) = inbox.try_recv() {
            let opcode = u16::from_le_bytes([frame[2], frame[3]]);
            came += i32::from(opcode == S_SPAWN_PROJECTILE::OPCODE);
            went += i32::from(opcode == S_DESPAWN_PROJECTILE::OPCODE);
        }
        (came, went)
    };
    assert_eq!(shown(&mut lair), (1, 0), "with the launch");
    assert_eq!(shown(&mut lair), (0, 0));
    // Out of sight of the drake, and back.
    lair.change(1, |player| player.visible_npcs.clear());
    assert_eq!(shown(&mut lair), (0, 1));
    lair.change(1, |player| player.visible_npcs = drake.clone());
    assert_eq!(shown(&mut lair), (1, 0));
    // Into another space, and back.
    lair.change(1, |player| player.zone = 6);
    assert_eq!(shown(&mut lair), (0, 0), "nobody tells another space");
    lair.change(1, |player| player.zone = 5);
    assert_eq!(shown(&mut lair), (1, 0));
    // Through a loading screen between two ticks: nothing but the new NPCs tells of it.
    lair.registry.forget_projectiles(1, &drake);
    assert_eq!(shown(&mut lair), (1, 0));
}

#[test]
fn a_block_faces_the_place_a_projectile_was_thrown_from() {
    // It strikes after 600 ms, when it is 100 units past the player. A Shield Wall lets nothing
    // through from its front.
    let bolt = BOLT.replace(r#""DelayMs":0"#, r#""DelayMs":600"#);
    let bolt = bolt.replace("AREAS", r#"[{"Radius":150.0,"HpChange":{"Points":-10.0}}]"#);
    for (heading, left) in [(i16::MIN, 100), (0, 90)] {
        let mut lair = Lair::new(r#""Speed":1000.0,"Range":800.0"#, &bolt);
        lair.player(1, [500.0, 0.0, 0.0]);
        lair.change(1, |player| {
            player.heading = heading;
            player.block = Some(crate::online::BlockStance {
                action_id: 1,
                all_direction: false,
                succeeded: false,
                zone: None,
                wall: Some(0),
                stamina: 1_000,
                max_stamina: 1_000,
                perfect: Default::default(),
                perfect_gift: 0,
                lent_by: None,
                monsters_only: false,
            });
        });
        lair.change(1, |player| {
            player.action = Some(crate::online::PlayerAction {
                skill_id: 77,
                action_id: 1,
                started: tokio::time::Instant::now(),
                speed: 1.0,
                gets_up: false,
                damage_rate: 1.0,
                motion: Default::default(),
            });
        });
        lair.launch();
        lair.until(700);
        assert_eq!(lair.hp(1), left, "{heading}");
        // It takes HP without doing damage, which is not worth anything to a block.
        lair.change(1, |player| {
            assert_eq!(player.block.unwrap().succeeded, left == 100);
            assert!(player.block_toll.blocked_by.is_empty());
        });
    }
}

#[test]
fn a_fast_projectile_strikes_only_at_its_beats() {
    // 400 units from beat to beat: it passes over whoever stands between two of them.
    for (x, left) in [(400.0, 90), (600.0, 100), (800.0, 90)] {
        let mut lair = Lair::new(r#""Speed":4000.0,"Range":1200.0"#, BOLT);
        lair.player(1, [x, 0.0, 0.0]);
        lair.launch();
        lair.until(1_000);
        assert_eq!(lair.hp(1), left, "{x}");
    }
}

/// Gives abnormality 7 to its own side three times on its way.
const BLESSING: &str = r#"],"Gifts":[{"DelayMs":100,"IntervalMs":200,"UntilMs":500,"TargetingId":1,
    "Side":"Allies","Area":{"Radius":50.0,"Angle":360.0},
    "Abnormalities":[{"AbnormalityId":7}]}]}"#;

#[test]
fn a_projectile_gives_where_it_is_as_long_as_its_npc_lives() {
    let mut lair = Lair::new(r#""Speed":1000.0,"Range":400.0"#, BLESSING);
    let _inbox = lair.player(1, [500.0, 0.0, 0.0]);
    lair.launch();
    let given = |lair: &mut Lair| -> Vec<f32> {
        let npc = lair.registry.npcs.get_mut(&lair.drake).unwrap();
        let due = std::mem::take(&mut npc.aftermath).into_iter();
        due.map(|it| match it {
            Aftermath::Gift { origin, .. } => origin[0].round(),
            Aftermath::Call(..) => panic!("nobody is called"),
            Aftermath::SkillEnded(_) => panic!("no skill ended"),
        })
        .collect()
    };
    lair.until(200);
    assert_eq!(given(&mut lair), [100.0]);
    lair.until(1_000);
    assert_eq!(given(&mut lair), [300.0], "it was gone before the third");
    assert!(lair.places().is_empty());
}

/// A villager in the way of a bolt is struck, unless the thrower is back for a quest.
#[test]
fn a_projectile_spares_the_npcs_of_another_side() {
    const VILLAGER: u64 = 99;
    for back in [false, true] {
        let mut lair = Lair::new(r#""Speed":1000.0,"Range":800.0,"Height":20.0"#, BOLT);
        let mut other = Lair::new(r#""Speed":1000.0"#, BOLT);
        let mut villager = other.registry.npcs.remove(&other.drake).unwrap();
        villager.game_id = VILLAGER;
        villager.template.is_villager = true;
        villager.xyz = [250.0, 0.0, 0.0];
        lair.registry.npcs.insert(VILLAGER, villager);
        if back {
            let drake = lair.registry.npcs.get_mut(&lair.drake).unwrap();
            drake.encore = Some(drake.template.key);
        }
        let _inbox = lair.player(1, [500.0, 0.0, 0.0]);
        lair.launch();
        lair.until(350);
        let struck = lair.registry.npc_hits.iter();
        let struck = struck.filter(|hit| hit.target == VILLAGER).count();
        assert_eq!(struck, usize::from(!back));
    }
}
