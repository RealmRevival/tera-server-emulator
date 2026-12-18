// SPDX-License-Identifier: AGPL-3.0-only

//! Imports how NPCs weigh and share aggro: the template's `NpcData/Aggro` element, with the
//! sight and sharing values of its `TerritoryData` placements.
//!
//! Like the historical server, a placed NPC uses its placement's `viewRadius`, `viewAngle`,
//! `aggroSendToClanDistance`, `aggroSendToPartyDistance` and `aggroReceiveOnlyInSight` instead
//! of the template's. The
//! runtime has one rule per template, so the placement values apply only when every placement
//! of the template agrees on them; otherwise the template values stay.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    path::Path,
};

use roxmltree::Node;
use serde_json::{Value, json};

use super::{NpcKey, children, files, integer, npc_json, number, xml, xml_text};
use crate::NpcAggroRule;

/// Placement values that override the template's, rounded like the runtime's binary32 values
/// so that placements are compared as the server would use them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Placement {
    view_radius: i64,
    view_angle: i64,
    clan_distance: i64,
    party_distance: i64,
    receive_only_in_sight: bool,
}

fn flag(row: Node, name: &str) -> bool {
    row.attribute(name)
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"))
}

fn float(row: Node, name: &str, fallback: f32) -> f32 {
    number(row.attribute(name)).unwrap_or(fallback)
}

/// Category IDs from a `hateSkillCategoryName` list such as `"21, 31"`.
fn categories(text: Option<&str>) -> Vec<i32> {
    text.unwrap_or_default()
        .split(',')
        .filter_map(|part| part.trim().parse().ok())
        .collect()
}

fn template_rule(aggro: Node) -> NpcAggroRule {
    NpcAggroRule {
        view_radius: float(aggro, "viewRadius", 0.0),
        view_angle: float(aggro, "viewAngle", 360.0),
        sight_weight: float(aggro, "sightRangeAggroWeight", 1.0),
        hate_skill_weight: float(aggro, "hateSkillAggroWeight", 1.0),
        hate_skill_categories: categories(aggro.attribute("hateSkillCategoryName")),
        big_reaction_weight: float(aggro, "bigReactionAggroWeight", 1.0),
        send_stack_rate: float(aggro, "aggroSendStackRate", 0.0),
        send_stack_rate_first: float(aggro, "aggroSendStackRateWhenFirstAttacked", 0.0),
        receive_rate: float(aggro, "aggroReceiveRate", 1.0),
        receive_only_in_sight: flag(aggro, "aggroReceiveOnlyInSight"),
        clan_name: aggro
            .attribute("clanName")
            .unwrap_or_default()
            .trim()
            .to_owned(),
        clan_distance: float(aggro, "aggroSendToClanDistance", 0.0),
        party_distance: float(aggro, "aggroSendToPartyDistance", 0.0),
    }
}

/// Aggro rules for the NPCs in `keys` (the NPCs whose perception was imported), as
/// `npcAggro` rows.
pub(super) fn import(
    directory: &Path,
    shapes: &HashMap<NpcKey, i32>,
    keys: &BTreeSet<NpcKey>,
) -> io::Result<Vec<Value>> {
    let mut templates = BTreeMap::new();
    for (zone, path) in files(directory, "NpcData_")? {
        let source = xml_text(&path)?;
        for row in children(xml(&source, &path)?.root_element(), "Template") {
            let key = (zone, integer(row, "id"));
            if keys.contains(&key)
                && let Some(aggro) = row.children().find(|node| node.has_tag_name("Aggro"))
            {
                templates.entry(key).or_insert_with(|| template_rule(aggro));
            }
        }
    }
    let mut placements = HashMap::<NpcKey, BTreeSet<Placement>>::new();
    for (zone, path) in files(directory, "TerritoryData_")? {
        let source = xml_text(&path)?;
        let doc = xml(&source, &path)?;
        for row in doc.descendants().filter(|row| row.has_tag_name("Npc")) {
            let key = (zone, integer(row, "npcTemplateId"));
            if !templates.contains_key(&key) {
                continue;
            }
            let rounded = |name| float(row, name, 0.0) as i64;
            placements.entry(key).or_default().insert(Placement {
                view_radius: rounded("viewRadius"),
                view_angle: rounded("viewAngle"),
                clan_distance: rounded("aggroSendToClanDistance"),
                party_distance: rounded("aggroSendToPartyDistance"),
                receive_only_in_sight: flag(row, "aggroReceiveOnlyInSight"),
            });
        }
    }
    Ok(templates
        .into_iter()
        .map(|(key, mut rule)| {
            if let Some(set) = placements.get(&key)
                && set.len() == 1
                && let Some(placement) = set.iter().next()
            {
                rule.view_radius = placement.view_radius as f32;
                rule.view_angle = placement.view_angle as f32;
                rule.clan_distance = placement.clan_distance as f32;
                rule.party_distance = placement.party_distance as f32;
                rule.receive_only_in_sight = placement.receive_only_in_sight;
            }
            let shape = shapes.get(&key).copied().unwrap_or_default();
            json!({"npc": npc_json(key), "shapeId": shape, "aggro": rule})
        })
        .collect())
}
