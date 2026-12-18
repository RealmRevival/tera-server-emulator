// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn tera_datacenter_npc(hunting_zone_id: u16, template_id: u32) -> crate::EventNpc {
    crate::EventNpc {
        hunting_zone_id,
        template_id,
    }
}

/// The NPC AI sections the importer writes.
pub(super) struct NpcAiRows {
    pub(super) random_moves: Vec<Value>,
    pub(super) balloons: Vec<Value>,
    pub(super) combat_ai: Vec<Value>,
    pub(super) parties: Vec<Value>,
}

/// Reads each template's peace-state `RandomMove` from its AI (`NpcData@aiid` into
/// `AIData_<zone>`): wandering distance, radius, probabilities and social motions.
pub(super) fn import_npc_ai(directory: &Path, catalog: &RuntimeCatalog) -> io::Result<NpcAiRows> {
    let mut moves = Vec::new();
    let mut balloons = Vec::new();
    let mut fights = Vec::new();
    let mut party_rows = Vec::new();
    for (zone, path) in files(directory, "NpcData_")? {
        let ai_path = directory.join(format!("AIData_{zone}.xml"));
        if !ai_path.exists() {
            continue;
        }
        let ai_text = xml_text(&ai_path)?;
        let ai_doc = xml(&ai_text, &ai_path)?;
        let moves_path = directory.join(format!("ActiveMove_{zone}.xml"));
        let active_moves = if moves_path.exists() {
            let text = xml_text(&moves_path)?;
            combat_ai::active_moves(xml(&text, &moves_path)?.root_element())
        } else {
            HashMap::new()
        };
        let rotations = ["ActiveRotate", ""]
            .iter()
            .map(|folder| {
                directory
                    .join(folder)
                    .join(format!("ActiveRotate_{zone}.xml"))
            })
            .find(|path| path.exists());
        let active_rotations = match rotations {
            Some(path) => {
                let text = xml_text(&path)?;
                combat_ai::active_rotations(xml(&text, &path)?.root_element())
            }
            None => HashMap::new(),
        };
        let spawns_path = directory.join(format!("DynamicSpawn_{zone}.xml"));
        let dynamic_spawns = if spawns_path.exists() {
            let text = xml_text(&spawns_path)?;
            combat_ai::dynamic_spawns(xml(&text, &spawns_path)?.root_element())
        } else {
            HashMap::new()
        };
        let mut peace = HashMap::new();
        let mut peace_balloons = HashMap::new();
        let mut combat = HashMap::new();
        for ai in children(ai_doc.root_element(), "Ai") {
            let ai_id = integer(ai, "id");
            if let Some(profile) = combat_ai::read_with(ai, &active_moves, &active_rotations) {
                combat.insert(ai_id, profile);
            }
            let Some(state) = children(ai, "PeaceState").next() else {
                continue;
            };
            let value = |row: Node, field| {
                row.attribute(field)
                    .and_then(|text| text.trim().parse::<f64>().ok())
                    .filter(|value| value.is_finite())
                    .unwrap_or(0.0)
            };
            let msg_prob = value(state, "msgProb");
            let msg_interval = value(state, "msgInterval");
            if msg_prob > 0.0
                && msg_interval > 0.0
                && let Some(raw) = state.attribute("popupMsg")
            {
                let messages: Vec<i32> = raw
                    .split(',')
                    .filter_map(|part| part.trim().parse::<i32>().ok())
                    .filter(|&id| id > 0)
                    .collect();
                if !messages.is_empty() {
                    peace_balloons.insert(
                        ai_id,
                        json!({
                            "intervalMs": msg_interval as u64,
                            "probability": msg_prob,
                            "messages": messages,
                        }),
                    );
                }
            }
            let Some(random) = children(state, "RandomMove").next() else {
                continue;
            };
            let (move_probability, social_probability) =
                (value(random, "probMove"), value(random, "probSocial"));
            let interval = value(state, "checkInterval");
            if move_probability <= 0.0 && social_probability <= 0.0 || interval <= 0.0 {
                continue;
            }
            let socials: Vec<_> = children(random, "Social")
                .map(|social| integer(social, "motionId"))
                .filter(|&id| id > 0)
                .collect();
            peace.insert(
                ai_id,
                json!({
                    "checkIntervalMs": interval as u64,
                    "moveProbability": move_probability,
                    "socialProbability": social_probability,
                    "minDistance": value(random, "moveMinDistance"),
                    "maxDistance": value(random, "moveMaxDistance"),
                    "radius": value(random, "moveRadius"),
                    "socials": socials,
                }),
            );
        }
        // Territory rows may override the template AI and pin the NPC in peace.
        let mut placed = HashMap::<i32, (HashSet<i32>, bool)>::new();
        // The first party of each template: `memberId` to template, for `DynamicSpawn`, and
        // its boss template, for `NpcTargetHisBoss`.
        let mut parties = HashMap::<i32, HashMap<i32, u32>>::new();
        let mut bosses = HashMap::<i32, u32>::new();
        let territory = directory.join(format!("TerritoryData_{zone}.xml"));
        if territory.exists() {
            let text = xml_text(&territory)?;
            let doc = xml(&text, &territory)?;
            for party in doc.descendants().filter(|row| row.has_tag_name("Party")) {
                let members: HashMap<i32, u32> = children(party, "Npc")
                    .filter_map(|row| {
                        let member = integer(row, "memberId");
                        let template = u32::try_from(integer(row, "npcTemplateId")).ok()?;
                        (member > 0).then_some((member, template))
                    })
                    .collect();
                let boss = integer(party, "bossInstanceId");
                let boss = children(party, "Npc")
                    .find(|row| boss > 0 && integer(*row, "instanceId") == boss)
                    .and_then(|row| u32::try_from(integer(row, "npcTemplateId")).ok());
                for &template in members.values() {
                    parties
                        .entry(template as i32)
                        .or_insert_with(|| members.clone());
                    if let Some(boss) = boss {
                        bosses.entry(template as i32).or_insert(boss);
                    }
                }
            }
            for row in doc.descendants().filter(|row| row.has_tag_name("Npc")) {
                let entry = placed.entry(integer(row, "npcTemplateId")).or_default();
                if let Some(ai) = row.attribute("ai").and_then(|id| id.trim().parse().ok()) {
                    entry.0.insert(ai);
                }
                entry.1 |= row
                    .attribute("peaceStateNoMoving")
                    .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            }
        }
        let source = xml_text(&path)?;
        for row in children(xml(&source, &path)?.root_element(), "Template") {
            let key = (zone, integer(row, "id"));
            let Some(template) = npc(key).and_then(|npc| catalog.combat.npc(npc)) else {
                continue;
            };
            let (ais, pinned) = placed.remove(&key.1).unwrap_or_default();
            let ai = if ais.len() == 1 {
                ais.into_iter().next()
            } else {
                row.attribute("aiid")
                    .and_then(|id| id.trim().parse::<i32>().ok())
            };
            let is_object_npc = row
                .attribute("isObjectNpc")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            if !is_object_npc && let Some(spec) = ai.and_then(|id| peace.get(&id)) {
                let mut entry = spec.clone();
                entry["npc"] = npc_json(key);
                if pinned {
                    entry["moveProbability"] = json!(0.0);
                }
                moves.push(entry);
            }
            // Zero on a placement leaves the template's speech profile in effect.
            let speaker = ai
                .filter(|id| *id != 0)
                .unwrap_or_else(|| integer(row, "aiid"));
            if !is_object_npc && let Some(spec) = peace_balloons.get(&speaker) {
                let mut entry = spec.clone();
                entry["npc"] = npc_json(key);
                balloons.push(entry);
            }
            if let Some(profile) = ai.and_then(|id| combat.get(&id))
                && let Ok(zone_id) = u16::try_from(zone)
                && let Some(profile) = {
                    let mut profile = profile.clone();
                    combat_ai::resolve_spawns(
                        &mut profile,
                        zone_id,
                        &dynamic_spawns,
                        parties.get(&key.1),
                        |npc| catalog.combat.npc(npc.key()).is_some(),
                    );
                    let event_npc = |template: u32| tera_datacenter_npc(zone_id, template);
                    let mut members: Vec<_> = parties
                        .get(&key.1)
                        .map(|members| members.values().copied().map(event_npc).collect())
                        .unwrap_or_default();
                    members.sort_by_key(|npc| npc.template_id);
                    members.dedup();
                    let boss = bosses
                        .get(&key.1)
                        .copied()
                        .filter(|&boss| boss as i32 != key.1)
                        .map(event_npc);
                    if members.len() > 1 || boss.is_some() {
                        let mut entry = serde_json::to_value(crate::NpcParty { members, boss })?;
                        entry["npc"] = npc_json(key);
                        party_rows.push(entry);
                    }
                    combat_ai::compatible(&profile, catalog.combat.npc_attack_skills(template.key))
                }
            {
                let mut entry = serde_json::to_value(profile)?;
                entry["npc"] = npc_json(key);
                fights.push(entry);
            }
        }
    }
    Ok(NpcAiRows {
        random_moves: moves,
        balloons,
        combat_ai: fights,
        parties: party_rows,
    })
}
