// SPDX-License-Identifier: AGPL-3.0-only
//! Chains of works, and what a monster remembers when its target changes.

use super::super::{NpcRegistry, tick_bench::player};
use super::*;
use crate::online::Players;
use std::sync::Arc;
use tera_datacenter::{
    NpcAiAttack, NpcAiNext, NpcAiNextTrigger, NpcAiTrigger, NpcCombatAi, QuestNpc,
};
use tera_protocol::{
    packets::{S_ACTION_END, S_ACTION_STAGE, S_QUEST_BALLOON},
    wire::Packet,
};
use tokio::sync::mpsc;

const SPACE: WorldSpace = WorldSpace::Shared(5);
/// Skill of work `n` is 1100 + `n`; that of work 9 lasts a minute.
const LONG: u32 = 9;

fn work(id: u32, nexts: &[(u32, f32, bool)]) -> NpcAiAttack {
    NpcAiAttack {
        walks_into_reach: false,
        keeps_distance: false,
        id,
        action: NpcAiAction::Skill(1100 + id),
        anger_action: None,
        probability: 0.0,
        distance_rate: 1.0,
        cooldown_ms: 0,
        conditions: Vec::new(),
        nexts: nexts
            .iter()
            .map(|&(attack, probability, checked)| NpcAiNext {
                attack,
                probability,
                checked,
            })
            .collect(),
        next_trigger: None,
        says: None,
        ignores_new_target: false,
    }
}

fn catalog() -> Arc<RuntimeCatalog> {
    let directory = tempfile::tempdir().unwrap();
    let skills: Vec<String> = (1..=LONG)
        .map(|id| {
            let lasts = if id == LONG { 60_000 } else { 1 };
            format!(
                r#"{{"SkillId":{},"DurationMs":{lasts},"HitDelayMs":0,"AttackRange":500.0}}"#,
                1100 + id
            )
        })
        .collect();
    for (name, text) in [
        (
            "npcs.tsv",
            "header\n9\t502\t1\t1\t100000\t1\t0\tWolf\t0\t0\t0\t0\t0\t0\t0\t0\t2\t0\t0\t0\t[]\n"
                .to_owned(),
        ),
        (
            "npc_skills.json",
            format!(
                r#"[{{"HuntingZoneId":9,"TemplateId":502,"Skills":[{}]}}]"#,
                skills.join(",")
            ),
        ),
        (
            "reactions.json",
            r#"[{"Npc":true,"Body":0,"Motion":2,"ReactionId":2,"DurationMs":50}]"#.to_owned(),
        ),
    ] {
        std::fs::write(directory.path().join(name), text).unwrap();
    }
    Arc::new(RuntimeCatalog::from_cache(directory.path()).unwrap())
}

/// A wolf with these works and two players beside it, who see it.
struct Fight {
    registry: NpcRegistry,
    players: Players,
    inbox: mpsc::Receiver<Vec<u8>>,
}

impl Fight {
    fn new(attacks: Vec<NpcAiAttack>, triggers: Vec<NpcAiTrigger>) -> Self {
        let catalog = catalog();
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        let key = QuestNpc {
            hunting_zone_id: 9,
            template_id: 502,
        };
        let players = Players::default();
        registry.gm_spawn(&players.lock(), &catalog, SPACE, (key, 1), ([0.0; 3], 0));
        registry.initialized_spaces.insert(SPACE);
        let npc = registry.npcs.values_mut().next().unwrap();
        npc.template.behavior.leash_range = 10_000.0;
        npc.template.behavior.combat_ai = Some(Arc::new(NpcCombatAi {
            attacks,
            triggers,
            ..Default::default()
        }));
        let id = npc.game_id;
        let (mailbox, inbox) = mpsc::channel(4096);
        for char_id in [1, 2] {
            let mut player = player(char_id, 5, [id].into());
            (player.x, player.y) = (100.0, 10.0 * char_id as f32);
            if char_id == 1 {
                player.mailbox = mailbox.clone();
            }
            players.lock().players.insert(char_id, player);
        }
        Self {
            registry,
            players,
            inbox,
        }
    }

    fn npc(&mut self) -> &mut SpawnedNpc {
        self.registry.npcs.values_mut().next().unwrap()
    }

    /// The works chosen one after another once `first` has begun; zero stands for none.
    fn chain(&mut self, first: u32, seed: u64, length: usize) -> Vec<u32> {
        let now = Instant::now();
        let npc = self.registry.npcs.values_mut().next().unwrap();
        npc.wander_rng = crate::damage::SplitMix(seed);
        npc.combat_ai = CombatAiState::default();
        npc.combat_ai.started = Some(now);
        npc.combat_ai.queued = Some(Queued {
            work: first,
            target: None,
            shown: false,
        });
        npc.threat = [(1, 100.0)].into();
        npc.aggro_target = Some(1);
        let online = self.players.lock();
        let world = AiWorld {
            online: Some(&online),
            ..AiWorld::default()
        };
        let mut chosen = Vec::new();
        for _ in 0..=length {
            let views = npc.hate_list_views(&online);
            chosen.push(match npc.choose_work_for(views[0], &views, world, now) {
                Chosen::Act(NpcAiAction::Skill(skill)) => skill - 1100,
                _ => 0,
            });
            npc.combat_ai.finish_work();
        }
        assert_eq!(chosen.remove(0), first);
        chosen
    }

    /// Runs the world until the wolf has begun `count` more skills, and returns their works.
    fn begun(&mut self, count: usize) -> Vec<u32> {
        let until = Instant::now() + Duration::from_secs(20);
        let mut works = Vec::new();
        while works.len() < count {
            assert!(Instant::now() < until, "only {works:?}");
            self.npc().next_attack_at = None;
            self.registry.tick(&self.players, &Default::default(), None);
            while let Ok(frame) = self.inbox.try_recv() {
                if u16::from_le_bytes([frame[2], frame[3]]) == S_ACTION_STAGE::OPCODE {
                    let stage = S_ACTION_STAGE::decode(&frame).unwrap();
                    works.push((stage.SkillId & 0xffff) as u32 - 1100);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        works
    }

    /// How the action under way ended within one tick, if it did.
    fn ended(&mut self) -> Option<u32> {
        while self.inbox.try_recv().is_ok() {}
        self.registry.tick(&self.players, &Default::default(), None);
        let frames = std::iter::from_fn(|| self.inbox.try_recv().ok());
        frames
            .filter(|frame| u16::from_le_bytes([frame[2], frame[3]]) == S_ACTION_END::OPCODE)
            .map(|frame| S_ACTION_END::decode(&frame).unwrap().Type)
            .next()
    }

    fn kill(&mut self, char_id: i32) {
        self.players.lock().players.get_mut(&char_id).unwrap().hp = 0;
    }
}

fn never() -> Vec<NpcAiCondition> {
    vec![NpcAiCondition::CombatTimeBelow(0)]
}

#[test]
fn one_of_several_links_is_drawn_by_its_chance() {
    let mut fight = Fight::new(
        vec![
            work(1, &[(2, 0.3, false), (3, 0.5, false)]),
            work(2, &[]),
            work(3, &[]),
        ],
        Vec::new(),
    );
    let mut times = [0; 4];
    for seed in 0..2_000 {
        times[fight.chain(1, seed, 1)[0] as usize] += 1;
    }
    // The chance that is left ends the chain.
    for (work, expected) in [(0, 400), (2, 600), (3, 1_000)] {
        let times: i32 = times[work];
        assert!((times - expected).abs() < 100, "work {work}: {times}");
    }
}

#[test]
fn a_drawn_work_whose_conditions_fail_ends_the_chain() {
    let mut barred = work(2, &[]);
    barred.conditions = never();
    let works = |checked| {
        vec![
            work(1, &[(2, 0.5, checked), (3, 0.5, false)]),
            barred.clone(),
            work(3, &[]),
        ]
    };
    let follows = |checked| {
        let mut fight = Fight::new(works(checked), Vec::new());
        let mut follows: Vec<u32> = (0..50).map(|seed| fight.chain(1, seed, 1)[0]).collect();
        follows.sort_unstable();
        follows.dedup();
        follows
    };
    assert_eq!(follows(true), [0, 3], "no other link takes its place");
    assert_eq!(follows(false), [2, 3], "this link does not ask");
}

#[test]
fn a_linked_work_neither_heeds_nor_starts_its_cooldown() {
    let mut second = work(2, &[]);
    second.cooldown_ms = 3_600_000;
    let mut fight = Fight::new(vec![work(1, &[(2, 1.0, false)]), second], Vec::new());
    assert_eq!(fight.chain(1, 1, 2), [2, 0]);
    let state = &fight.npc().combat_ai;
    assert!(state.work_ready.contains_key(&1) && !state.work_ready.contains_key(&2));
    assert_eq!(state.work_counts.get(&1), Some(&1));
    assert_eq!(state.work_counts.get(&2), None);
}

#[test]
fn a_chain_has_at_most_thirty_links() {
    let mut fight = Fight::new(vec![work(1, &[(1, 1.0, false)])], Vec::new());
    let chain = fight.chain(1, 1, 31);
    assert_eq!(chain[..30], [1; 30]);
    assert_eq!(chain[30], 0);
}

#[test]
fn the_work_of_a_linked_trigger_runs_after_the_chain() {
    let mut first = work(1, &[(2, 1.0, false)]);
    first.next_trigger = Some(NpcAiNextTrigger {
        trigger: 7,
        probability: 1.0,
    });
    let trigger = |conditions| NpcAiTrigger {
        id: 7,
        attack: 4,
        // Never by itself.
        probability: 0.0,
        cooldown_ms: 3_600_000,
        conditions,
    };
    let works = vec![
        first,
        work(2, &[(3, 1.0, false)]),
        work(3, &[]),
        work(4, &[]),
    ];
    let mut fight = Fight::new(works.clone(), vec![trigger(Vec::new())]);
    assert_eq!(fight.chain(1, 1, 4), [2, 3, 4, 0]);
    let mut fight = Fight::new(works, vec![trigger(never())]);
    assert_eq!(fight.chain(1, 1, 3), [2, 3, 0]);
}

#[test]
fn a_chain_stays_with_its_target_while_that_one_lives() {
    let mut fight = Fight::new(
        vec![work(1, &[(2, 1.0, false)]), work(2, &[(2, 1.0, false)])],
        Vec::new(),
    );
    assert_eq!(fight.chain(1, 1, 1), [2]);
    // Another player leads the hate list by now.
    let aimed = |fight: &mut Fight| {
        let npc = fight.registry.npcs.values_mut().next().unwrap();
        npc.aggro_target = Some(2);
        let online = fight.players.lock();
        let world = AiWorld {
            online: Some(&online),
            ..AiWorld::default()
        };
        let view = TargetView::new([0.0; 3], [100.0, 20.0, 0.0], 100.0, None).of(2);
        npc.choose_work_for(view, &[view], world, Instant::now());
        npc.combat_ai.finish_work();
        npc.combat_ai.aimed.map(|aimed| aimed.char_id)
    };
    assert_eq!(aimed(&mut fight), Some(1));
    fight.kill(1);
    assert_eq!(aimed(&mut fight), None, "the one it fights now");
}

#[test]
fn cooldowns_outlast_the_target_but_not_the_fight() {
    let mut rare = work(1, &[]);
    (rare.probability, rare.cooldown_ms) = (1.0, 3_600_000);
    let mut common = work(2, &[]);
    common.probability = 1.0;
    let mut fight = Fight::new(vec![rare, common], Vec::new());
    fight.npc().add_aggro(1, 100.0);
    fight.npc().add_aggro(2, 100.0);
    assert_eq!(fight.begun(3), [1, 2, 2]);
    // It turns to the second player and remembers.
    assert_eq!(fight.npc().aggro_target, Some(1));
    fight.kill(1);
    assert_eq!(fight.begun(2), [2, 2]);
    assert_eq!(fight.npc().aggro_target, Some(2));
    assert!(!fight.npc().combat_ai.work_ready.is_empty());
    // With nobody left the fight is over.
    fight.kill(2);
    let until = Instant::now() + Duration::from_secs(20);
    while !fight.npc().combat_ai.work_ready.is_empty() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
        fight
            .registry
            .tick(&fight.players, &Default::default(), None);
    }
    assert_eq!(fight.npc().aggro_target, None);
}

#[test]
fn a_new_target_cuts_an_attack_and_its_chain() {
    let long = |kept: bool| {
        let mut long = work(LONG, &[(2, 1.0, false)]);
        long.probability = 1.0;
        long.ignores_new_target = kept;
        vec![long, work(2, &[])]
    };
    let begin = |works| {
        let mut fight = Fight::new(works, Vec::new());
        fight.npc().add_aggro(1, 100.0);
        assert_eq!(fight.begun(1), [LONG]);
        fight
    };
    let mut fight = begin(long(false));
    // A small lead is not enough.
    fight.npc().add_aggro(2, 249.0);
    assert_eq!((fight.npc().aggro_target, fight.ended()), (Some(1), None));
    fight.npc().add_aggro(2, 1.0);
    assert_eq!(fight.npc().aggro_target, Some(2));
    assert_eq!(fight.ended(), Some(15));
    assert_eq!(fight.begun(1), [LONG], "and not the linked work");

    // Neither if the work or the whole monster goes on regardless.
    let mut fight = begin(long(true));
    fight.npc().add_aggro(2, 1_000.0);
    assert_eq!((fight.npc().aggro_target, fight.ended()), (Some(2), None));
    let mut fight = begin(long(false));
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    ai.ignores_new_target = true;
    fight.npc().combat_ai.ignores_new_target = true;
    fight.npc().add_aggro(2, 1_000.0);
    assert_eq!((fight.npc().aggro_target, fight.ended()), (Some(2), None));

    // A forced target takes over without a cut, and so does the next after a death.
    let mut fight = begin(long(false));
    let shout = tera_assets::SkillAggro {
        top_aggro_ms: 60_000,
        ..Default::default()
    };
    fight.npc().threat.insert(2, 1.0);
    fight.npc().apply_skill_aggro(2, shout, Instant::now());
    assert_eq!((fight.npc().aggro_target, fight.ended()), (Some(2), None));
    let mut fight = begin(long(false));
    fight.npc().threat.insert(2, 1.0);
    assert_eq!(fight.npc().drop_aggro(1), Some(2));
    assert_eq!(fight.ended(), None);
}

#[test]
fn a_reaction_ends_the_chain() {
    let mut long = work(LONG, &[(2, 1.0, false)]);
    long.probability = 1.0;
    let mut fight = Fight::new(vec![long, work(2, &[])], Vec::new());
    fight.npc().add_aggro(1, 100.0);
    assert_eq!(fight.begun(1), [LONG]);
    let area = tera_datacenter::AreaReaction {
        basic_rate: 1.0e9,
        basic_motion: 2,
        ..Default::default()
    };
    let push = crate::online::Push {
        area: &area,
        id: 1,
        from: [10.0, 0.0, 0.0],
        heading: 0,
        strength: 1.0e9,
        level: 1,
        size: None,
        enraged: false,
        shift: Default::default(),
        critical: false,
        categories: &[],
        obstacles: &crate::npcs::OPEN,
    };
    let id = fight.npc().game_id;
    let mut roll = crate::damage::SplitMix(1);
    let reaction = fight.registry.react(SPACE, id, &push, false, &mut roll);
    assert!(reaction.is_some());
    assert_eq!(fight.begun(1), [LONG], "and not the linked work");
}

#[test]
fn a_monster_comes_as_near_as_the_works_of_its_pattern_need() {
    let mut far = work(1, &[]);
    far.probability = 1.0;
    let mut unknown = work(99, &[]);
    unknown.probability = 1.0;
    let mut fight = Fight::new(vec![far, work(2, &[]), unknown], Vec::new());
    // Every skill reaches 500 units here; the client has none for work 99.
    assert_eq!(fight.npc().combat_attack_range(), 500.0);
    let weight = |work, distance_rate| tera_datacenter::NpcAiWeight {
        work,
        probability: 1.0,
        distance_rate,
    };
    let phase = |list, works| tera_datacenter::NpcAiPhase {
        last: None,
        list,
        default: true,
        min_health: 0.0,
        max_health: 1.0,
        works,
        triggers: Vec::new(),
        rage: None,
    };
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    ai.phases = vec![
        phase(1, vec![weight(1, 1.0), weight(2, 0.1)]),
        phase(2, vec![weight(2, 0.1), weight(99, 10.0)]),
    ];
    assert_eq!(fight.npc().combat_attack_range(), 500.0);
    fight.npc().combat_ai.change_pattern_list(2);
    assert_eq!(fight.npc().combat_attack_range(), 50.0);
}

#[test]
fn a_taunt_cuts_also_works_that_go_on_for_others() {
    for (whole, ended) in [(false, Some(15)), (true, None)] {
        let mut long = work(LONG, &[]);
        long.probability = 1.0;
        long.ignores_new_target = true;
        let mut fight = Fight::new(vec![long], Vec::new());
        let ai = fight
            .npc()
            .template
            .behavior
            .combat_ai
            .as_mut()
            .map(Arc::make_mut)
            .unwrap();
        ai.ignores_new_target = whole;
        fight.npc().add_aggro(1, 100.0);
        assert_eq!(fight.begun(1), [LONG]);
        let taunt = tera_assets::SkillAggro {
            taunt_level: 100,
            ..Default::default()
        };
        fight.npc().threat.insert(2, 1.0);
        fight.npc().apply_skill_aggro(2, taunt, Instant::now());
        assert_eq!((fight.npc().aggro_target, fight.ended()), (Some(2), ended));
        if whole {
            continue;
        }
        // The one it fights already changes nothing.
        assert_eq!(fight.begun(1), [LONG]);
        fight.npc().apply_skill_aggro(2, taunt, Instant::now());
        assert_eq!(fight.ended(), None);
    }
}

#[test]
fn a_walk_to_a_fixed_place_goes_on_for_any_target() {
    for relative in [false, true] {
        let mut walk = work(1, &[(2, 1.0, false)]);
        walk.probability = 1.0;
        walk.action = NpcAiAction::Move(NpcAiMove {
            x: 3_000.0,
            y: 0.0,
            z: 0.0,
            relative,
            ignores_new_target: false,
        });
        let mut fight = Fight::new(vec![walk, work(2, &[])], Vec::new());
        fight.npc().add_aggro(1, 100.0);
        assert_eq!(fight.ended(), None);
        assert!(fight.npc().combat_ai.moving.is_some());
        fight.npc().add_aggro(2, 1_000.0);
        let online = fight.players.lock();
        let npc = fight.registry.npcs.values_mut().next().unwrap();
        npc.heed_new_target(&online, Instant::now());
        assert_eq!(npc.combat_ai.moving.is_some(), !relative);
    }
}

#[test]
fn a_monster_at_a_loss_comes_nearer() {
    // Both reach the player at 100 units; the first has nothing to do there.
    let mut far = work(1, &[]);
    (far.probability, far.conditions) = (1.0, never());
    let mut near = work(2, &[]);
    (near.probability, near.distance_rate) = (1.0, 0.1);
    let mut fight = Fight::new(vec![far, near], Vec::new());
    fight.npc().template.behavior.attack_range = 500.0;
    let now = Instant::now();
    let later = now + Duration::from_millis(1_100);
    assert_eq!(fight.npc().approach(false, 100.0, now), 500.0);
    assert_eq!(fight.npc().approach(false, 100.0, later), 50.0);
    // It stays near until it finds something.
    assert_eq!(fight.npc().approach(false, 80.0, later), 50.0);
    assert_eq!(fight.npc().approach(true, 50.0, later), 500.0);
}

#[test]
fn a_new_target_gets_the_work_for_its_distance() {
    // Work 9 lasts a minute, 2 is for a target in reach and 3 for one that is not.
    let begin = |kept: bool| {
        let mut long = work(LONG, &[]);
        long.probability = 1.0;
        long.ignores_new_target = kept;
        let mut near = work(2, &[]);
        near.cooldown_ms = 60_000;
        near.conditions = never();
        let mut fight = Fight::new(vec![long, near, work(3, &[])], Vec::new());
        let ai = fight
            .npc()
            .template
            .behavior
            .combat_ai
            .as_mut()
            .map(Arc::make_mut)
            .unwrap();
        ai.new_target = Some(tera_datacenter::NpcAiNewTarget {
            near: Some(2),
            far: Some(3),
        });
        fight.npc().add_aggro(1, 100.0);
        assert_eq!(fight.begun(1), [LONG]);
        fight
    };
    let mut fight = begin(false);
    fight.npc().add_aggro(2, 1_000.0);
    assert_eq!(
        fight.begun(2),
        [2, LONG],
        "neither condition nor cooldown count"
    );
    fight.players.lock().players.get_mut(&1).unwrap().x = 600.0;
    fight.npc().add_aggro(1, 10_000.0);
    assert_eq!(fight.begun(1), [3]);
    // One that may go on does, and nothing comes afterwards.
    let mut fight = begin(true);
    fight.npc().add_aggro(2, 1_000.0);
    assert_eq!((fight.npc().aggro_target, fight.ended()), (Some(2), None));
    assert!(!fight.npc().combat_ai.has_queued());
}

fn cut(
    work: u32,
    during: Option<[u64; 2]>,
    conditions: Vec<NpcAiCondition>,
) -> tera_datacenter::NpcAiCut {
    tera_datacenter::NpcAiCut {
        work,
        during,
        cooldown_ms: 60_000,
        conditions,
    }
}

#[test]
fn a_work_with_a_time_cuts_everything_once() {
    let mut long = work(LONG, &[(3, 1.0, false)]);
    long.probability = 1.0;
    long.ignores_new_target = true;
    let mut fight = Fight::new(vec![long, work(2, &[]), work(3, &[])], Vec::new());
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    ai.cuts = vec![cut(2, Some([300_000, 300_100]), Vec::new())];
    fight.npc().add_aggro(1, 100.0);
    assert_eq!(fight.begun(1), [LONG]);
    assert_eq!(fight.ended(), None);
    // The time may pass between two looks.
    let long_ago = Instant::now().checked_sub(Duration::from_secs(301));
    fight.npc().combat_ai.started = long_ago;
    assert_eq!(fight.ended(), Some(15));
    // Then the work, not the rest of the chain.
    assert_eq!(fight.begun(2), [2, LONG]);
    assert_eq!(fight.ended(), None);
}

#[test]
fn a_work_can_take_the_place_of_the_linked_one() {
    let after = |work, expected| NpcAiCondition::PrevAttack {
        last_only: true,
        work,
        expected,
    };
    let works = || vec![work(1, &[(2, 1.0, false)]), work(2, &[]), work(3, &[])];
    for (expected, chain) in [(true, [3, 0, 0]), (false, [2, 3, 0])] {
        let mut fight = Fight::new(works(), Vec::new());
        let ai = fight
            .npc()
            .template
            .behavior
            .combat_ai
            .as_mut()
            .map(Arc::make_mut)
            .unwrap();
        ai.cuts = vec![cut(3, None, vec![after(1, expected), after(3, false)])];
        assert_eq!(fight.chain(1, 1, 3), chain);
    }
}

/// Work 1 is for a calm wolf, 2 for an enraged one and 3 for both, but only once.
fn moody(first: NpcAiAttack) -> Fight {
    let mut once = work(3, &[]);
    once.cooldown_ms = 60_000;
    let mut fight = Fight::new(vec![first, work(2, &[]), once], Vec::new());
    let weights = |works: &[u32]| -> Vec<_> {
        let works = works.iter();
        works
            .map(|&work| tera_datacenter::NpcAiWeight {
                work,
                probability: 1.0,
                distance_rate: 1.0,
            })
            .collect()
    };
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    ai.phases = vec![tera_datacenter::NpcAiPhase {
        last: None,
        list: 1,
        default: true,
        min_health: 0.0,
        max_health: 1.0,
        works: weights(&[3, 1]),
        triggers: Vec::new(),
        rage: Some(Box::new(tera_datacenter::NpcAiRage {
            works: Some(weights(&[3, 2])),
            triggers: None,
            last: None,
        })),
    }];
    fight.npc().template.anger_gauge = 1_000;
    fight
}

#[test]
fn an_enraged_monster_has_a_pattern_of_its_own_and_the_same_cooldowns() {
    let mut fight = moody(work(1, &[]));
    fight.npc().add_aggro(1, 100.0);
    assert_eq!(fight.begun(3), [3, 1, 1]);
    assert!(fight.npc().start_anger(Instant::now()));
    assert_eq!(fight.begun(3), [2, 2, 2], "3 still rests");
    fight.npc().end_anger();
    assert_eq!(fight.begun(2), [1, 1]);
}

#[test]
fn rage_cuts_neither_the_attack_nor_its_chain() {
    let mut fight = moody(work(1, &[]));
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    let mut long = work(LONG, &[(1, 1.0, false)]);
    long.probability = 1.0;
    ai.attacks.push(long);
    ai.phases[0].works[0].work = LONG;
    fight.npc().add_aggro(1, 100.0);
    assert_eq!(fight.begun(1), [LONG]);
    assert!(fight.npc().start_anger(Instant::now()));
    assert_eq!(fight.ended(), None);
    // The attack is over: first the linked work, then the pattern of the rage.
    fight.npc().active_attack = None;
    fight.npc().combat_ai.finish_work();
    assert_eq!(fight.begun(3), [1, 3, 2]);
}

/// Gives the wolf a skill that begins its rage: work 4 as the Direpaw Mandrill has it.
fn with_entry_skill(fight: &mut Fight) {
    let npc = fight.npc();
    (
        npc.template.key.hunting_zone_id,
        npc.template.key.template_id,
    ) = (30, 510);
    npc.template.anger_gauge = 1_000;
    let mut entry = npc.attack_skills[0].clone();
    entry.skill_id = tera_assets::npc_anger(30, 510).change_skill;
    npc.attack_skills = npc.attack_skills.iter().cloned().chain([entry]).collect();
}

#[test]
fn a_taunt_renews_a_rage_without_beginning_it_anew() {
    let mut fight = moody(work(1, &[]));
    with_entry_skill(&mut fight);
    let taunt = tera_assets::SkillAggro {
        taunt_level: 100,
        ..Default::default()
    };
    let now = Instant::now();
    let npc = fight.npc();
    npc.add_aggro(1, 100.0);
    npc.apply_skill_aggro(1, taunt, now);
    let first = npc.enraged_until.unwrap();
    assert!(npc.combat_ai.anger_skill.take().is_some());
    npc.apply_skill_aggro(1, taunt, now + Duration::from_secs(6));
    assert_eq!(npc.enraged_until, Some(first + Duration::from_secs(6)));
    assert_eq!(npc.combat_ai.anger_skill, None);
}

#[test]
fn the_skill_that_begins_a_rage_leaves_the_chain_it_came_into() {
    let mut fight = moody(work(1, &[]));
    with_entry_skill(&mut fight);
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    let mut long = work(LONG, &[(1, 1.0, false)]);
    long.probability = 1.0;
    ai.attacks.push(long);
    ai.phases[0].works[0].work = LONG;
    fight.npc().add_aggro(1, 100.0);
    assert_eq!(fight.begun(1), [LONG]);
    assert!(fight.npc().start_anger(Instant::now()));
    fight.npc().active_attack = None;
    fight.npc().combat_ai.finish_work();
    let entry = tera_assets::npc_anger(30, 510).change_skill;
    assert_eq!(fight.begun(4), [entry - 1100, 1, 3, 2]);
}

#[test]
fn the_last_work_plays_when_no_other_can() {
    // Both rest after their first use; the last one plays all the same.
    let rested = |id| {
        let mut work = work(id, &[]);
        (work.probability, work.cooldown_ms) = (1.0, 60_000);
        work
    };
    let mut fight = Fight::new(vec![rested(1), rested(2)], Vec::new());
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    ai.last = Some(2);
    fight.npc().add_aggro(1, 100.0);
    assert_eq!(fight.begun(4), [1, 2, 2, 2]);
    // Out of its reach it does not strike the air.
    fight.npc().active_attack = None;
    let far = fight.npc().choose_work(5_000.0, Instant::now());
    assert!(matches!(far, Chosen::Wait));
}

#[test]
fn an_enraged_monster_has_a_last_work_of_its_own() {
    let mut fight = moody(work(1, &[]));
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    let never = NpcAiCondition::HealthBelow(0.0);
    for work in &mut ai.attacks {
        work.conditions = vec![never.clone()];
    }
    ai.phases[0].last = Some(1);
    ai.phases[0].rage.as_mut().unwrap().last = Some(2);
    fight.npc().add_aggro(1, 100.0);
    assert_eq!(fight.begun(2), [1, 1]);
    assert!(fight.npc().start_anger(Instant::now()));
    assert_eq!(fight.begun(2), [2, 2]);
}

#[test]
fn a_gesture_as_the_last_work_heeds_its_cooldown() {
    let mut gesture = work(1, &[]);
    gesture.action = NpcAiAction::Social(3);
    gesture.cooldown_ms = 60_000;
    let mut fight = Fight::new(vec![gesture], Vec::new());
    let ai = fight
        .npc()
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    ai.last = Some(1);
    let now = Instant::now();
    let first = fight.npc().choose_work(100.0, now);
    assert!(matches!(first, Chosen::Act(NpcAiAction::Social(3))));
    fight.npc().combat_ai.cut_chain();
    assert!(matches!(fight.npc().choose_work(100.0, now), Chosen::Wait));
}

#[test]
fn a_monster_walks_into_the_reach_of_the_skill_it_has_chosen() {
    let mut near = work(1, &[]);
    (near.probability, near.distance_rate, near.walks_into_reach) = (1.0, 0.1, true);
    let near_work = near.clone();
    let mut fight = Fight::new(vec![near], Vec::new());
    fight.npc().add_aggro(1, 100.0);
    let now = Instant::now();
    assert!(matches!(
        fight.npc().choose_work(400.0, now),
        Chosen::Approach
    ));
    let state = &mut fight.npc().combat_ai;
    assert_eq!(state.approach.unwrap().reach, 50.0);
    assert_eq!(state.arrive(51.0, now), None);
    assert_eq!(state.arrive(50.0, now), Some(1101));
    assert!(state.approach.is_none());
    // No time ends the walk.
    assert!(matches!(
        fight.npc().choose_work(400.0, now),
        Chosen::Approach
    ));
    let state = &mut fight.npc().combat_ai;
    assert_eq!(state.arrive(400.0, now + Duration::from_secs(60)), None);
    assert!(state.approach.is_some());
    // Whoever never leaves its place uses only what reaches from there.
    fight.npc().combat_ai = CombatAiState::default();
    fight.npc().template.run_speed = 0;
    let far = fight.npc().choose_work(400.0, now);
    assert!(matches!(far, Chosen::Wait));
    let near = fight.npc().choose_work(50.0, now);
    assert!(matches!(near, Chosen::Act(NpcAiAction::Skill(1101))));
    // One that something else led to plays at once, as it can never walk there.
    fight.npc().combat_ai.start_at_once(1);
    let led = fight.npc().choose_work(400.0, now);
    assert!(matches!(led, Chosen::Act(NpcAiAction::Skill(1101))));
    let mut fight = Fight::new(vec![near_work], Vec::new());
    fight.npc().add_aggro(1, 100.0);
    // And it does walk: the player stands at 100 units.
    fight.npc().combat_ai = CombatAiState::default();
    assert_eq!(fight.begun(1), [1]);
    let at = fight.npc().xyz;
    assert!(at[0] > 40.0, "{at:?}");
}

#[test]
fn the_reach_a_monster_walks_into_is_measured_on_the_ground() {
    let mut near = work(1, &[]);
    (near.probability, near.distance_rate, near.walks_into_reach) = (1.0, 0.1, true);
    let mut fight = Fight::new(vec![near], Vec::new());
    fight.npc().add_aggro(1, 100.0);
    // On a ledge 45 units away and 150 above it; the skill reaches 50.
    let from = fight.npc().xyz;
    for player in fight.players.lock().players.values_mut() {
        (player.x, player.y, player.z) = (from[0] + 45.0, from[1], 150.0);
    }
    assert_eq!(fight.begun(1), [1]);
    assert_eq!(fight.npc().xyz, from);
}

#[test]
fn a_work_that_asks_for_the_distance_itself_may_go_beyond_its_reach() {
    let mut leap = work(1, &[]);
    leap.probability = 1.0;
    let begins = |conditions: Vec<NpcAiCondition>| {
        let leap = NpcAiAttack {
            conditions,
            ..leap.clone()
        };
        let mut fight = Fight::new(vec![leap], Vec::new());
        fight.npc().add_aggro(1, 100.0);
        // Its skill reaches 500 units.
        let from = fight.npc().xyz;
        let to = [from[0] + 800.0, from[1], from[2]];
        let target = TargetView::new(from, to, 800.0, None);
        let world = AiWorld::default();
        let chosen = fight
            .npc()
            .choose_work_for(target, &[], world, Instant::now());
        matches!(chosen, Chosen::Act(NpcAiAction::Skill(1101)))
    };
    let farther = |value| NpcAiCondition::TargetDistance {
        compare: tera_datacenter::Compare::Greater,
        value,
    };
    assert!(!begins(Vec::new()));
    assert!(begins(vec![farther(600.0)]));
    assert!(!begins(vec![farther(900.0)]));
    let or = |ways| vec![NpcAiCondition::Any(ways)];
    assert!(begins(or(vec![vec![farther(600.0)], vec![farther(700.0)]])));
    let mood = NpcAiCondition::InAnger(false);
    assert!(!begins(or(vec![vec![farther(600.0)], vec![mood]])));
}

#[test]
fn a_monster_steps_back_for_a_skill_that_keeps_its_distance() {
    let mut far = work(1, &[]);
    (far.probability, far.distance_rate) = (1.0, 0.8);
    (far.walks_into_reach, far.keeps_distance) = (true, true);
    let distance = |leash: f32| {
        let mut fight = Fight::new(vec![far.clone()], Vec::new());
        fight.npc().template.behavior.leash_range = leash;
        fight.npc().add_aggro(1, 100.0);
        assert_eq!(fight.begun(1), [1]);
        let at = fight.npc().xyz;
        (at[0] - 100.0).hypot(at[1] - 10.0)
    };
    // The skill reaches 500 units, the work asks for 0.8 of that, and the player stands at 100.
    assert!((389.0..=401.0).contains(&distance(10_000.0)));
    // It strikes from where it stands if it would leave its fight.
    assert!(distance(300.0) < 110.0);
}

#[test]
fn a_step_does_not_lead_a_monster_out_of_its_fight() {
    let mut back = work(1, &[]);
    back.probability = 1.0;
    back.action = NpcAiAction::Move(tera_datacenter::NpcAiMove {
        x: -300.0,
        y: 0.0,
        z: 0.0,
        relative: true,
        ignores_new_target: false,
    });
    let steps = |leash: f32| {
        let mut fight = Fight::new(vec![back.clone()], Vec::new());
        fight.npc().template.behavior.leash_range = leash;
        fight.npc().xyz[0] = -100.0;
        fight.npc().heading = 0;
        let chosen = fight.npc().choose_work(100.0, Instant::now());
        matches!(chosen, Chosen::Act(NpcAiAction::Move(_)))
    };
    // It would end 460 units from its place. A fifth of the way it may stray is left for attacks.
    assert!(steps(600.0));
    assert!(!steps(500.0));
    // The same for a step that is linked to an attack: the chain ends there.
    let after_an_attack = |leash: f32| {
        let mut back = back.clone();
        (back.id, back.probability) = (2, 0.0);
        let mut fight = Fight::new(vec![work(1, &[(2, 1.0, false)]), back], Vec::new());
        let npc = fight.npc();
        npc.template.behavior.leash_range = leash;
        (npc.xyz[0], npc.heading) = (-100.0, 0);
        npc.combat_ai.start_at_once(1);
        let now = Instant::now();
        assert!(matches!(
            npc.choose_work(100.0, now),
            Chosen::Act(NpcAiAction::Skill(1101))
        ));
        npc.combat_ai.finish_work();
        let next = npc.choose_work(100.0, now);
        matches!(next, Chosen::Act(NpcAiAction::Move(_)))
    };
    assert!(after_an_attack(600.0));
    assert!(!after_an_attack(500.0));
    // Many steps back are skills that only move their caster.
    let as_a_skill = |leash: f32, way: i16| {
        let mut leap = work(1, &[]);
        leap.probability = 1.0;
        let mut fight = Fight::new(vec![leap], Vec::new());
        let npc = fight.npc();
        npc.template.behavior.leash_range = leash;
        (npc.xyz[0], npc.heading) = (-100.0, 0);
        let mut skills = npc.attack_skills.to_vec();
        skills[0].stage_anim_seqs = vec![
            vec![tera_datacenter::SkillAnimSeq {
                duration_ms: 100,
                xy_rate: 1.0,
                z_rate: 1.0,
                distance: 300.0,
                move_dir: way,
                pace: Default::default(),
            }]
            .into(),
        ]
        .into();
        npc.attack_skills = skills.into();
        let chosen = npc.choose_work(100.0, Instant::now());
        matches!(chosen, Chosen::Act(NpcAiAction::Skill(1101)))
    };
    assert!(as_a_skill(600.0, i16::MAX));
    assert!(!as_a_skill(500.0, i16::MAX));
    // Forward it goes to its target.
    assert!(as_a_skill(500.0, 0));
}

#[test]
fn walks_that_depend_on_the_target_end_where_they_should() {
    let walk = |kind, x, y, distance| {
        NpcAiAction::Walk(NpcAiWalk {
            kind,
            x,
            y,
            distance,
            spread: 0.0,
            ignores_new_target: true,
        })
    };
    let begin = |action| {
        let mut first = work(1, &[(2, 1.0, false)]);
        (first.probability, first.action) = (1.0, action);
        let mut fight = Fight::new(vec![first, work(2, &[])], Vec::new());
        fight.players.lock().players.get_mut(&1).unwrap().heading = 16_384;
        fight.npc().add_aggro(1, 100.0);
        assert_eq!(fight.ended(), None);
        fight
    };
    // The wolf stands at the origin and the player at 100, 10, facing along y.
    let mut fight = begin(walk(WalkKind::Beside, 50.0, 0.0, 0.0));
    let place = fight.npc().combat_ai.moving.unwrap();
    assert!((place[0] - 100.0).abs() < 1.0 && (place[1] - 60.0).abs() < 1.0);
    let mut fight = begin(walk(WalkKind::Apart, 0.0, 0.0, 201.0));
    let place = fight.npc().combat_ai.moving.unwrap();
    let away = (place[0] - 100.0).hypot(place[1] - 10.0);
    assert!((away - 201.0).abs() < 1.0 && place[0] < -50.0, "{place:?}");
    // No new target stops these, and the linked work follows.
    fight.npc().add_aggro(2, 1_000.0);
    assert_eq!(fight.ended(), None);
    assert!(fight.npc().combat_ai.moving.is_some());
    let mut fight = begin(walk(WalkKind::UpTo, 0.0, 0.0, 60.0));
    assert!(fight.npc().combat_ai.following.is_some());
    assert_eq!(fight.begun(1), [2]);
    assert!(fight.npc().xyz[0] > 40.0);
}

/// A wolf that answers with work 2 to a walk of 12 s, 15 s without a hit and a target that did
/// nothing for 20 s.
fn impatient(answer: NpcAiAttack) -> Fight {
    let mut plain = work(1, &[]);
    plain.probability = 1.0;
    let mut fight = Fight::new(vec![plain, answer], Vec::new());
    let npc = fight.npc();
    npc.template.anger_gauge = 1_000;
    let ai = npc
        .template
        .behavior
        .combat_ai
        .as_mut()
        .map(Arc::make_mut)
        .unwrap();
    ai.counter_flee = Some(tera_datacenter::NpcAiCounterFlee {
        work: 2,
        to_anger: true,
        speed_rate: 1.8,
        longest_walk_ms: 12_000,
        without_hit_ms: 15_000,
        target_idle_ms: 20_000,
    });
    npc.add_aggro(1, 100.0);
    fight
}

/// A strike that the wolf walks for.
fn pounce() -> NpcAiAttack {
    let mut pounce = work(2, &[]);
    (pounce.walks_into_reach, pounce.distance_rate) = (true, 0.1);
    pounce
}

#[test]
fn a_monster_loses_its_patience_with_who_only_runs() {
    let mut fight = impatient(pounce());
    let begin = Instant::now();
    let at = |s: f32| begin + Duration::from_secs_f32(s);
    fight.npc().combat_ai.started = Some(begin);
    // The player keeps 600 units ahead, out of the reach of 500, and uses skills all the time.
    let mut answered = None;
    for tick in 1..400 {
        let now = at(tick as f32 * 0.05);
        let x = fight.npc().xyz[0] + 600.0;
        if let Some(player) = fight.players.lock().players.get_mut(&1) {
            player.x = x;
            player.recent_skills = [crate::online::SkillUse {
                categories: Vec::new(),
                started: now,
                ends: now,
            }]
            .into();
        }
        fight
            .registry
            .tick_at(&fight.players, &Default::default(), None, now);
        if fight.npc().is_enraged(now) {
            answered = Some(tick as f32 * 0.05);
            break;
        }
    }
    let answered = answered.expect("it never lost its patience");
    assert!((12.0..12.5).contains(&answered), "{answered}");
    let npc = fight.npc();
    // It rages without the skill that otherwise begins a rage, and runs after the player.
    assert!(npc.combat_ai.anger_skill.is_none());
    assert_eq!(npc.combat_ai.approach.unwrap().reach, 50.0);
    let enraged = npc.own_run_speed(at(answered));
    assert_eq!(npc.run_speed(), (f32::from(enraged) * 1.8).round() as i16);
    // Once it is there, it strikes, and has its own pace again.
    let to = npc.xyz;
    fight.players.lock().players.get_mut(&1).unwrap().x = to[0] + 40.0;
    fight.players.lock().players.get_mut(&1).unwrap().y = to[1];
    assert_eq!(fight.begun(1), [2]);
    assert_eq!(fight.npc().haste(), 1.0);
}

#[test]
fn a_monster_is_patient_with_who_fights_and_answers_until_it_hits() {
    let mut fight = impatient(pounce());
    let begin = Instant::now();
    let at = |s: u64| begin + Duration::from_secs(s);
    let npc = fight.npc();
    npc.combat_ai.started = Some(begin);
    // Somebody who stands there and fights for a minute is hit now and then.
    for s in 1..60 {
        if s % 10 == 0 {
            npc.combat_ai.note_hit(true, at(s));
        }
        assert!(npc.answer_to_a_runner(1, Some(at(s)), at(s)).is_none());
    }
    // A strike that misses does not count.
    npc.combat_ai.note_hit(false, at(60));
    assert!(npc.answer_to_a_runner(1, Some(at(65)), at(65)).is_none());
    assert!(npc.answer_to_a_runner(1, Some(at(66)), at(66)).is_some());
    // While the answer is under way nothing else begins, and without a hit it comes again.
    npc.combat_ai.start_at_once(2);
    assert!(npc.answer_to_a_runner(1, Some(at(67)), at(67)).is_none());
    npc.combat_ai.queued = None;
    assert!(npc.answer_to_a_runner(1, Some(at(68)), at(68)).is_some());
    npc.combat_ai.note_hit(true, at(69));
    assert!(npc.answer_to_a_runner(1, Some(at(70)), at(70)).is_none());
}

#[test]
fn a_new_target_begins_no_patience_anew_and_brings_no_deeds_along() {
    let mut fight = impatient(pounce());
    let begin = Instant::now();
    let at = |s: u64| begin + Duration::from_secs(s);
    let npc = fight.npc();
    npc.combat_ai.started = Some(begin);
    // A healer who does nothing to be seen, although the wolf hits.
    let mut ask = |target, acted: Option<u64>, now| {
        npc.combat_ai.note_hit(true, at(now));
        npc.answer_to_a_runner(target, acted.map(at), at(now))
            .is_some()
    };
    assert!(!ask(1, None, 1));
    assert!(!ask(1, Some(10), 10));
    // The other one used a skill at 14 s, before the wolf turned.
    assert!(!ask(2, Some(14), 15));
    assert!(!ask(2, Some(14), 30));
    assert!(ask(2, Some(14), 31));
    // A walk that a new target cuts begins anew.
    let mut fight = impatient(pounce());
    let now = Instant::now();
    fight.npc().combat_ai.patience.walking_since = Some(now);
    fight.npc().add_aggro(2, 1_000.0);
    assert_eq!(fight.ended(), None);
    let since = fight.npc().combat_ai.patience.walking_since;
    assert!(since.is_none_or(|since| since > now));
}

#[test]
fn a_stun_ends_a_walk_after_the_target() {
    let mut fight = impatient(pounce());
    let now = Instant::now();
    let players = fight.players.clone();
    let npc = fight.npc();
    npc.combat_ai.following = Some(60.0);
    npc.combat_ai.patience.walking_since = Some(now);
    npc.drop_everything(&players.lock(), now);
    assert!(npc.combat_ai.following.is_none());
    assert!(npc.combat_ai.patience.walking_since.is_none());
}

#[test]
fn an_answer_that_hits_nobody_does_not_hold_a_monster_forever() {
    let mut gesture = work(2, &[]);
    gesture.action = NpcAiAction::Social(6);
    let mut fight = impatient(gesture);
    let begin = Instant::now();
    let at = |s: u64| begin + Duration::from_secs(s);
    let npc = fight.npc();
    npc.combat_ai.started = Some(begin);
    let mut answers = Vec::new();
    for s in 1..50 {
        if npc.answer_to_a_runner(1, None, at(s)).is_some() {
            answers.push(s);
        }
    }
    assert_eq!(answers, [16, 32, 48]);
    // Neither does one of a monster that cannot walk to its target.
    let mut fight = impatient(pounce());
    let npc = fight.npc();
    npc.template.run_speed = 0;
    npc.combat_ai.started = Some(begin);
    assert!(npc.answer_to_a_runner(1, None, at(16)).is_some());
    assert!(npc.answer_to_a_runner(1, None, at(17)).is_none());
}

#[test]
fn a_monster_says_what_its_work_says() {
    let speech = |at_once| {
        let messages = vec![206, 2, 11];
        Some(Box::new(tera_datacenter::NpcAiSpeech {
            messages,
            probability: 1.0,
            interval_ms: 1_000,
            at_once,
        }))
    };
    let said = |at_once: bool, probability: f32| {
        let mut near = work(1, &[]);
        near.probability = 1.0;
        (near.distance_rate, near.walks_into_reach) = (0.1, true);
        near.says = speech(at_once);
        near.says.as_mut().unwrap().probability = probability;
        let mut fight = Fight::new(vec![near], Vec::new());
        let npc = fight.npc();
        let begin = Instant::now();
        let later = |ms| begin + Duration::from_millis(ms);
        let mut said = Vec::new();
        // It chooses the skill, walks for two seconds, and begins.
        assert!(matches!(npc.choose_work(400.0, begin), Chosen::Approach));
        said.extend(npc.combat_ai.due_message(begin));
        assert_eq!(npc.combat_ai.due_message(begin), None);
        assert!(npc.combat_ai.arrive(400.0, later(1_000)).is_none());
        assert!(npc.combat_ai.arrive(40.0, later(2_000)).is_some());
        said.extend(std::iter::from_fn(|| {
            npc.combat_ai.due_message(later(3_100))
        }));
        said
    };
    // Already when it chooses, or when the skill begins; the others follow a second apart.
    assert_eq!(said(true, 1.0), [206, 2, 11]);
    assert_eq!(said(false, 1.0), [206, 2]);
    assert!(said(true, 0.0).is_empty());
    // The players around see it.
    let mut shout = work(1, &[]);
    (shout.probability, shout.says) = (1.0, speech(false));
    let mut fight = Fight::new(vec![shout], Vec::new());
    fight.npc().add_aggro(1, 100.0);
    let mut heard = Vec::new();
    for _ in 0..5 {
        fight
            .registry
            .tick(&fight.players, &Default::default(), None);
        while let Ok(frame) = fight.inbox.try_recv() {
            if u16::from_le_bytes([frame[2], frame[3]]) == S_QUEST_BALLOON::OPCODE {
                heard.push(S_QUEST_BALLOON::decode(&frame).unwrap());
            }
        }
    }
    assert_eq!(heard[0].Message, "@monsterBehavior:206");
    assert_eq!(heard[0].Source, fight.npc().game_id);
}

#[test]
fn an_object_acts_from_its_place_unless_its_works_walk() {
    // The player stands 400 units away; the skill reaches 50.
    let after = |object: bool, walks: bool| {
        let mut burst = work(1, &[]);
        (burst.probability, burst.distance_rate) = (1.0, 0.1);
        burst.walks_into_reach = walks;
        let mut fight = Fight::new(vec![burst], Vec::new());
        fight.npc().template.obstacle = object;
        fight.npc().add_aggro(1, 100.0);
        let from = fight.npc().xyz;
        fight.players.lock().players.get_mut(&1).unwrap().x = from[0] + 400.0;
        assert_eq!(fight.begun(1), [1]);
        (fight.npc().xyz[0] - from[0], fight.npc().is_rooted())
    };
    // A curse or a crystal works from where it stands, however far away its target is.
    assert_eq!(after(true, false), (0.0, true));
    // A wave of fire goes after its target, and so does a monster.
    for (object, walks) in [(true, true), (false, true), (false, false)] {
        let (way, rooted) = after(object, walks);
        assert!(way > 300.0 && !rooted, "{object} {walks}: {way}");
    }
}
