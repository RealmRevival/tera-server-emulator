// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use roxmltree::Node;

use super::{children, integer, number};
use crate::{
    CategoryUse, Compare, NpcAiAction, NpcAiAttack, NpcAiCondition, NpcAiMove, NpcAiNext,
    NpcAiPhase, NpcAiSpawn, NpcAiSpawnMember, NpcAiTrigger, NpcAiTriggerWeight, NpcAiWeight,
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

/// Reads `ActiveRotate_<zone>.xml`: the turns of each rotate template.
pub(super) fn active_rotations(root: Node<'_, '_>) -> HashMap<i32, Vec<crate::NpcAiTurn>> {
    children(root, "ActiveRotate")
        .filter_map(|template| {
            let turns: Vec<_> = children(template, "ActiveRotateElm")
                .filter_map(|row| {
                    let kind = match row.attribute("type")?.trim() {
                        "left" => crate::TurnKind::Left,
                        "right" => crate::TurnKind::Right,
                        "toTarget" => crate::TurnKind::ToTarget,
                        "toSpawnPos" => crate::TurnKind::ToSpawn,
                        _ => return None,
                    };
                    Some(crate::NpcAiTurn {
                        kind,
                        angle: number(row.attribute("rotateAngle")).unwrap_or(0.0),
                        speed: number(row.attribute("rotateSpeed")).unwrap_or(1.0),
                    })
                })
                .collect();
            (!turns.is_empty()).then(|| (integer(template, "id"), turns))
        })
        .collect()
}

#[cfg(test)]
pub(super) fn read(ai: Node<'_, '_>, moves: &HashMap<i32, NpcAiMove>) -> Option<NpcCombatAi> {
    read_with(ai, moves, &HashMap::new())
}

pub(super) fn read_with(
    ai: Node<'_, '_>,
    moves: &HashMap<i32, NpcAiMove>,
    rotations: &HashMap<i32, Vec<crate::NpcAiTurn>>,
) -> Option<NpcCombatAi> {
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
    let mut patterns = patterns(state);
    // Without a pattern list the first tensions apply, as the historical default.
    if patterns.is_empty() {
        patterns.push(Pattern {
            list: 1,
            default: true,
            min_health: 0.0,
            max_health: 1.0,
            attack: 1,
            short_term: 1,
            incline: 0.0,
        });
    }
    // The default pattern of the first list keeps the works' and triggers' own probabilities.
    let default = patterns
        .iter()
        .find(|pattern| pattern.default)
        .or(patterns.first());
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
    let tensions = attack_tensions(attack);
    let listed: &[(u32, f32, Option<f32>)] = default
        .and_then(|pattern| tensions.get(&pattern.attack))
        .map_or(&[], Vec::as_slice);
    let short_term = ShortTerm::read(state);
    let trigger_weights = |pattern: &Pattern| -> Vec<(u32, f32)> {
        if pattern.incline <= 0.0 {
            return Vec::new();
        }
        short_term
            .tensions
            .get(&pattern.short_term)
            .into_iter()
            .flatten()
            .filter_map(|&(id, probability)| {
                short_term
                    .works
                    .contains_key(&id)
                    .then_some((id, (probability * pattern.incline).min(1.0)))
            })
            .filter(|(_, probability)| *probability > 0.0)
            .collect()
    };
    let default_triggers: HashMap<u32, f32> = default
        .map(&trigger_weights)
        .unwrap_or_default()
        .into_iter()
        .collect();
    // Every trigger some pattern can fire, the default pattern's first and in authored order,
    // with the default pattern's probability.
    let mut trigger_ids: Vec<u32> = default
        .into_iter()
        .chain(&patterns)
        .flat_map(&trigger_weights)
        .map(|(id, _)| id)
        .collect();
    trigger_ids.retain({
        let mut kept = HashSet::new();
        move |id| kept.insert(*id)
    });
    let triggers: Vec<NpcAiTrigger> = trigger_ids
        .iter()
        .filter_map(|id| {
            let work = short_term.works.get(id)?;
            Some(NpcAiTrigger {
                probability: default_triggers.get(id).copied().unwrap_or(0.0),
                ..work.clone()
            })
        })
        .collect();

    // Works reachable from any pattern's tension, the triggers and `nextAttackId` links.
    let mut order: Vec<u32> = listed
        .iter()
        .chain(
            patterns
                .iter()
                .filter_map(|pattern| tensions.get(&pattern.attack))
                .flatten(),
        )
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
    let mut readable = HashSet::new();
    for id in order {
        let Some(&work) = works.get(&id) else {
            continue;
        };
        let Some(action) = parse_behavior(
            work.attribute("normalBehaviorType"),
            integer(work, "normalBehaviorId"),
            flee,
            moves,
            rotations,
        ) else {
            continue;
        };
        let anger_action = parse_behavior(
            work.attribute("angerBehaviorType"),
            integer(work, "angerBehaviorId"),
            flee,
            moves,
            rotations,
        )
        .filter(|&anger| anger != action);
        let entry = listed.iter().find(|(work_id, ..)| *work_id == id);
        let parsed = conditions(work.attribute("preProcess").unwrap_or_default());
        if parsed.is_some() {
            readable.insert(id);
        }
        // A work whose conditions the emulator cannot evaluate is never chosen on its own, but
        // a trigger or a previous work may still start it.
        let probability = match (&parsed, entry) {
            (Some(_), Some((_, probability, _))) => probability.min(1.0),
            _ => 0.0,
        };
        attacks.push(NpcAiAttack {
            id,
            action,
            anger_action,
            probability,
            distance_rate: distance_rate(work, entry.and_then(|(_, _, rate)| *rate)),
            cooldown_ms: integer(work, "coolTime").max(0) as u32,
            conditions: parsed.unwrap_or_default(),
            next: next_work(work),
        });
    }
    // Pattern weights, when the AI has more than its default pattern.
    let phases: Vec<NpcAiPhase> = if patterns.len() > 1 {
        patterns
            .iter()
            .map(|pattern| NpcAiPhase {
                list: pattern.list,
                default: pattern.default,
                min_health: pattern.min_health,
                max_health: pattern.max_health,
                works: tensions
                    .get(&pattern.attack)
                    .into_iter()
                    .flatten()
                    .filter(|(id, probability, _)| *probability > 0.0 && readable.contains(id))
                    .filter_map(|&(id, probability, rate)| {
                        Some(NpcAiWeight {
                            work: id,
                            probability: probability.min(1.0),
                            distance_rate: distance_rate(*works.get(&id)?, rate),
                        })
                    })
                    .collect(),
                triggers: trigger_weights(pattern)
                    .into_iter()
                    .map(|(trigger, probability)| NpcAiTriggerWeight {
                        trigger,
                        probability,
                    })
                    .collect(),
            })
            .collect()
    } else {
        Vec::new()
    };
    let linked: HashSet<u32> = attacks
        .iter()
        .filter_map(|attack| attack.next.map(|next| next.attack))
        .chain(triggers.iter().map(|trigger| trigger.attack))
        .chain(
            phases
                .iter()
                .flat_map(|phase| phase.works.iter().map(|weight| weight.work)),
        )
        .collect();
    attacks.retain(|attack| attack.probability > 0.0 || linked.contains(&attack.id));
    let mut used: Vec<u32> = attacks
        .iter()
        .flat_map(|attack| [Some(attack.action), attack.anger_action])
        .filter_map(|action| match action {
            Some(NpcAiAction::Rotate(id)) => Some(id),
            _ => None,
        })
        .collect();
    used.sort_unstable();
    used.dedup();
    let profile = NpcCombatAi {
        attacks,
        flee,
        triggers,
        phases,
        rotations: used
            .into_iter()
            .filter_map(|id| {
                Some(crate::NpcAiRotation {
                    id,
                    turns: rotations.get(&(id as i32))?.clone(),
                })
            })
            .collect(),
        ..NpcCombatAi::default()
    };
    (!profile.attacks.is_empty() || profile.flee.is_some()).then_some(profile)
}

/// A work's distance rate: the tension's, else the work's own, within `0..=4`.
fn distance_rate(work: Node<'_, '_>, tension: Option<f32>) -> f32 {
    tension
        .or_else(|| number(work.attribute("distanceRate")))
        .unwrap_or(1.0)
        .clamp(0.0, 4.0)
}

/// A `PatternList/Pattern` row: its list, HP range and normal-mode tensions.
struct Pattern {
    list: u32,
    default: bool,
    min_health: f32,
    max_health: f32,
    attack: i32,
    short_term: i32,
    incline: f32,
}

fn patterns(state: Node<'_, '_>) -> Vec<Pattern> {
    children(state, "PatternList")
        .flat_map(|list| {
            let id = u32::try_from(integer(list, "id")).unwrap_or(1);
            children(list, "Pattern").map(move |row| {
                let normal = children(row, "NormalMode").next();
                let tension = |field: &str| {
                    normal
                        .and_then(|mode| children(mode, "Tension").next())
                        .map_or(1, |tension| integer(tension, field))
                };
                Pattern {
                    list: id,
                    default: row.attribute("default") == Some("true"),
                    min_health: number(row.attribute("minHpRatio"))
                        .unwrap_or(0.0)
                        .clamp(0.0, 1.0),
                    max_health: number(row.attribute("maxHpRatio"))
                        .unwrap_or(1.0)
                        .clamp(0.0, 1.0),
                    attack: tension("attackTension"),
                    short_term: tension("shorttermTargetTension"),
                    incline: normal
                        .and_then(|mode| children(mode, "Incline").next())
                        .and_then(|incline| number(incline.attribute("shorttermTargetProb")))
                        .unwrap_or(0.0),
                }
            })
        })
        .collect()
}

/// `(work, probability, distance rate)` of each attack tension, in authored order.
fn attack_tensions(attack: Node<'_, '_>) -> HashMap<i32, Vec<(u32, f32, Option<f32>)>> {
    let mut tensions: HashMap<i32, Vec<_>> = HashMap::new();
    for tension in children(attack, "TensionList").flat_map(|list| children(list, "Tension")) {
        let rows = tensions.entry(integer(tension, "id")).or_default();
        rows.extend(children(tension, "Info").filter_map(|info| {
            let id = u32::try_from(integer(info, "workId")).ok()?;
            let probability = number(info.attribute("prob")).unwrap_or(0.0).max(0.0);
            Some((id, probability, number(info.attribute("distanceRate"))))
        }));
    }
    tensions
}

/// The `ShorttermTarget` works whose conditions the emulator can evaluate, and the
/// `(work, probability)` rows of each short-term tension.
struct ShortTerm {
    works: HashMap<u32, NpcAiTrigger>,
    tensions: HashMap<i32, Vec<(u32, f32)>>,
}

impl ShortTerm {
    fn read(state: Node<'_, '_>) -> Self {
        let Some(short_term) = children(state, "ShorttermTarget").next() else {
            return Self {
                works: HashMap::new(),
                tensions: HashMap::new(),
            };
        };
        let works = children(short_term, "StWorkList")
            .flat_map(|list| children(list, "StWork"))
            .filter_map(|work| {
                let attack = u32::try_from(integer(work, "immediateAttackId"))
                    .ok()
                    .filter(|id| *id > 0)?;
                let id = u32::try_from(integer(work, "id")).ok()?;
                Some((
                    id,
                    NpcAiTrigger {
                        id,
                        attack,
                        probability: 0.0,
                        cooldown_ms: integer(work, "coolTime").max(0) as u32,
                        conditions: conditions(work.attribute("preProcess").unwrap_or_default())?,
                    },
                ))
            })
            .collect();
        let mut tensions: HashMap<i32, Vec<(u32, f32)>> = HashMap::new();
        for tension in
            children(short_term, "StTensionList").flat_map(|list| children(list, "StTension"))
        {
            let rows = tensions.entry(integer(tension, "id")).or_default();
            rows.extend(children(tension, "Info").filter_map(|info| {
                let probability = number(info.attribute("prob")).filter(|p| *p > 0.0)?;
                Some((u32::try_from(integer(info, "stWorkId")).ok()?, probability))
            }));
        }
        Self { works, tensions }
    }
}

fn parse_behavior(
    kind: Option<&str>,
    behavior: i32,
    flee: Option<NpcFlee>,
    moves: &HashMap<i32, NpcAiMove>,
    rotations: &HashMap<i32, Vec<crate::NpcAiTurn>>,
) -> Option<NpcAiAction> {
    match (kind, behavior) {
        (Some("activeRotate"), 1..) if rotations.contains_key(&behavior) => {
            Some(NpcAiAction::Rotate(behavior as u32))
        }
        (Some("skill"), 1..) => Some(NpcAiAction::Skill(behavior as u32)),
        (Some("activeMove"), FLEE_MOVE) => flee.map(|flee| NpcAiAction::Flee(flee.distance)),
        (Some("activeMove"), _) => moves.get(&behavior).copied().map(NpcAiAction::Move),
        (Some("dungeonEventGroup"), 1..) => Some(NpcAiAction::Event(behavior as u32)),
        (Some("social"), 1..) => Some(NpcAiAction::Social(behavior as u32)),
        (Some("dynamicSpawn"), 1..) => Some(NpcAiAction::Spawn(behavior as u32)),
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

/// Parses a `preProcess` expression: terms joined by `AND` and `OR` (`AND` binds tighter),
/// with parentheses. `None` when any term is unsupported, so the work is left out.
fn conditions(raw: &str) -> Option<Vec<NpcAiCondition>> {
    let text: String = raw.chars().filter(|ch| !ch.is_whitespace()).collect();
    any_of(&text.replace("&&", "AND").replace("||", "OR"))
}

/// `a OR b OR ...`: one alternative is inlined, several become [`NpcAiCondition::Any`].
fn any_of(text: &str) -> Option<Vec<NpcAiCondition>> {
    let alternatives = split_top(text, "OR")?;
    if alternatives.len() == 1 {
        return all_of(alternatives[0]);
    }
    let parsed: Option<Vec<_>> = alternatives.into_iter().map(all_of).collect();
    Some(vec![NpcAiCondition::Any(parsed?)])
}

/// `a AND b AND ...`; a parenthesized term is a nested expression.
fn all_of(text: &str) -> Option<Vec<NpcAiCondition>> {
    let mut parsed = Vec::new();
    for term in split_top(text, "AND")? {
        let term = unwrap_parens(term);
        if split_top(term, "OR")?.len() > 1 || split_top(term, "AND")?.len() > 1 {
            parsed.extend(any_of(term)?);
        } else if let Some(condition) = term_condition(term)? {
            parsed.push(condition);
        }
    }
    Some(parsed)
}

/// Splits `text` at `keyword` outside parentheses. `None` for unbalanced parentheses.
fn split_top<'a>(text: &'a str, keyword: &str) -> Option<Vec<&'a str>> {
    let bytes = text.as_bytes();
    let (mut parts, mut depth, mut start, mut index) = (Vec::new(), 0i32, 0, 0);
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ if depth == 0 && text[index..].starts_with(keyword) => {
                parts.push(&text[start..index]);
                index += keyword.len();
                start = index;
                continue;
            }
            _ => {}
        }
        if depth < 0 {
            return None;
        }
        index += 1;
    }
    (depth == 0).then(|| {
        parts.push(&text[start..]);
        parts
    })
}

/// Removes parentheses that enclose the whole term.
fn unwrap_parens(mut term: &str) -> &str {
    while term.starts_with('(') && closing_paren(term) == Some(term.len() - 1) {
        term = &term[1..term.len() - 1];
    }
    term
}

/// Index of the parenthesis that closes the one opening `term`.
fn closing_paren(term: &str) -> Option<usize> {
    let mut depth = 0;
    for (index, byte) in term.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// One term: `Some(None)` for a term that always holds, `None` for an unsupported term.
fn term_condition(term: &str) -> Option<Option<NpcAiCondition>> {
    if term.is_empty() || term.parse::<f64>().is_ok_and(|value| value == 1.0) {
        return Some(None);
    }
    let (call, rest) = term.split_once(')')?;
    let (name, args) = call.split_once('(')?;
    let args: Vec<&str> = if args.is_empty() {
        Vec::new()
    } else {
        args.split(',').collect()
    };
    let int = |index: usize| args.get(index)?.parse::<i32>().ok();
    let id = |index: usize| u32::try_from(int(index)?).ok();
    let float = |index: usize| number(args.get(index).copied());
    // A boolean query or a selector: bare, `== 0/1` or `!= 0/1`. A selector holds when it
    // found a player; `== 0` asks that none qualifies, which keeps the target.
    let flag = match rest {
        "" | "==1" | "!=0" | ">0" | ">=1" => Some(true),
        "==0" | "!=1" => Some(false),
        _ => None,
    };
    let selector = |condition: Option<NpcAiCondition>| -> Option<Option<NpcAiCondition>> {
        let condition = condition?;
        Some(Some(if flag? {
            condition
        } else {
            NpcAiCondition::NoTarget(Box::new(condition))
        }))
    };
    let area = |pick: Option<u8>, health: Option<[f32; 2]>, abnormality: Option<u32>| {
        Some(NpcAiCondition::TargetInArea {
            direction: int(0)?,
            range: int(1)?,
            min_distance: float(2)?,
            max_distance: float(3)?,
            pick: pick?,
            health,
            abnormality,
            skill_category: None,
            without_abnormality: None,
            min_stacks: None,
        })
    };
    let with_category =
        |condition: Option<NpcAiCondition>, used: Option<CategoryUse>| match (condition?, used?) {
            (
                NpcAiCondition::TargetInArea {
                    direction,
                    range,
                    min_distance,
                    max_distance,
                    pick,
                    health,
                    abnormality,
                    ..
                },
                used,
            ) => Some(NpcAiCondition::TargetInArea {
                direction,
                range,
                min_distance,
                max_distance,
                pick,
                health,
                abnormality,
                skill_category: Some(used),
                without_abnormality: None,
                min_stacks: None,
            }),
            _ => None,
        };
    match (name, args.len()) {
        // `PcTargetByAggro()` only selects the current target, which the NPC fights anyway.
        ("PcTargetByAggro", 0) if flag == Some(true) => Some(None),
        ("PcTargetByDirection", 5) => {
            selector(area(int(4).and_then(|p| u8::try_from(p).ok()), None, None))
        }
        ("PcTargetByAreaRandom", 4) => selector(area(Some(crate::PICK_RANDOM), None, None)),
        ("PcTargetByHp", 7) => {
            let pick = int(6)
                .and_then(|p| u8::try_from(p).ok())
                .filter(|p| *p <= 4);
            selector(area(pick, Some([float(4)?, float(5)?]), None))
        }
        ("PcTargetByAbnormal", 5) | ("IsInAbnormalityRange", 5) => {
            selector(area(Some(crate::PICK_FIRST), None, Some(id(4)?)))
        }
        ("PcTargetByExceptAbnormal", 5) => selector(Some(NpcAiCondition::TargetInArea {
            direction: int(0)?,
            range: int(1)?,
            min_distance: float(2)?,
            max_distance: float(3)?,
            pick: crate::PICK_FIRST,
            health: None,
            abnormality: None,
            skill_category: None,
            without_abnormality: Some(id(4)?),
            min_stacks: None,
        })),
        // The whole hate list, wherever the players stand.
        ("PcTargetByAbnormalCount", 2) => selector(Some(NpcAiCondition::TargetInArea {
            direction: 0,
            range: 360,
            min_distance: 0.0,
            max_distance: f32::MAX,
            pick: crate::PICK_FIRST,
            health: None,
            abnormality: Some(id(0)?),
            skill_category: None,
            without_abnormality: None,
            min_stacks: Some(id(1)?),
        })),
        ("PcTargetByLastAttacker", 0) => selector(Some(NpcAiCondition::LastAttacker)),
        // The historical selector looks for NPCs of the template among the creatures around.
        ("PcTargetByTemplateId", 5) => selector(Some(NpcAiCondition::NpcInArea {
            direction: int(0)?,
            range: int(1)?,
            min_distance: float(2)?,
            max_distance: float(3)?,
            pick: crate::PICK_RANDOM,
            all: true,
            template: Some(id(4)?),
            health: None,
            abnormality: None,
            reaction: None,
            min_stacks: None,
        })),
        ("IsTargetInNpcSpawnArea", 1) => Some(Some(NpcAiCondition::TargetNearSpawn {
            distance: float(0)?,
            expected: flag?,
        })),
        ("IsNpcInTerritory", 3) => Some(Some(NpcAiCondition::NpcInTerritory {
            npc: crate::EventNpc {
                hunting_zone_id: u16::try_from(int(0)?).ok()?,
                template_id: id(2)?,
            },
            territory: id(1)?,
            expected: flag?,
        })),
        ("IsPartyNpcDead", 0) => Some(Some(NpcAiCondition::PartyMemberDead(flag?))),
        ("IsTargetInAnger", 0) => Some(Some(NpcAiCondition::TargetInAnger(flag?))),
        ("IsNpcPartyOnReaction", 2) => Some(Some(NpcAiCondition::PartyInReaction(flag?))),
        ("IsTargetInDirRange", 2) => {
            let range = NpcAiCondition::TargetInDirRange {
                from: int(0)?,
                to: int(1)?,
            };
            selector(Some(range))
        }
        ("IsTargetUsingSkillCategory", 1) => Some(Some(NpcAiCondition::TargetUsedCategory {
            used: CategoryUse {
                category: int(0)?,
                within_seconds: None,
            },
            expected: flag?,
        })),
        ("IsTargetUsedSkillCategory", 2) => Some(Some(NpcAiCondition::TargetUsedCategory {
            used: CategoryUse {
                category: int(0)?,
                within_seconds: Some(id(1)?),
            },
            expected: flag?,
        })),
        ("PcTargetByDirectionEx", 6) => selector(Some(NpcAiCondition::TargetInSector {
            direction: int(0)?,
            range: int(1)?,
            skill_id: id(2)?,
            max_rate: float(4)?,
            pick: u8::try_from(int(5)?).ok()?,
            skill_category: None,
        })),
        ("PcTargetBySkillCategoryUsing", 5) => selector(with_category(
            area(Some(crate::PICK_FIRST), None, None),
            int(4).map(|category| CategoryUse {
                category,
                within_seconds: None,
            }),
        )),
        ("PcTargetBySkillCategoryUsed", 6) => selector(with_category(
            area(Some(crate::PICK_FIRST), None, None),
            int(4).zip(id(5)).map(|(category, seconds)| CategoryUse {
                category,
                within_seconds: Some(seconds),
            }),
        )),
        ("PcTargetBySkillCategoryUsedEx", 7) => selector(Some(NpcAiCondition::TargetInSector {
            direction: int(0)?,
            range: int(1)?,
            skill_id: id(2)?,
            max_rate: float(4)?,
            pick: crate::PICK_FIRST,
            skill_category: Some(CategoryUse {
                category: int(5)?,
                within_seconds: Some(id(6)?),
            }),
        })),
        ("PcTargetByLastTarget", 0) => selector(Some(NpcAiCondition::LastTarget)),
        ("PcTargetByLastAggroTarget", 0) => selector(Some(NpcAiCondition::LastAggroTarget)),
        ("NpcTargetHisBoss", 0) => selector(Some(NpcAiCondition::Boss)),
        ("TargetMyOwner", 0) => selector(Some(NpcAiCondition::Owner)),
        ("TargetMyOwnerTarget", 0) => selector(Some(NpcAiCondition::OwnerTarget)),
        ("IsTargetInReaction", 1) => Some(Some(NpcAiCondition::TargetInReaction {
            kind: u8::try_from(int(0)?).ok()?,
            expected: flag?,
        })),
        ("PcTargetByReaction", 5) => selector(Some(NpcAiCondition::PlayerInReaction {
            direction: int(0)?,
            range: int(1)?,
            min_distance: float(2)?,
            max_distance: float(3)?,
            kind: u8::try_from(int(4)?).ok()?,
        })),
        (
            "NpcTargetByDirection"
            | "NpcTargetByAreaRandom"
            | "NpcTargetByAreaRandomAll"
            | "NpcTargetByHp"
            | "NpcTargetByAbnormal"
            | "NpcTargetByAbnormalAll"
            | "NpcTargetByAbnormalCount"
            | "NpcTargetByAbnormalCountAll"
            | "NpcTargetByReaction",
            _,
        ) => {
            let byte = |index: usize| int(index).and_then(|value| u8::try_from(value).ok());
            let template = |index: usize| id(index).filter(|template| *template > 0);
            let mut min_stacks = None;
            let (pick, all, template, health, abnormality, reaction) = match (name, args.len()) {
                ("NpcTargetByDirection", 5) => (byte(4)?, false, None, None, None, None),
                ("NpcTargetByAreaRandom", 5) => {
                    (crate::PICK_RANDOM, false, template(4), None, None, None)
                }
                ("NpcTargetByAreaRandomAll", 5) => {
                    (crate::PICK_RANDOM, true, template(4), None, None, None)
                }
                ("NpcTargetByHp", 7) => (
                    byte(6).filter(|pick| *pick <= 4)?,
                    false,
                    None,
                    Some([float(4)?, float(5)?]),
                    None,
                    None,
                ),
                ("NpcTargetByAbnormal", 5) => {
                    (crate::PICK_FIRST, false, None, None, Some(id(4)?), None)
                }
                ("NpcTargetByAbnormalAll", 5) => {
                    (crate::PICK_FIRST, true, None, None, Some(id(4)?), None)
                }
                ("NpcTargetByReaction", 5) => {
                    (crate::PICK_FIRST, false, None, None, None, Some(byte(4)?))
                }
                ("NpcTargetByAbnormalCount" | "NpcTargetByAbnormalCountAll", 6) => {
                    min_stacks = Some(id(5)?);
                    let all = name.ends_with("All");
                    (crate::PICK_FIRST, all, None, None, Some(id(4)?), None)
                }
                _ => return None,
            };
            selector(Some(NpcAiCondition::NpcInArea {
                direction: int(0)?,
                range: int(1)?,
                min_distance: float(2)?,
                max_distance: float(3)?,
                pick,
                all,
                template,
                health,
                abnormality,
                reaction,
                min_stacks,
            }))
        }
        ("IsInAbnormality", 1) => Some(Some(NpcAiCondition::InAbnormality {
            id: id(0)?,
            expected: flag?,
        })),
        ("IsTargetInAbnormality", 1) => Some(Some(NpcAiCondition::TargetInAbnormality {
            id: id(0)?,
            expected: flag?,
        })),
        ("IsOutCombatSpace", 1) => Some(Some(NpcAiCondition::OutOfCombatSpace {
            distance: float(0)?,
            expected: flag?,
        })),
        ("IsHit", 0) => Some(Some(NpcAiCondition::LastAttackHit(flag?))),
        ("IsInAnger", 0) => Some(Some(NpcAiCondition::InAnger(flag?))),
        ("IsInSkillAttackRange", 1..=3) => selector(Some(NpcAiCondition::InSkillRange(
            id(0)?,
            float(2).unwrap_or(1.0),
        ))),
        ("IsPrevAttack", 2) => Some(Some(NpcAiCondition::PrevAttack {
            last_only: int(0)? != 0,
            work: id(1)?,
            expected: flag?,
        })),
        ("GetTargetClass", 0) if rest.starts_with("==") => {
            let value = rest.strip_prefix("==")?.parse().ok()?;
            Some(Some(NpcAiCondition::TargetClassIn(vec![value])))
        }
        _ => {
            // A bare count holds when it is not zero.
            let Some((compare, value)) = Compare::split(rest) else {
                let compare = if flag? {
                    Compare::NotEqual
                } else {
                    Compare::Equal
                };
                return numeric(name, &args, compare, 0.0).map(Some);
            };
            if let Some(right) = value
                .strip_prefix("GetWorkIdExeCount(")
                .and_then(|right| right.strip_suffix(')'))
                && name == "GetWorkIdExeCount"
            {
                return Some(Some(NpcAiCondition::WorkCountPair {
                    left: id(0)?,
                    right: right.parse().ok()?,
                    compare,
                }));
            }
            let value = value.parse::<f64>().ok()?;
            numeric(name, &args, compare, value).map(Some)
        }
    }
}

/// A numeric query compared with a value.
fn numeric(name: &str, args: &[&str], compare: Compare, value: f64) -> Option<NpcAiCondition> {
    let float = |index: usize| number(args.get(index).copied());
    let int = |index: usize| args.get(index)?.parse::<i32>().ok();
    let count = || (value >= 0.0 && value.fract() == 0.0).then_some(value as u32);
    let ratio = value as f32;
    Some(match (name, args.len()) {
        ("GetCombatTime", 0) => {
            let ms = value.max(0.0) as u64;
            match compare {
                Compare::Less => NpcAiCondition::CombatTimeBelow(ms),
                Compare::LessOrEqual => NpcAiCondition::CombatTimeBelow(ms + 1),
                Compare::Greater => NpcAiCondition::CombatTimeAbove(ms),
                Compare::GreaterOrEqual => NpcAiCondition::CombatTimeAbove(ms.saturating_sub(1)),
                _ => return None,
            }
        }
        ("GetHpRatio", 0) => match compare {
            Compare::Less => NpcAiCondition::HealthBelow(ratio),
            Compare::LessOrEqual => NpcAiCondition::HealthBelow(next_up(ratio)),
            Compare::Greater => NpcAiCondition::HealthAbove(ratio),
            Compare::GreaterOrEqual => NpcAiCondition::HealthAbove(next_down(ratio)),
            Compare::Equal | Compare::NotEqual => NpcAiCondition::Health {
                compare,
                value: ratio,
            },
        },
        ("GetTargetDir", 0) if value.fract() == 0.0 => match compare {
            Compare::Greater => NpcAiCondition::TargetDirAbove(value as i32),
            Compare::GreaterOrEqual => NpcAiCondition::TargetDirAbove(value as i32 - 1),
            Compare::Less => NpcAiCondition::TargetDirBelow(value as i32),
            Compare::LessOrEqual => NpcAiCondition::TargetDirBelow(value as i32 + 1),
            Compare::Equal | Compare::NotEqual => NpcAiCondition::TargetDir {
                compare,
                value: value as i32,
            },
        },
        ("GetTargetClass", 0) if value.fract() == 0.0 => NpcAiCondition::TargetClass {
            compare,
            value: value as i32,
        },
        ("GetSecSinceLastSkill", 0) => NpcAiCondition::SecondsSinceSkill {
            compare,
            value: count()?,
        },
        ("GetMyOwnerHpRatio", 0) => NpcAiCondition::OwnerHealth {
            compare,
            value: ratio,
        },
        ("GetDamagePerSec", 1) => NpcAiCondition::DamagePerSecond {
            seconds: u32::try_from(int(0)?).ok()?.min(64),
            compare,
            value,
        },
        ("GetEventGage", 1) => NpcAiCondition::EventGauge {
            name: crate::gauge_key(args[0].trim_matches('"')),
            compare,
            value,
        },
        ("GetNpcCountInRangeEx", 1) => NpcAiCondition::NpcsInRange {
            range: float(0)?,
            compare,
            value: count()?,
            scaled: true,
        },
        ("GetTargetDistance", 0) => NpcAiCondition::TargetDistance {
            compare,
            value: ratio,
        },
        ("GetTargetDistanceEx", 0) => NpcAiCondition::TargetDistanceScaled {
            compare,
            value: ratio,
        },
        ("GetTargetHpRatio", 0) => NpcAiCondition::TargetHealth {
            compare,
            value: ratio,
        },
        ("GetPatternTime", 0) => NpcAiCondition::PatternTime { compare, value },
        ("GetBossDistance", 0) => NpcAiCondition::BossDistance {
            compare,
            value: value as f32,
        },
        ("GetDynamicSpawnCount", 0) => NpcAiCondition::DynamicSpawnCount {
            compare,
            value: count()?,
        },
        ("GetDamagedCount", 1) => NpcAiCondition::DamagedCount {
            seconds: u32::try_from(int(0)?).ok()?.min(64),
            compare,
            value: count()?,
        },
        ("GetWorkIdExeCount", 1) => NpcAiCondition::WorkCount {
            work: u32::try_from(int(0)?).ok()?,
            compare,
            value: count()?,
        },
        ("GetNpcCountInRange", 1) => NpcAiCondition::NpcsInRange {
            range: float(0)?,
            compare,
            value: count()?,
            scaled: false,
        },
        ("GetRangePcNum", 6) => NpcAiCondition::PlayersInArea {
            min_distance: float(0)?,
            max_distance: float(1)?,
            range: int(2)?,
            offset: float(3)?,
            direction: int(4)?,
            target_only: match int(5)? {
                0 => false,
                1 => true,
                _ => return None,
            },
            compare,
            value: count()?,
            scaled: None,
        },
        ("GetRangePcNumEx", 7) => NpcAiCondition::PlayersInArea {
            min_distance: float(1)?,
            max_distance: float(2)?,
            range: int(3)?,
            offset: float(4)?,
            direction: int(5)?,
            target_only: match int(6)? {
                0 => false,
                1 => true,
                _ => return None,
            },
            compare,
            value: count()?,
            scaled: Some(u32::try_from(int(0)?).ok()?),
        },
        ("GetAbnormalPcCountInRange", 3) => NpcAiCondition::AbnormalPlayers {
            abnormality: u32::try_from(int(0)?).ok()?,
            min_distance: float(1)?,
            max_distance: float(2)?,
            compare,
            value: count()?,
        },
        ("GetPcCountInAttackRange", 1) => NpcAiCondition::PlayersInWorkRange {
            work: u32::try_from(int(0)?).ok()?,
            min_rate: 0.0,
            max_rate: 1.0,
            compare,
            value: count()?,
        },
        ("GetPcCountInAttackRangeEx", 3) => NpcAiCondition::PlayersInWorkRange {
            work: u32::try_from(int(0)?).ok()?,
            min_rate: float(1)?,
            max_rate: float(2)?,
            compare,
            value: count()?,
        },
        _ => return None,
    })
}

/// The smallest `f32` above `value`, so `x <= value` reads as `x < next_up(value)`.
fn next_up(value: f32) -> f32 {
    if value == 0.0 {
        return f32::from_bits(1);
    }
    f32::from_bits(if value > 0.0 {
        value.to_bits() + 1
    } else {
        value.to_bits() - 1
    })
}

/// The largest `f32` below `value`, so `x >= value` reads as `x > next_down(value)`.
fn next_down(value: f32) -> f32 {
    -next_up(-value)
}

/// A `SpawnInfo` row of `DynamicSpawn_<zone>.xml`, before its member is resolved.
#[derive(Clone, Copy)]
pub(super) struct RawSpawnMember {
    member: i32,
    offset: [f32; 3],
    delay_ms: u32,
    at_target: bool,
    despawn_with_owner: bool,
    extra_aggro: f32,
}

/// The zone's `DynamicSpawn` groups. Rows that spawn a territory instead of a party member
/// are left out.
pub(super) fn dynamic_spawns(root: Node<'_, '_>) -> HashMap<u32, Vec<RawSpawnMember>> {
    children(root, "DynamicSpawn")
        .filter_map(|group| {
            let id = u32::try_from(integer(group, "id"))
                .ok()
                .filter(|id| *id > 0)?;
            let members: Vec<_> = children(group, "SpawnInfo")
                .filter_map(|row| {
                    let member = integer(row, "memberId");
                    let mut offset = row.attribute("relativePos")?.split(',').map(|part| {
                        part.trim()
                            .parse::<f32>()
                            .ok()
                            .filter(|value| value.is_finite())
                    });
                    let offset = [offset.next()??, offset.next()??, offset.next()??];
                    (member > 0).then(|| RawSpawnMember {
                        member,
                        offset,
                        delay_ms: integer(row, "delay").max(0) as u32,
                        at_target: matches!(integer(row, "standardPos"), 1 | 2),
                        despawn_with_owner: row
                            .attribute("despawnByOwnerDeath")
                            .is_some_and(|value| value.eq_ignore_ascii_case("true")),
                        extra_aggro: number(row.attribute("extraAggro")).unwrap_or(0.0),
                    })
                })
                .collect();
            (!members.is_empty()).then_some((id, members))
        })
        .collect()
}

/// Resolves the groups the profile's works summon against the NPC's party (`memberId` to
/// template). A member outside the party or the GF catalog is left out, and so is an empty
/// group, which makes its works unplayable.
pub(super) fn resolve_spawns(
    profile: &mut NpcCombatAi,
    zone: u16,
    groups: &HashMap<u32, Vec<RawSpawnMember>>,
    party: Option<&HashMap<i32, u32>>,
    known: impl Fn(crate::EventNpc) -> bool,
) {
    let used: BTreeSet<u32> = profile
        .attacks
        .iter()
        .flat_map(|attack| [Some(attack.action), attack.anger_action])
        .filter_map(|action| match action {
            Some(NpcAiAction::Spawn(id)) => Some(id),
            _ => None,
        })
        .collect();
    profile.spawns = used
        .into_iter()
        .filter_map(|id| {
            let members: Vec<_> = groups
                .get(&id)?
                .iter()
                .filter_map(|raw| {
                    let npc = crate::EventNpc {
                        hunting_zone_id: zone,
                        template_id: *party?.get(&raw.member)?,
                    };
                    known(npc).then_some(NpcAiSpawnMember {
                        npc,
                        x: raw.offset[0],
                        y: raw.offset[1],
                        z: raw.offset[2],
                        delay_ms: raw.delay_ms,
                        at_target: raw.at_target,
                        despawn_with_owner: raw.despawn_with_owner,
                        extra_aggro: raw.extra_aggro,
                    })
                })
                .collect();
            (!members.is_empty()).then_some(NpcAiSpawn { id, members })
        })
        .collect();
}

/// Keeps the works the NPC can play with its GF skills. A removed work is skipped over: links
/// to it continue with the work it would have led to.
pub(super) fn compatible(ai: &NpcCombatAi, skills: &[NpcAttackSkill]) -> Option<NpcCombatAi> {
    let action_playable = |action: NpcAiAction| match action {
        NpcAiAction::Skill(id) => skills.iter().any(|skill| skill.skill_id == id),
        NpcAiAction::Flee(_)
        | NpcAiAction::Move(_)
        | NpcAiAction::Rotate(_)
        | NpcAiAction::Event(_)
        | NpcAiAction::Social(_) => true,
        NpcAiAction::Spawn(id) => ai.spawn(id).is_some(),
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
    let kept_works: HashSet<u32> = profile.attacks.iter().map(|attack| attack.id).collect();
    let kept_triggers: HashSet<u32> = profile.triggers.iter().map(|trigger| trigger.id).collect();
    for phase in &mut profile.phases {
        phase
            .works
            .retain(|weight| kept_works.contains(&weight.work));
        phase
            .triggers
            .retain(|weight| kept_triggers.contains(&weight.trigger));
    }
    // Keep the existing attack selection if no compatible damage work survived import.
    let has_attack = profile.attacks.iter().any(|attack| {
        matches!(attack.action, NpcAiAction::Skill(id) if skills.iter().any(|s| s.skill_id == id && s.hits()))
    });
    if !has_attack {
        profile.attacks.clear();
        profile.triggers.clear();
        profile.phases.clear();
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
        assert!(conditions("IsInAnger() > 2").is_none());
        assert!(conditions("GetDamagedCount(3) > 1.5").is_none());
    }

    #[test]
    fn or_groups_negated_selectors_and_state_queries_parse() {
        assert_eq!(
            json("GetTargetHpRatio() < 0.5 OR GetCombatTime() > 10"),
            serde_json::json!([{"any": [
                [{"targetHealth": {"compare": "less", "value": 0.5}}],
                [{"combatTimeAbove": 10}],
            ]}])
        );
        assert_eq!(
            json("IsInAbnormality(47066) == 1 AND (IsHit() == 0 OR GetWorkIdExeCount(2)<1)"),
            serde_json::json!([
                {"inAbnormality": {"id": 47066, "expected": true}},
                {"any": [
                    [{"lastAttackHit": false}],
                    [{"workCount": {"work": 2, "compare": "less", "value": 1}}],
                ]},
            ])
        );
        assert_eq!(
            json("PcTargetByHp(1, 360, 0, 20000, 0.5, 1, 4) == 0"),
            serde_json::json!([{"noTarget": {"targetInArea": {"direction": 1, "range": 360,
                "minDistance": 0.0, "maxDistance": 20000.0, "pick": 4,
                "health": [0.5, 1.0]}}}])
        );
        assert_eq!(
            json("PcTargetByAbnormal(1, 360, 1, 20000, 28871) == 1 AND PcTargetByLastTarget()"),
            serde_json::json!([
                {"targetInArea": {"direction": 1, "range": 360, "minDistance": 1.0,
                    "maxDistance": 20000.0, "pick": crate::PICK_FIRST, "abnormality": 28871}},
                "lastTarget",
            ])
        );
        assert_eq!(
            json("GetRangePcNum(0,200,180,0,180,0) > 0 AND GetNpcCountInRange(250) > 1"),
            serde_json::json!([
                {"playersInArea": {"minDistance": 0.0, "maxDistance": 200.0, "range": 180,
                    "offset": 0.0, "direction": 180, "targetOnly": false,
                    "compare": "greater", "value": 0}},
                {"npcsInRange": {"range": 250.0, "compare": "greater", "value": 1}},
            ])
        );
        assert_eq!(
            json(
                "IsOutCombatSpace(1200) == 1 AND GetPatternTime()>15000 AND IsTargetInAbnormality(5)"
            ),
            serde_json::json!([
                {"outOfCombatSpace": {"distance": 1200.0, "expected": true}},
                {"patternTime": {"compare": "greater", "value": 15000.0}},
                {"targetInAbnormality": {"id": 5, "expected": true}},
            ])
        );
        assert_eq!(
            json(
                "PcTargetBySkillCategoryUsing(1,360,0,500,13) OR PcTargetBySkillCategoryUsedEx(1, 360, 1102, 1, 0.5, 31, 2)"
            ),
            serde_json::json!([{"any": [
                [{"targetInArea": {"direction": 1, "range": 360, "minDistance": 0.0,
                    "maxDistance": 500.0, "pick": crate::PICK_FIRST,
                    "skillCategory": {"category": 13}}}],
                [{"targetInSector": {"direction": 1, "range": 360, "skillId": 1102,
                    "maxRate": 0.5, "pick": crate::PICK_FIRST,
                    "skillCategory": {"category": 31, "withinSeconds": 2}}}],
            ]}])
        );
        assert_eq!(
            json(
                "GetRangePcNumEx(0, 0, 1, 90, 0, 180, 0) > 0 AND GetPcCountInAttackRangeEx(101, 0.5, 1) >= 2"
            ),
            serde_json::json!([
                {"playersInArea": {"minDistance": 0.0, "maxDistance": 1.0, "range": 90,
                    "offset": 0.0, "direction": 180, "targetOnly": false,
                    "compare": "greater", "value": 0, "scaled": 0}},
                {"playersInWorkRange": {"work": 101, "minRate": 0.5, "maxRate": 1.0,
                    "compare": "greaterOrEqual", "value": 2}},
            ])
        );
        assert_eq!(
            json(
                "NpcTargetByReaction(1,360,0,500,3) OR NpcTargetByAreaRandomAll(1, 360, 0, 2000, 202)"
            ),
            serde_json::json!([{"any": [
                [{"npcInArea": {"direction": 1, "range": 360, "minDistance": 0.0,
                    "maxDistance": 500.0, "pick": crate::PICK_FIRST, "reaction": 3}}],
                [{"npcInArea": {"direction": 1, "range": 360, "minDistance": 0.0,
                    "maxDistance": 2000.0, "pick": crate::PICK_RANDOM, "all": true,
                    "template": 202}}],
            ]}])
        );
        assert_eq!(
            json(
                "NpcTargetHisBoss() AND GetBossDistance() > 300 AND TargetMyOwner() AND IsTargetInReaction(3)==1 AND PcTargetByLastAggroTarget()"
            ),
            serde_json::json!([
                "boss",
                {"bossDistance": {"compare": "greater", "value": 300.0}},
                "owner",
                {"targetInReaction": {"kind": 3, "expected": true}},
                "lastAggroTarget",
            ])
        );
        // Unbalanced parentheses and unknown queries leave the work out.
        assert!(conditions("(GetHpRatio() < 0.5").is_none());
        assert!(conditions("GetReactionGageRatio() > 0.5").is_none());
    }

    /// Counts the `preProcess` terms the importer cannot read in the local historical
    /// `AIData_*.xml` sheets (`TERA_DATASHEET_DIR`), most frequent first.
    #[test]
    #[ignore = "needs local historical datasheets"]
    fn unsupported_ai_terms_report() {
        let Ok(dir) = std::env::var("TERA_DATASHEET_DIR") else {
            return;
        };
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let (mut works, mut dropped) = (0usize, 0usize);
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !(name.starts_with("AIData_") && name.ends_with(".xml")) {
                continue;
            }
            let text = std::fs::read_to_string(entry.path()).unwrap();
            let Ok(doc) = roxmltree::Document::parse(&text) else {
                continue;
            };
            for node in doc.descendants().filter(|node| node.has_tag_name("Work")) {
                let Some(raw) = node.attribute("preProcess") else {
                    continue;
                };
                works += 1;
                if conditions(raw).is_some() {
                    continue;
                }
                dropped += 1;
                let text: String = raw.chars().filter(|ch| !ch.is_whitespace()).collect();
                for alternative in text.split("OR").flat_map(|part| part.split("AND")) {
                    let mut term = alternative;
                    while term.starts_with('(')
                        && term.matches('(').count() > term.matches(')').count()
                    {
                        term = &term[1..];
                    }
                    while term.ends_with(')')
                        && term.matches(')').count() > term.matches('(').count()
                    {
                        term = &term[..term.len() - 1];
                    }
                    if !term.is_empty() && term_condition(term).is_none() {
                        let head = term.split('(').next().unwrap_or(term).to_string();
                        if std::env::var("AI_TERM_EXAMPLES").is_ok() {
                            println!("  {head}: {term}");
                        }
                        *counts.entry(head).or_default() += 1;
                    }
                }
            }
        }
        let mut sorted: Vec<_> = counts.into_iter().collect();
        sorted.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        println!("{dropped} of {works} works left out");
        for (term, count) in sorted.iter().take(60) {
            println!("{count:6} {term}");
        }
    }

    #[test]
    fn party_spawn_area_history_and_paired_count_terms_parse() {
        assert_eq!(
            json(
                "NpcTargetByAbnormalCount(360, 360, 0, 3000, 47014,10) && IsTargetInNpcSpawnArea(1150) == 0"
            ),
            serde_json::json!([
                {"npcInArea": {"direction": 360, "range": 360, "minDistance": 0.0,
                    "maxDistance": 3000.0, "pick": crate::PICK_FIRST, "abnormality": 47014,
                    "minStacks": 10}},
                {"targetNearSpawn": {"distance": 1150.0, "expected": false}},
            ])
        );
        assert_eq!(
            json(
                "(GetWorkIdExeCount(320)==GetWorkIdExeCount(321)) AND GetTargetClass()<=8 AND IsPartyNpcDead()"
            ),
            serde_json::json!([
                {"workCountPair": {"left": 320, "right": 321, "compare": "equal"}},
                {"targetClass": {"compare": "lessOrEqual", "value": 8}},
                {"partyMemberDead": true},
            ])
        );
        assert_eq!(
            json("IsTargetInDirRange(90,270) == 0 AND GetSecSinceLastSkill()>5 AND 1.0"),
            serde_json::json!([
                {"noTarget": {"targetInDirRange": {"from": 90, "to": 270}}},
                {"secondsSinceSkill": {"compare": "greater", "value": 5}},
            ])
        );
        assert_eq!(
            json("PcTargetByExceptAbnormal(0,360,1,1500,28908) AND GetPcCountInAttackRange(1)"),
            serde_json::json!([
                {"targetInArea": {"direction": 0, "range": 360, "minDistance": 1.0,
                    "maxDistance": 1500.0, "pick": crate::PICK_FIRST,
                    "withoutAbnormality": 28908}},
                {"playersInWorkRange": {"work": 1, "minRate": 0.0, "maxRate": 1.0,
                    "compare": "notEqual", "value": 0}},
            ])
        );
        assert_eq!(
            json("IsInSkillAttackRange(1106,1,0.8) == 0 OR GetHpRatio()==0.5"),
            serde_json::json!([{"any": [
                [{"noTarget": {"inSkillRange": [1106, 0.800000011920929]}}],
                [{"health": {"compare": "equal", "value": 0.5}}],
            ]}])
        );
        assert_eq!(
            json("GetEventGage(\"내부_온도\")<20"),
            serde_json::json!([{"eventGauge": {"name": "내부_온도", "compare": "less",
                "value": 20.0}}])
        );
        assert_eq!(
            json(
                "IsNpcInTerritory(981, 98100034, 970) == 0 AND IsNpcInTerritory(813, 81300001, 81307)"
            ),
            serde_json::json!([
                {"npcInTerritory": {"npc": {"huntingZoneId": 981, "templateId": 970},
                    "territory": 98100034, "expected": false}},
                {"npcInTerritory": {"npc": {"huntingZoneId": 813, "templateId": 81307},
                    "territory": 81300001, "expected": true}},
            ])
        );
    }

    #[test]
    fn hp_patterns_and_pattern_lists_become_phases() {
        let text = r#"<Ai id="1"><CombatState enable="true">
            <Attack><WorkList>
                <Work id="1" normalBehaviorId="1101" normalBehaviorType="skill" preProcess="1"/>
                <Work id="2" normalBehaviorId="1102" normalBehaviorType="skill" preProcess="1"/>
                <Work id="3" normalBehaviorId="1103" normalBehaviorType="skill" preProcess="1"/>
            </WorkList><TensionList>
                <Tension id="1"><Info workId="1" prob="1.0" distanceRate="1.0"/></Tension>
                <Tension id="2"><Info workId="2" prob="0.5" distanceRate="2.0"/></Tension>
                <Tension id="3"><Info workId="3" prob="1.0"/></Tension>
            </TensionList></Attack>
            <ShorttermTarget><StWorkList>
                <StWork id="7" immediateAttackId="3" preProcess="GetHpRatio() &lt; 0.5" coolTime="0"/>
            </StWorkList><StTensionList>
                <StTension id="1"/><StTension id="2"><Info stWorkId="7" prob="1.0"/></StTension>
            </StTensionList></ShorttermTarget>
            <PatternList id="1">
                <Pattern default="true"><NormalMode><Tension attackTension="1" shorttermTargetTension="1"/>
                    <Incline shorttermTargetProb="0"/></NormalMode></Pattern>
                <Pattern minHpRatio="0" maxHpRatio="0.5"><NormalMode>
                    <Tension attackTension="2" shorttermTargetTension="2"/>
                    <Incline shorttermTargetProb="0.5"/></NormalMode></Pattern>
            </PatternList>
            <PatternList id="2">
                <Pattern default="true"><NormalMode><Tension attackTension="3" shorttermTargetTension="1"/>
                    <Incline shorttermTargetProb="0"/></NormalMode></Pattern>
            </PatternList>
        </CombatState></Ai>"#;
        let doc = roxmltree::Document::parse(text).unwrap();
        let ai = read(doc.root_element(), &HashMap::new()).unwrap();
        // The default pattern keeps the works' own probabilities; every reachable work stays.
        let probability = |id| ai.attack(id).map(|attack| attack.probability);
        assert_eq!(probability(1), Some(1.0));
        assert_eq!(probability(2), Some(0.0));
        assert_eq!(probability(3), Some(0.0));
        assert_eq!(ai.triggers.len(), 1);
        assert_eq!(
            ai.triggers[0].probability, 0.0,
            "the default pattern has no incline"
        );
        assert_eq!(ai.phases.len(), 3);
        let low = ai.phase(None, 0.3).unwrap();
        assert_eq!(
            low.work(2).map(|w| (w.probability, w.distance_rate)),
            Some((0.5, 2.0))
        );
        assert_eq!(low.trigger(7), Some(0.5));
        assert!(ai.phase(None, 0.8).unwrap().default);
        assert!(ai.phase(Some(2), 0.3).unwrap().work(3).is_some());
        assert!(ai.phase(Some(9), 0.3).is_none());
    }

    #[test]
    fn dynamic_spawn_groups_resolve_members_through_the_party() {
        let text = r#"<DynamicSpawnData huntingZoneId="10">
            <DynamicSpawn id="1">
                <SpawnInfo memberId="2" relativePos="0,50,0" delay="600" standardPos="1"
                    despawnByOwnerDeath="true" extraAggro="30"/>
                <SpawnInfo memberId="9" relativePos="50,0,0" delay="0"/>
                <SpawnInfo territoryId="77" relativePos="0,0,0"/>
            </DynamicSpawn>
            <DynamicSpawn id="2"><SpawnInfo memberId="9" relativePos="1,1,0"/></DynamicSpawn>
        </DynamicSpawnData>"#;
        let doc = roxmltree::Document::parse(text).unwrap();
        let groups = dynamic_spawns(doc.root_element());
        assert_eq!(groups[&1].len(), 2, "the territory row is left out");
        let work = |id, group| NpcAiAttack {
            id,
            action: NpcAiAction::Spawn(group),
            anger_action: None,
            probability: 1.0,
            distance_rate: 1.0,
            cooldown_ms: 0,
            conditions: Vec::new(),
            next: None,
        };
        let mut profile = NpcCombatAi {
            attacks: vec![work(355, 1), work(356, 2)],
            ..Default::default()
        };
        // Member 2 is template 20 in the party; member 9 is not in it.
        let party = HashMap::from([(1, 10), (2, 20)]);
        resolve_spawns(&mut profile, 10, &groups, Some(&party), |_| true);
        assert_eq!(
            serde_json::to_value(&profile.spawns).unwrap(),
            serde_json::json!([{"id": 1, "members": [{"npc": {"huntingZoneId": 10,
                "templateId": 20}, "x": 0.0, "y": 50.0, "z": 0.0, "delayMs": 600,
                "atTarget": true, "despawnWithOwner": true, "extraAggro": 30.0}]}])
        );
        assert!(
            profile.spawn(2).is_none(),
            "a group without members is dropped"
        );
    }
}
