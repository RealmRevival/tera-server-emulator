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

#[test]
fn extracts_all_eligible_npc_attacks_in_order_without_repeating_ids() {
    let skills = [1, 2, 3, 4, 5, 6, 7, 8, 9, 1];
    let mut elements = vec![element(0, 0, 0, 1, 1), element(1, 0, 1, 2, 10)];
    let mut attributes = vec![[6 | 1 << 16, 100, 0]];
    for id in skills {
        elements.push(element(0, attributes.len() as u32, 3, 12, 1));
        attributes.extend([
            [7 | 1 << 16, 42, 0],
            [8 | 1 << 16, id, 0],
            [9 | 3 << 16, 0, 0],
        ]);
    }
    elements.extend([
        element(2, 0, 0, 13, 1),
        element(3, 0, 0, 14, 1),
        element(4, 0, 0, 15, 1),
        element(5, attributes.len() as u32, 1, 0, 0),
    ]);
    attributes.push([10 | 1 << 16, 720, 0]);

    let mut bytes = Vec::new();
    bytes.extend(elements.into_iter().flatten().flat_map(u32::to_le_bytes));
    let attrs_start = bytes.len();
    bytes.extend(attributes.into_iter().flatten().flat_map(u32::to_le_bytes));
    let names_start = bytes.len();
    let names = [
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
    ];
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
    bytes.extend("normal\0".encode_utf16().flat_map(u16::to_le_bytes));
    let strings_end = bytes.len();

    let doc = Document {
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
    };
    let result = read(&doc).unwrap();
    assert_eq!(result.npcs.len(), 1);
    let group = &result.npcs[0];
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
