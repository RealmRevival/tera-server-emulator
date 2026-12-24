// SPDX-License-Identifier: AGPL-3.0-only
use std::collections::BTreeSet;

use super::*;

fn quest(json: &str) -> JournalQuest {
    serde_json::from_str(json).unwrap()
}

#[test]
fn kill_credits_cap_each_objective_at_its_required_count() {
    let quest = quest(
        r#"{"QuestId":1,"IsMission":false,"Tasks":[{"Id":1,"Kind":2,"Objectives":[
                {"Targets":[{"HuntingZoneId":2,"TemplateId":7}],"RequiredCount":5}]}]}"#,
    );
    let wolf = QuestNpc {
        hunting_zone_id: 2,
        template_id: 7,
    };
    assert_eq!(quest.task(1).unwrap().kill_credits(wolf), [(0, 5)]);
}

#[test]
fn branch_routes_recover_only_when_all_targets_are_supported() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("quests.json"),
        r#"[{"QuestId":7,"IsMission":true,"Tasks":[
            {"Id":1,"Kind":16,"Branches":[{"NextId":2},{"NextId":3}]},
            {"Id":2,"Kind":1,"NextId":4},{"Id":3,"Kind":0,"NextId":4},
            {"Id":4,"Kind":1}]}]"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    assert!(!catalog.quest(7).unwrap().has_supported_task());
    catalog
        .apply_world_content(
            r#"{"instanceQuests":[{"questId":7,"stages":[
            {"taskId":3,"movieId":42}]}]}"#,
        )
        .unwrap();
    let q = catalog.quests.get_mut(&7).unwrap();
    assert!(q.has_supported_task());
    assert_eq!(q.tasks[0].branches.len(), 2);
    for id in [1, 99] {
        q.tasks[2].next_id = Some(id);
        q.validate_routes();
        assert!(!q.has_supported_task());
    }
    q.tasks[2].next_id = Some(4);
    q.tasks[0].branches.clear();
    q.validate_routes();
    assert!(!q.has_supported_task());
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_branch_routes_after_world_stages() {
    let dir = std::env::var_os("TERA_TEST_CATALOG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
        });
    let mut catalog = RuntimeCatalog::load(&dir).unwrap();
    let blocked: Vec<_> = catalog
        .quests
        .values()
        .filter(|q| q.blocked_routes)
        .map(|q| q.quest_id)
        .collect();
    catalog.load_embedded_world_content().unwrap();
    let mut restored: Vec<_> = blocked
        .into_iter()
        .filter(|&id| catalog.quest(id).unwrap().has_supported_task())
        .collect();
    restored.sort_unstable();
    eprintln!("Restored routes: {restored:?}");
    for id in [801, 3901, 4001] {
        assert!(restored.contains(&id));
    }
}

#[test]
fn world_content_restores_stripped_teleport_movie_and_use_item_tasks() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("quests.json"),
        r#"[{"QuestId":7,"IsMission":false,"Tasks":[
                {"Id":1,"NextId":2,"Kind":0},
                {"Id":2,"NextId":3,"Kind":0},
                {"Id":3,"NextId":4,"Kind":0,"Objectives":[{"ItemId":500,"RequiredCount":1}]},
                {"Id":4,"Kind":0}]}]"#,
    )
    .unwrap();
    let overlay = directory.path().join("world.json");
    std::fs::write(
        &overlay,
        r#"{"instanceQuests":[{"questId":7,"stages":[
                {"taskId":1,"destination":{"zoneId":5,"x":1,"y":2,"z":3},"arrivalHeading":3640},
                {"taskId":2,"movieId":3004},
                {"taskId":3,"useItemId":500},
                {"taskId":4,"useItemId":600}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    catalog.load_world_content(&overlay).unwrap();
    let quest = catalog.quest(7).unwrap();
    let teleport = quest.task(1).unwrap();
    assert_eq!(teleport.kind(), TaskKind::Teleport);
    assert_eq!(teleport.arrival_heading, Some(3640));
    assert!(teleport.destination.is_some_and(|dest| dest.zone_id == 5));
    assert_eq!(quest.task(2).unwrap().kind(), TaskKind::Movie);
    assert_eq!(quest.task(3).unwrap().kind(), TaskKind::UseItem);
    assert_eq!(quest.task(3).unwrap().target_count(), Some(1));
    // A use-item task without the objective gains it.
    assert_eq!(quest.task(4).unwrap().kind(), TaskKind::UseItem);
    assert!(
        quest
            .task(4)
            .unwrap()
            .objectives
            .iter()
            .any(|goal| goal.item_id == 600)
    );
}

#[test]
fn hunt_collect_credits_kills_with_their_chance_and_needs_no_delivery() {
    let quest = quest(
        r#"{"QuestId":203,"IsMission":false,"Tasks":[{"Id":4,"Kind":17,"Objectives":[
                {"Targets":[{"HuntingZoneId":2,"TemplateId":259}],"RequiredCount":3,
                 "CreditPercents":[40]}]}]}"#,
    );
    let task = quest.task(4).unwrap();
    assert_eq!(task.kind(), TaskKind::HuntCollect);
    let monster = QuestNpc {
        hunting_zone_id: 2,
        template_id: 259,
    };
    assert_eq!(task.kill_credits(monster), [(0, 3)]);
    assert_eq!(task.kill_credit_percent(0, monster), 40);
    assert_eq!(task.tracked_objectives(), 1);
    assert!(task.incomplete_target_npcs(&[3]).is_empty());
    assert!(task.dungeon_event_credits().is_empty());
}

#[test]
fn abnormality_tasks_need_the_abnormality_on_the_listed_monster() {
    let quest = quest(
        r#"{"QuestId":604,"IsMission":false,"Tasks":[{"Id":3,"Kind":19,"Objectives":[
                {"Targets":[{"HuntingZoneId":420,"TemplateId":4000}],"RequiredCount":1,
                 "AbnormalityId":70455}]}]}"#,
    );
    let task = quest.task(3).unwrap();
    let monster = QuestNpc {
        hunting_zone_id: 420,
        template_id: 4000,
    };
    assert_eq!(task.abnormality_credits(monster, 70455), [(0, 1)]);
    assert!(task.abnormality_credits(monster, 70456).is_empty());
    let other = QuestNpc {
        hunting_zone_id: 420,
        template_id: 4001,
    };
    assert!(task.abnormality_credits(other, 70455).is_empty());
}

#[test]
fn dungeon_event_tasks_take_only_the_event_credit() {
    let quest = quest(
        r#"{"QuestId":46901,"IsMission":false,"Tasks":[{"Id":6,"Kind":18,"Objectives":[
                {"RequiredCount":1}]}]}"#,
    );
    let task = quest.task(6).unwrap();
    assert_eq!(task.kind(), TaskKind::DungeonEvent);
    assert_eq!(task.dungeon_event_credits(), [(0, 1)]);
    let anyone = QuestNpc {
        hunting_zone_id: 1,
        template_id: 1,
    };
    assert!(task.kill_credits(anyone).is_empty());
}

#[test]
fn hunt_delivery_collects_then_delivers_to_its_npc() {
    let quest = quest(
        r#"{"QuestId":223,"IsMission":false,"Tasks":[{"Id":1,"Kind":11,"Objectives":[
                {"Targets":[{"HuntingZoneId":2,"TemplateId":57},{"HuntingZoneId":2,"TemplateId":7}],
                 "RequiredCount":7,"CreditPercents":[90,80]},
                {"Targets":[{"HuntingZoneId":202,"TemplateId":1031}],"RequiredCount":1}]}]}"#,
    );
    let task = quest.task(1).unwrap();
    let monster = QuestNpc {
        hunting_zone_id: 2,
        template_id: 7,
    };
    let npc = QuestNpc {
        hunting_zone_id: 202,
        template_id: 1031,
    };
    assert_eq!(task.kill_credits(monster), [(0, 7)]);
    assert!(task.kill_credits(npc).is_empty());
    assert_eq!(task.kill_credit_percent(0, monster), 80);
    assert_eq!(task.target_count(), Some(8));
    assert_eq!(task.tracked_objectives(), 1);
    assert!(task.delivery_credits(npc, 6).is_empty());
    assert_eq!(task.delivery_credits(npc, 7), [(1, 1)]);
    assert!(task.delivery_credits(monster, 7).is_empty());
    assert_eq!(task.incomplete_target_npcs(&[3, 0]).len(), 2);
    assert!(task.incomplete_target_npcs(&[7, 0]) == [npc]);
    assert!(quest.turn_in_npc() == Some(npc));
}

#[test]
fn gather_delivery_requires_the_collection_count_and_the_delivery_npc() {
    let quest = quest(
        r#"{"QuestId":1,"IsMission":false,"Tasks":[{"Id":1,"Kind":13,"Objectives":[
                {"CollectionId":42,"RequiredCount":3},
                {"Targets":[{"HuntingZoneId":2,"TemplateId":7}],"RequiredCount":1}]}]}"#,
    );
    let task = quest.task(1).unwrap();
    let npc = QuestNpc {
        hunting_zone_id: 2,
        template_id: 7,
    };
    assert_eq!(task.collection_ids().collect::<Vec<_>>(), [42]);
    assert_eq!(task.gather_credits(42), [(0, 3)]);
    assert!(task.gather_credits(43).is_empty());
    assert!(task.delivery_credits(npc, 2).is_empty());
    assert_eq!(task.delivery_credits(npc, 3), [(1, 1)]);
}

#[test]
fn item_and_skill_conditions_require_their_own_trigger() {
    let quest = quest(
        r#"{"QuestId":1,"IsMission":false,"Tasks":[
                {"Id":1,"Kind":14,"Objectives":[{"ItemId":500,"RequiredCount":2}]},
                {"Id":2,"Kind":15,"Objectives":[{"SkillId":500,"RequiredCount":1}]}]}"#,
    );
    let item = quest.task(1).unwrap();
    let skill = quest.task(2).unwrap();
    assert_eq!(item.condition_item_credits(500), [(0, 2)]);
    assert!(item.condition_item_credits(501).is_empty());
    assert!(item.learned_skill_credits(500).is_empty());
    assert_eq!(skill.learned_skill_credits(500), [(0, 1)]);
    assert!(skill.learned_skill_credits(501).is_empty());
    assert!(skill.condition_item_credits(500).is_empty());
}

#[test]
fn enchant_conditions_credit_only_their_task_kind() {
    let quest = quest(
        r#"{"QuestId":2,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":23,"Objectives":[{"RequiredCount":2}]},
            {"Id":2,"Kind":14,"Objectives":[{"ItemId":5,"RequiredCount":1}]}]}"#,
    );
    assert_eq!(quest.task(1).unwrap().enchant_credits(), [(0, 2)]);
    assert!(quest.task(2).unwrap().enchant_credits().is_empty());
}

#[test]
fn a_catch_counts_only_where_fish_are_wanted() {
    let quest = quest(
        r#"{"QuestId":2,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":25,"Objectives":[{"RequiredCount":10}]},
            {"Id":2,"Kind":5,"Objectives":[{"CollectionId":5,"RequiredCount":1}]}]}"#,
    );
    let fish = quest.task(1).unwrap();
    assert_eq!(fish.kind(), TaskKind::Fish);
    assert_eq!(
        (fish.target_count(), fish.fish_credits()),
        (Some(10), vec![(0, 10)])
    );
    assert!(quest.task(2).unwrap().fish_credits().is_empty());
}

#[test]
fn a_round_of_visits_asks_for_every_npc_and_ends_with_any() {
    let quest = quest(
        r#"{"QuestId":1,"IsMission":true,"Tasks":[{"Id":1,"Kind":1,"DialogTextId":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":61,"TemplateId":1}],"RequiredCount":1,"DialogTextId":3},
            {"Targets":[{"HuntingZoneId":61,"TemplateId":2}],"RequiredCount":1}]}]}"#,
    );
    let [first, second, other] = [1, 2, 3].map(|template_id| QuestNpc {
        hunting_zone_id: 61,
        template_id,
    });
    let task = quest.task(1).unwrap();
    assert_eq!(task.target_count(), Some(2));
    assert_eq!(task.contact_credits(second), [(1, 1)]);
    assert_eq!(
        [first, second].map(|npc| task.dialog_text_for(npc)),
        [3, 2],
        "an NPC without lines of its own speaks the task's"
    );
    assert!(task.incomplete_target_npcs(&[1, 0]) == [second]);
    assert!(quest.turns_in_at(1, first) && quest.turns_in_at(1, second));
    assert!(!quest.turns_in_at(1, other));
}

#[test]
fn a_detour_may_lead_back_to_an_earlier_task_but_a_loop_may_not() {
    let mut quest = quest(
        r#"{"QuestId":1,"IsMission":true,"Tasks":[
            {"Id":1,"Kind":16,"Branches":[{"NextId":3},{"NextId":2}],"Objectives":[]},
            {"Id":2,"Kind":1,"NextId":4,"Objectives":[]},
            {"Id":3,"Kind":1,"NextId":2,"Objectives":[]},
            {"Id":4,"Kind":1,"Objectives":[]}]}"#,
    );
    assert!(quest.leads_to(3, 2) && !quest.leads_to(2, 2));
    assert_eq!(quest.final_task().unwrap().id, 4);
    quest.validate_routes();
    assert!(quest.has_supported_task());
    quest.tasks[1].next_id = Some(3);
    assert!(!quest.leads_to(3, 2));
    quest.validate_routes();
    assert!(!quest.has_supported_task());
}

#[test]
fn quests_open_and_begin_by_their_conditions() {
    let who = Applicant {
        level: 20,
        class: 8,
        race: 4,
        item_level: 100.0,
    };
    let opens = |conditions: &str| {
        quest(&format!(
            r#"{{"QuestId":1,"IsMission":true,{conditions}"Tasks":[{{"Id":1,"Kind":1}}]}}"#
        ))
        .accepts(who)
    };
    assert!(opens(""));
    for (met, missed) in [
        (r#""MinLevel":20,"#, r#""MinLevel":21,"#),
        (r#""MaxLevel":20,"#, r#""MaxLevel":19,"#),
        (r#""MinItemLevel":100,"#, r#""MinItemLevel":101,"#),
        (r#""Classes":[2,8],"#, r#""Classes":[2],"#),
        (r#""Races":[4],"#, r#""Races":[0],"#),
    ] {
        assert!(opens(met) && !opens(missed), "{met}");
    }

    let either = quest(
        r#"{"QuestId":1,"IsMission":true,"RequiredQuestId":5,"RequiredQuestIds":[6],"AnyPrerequisite":true}"#,
    );
    let both =
        quest(r#"{"QuestId":1,"IsMission":true,"RequiredQuestId":5,"RequiredQuestIds":[6]}"#);
    let free = quest(r#"{"QuestId":1,"IsMission":true,"AnyPrerequisite":true}"#);
    assert!([5, 6].map(|done| either.prerequisites_met(|id| id == done)) == [true, true]);
    assert!([5, 6].map(|done| both.prerequisites_met(|id| id == done)) == [false, false]);
    assert!(both.prerequisites_met(|_| true) && free.prerequisites_met(|_| false));
    assert!(!either.prerequisites_met(|_| false));

    let begins = |fields: &str, kind: u8| {
        quest(&format!(
            r#"{{"QuestId":1,"IsMission":true,{fields}"Tasks":[{{"Id":1,"Kind":1}},{{"Id":2,"Kind":{kind}}}]}}"#
        ))
        .begins_by_itself()
    };
    let giver = r#""StartNpc":{"HuntingZoneId":9,"TemplateId":1},"#;
    let itself = r#""StartsItself":true,"#;
    let after = r#""RequiredQuestId":5,"#;
    assert!(begins(itself, 1));
    assert!(begins(after, 1), "a follow-up nobody hands out");
    assert!(!begins(after, 0));
    assert!(begins(&format!("{itself}{giver}"), 1));
    assert!(!begins("", 1) && !begins(giver, 1) && !begins(&format!("{after}{giver}"), 1));
    assert!(!begins(itself, 0), "one task cannot be done");
    assert!(!begins(&format!(r#"{itself}"Festival":true,"#), 1));
}

#[test]
fn the_catalog_knows_which_skills_tasks_ask_to_hit_with() {
    let directory = tempfile::tempdir().unwrap();
    // The second task asks to learn a skill, not to hit with it.
    let quests = r#"[{"QuestId":1,"IsMission":false,"Tasks":[
        {"Id":1,"Kind":20,"Objectives":[
            {"Targets":[{"HuntingZoneId":2,"TemplateId":7}],"SkillId":500,"RequiredCount":1},
            {"SkillId":501,"RequiredCount":3}]},
        {"Id":2,"Kind":15,"Objectives":[{"SkillId":502,"RequiredCount":1}]}]}]"#;
    std::fs::write(directory.path().join("quests.json"), quests).unwrap();
    let catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    let asked = [500, 501, 502, 0].map(|skill| catalog.asks_to_hit_with(skill));
    assert_eq!(asked, [true, true, false, false]);
}

/// A quest that begins by itself does not wait for its giver, wherever he stands. One of a
/// festival waits for the festival.
#[test]
fn a_marked_quest_does_not_wait_for_its_giver() {
    let directory = tempfile::tempdir().unwrap();
    let file = |name: &str| directory.path().join(name);
    let quests = [61906, 61907, 61914].map(|id| {
        format!(
            r#"{{"QuestId":{id},"IsMission":true,"StartsItself":true,"RequiredQuestId":5,
                "StartNpc":{{"HuntingZoneId":62,"TemplateId":9903}},
                "Tasks":[{{"Id":1,"Kind":1}}]}}"#
        )
    });
    let fair = quests[0]
        .replace("61906", "70211")
        .replace(r#""IsMission""#, r#""Festival":true,"IsMission""#);
    let quests = format!("[{},{fair}]", quests.join(","));
    std::fs::write(file("quests.json"), quests).unwrap();
    let rules = r#"{"Npcs":[{"Npc":{"HuntingZoneId":62,"TemplateId":9903},"MaxHp":1,
        "Spawns":[{"ZoneId":7004,"X":0,"Y":0,"Z":0}]}]}"#;
    std::fs::write(file("rules.json"), rules).unwrap();
    let begun = |catalog: &RuntimeCatalog| {
        let who = Applicant {
            level: 68,
            class: 0,
            race: 0,
            item_level: 0.0,
        };
        let state = |id| (id == 5).then_some(true);
        let begun = catalog.beginning_quests(who, 7004, state);
        begun.iter().map(|it| it.quest_id).collect::<Vec<_>>()
    };
    let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    assert_eq!(begun(&catalog), [61906, 61907, 61914], "no giver anywhere");
    catalog.load_gameplay_rules(&file("rules.json")).unwrap();
    assert_eq!(begun(&catalog), [61906, 61907, 61914], "beside him");
}

pub(super) fn gf_catalog() -> std::path::PathBuf {
    let named = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let own = || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data");
    named.unwrap_or_else(own)
}

/// The main story in all its parts: every task runs, and every NPC it names stands somewhere.
#[test]
#[ignore = "requires a local GF catalog"]
fn gf_main_story_can_be_finished() {
    let mut catalog = RuntimeCatalog::load(&gf_catalog()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let mut placed = HashSet::new();
    for zone in 1..10_000 {
        placed.extend(catalog.combat.spawns(zone).iter().map(|spawn| spawn.npc));
    }
    let problem = |quest: &JournalQuest| -> Option<String> {
        if !quest.has_supported_task() {
            return Some("no route".into());
        }
        if quest.start_npc.is_some_and(|npc| !placed.contains(&npc)) {
            return Some("no giver".into());
        }
        let mut pending = vec![quest.first_task()?.id];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(task) = quest.tasks.iter().find(|task| task.id == id) else {
                return Some(format!("task {id} missing"));
            };
            let lost = task.objectives.iter().any(|goal| {
                !goal.targets.is_empty() && !goal.targets.iter().any(|npc| placed.contains(npc))
            });
            if task.kind() == TaskKind::Unsupported || lost {
                return Some(format!("task {id}"));
            }
            pending.extend(task.next_id);
            pending.extend(task.branches.iter().map(|branch| branch.next_id));
        }
        None
    };
    let chain = |last: i32| {
        std::iter::successors(catalog.quest(last), |quest| {
            catalog.quest(quest.prerequisites().max()?)
        })
        .take(200)
    };
    let missions: Vec<_> = catalog.quests.values().filter(|q| q.is_mission).collect();
    let reachable = missions
        .iter()
        .filter(|quest| chain(quest.quest_id).all(|quest| problem(quest).is_none()))
        .count();
    let side = catalog.quests.values().filter(|q| !q.is_mission);
    let side_ok = side.filter(|quest| problem(quest).is_none()).count();
    let mut alone: Vec<_> = missions
        .iter()
        .filter_map(|quest| Some((quest.quest_id, problem(quest)?)))
        .collect();
    alone.sort();
    eprintln!(
        "{reachable} of {} missions with all they require, {side_ok} side quests; stopped: {alone:?}",
        missions.len()
    );
    // From Stepstone to Velik's Watch, Kaidun and the Fraywood, Kaiator, the Reapers' own part,
    // and the Vanguard to the end of the Argon war.
    let story: Vec<_> = [2505, 49302, 5205, 8709, 5002]
        .into_iter()
        .flat_map(chain)
        .filter(|quest| !(1300..1400).contains(&quest.quest_id))
        .collect();
    assert!(story.len() >= 140, "{}", story.len());
    let stopped: Vec<_> = story
        .iter()
        .filter_map(|quest| Some((quest.quest_id, problem(quest)?)))
        .collect();
    assert!(stopped.is_empty(), "{stopped:?}");
    // The first mission of the fishing tour gives a rod, bait and a fish to catch.
    assert_eq!(problem(catalog.quest(61_901).unwrap()), None);
}

/// How many quests come to a character by themselves on one login in a town.
#[test]
#[ignore = "requires a local GF catalog"]
fn gf_few_quests_begin_by_themselves_at_once() {
    let mut catalog = RuntimeCatalog::load(&gf_catalog()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let missions: HashSet<i32> = catalog
        .quests
        .values()
        .filter(|quest| quest.is_mission)
        .map(|quest| quest.quest_id)
        .collect();
    for level in [11, 50, 58, 60, 65, 70] {
        for class in [0, 8] {
            let who = Applicant {
                level,
                class,
                race: 0,
                item_level: 500.0,
            };
            for done in [false, true] {
                let quests = catalog.beginning_quests(who, 7005, |id| {
                    (done && missions.contains(&id)).then_some(true)
                });
                let ids: Vec<_> = quests.iter().map(|quest| quest.quest_id).collect();
                eprintln!("level {level} class {class} story done {done}: {ids:?}");
                // One that has never taken any.
                assert!(ids.len() <= 19, "{level}: {ids:?}");
                // 59901 and 8701 open maps of their own; 3298 has a giver in the open world.
                assert_eq!(ids.contains(&3298), level >= 42);
                assert!(!ids.contains(&59901) && !ids.contains(&8701));
            }
        }
    }
}

#[test]
fn a_task_leads_out_only_when_all_its_places_are_known_and_outside() {
    let directory = tempfile::tempdir().unwrap();
    let write = |file: &str, text: &str| std::fs::write(directory.path().join(file), text).unwrap();
    write(
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         9\t1\t1\t1\t100\t1.0\t1\tOutside\n\
         9\t2\t1\t1\t100\t1.0\t1\tInside\n\
         9\t3\t1\t1\t100\t1.0\t1\tNowhere\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         7005\t9\t1\t0.0\t0.0\t0.0\n2103\t9\t2\t0.0\t0.0\t0.0\n",
    );
    let place = |id: i32, zone: i32| {
        format!(
            r#"{{"TemplateId":{id},"QuestId":7,"FirstTask":1,"LastTask":9,"PrepareMs":100,
                "DespawnAfterWork":false,"SocialMotionId":78,
                "Locations":[{{"ZoneId":{zone},"X":1.0,"Y":1.0,"Z":1.0}}]}}"#
        )
    };
    let objects = format!("[{},{}]", place(5, 7005), place(6, 2103));
    write("work_objects.json", &objects);
    let visit = |id: i32, npc: u32| {
        format!(
            r#"{{"Id":{id},"NextId":{},"Kind":1,"Objectives":[
                {{"Targets":[{{"HuntingZoneId":9,"TemplateId":{npc}}}],"RequiredCount":1}}]}}"#,
            id + 1
        )
    };
    let area = |id: i32, zone: i32| {
        format!(
            r#"{{"Id":{id},"NextId":{},"Kind":8,"Objectives":[{{"RequiredCount":1,"TerritoryId":1}}],
                "Area":{{"ZoneId":{zone},"TerritoryId":1,"MinZ":0,"MaxZ":1,"Fence":[]}}}}"#,
            id + 1
        )
    };
    let work = |id: i32, object: i32| {
        format!(
            r#"{{"Id":{id},"NextId":{},"Kind":3,"Objectives":[
                {{"WorkObjectId":{object},"RequiredCount":1}}]}}"#,
            id + 1
        )
    };
    let tasks = [
        visit(1, 1),
        visit(2, 2),
        visit(3, 3),
        area(4, 7005),
        area(5, 2103),
        work(6, 5),
        work(7, 6),
        r#"{"Id":8,"Kind":0}"#.to_owned(),
    ];
    let quests = format!(
        r#"[{{"QuestId":7,"IsMission":true,"Tasks":[{}]}}]"#,
        tasks.join(",")
    );
    write("quests.json", &quests);
    let catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    let quest = catalog.quest(7).unwrap();
    let tasks = quest.tasks().iter();
    let out = tasks.filter(|task| catalog.leads_out(task, &[2103]));
    let out: Vec<_> = out.map(|task| task.id).collect();
    assert_eq!(out, [1, 4, 6]);
}

/// Of the tasks that go back with the dungeon of their quest (`quest/return_tasks.tsv`), those
/// that lead out of it stay.
#[test]
#[ignore = "requires a local GF catalog"]
fn gf_quests_stay_at_the_tasks_outside_their_dungeons() {
    let mut catalog = RuntimeCatalog::load(&gf_catalog()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let mut placed: HashMap<QuestNpc, HashSet<i32>> = HashMap::new();
    for (zone, spawn) in catalog.combat.all_spawns() {
        placed.entry(spawn.npc).or_default().insert(zone);
    }
    let (mut stays, mut astray) = (Vec::new(), Vec::new());
    for quest in catalog.quests.values() {
        let dungeons = tera_assets::quest_dungeons(quest.quest_id);
        for task in quest.tasks() {
            if tera_assets::return_task(quest.quest_id, task.id).is_none() {
                continue;
            }
            let key = (quest.quest_id, task.id);
            if catalog.leads_out(task, dungeons) {
                stays.push(key);
                continue;
            }
            // What goes back has a place in the dungeon, or none that is known.
            let places = task.target_npcs().filter_map(|npc| placed.get(&npc));
            let zones: HashSet<i32> = places.flatten().copied().collect();
            if !zones.is_empty() && !zones.iter().any(|zone| dungeons.contains(zone)) {
                astray.push((key, zones));
            }
        }
    }
    assert!(astray.is_empty(), "{astray:?}");
    stays.sort_unstable();
    let expected: [(i32, &[i32]); 9] = [
        (604, &[5]),
        (901, &[10]),
        (21307, &[2, 3]),
        (46901, &[37]),
        (50502, &[14]),
        (50531, &[2]),
        (200003, &[17, 18, 19, 20, 21, 23, 24, 26, 27]),
        (200202, &[2, 3, 5, 9, 10]),
        (200303, &[2, 23, 24]),
    ];
    let expected = expected.iter();
    let expected: Vec<_> = expected
        .flat_map(|&(quest, tasks)| tasks.iter().map(move |&task| (quest, task)))
        .collect();
    assert_eq!(stays, expected);
}

/// The elite monsters the main story asks for and the bosses that end a dungeon fight with their
/// own patterns. Without any they would go through all their attacks in turn.
#[test]
#[ignore = "requires a local GF catalog"]
fn gf_bosses_of_the_story_and_of_dungeons_have_their_own_patterns() {
    let mut catalog = RuntimeCatalog::load(&gf_catalog()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let missions = catalog.quests.values().filter(|quest| quest.is_mission);
    let hunted = missions
        .flat_map(|quest| &quest.tasks)
        .filter(|task| task.kind() == TaskKind::Kill)
        .flat_map(|task| &task.objectives)
        .flat_map(|goal| goal.targets.iter().copied());
    let last = tera_assets::dungeon_clears().iter().map(|clear| QuestNpc {
        hunting_zone_id: clear.hunting_zone_id,
        template_id: clear.template_id,
    });
    let without: BTreeSet<_> = hunted
        .chain(last)
        .filter(|&npc| {
            catalog.combat.npc(npc).is_some_and(|npc| npc.elite)
                && !catalog.combat.npc_attack_skills(npc).is_empty()
                && catalog.combat.npc_ai(npc, 0).flatten().is_none()
        })
        .map(|npc| (npc.hunting_zone_id, npc.template_id))
        .collect();
    // The skills Harnovog (783, 983, 3018) and Massive Ghilliedhu (451) would choose from are not in
    // the data, the two of 3012 are stones, and Hellen (3109, 3209) shares her attacks with no monster
    // that has a pattern.
    let known = [
        (451, 501),
        (783, 3000),
        (983, 3000),
        (3012, 6001),
        (3012, 6002),
        (3018, 3000),
        (3109, 2000),
        (3209, 2000),
    ];
    assert_eq!(without, BTreeSet::from(known));
}

/// Every quest that GF marks begins for whoever meets its conditions, on the map it opens or on
/// any. What stays away does so for a reason of its own.
#[test]
#[ignore = "requires a local GF catalog"]
fn gf_every_marked_quest_begins_once_its_conditions_hold() {
    let mut catalog = RuntimeCatalog::load(&gf_catalog()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let (mut begun, mut away) = (0, Vec::new());
    for quest in catalog.quests.values().filter(|quest| quest.starts_itself) {
        let who = Applicant {
            level: quest.min_level,
            class: quest.classes.first().copied().unwrap_or(0),
            race: quest.races.first().copied().unwrap_or(0),
            item_level: quest.min_item_level as f32,
        };
        let opened = catalog.opening_quests.values();
        let zone = opened
            .filter(|it| it.quest_id == quest.quest_id)
            .map(|it| it.zone_id)
            .next();
        let before: HashSet<i32> = quest.prerequisites().collect();
        let state = |id: i32| before.contains(&id).then_some(true);
        let quests = catalog.beginning_quests(who, zone.unwrap_or(7005), state);
        if quests.iter().any(|it| it.quest_id == quest.quest_id) {
            begun += 1;
            // Once taken, running or done, it never comes a second time.
            for done in [false, true] {
                let state = |id: i32| (id == quest.quest_id).then_some(done).or(state(id));
                let quests = catalog.beginning_quests(who, zone.unwrap_or(7005), state);
                assert!(quests.iter().all(|it| it.quest_id != quest.quest_id));
            }
            continue;
        }
        let unplayable = quest
            .tasks()
            .iter()
            .any(|task| task.kind() == TaskKind::Unsupported);
        assert!(
            quest.festival
                || unplayable
                || quest.start_area.is_some()
                || quest.requires_explicit_start
                || !catalog.marks_can_come(quest),
            "{}",
            quest.quest_id
        );
        away.push(quest.quest_id);
    }
    away.sort_unstable();
    println!("{begun} begin, {} stay away: {away:?}", away.len());
    assert!(begun > 150, "{begun}");
}
