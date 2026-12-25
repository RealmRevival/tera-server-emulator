// SPDX-License-Identifier: AGPL-3.0-only
use super::presentation::Viewer;
use super::*;
use crate::online::Player;
use tokio::sync::mpsc;

/// A character whose level and class rule nothing out.
pub(super) fn anyone() -> tera_datacenter::Applicant {
    tera_datacenter::Applicant {
        level: 1,
        class: 0,
        race: 0,
        item_level: 0.0,
    }
}

#[test]
fn objective_markers_appear_once_their_appear_task_is_complete() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(
        root.join("npcs.tsv"),
        "header
9	205	730250	1	100	1	0	Marker
9	206	31	1	100	1	0	Guide
",
    )
    .unwrap();
    std::fs::write(
        root.join("spawns.tsv"),
        "header
5	9	205	0	0	0
5	9	206	10	0	0
",
    )
    .unwrap();
    let overlay = root.join("content.json");
    std::fs::write(
        &overlay,
        r#"{"npcPhases":[
                {"npc":{"huntingZoneId":9,"templateId":205},"shapeId":730250,
                 "appear":{"questId":700,"taskId":1},"hide":{"questId":700,"taskId":2},
                 "hideAfterTask":true,"appearAfterTask":true},
                {"npc":{"huntingZoneId":9,"templateId":206},"shapeId":31,
                 "appear":{"questId":700,"taskId":1},"hide":{"questId":700,"taskId":2}}
            ]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(root).unwrap();
    catalog.load_world_content(&overlay).unwrap();
    let visible_at = |step| {
        let quest = tera_database::SavedQuest {
            id: 700,
            step,
            progress: 0,
            target_count: 1,
            completed: false,
            terminal_task: None,
        };
        let mut registry = NpcRegistry::default();
        let mut visible = HashSet::new();
        let result = registry.spawn_near(
            WorldSpace::Shared(5),
            &catalog,
            [0.0; 3],
            &mut visible,
            &HashMap::from([(700, &quest)]),
            anyone(),
        );
        let mut templates: Vec<_> = result
            .spawned
            .iter()
            .map(|spawn| spawn.npc.template_id)
            .collect();
        templates.sort_unstable();
        templates
    };
    // The marker floats over task 2's target only; the plain phase keeps task 1.
    assert_eq!(visible_at(1), [206]);
    assert_eq!(visible_at(2), [205]);
    assert_eq!(visible_at(3), Vec::<u32>::new());
}

#[test]
fn event_arrow_expires_for_one_viewer_while_the_scene_actor_stays() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("npcs.tsv"),
        "header\n9\t1\t730250\t1\t1\t1\t1\tArrow\n9\t2\t400020\t1\t1\t1\t1\tActor\n",
    )
    .unwrap();
    std::fs::write(
        root.join("spawns.tsv"),
        "header\n5\t9\t1\t0\t0\t0\n5\t9\t2\t0\t0\t0\n",
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(root).unwrap();
    let space = WorldSpace::Shared(5);
    let mut registry = NpcRegistry::default();
    registry.ensure_space(space, &catalog);
    for npc in registry.npcs.values_mut() {
        npc.event_territory = Some(1);
        npc.template.appear_quest_id = 700;
        npc.template.appear_quest_task_id = 2;
        npc.template.hide_quest_id = 700;
        npc.template.hide_quest_task_id = 2;
        npc.template.hide_at_task_start = false;
    }
    let quest = tera_database::SavedQuest {
        id: 700,
        step: 2,
        progress: 0,
        target_count: 1,
        completed: false,
        terminal_task: None,
    };
    let mut visible = HashSet::new();
    let current = HashMap::from([(quest.id, &quest)]);
    let scene = registry.spawn_near(space, &catalog, [0.0; 3], &mut visible, &current, anyone());
    assert_eq!(visible.len(), 2);
    let arrow = scene
        .spawned
        .iter()
        .find(|npc| npc.npc.template_id == 1)
        .unwrap()
        .game_id;
    assert!(
        registry
            .despawn_hidden_markers(space, &mut visible, &current)
            .is_empty()
    );
    let mut other = visible.clone();
    let done = tera_database::SavedQuest { step: 3, ..quest };
    let advanced = HashMap::from([(done.id, &done)]);
    let removed = registry.despawn_hidden_markers(space, &mut visible, &advanced);
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].game_id, arrow);
    assert!(
        registry
            .spawn_near(space, &catalog, [0.0; 3], &mut visible, &advanced, anyone())
            .spawned
            .is_empty()
    );
    assert!(
        registry
            .despawn_hidden_markers(space, &mut other, &current)
            .is_empty()
    );
    assert!(other.contains(&arrow));
}

#[test]
#[ignore = "requires a local GF catalog"]
fn stepstone_departure_markers_clear_before_travel() {
    let path = std::env::var_os("TERA_TEST_CATALOG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
        });
    let mut catalog = RuntimeCatalog::from_cache(&path).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let catalog = Arc::new(catalog);
    for (work_id, marker, next) in [(81813, 197, 10), (81812, 207, 3), (81818, 241, 0)] {
        let work = catalog.work_object(work_id).unwrap();
        assert!(work.stays_after_work() && work.departure_script_id > 0);
        let pos = work.locations[0];
        let space = WorldSpace::Shared(pos.zone_id);
        let mut registry = NpcRegistry::default();
        let mut visible = HashSet::new();
        let mut quest = tera_database::SavedQuest {
            id: work.quest_id,
            step: work.first_task,
            progress: 0,
            target_count: 1,
            completed: false,
            terminal_task: None,
        };
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(space, &catalog);
        // A quest event supplies the sapling arrow in Shadetree.
        registry.quest_progress(space, 1, &[(quest.id, quest.step)]);
        registry.run_events(&mut Players::default().lock(), Instant::now());
        let scene = registry.spawn_near(
            space,
            &catalog,
            [pos.x, pos.y, pos.z],
            &mut visible,
            &HashMap::from([(quest.id, &quest)]),
            anyone(),
        );
        let arrow = scene
            .spawned
            .iter()
            .find(|npc| npc.npc.template_id == marker)
            .unwrap_or_else(|| panic!("missing marker {marker} for {work_id}"));
        quest.step = next;
        quest.completed = next == 0;
        let removed = registry.despawn_hidden_markers(
            space,
            &mut visible,
            &HashMap::from([(quest.id, &quest)]),
        );
        assert!(
            removed.iter().any(|npc| npc.game_id == arrow.game_id),
            "work {work_id} left its arrow visible"
        );
    }
}

#[test]
fn encounter_spawns_wait_for_the_stage_and_delay_and_are_isolated() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(
            root.join("quests.json"),
            r#"[{"QuestId":700,"IsMission":true,"Tasks":[{"Id":1,"Kind":1},{"Id":2,"Kind":2},{"Id":3,"Kind":1}]}]"#,
        )
        .unwrap();
    std::fs::write(
        root.join("npcs.tsv"),
        "header\n9\t501\t0\t1\t100\t1\t0\tBoss\n",
    )
    .unwrap();
    std::fs::write(root.join("spawns.tsv"), "header\n5\t9\t501\t0\t0\t0\n").unwrap();
    let overlay = root.join("content.json");
    std::fs::write(
        &overlay,
        r#"{"instanceQuests":[{"questId":700,"stages":[{"taskId":2,"encounterSpawns":[
                {"npc":{"huntingZoneId":9,"templateId":501},
                 "position":{"zoneId":5,"x":1,"y":0,"z":0},"delayMs":30000,"boss":true}
            ]}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(root).unwrap();
    catalog.load_world_content(&overlay).unwrap();
    assert_eq!(catalog.encounter_zones().collect::<Vec<_>>(), [5]);
    let mut registry = NpcRegistry::default();
    let owner = WorldSpace::Copy(5, CopyId::private(1));
    let other = WorldSpace::Copy(5, CopyId::private(2));
    let mut visible = HashSet::new();
    let quest = |step| tera_database::SavedQuest {
        id: 700,
        step,
        progress: 0,
        target_count: 1,
        completed: false,
        terminal_task: None,
    };
    let result = registry.spawn_near(
        owner,
        &catalog,
        [0.0; 3],
        &mut visible,
        &HashMap::from([(700, &quest(1))]),
        anyone(),
    );
    assert!(result.spawned.is_empty() && result.next_encounter_spawn.is_none());
    let result = registry.spawn_near(
        owner,
        &catalog,
        [0.0; 3],
        &mut visible,
        &HashMap::from([(700, &quest(2))]),
        anyone(),
    );
    assert!(result.spawned.is_empty() && result.next_encounter_spawn.is_some());
    let result = registry.spawn_near(
        other,
        &catalog,
        [0.0; 3],
        &mut HashSet::new(),
        &HashMap::from([(700, &quest(1))]),
        anyone(),
    );
    assert!(result.spawned.is_empty() && result.next_encounter_spawn.is_none());
    let npc = registry.npcs.values_mut().next().unwrap();
    assert!(npc.template.is_boss);
    npc.encounter.as_mut().unwrap().1 = tokio::time::Instant::now();
    let result = registry.spawn_near(
        owner,
        &catalog,
        [0.0; 3],
        &mut visible,
        &HashMap::from([(700, &quest(2))]),
        anyone(),
    );
    assert_eq!(result.spawned.len(), 1);
    assert!(result.next_encounter_spawn.is_none());
    let game_id = result.spawned[0].game_id;
    let result = registry.spawn_near(
        owner,
        &catalog,
        [0.0; 3],
        &mut visible,
        &HashMap::from([(700, &quest(3))]),
        anyone(),
    );
    assert_eq!(
        result.despawned,
        [DespawnedNpc {
            game_id,
            xyz: [1.0, 0.0, 0.0],
            reason: 2,
            despawn_script_id: 0,
        }]
    );
    assert!(registry.npcs.is_empty());
}

#[test]
fn attack_selection_uses_the_most_specific_health_phase_and_available_range() {
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{
            "Npc":{"HuntingZoneId":9,"TemplateId":501},"MaxHp":1000,
            "Behavior":{"AttackPriority":[1102],"AttackPhases":[
                {"HealthPercentAtMost":50,"AttackPriority":[1103]},
                {"HealthPercentAtMost":25,"AttackPriority":[1104]}
            ]},
            "Spawns":[{"ZoneId":5,"X":0,"Y":0,"Z":0}]
        }]}"#,
    )
    .unwrap();
    std::fs::write(
        directory.path().join("npc_skills.json"),
        r#"[{
            "HuntingZoneId":9,"TemplateId":501,"Skills":[
                {"SkillId":1101,"AttackRange":150},{"SkillId":1102,"AttackRange":100},
                {"SkillId":1103,"AttackRange":50},{"SkillId":1104,"AttackRange":40}
            ]
        }]"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    registry.ensure_space(WorldSpace::Shared(5), &catalog);
    let npc = registry.npcs.values_mut().next().unwrap();
    assert_eq!(npc.select_attack(20.0, 150.0, None).unwrap().skill_id, 1102);
    npc.hp = 500;
    assert_eq!(npc.select_attack(20.0, 150.0, None).unwrap().skill_id, 1103);
    assert_eq!(npc.select_attack(75.0, 150.0, None).unwrap().skill_id, 1102);
    npc.hp = 250;
    assert_eq!(npc.select_attack(20.0, 150.0, None).unwrap().skill_id, 1104);
}

#[test]
fn the_rotation_leaves_out_attacks_nobody_can_avoid_unless_there_is_no_other() {
    let circle = |id, radius, min_radius, angle| {
        format!(
            r#"{{"SkillId":{id},"AttackRange":150,"Impacts":[{{"DelayMs":500,"DamageMultiplier":1.0,
                "Areas":[{{"Radius":{radius},"MinRadius":{min_radius},"Angle":{angle}}}]}}]}}"#
        )
    };
    let chosen = |skills: &[String]| {
        let directory = tempfile::tempdir().unwrap();
        let rules = directory.path().join("rules.json");
        std::fs::write(
            &rules,
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},
                "Spawns":[{"ZoneId":5,"X":0,"Y":0,"Z":0}]}]}"#,
        )
        .unwrap();
        let skills = skills.join(",");
        std::fs::write(
            directory.path().join("npc_skills.json"),
            format!(r#"[{{"HuntingZoneId":9,"TemplateId":501,"Skills":[{skills}]}}]"#),
        )
        .unwrap();
        let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
        catalog.load_gameplay_rules(&rules).unwrap();
        let mut registry = NpcRegistry::default();
        registry.ensure_space(WorldSpace::Shared(5), &catalog);
        let npc = registry.npcs.values_mut().next().unwrap();
        (0..8)
            .map(|started| {
                npc.attacks_started = started;
                npc.select_attack(20.0, 150.0, None).unwrap().skill_id
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    // A bite, a circle one can run out of, a ring with a safe middle, a wide cone, and the
    // circle of the whole room.
    let room = circle(1105, 20_000.0, 0.0, 360.0);
    let skills = [
        circle(1101, 100.0, 0.0, 90.0),
        circle(1102, 900.0, 0.0, 360.0),
        circle(1103, 5_000.0, 330.0, 360.0),
        circle(1104, 5_000.0, 0.0, 120.0),
        room.clone(),
    ];
    assert_eq!(chosen(&skills), [1101, 1102, 1103, 1104].into());
    assert_eq!(chosen(&[room]), [1105].into());
}

#[test]
fn authored_attack_checks_range_time_and_work_cooldown() {
    use super::combat_ai::Chosen;
    use tera_datacenter::{NpcAiAction, NpcAiAttack, NpcAiCondition, NpcCombatAi};
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},
                "Spawns":[{"ZoneId":5,"X":0,"Y":0,"Z":0}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    registry.ensure_space(WorldSpace::Shared(5), &catalog);
    let npc = registry.npcs.values_mut().next().unwrap();
    npc.template.behavior.combat_ai = Some(Arc::new(NpcCombatAi {
        ignores_new_target: false,
        attacks: vec![NpcAiAttack {
            walks_into_reach: false,
            keeps_distance: false,
            id: 8,
            action: NpcAiAction::Flee(350.0),
            anger_action: None,
            probability: 1.0,
            distance_rate: 0.5,
            cooldown_ms: 10_000,
            conditions: vec![NpcAiCondition::CombatTimeBelow(15_000)],
            nexts: Vec::new(),
            next_trigger: None,
            says: None,
            ignores_new_target: false,
        }],
        flee: None,
        spawns: Vec::new(),
        phases: Vec::new(),
        rotations: Vec::new(),
        triggers: Vec::new(),
        ..Default::default()
    }));
    let now = Instant::now();
    npc.combat_ai.started = Some(now);
    assert!(matches!(npc.choose_work(80.0, now), Chosen::Wait));
    assert!(matches!(
        npc.choose_work(20.0, now),
        Chosen::Act(NpcAiAction::Flee(350.0))
    ));
    assert!(matches!(npc.choose_work(20.0, now), Chosen::Wait));
    assert!(matches!(
        npc.choose_work(20.0, now + Duration::from_secs(10)),
        Chosen::Act(NpcAiAction::Flee(350.0))
    ));
    npc.combat_ai.reset();
    npc.combat_ai.started = Some(now);
    assert!(matches!(
        npc.choose_work(20.0, now + Duration::from_secs(15)),
        Chosen::Wait
    ));
}

#[test]
fn combat_ai_uses_anger_skill_when_enraged_and_checks_angle_and_class() {
    use super::combat_ai::Chosen;
    use tera_datacenter::{NpcAiAction, NpcAiAttack, NpcAiCondition, NpcCombatAi};
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},
                "Spawns":[{"ZoneId":5,"X":0,"Y":0,"Z":0}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    registry.ensure_space(WorldSpace::Shared(5), &catalog);
    let npc = registry.npcs.values_mut().next().unwrap();
    npc.attack_skills = vec![
        serde_json::from_value(serde_json::json!({"SkillId": 3104, "AttackRange": 60.0})).unwrap(),
    ]
    .into();
    npc.template.behavior.combat_ai = Some(Arc::new(NpcCombatAi {
        ignores_new_target: false,
        attacks: vec![
            NpcAiAttack {
                walks_into_reach: false,
                keeps_distance: false,
                id: 1,
                action: NpcAiAction::Skill(3104),
                anger_action: Some(NpcAiAction::Skill(2104)),
                probability: 1.0,
                distance_rate: 1.0,
                cooldown_ms: 0,
                conditions: vec![
                    NpcAiCondition::TargetInSector {
                        min_rate: 0.0,
                        direction: 180,
                        range: 60,
                        skill_id: 3104,
                        max_rate: 1.0,
                        pick: 0,
                        skill_category: None,
                    },
                    NpcAiCondition::TargetClassIn(vec![0, 1]),
                ],
                nexts: Vec::new(),
                next_trigger: None,
                says: None,
                ignores_new_target: false,
            },
            NpcAiAttack {
                walks_into_reach: false,
                keeps_distance: false,
                id: 2,
                action: NpcAiAction::Skill(3101),
                anger_action: Some(NpcAiAction::Skill(2101)),
                probability: 1.0,
                distance_rate: 1.0,
                cooldown_ms: 0,
                conditions: Vec::new(),
                nexts: Vec::new(),
                next_trigger: None,
                says: None,
                ignores_new_target: false,
            },
        ],
        flee: None,
        spawns: Vec::new(),
        phases: Vec::new(),
        rotations: Vec::new(),
        triggers: Vec::new(),
        ..Default::default()
    }));
    let now = Instant::now();
    npc.combat_ai.started = Some(now);
    let (origin, heading) = (npc.xyz, npc.heading);
    // A player 50 units away, `turn` TERA units from the NPC's facing.
    let view = |char_id, turn: i16, class| {
        let radians = f32::from(heading.wrapping_add(turn)) * std::f32::consts::PI / 32_768.0;
        let xyz = [
            origin[0] + 50.0 * radians.cos(),
            origin[1] + 50.0 * radians.sin(),
            origin[2],
        ];
        super::combat_ai::TargetView::new(origin, xyz, 50.0, Some(class)).of(char_id)
    };
    let (ahead, behind) = (view(1, 1_820, 0), view(2, i16::MIN, 0));
    assert!(matches!(
        npc.choose_work_for(ahead, &[ahead], super::combat_ai::AiWorld::default(), now),
        Chosen::Act(NpcAiAction::Skill(3101))
    ));
    // The rear sector selects the player behind even though the target stands ahead, and the
    // work aims at that player.
    assert!(matches!(
        npc.choose_work_for(
            ahead,
            &[ahead, behind],
            super::combat_ai::AiWorld::default(),
            now
        ),
        Chosen::Act(NpcAiAction::Skill(3104))
    ));
    assert_eq!(npc.combat_ai.aimed.map(|view| view.char_id), Some(2));
    npc.enraged_until = Some(now + Duration::from_secs(36));
    assert!(matches!(
        npc.choose_work_for(behind, &[behind], super::combat_ai::AiWorld::default(), now),
        Chosen::Act(NpcAiAction::Skill(2104))
    ));
    assert!(
        npc.combat_ai.aimed.is_none(),
        "the selected player is already the target"
    );
    let rogue = view(3, i16::MIN, 6);
    assert!(matches!(
        npc.choose_work_for(rogue, &[rogue], super::combat_ai::AiWorld::default(), now),
        Chosen::Act(NpcAiAction::Skill(2101))
    ));
}

/// Works 1101 to 1103, each only for a target in the reach of its skill, for a monster twice
/// as large as usual.
fn large_monster() -> NpcRegistry {
    use tera_datacenter::{NpcAiAction, NpcAiAttack, NpcAiCondition, NpcCombatAi, QuestNpc};
    let directory = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        std::fs::write(directory.path().join(name), text).unwrap();
    };
    write(
        "npcs.tsv",
        "header\n9\t502\t1\t1\t100000\t2\t0\tWolf\t0\t0\t0\t0\t0\t0\t0\t0\t2\t0\t0\t0\t[]\n",
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[
            {"SkillId":1101,"AttackRange":100.0,"AttackRangeMin":40.0},
            {"SkillId":1102,"AttackRange":80.0,"AttackRangeMin":100.0,"AttackRangeMax":300.0},
            {"SkillId":1103,"AttackRange":20.0,"AttackRangeMax":0.0}]}]"#,
    );
    let catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    let mut registry = NpcRegistry::default();
    let key = QuestNpc {
        hunting_zone_id: 9,
        template_id: 502,
    };
    let online = Players::default();
    let (space, place) = (WorldSpace::Shared(5), ([0.0; 3], 0));
    registry.gm_spawn(&online.lock(), &catalog, space, (key, 1), place);
    let npc = registry.npcs.values_mut().next().unwrap();
    let work = |id, skill| NpcAiAttack {
        walks_into_reach: false,
        keeps_distance: false,
        id,
        action: NpcAiAction::Skill(skill),
        anger_action: None,
        probability: 1.0,
        distance_rate: 1.0,
        cooldown_ms: 0,
        conditions: vec![NpcAiCondition::InSkillRange(skill, 1.0, 1.0)],
        nexts: Vec::new(),
        next_trigger: None,
        says: None,
        ignores_new_target: false,
    };
    npc.template.behavior.combat_ai = Some(Arc::new(NpcCombatAi {
        // It has no 1104.
        attacks: vec![work(3, 1103), work(4, 1104), work(1, 1101), work(2, 1102)],
        ..Default::default()
    }));
    npc.combat_ai.started = Some(Instant::now());
    registry
}

#[test]
fn the_reach_of_a_monster_grows_with_its_size_and_has_a_near_end() {
    use super::combat_ai::{AiWorld, Chosen, TargetView};
    use tera_datacenter::NpcAiAction;
    let mut registry = large_monster();
    let npc = registry.npcs.values_mut().next().unwrap();
    let from = npc.xyz;
    let mut chosen = |distance: f32| {
        let place = [from[0] + distance, from[1], from[2]];
        let view = TargetView::new(from, place, distance, Some(0)).of(1);
        match npc.choose_work_for(view, &[view], AiWorld::default(), Instant::now()) {
            Chosen::Act(NpcAiAction::Skill(skill)) => Some(skill),
            _ => None,
        }
    };
    // A farthest reach of 0 counts as none given.
    assert_eq!(chosen(39.0), Some(1103));
    // Nearer than 40 times two, neither of the others is for it.
    assert_eq!(chosen(79.0), None);
    assert_eq!(chosen(81.0), Some(1101));
    assert_eq!(chosen(199.0), Some(1101));
    assert_eq!(chosen(201.0), Some(1102));
    assert_eq!(chosen(599.0), Some(1102));
    assert_eq!(chosen(601.0), None);
    // It comes as near as its farthest attack needs, not as near as that one's `attackRange`.
    assert_eq!(
        registry.npcs.values().next().unwrap().combat_attack_range(),
        600.0
    );
}

#[test]
fn clan_members_in_range_receive_shared_spread_aggro_each_second() {
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},
                "Spawns":[{"ZoneId":5,"X":0,"Y":0,"Z":0},{"ZoneId":5,"X":150,"Y":0,"Z":0},{"ZoneId":5,"X":800,"Y":0,"Z":0}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    let space = WorldSpace::Shared(5);
    registry.ensure_space(space, &catalog);
    let ids: Vec<u64> = registry
        .npcs
        .values()
        .map(|n| (n.xyz[0] as i32, n.game_id))
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_values()
        .collect();
    for npc in registry.npcs.values_mut() {
        npc.template.behavior.aggro = Some(tera_datacenter::NpcAggroRule {
            view_radius: 200.0,
            view_angle: 360.0,
            sight_weight: 1.3,
            hate_skill_weight: 1.0,
            hate_skill_categories: Vec::new(),
            big_reaction_weight: 0.5,
            send_stack_rate: 0.1,
            send_stack_rate_first: 2.0,
            receive_rate: 0.5,
            receive_only_in_sight: false,
            clan_name: String::new(),
            clan_distance: 300.0,
            party_distance: 0.0,
        });
    }
    registry.apply_damage(space, ids[0], 42, 10).unwrap();
    assert_eq!(registry.npcs[&ids[0]].aggro_target, Some(42));
    // Nothing is shared before the one-second step.
    assert_eq!(registry.npcs[&ids[1]].aggro_target, None);
    let now = Instant::now();
    let sender = registry.npcs.get_mut(&ids[0]).unwrap();
    assert!(sender.decay_aggro(now).is_none());
    let share = sender.decay_aggro(now + Duration::from_secs(1)).unwrap();
    let players = Players::default();
    let online = players.lock();
    super::aggro::share_aggro(&mut registry.npcs, &online, vec![share]);
    // First-attack share 10 x 2, received at half rate, plus the new-target bonus.
    let neighbour = &registry.npcs[&ids[1]];
    assert_eq!(neighbour.aggro_target, Some(42));
    assert_eq!(neighbour.threat[&42], 110.0);
    assert_eq!(
        registry.npcs[&ids[2]].aggro_target, None,
        "800 units is out of range"
    );
}

#[test]
fn party_members_outside_the_clan_receive_shared_aggro_within_the_party_distance() {
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},
                "Spawns":[{"ZoneId":5,"X":0,"Y":0,"Z":0},{"ZoneId":5,"X":150,"Y":0,"Z":0},{"ZoneId":5,"X":800,"Y":0,"Z":0}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    let space = WorldSpace::Shared(5);
    registry.ensure_space(space, &catalog);
    let ids: Vec<u64> = registry
        .npcs
        .values()
        .map(|n| (n.xyz[0] as i32, n.game_id))
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_values()
        .collect();
    let member = tera_datacenter::EventNpc {
        hunting_zone_id: 9,
        template_id: 501,
    };
    for (index, id) in ids.iter().enumerate() {
        let npc = registry.npcs.get_mut(id).unwrap();
        npc.template.behavior.aggro = Some(tera_datacenter::NpcAggroRule {
            view_radius: 200.0,
            view_angle: 360.0,
            sight_weight: 1.0,
            hate_skill_weight: 1.0,
            hate_skill_categories: Vec::new(),
            big_reaction_weight: 1.0,
            send_stack_rate: 0.1,
            send_stack_rate_first: 1.0,
            receive_rate: 1.0,
            receive_only_in_sight: false,
            // A clan of its own: only the party can reach the others.
            clan_name: format!("clan{index}"),
            clan_distance: 1_000.0,
            party_distance: 300.0,
        });
        npc.template.behavior.party = Some(tera_datacenter::NpcParty {
            members: vec![member],
            boss: None,
        });
    }
    registry.apply_damage(space, ids[0], 42, 10).unwrap();
    let now = Instant::now();
    let sender = registry.npcs.get_mut(&ids[0]).unwrap();
    assert!(sender.decay_aggro(now).is_none());
    let share = sender.decay_aggro(now + Duration::from_secs(1)).unwrap();
    let players = Players::default();
    let online = players.lock();
    super::aggro::share_aggro(&mut registry.npcs, &online, vec![share]);
    assert_eq!(registry.npcs[&ids[1]].aggro_target, Some(42));
    assert_eq!(
        registry.npcs[&ids[2]].aggro_target, None,
        "800 units is beyond the party distance"
    );
}

#[test]
fn a_party_death_can_start_anger_mode_and_anger_casts_the_change_skill_first() {
    use super::combat_ai::Chosen;
    use tera_datacenter::{NpcAiAction, NpcAiAttack, NpcCombatAi};
    let mut registry = single_monster(100_000);
    let space = WorldSpace::Shared(5);
    let id = *registry.npcs.keys().next().unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    // 19:7106 casts skill 1204 on entering anger mode and rolls 0.2 on a party death.
    npc.template.key = tera_datacenter::QuestNpc {
        hunting_zone_id: 19,
        template_id: 7106,
    };
    npc.template.anger_gauge = 1_000_000;
    npc.attack_skills = vec![
        serde_json::from_value(serde_json::json!({"SkillId": 1204, "DurationMs": 1000})).unwrap(),
        serde_json::from_value(serde_json::json!({"SkillId": 1101, "DurationMs": 1000})).unwrap(),
    ]
    .into();
    npc.template.behavior.combat_ai = Some(Arc::new(NpcCombatAi {
        ignores_new_target: false,
        attacks: vec![NpcAiAttack {
            walks_into_reach: false,
            keeps_distance: false,
            id: 1,
            action: NpcAiAction::Skill(1101),
            anger_action: None,
            probability: 1.0,
            distance_rate: 1.0,
            cooldown_ms: 0,
            conditions: Vec::new(),
            nexts: Vec::new(),
            next_trigger: None,
            says: None,
            ignores_new_target: false,
        }],
        ..Default::default()
    }));
    registry.apply_damage(space, id, 1, 10).unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    let now = Instant::now();
    // Outside a fight a party death changes nothing.
    npc.combat_ai.started = None;
    npc.on_party_member_death(now);
    assert!(!npc.is_enraged(now));
    npc.combat_ai.started = Some(now);
    let mut deaths = 0;
    while !npc.is_enraged(now) && deaths < 200 {
        npc.on_party_member_death(now);
        deaths += 1;
    }
    assert!(npc.is_enraged(now), "a 20 % chance per death");
    assert!(matches!(
        npc.choose_work(10.0, now),
        Chosen::Act(NpcAiAction::Skill(1204))
    ));
    assert!(matches!(
        npc.choose_work(10.0, now),
        Chosen::Act(NpcAiAction::Skill(1101))
    ));
}

#[test]
fn queued_impacts_revalidate_action_and_scope_and_only_apply_once() {
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{
                "Npc":{"HuntingZoneId":9,"TemplateId":501},
                "Spawns":[{"ZoneId":5,"X":0,"Y":0,"Z":0}]
            }]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    registry.enable_impact_deadlines();
    for owner in 1..=3 {
        registry.ensure_space(WorldSpace::Copy(5, CopyId::private(owner)), &catalog);
    }
    let (mailbox, mut inbox) = mpsc::channel(16);
    let (work_mailbox, _work_inbox) = mpsc::channel(16);
    let players = Players::default();
    players.lock().players.insert(
        1,
        Player {
            id: 1,
            name: String::new(),
            zone: 5,
            level: 1,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            class: 0,
            race: 0,
            gender: 0,
            hp: 100,
            mp: 100,
            max_hp: 100,
            max_mp: 100,
            mana: Default::default(),
            incoming_stats: Default::default(),
            abnormalities: Default::default(),
            mailbox,
            work_mailbox,
            avatar: Arc::new(S_SPAWN_USER::default()),
            heading: 0,
            displayed: Default::default(),
            followers: Vec::new(),
            displayed_followers: Default::default(),
            pending_despawns: Vec::new(),
            visible_npcs: registry.npcs.keys().copied().collect(),
            shield: 0,
            great_shield: 0,
            owed_damage: 0,
            barrier: Default::default(),
            abnormality_damage: Default::default(),
            damage_guard: Default::default(),
            flying: false,
            soaring: None,
            unseated: false,
            reaction: None,
            reaction_gauge: Default::default(),
            instance: Some(CopyId::private(1)),
            action: None,
            skill_hit_invincibility: None,
            block: Default::default(),
            block_toll: Default::default(),
            in_combat: false,
            pve_damaged_at: None,
            rivals_until: None,
            pve_cleared_at: None,
            resurrection: None,
            getting_up: false,
            mission: None,
            recent_skills: Default::default(),
            combo: Default::default(),
            feats: None,
            killer: None,
            duel: None,
            side: None,
        },
    );
    let now = Instant::now();
    let first = now - Duration::from_millis(100);
    let protected = first - Duration::from_millis(100);
    let future = now + Duration::from_secs(30);
    let queue = registry.impact_deadlines.as_mut().unwrap();
    for npc in registry.npcs.values_mut() {
        let cancelled = npc.space == WorldSpace::Copy(5, CopyId::private(3));
        let areas = vec![tera_datacenter::SkillArea {
            radius: 100.0,
            angle: 360.0,
            ..Default::default()
        }];
        let mut impacts = vec![NpcImpact {
            damage: 15,
            ..NpcImpact::new(if cancelled { future } else { now }, areas.clone())
        }];
        if !cancelled {
            impacts.push(NpcImpact {
                damage: 10,
                ..NpcImpact::new(first, areas.clone())
            });
            impacts.push(NpcImpact {
                damage: 50,
                ..NpcImpact::new(protected, areas.clone())
            });
        }
        npc.active_attack = Some(ActiveNpcAttack {
            zone: npc.space.zone_id(),
            target_npc: None,
            categories: Vec::new(),
            ignore_defence: false,
            blockable_all_around: false,
            breaks_immunity: false,
            target_id: 1,
            skill_id: 1101,
            action_id: if cancelled { 2 } else { 1 },
            speed: 1.0,
            gifts: Vec::new(),
            calls: Vec::new(),
            attacker: crate::damage::Attacker::npc(0, 0, 1, 0.0, false),
            type_factors: Default::default(),
            impacts,
            ends_at: future,
            end_xyz: npc.xyz,
            start_xyz: npc.xyz,
            heading: 0,
            motion: vec![(now, npc.xyz)],
            later_stages: Vec::new(),
            started_at: now,
            areas_at: None,
            aim: npc.xyz,
            arrow_at: None,
            helps: None,
            struck: Vec::new(),
            thrown_from: None,
        });
        let scheduled = Reverse(ImpactDeadline {
            npc_id: npc.game_id,
            action_id: 1,
            at: protected,
        });
        queue.push(scheduled);
        queue.push(scheduled);
        if cancelled {
            queue.push(Reverse(ImpactDeadline {
                npc_id: npc.game_id,
                action_id: 2,
                at: future,
            }));
        }
    }
    players
        .lock()
        .players
        .get_mut(&1)
        .unwrap()
        .skill_hit_invincibility = Some(crate::online::SkillHitWindow {
        time: protected..first,
        exception_categories: vec![9999],
    });
    assert_eq!(registry.next_impact_deadline(), Some(protected));
    registry.dispatch_impacts(&players, None);
    registry.dispatch_impacts(&players, None);
    assert_eq!(registry.next_impact_deadline(), Some(future));
    assert_eq!(players.lock().players[&1].hp, 75);
    let hit = inbox.try_recv().unwrap();
    assert_eq!(S_EACH_SKILL_RESULT::decode(&hit).unwrap().Value, 10);
    let hp = inbox.try_recv().unwrap();
    assert_eq!(S_CREATURE_CHANGE_HP::decode(&hp).unwrap().CurHp, 90);
    let hit = inbox.try_recv().unwrap();
    assert_eq!(S_EACH_SKILL_RESULT::decode(&hit).unwrap().Value, 15);
    let hp = inbox.try_recv().unwrap();
    assert_eq!(S_CREATURE_CHANGE_HP::decode(&hp).unwrap().CurHp, 75);
    assert!(inbox.try_recv().is_err());

    // The same blows pass a player who has got on a Pegasus.
    players.lock().players.get_mut(&1).unwrap().flying = true;
    let queue = registry.impact_deadlines.as_mut().unwrap();
    for npc in registry.npcs.values_mut() {
        let Some(attack) = npc.active_attack.as_mut().filter(|a| a.action_id == 1) else {
            continue;
        };
        attack.impacts = vec![NpcImpact {
            damage: 15,
            ..NpcImpact::new(
                now,
                vec![tera_datacenter::SkillArea {
                    radius: 100.0,
                    angle: 360.0,
                    ..Default::default()
                }],
            )
        }];
        queue.push(Reverse(ImpactDeadline {
            npc_id: npc.game_id,
            action_id: 1,
            at: now,
        }));
    }
    assert_eq!(registry.next_impact_deadline(), Some(now));
    registry.dispatch_impacts(&players, None);
    assert_eq!(registry.next_impact_deadline(), Some(future));
    assert_eq!(players.lock().players[&1].hp, 75);
}

#[test]
fn hiding_a_quest_actor_for_one_viewer_preserves_shared_state() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("npcs.tsv"),
        "header\n599\t151\t530210\t1\t100\t1\t1\tDeplen\n",
    )
    .unwrap();
    std::fs::write(root.join("spawns.tsv"), "header\n5\t599\t151\t0\t0\t0\n").unwrap();
    let mut catalog = RuntimeCatalog::from_cache(root).unwrap();
    catalog.apply_world_content(r#"{"npcPhases":[{"npc":{"huntingZoneId":599,"templateId":151},"hide":{"questId":700,"taskId":2}}]}"#).unwrap();
    let mut registry = NpcRegistry::default();
    let mut first = HashSet::new();
    let mut peer = HashSet::new();
    let space = WorldSpace::Shared(5);
    for viewer in [&mut first, &mut peer] {
        registry.spawn_near(space, &catalog, [0.; 3], viewer, &HashMap::new(), anyone());
    }
    let id = *first.iter().next().unwrap();
    let actor = registry.npcs.get_mut(&id).unwrap();
    assert!(actor.presentation.fixed_pose);
    actor.aggro_target = Some(2);
    let quest = tera_database::SavedQuest {
        id: 700,
        step: 2,
        progress: 0,
        target_count: 1,
        completed: false,
        terminal_task: None,
    };
    let hidden = registry.spawn_near(
        space,
        &catalog,
        [0.; 3],
        &mut first,
        &HashMap::from([(700, &quest)]),
        anyone(),
    );
    assert_eq!(hidden.despawned.len(), 1);
    assert_eq!(hidden.despawned[0].reason, 2);
    assert!(first.is_empty() && peer.contains(&id));
    assert_eq!(registry.npcs[&id].aggro_target, Some(2));
    assert!(!tera_assets::fixed_pose(599, 151, 530211));
}

fn single_monster(hp: i64) -> NpcRegistry {
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    std::fs::write(
        &rules,
        format!(
            r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":502}},"MaxHp":{hp},
                "Spawns":[{{"ZoneId":5,"X":0,"Y":0,"Z":0}}]}}]}}"#
        ),
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    registry.ensure_space(WorldSpace::Shared(5), &catalog);
    registry
}

#[test]
fn abnormalities_change_the_type_stats_of_an_npc() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("abnormalities.json"),
        r#"[{"Id":1,"DurationMs":60000,"StatEffects":[
              {"Type":1003,"Method":2,"Value":-20000.0},{"Type":1002,"Method":2,"Value":5000.0},
              {"Type":1001,"Method":3,"Value":0.5}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(directory.path()).unwrap());
    let mut registry = single_monster(1_000);
    let id = *registry.npcs.keys().next().unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    // Nightmare Undying Warlord.
    npc.template.key = tera_datacenter::QuestNpc {
        hunting_zone_id: 3203,
        template_id: 1000,
    };
    npc.template.defence = 8_960.0;
    let by = super::events::Applied {
        catalog: &catalog,
        now: Instant::now(),
        source: id,
        caster: None,
        strength: 1.0,
    };
    assert!(!npc.apply_abnormality(1, 60_000, by).is_empty());
    let attacker = crate::damage::Attacker::npc(3203, 1000, 73, 0.0, true)
        .with_type_stats(&npc.stat_sheet(Instant::now(), &catalog));
    assert_eq!(
        (attacker.physical_attack, attacker.magical_attack),
        (600_000.0, 5_000.0)
    );
    let defences = |registry: &NpcRegistry| {
        let (defender, _) = registry
            .defender(WorldSpace::Shared(5), id, [0.0; 3])
            .unwrap();
        (defender.physical_defence, defender.magical_defence)
    };
    assert_eq!(defences(&registry), (90_000.0, 90_000.0));
    registry.catalog = Some(catalog);
    assert_eq!(defences(&registry), (70_000.0, 90_000.0));
}

/// A monster of 100 attack, 1,000 defence and 160 run speed that carries abnormalities.
struct Afflicted {
    registry: NpcRegistry,
    catalog: Arc<RuntimeCatalog>,
    id: u64,
}

impl Afflicted {
    fn new(zone: u16, template: u32, abnormalities: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("abnormalities.json"), abnormalities).unwrap();
        std::fs::write(
            directory.path().join("reactions.json"),
            r#"[{"Npc":true,"Body":0,"Motion":1,"ReactionId":1,"DurationMs":500},
                {"Npc":true,"Body":0,"Motion":2,"ReactionId":2,"DurationMs":500}]"#,
        )
        .unwrap();
        let catalog = Arc::new(RuntimeCatalog::from_cache(directory.path()).unwrap());
        let mut registry = single_monster(1_000);
        registry.catalog = Some(catalog.clone());
        let id = *registry.npcs.keys().next().unwrap();
        let npc = registry.npcs.get_mut(&id).unwrap();
        npc.template.key = tera_datacenter::QuestNpc {
            hunting_zone_id: zone,
            template_id: template,
        };
        npc.template.attack = 100.0;
        npc.template.defence = 1_000.0;
        npc.template.run_speed = 160;
        Self {
            registry,
            catalog,
            id,
        }
    }

    fn npc(&mut self) -> &mut SpawnedNpc {
        self.registry.npcs.get_mut(&self.id).unwrap()
    }

    fn put(&mut self, abnormality: u32) {
        let catalog = self.catalog.clone();
        let by = super::events::Applied {
            catalog: &catalog,
            now: Instant::now(),
            source: 1,
            caster: None,
            strength: 1.0,
        };
        assert!(
            !self
                .npc()
                .apply_abnormality(abnormality, 60_000, by)
                .is_empty()
        );
    }

    fn attacker(&mut self) -> crate::damage::Attacker {
        let catalog = self.catalog.clone();
        let sheet = self.npc().stat_sheet(Instant::now(), &catalog);
        let key = self.npc().template.key;
        crate::damage::Attacker::npc(key.hunting_zone_id, key.template_id, 1, 100.0, false)
            .with_stats(&sheet)
    }

    fn defence(&mut self) -> (f64, f64) {
        let (defender, _) = self
            .registry
            .defender(WorldSpace::Shared(5), self.id, [0.0; 3])
            .unwrap();
        (
            crate::damage::defence(&defender, 0.0),
            defender.critical_resist,
        )
    }

    fn effects(&mut self) -> super::NpcEffects {
        let catalog = self.catalog.clone();
        self.npc().current_effects(Instant::now(), &catalog)
    }
}

#[test]
fn abnormalities_change_every_combat_stat_of_a_monster() {
    // The common monster: critical factor 30, resistance 180, power 1.5; strength 40, balance 150.
    let mut monster = Afflicted::new(
        9,
        502,
        r#"[
            {"Id":3,"DurationMs":60000,"StatEffects":[{"Type":3,"Method":3,"Value":1.5}]},
            {"Id":4,"DurationMs":60000,"StatEffects":[{"Type":4,"Method":3,"Value":0.88}]},
            {"Id":41,"DurationMs":60000,"StatEffects":[{"Type":4,"Method":3,"Value":0.9}]},
            {"Id":5,"DurationMs":60000,"StatEffects":[{"Type":5,"Method":4,"Value":0.67}]},
            {"Id":6,"DurationMs":60000,"StatEffects":[{"Type":6,"Method":2,"Value":10.0}]},
            {"Id":7,"DurationMs":60000,"StatEffects":[{"Type":7,"Method":2,"Value":-25.0}]},
            {"Id":8,"DurationMs":60000,"StatEffects":[{"Type":8,"Method":3,"Value":2.0}]},
            {"Id":9,"DurationMs":60000,"StatEffects":[{"Type":9,"Method":3,"Value":2.0}]},
            {"Id":19,"DurationMs":60000,"StatEffects":[{"Type":19,"Method":2,"Value":0.5}]},
            {"Id":24,"DurationMs":60000,"StatEffects":[{"Type":24,"Method":3,"Value":0.85}]},
            {"Id":45,"DurationMs":60000,"StatEffects":[{"Type":45,"Method":3,"Value":0.8}],
             "TooltipValues":[{"EffectType":45,"Value":0.8}]}
        ]"#,
    );
    let own = monster.attacker();
    assert_eq!(
        (own.attack, own.critical_factor, own.critical_power),
        (100.0, 30.0, 1.5)
    );
    assert_eq!(monster.defence(), (1_000.0, 180.0));
    for id in [3, 6, 19] {
        monster.put(id);
    }
    let fierce = monster.attacker();
    assert_eq!(
        (fierce.attack, fierce.critical_factor, fierce.critical_power),
        (150.0, 40.0, 2.0)
    );
    // 12% and 10% of the monster's own defence, not 10% of what is left. Single precision
    // makes a cut a trace deeper, and only whole points count.
    monster.put(4);
    assert_eq!(monster.defence().0, 879.0);
    for id in [41, 7] {
        monster.put(id);
    }
    assert_eq!(monster.defence(), (779.0, 155.0));

    let catalog = monster.catalog.clone();
    for (id, stat, before, after) in [
        (8, crate::stat_sheet::Stat::Impact, 40.0, 80.0),
        (9, crate::stat_sheet::Stat::Balance, 150.0, 300.0),
    ] {
        let value = |monster: &mut Afflicted| {
            let sheet = monster.npc().stat_sheet(Instant::now(), &catalog);
            sheet.get(stat).round()
        };
        assert_eq!(value(&mut monster), before);
        monster.put(id);
        assert_eq!(value(&mut monster), after);
    }

    assert_eq!(monster.npc().run_speed(), 160);
    monster.put(5);
    monster.put(24);
    let slowed = monster.effects();
    assert_eq!((slowed.run_speed, slowed.attack_speed), (Some(107), 0.85));
    assert!(!slowed.paces_every_skill);
    monster.npc().effects = slowed;
    assert_eq!(monster.npc().run_speed(), 107);
    assert_eq!(monster.npc().walk_speed(), 60, "walking is not slowed");
    monster.put(45);
    let slowed = monster.effects();
    assert_eq!(slowed.attack_speed, 0.65);
    assert!(slowed.paces_every_skill);
}

#[test]
fn stacks_of_a_debuff_add_up_and_end_with_it() {
    // Hammered stacks three times.
    let mut monster = Afflicted::new(
        9,
        502,
        r#"[{"Id":10153140,"DurationMs":60000,"StatEffects":[{"Type":4,"Method":3,"Value":0.96}]},
            {"Id":1,"DurationMs":60000,"StatEffects":[{"Type":4,"Method":2,"Value":-5000.0},
                                                      {"Type":3,"Method":4,"Value":0.0},
                                                      {"Type":5,"Method":4,"Value":0.0}]}]"#,
    );
    for defence in [960.0, 920.0, 880.0, 880.0] {
        monster.put(10_153_140);
        assert!((monster.defence().0 - defence).abs() <= 1.0);
    }
    // No stat falls below its least value.
    monster.put(1);
    assert_eq!(monster.defence().0, 1.0);
    assert_eq!(monster.attacker().attack, 1.0);
    assert_eq!(monster.effects().run_speed, Some(0));
    for (_, until) in &mut monster.npc().abnormalities {
        *until = Instant::now();
    }
    assert_eq!(monster.defence().0, 1_000.0);
    assert_eq!(monster.attacker().attack, 100.0);
}

#[test]
fn a_bound_monster_neither_chases_nor_walks_home() {
    let mut monster = Afflicted::new(
        9,
        502,
        r#"[{"Id":300200,"DurationMs":60000,"StatEffects":[{"Type":5,"Method":4,"Value":0.0}]}]"#,
    );
    let online = Online::default();
    let away = [500.0, 0.0, 0.0];
    let from = monster.npc().xyz;
    monster.put(300_200);
    let bound = monster.effects();
    monster.npc().effects = bound;
    monster.npc().chase(&online, away, 50.0);
    assert_eq!(monster.npc().xyz, from);
    monster.npc().xyz = away;
    monster.npc().step_home(&online);
    assert_eq!(monster.npc().xyz, away);
    monster.npc().effects = Default::default();
    monster.npc().step_home(&online);
    assert!(monster.npc().xyz[0] < away[0]);
}

/// Time Gyre (2% of the maximum HP or a knockdown) and Backstab (a knockdown).
const ROOTS: &str = r#"[
    {"Id":501300,"DurationMs":60000,"StatEffects":[{"Type":5,"Method":4,"Value":0.0}]},
    {"Id":300200,"DurationMs":60000,"StatEffects":[{"Type":5,"Method":4,"Value":0.0}]},
    {"Id":1,"DurationMs":60000,"Ticks":[{"Resource":"Hp","IntervalMs":1000,"Value":-15.0,"Percent":false}]}]"#;

impl Afflicted {
    fn held(&mut self) -> Vec<u32> {
        let now = Instant::now();
        self.npc().running(now).collect()
    }

    fn strike(&mut self, damage: i64) {
        let space = WorldSpace::Shared(5);
        self.registry
            .apply_damage(space, self.id, 1, damage)
            .unwrap();
    }

    /// What the viewers have not been told yet.
    fn unsent(&mut self) -> Vec<u32> {
        let frames = std::mem::take(&mut self.npc().abnormality_frames);
        frames
            .iter()
            .map(|frame| S_ABNORMALITY_END::decode(frame).unwrap().Id)
            .collect()
    }
}

#[test]
fn enough_damage_ends_a_root() {
    let mut monster = Afflicted::new(9, 502, ROOTS);
    // What it took before does not count. The root holds up to 20 of 1,000 HP.
    monster.strike(100);
    monster.put(501_300);
    monster.put(300_200);
    monster.strike(12);
    monster.put(501_300);
    monster.strike(7);
    assert_eq!(monster.held(), [501_300, 300_200]);
    monster.strike(1);
    assert_eq!(monster.held(), [300_200]);
    assert_eq!(monster.unsent(), [501_300]);

    // Periodic damage counts as well.
    monster.put(501_300);
    monster.put(1);
    let catalog = monster.catalog.clone();
    for held in [vec![300_200, 501_300, 1], vec![300_200, 1]] {
        for due in monster.npc().abnormality_ticks.values_mut() {
            *due = Instant::now();
        }
        monster
            .npc()
            .expire_abnormalities(&Online::default(), Instant::now(), Some(&catalog));
        assert_eq!(monster.held(), held);
    }
    assert!(monster.unsent().is_empty(), "told with the tick");
}

#[test]
fn a_push_leaves_objects_in_place_and_ends_at_the_leash() {
    let push_by = |value| tera_datacenter::AreaReaction {
        mini_rate: 1.0e9,
        mini_motion: 1,
        push: Some(tera_datacenter::Push {
            value,
            speed: 1_000.0,
            end_speed: 1_000.0,
            ..Default::default()
        }),
        ..Default::default()
    };
    // Where 1,000 units of push carry the monster, and whether the hit names a push.
    let pushed = |object: bool, leash: f32| {
        let mut monster = Afflicted::new(9, 502, "[]");
        let npc = monster.npc();
        npc.template.obstacle = object;
        npc.template.behavior.leash_range = leash;
        let (home, id) = (npc.spawn_xyz, monster.id);
        let area = push_by(1_000.0);
        let push = crate::online::Push {
            area: &area,
            id: 1,
            from: [home[0] - 10.0, home[1], home[2]],
            heading: 0,
            strength: 1.0e9,
            level: 1,
            size: None,
            enraged: false,
            shift: Default::default(),
            critical: false,
            categories: &[],
            obstacles: &OPEN,
        };
        let mut roll = crate::damage::SplitMix(1);
        let space = monster.npc().space;
        let started = monster.registry.react(space, id, &push, true, &mut roll);
        let started = started.unwrap();
        let mut result = S_EACH_SKILL_RESULT::default();
        started.reaction.show(&mut result, started.at);
        (monster.npc().xyz[0] - home[0], result.ReactionPush)
    };
    assert_eq!(pushed(false, 5_000.0), (1_000.0, true));
    let (gone, slid) = pushed(false, 400.0);
    assert!(slid && (396.0..=400.0).contains(&gone), "{gone}");
    assert_eq!(pushed(true, 5_000.0), (0.0, false));
}

#[test]
fn a_knockdown_ends_roots_and_a_stagger_does_not() {
    let mut monster = Afflicted::new(9, 502, ROOTS);
    monster.put(501_300);
    monster.put(300_200);
    monster.put(1);
    let area = tera_datacenter::AreaReaction {
        basic_rate: 1.0e9,
        mini_rate: 1.0e9,
        basic_motion: 2,
        mini_motion: 1,
        ..Default::default()
    };
    let id = monster.id;
    for (mini, held) in [(true, vec![501_300, 300_200, 1]), (false, vec![1])] {
        monster.npc().reaction = None;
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
            obstacles: &OPEN,
        };
        let mut roll = crate::damage::SplitMix(1);
        let reaction = monster
            .registry
            .react(WorldSpace::Shared(5), id, &push, mini, &mut roll);
        assert!(reaction.is_some());
        assert_eq!(monster.held(), held);
    }
    // The next abnormality brings the ends along, before it begins.
    let catalog = monster.catalog.clone();
    let by = super::events::Applied {
        catalog: &catalog,
        now: Instant::now(),
        source: 1,
        caster: None,
        strength: 1.0,
    };
    let frames = monster.npc().apply_abnormality(300_200, 60_000, by);
    let opcodes: Vec<_> = frames
        .iter()
        .map(|frame| u16::from_le_bytes([frame[2], frame[3]]))
        .collect();
    assert_eq!(
        opcodes,
        [
            S_ABNORMALITY_END::OPCODE,
            S_ABNORMALITY_END::OPCODE,
            S_ABNORMALITY_BEGIN::OPCODE
        ]
    );
}

/// Sleep, a curse that only skills of category 7150 lift, a shield, and a fear.
const CONTROLS: &str = r#"[
    {"Id":500800,"DurationMs":60000},{"Id":429014,"DurationMs":60000},
    {"Id":2,"DurationMs":60000,"Shield":50},
    {"Id":3,"DurationMs":60000,"TooltipValues":[{"EffectType":232,"Value":0.0}]}]"#;

#[test]
fn a_hit_that_costs_hp_wakes_a_monster() {
    let mut monster = Afflicted::new(9, 502, CONTROLS);
    let (space, id) = (WorldSpace::Shared(5), monster.id);
    let hit = |monster: &mut Afflicted, categories: &[i32]| {
        let source = AggroSource {
            char_id: 1,
            party: None,
            xyz: [f32::NAN; 3],
            skill_categories: categories,
            scale: 1.0,
            effect: None,
        };
        monster
            .registry
            .apply_attack_damage(space, id, &source, 30)
            .unwrap();
    };
    for abnormality in [500_800, 429_014, 3] {
        monster.put(abnormality);
    }
    hit(&mut monster, &[11]);
    assert_eq!(monster.held(), [429_014, 3]);
    assert_eq!(monster.unsent(), [500_800]);
    hit(&mut monster, &[11, 7_150]);
    assert_eq!(monster.held(), [3]);

    // The shield takes the first hit whole, and the second in part.
    monster.put(500_800);
    monster.put(2);
    hit(&mut monster, &[]);
    assert!(monster.held().contains(&500_800));
    hit(&mut monster, &[]);
    assert!(!monster.held().contains(&500_800));
}

#[test]
fn every_reaction_ends_fear() {
    let mut monster = Afflicted::new(9, 502, CONTROLS);
    let catalog = monster.catalog.clone();
    for sort in [
        tera_assets::STAGGER,
        tera_assets::KNOCKDOWN,
        tera_assets::AIRBORNE,
    ] {
        monster.put(3);
        monster.put(429_014);
        let now = Instant::now();
        monster.npc().reaction_began(sort, now, &catalog);
        assert_eq!(monster.held(), [429_014]);
    }
}

#[test]
fn a_monster_that_dies_bound_comes_back_with_its_own_speed() {
    let mut monster = Afflicted::new(9, 502, ROOTS);
    monster.put(300_200);
    let bound = monster.effects();
    monster.npc().effects = bound;
    assert_eq!(monster.npc().spawn_packet().RunSpeed, 0);
    monster.strike(1_000);
    assert!(!monster.npc().alive);
    assert_eq!(monster.npc().spawn_packet().RunSpeed, 160);
}

#[test]
fn a_boss_refuses_slows_but_not_a_cut_of_its_defence() {
    // This boss is immune to slows (category 14), not to weakening (1).
    let mut boss = Afflicted::new(
        444,
        7000,
        r#"[{"Id":101400,"DurationMs":3000,"Property":1,"StatEffects":[{"Type":5,"Method":4,"Value":0.5}]},
            {"Id":200300,"DurationMs":12000,"Property":1,"StatEffects":[{"Type":4,"Method":3,"Value":0.88}]}]"#,
    );
    let mut hit = |id| {
        let debuff = SkillAbnormality {
            id,
            landing: Some((
                tera_datacenter::AbnormalityLanding {
                    rate: 100.0,
                    ..Default::default()
                },
                1.0,
            )),
            strength: [100.0; 4],
            shift: Default::default(),
            source: 1,
            caster_stats: None,
            duration_scale: 1.0,
            strength_scale: 1.0,
        };
        let mut roll = crate::damage::SplitMix(1);
        let landed = boss.registry.apply_skill_abnormality(
            WorldSpace::Shared(5),
            boss.id,
            &debuff,
            &mut roll,
        );
        !landed.frames.is_empty()
    };
    assert!(!hit(101_400));
    assert!(hit(200_300));
    assert_eq!(boss.effects().run_speed, Some(160));
    assert_eq!(boss.defence().0, 879.0);
}

#[test]
fn a_linked_debuff_is_taken_off_the_resistance_of_a_monster_once() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("abnormalities.json"),
        r#"[{"Id":200302,"DurationMs":60000,"StatEffects":[
              {"Type":1003,"Method":2,"Value":0.0,"StatLink":{"SourceType":1003,"Ratio":-0.2}},
              {"Type":1004,"Method":2,"Value":0.0,"StatLink":{"SourceType":1003,"Ratio":-0.2}}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(directory.path()).unwrap());
    let mut registry = single_monster(1_000);
    registry.catalog = Some(catalog.clone());
    let id = *registry.npcs.keys().next().unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    // Nightmare Undying Warlord, 90,000 of either resistance.
    npc.template.key = tera_datacenter::QuestNpc {
        hunting_zone_id: 3203,
        template_id: 1000,
    };
    npc.template.defence = 8_960.0;
    let mut lancer = crate::stat_sheet::StatSheet::default();
    lancer.set(crate::stat_sheet::Stat::PhysicalDefence, 100_000.0);
    let by = super::events::Applied {
        catalog: &catalog,
        now: Instant::now(),
        source: 1,
        caster: Some(&lancer),
        strength: 1.0,
    };
    let defences = |registry: &NpcRegistry| {
        let (defender, _) = registry
            .defender(WorldSpace::Shared(5), id, [0.0; 3])
            .unwrap();
        [defender.physical_defence, defender.magical_defence].map(f64::round)
    };
    assert_eq!(defences(&registry), [90_000.0; 2]);
    // Neither the start nor a refresh counts the 20,000 twice.
    for _ in 0..2 {
        let npc = registry.npcs.get_mut(&id).unwrap();
        assert!(!npc.apply_abnormality(200_302, 60_000, by).is_empty());
        assert_eq!(defences(&registry), [70_000.0; 2]);
    }
    let npc = registry.npcs.get_mut(&id).unwrap();
    npc.remove_abnormality(200_302, by);
    assert_eq!(defences(&registry), [90_000.0; 2]);
}

#[test]
fn strength_scales_the_value_of_a_linked_debuff_but_not_the_link() {
    // Nightmare Undying Warlord, 90,000 of either resistance.
    let mut monster = Afflicted::new(
        3203,
        1000,
        r#"[{"Id":1,"DurationMs":60000,"StatEffects":[
              {"Type":1003,"Method":2,"Value":-1000.0,"StatLink":{"SourceType":1003,"Ratio":-0.2}},
              {"Type":1004,"Method":2,"Value":-1000.0}]}]"#,
    );
    let mut lancer = crate::stat_sheet::StatSheet::default();
    lancer.set(crate::stat_sheet::Stat::PhysicalDefence, 100_000.0);
    let catalog = monster.catalog.clone();
    // A refresh by someone without the glyph takes its strength away.
    for (strength, left) in [(1.5, [68_500.0, 88_500.0]), (1.0, [69_000.0, 89_000.0])] {
        let by = super::events::Applied {
            catalog: &catalog,
            now: Instant::now(),
            source: 1,
            caster: Some(&lancer),
            strength,
        };
        assert!(!monster.npc().apply_abnormality(1, 60_000, by).is_empty());
        let (defender, _) = monster
            .registry
            .defender(WorldSpace::Shared(5), monster.id, [0.0; 3])
            .unwrap();
        let defences = [defender.physical_defence, defender.magical_defence];
        assert_eq!(defences.map(f64::round), left);
    }
}

#[test]
fn an_immune_npc_ignores_attacks_or_only_their_damage() {
    let space = WorldSpace::Shared(5);
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("abnormalities.json"),
        r#"[
            {"Id":1,"DurationMs":60000,"IsBuff":true,"Immunity":17},
            {"Id":2,"DurationMs":60000,"IsBuff":true,"Immunity":10},
            {"Id":3,"DurationMs":60000,"IsBuff":true,"Immunity":16},
            {"Id":4,"DurationMs":60000,"BySkillCategory":[9012],
             "SkillEffects":[{"Type":104,"Method":3,"Value":0.5}]},
            {"Id":5,"DurationMs":60000,
             "SkillEffects":[{"Type":104,"Method":3,"Value":0.5,"Target":"Monster"}]},
            {"Id":9,"DurationMs":60000,"TooltipValues":[{"EffectType":211,"Value":0.0}]}
        ]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(directory.path()).unwrap());
    // Damage of a ranged hit of 100 and whether a stun lands, on a monster carrying `held`.
    let strike = |held: &[u32]| {
        let mut registry = single_monster(1_000);
        registry.catalog = Some(catalog.clone());
        let id = *registry.npcs.keys().next().unwrap();
        for &abnormality in held {
            let by = super::events::Applied {
                catalog: &catalog,
                now: Instant::now(),
                source: id,
                caster: None,
                strength: 1.0,
            };
            let npc = registry.npcs.get_mut(&id).unwrap();
            assert!(!npc.apply_abnormality(abnormality, 60_000, by).is_empty());
        }
        let source = AggroSource {
            char_id: 1,
            party: None,
            xyz: [0.0; 3],
            skill_categories: &[9012],
            scale: 1.0,
            effect: None,
        };
        let damage = registry
            .apply_attack_damage(space, id, &source, 100)
            .map(|hit| hit.applied_damage);
        // A strike without power, such as a taunt, misses like any other.
        let taunt = AggroSource {
            effect: Some(tera_assets::SkillAggro {
                aggro: 1.0,
                ..Default::default()
            }),
            ..source
        };
        let taunted = registry.apply_attack_threat(space, id, &taunt).is_some();
        assert_eq!(taunted, damage.is_some());
        assert_eq!(registry.is_missed(space, id), damage.is_none());
        let stunned = !registry.put_abnormality(space, id, 9).is_empty();
        (damage, stunned)
    };
    assert_eq!(strike(&[]), (Some(100), true));
    assert_eq!(strike(&[1]), (None, false));
    assert_eq!(strike(&[2]), (Some(0), false));
    assert_eq!(strike(&[3]), (Some(100), false));
    // One halves ranged hits, the other only hits of monsters.
    assert_eq!(strike(&[4, 5]), (Some(50), true));
}

#[test]
fn hate_list_targets_the_highest_entry_with_the_new_target_bonus() {
    let mut registry = single_monster(100_000);
    let space = WorldSpace::Shared(5);
    let id = *registry.npcs.keys().next().unwrap();
    registry.apply_damage(space, id, 1, 300).unwrap();
    let npc = &registry.npcs[&id];
    assert_eq!(npc.aggro_target, Some(1));
    // The first target also receives `newTargetAggroBonus` (100).
    assert_eq!(npc.threat[&1], 400.0);

    // 350 < 400: no switch without further hysteresis.
    registry.apply_damage(space, id, 2, 350).unwrap();
    assert_eq!(registry.npcs[&id].aggro_target, Some(1));
    let result = registry.apply_damage(space, id, 2, 100).unwrap();
    assert_eq!(registry.npcs[&id].aggro_target, Some(2));
    assert_eq!(result.aggro_target_game_id, game_id(2));
    assert_eq!(registry.npcs[&id].threat[&2], 550.0);

    // A lost target leaves the list and the next entry takes over.
    let npc = registry.npcs.get_mut(&id).unwrap();
    assert_eq!(npc.drop_aggro(2), Some(1));
    assert_eq!(npc.threat[&1], 500.0);
}

#[test]
fn hate_entries_other_than_the_target_decay_each_second() {
    let mut registry = single_monster(100_000);
    let space = WorldSpace::Shared(5);
    let id = *registry.npcs.keys().next().unwrap();
    registry.apply_damage(space, id, 1, 1_000).unwrap();
    registry.apply_damage(space, id, 2, 500).unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    let now = Instant::now();
    npc.decay_aggro(now);
    assert_eq!(
        npc.threat[&2], 500.0,
        "the first call only schedules the decay"
    );
    npc.decay_aggro(now + Duration::from_millis(999));
    assert_eq!(npc.threat[&2], 500.0);
    npc.decay_aggro(now + Duration::from_secs(1));
    // 500 - trunc(500 * 0.09 + 3) = 452; the target keeps its aggro.
    assert_eq!(npc.threat[&2], 452.0);
    assert_eq!(npc.threat[&1], 1_100.0);
}

#[test]
fn anger_mode_needs_an_authored_gauge_and_lasts_the_authored_time() {
    let mut registry = single_monster(100_000);
    let space = WorldSpace::Shared(5);
    let id = *registry.npcs.keys().next().unwrap();
    // Without a gauge (like the Stepstone monsters) damage never starts anger mode.
    registry.apply_damage(space, id, 1, 50_000).unwrap();
    assert!(!registry.npcs[&id].is_enraged(Instant::now()));

    let npc = registry.npcs.get_mut(&id).unwrap();
    npc.end_anger();
    npc.template.anger_gauge = 1_000;
    let result = registry.apply_damage(space, id, 1, 999).unwrap();
    assert!(!result.enraged);
    let result = registry.apply_damage(space, id, 1, 1).unwrap();
    assert!(result.enraged);
    let time = tera_assets::npc_anger(9, 502).time_ms;
    assert!((time - 1_000..=time).contains(&(result.remaining_enrage_ms as u32)));
    let npc = registry.npcs.get_mut(&id).unwrap();
    let base = npc.template.run_speed.max(1);
    assert!(npc.angry_run_speed(base, Instant::now()) > base);
    npc.end_anger();
    assert_eq!(npc.anger, 0);
    assert!(!npc.is_enraged(Instant::now()));
}

#[test]
fn anger_fills_at_the_rate_of_the_hp_band() {
    let mut registry = single_monster(9_000);
    let space = WorldSpace::Shared(5);
    let id = *registry.npcs.keys().next().unwrap();
    let mut anger = |zone: u16, template: u32, hp: i64| {
        let npc = registry.npcs.get_mut(&id).unwrap();
        npc.template.key = QuestNpc {
            hunting_zone_id: zone,
            template_id: template,
        };
        npc.template.anger_gauge = 1_000_000;
        (npc.anger, npc.hp) = (0, hp);
        registry.apply_damage(space, id, 1, 100).unwrap();
        registry.npcs[&id].anger
    };
    // Unlisted templates gather the damage itself; 4:3009 half as much again in its middle
    // third and twice as much in its last; 2:202 never gathers any.
    assert_eq!(anger(9, 502, 1_000), 100);
    assert_eq!(
        [8_900, 5_000, 1_000].map(|hp| anger(4, 3009, hp)),
        [100, 150, 200]
    );
    assert_eq!(anger(2, 202, 1_000), 0);
}

#[test]
fn attack_aggro_applies_sight_hate_skill_and_reaction_weights() {
    let mut registry = single_monster(100_000);
    let space = WorldSpace::Shared(5);
    let id = *registry.npcs.keys().next().unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    npc.template.behavior.aggro = Some(tera_datacenter::NpcAggroRule {
        view_radius: 200.0,
        view_angle: 360.0,
        sight_weight: 1.5,
        hate_skill_weight: 2.0,
        hate_skill_categories: vec![99],
        big_reaction_weight: 0.5,
        send_stack_rate: 0.1,
        send_stack_rate_first: 0.5,
        receive_rate: 1.0,
        receive_only_in_sight: false,
        clan_name: String::new(),
        clan_distance: 0.0,
        party_distance: 0.0,
    });
    let near = AggroSource {
        char_id: 1,
        party: None,
        xyz: [100.0, 0.0, 0.0],
        skill_categories: &[99, 7],
        scale: 1.0,
        effect: None,
    };
    registry.apply_attack_damage(space, id, &near, 100).unwrap();
    // 100 x 1.5 (in sight) x 2 (hate skill) + 100 new-target bonus.
    assert_eq!(registry.npcs[&id].threat[&1], 400.0);
    assert_eq!(
        registry.npcs[&id].spread[&1], 150.0,
        "first-attack share 0.5"
    );

    let far = AggroSource {
        char_id: 2,
        party: None,
        xyz: [1_000.0, 0.0, 0.0],
        skill_categories: &[7],
        scale: 2.0,
        effect: None,
    };
    registry.apply_attack_damage(space, id, &far, 100).unwrap();
    // Out of sight and no hate skill: only the attacker's scale applies.
    assert_eq!(registry.npcs[&id].threat[&2], 200.0);
}

#[test]
fn taunts_and_forced_top_follow_level_limit_and_duration() {
    let mut registry = single_monster(100_000);
    let space = WorldSpace::Shared(5);
    let id = *registry.npcs.keys().next().unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    npc.template.level = 10;
    npc.template.anger_gauge = 1_000_000;
    registry.apply_damage(space, id, 1, 5_000).unwrap();
    let hit = |char_id, effect| AggroSource {
        char_id,
        party: None,
        xyz: [f32::NAN; 3],
        skill_categories: &[],
        scale: 1.0,
        effect: Some(effect),
    };
    let weak_taunt = tera_assets::SkillAggro {
        taunt_level: 9,
        ..Default::default()
    };
    registry
        .apply_attack_damage(space, id, &hit(2, weak_taunt), 1)
        .unwrap();
    assert_eq!(
        registry.npcs[&id].aggro_target,
        Some(1),
        "level 10 resists a level 9 taunt"
    );

    let taunt = tera_assets::SkillAggro {
        taunt_level: 75,
        ..Default::default()
    };
    let result = registry
        .apply_attack_damage(space, id, &hit(2, taunt), 1)
        .unwrap();
    let npc = &registry.npcs[&id];
    assert_eq!(npc.aggro_target, Some(2));
    // Highest entry (5,000 + 100 bonus) + 50 gap + 20; the new-target bonus does not apply
    // twice because the taunt itself retargets.
    assert_eq!(npc.threat[&2], 5_100.0 + 50.0 + 20.0 + 100.0);
    assert!(
        result.enraged || npc.is_enraged(Instant::now()),
        "a taunt starts anger mode"
    );

    let shout = tera_assets::SkillAggro {
        top_aggro_ms: 5_000,
        ..Default::default()
    };
    registry
        .apply_attack_damage(space, id, &hit(3, shout), 1)
        .unwrap();
    registry.apply_damage(space, id, 1, 50_000).unwrap();
    assert_eq!(
        registry.npcs[&id].aggro_target,
        Some(3),
        "forced top holds against more aggro"
    );
}

#[test]
fn hp_patterns_and_pattern_list_changes_pick_the_work_weights() {
    use super::combat_ai::Chosen;
    use tera_datacenter::{NpcAiAction, NpcAiAttack, NpcAiPhase, NpcAiWeight, NpcCombatAi};
    let mut registry = single_monster(1_000);
    let id = *registry.npcs.keys().next().unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    let work = |id, skill, probability| NpcAiAttack {
        walks_into_reach: false,
        keeps_distance: false,
        id,
        action: NpcAiAction::Skill(skill),
        anger_action: None,
        probability,
        distance_rate: 1.0,
        cooldown_ms: 0,
        conditions: Vec::new(),
        nexts: Vec::new(),
        next_trigger: None,
        says: None,
        ignores_new_target: false,
    };
    let phase = |list, default, min_health, max_health, work| NpcAiPhase {
        last: None,
        list,
        default,
        min_health,
        max_health,
        works: vec![NpcAiWeight {
            work,
            probability: 1.0,
            distance_rate: 1.0,
        }],
        triggers: Vec::new(),
        rage: None,
    };
    npc.template.behavior.combat_ai = Some(Arc::new(NpcCombatAi {
        ignores_new_target: false,
        attacks: vec![work(1, 1101, 1.0), work(2, 1102, 0.0), work(3, 1103, 0.0)],
        phases: vec![
            phase(1, true, 0.0, 1.0, 1),
            phase(1, false, 0.0, 0.5, 2),
            phase(2, true, 0.0, 1.0, 3),
        ],
        ..Default::default()
    }));
    let now = Instant::now();
    let chosen = |npc: &mut super::SpawnedNpc| match npc.choose_work(10.0, now) {
        Chosen::Act(NpcAiAction::Skill(skill)) => Some(skill),
        _ => None,
    };
    assert_eq!(chosen(npc), Some(1101));
    npc.hp = 400;
    assert_eq!(
        chosen(npc),
        Some(1102),
        "below half HP the second pattern applies"
    );
    npc.combat_ai.change_pattern_list(2);
    assert_eq!(chosen(npc), Some(1103));
}

#[test]
fn active_rotate_works_turn_the_npc_and_wait_for_the_turn() {
    use super::combat_ai::Chosen;
    use tera_datacenter::{
        NpcAiAction, NpcAiAttack, NpcAiRotation, NpcAiTurn, NpcCombatAi, TurnKind,
    };
    let mut registry = single_monster(1_000);
    let id = *registry.npcs.keys().next().unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    npc.heading = 0;
    npc.template.behavior.combat_ai = Some(Arc::new(NpcCombatAi {
        ignores_new_target: false,
        attacks: vec![NpcAiAttack {
            walks_into_reach: false,
            keeps_distance: false,
            id: 28,
            action: NpcAiAction::Rotate(5),
            anger_action: None,
            probability: 1.0,
            distance_rate: 1.0,
            cooldown_ms: 0,
            conditions: Vec::new(),
            nexts: Vec::new(),
            next_trigger: None,
            says: None,
            ignores_new_target: false,
        }],
        rotations: vec![NpcAiRotation {
            id: 5,
            turns: vec![NpcAiTurn {
                kind: TurnKind::Left,
                angle: 90.0,
                speed: 90.0,
            }],
        }],
        ..Default::default()
    }));
    let now = Instant::now();
    assert!(matches!(
        npc.choose_work(10.0, now),
        Chosen::Act(NpcAiAction::Rotate(5))
    ));
    let players = Players::default();
    npc.play_rotation(&players.lock(), 5, [0.0; 3], now);
    assert_eq!(npc.heading, 16_384, "a quarter turn to the left");
    let waits = npc.next_attack_at.unwrap().duration_since(now);
    assert!((Duration::from_millis(900)..=Duration::from_millis(1_100)).contains(&waits));
}

#[test]
fn displacements_stop_at_object_npc_bodies() {
    let mut registry = single_monster(1_000);
    let id = *registry.npcs.keys().next().unwrap();
    let npc = registry.npcs.get_mut(&id).unwrap();
    npc.template.hit_cylinders = vec![tera_datacenter::HitCylinder {
        radius: 50.0,
        angle: 0.0,
        distance: 0.0,
        z: 0.0,
        height: 100.0,
    }];
    npc.template.obstacle = true;
    npc.xyz = [0.0, 0.0, 0.0];
    let space = npc.space;
    let stop = |registry: &NpcRegistry, from: [f32; 3], to: [f32; 3]| {
        registry.stop_at_obstacles(space, None, PLAYER_BODY, from, to)
    };
    // A dash through the body stops at contact: its 50 plus the player's 10.
    let end = stop(&registry, [-200.0, 0.0, 0.0], [200.0, 0.0, 0.0]);
    assert!((end[0] + 60.0).abs() < 0.01 && end[1] == 0.0, "{end:?}");
    // Beside or above the body nothing stops the move.
    let beside = [200.0, 100.0, 0.0];
    assert_eq!(stop(&registry, [-200.0, 100.0, 0.0], beside), beside);
    let above = [200.0, 0.0, 200.0];
    assert_eq!(stop(&registry, [-200.0, 0.0, 200.0], above), above);
    // Inside the body there is no move at all; the NPC itself is never in its own way.
    let inside = [-30.0, 0.0, 0.0];
    assert_eq!(stop(&registry, inside, [200.0, 0.0, 0.0]), inside);
    let own = registry.stop_at_obstacles(space, Some(id), PLAYER_BODY, inside, beside);
    assert_eq!(own, beside);
    // Monsters that are not object NPCs never block.
    registry.npcs.get_mut(&id).unwrap().template.obstacle = false;
    let through = [200.0, 0.0, 0.0];
    assert_eq!(stop(&registry, [-200.0, 0.0, 0.0], through), through);
}

#[test]
fn glyphs_strengthen_a_debuff_until_someone_else_renews_it() {
    let mut registry = single_monster(1_000);
    let (space, id) = registry
        .npcs
        .values()
        .map(|npc| (npc.space, npc.game_id))
        .next()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    // A slow and poison in one.
    std::fs::write(
        dir.path().join("abnormalities.json"),
        r#"[{"Id":1,"DurationMs":60000,"Kind":7,
             "StatEffects":[{"Type":9,"Method":2,"Value":-20.0}],
             "Ticks":[{"Resource":"Hp","IntervalMs":1000,"Value":-40.0,"Percent":false}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    registry.attach_catalog(catalog.clone());
    let balance = |registry: &NpcRegistry| {
        registry.npcs[&id]
            .stat_sheet(Instant::now(), &catalog)
            .get(crate::stat_sheet::Stat::Balance)
    };
    let own = balance(&registry);
    let online = Online::default();
    for (round, (strength_scale, harm, slow)) in
        [(1.2, 48, 24.0), (1.0, 40, 20.0)].into_iter().enumerate()
    {
        let debuff = super::SkillAbnormality {
            id: 1,
            landing: None,
            strength: [0.0; 4],
            shift: Default::default(),
            source: 1,
            caster_stats: None,
            duration_scale: 1.0,
            strength_scale,
        };
        let mut roll = crate::damage::SplitMix(1);
        let began = registry.apply_skill_abnormality(space, id, &debuff, &mut roll);
        assert!(!began.frames.is_empty());
        assert!((own - balance(&registry) - slow).abs() < 1e-4);
        let npc = registry.npcs.get_mut(&id).unwrap();
        npc.hp = npc.max_hp;
        let due = Instant::now() + Duration::from_millis(1_050 + 1_000 * round as u64);
        npc.expire_abnormalities(&online, due, Some(&catalog));
        assert_eq!(npc.max_hp - npc.hp, harm);
    }
}

#[test]
fn a_monster_grows_resistant_to_a_kind_until_it_forgets() {
    let mut registry = single_monster(1_000);
    let (space, id) = registry
        .npcs
        .values()
        .map(|npc| (npc.space, npc.game_id))
        .next()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    // Two stuns of one kind; the second outranks the first.
    std::fs::write(
        dir.path().join("abnormalities.json"),
        r#"[{"Id":1,"DurationMs":60000,"Kind":22411,"Level":1},
            {"Id":2,"DurationMs":60000,"Kind":22411,"Level":2},
            {"Id":3,"DurationMs":60000,"Kind":22411,"Level":3}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    registry.attach_catalog(catalog.clone());
    let resistance = |registry: &NpcRegistry| {
        let value = registry.npcs[&id].repeat_resistance(22411, Instant::now());
        (value * 10.0).round() / 10.0
    };
    assert_eq!(resistance(&registry), 0.0);
    // A refresh does not count, only what begins.
    for (abnormality, wanted) in [(1, 0.3), (1, 0.3), (2, 0.6), (3, 0.9)] {
        assert!(!registry.put_abnormality(space, id, abnormality).is_empty());
        assert_eq!(resistance(&registry), wanted);
    }
    let later = Instant::now() + Duration::from_secs(61);
    assert_eq!(registry.npcs[&id].repeat_resistance(22411, later), 0.0);
    // Leaving combat makes it forget at once.
    let npc = registry.npcs.get_mut(&id).unwrap();
    npc.state = NpcStatus::Peace;
    npc.expire_abnormalities(&Online::default(), Instant::now(), Some(&catalog));
    assert_eq!(resistance(&registry), 0.0);
}

/// A wolf at the origin of zone 5 whose attack strikes one area of 20,000 units.
fn room_wide_wolf(space: WorldSpace) -> NpcRegistry {
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},"MaxHp":1000,"Spawns":[
            {"ZoneId":5,"X":0,"Y":0,"Z":0}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    registry.enable_impact_deadlines();
    registry.ensure_space(space, &catalog);
    let now = Instant::now();
    let npc = registry.npcs.values_mut().next().unwrap();
    npc.template.is_villager = false;
    npc.active_attack = Some(ActiveNpcAttack {
        gifts: Vec::new(),
        calls: Vec::new(),
        zone: 5,
        target_npc: None,
        categories: Vec::new(),
        ignore_defence: false,
        blockable_all_around: false,
        breaks_immunity: false,
        target_id: 1,
        skill_id: 1308,
        speed: 1.0,
        action_id: 1,
        attacker: crate::damage::Attacker::npc(0, 0, 1, 0.0, false),
        type_factors: Default::default(),
        impacts: vec![NpcImpact {
            damage: 10,
            ..NpcImpact::new(
                now,
                vec![tera_datacenter::SkillArea {
                    radius: 20_000.0,
                    angle: 360.0,
                    max_targets: 1_000,
                    needs_sight: true,
                    ..Default::default()
                }],
            )
        }],
        ends_at: now + Duration::from_secs(30),
        end_xyz: npc.xyz,
        start_xyz: npc.xyz,
        heading: 0,
        motion: vec![(now, npc.xyz)],
        later_stages: Vec::new(),
        started_at: now,
        areas_at: None,
        aim: npc.xyz,
        arrow_at: None,
        helps: None,
        struck: Vec::new(),
        thrown_from: None,
    });
    let scheduled = Reverse(ImpactDeadline {
        npc_id: npc.game_id,
        action_id: 1,
        at: now,
    });
    registry.impact_deadlines.as_mut().unwrap().push(scheduled);
    registry
}

#[test]
fn a_room_wide_area_reaches_two_hundred_players_but_only_the_living_of_its_space() {
    let wounded = |space: WorldSpace| {
        let mut registry = room_wide_wolf(space);
        let wolf: HashSet<u64> = registry.npcs.keys().copied().collect();
        let players = Players::default();
        for id in 1..=206 {
            // The first hundred stand where they see the wolf, the others farther away.
            let near = id <= 100;
            let seen = if near { wolf.clone() } else { HashSet::new() };
            let mut player = tick_bench::player(id, 5, seen);
            player.x = if near { 1_000.0 } else { 9_000.0 };
            (player.y, player.z) = (id as f32, 0.0);
            match id {
                201 => player.hp = 0,
                202 => player.zone = 6,
                203 => player.x = 14_990.0,
                // Past the limit of sight, past the area, and near by but hidden by its phase.
                204 => player.x = 15_100.0,
                205 => player.x = 20_100.0,
                206 => player.x = 500.0,
                150 => player.instance = space.copy(),
                _ => {}
            }
            players.lock().players.insert(id, player);
        }
        registry.dispatch_impacts(&players, None);
        let online = players.lock();
        let mut struck: Vec<i32> = online
            .players
            .values()
            .filter(|player| player.hp == 90)
            .map(|player| player.id)
            .collect();
        struck.sort_unstable();
        struck
    };
    let expected: Vec<i32> = (1..=200).chain([203]).collect();
    assert_eq!(wounded(WorldSpace::Shared(5)), expected);
    // In the instance of one player nobody else is struck.
    assert_eq!(wounded(WorldSpace::Copy(5, CopyId::private(150))), [150]);
}

/// Whether walls shelter from an ordinary area is not known, so it strikes nobody who is too
/// far away to see the monster.
#[test]
fn only_a_wide_area_strikes_players_out_of_view() {
    let struck = |radius| {
        let mut registry = room_wide_wolf(WorldSpace::Shared(5));
        let wolf: HashSet<u64> = registry.npcs.keys().copied().collect();
        let npc = registry.npcs.values_mut().next().unwrap();
        npc.active_attack.as_mut().unwrap().impacts[0].areas[0].radius = radius;
        let players = Players::default();
        for (id, x, seen) in [(1, 1_000.0, wolf), (2, 4_000.0, HashSet::new())] {
            let mut player = tick_bench::player(id, 5, seen);
            (player.x, player.y, player.z) = (x, 0.0, 0.0);
            players.lock().players.insert(id, player);
        }
        registry.dispatch_impacts(&players, None);
        let online = players.lock();
        [1, 2].map(|id| online.players[&id].hp == 90)
    };
    assert_eq!(struck(5_000.0), [true, false]);
    assert_eq!(struck(10_500.0), [true, true]);
}

#[test]
fn an_npc_that_quests_hide_does_not_strike_players_who_cannot_see_it() {
    let mut registry = room_wide_wolf(WorldSpace::Shared(5));
    let npc = registry.npcs.values_mut().next().unwrap();
    let (near, far) = ([2_000.0, 0.0, 0.0], [3_000.0, 0.0, 0.0]);
    assert!(!npc.out_of_view(near) && npc.out_of_view(far));
    npc.template.hide_quest_id = 7;
    assert!(!npc.out_of_view(far));
}

/// The wolf of [`room_wide_wolf`] with an attack of `damage` and this change of HP.
fn fixed_wolf(damage: i64, change: tera_datacenter::AreaHpChange) -> NpcRegistry {
    let mut registry = room_wide_wolf(WorldSpace::Shared(5));
    let npc = registry.npcs.values_mut().next().unwrap();
    let impact = &mut npc.active_attack.as_mut().unwrap().impacts[0];
    impact.damage = damage;
    impact.areas[0].hp_change = Some(change);
    registry
}

#[test]
fn a_monster_takes_marks_off_players_before_its_new_ones() {
    let mut registry = fixed_wolf(10, Default::default());
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("abnormalities.json"),
        r#"[{"Id":477014,"DurationMs":5000}]"#,
    )
    .unwrap();
    registry.catalog = Some(Arc::new(
        RuntimeCatalog::from_cache(directory.path()).unwrap(),
    ));
    let wolf = registry.npcs.values_mut().next().unwrap();
    wolf.template.key = tera_datacenter::QuestNpc {
        hunting_zone_id: 1023,
        template_id: 885_200,
    };
    let attack = wolf.active_attack.as_mut().unwrap();
    attack.skill_id = 2204;
    let impact = &mut attack.impacts[0];
    impact.areas[0].place = Some((0, 0));
    impact.abnormalities = vec![tera_datacenter::TargetAbnormality {
        after: None,
        delay_ms: 0,
        abnormality_id: 477_014,
        landing: tera_datacenter::AbnormalityLanding {
            forced: true,
            ..Default::default()
        },
        second_hit: false,
        place: None,
    }];
    let players = Players::default();
    let mut player = tick_bench::player(1, 5, registry.npcs.keys().copied().collect());
    let (work, mut events) = tokio::sync::mpsc::channel(16);
    player.work_mailbox = work;
    (player.x, player.y) = (100.0, 0.0);
    players.lock().players.insert(1, player);
    registry.dispatch_impacts(&players, None);
    let told: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            crate::online::WorkEvent::TakeOff(removal) => Some(Err(*removal)),
            crate::online::WorkEvent::Abnormality { id, .. } => Some(Ok(id)),
            _ => None,
        })
        .collect();
    let kind = tera_assets::Removal::Kind {
        kind: 28_877,
        level: 99,
    };
    assert_eq!(told, [Err(kind), Ok(477_014)]);
}

fn share(share: f64) -> tera_datacenter::AreaHpChange {
    tera_datacenter::AreaHpChange {
        share,
        ..Default::default()
    }
}

#[test]
fn a_fixed_loss_follows_the_attack_through_the_shield_and_shows_alone() {
    /// HP left, the shown value and the change of HP of a player with 100 HP, made ready by
    /// `prepare`.
    fn struck_as(
        damage: i64,
        change: tera_datacenter::AreaHpChange,
        prepare: impl Fn(&mut crate::online::Player),
    ) -> (i64, i64, i64) {
        let mut registry = fixed_wolf(damage, change);
        let wolf = registry.npcs.keys().copied().collect();
        let players = Players::default();
        let mut player = tick_bench::player(1, 5, wolf);
        let (mailbox, mut inbox) = tokio::sync::mpsc::channel(16);
        player.mailbox = mailbox;
        prepare(&mut player);
        (player.x, player.y) = (100.0, 0.0);
        players.lock().players.insert(1, player);
        registry.dispatch_impacts(&players, None);
        let (mut shown, mut diff) = (0, 0);
        while let Ok(frame) = inbox.try_recv() {
            match u16::from_le_bytes([frame[2], frame[3]]) {
                S_EACH_SKILL_RESULT::OPCODE => {
                    shown = S_EACH_SKILL_RESULT::decode(&frame).unwrap().Value;
                }
                S_CREATURE_CHANGE_HP::OPCODE => {
                    diff = S_CREATURE_CHANGE_HP::decode(&frame).unwrap().Diff;
                }
                _ => {}
            }
        }
        let hp = players.lock().players[&1].hp;
        (hp, shown, diff)
    }
    let struck =
        |damage, change, shield| struck_as(damage, change, |player| player.shield = shield);
    assert_eq!(struck(10, share(-0.3), 0), (60, 30, -40));
    assert_eq!(struck(0, share(-0.3), 0), (70, 30, -30));
    // The shield takes the attack first, then what it can of the loss.
    assert_eq!(struck(10, share(-0.3), 25), (85, 15, -15));
    assert_eq!(struck(10, share(-0.3), 50), (100, 0, 0));
    // More than the maximum kills, and the hit shows all of it.
    assert_eq!(struck(0, share(-2.5), 0), (0, 250, -100));
    assert_eq!(struck(20, share(0.1), 0), (90, 10, 10));
    // Invincibility spares the HP of both.
    let forever = tokio::time::Instant::now() + Duration::from_secs(60);
    let invincible = struck_as(10, share(-0.3), |player| {
        let immunity = crate::game::immunity::Immunity::unharmed();
        player.incoming_stats.immunities = vec![(forever, immunity)];
    });
    assert_eq!(invincible, (100, 0, 0));
    // Unless the skill breaks it.
    let mut registry = fixed_wolf(10, share(-0.3));
    let wolf = registry.npcs.values_mut().next().unwrap();
    wolf.active_attack.as_mut().unwrap().breaks_immunity = true;
    let players = Players::default();
    let seen = registry.npcs.keys().copied().collect();
    let mut player = tick_bench::player(1, 5, seen);
    (player.x, player.y) = (100.0, 0.0);
    let immunity = crate::game::immunity::Immunity::unharmed();
    player.incoming_stats.immunities = vec![(forever, immunity)];
    players.lock().players.insert(1, player);
    registry.dispatch_impacts(&players, None);
    assert_eq!(players.lock().players[&1].hp, 60);
    // Less damage taken (104) halves the attack and leaves the loss alone, and so do defence
    // and level.
    let guarded = struck_as(20, share(-0.3), |player| {
        player.incoming_stats.gear_defense = 1_000_000;
        player.level = 70;
        let effect = crate::skill_effects::RunningEffect {
            effect: tera_datacenter::SkillEffect {
                kind: 104,
                method: 3,
                value: 0.5,
                target: None,
                range: None,
                step: 0.0,
            },
            stacks: 1,
            categories: Vec::new(),
        };
        player.incoming_stats.skill_effects = vec![(forever, effect)];
    });
    let attack = 70 - guarded.0;
    assert!((0..20).contains(&attack), "{attack}");
    assert_eq!((guarded.1, guarded.2), (30, -30 - attack));
}

#[test]
fn players_divide_a_split_loss() {
    let mut registry = fixed_wolf(
        0,
        tera_datacenter::AreaHpChange {
            points: -80.0,
            split: true,
            ..Default::default()
        },
    );
    let wolf: HashSet<u64> = registry.npcs.keys().copied().collect();
    let players = Players::default();
    for id in 1..=4 {
        let mut player = tick_bench::player(id, 5, wolf.clone());
        (player.x, player.y) = (100.0, 0.0);
        players.lock().players.insert(id, player);
    }
    registry.dispatch_impacts(&players, None);
    assert!(
        players
            .lock()
            .players
            .values()
            .all(|player| player.hp == 80)
    );
}

#[test]
fn a_monster_heals_its_side_and_can_end_itself() {
    use tera_datacenter::OwnSide;
    /// HP left of the caster and of another monster beside it, both with 400 of 1,000.
    fn after(side: OwnSide, value: f64) -> [i64; 2] {
        let mut registry = fixed_wolf(0, share(value));
        let caster = *registry.npcs.keys().next().unwrap();
        let mut other = room_wide_wolf(WorldSpace::Shared(5));
        let (id, mut friend) = other.npcs.drain().next().unwrap();
        friend.active_attack = None;
        registry.npcs.insert(id, friend);
        for npc in registry.npcs.values_mut() {
            npc.hp = 400;
        }
        let attack = registry.npcs.get_mut(&caster).unwrap();
        attack.active_attack.as_mut().unwrap().impacts[0].own_side = Some(side);
        // A player beside them is not concerned.
        let players = Players::default();
        let seen = registry.npcs.keys().copied().collect();
        let mut player = tick_bench::player(1, 5, seen);
        (player.x, player.y) = (50.0, 0.0);
        players.lock().players.insert(1, player);
        registry.dispatch_impacts(&players, None);
        assert_eq!(players.lock().players[&1].hp, 100);
        assert_eq!(registry.npcs[&caster].alive, registry.npcs[&caster].hp > 0);
        [caster, id].map(|id| registry.npcs[&id].hp)
    }
    assert_eq!(after(OwnSide::Caster, 0.1), [500, 400]);
    assert_eq!(after(OwnSide::Caster, -1.0), [0, 400]);
    assert_eq!(after(OwnSide::Allies, 0.8), [1_000, 1_000]);
    assert_eq!(after(OwnSide::OtherAllies, -0.2), [400, 200]);
}

/// The conditions of areas `(0, 0)` to `(count - 1, 0)` of an NPC skill.
fn conditions(
    skill: (u16, u32, u32),
    count: u32,
) -> Vec<((u32, u32), &'static tera_assets::TargetCondition)> {
    let at = |targeting| {
        let place = (targeting, 0);
        Some((place, tera_assets::npc_target_condition(skill, place)?))
    };
    (0..count).filter_map(at).collect()
}

#[test]
fn an_area_strikes_only_those_who_meet_its_condition() {
    // Antaroth's 1309: five tiers for the carriers of five abnormalities, and one for all.
    let mut registry = fixed_wolf(0, share(0.0));
    let wolf = registry.npcs.values_mut().next().unwrap();
    let impact = &mut wolf.active_attack.as_mut().unwrap().impacts[0];
    let area = impact.areas[0];
    impact.areas = (0..6)
        .map(|targeting| tera_datacenter::SkillArea {
            place: Some((targeting, 0)),
            hp_change: (targeting < 5).then(|| tera_datacenter::AreaHpChange {
                targeting,
                ..share(-0.1 * f64::from(targeting + 1))
            }),
            ..area
        })
        .collect();
    impact.conditions = conditions((3017, 3000, 1309), 6);
    assert_eq!(impact.conditions.len(), 5);
    let seen: HashSet<u64> = registry.npcs.keys().copied().collect();
    let players = Players::default();
    let forever = tokio::time::Instant::now() + Duration::from_secs(60);
    for (id, carried) in [(1, None), (2, Some(30_173_008)), (3, Some(30_173_011))] {
        let mut player = tick_bench::player(id, 5, seen.clone());
        (player.x, player.y) = (100.0, 0.0);
        player.abnormalities = carried.map(|id| (id, forever)).into_iter().collect();
        players.lock().players.insert(id, player);
    }
    registry.dispatch_impacts(&players, None);
    let hp = |id| players.lock().players[&id].hp;
    assert_eq!([1, 2, 3].map(hp), [100, 80, 50]);
}

#[test]
fn a_lethal_area_for_a_helper_spares_the_players_and_other_npcs() {
    use tera_datacenter::OwnSide;
    let mut registry = fixed_wolf(0, share(-1.0));
    let caster = *registry.npcs.keys().next().unwrap();
    // Nightmare Verno's 1208, which kills his helper 467:46756.
    let wolf = registry.npcs.get_mut(&caster).unwrap();
    let impacts = &mut wolf.active_attack.as_mut().unwrap().impacts;
    impacts[0].areas[0].place = Some((2, 0));
    impacts[0].conditions = conditions((467, 46_704, 1208), 3);
    let at = impacts[0].at;
    let to_own_side = NpcImpact {
        own_side: Some(OwnSide::Allies),
        conditions: impacts[0].conditions.clone(),
        ..NpcImpact::new(at, impacts[0].areas.clone())
    };
    impacts.push(to_own_side);
    let mut friend = |template_id| {
        let mut other = room_wide_wolf(WorldSpace::Shared(5));
        let (id, mut npc) = other.npcs.drain().next().unwrap();
        npc.active_attack = None;
        npc.template.key = tera_datacenter::QuestNpc {
            hunting_zone_id: 467,
            template_id,
        };
        registry.npcs.insert(id, npc);
        id
    };
    let (helper, bystander) = (friend(46_756), friend(46_755));
    let players = Players::default();
    let seen = registry.npcs.keys().copied().collect();
    let mut player = tick_bench::player(1, 5, seen);
    (player.x, player.y) = (50.0, 0.0);
    players.lock().players.insert(1, player);
    registry.dispatch_impacts(&players, None);
    assert_eq!(players.lock().players[&1].hp, 100);
    let alive = |id: u64| registry.npcs[&id].alive;
    assert_eq!([caster, helper, bystander].map(alive), [true, false, true]);
}

#[test]
fn a_monster_that_ends_itself_ends_its_action_and_advances_its_dungeon() {
    let mut catalog = RuntimeCatalog::default();
    catalog
        .apply_world_content(
            r#"{"dungeonEvents":[{"zoneId":5,"trigger":{"eliminate":7},"tasks":[
                {"action":{"message":{"text":"@dungeon:1","style":42}}}]}]}"#,
        )
        .unwrap();
    let mut registry = fixed_wolf(0, share(-1.0));
    registry.attach_catalog(Arc::new(catalog));
    let id = *registry.npcs.keys().next().unwrap();
    let wolf = registry.npcs.get_mut(&id).unwrap();
    wolf.event_territory = Some(7);
    let impact = &mut wolf.active_attack.as_mut().unwrap().impacts[0];
    impact.own_side = Some(tera_datacenter::OwnSide::Caster);
    let players = Players::default();
    let mut player = tick_bench::player(1, 5, HashSet::from([id]));
    let (mailbox, mut inbox) = mpsc::channel(16);
    player.mailbox = mailbox;
    players.lock().players.insert(1, player);
    registry.dispatch_impacts(&players, None);
    let mut told = Vec::new();
    while let Ok(frame) = inbox.try_recv() {
        told.push(u16::from_le_bytes([frame[2], frame[3]]));
    }
    let order = [S_ACTION_END::OPCODE, S_DESPAWN_NPC::OPCODE];
    told.retain(|opcode| order.contains(opcode));
    assert_eq!(told, order);
    registry.run_events(&mut players.lock(), Instant::now());
    let message = inbox.try_recv().unwrap();
    let opcode = u16::from_le_bytes([message[2], message[3]]);
    assert_eq!(opcode, S_DUNGEON_EVENT_MESSAGE::OPCODE);
}

#[test]
fn an_npc_without_ai_never_picks_a_scripted_kill() {
    use tera_datacenter::{AreaHpChange, NpcAttackSkill, OwnSide};
    let skill = |id: u32, points: i64, own: Option<(OwnSide, f64)>| -> NpcAttackSkill {
        let own = own.map_or_else(String::new, |(side, share)| {
            format!(
                r#","OwnSide":[{{"Side":"{side:?}","Area":{{"Radius":9,"HpChange":{{"Share":{share}}}}}}}]"#
            )
        });
        serde_json::from_str(&format!(
            r#"{{"SkillId":{id},"Impacts":[{{"Areas":[{{"Radius":300,"HpChange":{{"Points":{points}}}}}]}}]{own}}}"#
        ))
        .unwrap()
    };
    let mut registry = fixed_wolf(0, AreaHpChange::default());
    let npc = registry.npcs.values_mut().next().unwrap();
    npc.attack_skills = vec![
        skill(1, -10_000_000_000, None),
        skill(2, -500, None),
        skill(3, 0, Some((OwnSide::Caster, -1.0))),
        skill(4, 0, Some((OwnSide::OtherAllies, -1.0))),
    ]
    .into();
    let mut picked = Vec::new();
    for turn in 0..6 {
        npc.attacks_started = turn;
        picked.push(
            npc.select_attack(20.0, 150.0, Some(1_000))
                .unwrap()
                .skill_id,
        );
    }
    assert_eq!(picked, [2, 4, 2, 4, 2, 4]);
    // For somebody weaker the second one is a kill as well.
    npc.attack_skills = npc.attack_skills[..3].into();
    assert!(npc.select_attack(20.0, 150.0, Some(500)).is_none());
}

#[test]
fn nobody_comes_back_in_the_copy_of_a_dungeon() {
    let temp = tempfile::tempdir().unwrap();
    let npc = format!(
        "header\n488\t18\t31\t1\t100\t1\t0\tBoss{}\t[]\n",
        "\t0".repeat(12)
    );
    std::fs::write(temp.path().join("npcs.tsv"), npc).unwrap();
    let spawn = "header\n9088\t488\t18\t0\t0\t0\n";
    std::fs::write(temp.path().join("spawns.tsv"), spawn).unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let mut registry = NpcRegistry::default();
    for space in [
        WorldSpace::Copy(9088, CopyId::matched(1)),
        WorldSpace::Copy(9088, CopyId::new(2, CopyKind::Party)),
        WorldSpace::Shared(9088),
    ] {
        registry.ensure_space(space, &catalog);
    }
    for npc in registry.npcs.values_mut() {
        npc.die(Instant::now());
        // In a world that nobody begins anew it does.
        let comes_back = npc.space.copy().is_none();
        assert_eq!(npc.respawn_at.is_some(), comes_back);
    }
    assert_eq!(registry.npcs.len(), 3);
}

#[test]
fn an_event_does_not_show_an_npc_before_its_task() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(
        root.join("npcs.tsv"),
        "header\n9\t106\t400020\t1\t1\t1\t1\tAnya\n",
    )
    .unwrap();
    std::fs::write(root.join("spawns.tsv"), "header\n5\t9\t106\t0\t0\t0\n").unwrap();
    let catalog = RuntimeCatalog::from_cache(root).unwrap();
    let space = WorldSpace::Copy(5, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.ensure_space(space, &catalog);
    let npc = registry.npcs.values_mut().next().unwrap();
    npc.event_territory = Some(1);
    npc.template.appear_quest_id = 700;
    npc.template.appear_quest_task_id = 2;
    npc.template.appear_after_task = true;
    for (step, seen) in [(1, 0), (2, 0), (3, 1)] {
        let quest = tera_database::SavedQuest {
            id: 700,
            step,
            progress: 0,
            target_count: 1,
            completed: false,
            terminal_task: None,
        };
        let known = HashMap::from([(700, &quest)]);
        let mut visible = HashSet::new();
        registry.spawn_near(space, &catalog, [0.0; 3], &mut visible, &known, anyone());
        assert_eq!(visible.len(), seen, "task {step}");
    }
}

#[test]
fn an_encounter_stage_only_stands_in_for_actors_that_are_missing() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
    write(
        "quests.json",
        r#"[{"QuestId":700,"IsMission":true,"Tasks":[{"Id":1,"Kind":1},{"Id":2,"Kind":1}]}]"#,
    );
    write("npcs.tsv", "header\n9\t501\t0\t1\t100\t1\t1\tAlly\n");
    write(
        "content.json",
        r#"{"instanceQuests":[{"questId":700,"stages":[{"taskId":2,"encounterSpawns":[
            {"npc":{"huntingZoneId":9,"templateId":501},"position":{"zoneId":5,"x":0,"y":0,"z":0}}
        ]}]}]}"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(root).unwrap();
    catalog
        .load_world_content(&root.join("content.json"))
        .unwrap();
    let quest = tera_database::SavedQuest {
        id: 700,
        step: 2,
        progress: 0,
        target_count: 1,
        completed: false,
        terminal_task: None,
    };
    let known = HashMap::from([(700, &quest)]);
    let ally = QuestNpc {
        hunting_zone_id: 9,
        template_id: 501,
    };
    // One player has the ally that an event brought, the other logs in after the event.
    for (character, brought) in [(1, true), (2, false)] {
        let space = WorldSpace::Copy(5, CopyId::private(character as u64));
        let mut registry = NpcRegistry::default();
        registry.ensure_space(space, &catalog);
        if brought {
            let spawn = tera_datacenter::NpcSpawn {
                zone_id: 5,
                npc: ally,
                xyz: [0.0; 3],
                heading: 0,
                passive: false,
                patrol_points: Vec::new(),
            };
            registry
                .insert_spawn(space, &catalog, &spawn, None)
                .unwrap();
        }
        let mut visible = HashSet::new();
        for _ in 0..2 {
            registry.spawn_near(space, &catalog, [0.0; 3], &mut visible, &known, anyone());
            assert_eq!(visible.len(), 1, "brought by an event: {brought}");
        }
    }
}

/// Two of a kind that strolls about when left alone, and a player who sees them. The one at the
/// origin has a route along `points`.
fn guards(points: &str) -> (NpcRegistry, Online) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
    write("npcs.tsv", "header\n9\t501\t0\t1\t100\t1\t0\tGuard\n");
    write(
        "spawns.tsv",
        "header\n5\t9\t501\t0\t0\t0\n5\t9\t501\t900\t0\t0\n",
    );
    write(
        "content.json",
        &format!(
            r#"{{"npcPatrols":[{{"npc":{{"huntingZoneId":9,"templateId":501}},"zoneId":5,
                "at":[10,0],"points":{points}}}],
                "npcRandomMoves":[{{"npc":{{"huntingZoneId":9,"templateId":501}},
                "checkIntervalMs":1000,"moveProbability":0,"socialProbability":0,
                "minDistance":1,"maxDistance":2,"radius":9}}]}}"#
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(root).unwrap();
    catalog
        .load_world_content(&root.join("content.json"))
        .unwrap();
    let space = WorldSpace::Shared(5);
    let mut registry = NpcRegistry::default();
    registry.ensure_space(space, &catalog);
    let mut online = Online::default();
    let mut player = super::bench_player(1, 5);
    player.visible_npcs.extend(registry.npcs.keys());
    online.players.insert(1, player);
    (registry, online)
}

#[test]
fn a_route_is_walked_round_without_a_rest_by_whoever_it_belongs_to() {
    // The second corner is recorded above the ground.
    let (mut registry, online) = guards("[[0,0,0],[60,0,30],[60,60,0]]");
    let mut places: HashMap<bool, Vec<[f32; 3]>> = HashMap::new();
    let now = Instant::now();
    for tick in 0..32 {
        let now = now + Duration::from_millis(crate::NPC_TICK_MS) * tick;
        for npc in registry.npcs.values_mut() {
            npc.idle(&online, now);
            let guards = npc.spawn_xyz[0] < 100.0;
            places.entry(guards).or_default().push(npc.xyz);
        }
    }
    assert!(places[&false].iter().all(|at| at[0] == 900.0));
    let route = &places[&true];
    // At 60 units a second the sides take 5 ticks each, and the way back 8, without a rest.
    let corners = [(5, [60.0, 0.0]), (10, [60.0, 60.0]), (18, [0.0, 0.0])];
    for (tick, corner) in corners {
        for tick in [tick, tick + 18]
            .into_iter()
            .filter(|&tick| tick < route.len())
        {
            let [x, y, _] = route[tick];
            assert!(
                (x - corner[0]).hypot(y - corner[1]) < 1.0,
                "{tick}: {x} {y}"
            );
        }
    }
}

#[test]
fn a_wall_on_a_route_sends_the_walker_to_the_next_corner() {
    let (mut registry, online) = guards("[[0,0,0],[60,0,0],[0,60,0]]");
    crate::game::terrain::WALL.set(Some(30.0));
    let start = Instant::now();
    let mut walked = Vec::new();
    // One lap: later it comes to the wall again.
    for tick in 0..26 {
        let now = start + Duration::from_millis(crate::NPC_TICK_MS) * tick;
        let mut npcs = registry.npcs.values_mut();
        let npc = npcs.find(|npc| npc.spawn_xyz[0] < 100.0).unwrap();
        npc.idle(&online, now);
        walked.push(npc.xyz);
    }
    crate::game::terrain::WALL.set(None);
    assert!(walked.iter().all(|at| at[0] < 30.0));
    // It rests at the wall for three seconds, 15 ticks, and then goes on to the last corner.
    let before_wall = walked
        .iter()
        .filter(|at| (at[0] - 24.0).abs() < 0.1 && at[1] == 0.0);
    assert!((14..=17).contains(&before_wall.count()));
    assert!(walked.iter().any(|at| at[1] > 55.0), "{walked:?}");
}

/// The catalog of the GF client with the world content of the server.
fn client_catalog() -> Arc<RuntimeCatalog> {
    let path = std::env::var_os("TERA_TEST_CATALOG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
        });
    let mut catalog = RuntimeCatalog::load(&path).unwrap();
    catalog.load_embedded_world_content().unwrap();
    Arc::new(catalog)
}

/// Goes through the missions of Stepstone Isle and looks at the whole map after each task.
#[test]
#[ignore = "requires a local GF catalog"]
fn nobody_is_in_two_places_on_stepstone() {
    let catalog = client_catalog();
    let missions = [
        59901, 59902, 59903, 59904, 59905, 59906, 59909, 59912, 59910, 59911,
    ];
    let row = |id, step, completed| tera_database::SavedQuest {
        id,
        step,
        progress: 0,
        target_count: 1,
        completed,
        terminal_task: None,
    };
    // People of the story, each of whom has several templates.
    let people = [
        "Anya",
        "Emun",
        "Dougal",
        "Walgrey",
        "Deplen",
        "Lacedir",
        "Chelah",
        "Navarung",
        "Paesyn",
        "Argon Predator",
    ];
    for zone in [5, 9827, 9828, 9829] {
        let space = WorldSpace::Copy(zone, CopyId::private(1));
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(space, &catalog);
        for (index, &id) in missions.iter().enumerate() {
            for task in catalog.quest(id).unwrap().tasks() {
                let mut rows: Vec<_> = missions[..index].iter().map(|&q| row(q, 0, true)).collect();
                rows.push(row(id, task.id, false));
                let known: HashMap<_, _> = rows.iter().map(|row| (row.id, row)).collect();
                registry.quest_progress(space, 1, &[(id, task.id)]);
                for _ in 0..80 {
                    registry.run_events(&mut Players::default().lock(), Instant::now());
                }
                let viewer = Viewer::new(&catalog, &known, anyone());
                let mut seen = HashMap::<&str, Vec<_>>::new();
                for npc in registry.npcs.values().filter(|npc| npc.alive) {
                    // GF places this Anya beside the sapling, and no rule for her is known.
                    let key = npc.template.key;
                    let unruled = (key.hunting_zone_id, key.template_id) == (827, 226);
                    if !unruled && viewer.sees(npc) {
                        let actor = (npc.template.key.template_id, npc.xyz);
                        seen.entry(&npc.template.name).or_default().push(actor);
                    }
                }
                for name in people {
                    let found = seen.get(name).map_or(&[][..], Vec::as_slice);
                    assert!(
                        found.len() < 2,
                        "zone {zone}, {id}/{}: {name} {found:?}",
                        task.id
                    );
                }
            }
        }
    }
}

fn key_of(npc: &tera_datacenter::NpcTemplate) -> (u16, u32) {
    (npc.key.hunting_zone_id, npc.key.template_id)
}

fn journal_row(id: i32, step: i32, completed: bool) -> tera_database::SavedQuest {
    tera_database::SavedQuest {
        id,
        step,
        progress: 0,
        target_count: 1,
        completed,
        terminal_task: None,
    }
}

/// Every quest that somebody can take: its giver is there for everybody who may take it, whoever
/// a task needs is there during it, and whoever takes the quest is there until it is completed,
/// also when the reward found no room. And every rule can come true.
#[test]
#[ignore = "requires a local GF catalog"]
fn nobody_misses_whom_a_quest_of_gf_needs() {
    // They belong to steps that GF cut out of the quests of their rules.
    const CUT: [(u16, u32); 7] = [
        (27, 1170),
        (27, 1171),
        (27, 1181),
        (27, 1182),
        (27, 1183),
        (183, 2203),
        (528, 5032),
    ];
    let catalog = client_catalog();
    let mut missing = Vec::new();
    for quest in (1..1_000_000).filter_map(|id| catalog.quest(id)) {
        let mut done = Vec::new();
        let mut open: Vec<i32> = quest.prerequisites().collect();
        while let Some(id) = open.pop() {
            if !done.contains(&id) {
                done.push(id);
                open.extend(
                    catalog
                        .quest(id)
                        .iter()
                        .flat_map(|quest| quest.prerequisites()),
                );
            }
        }
        // GF switches quests off by a prerequisite that does not exist.
        if !quest.has_supported_task() || done.iter().any(|&id| catalog.quest(id).is_none()) {
            continue;
        }
        let anybody = (0..13).flat_map(|class| (0..6).map(move |race| (class, race)));
        let mut anybody = anybody.map(|(class, race)| tera_datacenter::Applicant {
            level: quest.min_level,
            class,
            race,
            item_level: quest.min_item_level as f32,
        });
        let who = anybody.find(|&who| quest.accepts(who)).unwrap();
        let before: Vec<_> = done.iter().map(|&id| journal_row(id, 0, true)).collect();
        let mut expect =
            |row: Option<tera_database::SavedQuest>, npcs: Vec<QuestNpc>, any: bool| {
                let rows = before.iter().chain(&row);
                let known: HashMap<_, _> = rows.map(|row| (row.id, row)).collect();
                let viewer = Viewer::new(&catalog, &known, who);
                let templates = npcs.iter().filter_map(|&npc| catalog.combat.npc(npc));
                let gone: Vec<_> = templates.filter(|npc| !viewer.finds(npc)).collect();
                if !gone.is_empty() && (!any || gone.len() == npcs.len()) {
                    let step = row.as_ref().map(|row| (row.step, row.terminal_task));
                    missing.push((quest.quest_id, step, key_of(gone[0])));
                }
            };
        if !quest.festival {
            expect(None, quest.start_npc.into_iter().collect(), false);
        }
        for task in quest.tasks() {
            let kind = task.kind();
            let talks = kind.is_contact() || kind == tera_datacenter::TaskKind::Branch;
            let row = journal_row(quest.quest_id, task.id, false);
            expect(Some(row), task.target_npcs().collect(), !talks);
            let mut row = journal_row(quest.quest_id, 0, false);
            row.terminal_task = Some(task.id);
            let mut last: Vec<_> = quest.turn_in_npc_at(task.id).into_iter().collect();
            last.extend(task.target_npcs().filter(|_| talks));
            expect(Some(row), last, false);
        }
    }
    assert!(missing.is_empty(), "{}: {missing:?}", missing.len());

    let placed = catalog.combat.all_spawns().map(|(_, spawn)| spawn.npc);
    let cut = CUT.map(|(hunting_zone_id, template_id)| QuestNpc {
        hunting_zone_id,
        template_id,
    });
    for npc in placed.chain(cut).filter_map(|key| catalog.combat.npc(key)) {
        let begins = (npc.appear_quest_task_id, npc.appear_after_task);
        let ends = (npc.hide_quest_task_id, !npc.hide_at_task_start);
        let never = npc.appear_quest_id > 0
            && npc.appear_quest_id == npc.hide_quest_id
            && begins.0 > 0
            && ends.0 > 0
            && begins >= ends;
        let key = key_of(npc);
        assert_eq!(never, CUT.contains(&key), "{key:?} {begins:?} {ends:?}");
    }
}

/// Three people whose rules say that they come after quest 700: the one who has it for the
/// player, the one who lets it choose, and the one who takes it.
#[test]
fn whom_a_quest_needs_is_there_whatever_the_rule_says() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(
        root.join("quests.json"),
        r#"[{"QuestId":700,"IsMission":false,"MinLevel":10,"StartNpc":{"HuntingZoneId":9,"TemplateId":1},"Tasks":[
            {"Id":1,"NextId":2,"Kind":16,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":2}]}],"Branches":[{"NextId":2,"Label":"Yes"}]},
            {"Id":2,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":3}]}]}]}]"#,
    )
    .unwrap();
    let npcs: String = (1..=3)
        .map(|id| format!("9\t{id}\t0\t1\t1\t1\t1\tVillager\n"))
        .collect();
    std::fs::write(root.join("npcs.tsv"), format!("header\n{npcs}")).unwrap();
    let spawns: String = (1..=3).map(|id| format!("5\t9\t{id}\t0\t0\t0\n")).collect();
    std::fs::write(root.join("spawns.tsv"), format!("header\n{spawns}")).unwrap();
    let catalog = RuntimeCatalog::from_cache(root).unwrap();
    let space = WorldSpace::Shared(5);
    let mut registry = NpcRegistry::default();
    registry.ensure_space(space, &catalog);
    for npc in registry.npcs.within_mut(space) {
        npc.template.appear_quest_id = 700;
    }
    let mut refused = journal_row(700, 0, false);
    refused.terminal_task = Some(2);
    let level = |level| tera_datacenter::Applicant { level, ..anyone() };
    for (row, who, there) in [
        (None, level(9), &[][..]),
        (None, level(10), &[1]),
        (Some(journal_row(700, 1, false)), level(10), &[2]),
        (Some(journal_row(700, 2, false)), level(10), &[3]),
        (Some(refused), level(10), &[3]),
        (Some(journal_row(700, 0, true)), level(10), &[1, 2, 3]),
    ] {
        let known: HashMap<_, _> = row.iter().map(|row| (row.id, row)).collect();
        let mut visible = HashSet::new();
        registry.spawn_near(space, &catalog, [0.0; 3], &mut visible, &known, who);
        let mut seen: Vec<_> = visible
            .iter()
            .map(|id| registry.npcs.get(id).unwrap().template.key.template_id)
            .collect();
        seen.sort_unstable();
        let at = row.as_ref().map(|row| (row.step, row.completed));
        assert_eq!(seen, there, "{at:?}");
    }
}

#[test]
fn a_helper_in_a_shared_dungeon_sees_whom_an_event_brings() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(root.join("npcs.tsv"), "header\n9\t1\t0\t1\t1\t1\t1\tAlly\n").unwrap();
    std::fs::write(root.join("spawns.tsv"), "header\n9003\t9\t1\t0\t0\t0\n").unwrap();
    let catalog = RuntimeCatalog::from_cache(root).unwrap();
    for (space, brought, seen) in [
        (WorldSpace::Shared(9003), true, 1),
        (
            WorldSpace::Copy(9003, CopyId::new(7, CopyKind::Party)),
            true,
            1,
        ),
        (WorldSpace::Copy(9003, CopyId::private(1)), true, 0),
        (WorldSpace::Shared(9003), false, 0),
    ] {
        let mut registry = NpcRegistry::default();
        registry.ensure_space(space, &catalog);
        let npc = registry.npcs.within_mut(space).next().unwrap();
        npc.event_territory = brought.then_some(1);
        npc.template.hide_quest_id = 401;
        npc.template.hide_quest_task_id = 10;
        let past = journal_row(401, 11, false);
        let known = HashMap::from([(401, &past)]);
        let mut visible = HashSet::new();
        registry.spawn_near(space, &catalog, [0.0; 3], &mut visible, &known, anyone());
        assert_eq!(
            visible.len(),
            seen,
            "{space:?}, brought by an event: {brought}"
        );
    }
}

#[test]
fn a_map_of_its_own_starts_over_for_a_quest_that_was_given_up() {
    let mut registry = NpcRegistry::default();
    for (space, again) in [
        (WorldSpace::Copy(5, CopyId::private(1)), true),
        (WorldSpace::Shared(5), false),
    ] {
        for steps in [&[(700, 3), (701, 1)][..], &[(700, 4)], &[], &[(702, 1)]] {
            assert!(!registry.begins_again(space, 1, steps), "{steps:?}");
            registry.quest_progress(space, 1, steps);
        }
        assert_eq!(registry.begins_again(space, 1, &[(700, 1)]), again);
    }
    // Another player's quest is not concerned.
    assert!(!registry.begins_again(WorldSpace::Copy(5, CopyId::private(2)), 2, &[(700, 1)]));
}

#[test]
fn monsters_without_room_share_their_point() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(
        root.join("npcs.tsv"),
        "header\n9\t1\t0\t1\t1\t1\t0\tPixie\n",
    )
    .unwrap();
    std::fs::write(
        root.join("spawns.tsv"),
        format!("header\n{}", "5\t9\t1\t100\t0\t0\n".repeat(3)),
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(root).unwrap();
    for (walled, together) in [(true, 3), (false, 1)] {
        crate::game::terrain::WALLED_IN.set(walled);
        let mut registry = NpcRegistry::default();
        registry.ensure_space(WorldSpace::Shared(5), &catalog);
        crate::game::terrain::WALLED_IN.set(false);
        let places = registry.npcs.values().map(|npc| npc.xyz);
        assert_eq!(
            places.filter(|&at| at == [100.0, 0.0, 0.0]).count(),
            together
        );
    }
}

/// The monsters of the battle wait until its task, and all are there again when the quest is
/// given up and taken once more on the spot.
#[test]
#[ignore = "requires a local GF catalog"]
fn the_battle_of_shadetree_can_be_fought_again() {
    let catalog = client_catalog();
    let space = WorldSpace::Copy(9828, CopyId::private(1));
    let players = Players::default();
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    for round in 0..2 {
        for (step, monsters) in [(1, 0), (2, 0), (3, 17), (4, 0)] {
            let steps = [(59906, step)];
            if registry.begins_again(space, 1, &steps) {
                assert_eq!((round, step), (1, 1));
                registry.gm_despawn_all(&players.lock(), space);
            }
            registry.quest_progress(space, 1, &steps);
            registry.ensure_space(space, &catalog);
            for _ in 0..80 {
                registry.run_events(&mut players.lock(), Instant::now());
            }
            let row = journal_row(59906, step, false);
            let known = HashMap::from([(59906, &row)]);
            let viewer = Viewer::new(&catalog, &known, anyone());
            let wave = [(828, 5006), (828, 5011)];
            let seen = registry.npcs.values().filter(|npc| {
                let key = key_of(&npc.template);
                npc.alive && wave.contains(&key) && viewer.sees(npc)
            });
            assert_eq!(seen.count(), monsters, "round {round}, task {step}");
            // Emun fights beside the player in task 3 and stays for the talk.
            let emun = registry
                .npcs
                .values()
                .filter(|npc| npc.alive && key_of(&npc.template) == (828, 102) && viewer.sees(npc));
            let there = usize::from(step >= 3);
            assert_eq!(emun.count(), there, "round {round}, task {step}");
        }
        assert!(!registry.begins_again(space, 1, &[]));
        registry.quest_progress(space, 1, &[]);
    }
}

/// Looks at every map as somebody sees it who has done no quest: nobody with goods, skills or
/// another service is there twice, and no villager placed here stands inside another. The same
/// one may stand in several places far apart.
#[test]
#[ignore = "requires a local GF catalog"]
fn nobody_with_a_service_stands_there_twice() {
    // Actors of scenes, with each other or with an object, who stood that close before.
    const CLOSE: [[(u16, u32); 2]; 4] = [
        [(2500, 100), (2500, 9999)],
        [(2504, 2000), (2504, 3000)],
        [(827, 106), (827, 222)],
        [(860, 999), (860, 5000)],
    ];
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let mut catalog = RuntimeCatalog::load(&path).unwrap();
    // GF's own map sets some people closer together than this server would.
    let place = |zone: i32, npc: QuestNpc, [x, y, _]: [f32; 3]| (zone, npc, x as i32, y as i32);
    let own = catalog.combat.all_spawns();
    let own: HashSet<_> = own
        .map(|(zone, spawn)| place(zone, spawn.npc, spawn.xyz))
        .collect();
    catalog.load_embedded_world_content().unwrap();
    let zones: std::collections::BTreeSet<_> =
        catalog.combat.all_spawns().map(|(zone, _)| zone).collect();
    // GF puts the three Mystery Merchants of Velika, who take turns, on one spot.
    let takes_turns = |(zone, template)| zone == 63 && (1271..=1273).contains(&template);
    let (known, mut people) = (HashMap::new(), 0);
    let (mut twice, mut close) = (Vec::new(), Vec::new());
    for zone in zones {
        let viewer = Viewer::new(&catalog, &known, anyone());
        let space = WorldSpace::Shared(zone);
        let mut registry = NpcRegistry::default();
        registry.ensure_space(space, &catalog);
        let mut seen = HashMap::<String, Vec<(QuestNpc, [f32; 3])>>::new();
        for npc in registry.npcs.within(space) {
            let key = npc.template.key;
            let (hunting_zone, template) = (key.hunting_zone_id, key.template_id);
            let serves = catalog.villager_services(key) != 0
                || tera_assets::teaches_skills(hunting_zone, template)
                || !tera_assets::merchant_items(hunting_zone, template).is_empty();
            if serves && !takes_turns((hunting_zone, template)) && viewer.sees(npc) {
                people += 1;
                let name = npc.template.name.clone();
                seen.entry(name).or_default().push((key, npc.xyz));
            }
        }
        let villagers = registry.npcs.within(space);
        let villagers = villagers.filter(|npc| npc.template.is_villager && viewer.sees(npc));
        let villagers: Vec<_> = villagers
            .map(|npc| (npc.template.key, npc.spawn_xyz))
            .collect();
        for (index, &(key, at)) in villagers.iter().enumerate() {
            for &(other, there) in &villagers[..index] {
                let level = (at[2] - there[2]).abs() < 150.0;
                let both = [(key, at), (other, there)];
                let given = both.map(|(npc, at)| own.contains(&place(zone, npc, at)));
                let mut ids = [key, other].map(|npc| (npc.hunting_zone_id, npc.template_id));
                ids.sort_unstable();
                let known = CLOSE.contains(&ids) || ids.iter().all(|&npc| takes_turns(npc));
                if level
                    && key != other
                    && !known
                    && given != [true; 2]
                    && super::dist_sq_2d(at, there) < 40.0_f32.powi(2)
                {
                    close.push(format!("{zone}: {ids:?} {at:?}"));
                }
            }
        }
        for (name, places) in seen {
            for (index, (key, at)) in places.iter().enumerate() {
                for (other, there) in &places[..index] {
                    let near = if key == other { 500.0_f32 } else { 1_500.0 };
                    let level = (at[2] - there[2]).abs() < 300.0;
                    if level && super::dist_sq_2d(*at, *there) < near.powi(2) {
                        let ids = (key.template_id, other.template_id);
                        twice.push(format!("{zone}: {name} {ids:?} {at:?} {there:?}"));
                    }
                }
            }
        }
    }
    println!("{people} people with a service");
    assert!(twice.is_empty(), "{}: {twice:#?}", twice.len());
    assert!(close.is_empty(), "{}: {close:#?}", close.len());
}

/// Bleeding counts for the player who caused it, but not what a monster does to itself.
#[test]
fn bleeding_counts_for_its_caster() {
    let bleeding = r#"[{"Id":1,"DurationMs":60000,"Ticks":[
        {"Resource":"Hp","IntervalMs":1000,"Value":-15.0,"Percent":false}]}]"#;
    let caster = crate::online::game_id(2);
    for (source, booked) in [(Some(caster), Some((2, 15))), (None, None)] {
        let mut monster = Afflicted::new(9, 502, bleeding);
        let (catalog, now, online) = (monster.catalog.clone(), Instant::now(), Online::default());
        let npc = monster.npc();
        let by = super::events::Applied {
            catalog: &catalog,
            now,
            source: source.unwrap_or(npc.game_id),
            caster: None,
            strength: 1.0,
        };
        npc.apply_abnormality(1, 60_000, by);
        let before = npc.hp;
        npc.expire_abnormalities(&online, now + Duration::from_millis(1_000), Some(&catalog));
        assert_eq!(before - npc.hp, 15);
        let strikes = npc.tally.strikes().iter();
        let strikes: Vec<_> = strikes.map(|it| (it.player, it.dealt)).collect();
        assert_eq!(strikes, Vec::from_iter(booked));
        // Whoever gives up forgets the fight.
        npc.leave_combat(&online);
        assert!(npc.tally.strikes().is_empty() && npc.tally.hitters.is_empty());
    }
}

/// Owners who took a quarter of the HP find a quarter of the loot.
#[test]
fn loot_falls_as_often_as_its_finders_struck() {
    let mut registry = single_monster(100);
    let mut template = registry.npcs.values().next().unwrap().template.clone();
    template.loot = Some(
        serde_json::from_str(
            r#"[{"ItemId":777,"MinAmount":1,"MaxAmount":1,"ChanceBasisPoints":10000}]"#,
        )
        .unwrap(),
    );
    let gap = tera_assets::level_gap(1, 1);
    for (part, wanted) in [(1.0, 4_000..=4_000), (0.25, 850..=1_150), (0.0, 0..=0)] {
        let scene = crate::world::KillScene {
            space: WorldSpace::Shared(5),
            owners: Vec::new(),
            finders: crate::party::DropOwners::alone(1),
            loot_chance: 1.0,
            reward: super::Reward {
                exp: 1.0,
                loot: part,
            },
            fighters: Vec::new(),
        };
        let mut fell = 0;
        for _ in 0..4_000 {
            let drops = registry.spawn_loot(1, [0.0; 3], &scene, "Alice", (&template, gap));
            fell += drops.unwrap().len();
        }
        assert!(wanted.contains(&fell), "{part}: {fell}");
    }
}
