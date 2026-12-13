// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::Node;

use super::{children, integer, number};
use crate::{
    NpcAiAction, NpcAiAttack, NpcAiCondition, NpcAiMove, NpcAiNext, NpcAiTrigger, NpcAttackSkill,
    NpcCombatAi, NpcFlee,
};

/// `activeMove` behavior that runs the flee rule (`MonsterFlee`).
const FLEE_MOVE: i32 = 888;

/// Reads the `ActiveMoveTemplate` of a hunting zone: fixed points (type 0) and points relative
/// to the NPC's facing (type 1). Other move types (keep distance, random) are not modelled.
pub(super) fn active_moves(root: Node<'_, '_>) -> HashMap<i32, NpcAiMove> {
    children(root, "ActiveMove")
        .filter_map(|row| {
            let relative = match integer(row, "type") {
                0 => false,
                1 => true,
                _ => return None,
            };
            let mut parts = row.attribute("pos")?.split(',').map(|part| {
                part.trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|value| value.is_finite())
            });
            let (x, y, z) = (parts.next()??, parts.next()??, parts.next()??);
            (relative || x != 0.0 || y != 0.0)
                .then_some((integer(row, "id"), NpcAiMove { x, y, z, relative }))
        })
        .collect()
}

pub(super) fn read(ai: Node<'_, '_>, moves: &HashMap<i32, NpcAiMove>) -> Option<NpcCombatAi> {
    let state = children(ai, "CombatState").next()?;
    if state.attribute("enable") == Some("false") {
        return None;
    }
    let flee = children(state, "MonsterFlee").next().and_then(|row| {
        let health_ratio = number(row.attribute("hpRate"))?;
        let probability = number(row.attribute("executionRate"))?;
        let distance = number(row.attribute("fleeDistance"))?;
        (health_ratio > 0.0 && probability > 0.0 && distance > 0.0).then_some(NpcFlee {
            health_ratio: health_ratio.min(1.0),
            probability: probability.min(1.0),
            distance,
        })
    });
    let normal_mode = children(state, "PatternList")
        .flat_map(|list| children(list, "Pattern"))
        .find(|row| row.attribute("default") == Some("true"))
        .and_then(|row| children(row, "NormalMode").next());
    let tension = |field: &str| {
        normal_mode
            .and_then(|row| children(row, "Tension").next())
            .map_or(1, |row| integer(row, field))
    };
    let Some(attack) = children(state, "Attack").next() else {
        return flee.map(|flee| NpcCombatAi {
            flee: Some(flee),
            ..Default::default()
        });
    };
    let works: BTreeMap<u32, Node> = children(attack, "WorkList")
        .flat_map(|list| children(list, "Work"))
        .filter_map(|row| Some((u32::try_from(integer(row, "id")).ok()?, row)))
        .collect();
    // Probability and distance rate of each work in the selected tension, in authored order.
    let selected = tension("attackTension");
    let listed: Vec<(u32, f32, Option<f32>)> = children(attack, "TensionList")
        .flat_map(|list| children(list, "Tension"))
        .filter(|row| integer(*row, "id") == selected)
        .flat_map(|row| children(row, "Info"))
        .filter_map(|info| {
            let id = u32::try_from(integer(info, "workId")).ok()?;
            let probability = number(info.attribute("prob")).unwrap_or(0.0).max(0.0);
            Some((id, probability, number(info.attribute("distanceRate"))))
        })
        .collect();
    let triggers = read_triggers(state, normal_mode, tension("shorttermTargetTension"));

    // Works reachable from the tension list, the triggers and `nextAttackId` links.
    let mut order: Vec<u32> = listed
        .iter()
        .filter(|(_, probability, _)| *probability > 0.0)
        .map(|(id, ..)| *id)
        .chain(triggers.iter().map(|trigger| trigger.attack))
        .collect();
    let mut seen = HashSet::new();
    let mut index = 0;
    while index < order.len() {
        let id = order[index];
        index += 1;
        if !seen.insert(id) {
            continue;
        }
        if let Some(next) = works.get(&id).and_then(|work| next_work(*work)) {
            order.push(next.attack);
        }
    }
    order.retain({
        let mut kept = HashSet::new();
        move |id| kept.insert(*id)
    });
    let mut attacks = Vec::new();
    for id in order {
        let Some(&work) = works.get(&id) else {
            continue;
        };
        let Some(action) = parse_behavior(
            work.attribute("normalBehaviorType"),
            integer(work, "normalBehaviorId"),
            flee,
            moves,
        ) else {
            continue;
        };
        let anger_action = parse_behavior(
            work.attribute("angerBehaviorType"),
            integer(work, "angerBehaviorId"),
            flee,
            moves,
        )
        .filter(|&anger| anger != action);
        let entry = listed.iter().find(|(work_id, ..)| *work_id == id);
        let parsed = conditions(work.attribute("preProcess").unwrap_or_default());
        // A work whose conditions the emulator cannot evaluate is never chosen on its own, but
        // a trigger or a previous work may still start it.
        let probability = match (&parsed, entry) {
            (Some(_), Some((_, probability, _))) => probability.min(1.0),
            _ => 0.0,
        };
        let distance_rate = entry
            .and_then(|(_, _, rate)| *rate)
            .or_else(|| number(work.attribute("distanceRate")))
            .unwrap_or(1.0)
            .clamp(0.0, 4.0);
        attacks.push(NpcAiAttack {
            id,
            action,
            anger_action,
            probability,
            distance_rate,
            cooldown_ms: integer(work, "coolTime").max(0) as u32,
            conditions: parsed.unwrap_or_default(),
            next: next_work(work),
        });
    }
    let linked: HashSet<u32> = attacks
        .iter()
        .filter_map(|attack| attack.next.map(|next| next.attack))
        .chain(triggers.iter().map(|trigger| trigger.attack))
        .collect();
    attacks.retain(|attack| attack.probability > 0.0 || linked.contains(&attack.id));
    let profile = NpcCombatAi {
        attacks,
        flee,
        triggers,
    };
    (!profile.attacks.is_empty() || profile.flee.is_some()).then_some(profile)
}

fn parse_behavior(
    kind: Option<&str>,
    behavior: i32,
    flee: Option<NpcFlee>,
    moves: &HashMap<i32, NpcAiMove>,
) -> Option<NpcAiAction> {
    match (kind, behavior) {
        (Some("skill"), 1..) => Some(NpcAiAction::Skill(behavior as u32)),
        (Some("activeMove"), FLEE_MOVE) => flee.map(|flee| NpcAiAction::Flee(flee.distance)),
        (Some("activeMove"), _) => moves.get(&behavior).copied().map(NpcAiAction::Move),
        (Some("dungeonEventGroup"), 1..) => Some(NpcAiAction::Event(behavior as u32)),
        (Some("social"), 1..) => Some(NpcAiAction::Social(behavior as u32)),
        _ => None,
    }
}

fn next_work(work: Node<'_, '_>) -> Option<NpcAiNext> {
    let attack = u32::try_from(integer(work, "nextAttackId")).ok()?;
    let probability = number(work.attribute("nextAttackProb"))?;
    (attack > 0 && probability > 0.0).then_some(NpcAiNext {
        attack,
        probability: probability.min(1.0),
    })
}

/// `ShorttermTarget` works the default pattern's normal mode selects, whose conditions the
/// emulator can evaluate. Target-selection expressions (aggro rank, skill used) are skipped.
fn read_triggers(
    state: Node<'_, '_>,
    normal_mode: Option<Node<'_, '_>>,
    tension_id: i32,
) -> Vec<NpcAiTrigger> {
    let incline = normal_mode
        .and_then(|row| children(row, "Incline").next())
        .and_then(|row| number(row.attribute("shorttermTargetProb")))
        .unwrap_or(0.0);
    if incline <= 0.0 {
        return Vec::new();
    }
    let Some(short_term) = children(state, "ShorttermTarget").next() else {
        return Vec::new();
    };
    let works: HashMap<i32, Node> = children(short_term, "StWorkList")
        .flat_map(|list| children(list, "StWork"))
        .map(|row| (integer(row, "id"), row))
        .collect();
    children(short_term, "StTensionList")
        .flat_map(|list| children(list, "StTension"))
        .filter(|row| integer(*row, "id") == tension_id)
        .flat_map(|row| children(row, "Info"))
        .filter_map(|info| {
            let probability = number(info.attribute("prob")).filter(|p| *p > 0.0)?;
            let work = works.get(&integer(info, "stWorkId"))?;
            let attack = u32::try_from(integer(*work, "immediateAttackId"))
                .ok()
                .filter(|id| *id > 0)?;
            Some(NpcAiTrigger {
                id: u32::try_from(integer(*work, "id")).ok()?,
                attack,
                probability: (probability * incline).min(1.0),
                cooldown_ms: integer(*work, "coolTime").max(0) as u32,
                conditions: conditions(work.attribute("preProcess").unwrap_or_default())?,
            })
        })
        .collect()
}

fn conditions(raw: &str) -> Option<Vec<NpcAiCondition>> {
    let mut parsed = Vec::new();
    for expression in raw.split(" AND ") {
        let expression: String = expression
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        // `PcTargetByAggro()` only selects the current target, which the NPC fights anyway.
        if matches!(expression.as_str(), "" | "1" | "PcTargetByAggro()") {
            continue;
        }
        let condition = if let Some(ms) = expression.strip_prefix("GetCombatTime()<") {
            NpcAiCondition::CombatTimeBelow(ms.parse().ok()?)
        } else if let Some(ms) = expression.strip_prefix("GetCombatTime()>") {
            NpcAiCondition::CombatTimeAbove(ms.parse().ok()?)
        } else if let Some(ratio) = expression.strip_prefix("GetHpRatio()<") {
            NpcAiCondition::HealthBelow(number(Some(ratio))?)
        } else if let Some(ratio) = expression.strip_prefix("GetHpRatio()>") {
            NpcAiCondition::HealthAbove(number(Some(ratio))?)
        } else if let Some(deg) = expression.strip_prefix("GetTargetDir()>") {
            NpcAiCondition::TargetAngleBetween(number(Some(deg))?, 360.0)
        } else if let Some(deg) = expression.strip_prefix("GetTargetDir()<") {
            NpcAiCondition::TargetAngleBetween(0.0, number(Some(deg))?)
        } else if let Some(args) = expression
            .strip_prefix("IsInSkillAttackRange(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let mut parts = args.split(',');
            let skill_id = parts.next()?.parse::<u32>().ok()?;
            let _ = parts.next()?;
            let rate = parts.next().and_then(|r| number(Some(r))).unwrap_or(1.0);
            NpcAiCondition::InSkillRange(skill_id, rate)
        } else if expression.contains("GetTargetClass()==") {
            let classes: Option<Vec<i32>> = expression
                .split("OR")
                .map(|part| part.strip_prefix("GetTargetClass()==")?.parse::<i32>().ok())
                .collect();
            let classes = classes?;
            if classes.is_empty() {
                return None;
            }
            NpcAiCondition::TargetClassIn(classes)
        } else if let Some(args) = expression
            .strip_prefix("PcTargetByDirectionEx(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let mut parts = args.split(',');
            let center = number(parts.next())?;
            let spread = number(parts.next())?;
            let min = (center - spread * 0.5).clamp(0.0, 360.0);
            let max = (center + spread * 0.5).clamp(0.0, 360.0);
            NpcAiCondition::TargetAngleBetween(min, max)
        } else {
            let radius = expression
                .strip_prefix("PcTargetByDirection(360,360,1,")?
                .strip_suffix(",0)")?;
            NpcAiCondition::TargetWithin(number(Some(radius))?)
        };
        parsed.push(condition);
    }
    Some(parsed)
}

/// Keeps the works the NPC can play with its GF skills. A removed work is skipped over: links
/// to it continue with the work it would have led to.
pub(super) fn compatible(ai: &NpcCombatAi, skills: &[NpcAttackSkill]) -> Option<NpcCombatAi> {
    let action_playable = |action: NpcAiAction| match action {
        NpcAiAction::Skill(id) => skills.iter().any(|skill| skill.skill_id == id),
        NpcAiAction::Flee(_)
        | NpcAiAction::Move(_)
        | NpcAiAction::Event(_)
        | NpcAiAction::Social(_) => true,
    };
    let playable = |attack: &NpcAiAttack| action_playable(attack.action);
    let removed: HashMap<u32, Option<NpcAiNext>> = ai
        .attacks
        .iter()
        .filter(|attack| !playable(attack))
        .map(|attack| (attack.id, attack.next))
        .collect();
    let resolve = |mut id: u32| {
        for _ in 0..=removed.len() {
            match removed.get(&id) {
                None => return Some(id),
                Some(next) => id = next.as_ref()?.attack,
            }
        }
        None
    };
    let mut profile = ai.clone();
    profile.attacks.retain(playable);
    for attack in &mut profile.attacks {
        if attack.anger_action.is_some_and(|a| !action_playable(a)) {
            attack.anger_action = None;
        }
        attack.next = attack.next.and_then(|next| {
            Some(NpcAiNext {
                attack: resolve(next.attack)?,
                ..next
            })
        });
    }
    profile.triggers.retain_mut(|trigger| {
        resolve(trigger.attack).is_some_and(|attack| {
            trigger.attack = attack;
            true
        })
    });
    // Keep the existing attack selection if no compatible damage work survived import.
    let has_attack = profile.attacks.iter().any(|attack| {
        matches!(attack.action, NpcAiAction::Skill(id) if skills.iter().any(|s| s.skill_id == id && s.hits()))
    });
    if !has_attack {
        profile.attacks.clear();
        profile.triggers.clear();
    }
    (has_attack || profile.flee.is_some()).then_some(profile)
}
