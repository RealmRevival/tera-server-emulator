// SPDX-License-Identifier: AGPL-3.0-only

use serde::{Deserialize, Serialize};

/// An NPC's combat AI: its attack works, the short-term triggers that interrupt the normal
/// selection, and its flee rule.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcCombatAi {
    pub attacks: Vec<NpcAiAttack>,
    pub flee: Option<NpcFlee>,
    /// Historical `ShorttermTarget` works: when their conditions hold the NPC starts their
    /// attack at once (the Argon Predator starts its argon spike phase below 80% HP).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<NpcAiTrigger>,
}

/// One authored work. A work with zero probability only runs when a trigger or a previous
/// work's `next` selects it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiAttack {
    pub id: u32,
    pub action: NpcAiAction,
    /// Authored `angerBehaviorId`/`angerBehaviorType` played instead of `action` while enraged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anger_action: Option<NpcAiAction>,
    pub probability: f32,
    pub distance_rate: f32,
    pub cooldown_ms: u32,
    pub conditions: Vec<NpcAiCondition>,
    /// `nextAttackId` / `nextAttackProb`: the work that follows this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<NpcAiNext>,
}

impl NpcAiAttack {
    /// Returns the action for the current enrage state (`anger_action` when enraged, else `action`).
    pub fn action_for(&self, enraged: bool) -> NpcAiAction {
        if enraged {
            self.anger_action.unwrap_or(self.action)
        } else {
            self.action
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiNext {
    pub attack: u32,
    pub probability: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NpcAiAction {
    Skill(u32),
    Flee(f32),
    /// `activeMove`: walk to a point, absolute or relative to the NPC's facing.
    Move(NpcAiMove),
    /// `dungeonEventGroup`: start the zone's event group with this ID.
    Event(u32),
    /// `social`: play a social/emote animation (`S_SOCIAL`).
    Social(u32),
}

/// A scripted move. `relative` points are (forward, left, up) from the NPC's position and
/// heading when the move starts.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiMove {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub relative: bool,
}

/// Historical `StWork`: a condition checked before every attack choice.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiTrigger {
    pub id: u32,
    pub attack: u32,
    pub probability: f32,
    pub cooldown_ms: u32,
    pub conditions: Vec<NpcAiCondition>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum NpcAiCondition {
    CombatTimeBelow(u64),
    CombatTimeAbove(u64),
    HealthBelow(f32),
    HealthAbove(f32),
    /// `PcTargetByDirection(direction, range, minDistance, maxDistance, pick)`: selects a player
    /// of the hate list inside the sector `heading + direction ± range / 2` (degrees) and
    /// between the two ground distances, and aims the work at it. `pick` chooses among several:
    /// 0 the nearest, 1 the farthest, 2 the smallest absolute world direction.
    TargetInArea {
        direction: i32,
        range: i32,
        min_distance: f32,
        max_distance: f32,
        pick: u8,
    },
    /// `GetTargetDir() > n`. The historical value is the target direction minus the NPC heading,
    /// in degrees truncated toward zero and not wrapped, so it ranges over `-359..=359`.
    TargetDirAbove(i32),
    /// `GetTargetDir() < n`.
    TargetDirBelow(i32),
    /// `PcTargetByDirectionEx(direction, range, skill, minRate, maxRate, pick)`: like
    /// `TargetInArea`, within `max_rate` times the skill's range.
    TargetInSector {
        direction: i32,
        range: i32,
        skill_id: u32,
        max_rate: f32,
        #[serde(default)]
        pick: u8,
    },
    /// Target within `skill_range(skill_id) * rate` (`IsInSkillAttackRange`).
    InSkillRange(u32, f32),
    /// Target's class ID is one of the listed classes (`GetTargetClass()`).
    TargetClassIn(Vec<i32>),
    /// `IsPrevAttack(mode, work) == expected`: with `last_only` the most recent work started
    /// is `work`, otherwise `work` is among the last ten started.
    PrevAttack {
        last_only: bool,
        work: u32,
        expected: bool,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcFlee {
    pub health_ratio: f32,
    pub probability: f32,
    pub distance: f32,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl NpcCombatAi {
    pub fn attack(&self, id: u32) -> Option<&NpcAiAttack> {
        self.attacks.iter().find(|attack| attack.id == id)
    }
}
