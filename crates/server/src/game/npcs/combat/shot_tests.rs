// SPDX-License-Identifier: AGPL-3.0-only
//! Shots of monsters and of players' summons.

use super::*;
use crate::{
    game::terrain,
    npcs::{WorldSpace, player_summons::PlayerOwner},
    online::Players,
};
use tokio::sync::mpsc;

const ARCHER: u32 = 501;

/// An archer whose only skill is `skill`, and players who see it.
struct Range {
    registry: NpcRegistry,
    players: Players,
    archer: u64,
    began: Instant,
}

impl Range {
    fn new(zone: i32, [x, y, z]: [f32; 3], skill: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let rules = directory.path().join("rules.json");
        std::fs::write(
            &rules,
            format!(
                r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":{ARCHER}}},"MaxHp":1000,
                "Spawns":[{{"ZoneId":{zone},"X":{x},"Y":{y},"Z":{z}}}]}}]}}"#
            ),
        )
        .unwrap();
        let mut catalog = tera_datacenter::RuntimeCatalog::default();
        catalog.load_gameplay_rules(&rules).unwrap();
        let mut registry = NpcRegistry::default();
        registry.enable_impact_deadlines();
        registry.ensure_space(WorldSpace::Shared(zone), &catalog);
        let archer = *registry.npcs.keys().next().unwrap();
        let npc = registry.npcs.get_mut(&archer).unwrap();
        npc.template.is_villager = false;
        npc.template.behavior.attack_range = 400.0;
        npc.attack_skills = vec![serde_json::from_str(skill).unwrap()].into();
        Self {
            registry,
            players: Players::default(),
            archer,
            // All of the cast is over by now.
            began: Instant::now() - Duration::from_secs(5),
        }
    }

    fn player(&self, id: i32, [x, y, z]: [f32; 3]) -> mpsc::Receiver<Vec<u8>> {
        let zone = self.registry.npcs[&self.archer].space.zone_id();
        let mut player = super::super::tick_bench::player(id, zone, [self.archer].into());
        [player.x, player.y, player.z] = [x, y, z];
        let (mailbox, inbox) = mpsc::channel(256);
        player.mailbox = mailbox;
        self.players.lock().players.insert(id, player);
        inbox
    }

    /// One step of the fight with player 1. Whether the archer gives up.
    fn engage(&mut self, now: Instant) -> bool {
        let online = self.players.lock();
        let target = &online.players[&1];
        let target = (1, None, [target.x, target.y, target.z]);
        let NpcRegistry {
            npcs,
            next_action_id,
            impact_deadlines,
            ..
        } = &mut self.registry;
        let npc = npcs.get_mut(&self.archer).unwrap();
        npc.path_retry_at = None;
        npc.engage(
            &online,
            (&Default::default(), None),
            now,
            target,
            (next_action_id, impact_deadlines),
            &Default::default(),
        )
    }

    fn archer(&mut self) -> &mut SpawnedNpc {
        self.registry.npcs.get_mut(&self.archer).unwrap()
    }

    /// Strikes with all that is due.
    fn strike(&mut self) {
        self.registry.dispatch_impacts(&self.players, None);
    }
}

/// The packets a player got: their opcodes, and the arrows among them.
fn seen(inbox: &mut mpsc::Receiver<Vec<u8>>) -> (Vec<u16>, Vec<S_INSTANCE_ARROW>) {
    let (mut codes, mut arrows) = (Vec::new(), Vec::new());
    while let Ok(frame) = inbox.try_recv() {
        let code = u16::from_le_bytes([frame[2], frame[3]]);
        codes.push(code);
        if code == S_INSTANCE_ARROW::OPCODE {
            arrows.push(S_INSTANCE_ARROW::decode(&frame).unwrap());
        }
    }
    (codes, arrows)
}

const SHOT: &str = r#"{"SkillId":1101,"AttackRange":400.0,"ArrowMs":100,"Impacts":[{"DelayMs":150,
    "TargetingId":1,"Areas":[{"Radius":50.0,"Angle":0.0,"HpChange":{"Points":-10.0}}]}]}"#;

#[test]
fn an_arrow_leaves_before_it_strikes_and_only_to_somebody_who_is_there() {
    let mut range = Range::new(5, [0.0; 3], SHOT);
    let mut inbox = range.player(1, [300.0, 0.0, 0.0]);
    range.engage(range.began);
    range.strike();
    let (codes, arrows) = seen(&mut inbox);
    let place = |code| codes.iter().position(|&seen| seen == code);
    let (arrow, hit) = (
        place(S_INSTANCE_ARROW::OPCODE),
        place(S_EACH_SKILL_RESULT::OPCODE),
    );
    assert!(arrow.is_some() && arrow < hit, "{codes:?}");
    assert_eq!(arrows[0].Targets[0].Target, crate::online::game_id(1));
    assert_eq!(arrows[0].Ends[0].Z, ARROW_END_RAISE);
    assert_eq!(range.players.lock().players[&1].hp, 90);

    // Somebody else watches while the target dies, or leaves, before the arrow does.
    for gone in [
        |player: &mut crate::online::Player| player.hp = 0,
        |player: &mut crate::online::Player| player.zone = 6,
    ] {
        let mut range = Range::new(5, [0.0; 3], SHOT);
        let _target = range.player(1, [300.0, 0.0, 0.0]);
        let mut inbox = range.player(2, [300.0, 0.0, 0.0]);
        range.engage(range.began);
        let mut target = range.players.lock().players.remove(&1).unwrap();
        gone(&mut target);
        range.players.lock().players.insert(1, target);
        range.strike();
        let (codes, arrows) = seen(&mut inbox);
        assert!(codes.contains(&S_ACTION_STAGE::OPCODE) && arrows.is_empty());
        assert_eq!(range.players.lock().players[&2].hp, 100);
    }
}

#[test]
fn a_summon_heals_its_owner_with_its_shot_unless_a_wall_stops_it() {
    let heal = r#"{"SkillId":1103,"AttackRange":400.0,"ArrowMs":100,"MotionOnly":false,
        "OwnSide":[{"DelayMs":150,"Side":"Allies","Area":{"Radius":200.0,"Angle":5.0,
                    "MaxTargets":1,"HpChange":{"Points":30.0}}}]}"#;
    let zone = terrain::walled_continent();
    for (owner_at, hp) in [([600.0, 300.0, 0.0], 80), ([1_100.0, 0.0, 0.0], 50)] {
        let mut range = Range::new(zone, [900.0, 0.0, 0.0], heal);
        // The owner is behind the thrall, and what they fight in front of it.
        let _enemy = range.player(1, [950.0, 0.0, 0.0]);
        let mut inbox = range.player(2, owner_at);
        let hurt = |id: i32| range.players.lock().players.get_mut(&id).unwrap().hp = 50;
        hurt(1);
        hurt(2);
        let archer = range.archer();
        archer.hp = 500;
        archer.player_owner = Some(PlayerOwner {
            char_id: 2,
            expires_at: Instant::now() + Duration::from_secs(60),
            target: None,
            draws_aggro: false,
            standing: false,
        });
        range.engage(range.began);
        range.strike();
        let online = range.players.lock();
        assert_eq!(online.players[&2].hp, hp, "{owner_at:?}");
        assert_eq!(online.players[&1].hp, 50);
        drop(online);
        assert_eq!(range.archer().hp, 500, "not itself");
        let (_, arrows) = seen(&mut inbox);
        assert_eq!(arrows[0].Targets[0].Target, crate::online::game_id(2));
    }
}

#[test]
fn an_archer_goes_on_until_it_sees_its_target_or_gives_up() {
    let zone = terrain::walled_continent();
    let mut range = Range::new(zone, [900.0, 0.0, 0.0], SHOT);
    let _target = range.player(1, [1_100.0, 0.0, 0.0]);
    let tick = Duration::from_millis(crate::NPC_TICK_MS);
    let mut steps = 0;
    while range.archer().active_attack.is_none() {
        steps += 1;
        assert!(steps < 200, "it stands still at {:?}", range.archer().xyz);
        assert!(!range.engage(range.began + tick * steps));
    }
    // It stepped out from behind the wall, which ends at 200, and stopped there.
    let at = range.archer().xyz;
    assert!(at[1].abs() > 50.0 && at[0] < 1_050.0, "{at:?}");

    // Nobody gets up to the storey.
    let mut range = Range::new(zone, [-1_250.0, -1_250.0, 0.0], SHOT);
    let _target = range.player(1, [-1_250.0, -1_250.0, 300.0]);
    let gives_up = (0..50).any(|step| range.engage(range.began + tick * step));
    assert!(gives_up && range.archer().active_attack.is_none());
}
