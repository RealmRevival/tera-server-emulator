// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::runtime_extraction::combat_skills::tests::{Node as Branch, node, tree};

#[test]
fn work_destination_requires_the_declared_zone_and_a_forward_task_link() {
    let position = QuestPosition {
        zone_id: 7,
        x: 10.0,
        y: 20.0,
        z: 30.0,
    };
    let mut quest = Quest {
        tasks: vec![
            Task {
                id: 1,
                next_id: Some(2),
                kind: Kind::WorkObject,
                objectives: vec![Objective {
                    work_object_id: 23,
                    ..Objective::default()
                }],
                ..Task::default()
            },
            Task {
                id: 2,
                next_id: Some(3),
                ..Task::default()
            },
            Task {
                id: 3,
                position: Some(position),
                ..Task::default()
            },
        ],
        ..Quest::default()
    };
    assert!(quest.work_destination(23, 1..=1, 7) == Some(position));
    assert!(quest.work_destination(23, 1..=1, 8).is_none());
    assert!(quest.work_destination(24, 1..=1, 7).is_none());
    quest.tasks[1].next_id = Some(1);
    assert!(quest.work_destination(23, 1..=1, 7).is_none());
}

#[test]
fn time_limits_ignore_the_unit_after_the_minutes() {
    let texts = ["", "0,0", "0,0분", "0,5", "0,10 분", ",5", ","];
    assert_eq!(texts.map(time_limit), [0, 0, 0, 300, 600, 300, 0]);
}

fn text(name: &'static str, value: &str) -> Branch {
    node(name, &format!("__value__={value}"), Vec::new())
}

fn task(id: i32, kind: &str, next: &str, body: Vec<Branch>) -> Branch {
    let header = node(
        "Header",
        "",
        vec![text("이름", kind), text("다음Task", next)],
    );
    node(
        "Task",
        &format!("id={id}"),
        vec![header, node("Body", "", body)],
    )
}

/// The quests of a document as the catalog stores them.
fn stored(quests: Vec<Branch>) -> HashMap<i32, serde_json::Value> {
    let recipe = node(
        "ItemMix",
        "itemMixId=7 successRate=1 progressTime=5 progressSocial=37",
        vec![
            node("Result", "successItemId=5075 successCount=1", Vec::new()),
            node(
                "Materials",
                "",
                vec![node("Material", "itemId=5076 count=1", Vec::new())],
            ),
        ],
    );
    let groups = [(7022, "[Festival]Faire"), (4, "Valkyon")]
        .map(|(id, name)| node("StoryGroup", &format!("id={id} name={name}"), Vec::new()));
    let mut sheets = quests;
    sheets.extend([
        node(
            "ItemData",
            "",
            vec![node("Item", "id=5077 itemMixId=7", Vec::new())],
        ),
        node("ItemMixData", "", vec![recipe]),
        node(
            "QuestGroupList",
            "",
            vec![node("StoryGroupList", "", groups.into())],
        ),
    ]);
    read(&tree(node("__root__", "", sheets)), &[])
        .unwrap()
        .into_iter()
        .map(|(id, quest)| (id, serde_json::to_value(quest).unwrap()))
        .collect()
}

#[test]
fn conditions_of_a_quest_reach_the_catalog() {
    let quest = |id: i32, group: i32, start: Branch, conditions: Vec<Branch>| {
        let header = vec![
            text("스토리그룹Id", &group.to_string()),
            text(
                "퀘스트종류",
                match id {
                    6359 => "추천일반",
                    201 => "일반",
                    8701 => "중요미션",
                    _ => "일일",
                },
            ),
            node("발생조건", "", vec![start]),
            node("수행조건", "", conditions),
        ];
        let visit = node(
            "방문그룹",
            "",
            vec![node("방문그룹", "", vec![text("NPCId", "9,93")])],
        );
        let tasks = vec![task(1, "방문Task", "", vec![visit])];
        node(
            "Quest",
            &format!("id={id}"),
            vec![node("Header", "", header), node("Tasks", "", tasks)],
        )
    };
    let after = |ids: &[&str]| {
        let entries = ids
            .iter()
            .map(|id| node("선행퀘스트", "", vec![text("퀘스트Id", id)]));
        node("선행퀘스트", "", entries.collect())
    };
    let quests = stored(vec![
        quest(
            6359,
            4,
            text("NPC대화", "63,1107"),
            vec![
                text("최소레벨", "11"),
                text("선행퀘스트논리식", "OR"),
                after(&["599,11", "13,17"]),
            ],
        ),
        quest(
            8701,
            4,
            text("즉시수주", "1"),
            vec![
                text("최소레벨", "50"),
                text("최대레벨", "65"),
                text("최소장비레벨", "412"),
                node("클래스", "", vec![text("Soulless", "적용")]),
                node("종족", "", vec![text("Popori", "적용")]),
            ],
        ),
        quest(
            70211,
            7022,
            text("즉시수주", "1"),
            vec![text("최소레벨", "18")],
        ),
        quest(
            201,
            4,
            text("즉시수주", "0"),
            vec![text("최소레벨", "11"), after(&["99,9999"])],
        ),
    ]);
    let either = &quests[&6359];
    assert_eq!(either["RequiredQuestId"], 1317);
    assert_eq!(either["RequiredQuestIds"], serde_json::json!([59911]));
    assert_eq!(either["AnyPrerequisite"], true);
    assert_eq!(either["MinLevel"], 11);
    let reaper = &quests[&8701];
    assert_eq!(
        (
            &reaper["MinLevel"],
            &reaper["MaxLevel"],
            &reaper["MinItemLevel"]
        ),
        (&50.into(), &65.into(), &412.into())
    );
    assert_eq!(reaper["Classes"], serde_json::json!([8]));
    assert_eq!(reaper["Races"], serde_json::json!([4]));
    assert_eq!(reaper["StartsItself"], true);
    assert!(reaper.get("Festival").is_none());
    assert_eq!(quests[&70211]["Festival"], true);
    let fills = |id: i32| quests[&id].get("FillsJournal").is_some();
    assert_eq!(
        [6359, 201, 8701, 70211].map(fills),
        [true, true, false, false]
    );
    // A prerequisite that cannot exist withdraws the quest; it does not open it to everybody.
    let withdrawn = &quests[&201];
    assert_eq!(withdrawn["RequiredQuestId"], NEVER);
    assert!(withdrawn.get("StartsItself").is_none());
}

#[test]
fn what_a_task_collects_lies_in_the_bag_for_the_delivery() {
    let collect = |item: &str, count: &str| {
        let row = vec![
            text("몬스터Id", "15,22"),
            text("획득아이템Id", item),
            text("목표수량", count),
        ];
        node("수집아이템지정", "", vec![node("수집아이템지정", "", row)])
    };
    let deliver = |item: Branch| {
        vec![
            text("대상NPC지정", "215,1020"),
            node("아이템지정", "", vec![node("아이템지정", "", vec![item])]),
        ]
    };
    let hunt = node(
        "몬스터지정",
        "",
        vec![node("몬스터지정", "", vec![text("몬스터Id", "403,2006")])],
    );
    let tasks = vec![
        task(1, "사냥수집Task", "2", vec![collect("5064", "5")]),
        // No amount is one.
        task(2, "아이템전달Task", "3", deliver(text("아이템Id", "5064"))),
        task(3, "사냥Task", "4", vec![hunt]),
        // The Gula Cipher (5077) turns 5076 into what is asked for.
        task(4, "아이템전달Task", "5", deliver(text("아이템Id", "5075"))),
        task(
            5,
            "조건Task",
            "",
            vec![node(
                "완료조건",
                "",
                vec![node("아이템사용", "", vec![text("아이템Id", "5077")])],
            )],
        ),
    ];
    let quests = stored(vec![node(
        "Quest",
        "id=100",
        vec![node("Header", "", Vec::new()), node("Tasks", "", tasks)],
    )]);
    let tasks = quests[&100]["Tasks"].as_array().unwrap();
    let items = |id: u32, amount: i32| serde_json::json!([{"ItemId":id,"Amount":amount}]);
    assert_eq!(tasks[0]["GrantedItems"], items(5064, 5));
    assert_eq!(tasks[1]["ConsumedItems"], items(5064, 1));
    assert_eq!(tasks[2]["Objectives"][0]["RequiredCount"], 1);
    let craft = &tasks[3]["Crafts"][0];
    assert_eq!(
        (&craft["Tool"], &craft["DurationMs"]),
        (&5077.into(), &5000.into())
    );
    assert_eq!(craft["Materials"], items(5076, 1));
    assert_eq!(craft["Result"], items(5075, 1)[0]);
    // A recipe that has to be used is made, too.
    assert_eq!(tasks[4]["Kind"], Kind::UseItem as u8);
    assert_eq!(tasks[4]["GrantedItems"], items(5075, 1));
}

#[test]
fn a_condition_asks_for_victories_in_a_battleground() {
    let victory = |battleground: &str, count: &str| {
        let row = vec![text("승리횟수", count), text("전장Id", battleground)];
        vec![node("완료조건", "", vec![node("전장승리", "", row)])]
    };
    let quests = stored(vec![node(
        "Quest",
        "id=100",
        vec![
            node("Header", "", Vec::new()),
            node(
                "Tasks",
                "",
                vec![
                    task(1, "조건Task", "2", victory("37", "3")),
                    task(2, "조건Task", "", victory("0", "1")),
                ],
            ),
        ],
    )]);
    let tasks = quests[&100]["Tasks"].as_array().unwrap();
    assert_eq!(tasks[0]["Kind"], Kind::WinBattleground as u8);
    let goal = &tasks[0]["Objectives"][0];
    assert_eq!(goal["BattlegroundId"], 37);
    assert_eq!(goal["RequiredCount"], 3);
    assert_eq!(tasks[1]["Kind"], Kind::Unsupported as u8);
}

#[test]
fn an_item_the_tables_name_several_times_is_given_as_often() {
    // Four traders of quest 3101 give one each at task 9.
    let mut tasks = vec![Task {
        id: 9,
        kind: Kind::VisitNpc,
        ..Task::default()
    }];
    apply_item_effects(3101, &mut tasks, &HashMap::new());
    let [given] = tasks[0].granted_items.as_slice() else {
        panic!("one stack");
    };
    assert_eq!((given.item_id, given.amount), (5084, 4));
}
