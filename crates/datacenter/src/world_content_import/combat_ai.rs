// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::Node;

use super::{children, integer, number};
use crate::{
    Compare, NpcAiAction, NpcAiAttack, NpcAiCondition, NpcAiMove, NpcAiNext, NpcAiTrigger,
    NpcAttackSkill, NpcCombatAi, NpcFlee,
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
        let mut expression: String = expression
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        // A parenthesized group of `AND` terms splits into terms with unbalanced parentheses.
        let depth = |text: &str| {
            text.chars().fold(0i32, |depth, ch| match ch {
                '(' => depth + 1,
                ')' => depth - 1,
                _ => depth,
            })
        };
        while depth(&expression) > 0 && expression.starts_with('(') {
            expression.remove(0);
        }
        while depth(&expression) < 0 && expression.ends_with(')') {
            expression.pop();
        }
        // `PcTargetByAggro()` only selects the current target, which the NPC fights anyway.
        if matches!(expression.as_str(), "" | "1" | "PcTargetByAggro()") {
            continue;
        }
        let condition = if let Some(condition) = compared(&expression) {
            condition
        } else if let Some(args) = expression
            .strip_prefix("PcTargetByAreaRandom(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let mut parts = args.split(',');
            NpcAiCondition::TargetInArea {
                direction: parts.next()?.parse().ok()?,
                range: parts.next()?.parse().ok()?,
                min_distance: number(parts.next())?,
                max_distance: number(parts.next())?,
                pick: crate::PICK_RANDOM,
            }
        } else if let Some(ms) = expression.strip_prefix("GetCombatTime()<") {
            NpcAiCondition::CombatTimeBelow(ms.parse().ok()?)
        } else if let Some(ms) = expression.strip_prefix("GetCombatTime()>") {
            NpcAiCondition::CombatTimeAbove(ms.parse().ok()?)
        } else if let Some(ratio) = expression.strip_prefix("GetHpRatio()<") {
            NpcAiCondition::HealthBelow(number(Some(ratio))?)
        } else if let Some(ratio) = expression.strip_prefix("GetHpRatio()>") {
            NpcAiCondition::HealthAbove(number(Some(ratio))?)
        } else if let Some(deg) = expression.strip_prefix("GetTargetDir()>") {
            NpcAiCondition::TargetDirAbove(deg.parse().ok()?)
        } else if let Some(deg) = expression.strip_prefix("GetTargetDir()<") {
            NpcAiCondition::TargetDirBelow(deg.parse().ok()?)
        } else if let Some(args) = expression
            .strip_prefix("IsInSkillAttackRange(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let mut parts = args.split(',');
            let skill_id = parts.next()?.parse::<u32>().ok()?;
            let _ = parts.next()?;
            let rate = parts.next().and_then(|r| number(Some(r))).unwrap_or(1.0);
            NpcAiCondition::InSkillRange(skill_id, rate)
        } else if let Some((call, expected)) = expression
            .strip_prefix("IsPrevAttack(")
            .and_then(|rest| rest.split_once(")=="))
        {
            let (mode, work) = call.split_once(',')?;
            NpcAiCondition::PrevAttack {
                last_only: mode.parse::<i32>().ok()? != 0,
                work: work.parse().ok()?,
                expected: expected.parse::<i32>().ok()? != 0,
            }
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
            let direction = parts.next()?.parse().ok()?;
            let range = parts.next()?.parse().ok()?;
            let skill_id = parts.next()?.parse().ok()?;
            let _min_rate = parts.next()?;
            let max_rate = number(parts.next())?;
            NpcAiCondition::TargetInSector {
                direction,
                range,
                skill_id,
                max_rate,
                pick: parts.next()?.parse().ok()?,
            }
        } else {
            let args = expression
                .strip_prefix("PcTargetByDirection(")?
                .strip_suffix(')')?;
            let mut parts = args.split(',');
            NpcAiCondition::TargetInArea {
                direction: parts.next()?.parse().ok()?,
                range: parts.next()?.parse().ok()?,
                min_distance: number(parts.next())?,
                max_distance: number(parts.next())?,
                pick: parts.next()?.parse().ok()?,
            }
        };
        parsed.push(condition);
    }
    Some(parsed)
}

/// Parses the comparisons of numeric AI queries: `GetTargetDistance()`, `GetTargetHpRatio()`,
/// `IsInAnger()`, `GetDamagedCount(seconds)`, and `GetHpRatio()` with any operator (the strict
/// `<` and `>` keep their own conditions). `expression` has no whitespace.
fn compared(expression: &str) -> Option<NpcAiCondition> {
    let (query, rest) = expression.split_once(')')?;
    let query = format!("{query})");
    // A bare boolean query reads as `== 1`.
    let (compare, value) = match rest {
        "" => (Compare::Equal, 1.0),
        _ => {
            let (compare, value) = Compare::split(rest)?;
            (compare, value.parse::<f64>().ok()?)
        }
    };
    let ratio = value as f32;
    Some(match query.as_str() {
        "GetTargetDistance()" => NpcAiCondition::TargetDistance {
            compare,
            value: ratio,
        },
        "GetTargetHpRatio()" => NpcAiCondition::TargetHealth {
            compare,
            value: ratio,
        },
        "IsInAnger()" => match compare {
            Compare::Equal => NpcAiCondition::InAnger(value != 0.0),
            Compare::NotEqual => NpcAiCondition::InAnger(value == 0.0),
            _ => return None,
        },
        "GetHpRatio()" => match compare {
            Compare::LessOrEqual => NpcAiCondition::HealthBelow(next_up(ratio)),
            Compare::GreaterOrEqual => NpcAiCondition::HealthAbove(next_down(ratio)),
            _ => return None,
        },
        _ => {
            let seconds = query
                .strip_prefix("GetDamagedCount(")?
                .strip_suffix(')')?
                .parse::<u32>()
                .ok()?;
            if value < 0.0 || value.fract() != 0.0 {
                return None;
            }
            NpcAiCondition::DamagedCount {
                seconds: seconds.min(64),
                compare,
                value: value as u32,
            }
        }
    })
}

/// The smallest `f32` above `value`, so `x <= value` reads as `x < next_up(value)`.
fn next_up(value: f32) -> f32 {
    f32::from_bits(if value >= 0.0 {
        value.to_bits() + 1
    } else {
        value.to_bits() - 1
    })
}

/// The largest `f32` below `value`, so `x >= value` reads as `x > next_down(value)`.
fn next_down(value: f32) -> f32 {
    -next_up(-value)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn json(raw: &str) -> serde_json::Value {
        serde_json::to_value(conditions(raw).expect("parsed")).unwrap()
    }

    #[test]
    fn previous_attack_and_grouped_direction_terms_parse() {
        assert_eq!(
            json("IsPrevAttack(1, 231) == 0 AND (GetTargetDir() > -60 AND GetTargetDir() < 60)"),
            serde_json::json!([
                {"prevAttack": {"lastOnly": true, "work": 231, "expected": false}},
                {"targetDirAbove": -60},
                {"targetDirBelow": 60},
            ])
        );
        assert_eq!(
            json("PcTargetByDirectionEx(270, 120, 1108, 1, 1, 0)"),
            serde_json::json!([{"targetInSector":
                {"direction": 270, "range": 120, "skillId": 1108, "maxRate": 1.0, "pick": 0}}])
        );
        assert_eq!(
            json("PcTargetByDirection(1, 360, 125, 1000, 1)"),
            serde_json::json!([{"targetInArea": {"direction": 1, "range": 360,
                "minDistance": 125.0, "maxDistance": 1000.0, "pick": 1}}])
        );
        assert!(conditions("GetUnknownThing() > 3").is_none());
    }

    #[test]
    fn numeric_queries_and_random_selector_parse_with_any_operator() {
        assert_eq!(
            json("GetTargetDistance() >= 250 AND GetTargetHpRatio()<0.5 AND IsInAnger() == 0"),
            serde_json::json!([
                {"targetDistance": {"compare": "greaterOrEqual", "value": 250.0}},
                {"targetHealth": {"compare": "less", "value": 0.5}},
                {"inAnger": false},
            ])
        );
        assert_eq!(
            json("IsInAnger() AND GetDamagedCount(3) > 4"),
            serde_json::json!([
                {"inAnger": true},
                {"damagedCount": {"seconds": 3, "compare": "greater", "value": 4}},
            ])
        );
        assert_eq!(
            json("PcTargetByAreaRandom(1, 360, 0, 2000)"),
            serde_json::json!([{"targetInArea": {"direction": 1, "range": 360,
                "minDistance": 0.0, "maxDistance": 2000.0, "pick": crate::PICK_RANDOM}}])
        );
        // `<=` and `>=` on the NPC's own HP keep the strict conditions, one float step out.
        let [
            NpcAiCondition::HealthBelow(below),
            NpcAiCondition::HealthAbove(above),
        ] = conditions("GetHpRatio() <= 0.2 AND GetHpRatio() >= 0.1").unwrap()[..]
        else {
            panic!("expected HP bounds");
        };
        assert!(0.2 < below && 0.1 > above);
        assert!(conditions("IsInAnger() > 0").is_none());
        assert!(conditions("GetDamagedCount(3) > 1.5").is_none());
    }
}
