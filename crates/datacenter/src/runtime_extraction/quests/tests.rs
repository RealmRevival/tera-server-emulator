// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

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
