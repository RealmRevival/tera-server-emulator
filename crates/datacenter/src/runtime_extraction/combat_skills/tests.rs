// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{
    AreasAt, NpcGift, OwnSide, StringTable, Value, runtime_extraction::abnormalities::abnormalities,
};

fn element(name: u32, attrs: u32, count: u32, children: u32, child_count: u32) -> [u32; 6] {
    [
        name,
        count | child_count << 16,
        attrs << 16,
        0,
        children << 16,
        0,
    ]
}

/// A document of `elements` and `attributes`, which name `names` by number from 1 and hold no
/// string but `text`.
fn document(
    elements: Vec<[u32; 6]>,
    attributes: Vec<[u32; 3]>,
    names: &[&str],
    text: &str,
) -> Document {
    let mut bytes = Vec::new();
    bytes.extend(elements.into_iter().flatten().flat_map(u32::to_le_bytes));
    let attrs_start = bytes.len();
    bytes.extend(attributes.into_iter().flatten().flat_map(u32::to_le_bytes));
    let names_start = bytes.len();
    let mut addresses = Vec::new();
    for name in names {
        let offset = ((bytes.len() - names_start) / 2) as u16;
        addresses.extend([0, 0]);
        addresses.extend(offset.to_le_bytes());
        bytes.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    let addresses_start = bytes.len();
    bytes.extend(addresses);
    let strings_start = bytes.len();
    bytes.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    let strings_end = bytes.len();
    Document {
        bytes,
        version: 1,
        elements: std::iter::once(0..attrs_start).collect(),
        attributes: std::iter::once(attrs_start..names_start).collect(),
        names: StringTable {
            segments: std::iter::once(names_start..addresses_start).collect(),
            addresses: addresses_start..strings_start,
        },
        strings: StringTable {
            segments: std::iter::once(strings_start..strings_end).collect(),
            addresses: 0..0,
        },
    }
}

#[test]
fn wide_circles_and_far_rings_are_kept_and_malformed_ones_are_not() {
    // Outer and inner radius, offset and angle.
    let areas = [
        [20_000.0, 0.0, 0.0, 360.0],
        [55_000.0, 54_000.0, -54_500.0, 0.2],
        [f32::INFINITY, 0.0, 0.0, 360.0],
        [3.0e6, 0.0, 0.0, 360.0],
        [-5.0, 0.0, 0.0, 360.0],
        [0.0, 0.0, 0.0, 360.0],
    ];
    let count = areas.len() as u32;
    let mut elements = vec![
        element(1, 0, 0, 1, 1),
        element(2, 0, 0, 2, 1),
        element(3, 0, 0, 3, 1),
        element(4, 0, 0, 4, count),
    ];
    let mut attributes = Vec::new();
    for area in areas {
        elements.push(element(5, attributes.len() as u32, 5, 0, 0));
        attributes.extend(
            (6..)
                .zip(area)
                .map(|(name, value)| [name | 2 << 16, value.to_bits(), 0]),
        );
        attributes.push([10 | 1 << 16, 1_000, 0]);
    }
    let names = [
        "Skill",
        "TargetingList",
        "Targeting",
        "AreaList",
        "Area",
        "maxRadius",
        "minRadius",
        "offsetDistance",
        "rangeAngle",
        "maxCount",
    ];
    let doc = document(elements, attributes, &names, "");
    // The second area of this skill needs sight.
    let skill = Some((118, 5_000, 4_110));
    let impacts =
        read_impacts(&doc, doc.root().unwrap(), 1.0, 0.0, &|_| None, skill, false).unwrap();
    assert_eq!(impacts.strikes.len(), 1);
    let kept: Vec<_> = impacts.strikes[0]
        .areas
        .iter()
        .map(|area| (area.radius, area.min_radius, area.offset, area.needs_sight))
        .collect();
    assert_eq!(
        kept,
        [
            (20_000.0, 0.0, 0.0, false),
            (55_000.0, 54_000.0, -54_500.0, true)
        ]
    );
    assert_eq!(impacts.strikes[0].areas[0].max_targets, 1_000);
}

#[test]
fn fixed_changes_are_shares_up_to_five_and_go_to_the_side_they_name() {
    // A text is named by its place: "ally" at 0, the changes after it.
    let text = "ally\0-0.3\0-15000.500000\0-5\x000.02";
    let at = |place: u32| place << 16;
    // The type of an area, and its changes.
    let areas: [(bool, &[u32]); 5] = [
        (false, &[5]),
        (false, &[10, 5]),
        (false, &[24]),
        (true, &[27]),
        (false, &[]),
    ];
    let mut elements = vec![
        element(1, 0, 0, 1, 1),
        element(2, 0, 0, 2, 1),
        element(3, 0, 0, 3, 1),
        element(4, 0, 0, 4, areas.len() as u32),
    ];
    let mut attributes = Vec::new();
    let first_effect = 4 + areas.len() as u32;
    let mut first_change = first_effect + areas.len() as u32;
    let mut effects = Vec::new();
    let mut changes = Vec::new();
    for (index, (friendly, values)) in areas.iter().enumerate() {
        let start = attributes.len() as u32;
        attributes.push([8 | 2 << 16, 100.0_f32.to_bits(), 0]);
        if *friendly {
            attributes.push([9 | 3 << 16, at(0), 0]);
        }
        let count = attributes.len() as u32 - start;
        elements.push(element(5, start, count, first_effect + index as u32, 1));
        effects.push(element(6, 0, 0, first_change, values.len() as u32));
        first_change += values.len() as u32;
        for &value in *values {
            changes.push(element(7, attributes.len() as u32, 1, 0, 0));
            attributes.push([10 | 3 << 16, at(value), 0]);
        }
    }
    elements.extend(effects);
    elements.extend(changes);
    let names = [
        "Skill",
        "TargetingList",
        "Targeting",
        "AreaList",
        "Area",
        "Effect",
        "HpDiff",
        "maxRadius",
        "type",
        "value",
    ];
    let doc = document(elements, attributes, &names, text);
    let read =
        |skill| read_impacts(&doc, doc.root().unwrap(), 1.0, 0.0, &|_| None, skill, false).unwrap();
    let impacts = read(Some((9, 502, 1_106)));
    let changes: Vec<_> = impacts.strikes[0]
        .areas
        .iter()
        .map(|area| area.hp_change.map(|change| (change.points, change.share)))
        .collect();
    assert_eq!(
        changes,
        [
            Some((0.0, -0.3)),
            Some((-15_000.5, -0.3)),
            Some((0.0, -5.0)),
            None
        ]
    );
    let healed = impacts.own_side[0];
    assert_eq!(healed.side, crate::combat::OwnSide::Allies);
    assert_eq!(healed.area.hp_change.unwrap().share, 0.02);
    // Some areas count points, small as they are, and others split.
    let first = |skill| read(Some(skill)).strikes[0].areas[0];
    let change = |skill| first(skill).hp_change.unwrap();
    assert_eq!(change((681, 2_101, 1_101)).points, -0.3);
    assert_eq!(change((468, 1_000, 1_304)).share, -0.3);
    assert!(change((3018, 1_000, 1_305)).split);
    // Nothing tells whom this kill is meant for.
    assert_eq!(first((1000, 30_269_000, 1_302)).hp_change, None);
    // Areas keep their place where conditions belong to them.
    assert_eq!(first((468, 1_000, 1_304)).place, None);
    assert_eq!(first((3017, 3_000, 1_309)).place, Some((0, 0)));
    // Player skills do not have them yet.
    assert!(
        read(None).strikes[0]
            .areas
            .iter()
            .all(|area| area.hp_change.is_none())
    );
}

#[test]
fn extracts_all_eligible_npc_attacks_in_order_without_repeating_ids() {
    let skills = [1, 2, 3, 4, 5, 6, 7, 8, 9, 1];
    let mut elements = vec![element(0, 0, 0, 1, 1), element(1, 0, 1, 2, 10)];
    let mut attributes = vec![[6 | 1 << 16, 100, 0]];
    for id in skills {
        elements.push(element(0, attributes.len() as u32, 4, 12, 1));
        attributes.extend([
            [7 | 1 << 16, 42, 0],
            [8 | 1 << 16, id, 0],
            [9 | 3 << 16, 0, 0],
            [11 | 5 << 16, u32::from(id == 3), 0],
        ]);
    }
    elements.extend([
        element(2, 0, 0, 13, 1),
        element(3, 0, 0, 14, 1),
        element(4, 0, 0, 15, 1),
        element(5, attributes.len() as u32, 1, 0, 0),
    ]);
    attributes.push([10 | 1 << 16, 720, 0]);

    let doc = document(
        elements,
        attributes,
        &[
            "SkillData",
            "Action",
            "StageList",
            "Stage",
            "AnimSeq",
            "huntingZoneId",
            "templateId",
            "id",
            "type",
            "duration",
            "breakInvincible",
        ],
        "normal",
    );
    let result = read(&doc).unwrap();
    assert_eq!(result.npcs.len(), 1);
    let group = &result.npcs[0];
    let breaking = |skill: &&NpcAttackSkill| skill.breaks_immunity;
    let breaking: Vec<_> = group.skills.iter().filter(breaking).collect();
    assert_eq!(breaking.len(), 1);
    assert_eq!(breaking[0].skill_id, 3);
    assert_eq!((group.hunting_zone_id, group.template_id), (100, 42));
    assert_eq!(
        group
            .skills
            .iter()
            .map(|skill| skill.skill_id)
            .collect::<Vec<_>>(),
        (1..=9).collect::<Vec<_>>()
    );

    let directory = tempfile::tempdir().unwrap();
    crate::export::write_json(&directory.path().join("npc_skills.json"), &result.npcs).unwrap();
    let coverage = super::super::field_coverage::report(&doc, directory.path()).unwrap();
    let coverage = serde_json::to_value(coverage).unwrap();
    let npc = &coverage["npc_attacks"];
    assert_eq!(npc["catalog_records"], 9);
    assert_eq!(npc["duplicate_source_records"], 1);
    assert_eq!(npc["fields"]["duration_ms"]["source_and_catalog"], 9);
    assert_eq!(npc["fields"]["hit_delay_ms"]["fallback"], 9);
    assert_eq!(npc["fields"]["attack_range"]["fallback"], 9);
    assert_eq!(group.skills[8].duration_ms, 720);
    assert_eq!(group.skills[8].stage_anim_seqs[0][0].duration_ms, 720);
}

/// An element, its attributes (numbers and `true` as such, everything else as text) and its children.
pub(in crate::runtime_extraction) struct Node(&'static str, Vec<(&'static str, String)>, Vec<Node>);

pub(in crate::runtime_extraction) fn node(
    name: &'static str,
    attributes: &str,
    children: Vec<Node>,
) -> Node {
    let attributes: &'static str = attributes.to_string().leak();
    let pairs = attributes.split_whitespace().map(|pair| {
        let (key, value) = pair.split_once('=').unwrap();
        (key, value.to_string())
    });
    Node(name, pairs.collect(), children)
}

/// The document of a tree of elements.
pub(in crate::runtime_extraction) fn tree(root: Node) -> Document {
    fn add(texts: &mut Vec<String>, text: &str) -> usize {
        let known = texts.iter().position(|known| known == text);
        known.unwrap_or_else(|| {
            texts.push(text.to_string());
            texts.len() - 1
        })
    }
    let (mut names, mut texts) = (Vec::new(), Vec::new());
    let (mut elements, mut attributes) = (vec![[0; 6]], Vec::new());
    let mut open = vec![(0, root)];
    while let Some((at, Node(name, pairs, children))) = open.pop() {
        let first = elements.len();
        elements[at] = element(
            add(&mut names, name) as u32 + 1,
            attributes.len() as u32,
            pairs.len() as u32,
            first as u32,
            children.len() as u32,
        );
        for (key, value) in pairs {
            let (kind, raw) = match (value.parse::<i32>(), value.parse::<f32>()) {
                _ if value == "true" => (5, 1),
                (Ok(number), _) => (1, number as u32),
                (_, Ok(number)) => (2, number.to_bits()),
                _ => {
                    let index = add(&mut texts, &value);
                    let before = texts[..index].iter();
                    let offset: usize = before.map(|text| text.encode_utf16().count() + 1).sum();
                    (3, (offset as u32) << 16)
                }
            };
            attributes.push([(add(&mut names, key) as u32 + 1) | kind << 16, raw, 0]);
        }
        elements.extend(children.iter().map(|_| [0; 6]));
        open.extend((first..).zip(children));
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    document(elements, attributes, &names, &texts.join("\0"))
}

#[test]
fn the_reach_of_an_npc_skill_is_what_it_says_and_not_its_area() {
    let skill = |id: u32, attributes: &str, place: &str| {
        let area = node("Area", "type=enemy maxRadius=80", Vec::new());
        let targeting = node(
            "Targeting",
            "time=200",
            vec![node("AreaList", "", vec![area])],
        );
        let sequence = node("AnimSeq", "duration=1000", Vec::new());
        let stages = node("StageList", "", vec![node("Stage", "", vec![sequence])]);
        let children = vec![
            node("Action", "", vec![stages]),
            node("TargetingList", place, vec![targeting]),
        ];
        let attributes = format!("templateId=10 id={id} type=normal totalAtk=10 {attributes}");
        node("Skill", &attributes, children)
    };
    let skills = vec![
        skill(
            1108,
            "attackRange=295 attackRangeMax=400",
            "adjustTargetingPos=toTargetWithGeo",
        ),
        skill(
            1102,
            "attackRange=295 attackRangeMax=295",
            "adjustTargetingPos=toTarget",
        ),
        skill(
            1103,
            "attackRange=295 attackRangeMax=0",
            "adjustTargetingPos=notUse",
        ),
        skill(1104, "", ""),
    ];
    let doc = tree(node(
        "DataCenter",
        "",
        vec![node("SkillData", "huntingZoneId=3", skills)],
    ));
    let result = read(&doc).unwrap();
    let skill = |id: u32| {
        let mut skills = result.npcs[0].skills.iter();
        skills.find(|skill| skill.skill_id == id).unwrap()
    };
    let places = [1108, 1102, 1103, 1104].map(|id| skill(id).areas_at);
    let (target, toward) = (AreasAt::Target, AreasAt::TowardTarget);
    assert_eq!(places, [toward, target, AreasAt::Caster, AreasAt::Caster]);
    let reach = |id: u32| {
        let skill = skill(id);
        let (nearest, farthest) = (skill.attack_range_min, skill.attack_range_max);
        (skill.attack_range, nearest, farthest)
    };
    assert_eq!(reach(1108), (295.0, 250.0, Some(400.0)));
    assert_eq!(reach(1102), (295.0, 0.0, None));
    assert_eq!(reach(1103), (295.0, 0.0, Some(0.0)), "never in reach");
    assert_eq!(reach(1104), (80.0, 0.0, None), "that of its area");
}

#[test]
fn npc_skills_give_to_their_caster_and_its_side() {
    let area = |attributes: &str, ids: &[u32]| {
        let given = ids
            .iter()
            .map(|id| node("AbnormalityOnCommon", &format!("id={id}"), Vec::new()));
        node(
            "Area",
            attributes,
            vec![node("Effect", "", given.collect())],
        )
    };
    let stages = node(
        "Action",
        "",
        vec![node(
            "StageList",
            "",
            vec![node(
                "Stage",
                "",
                vec![node("AnimSeq", "duration=1000", Vec::new())],
            )],
        )],
    );
    let targetings = node(
        "TargetingList",
        "",
        vec![
            node(
                "Targeting",
                "time=200",
                vec![node(
                    "AreaList",
                    "",
                    vec![
                        area("type=enemy maxRadius=300", &[1]),
                        area("type=me maxRadius=0", &[2, 2]),
                        area("type=me maxRadius=0", &[]),
                        area("type=party maxRadius=500", &[3]),
                        area("type=ally maxRadius=500 maxCount=4", &[4]),
                        // Reaches nobody.
                        area("type=allyExceptMe maxRadius=0", &[5]),
                    ],
                )],
            ),
            node(
                "Targeting",
                "time=2500",
                vec![node(
                    "AreaList",
                    "",
                    vec![area("type=allExceptMe maxRadius=900", &[6])],
                )],
            ),
        ],
    );
    let doc = tree(node(
        "DataCenter",
        "",
        vec![node(
            "SkillData",
            "huntingZoneId=782",
            vec![node(
                "Skill",
                "templateId=1031 id=1348 type=normal",
                vec![stages, targetings],
            )],
        )],
    ));
    let result = read(&doc).unwrap();
    let skill = &result.npcs[0].skills[0];
    // It lasts until its last gift.
    assert_eq!(skill.duration_ms, 2_580);
    // Each mention of an abnormality adds a stack. The last targeting ends with a gift, the
    // first keeps the area without one that stands before another.
    let given = |gift: &NpcGift| {
        let ids: Vec<_> = gift
            .abnormalities
            .iter()
            .map(|it| it.abnormality_id)
            .collect();
        (ids, gift.delay_ms, gift.side, gift.party, gift.area.place)
    };
    assert_eq!(
        skill.gifts.iter().map(given).collect::<Vec<_>>(),
        [
            (vec![2, 2], 200, OwnSide::Caster, false, Some((0, 1))),
            (vec![], 200, OwnSide::Caster, false, Some((0, 2))),
            (vec![3], 200, OwnSide::Allies, true, Some((0, 3))),
            (vec![4], 200, OwnSide::Allies, false, Some((0, 4))),
            (vec![6], 2_500, OwnSide::OtherAllies, false, Some((1, 0))),
        ]
    );
    let area = skill.gifts[3].area;
    assert_eq!((area.radius, area.max_targets), (500.0, 4));
}

#[test]
fn a_skill_blocks_when_it_is_held_up_and_when_it_has_super_armor() {
    let skill = |property: &'static str, block: &'static str| {
        let parts = vec![
            node("Property", property, Vec::new()),
            node("Defence", block, Vec::new()),
        ];
        tree(node("Skill", "id=1", parts))
    };
    let blocks = |doc: Document| {
        let defence = player::defence(&doc, doc.root().unwrap()).unwrap();
        defence.map(|it| (it.striking, it.all_direction))
    };
    let held = skill("defence=true", "superArmor=true allDirection=true");
    assert_eq!(blocks(held), Some((false, true)));
    let counter = skill("defence=false", "superArmor=true allDirection=false");
    assert_eq!(blocks(counter), Some((true, false)));
    let punch = skill("defence=false", "superArmor=false allDirection=false");
    assert_eq!(blocks(punch), None);
}

#[test]
fn a_weak_side_is_as_wide_as_the_picture_of_the_client() {
    let effect = |kind: &'static str| node("AbnormalityEffect", kind, Vec::new());
    let doc = tree(node(
        "DataCenter",
        "",
        vec![
            node(
                "Abnormality",
                "",
                vec![
                    node(
                        "Abnormal",
                        "id=1 time=8000",
                        vec![effect("type=357 method=3 value=335")],
                    ),
                    node(
                        "Abnormal",
                        "id=2 time=8000",
                        vec![effect("type=352 method=0 value=1")],
                    ),
                ],
            ),
            node(
                "DirectionalWeakPointEffectData",
                "class=Archer",
                vec![node("EffectCondition", "index=0 range=30", Vec::new())],
            ),
        ],
    ));
    let list = serde_json::to_value(abnormalities(&doc).unwrap()).unwrap();
    let widths = [0, 1].map(|index| list[index]["WeakArc"].as_f64());
    assert_eq!(widths, [Some(30.0), None]);
}

#[test]
fn abnormalities_without_an_effect_keep_their_duration() {
    let doc = tree(node(
        "DataCenter",
        "",
        vec![node(
            "Abnormality",
            "",
            vec![
                // A stun, a mark without any effect, and one without a time limit.
                node(
                    "Abnormal",
                    "id=1 time=3000",
                    vec![node(
                        "AbnormalityEffect",
                        "type=211 method=0 value=0",
                        Vec::new(),
                    )],
                ),
                node("Abnormal", "id=2 time=5000 kind=7", Vec::new()),
                node("Abnormal", "id=3 time=0 infinity=true", Vec::new()),
            ],
        )],
    ));
    let list = serde_json::to_value(abnormalities(&doc).unwrap()).unwrap();
    let durations: Vec<_> = (0..3)
        .map(|index| (&list[index]["Id"], &list[index]["DurationMs"]))
        .map(|(id, ms)| (id.as_i64(), ms.as_i64()))
        .collect();
    assert_eq!(
        durations,
        [
            (Some(1), Some(3_000)),
            (Some(2), Some(5_000)),
            (Some(3), Some(i64::from(i32::MAX)))
        ]
    );
}

#[test]
fn an_action_outlasts_its_animations_until_the_last_targeting() {
    let lasts = |durations: &[i32], endless, targeting| {
        let mut stages = Stages {
            durations_ms: durations.to_vec(),
            endless,
            ..Default::default()
        };
        stages.last_until(targeting);
        stages.durations_ms
    };
    // Poison Trap is laid 334 ms after its animation.
    assert_eq!(lasts(&[2_666], false, 3_000), [3_000]);
    assert_eq!(lasts(&[1_000, 1_533], false, 2_800), [1_000, 1_800]);
    assert_eq!(lasts(&[1_000], false, 400), [1_000]);
    assert_eq!(lasts(&[1_000], true, 3_000), [1_000]);
    assert!(lasts(&[], false, 3_000).is_empty());
}

#[test]
fn skills_without_type_factors_count_both_attacks_once() {
    let factors = |attributes: Vec<(&str, Value)>| {
        type_factors(&Attributes(
            attributes
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect(),
        ))
    };
    assert!(factors(Vec::new()).is_default());
    assert_eq!(
        factors(vec![
            ("physicalFactor", Value::Float(0.8)),
            ("magicalFactor", Value::Integer(0)),
            ("skillDamageType", Value::Text("magical".into())),
        ]),
        TypeFactors {
            physical: 0.8,
            magical: 0.0,
            damage_type: DamageType::Magical,
        }
    );
}

#[test]
fn learn_levels_follow_chains_but_not_projectiles() {
    use super::player::level_links;
    let has = |kind, link| level_links(kind).contains(&link);
    assert!(has("combo", ("", "nextSkill")));
    assert!(has("connect", ("ConnectSkill", "redirectSkill")));
    assert!(has("movingCharge", ("ChargingStageList", "shotSkillId")));
    assert!(has("dash", ("Dash", "dashRedirectSkill")));
    for kind in ["normal", "instance", "projectile", "userslug"] {
        assert!(level_links(kind).is_empty(), "{kind}");
    }
}

#[test]
fn targetings_cost_mp_unless_they_collect_targets_or_follow_a_hit() {
    for method in ["lockOn", "autoLockOn"] {
        let text = format!("{method}\0second_hit");
        let second_hit = method.len() as u32 + 1;
        let (int, string) = (|v: u32| (1, v), |v: u32| (3, v << 16));
        let attribute = |name: u32, (kind, value): (u32, u32)| [name | kind << 16, value, 0];
        // Four targetings: each costs, but the second locks on and the third follows a hit.
        let elements = vec![
            element(1, 0, 0, 1, 1),
            element(2, 0, 0, 2, 4),
            element(3, 0, 1, 6, 1),
            element(3, 1, 1, 7, 1),
            element(3, 2, 1, 8, 1),
            element(3, 3, 2, 9, 1),
            element(4, 5, 1, 0, 0),
            element(4, 5, 1, 0, 0),
            element(4, 5, 1, 0, 0),
            element(4, 5, 1, 0, 0),
        ];
        let attributes = vec![
            attribute(5, int(1_000)),
            attribute(6, string(0)),
            attribute(7, string(second_hit)),
            attribute(5, int(500)),
            attribute(8, int(1_000)),
            attribute(9, int(313)),
        ];
        let names = [
            "Skill",
            "TargetingList",
            "Targeting",
            "Cost",
            "time",
            "method",
            "type",
            "interval",
            "mp",
        ];
        let doc = document(elements, attributes, &names, &text);
        let costs = player::targeting_costs(&doc, doc.root().unwrap(), 1.0).unwrap();
        let costs: Vec<_> = costs
            .iter()
            .map(|cost| (cost.mp, cost.delay_ms, cost.interval_ms))
            .collect();
        assert_eq!(costs, [(313, 1_000, 0), (313, 500, 1_000)]);
        let for_targets = player::lock_mp(&doc, doc.root().unwrap()).unwrap();
        assert_eq!(for_targets, 313);
        // Both let the caster pick the targets of the next skill.
        let clips = AnimationDistances(HashMap::new());
        let attrs = fields(&doc, doc.root().ok()).unwrap();
        let skill = player(&doc, doc.root().unwrap(), &attrs, 10_107, 193_100, &clips).unwrap();
        assert!(skill.locks_on && skill.lock_mp == 313);
    }
}

#[test]
fn a_friendly_second_hit_knows_what_strikes_first() {
    // A strike at 100 ms, then a buff for the others of the party around whom it struck.
    let text = "second_hit\0raidExceptMe";
    let raid = 11;
    let (int, float, string) = (
        |v: u32| (1, v),
        |v: f32| (2, v.to_bits()),
        |v: u32| (3, v << 16),
    );
    let attribute = |name: u32, (kind, value): (u32, u32)| [name | kind << 16, value, 0];
    let elements = vec![
        element(1, 0, 0, 1, 1),
        element(2, 0, 0, 2, 2),
        element(3, 0, 2, 4, 1),
        element(3, 2, 3, 5, 1),
        element(4, 0, 0, 6, 1),
        element(4, 0, 0, 7, 1),
        element(5, 5, 1, 0, 0),
        element(5, 6, 2, 8, 1),
        element(6, 0, 0, 9, 1),
        element(7, 8, 1, 0, 0),
    ];
    let attributes = vec![
        attribute(8, int(1)),
        attribute(9, int(100)),
        attribute(8, int(1)),
        attribute(9, int(40)),
        attribute(10, string(0)),
        attribute(11, float(60.0)),
        attribute(11, float(400.0)),
        attribute(10, string(raid)),
        attribute(8, int(801_500)),
    ];
    let names = [
        "Skill",
        "TargetingList",
        "Targeting",
        "AreaList",
        "Area",
        "Effect",
        "AbnormalityOnCommon",
        "id",
        "time",
        "type",
        "maxRadius",
    ];
    let doc = document(elements, attributes, &names, text);
    let areas = friendly_areas(&doc, doc.root().unwrap(), 1.0, (10_107, 350_110), false).unwrap();
    let [area] = &areas[..] else {
        panic!("{areas:?}")
    };
    assert_eq!(
        (area.targeting_id, area.after_hit, area.delay_ms),
        (1, Some(1), 40)
    );
    assert!(area.others_only && area.side == FriendlySide::Party);
    assert_eq!(area.abnormalities, [801_500]);
    let strikes: Vec<_> = area
        .strikes
        .iter()
        .map(|strike| (strike.delay_ms, strike.locked, strike.area.radius))
        .collect();
    assert_eq!(strikes, [(100, false, 60.0)]);
}

/// The friendly areas of `skill` with one targeting (ID 1, 3,500 ms) and one area of `kind` that
/// has no effect the client knows of.
fn areas_without_effect(kind: &str, skill: (u32, u32)) -> Vec<FriendlyArea> {
    let attribute = |name: u32, kind: u32, value: u32| [name | kind << 16, value, 0];
    let elements = vec![
        element(1, 0, 0, 1, 1),
        element(2, 0, 0, 2, 1),
        element(3, 0, 2, 3, 1),
        element(4, 0, 0, 4, 1),
        element(5, 2, 2, 0, 0),
    ];
    let attributes = vec![
        attribute(6, 1, 1),
        attribute(7, 1, 3_500),
        attribute(8, 3, 0),
        attribute(9, 2, 70.0_f32.to_bits()),
    ];
    let names = [
        "Skill",
        "TargetingList",
        "Targeting",
        "AreaList",
        "Area",
        "id",
        "time",
        "type",
        "maxRadius",
    ];
    let doc = document(elements, attributes, &names, kind);
    friendly_areas(&doc, doc.root().unwrap(), 0.68, skill, false).unwrap()
}

#[test]
fn areas_for_the_dead_and_cleanses_come_from_the_tables() {
    let areas = areas_without_effect("allyOnDeath", (10_107, 120_100));
    let [area] = &areas[..] else {
        panic!("{areas:?}")
    };
    assert_eq!((area.side, area.delay_ms), (FriendlySide::Dead, 5_147));
    assert_eq!(area.area.radius, 70.0);
    let areas = areas_without_effect("ally", (10_107, 100_100));
    assert_eq!(areas.len(), 1);
    assert_eq!(areas[0].side, FriendlySide::Allies);
    // Whether any other skill does something there, the client data does not tell.
    assert!(areas_without_effect("allyOnDeath", (10_107, 30_730)).is_empty());
    assert!(areas_without_effect("ally", (10_107, 30_730)).is_empty());

    assert!(is_player_skill(9_999, 60_410_100), "a scroll");
    assert!(!is_player_skill(9_999, 60_401_100));
}

#[test]
fn the_stages_of_a_charge_share_its_mp() {
    let attribute = |name: u32, kind: u32, value: u32| [name | kind << 16, value, 0];
    let elements = vec![
        element(1, 0, 0, 1, 1),
        element(2, 0, 1, 2, 2),
        element(3, 1, 2, 0, 0),
        element(3, 3, 2, 0, 0),
    ];
    let attributes = vec![
        attribute(4, 1, 1_500),
        attribute(5, 1, 900),
        attribute(6, 2, 0.2_f32.to_bits()),
        attribute(5, 1, 3_200),
        attribute(6, 2, 0.3_f32.to_bits()),
    ];
    let names = [
        "Skill",
        "ChargingStageList",
        "ChargeStage",
        "costTotalMp",
        "duration",
        "costMpRate",
    ];
    let doc = document(elements, attributes, &names, "");
    let read = |started_with| -> Vec<_> {
        let stages = charge_stages(&doc, doc.root().unwrap(), 1.0, started_with).unwrap();
        stages.iter().map(|it| (it.duration_ms, it.mp)).collect()
    };
    assert_eq!(read(0), [(900, 300), (3_200, 450)]);
    // What the start has cost counts for the first stages.
    assert_eq!(read(300), [(900, 0), (3_200, 450)]);
    assert_eq!(read(1_500), [(900, 0), (3_200, 0)]);
}

#[test]
fn the_last_stage_of_a_charge_is_overcharged_in_steps() {
    // Cyclone: five steps of 365 ms fit into 2,000 ms, each for a fifth of 5% of the HP.
    let read = |last: f32, rate: f32| {
        let attribute = |name: u32, kind: u32, value: u32| [name | kind << 16, value, 0];
        let elements = vec![
            element(1, 0, 0, 1, 1),
            element(2, 0, 2, 2, 3),
            element(3, 2, 1, 0, 0),
            element(3, 3, 1, 0, 0),
            element(4, 4, 2, 0, 0),
        ];
        let attributes = vec![
            attribute(5, 2, 0.05_f32.to_bits()),
            attribute(6, 1, 300),
            attribute(7, 2, 650.0_f32.to_bits()),
            attribute(7, 2, last.to_bits()),
            attribute(8, 1, 365),
            attribute(9, 2, 0.2_f32.to_bits()),
        ];
        let names = [
            "Skill",
            "ChargingStageList",
            "ChargeStage",
            "Interval",
            "costTotalHpRate",
            "costTotalMp",
            "duration",
            "time",
            "costHpRate",
        ];
        let doc = document(elements, attributes, &names, "");
        overcharge(&doc, doc.root().unwrap(), rate).unwrap()
    };
    let cyclone = read(2_000.0, 1.0).unwrap();
    assert_eq!((cyclone.interval_ms, cyclone.steps), (365, 5));
    assert!((cyclone.hp_share - 0.01).abs() < 1e-6);
    assert_eq!((cyclone.hp, cyclone.mp), (0, 0));
    // A faster charge has shorter steps, but no more of them.
    let faster = read(2_000.0, 1.25).unwrap();
    assert_eq!((faster.interval_ms, faster.steps), (292, 5));
    assert!(
        read(365.0, 1.0).is_none(),
        "no whole interval before its end"
    );
}

#[test]
fn a_shot_strikes_as_far_as_it_flies_and_goes_through_its_targets() {
    // Fireball: one area without an angle, as far as the bolt flies.
    let read = |kind: &str, atk: f32| {
        let text = format!("{kind}\010.5\05001,21\0enemyOrPvp");
        let at = |part: &str| text.find(part).unwrap() as u32;
        let (int, float, string) = (
            |v: u32| (1, v),
            |v: f32| (2, v.to_bits()),
            |v: u32| (3, v << 16),
        );
        let attribute = |name: u32, (kind, value): (u32, u32)| [name | kind << 16, value, 0];
        let elements = vec![
            element(1, 0, 4, 1, 2),
            element(2, 4, 4, 0, 0),
            element(3, 0, 0, 3, 1),
            element(4, 8, 2, 4, 1),
            element(5, 0, 0, 5, 1),
            element(6, 10, 5, 6, 1),
            element(7, 15, 1, 0, 0),
        ];
        let attributes = vec![
            attribute(8, string(0)),
            attribute(9, string(at("10.5"))),
            attribute(10, string(at("5001"))),
            attribute(11, float(1.25)),
            attribute(12, int(10_100)),
            attribute(13, int(10_100)),
            attribute(14, float(150.0)),
            attribute(15, float(550.0)),
            attribute(16, int(700)),
            attribute(17, int(1)),
            attribute(18, float(0.0)),
            attribute(19, float(465.0)),
            attribute(20, int(1)),
            attribute(21, int(6)),
            attribute(8, string(at("enemyOrPvp"))),
            attribute(22, float(atk)),
        ];
        let names = [
            "Skill",
            "Bullet",
            "TargetingList",
            "Targeting",
            "AreaList",
            "Area",
            "Effect",
            "type",
            "totalAtk",
            "category",
            "timeRate",
            "startSkill",
            "shotSkill",
            "detachTime",
            "flyingDuration",
            "time",
            "id",
            "rangeAngle",
            "maxRadius",
            "maxCount",
            "pierceDepth",
            "atk",
        ];
        let doc = document(elements, attributes, &names, &text);
        let skill = doc.root().unwrap();
        let attrs = fields(&doc, Some(skill)).unwrap();
        let clips = AnimationDistances(HashMap::new());
        player(&doc, skill, &attrs, 10_105, 10_100, &clips).unwrap()
    };
    for kind in ["instance", "combo_instance"] {
        let shot = read(kind, 1.0);
        assert!(!shot.spares_enemies, "{kind}");
        assert_eq!(shot.shot_leaves_ms, Some(120));
        assert_eq!(shot.projectile.unwrap().launch_delay_ms, 120);
        let [strike] = &shot.impacts[..] else {
            panic!("{kind}: {} strikes", shot.impacts.len())
        };
        assert_eq!((strike.delay_ms, strike.power), (560, 10.5));
        let [area] = &strike.areas[..] else {
            panic!("{kind}: {} areas", strike.areas.len())
        };
        assert!(area.is_aimed());
        assert_eq!((area.radius, area.max_targets), (465.0, 6));
    }
    // A stab from behind has such an area too: it strikes whom the cast names. Without power the
    // area only picks a target.
    let stab = read("catchBack", 1.0);
    assert!(stab.impacts[0].areas[0].is_aimed());
    assert_eq!(stab.shot_leaves_ms, None);
    let grip = read("change", 0.0);
    assert!(grip.spares_enemies && grip.impacts.is_empty());
}

#[test]
fn projectiles_fly_as_the_client_data_says_and_strike_whom_they_meet() {
    // One skill with both lists: what a cast sends out, and what a projectile strikes.
    let read = |kind: &str| {
        let text = format!("{kind}\0100\0-65.5\0delayedShot\0followed");
        let at = |part: &str| text.find(part).unwrap() as u32;
        let (int, float, string) = (
            |v: u32| (1, v),
            |v: f32| (2, v.to_bits()),
            |v: u32| (3, v << 16),
        );
        let attribute = |name: u32, (kind, value): (u32, u32)| [name | kind << 16, value, 0];
        let elements = vec![
            element(1, 0, 2, 1, 2),
            element(2, 0, 0, 3, 3),
            element(9, 0, 0, 6, 1),
            element(3, 2, 2, 7, 1),
            element(3, 4, 1, 8, 1),
            element(3, 5, 2, 9, 1),
            element(2, 0, 0, 10, 1),
            element(4, 0, 0, 11, 2),
            element(4, 0, 0, 13, 1),
            element(4, 0, 0, 14, 1),
            element(3, 0, 0, 15, 1),
            element(5, 7, 8, 0, 0),
            element(5, 15, 2, 0, 0),
            element(5, 7, 2, 0, 0),
            element(5, 7, 2, 0, 0),
            element(6, 0, 0, 16, 1),
            element(7, 17, 2, 17, 1),
            element(8, 19, 1, 18, 1),
            element(23, 20, 1, 0, 0),
        ];
        let attributes = vec![
            attribute(10, string(0)),
            attribute(11, string(at("100"))),
            attribute(12, int(1_500)),
            attribute(10, string(at("delayedShot"))),
            attribute(12, int(0)),
            attribute(12, int(900)),
            attribute(10, string(at("followed"))),
            attribute(13, int(31_140)),
            attribute(14, float(1_300.0)),
            attribute(15, int(380)),
            attribute(16, string(at("-65.5"))),
            attribute(17, float(110.0)),
            attribute(18, float(-15.0)),
            attribute(19, (5, 1)),
            attribute(24, (5, 1)),
            attribute(13, int(51_020)),
            attribute(16, string(at("100"))),
            attribute(20, float(0.0)),
            attribute(21, int(20)),
            attribute(22, float(0.25)),
            attribute(13, int(700_502)),
        ];
        let names = [
            "Skill",
            "TargetingList",
            "Targeting",
            "ProjectileSkillList",
            "ProjectileSkill",
            "AreaList",
            "Area",
            "Effect",
            "Projectile",
            "type",
            "totalAtk",
            "time",
            "id",
            "flyingSpeed",
            "flyingDistance",
            "detachDistance",
            "detachAngle",
            "shootAngle",
            "shootForward",
            "maxRadius",
            "maxCount",
            "atk",
            "AbnormalityOnCommon",
            "ignoreGeo",
        ];
        let doc = document(elements, attributes, &names, &text);
        let skill = doc.root().unwrap();
        let attrs = fields(&doc, Some(skill)).unwrap();
        let clips = AnimationDistances(HashMap::new());
        player(&doc, skill, &attrs, 10_106, 31_130, &clips).unwrap()
    };
    let cast = read("normal");
    // One lies where it is put, and how one behaves that follows another is unknown.
    assert_eq!(
        cast.launches,
        [
            crate::SkillLaunch {
                skill_id: 31_140,
                delay_ms: 1_500,
                speed: 1_300.0,
                range: 380.0,
                distance: -65.5,
                angle: 110.0,
                turn: -15.0,
                forward: true,
                ignores_walls: true,
                on_its_own: true,
                ..Default::default()
            },
            crate::SkillLaunch {
                skill_id: 31_140,
                speed: 1_300.0,
                ..Default::default()
            }
        ]
    );
    assert_eq!(cast.placements.len(), 1);
    assert!(cast.impacts.is_empty() && !cast.collides);
    let slug = read("userslug");
    assert!(slug.collides && !slug.spares_enemies && slug.launches.is_empty());
    assert_eq!(slug.impacts[0].power, 25.0);
    assert_eq!(slug.impacts[0].areas[0].max_targets, 20);
    // Ancient Binding slows whom it meets.
    assert_eq!(slug.target_abnormalities[0].abnormality_id, 700_502);
    assert!(cast.target_abnormalities.is_empty());
}

/// An element with its attributes, whole numbers or text, and its children.
pub(in crate::runtime_extraction) struct Tree(
    pub &'static str,
    pub Vec<(&'static str, &'static str)>,
    pub Vec<Tree>,
);

/// A document of whole trees below a root without a name of its own.
pub(in crate::runtime_extraction) fn planted(trees: Vec<Tree>) -> Document {
    fn place<'a>(names: &mut Vec<&'a str>, name: &'a str) -> u32 {
        let found = names.iter().position(|known| *known == name);
        found.unwrap_or_else(|| {
            names.push(name);
            names.len() - 1
        }) as u32
            + 1
    }
    let (mut names, mut text) = (Vec::new(), String::new());
    let (mut elements, mut attributes) = (Vec::new(), Vec::new());
    let mut level = std::collections::VecDeque::from([Tree("Root", Vec::new(), trees)]);
    let mut known = 1;
    while let Some(Tree(name, attrs, children)) = level.pop_front() {
        let start = attributes.len() as u32;
        for (attr, value) in &attrs {
            let name = place(&mut names, attr);
            if let Ok(number) = value.parse::<u32>() {
                attributes.push([name | 1 << 16, number, 0]);
                continue;
            }
            let at = text.encode_utf16().count() as u32;
            attributes.push([name | 3 << 16, at << 16, 0]);
            text += &format!("{value}\0");
        }
        let (count, held) = (attrs.len() as u32, children.len() as u32);
        elements.push(element(place(&mut names, name), start, count, known, held));
        known += held;
        level.extend(children);
    }
    document(elements, attributes, &names, &text)
}

#[test]
fn a_shot_of_a_monster_has_one_strike_and_the_time_its_arrow_leaves() {
    let area = |radius, atk| -> Tree {
        let attrs = vec![
            ("maxRadius", radius),
            ("rangeAngle", "0"),
            ("maxCount", "5"),
        ];
        Tree(
            "Area",
            attrs,
            vec![Tree("Effect", vec![("atk", atk)], vec![])],
        )
    };
    let targeting = |time, areas, launched| -> Tree {
        let own = vec![
            Tree("AreaList", vec![], areas),
            Tree("ProjectileSkillList", vec![], launched),
        ];
        Tree("Targeting", vec![("time", time)], own)
    };
    let launched = Tree("ProjectileSkill", vec![("id", "1307")], vec![]);
    let stage = Tree(
        "Stage",
        vec![],
        vec![Tree("AnimSeq", vec![("duration", "900")], vec![])],
    );
    let own = vec![
        Tree(
            "Action",
            vec![],
            vec![Tree("StageList", vec![], vec![stage])],
        ),
        Tree("Bullet", vec![("detachTime", "150")], vec![]),
        Tree(
            "TargetingList",
            vec![],
            vec![
                targeting("632", vec![area("200", "1"), area("300", "2")], vec![]),
                targeting("800", vec![area("200", "1")], vec![launched]),
            ],
        ),
    ];
    let attrs = vec![
        ("templateId", "9"),
        ("id", "1101"),
        ("type", "instance"),
        ("totalAtk", "100.0"),
        ("attackRange", "250"),
    ];
    let doc = planted(vec![Tree(
        "SkillData",
        vec![("huntingZoneId", "32")],
        vec![Tree("Skill", attrs, own)],
    )]);
    let group = read(&doc).unwrap().npcs.remove(0);
    let shot = &group.skills[0];
    assert_eq!((shot.arrow_ms, shot.attack_range), (Some(150), 250.0));
    assert!(shot.deals_damage() && shot.launches.is_empty());
    let [strike] = &shot.impacts[..] else {
        panic!("{} strikes", shot.impacts.len());
    };
    assert_eq!((strike.delay_ms, strike.power), (632, 100.0));
    assert_eq!((strike.areas.len(), strike.areas[0].radius), (1, 200.0));
}

#[test]
fn a_monster_skill_launches_the_projectiles_its_template_has() {
    fn area() -> Tree {
        Tree(
            "AreaList",
            vec![],
            vec![Tree("Area", vec![("maxRadius", "50")], vec![])],
        )
    }
    let skill = |kind, id, targetings: Vec<Tree>, life| -> Tree {
        let stage = Tree(
            "Stage",
            vec![],
            vec![Tree("AnimSeq", vec![("duration", "900")], vec![])],
        );
        let own = vec![
            Tree(
                "Action",
                vec![],
                vec![Tree("StageList", vec![], vec![stage])],
            ),
            Tree("TargetingList", vec![], targetings),
            Tree("Projectile", vec![("lifeTime", life)], vec![]),
        ];
        let attrs = vec![
            ("templateId", "7020"),
            ("id", id),
            ("type", kind),
            ("totalAtk", "9"),
        ];
        Tree("Skill", attrs, own)
    };
    let shot = |id, speed| -> Tree {
        let attrs = vec![
            ("id", id),
            ("flyingSpeed", speed),
            ("flyingDistance", "600"),
            ("detachDistance", "-30"),
            ("shootAngle", "15"),
        ];
        Tree("ProjectileSkill", attrs, vec![])
    };
    let launching = |shots| -> Tree {
        let own = vec![area(), Tree("ProjectileSkillList", vec![], shots)];
        Tree("Targeting", vec![("time", "400")], own)
    };
    let striking = |attrs| -> Tree { Tree("Targeting", attrs, vec![area()]) };
    let repeats = vec![
        ("time", "0"),
        ("interval", "100"),
        ("until", "300"),
        ("id", "1"),
    ];
    // 5:7020:1304 follows its target and 1307 ends with its first hit as well; nothing launches
    // 1308, and the template has no 1309.
    let skills = vec![
        skill(
            "normal",
            "1101",
            vec![
                launching(vec![
                    shot("1304", "0"),
                    shot("1307", "450"),
                    shot("1309", "9"),
                ]),
                striking(vec![("time", "700")]),
            ],
            "0",
        ),
        skill(
            "chaseEffect",
            "1303",
            vec![launching(vec![shot("1304", "0")])],
            "0",
        ),
        skill("projectile", "1304", vec![striking(repeats)], "3000"),
        skill(
            "projectile",
            "1307",
            vec![striking(vec![("time", "0")])],
            "0",
        ),
        skill(
            "projectile",
            "1308",
            vec![striking(vec![("time", "0")])],
            "0",
        ),
    ];
    let doc = planted(vec![Tree(
        "SkillData",
        vec![("huntingZoneId", "5")],
        skills,
    )]);
    let mut group = read(&doc).unwrap().npcs.remove(0);
    let ids: Vec<_> = group
        .projectiles
        .iter()
        .map(|it| it.skill.skill_id)
        .collect();
    assert_eq!(ids, [1304, 1307]);
    let [first, second] = &group.projectiles[..] else {
        unreachable!()
    };
    assert_eq!((first.life_ms, first.vanishes), (3_000, false));
    assert!(second.vanishes);
    let strike = &first.skill.impacts[0];
    assert_eq!(
        (strike.interval_ms, strike.until_ms, strike.targeting_id),
        (100, 300, 1)
    );
    assert!(strike.areas[0].needs_sight, "a wall shelters from it");

    // The areas of a targeting that launches strike nobody.
    let attack = &group.skills[0];
    let strikes: Vec<_> = attack
        .impacts
        .iter()
        .map(|impact| impact.delay_ms)
        .collect();
    assert_eq!(strikes, [700]);
    assert!(!attack.impacts[0].areas[0].needs_sight);
    let launch = |skill_id, speed, range| crate::NpcLaunch {
        skill_id,
        delay_ms: 400,
        distance: -30.0,
        turn: 15.0,
        speed,
        range,
        homing: true,
        ..Default::default()
    };
    assert_eq!(
        attack.launches,
        [launch(1304, 0.0, 0.0), launch(1307, 450.0, 600.0)]
    );
    // Blasts under the players are for scripts and authored AI alone.
    assert!(attack.deals_damage() && !group.skills[1].deals_damage());

    group.skills.truncate(1);
    let linked = group.linked();
    assert_eq!(linked[0].projectiles.len(), 2);
    assert!(linked[0].projectile(1307).is_some() && linked[0].projectile(1309).is_none());
}

#[test]
fn projectiles_that_launch_others_are_linked_in_any_order() {
    let shot = |id: u32, next: &[u32]| {
        let next: Vec<_> = next
            .iter()
            .map(|id| format!(r#"{{"SkillId":{id}}}"#))
            .collect();
        format!(
            r#"{{"Skill":{{"SkillId":{id},"Launches":[{}]}}}}"#,
            next.join(",")
        )
    };
    let linked = |shots: &[String]| {
        let group = format!(
            r#"{{"HuntingZoneId":1,"TemplateId":1,"Skills":[{{"SkillId":1,"Launches":[{{"SkillId":2}}]}}],
                "Projectiles":[{}]}}"#,
            shots.join(",")
        );
        let group: NpcSkillGroup = serde_json::from_str(&group).unwrap();
        group.linked().remove(0)
    };
    // 2 launches 3, which launches 4 and one the template lacks.
    let chain = [shot(2, &[3]), shot(3, &[4, 9]), shot(4, &[])];
    for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2], [0, 2, 1]] {
        let skill = linked(&order.map(|index| chain[index].clone()));
        let third = skill.projectile(2).unwrap().skill.projectile(3).unwrap();
        assert!(third.skill.projectile(4).is_some(), "{order:?}");
    }
    // A circle comes to an end.
    let circle = linked(&[shot(2, &[3]), shot(3, &[2, 3])]);
    assert!(circle.projectile(2).is_some());
}

#[test]
fn a_delayed_targeting_brings_its_debuffs_after_the_one_with_its_id() {
    // The later one has no area to stand in: its angle is zero.
    let targeting = |time, kind, angle, debuff: Option<&'static str>| -> Tree {
        let debuff = debuff.map(|id| Tree("AbnormalityOnCommon", vec![("id", id)], vec![]));
        let effect = Tree("Effect", vec![("atk", "0.0")], debuff.into_iter().collect());
        let attrs = vec![
            ("type", "enemy"),
            ("maxRadius", "200"),
            ("rangeAngle", angle),
            ("maxCount", "20"),
        ];
        let areas = Tree("AreaList", vec![], vec![Tree("Area", attrs, vec![effect])]);
        let attrs = vec![("time", time), ("id", "1"), ("type", kind)];
        Tree("Targeting", attrs, vec![areas])
    };
    let own = vec![
        Tree(
            "TargetingList",
            vec![],
            vec![
                targeting("0", "none", "360", None),
                targeting("400", "delayed", "0", Some("10155170")),
            ],
        ),
        Tree("Projectile", vec![("lifeTime", "400")], vec![]),
    ];
    let doc = planted(vec![Tree("Skill", vec![("type", "projectile")], own)]);
    let skill = first_child(&doc, Some(doc.root().unwrap()), "Skill").unwrap();
    let attrs = fields(&doc, skill).unwrap();
    let clips = AnimationDistances(HashMap::new());
    let herald = player(&doc, skill.unwrap(), &attrs, 10_813, 210_120, &clips).unwrap();
    let [stun] = &herald.target_abnormalities[..] else {
        panic!("{:?}", herald.target_abnormalities);
    };
    assert_eq!((stun.abnormality_id, stun.delay_ms), (10_155_170, 400));
    assert_eq!(stun.after, Some(1));
    assert_eq!(herald.impacts.len(), 1);
}
