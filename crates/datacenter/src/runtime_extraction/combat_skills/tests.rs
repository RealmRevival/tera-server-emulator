// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{StringTable, Value};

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
    let impacts = read_impacts(&doc, doc.root().unwrap(), 1.0, 0.0, &|_| None, skill).unwrap();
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
    let read = |skill| read_impacts(&doc, doc.root().unwrap(), 1.0, 0.0, &|_| None, skill).unwrap();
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
    let text = "lockOn\0second_hit";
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
        attribute(7, string(7)),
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
    let doc = document(elements, attributes, &names, text);
    let costs = player::targeting_costs(&doc, doc.root().unwrap(), 1.0).unwrap();
    let costs: Vec<_> = costs
        .iter()
        .map(|cost| (cost.mp, cost.delay_ms, cost.interval_ms))
        .collect();
    assert_eq!(costs, [(313, 1_000, 0), (313, 500, 1_000)]);
    let for_targets = player::lock_mp(&doc, doc.root().unwrap()).unwrap();
    assert_eq!(for_targets, 313);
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
    let stages = charge_stages(&doc, doc.root().unwrap(), 1.0).unwrap();
    let stages: Vec<_> = stages.iter().map(|it| (it.duration_ms, it.mp)).collect();
    assert_eq!(stages, [(900, 300), (3_200, 450)]);
}

#[test]
fn a_shot_strikes_as_far_as_it_flies_and_goes_through_its_targets() {
    // Fireball: one area without an angle, as far as the bolt flies.
    let read = |kind: &str| {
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
            attribute(22, float(1.0)),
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
        let shot = read(kind);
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
    // A blow with such an area reaches nobody.
    let blow = read("combo");
    assert!(blow.spares_enemies && blow.impacts.is_empty());
    assert_eq!(blow.shot_leaves_ms, None);
}
