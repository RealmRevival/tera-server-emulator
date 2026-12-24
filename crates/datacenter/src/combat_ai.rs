// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// An NPC's combat AI: its attack works, the short-term triggers that interrupt the normal
/// selection, and its flee rule.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcCombatAi {
    pub attacks: Vec<NpcAiAttack>,
    pub flee: Option<NpcFlee>,
    /// `ShorttermTarget` works: when their conditions hold the NPC starts their
    /// attack at once (the Argon Predator starts its argon spike phase below 80% HP).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<NpcAiTrigger>,
    /// The groups its `dynamicSpawn` works summon, with members resolved from the NPC's party.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawns: Vec<NpcAiSpawn>,
    /// `PatternList/Pattern` rows when the AI has more than the default one: each
    /// gives the work and trigger weights of its HP range in its pattern list. Without phases,
    /// the works' and triggers' own probabilities (the default pattern) apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phases: Vec<NpcAiPhase>,
    /// The `ActiveRotate` sets its `activeRotate` works play.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rotations: Vec<NpcAiRotation>,
    /// `Aggro@cancelLinkedBehaviorWhenAggroChange` is off: a new target never cuts what the NPC
    /// is doing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ignores_new_target: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_target: Option<NpcAiNewTarget>,
    /// The work that plays when none of the pattern can, without phases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<NpcAiCut>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counter_flee: Option<NpcAiCounterFlee>,
}

/// What an NPC says when it starts a work (`msg`): numbers of the client's `monsterBehavior` texts.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiSpeech {
    /// One after the other.
    pub messages: Vec<u32>,
    pub probability: f32,
    #[serde(default)]
    pub interval_ms: u32,
    /// Already when it chooses the work, before it walks into its reach.
    #[serde(default, skip_serializing_if = "is_false")]
    pub at_once: bool,
}

/// `CounterFlee`: the work an NPC starts in place of what it does when one of three times has
/// passed. Against players who only run.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiCounterFlee {
    pub work: u32,
    /// Its rage begins, too.
    #[serde(default, skip_serializing_if = "is_false")]
    pub to_anger: bool,
    /// How many times as fast it walks into the reach of the work.
    pub speed_rate: f32,
    /// How long it may walk without a break.
    pub longest_walk_ms: u32,
    /// How long it may hit nobody.
    pub without_hit_ms: u32,
    /// How long its target may use no skill.
    pub target_idle_ms: u32,
}

/// `AggroChangeAttack`: the work an NPC starts at once when another player becomes its target,
/// whatever its conditions and cooldown say.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiNewTarget {
    /// If the skill of this work reaches the new target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub far: Option<u32>,
}

/// `AbsolutelyAttack`: a work that takes the place of others. With `during` it cuts whatever the
/// NPC does when the fight has lasted that long, from and to in milliseconds. Without, it follows
/// the work that ends while the conditions hold, instead of the linked ones.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiCut {
    pub work: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub during: Option<[u64; 2]>,
    #[serde(default)]
    pub cooldown_ms: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<NpcAiCondition>,
}

/// An `ActiveRotate` template: a work picks one of its turns.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiRotation {
    pub id: u32,
    pub turns: Vec<NpcAiTurn>,
}

/// One `ActiveRotateElm`: turn left or right by `angle` degrees, or face the target or the
/// spawn point, at `speed`.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiTurn {
    pub kind: TurnKind,
    #[serde(default)]
    pub angle: f32,
    #[serde(default)]
    pub speed: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnKind {
    Left,
    Right,
    ToTarget,
    ToSpawn,
}

/// One AI pattern: the weights an NPC uses while its pattern list is `list` and its HP
/// ratio lies in `min_health..max_health` (the default pattern covers whatever the others do
/// not).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiPhase {
    pub list: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub default: bool,
    #[serde(default)]
    pub min_health: f32,
    #[serde(default = "full_health")]
    pub max_health: f32,
    /// `(work, probability, distance rate)` of the pattern's attack tension.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub works: Vec<NpcAiWeight>,
    /// `(trigger, probability)` of the pattern's short-term tension, incline applied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<NpcAiTriggerWeight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rage: Option<Box<NpcAiRage>>,
    /// The work that plays when none of these can, whatever its chance, conditions and cooldown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<u32>,
}

/// `Pattern/AngerMode`: what an enraged NPC chooses from instead. `None` where it is the same as
/// in the calm pattern.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiRage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub works: Option<Vec<NpcAiWeight>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triggers: Option<Vec<NpcAiTriggerWeight>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<u32>,
}

impl NpcAiPhase {
    /// The works to choose from, calm or enraged, in their order.
    fn works(&self, enraged: bool) -> &[NpcAiWeight] {
        let rage = self.rage.as_ref().filter(|_| enraged);
        rage.and_then(|rage| rage.works.as_ref())
            .unwrap_or(&self.works)
    }

    fn triggers(&self, enraged: bool) -> &[NpcAiTriggerWeight] {
        let rage = self.rage.as_ref().filter(|_| enraged);
        rage.and_then(|rage| rage.triggers.as_ref())
            .unwrap_or(&self.triggers)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiWeight {
    pub work: u32,
    pub probability: f32,
    pub distance_rate: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiTriggerWeight {
    pub trigger: u32,
    pub probability: f32,
}

fn full_health() -> f32 {
    1.0
}

/// An NPC's `TerritoryData` party: the group the `NpcTargetBy*` selectors and
/// `GetNpcCountInRange` look at, and its boss (`Party@bossInstanceId`) for
/// `NpcTargetHisBoss`. Kept apart from the shared AI profiles.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcParty {
    pub members: Vec<crate::EventNpc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boss: Option<crate::EventNpc>,
}

/// A `DynamicSpawn` group: NPCs a work summons around the NPC or its target.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiSpawn {
    pub id: u32,
    #[serde(default)]
    pub members: Vec<NpcAiSpawnMember>,
    /// Event territories of its dungeon whose NPCs come.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub territories: Vec<NpcAiSpawnTerritory>,
}

/// An event territory a work fills. Its flags are those of [`NpcAiSpawnMember`].
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiSpawnTerritory {
    pub id: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub despawn_with_owner: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stays_on_reset: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub despawn_on_owner_reset: bool,
}

/// One summoned NPC. `x, y, z` are (forward, side, up) from the anchor: placement
/// turns the offset by the anchor's heading minus the offset's own angle.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiSpawnMember {
    pub npc: crate::EventNpc,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub delay_ms: u32,
    /// `standardPos` 1 or 2: placed around the summoner's target.
    #[serde(default, skip_serializing_if = "is_false")]
    pub at_target: bool,
    /// `despawnByOwnerDeath`: leaves when the summoner dies.
    #[serde(default, skip_serializing_if = "is_false")]
    pub despawn_with_owner: bool,
    /// `despawnByCombatReset` is off: stays when its own fight ends. Without the attribute it
    /// leaves.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stays_on_reset: bool,
    /// `despawnByOwnerCombatReset`: leaves as soon as the summoner does not fight.
    #[serde(default, skip_serializing_if = "is_false")]
    pub despawn_on_owner_reset: bool,
    /// `extraAggro`: with [`Self::at_target`] it hates that target alone, not everybody the
    /// summoner hates.
    #[serde(default, skip_serializing_if = "is_false")]
    pub extra_aggro: bool,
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
    /// `nextAttackId` / `nextAttackProb`: the works of which one may follow, their chances
    /// taken one after the other from a single roll. What they leave of 1 ends the chain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nexts: Vec<NpcAiNext>,
    /// `nextShorttermTargetId` / `nextShorttermTargetProb`: the trigger whose work comes after
    /// the chain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_trigger: Option<NpcAiNextTrigger>,
    /// What it says with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<Box<NpcAiSpeech>>,
    /// `distanceType` 2: once chosen, the NPC walks until the target is in reach and then plays it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub walks_into_reach: bool,
    /// `distanceType` 3: it also steps back first if the target is nearer than the skill reaches.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keeps_distance: bool,
    /// `noCancelNextAttackByAggroChanged`: a new target does not cut it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ignores_new_target: bool,
}

/// A link to an [`NpcAiTrigger`]. It counts only if the trigger is ready and its conditions hold
/// when the work with the link ends.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiNextTrigger {
    pub trigger: u32,
    pub probability: f32,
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
    /// `referenceNextAttackPreprocess`: the work follows only while its own conditions hold.
    /// Without it, it follows whatever they say.
    #[serde(default, skip_serializing_if = "is_false")]
    pub checked: bool,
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
    /// `dynamicSpawn`: summon the [`NpcAiSpawn`] group with this ID.
    Spawn(u32),
    /// `activeRotate`: turn with the [`NpcAiRotation`] with this ID.
    Rotate(u32),
    /// `activeMove` that depends on the target.
    Walk(NpcAiWalk),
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
    /// `noCancelByAggroChange`: a new target does not stop it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ignores_new_target: bool,
}

/// A walk that depends on the target.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcAiWalk {
    pub kind: WalkKind,
    /// The spot `beside` it: forward and to the side, as the target faces.
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub distance: f32,
    /// How far from there it may end, at random.
    #[serde(default)]
    pub spread: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ignores_new_target: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WalkKind {
    /// To a spot beside the target.
    Beside,
    /// Straight to or from the target until it is `distance` away.
    Apart,
    /// After the target until it is within `distance`.
    UpTo,
}

/// `StWork`: a condition checked before every attack choice.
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
    /// 0 the nearest, 1 the farthest, 2 the smallest absolute world direction, 3 the lowest
    /// and 4 the highest HP ratio, [`PICK_FIRST`] the first in aggro order and
    /// [`PICK_RANDOM`] any of them.
    ///
    /// The same area selects for `PcTargetByAreaRandom(direction, range, min, max)`,
    /// `PcTargetByHp(direction, range, min, max, hpMin, hpMax, pick)` (only players whose HP
    /// ratio lies in `health`) and `PcTargetByAbnormal(direction, range, min, max, id)` (the
    /// first player with abnormality `abnormality`).
    TargetInArea {
        direction: i32,
        range: i32,
        min_distance: f32,
        max_distance: f32,
        pick: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        health: Option<[f32; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        abnormality: Option<u32>,
        /// `PcTargetBySkillCategoryUsing/Used(direction, range, min, max, category[, s])`:
        /// only players casting, or recently having cast, a skill of the category.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skill_category: Option<CategoryUse>,
        /// `PcTargetByExceptAbnormal(direction, range, min, max, id)`: the first player
        /// without the abnormality.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        without_abnormality: Option<u32>,
        /// `PcTargetByAbnormalCount(id, count)`: the abnormality with at least this many
        /// stacks. Abnormalities do not stack yet, so a carried one counts once.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_stacks: Option<u32>,
    },
    /// `GetTargetDir() > n`: the target direction minus the NPC heading,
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
        #[serde(default)]
        min_rate: f32,
        max_rate: f32,
        #[serde(default)]
        pick: u8,
        /// `PcTargetBySkillCategoryUsedEx(direction, range, skill, minRate, maxRate,
        /// category, s)`: only players who recently cast a skill of the category.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skill_category: Option<CategoryUse>,
    },
    /// Target from the nearest reach times the first rate to `attackRangeMax` times the second
    /// away (`IsInSkillAttackRange`).
    InSkillRange(u32, f32, f32),
    /// Target's class ID is one of the listed classes (`GetTargetClass()`).
    TargetClassIn(Vec<i32>),
    /// `IsPrevAttack(mode, work) == expected`: with `last_only` the most recent work started
    /// is `work`, otherwise `work` is among the last ten started.
    PrevAttack {
        last_only: bool,
        work: u32,
        expected: bool,
    },
    /// `GetTargetDistance() <op> n`: the 3D distance to the target.
    TargetDistance {
        compare: Compare,
        value: f32,
    },
    /// `GetTargetHpRatio() <op> n`: the target's HP over its maximum HP.
    TargetHealth {
        compare: Compare,
        value: f32,
    },
    /// `IsInAnger() == expected`: whether the NPC is in anger mode.
    InAnger(bool),
    /// `GetDamagedCount(seconds) <op> n`: hits the NPC took in the last `seconds` seconds
    /// (at most 64, the length of the per-second ring).
    DamagedCount {
        seconds: u32,
        compare: Compare,
        value: u32,
    },
    /// `IsInAbnormality(id) == expected`: the NPC carries the abnormality.
    InAbnormality {
        id: u32,
        expected: bool,
    },
    /// `IsTargetInAbnormality(id) == expected`: the target carries the abnormality.
    TargetInAbnormality {
        id: u32,
        expected: bool,
    },
    /// `GetRangePcNum(min, max, range, offset, direction, mode) <op> n`: hate-list players in
    /// the sector of `range` degrees centered `offset` ahead of the NPC in the direction
    /// `heading + direction`, between the two distances from that center. With
    /// `target_only` (mode 1) the value is whether the current target stands there.
    ///
    /// `GetRangePcNumEx(skill, minRate, maxRate, range, offset, direction, mode)` scales both
    /// distances by the range of `skill`, or by the NPC's scale for skill 0 (`scaled`).
    PlayersInArea {
        min_distance: f32,
        max_distance: f32,
        range: i32,
        offset: f32,
        direction: i32,
        target_only: bool,
        compare: Compare,
        value: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scaled: Option<u32>,
    },
    /// `GetAbnormalPcCountInRange(id, min, max) <op> n`: players around the NPC, between the
    /// two ground distances, who carry the abnormality.
    AbnormalPlayers {
        abnormality: u32,
        min_distance: f32,
        max_distance: f32,
        compare: Compare,
        value: u32,
    },
    /// `GetPcCountInAttackRange(work) <op> n`: hate-list players within the range of the
    /// work's skill; `...Ex(work, minRate, maxRate)` between the two scaled ranges.
    PlayersInWorkRange {
        work: u32,
        min_rate: f32,
        max_rate: f32,
        compare: Compare,
        value: u32,
    },
    /// `GetNpcCountInRange(range) <op> n`: other living NPCs of the NPC's side within
    /// `range` (among the NPC's group).
    NpcsInRange {
        range: f32,
        compare: Compare,
        value: u32,
        /// `GetNpcCountInRangeEx(rate)`: the range is `rate` times the NPC's scale.
        #[serde(default, skip_serializing_if = "is_false")]
        scaled: bool,
    },
    /// `IsOutCombatSpace(distance) == expected`: the NPC stands farther than `distance` from
    /// its spawn point on the ground.
    OutOfCombatSpace {
        distance: f32,
        expected: bool,
    },
    /// `GetPatternTime() <op> ms`: time since the current pattern list started. Without
    /// pattern list changes it is the combat time.
    PatternTime {
        compare: Compare,
        value: f64,
    },
    /// `GetWorkIdExeCount(work) <op> n`: how often the NPC started `work` this fight.
    WorkCount {
        work: u32,
        compare: Compare,
        value: u32,
    },
    /// `IsHit() == expected`: whether the NPC's last attack hit a player.
    LastAttackHit(bool),
    /// `GetDynamicSpawnCount() <op> n`: how many `dynamicSpawn` works the NPC started.
    DynamicSpawnCount {
        compare: Compare,
        value: u32,
    },
    /// `NpcTargetBy*(direction, range, min, max, ...)`: aims the work at another NPC in the
    /// area, of the NPC's party or (`all`) of any party: `NpcTargetByDirection` (pick),
    /// `...AreaRandom(All)` (template), `...Hp` (HP window, pick), `...Abnormal(All)`
    /// (abnormality) and `...Reaction` (reaction kind, 0 any).
    NpcInArea {
        direction: i32,
        range: i32,
        min_distance: f32,
        max_distance: f32,
        pick: u8,
        #[serde(default, skip_serializing_if = "is_false")]
        all: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        template: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        health: Option<[f32; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        abnormality: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reaction: Option<u8>,
        /// `NpcTargetByAbnormalCount(All)(..., id, count)`: the abnormality with at least this
        /// many stacks (a carried abnormality counts once until stacks are modelled).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_stacks: Option<u32>,
    },
    /// `NpcTargetHisBoss()`: aims at the party's living boss.
    Boss,
    /// `GetBossDistance() <op> n`: ground distance to the party's boss, 0 without one.
    BossDistance {
        compare: Compare,
        value: f32,
    },
    /// `TargetMyOwner()`: a summon aims at its summoner.
    Owner,
    /// `TargetMyOwnerTarget()`: a summon aims at its summoner's target.
    OwnerTarget,
    /// `PcTargetByReaction(direction, range, min, max, kind)`: the first hate-list player in
    /// the area that is in a hit reaction (kind 0 any).
    PlayerInReaction {
        direction: i32,
        range: i32,
        min_distance: f32,
        max_distance: f32,
        kind: u8,
    },
    /// `IsTargetInReaction(kind) == expected`.
    TargetInReaction {
        kind: u8,
        expected: bool,
    },
    /// `PcTargetByLastAggroTarget()`: aims at the player the NPC targeted before its current
    /// aggro target.
    LastAggroTarget,
    /// `GetTargetDistanceEx() <op> n`: the 3D distance to the target over the NPC's scale.
    TargetDistanceScaled {
        compare: Compare,
        value: f32,
    },
    /// `PcTargetByLastTarget()`: aims at the player the last target selector chose.
    LastTarget,
    /// `IsTargetInNpcSpawnArea(distance) == expected`: the target stands within `distance`
    /// of the NPC's spawn point on the ground.
    TargetNearSpawn {
        distance: f32,
        expected: bool,
    },
    /// `GetTargetClass() <op> n` with an operator other than `==`.
    TargetClass {
        compare: Compare,
        value: i32,
    },
    /// `IsPartyNpcDead() == expected`: a member of the NPC's party died since the NPC
    /// entered combat.
    PartyMemberDead(bool),
    /// `IsTargetInDirRange(from, to)`: the target stands in the sector between the two
    /// directions, measured from the NPC's heading in degrees.
    TargetInDirRange {
        from: i32,
        to: i32,
    },
    /// `GetSecSinceLastSkill() <op> n`: whole seconds since the NPC last started a skill,
    /// at most 60.
    SecondsSinceSkill {
        compare: Compare,
        value: u32,
    },
    /// `GetHpRatio() == n` or `!= n`.
    Health {
        compare: Compare,
        value: f32,
    },
    /// `GetTargetDir() == n` or `!= n`.
    TargetDir {
        compare: Compare,
        value: i32,
    },
    /// `GetWorkIdExeCount(left) <op> GetWorkIdExeCount(right)`.
    WorkCountPair {
        left: u32,
        right: u32,
        compare: Compare,
    },
    /// `IsTargetUsingSkillCategory(category)` and `IsTargetUsedSkillCategory(category, s)`
    /// compared with `expected`.
    TargetUsedCategory {
        used: CategoryUse,
        expected: bool,
    },
    /// `GetMyOwnerHpRatio() <op> n`: the summoner's HP ratio, 0 without one.
    OwnerHealth {
        compare: Compare,
        value: f32,
    },
    /// `IsTargetInAnger() == expected`: an NPC target in anger mode (players never are).
    TargetInAnger(bool),
    /// `IsNpcPartyOnReaction(kind, _) == expected`: another member of the NPC's party is in a
    /// hit reaction.
    PartyInReaction(bool),
    /// `GetDamagePerSec(seconds) <op> n`: damage the NPC took over the last `seconds` (at
    /// most 64), divided by `seconds`.
    DamagePerSecond {
        seconds: u32,
        compare: Compare,
        value: f64,
    },
    /// `PcTargetByLastAttacker()`: aims at the player who last hit the NPC.
    LastAttacker,
    /// `GetEventGage("name") <op> n`: a named event gauge of the NPC's space (0 before it
    /// starts).
    EventGauge {
        name: String,
        compare: Compare,
        value: f64,
    },
    /// `IsNpcInTerritory(zone, territory, template) == expected`: a living NPC of the template
    /// stands inside the event territory's fence in the NPC's space.
    NpcInTerritory {
        npc: crate::EventNpc,
        territory: u32,
        expected: bool,
    },
    /// `a OR b ...`: any of the alternatives, each a list of terms that all hold.
    Any(Vec<Vec<NpcAiCondition>>),
    /// `selector == 0`: no player satisfies the selector; the target stays.
    NoTarget(Box<NpcAiCondition>),
}

/// A skill category a target selector asks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryUse {
    pub category: i32,
    /// `None`: the player is casting such a skill now. `Some(s)`: the player started one
    /// within the last `s` seconds and after the NPC last asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_seconds: Option<u32>,
}

/// `pick` value of a target selector that chooses the first accepted player in aggro order.
pub const PICK_FIRST: u8 = 254;
/// `pick` value of a target selector that chooses any accepted player at random.
pub const PICK_RANDOM: u8 = 255;

impl NpcAiCondition {
    /// Whether it says itself how far away the target of a work may be.
    pub fn asks_for_distance(&self) -> bool {
        match self {
            Self::TargetInArea { .. }
            | Self::TargetInSector { .. }
            | Self::InSkillRange(..)
            | Self::TargetDistance { .. }
            | Self::TargetDistanceScaled { .. }
            | Self::NpcInArea { .. }
            | Self::PlayerInReaction { .. } => true,
            Self::Any(ways) => ways
                .iter()
                .all(|way| way.iter().any(Self::asks_for_distance)),
            _ => false,
        }
    }
}

/// A comparison operator of an AI `preProcess` expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Compare {
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Equal,
    NotEqual,
}

impl Compare {
    /// Splits a leading operator (`<=`, `>=`, `==`, `!=`, `<`, `>`) from `text`.
    pub fn split(text: &str) -> Option<(Self, &str)> {
        [
            ("<=", Self::LessOrEqual),
            (">=", Self::GreaterOrEqual),
            ("==", Self::Equal),
            ("!=", Self::NotEqual),
            ("<", Self::Less),
            (">", Self::Greater),
        ]
        .into_iter()
        .find_map(|(token, op)| text.strip_prefix(token).map(|rest| (op, rest)))
    }

    pub fn test(self, left: f64, right: f64) -> bool {
        match self {
            Self::Less => left < right,
            Self::LessOrEqual => left <= right,
            Self::Greater => left > right,
            Self::GreaterOrEqual => left >= right,
            Self::Equal => left == right,
            Self::NotEqual => left != right,
        }
    }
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
    /// This AI for a relative whose skills have IDs `offset` higher. `knows` tells which skills
    /// the relative has. Works without a counterpart are left out, and so is what belongs to the
    /// dungeon of this NPC: zone events, companions and fixed places. Links, patterns and
    /// triggers lose what leads to them.
    pub fn for_relative(&self, offset: i32, knows: impl Fn(u32) -> bool) -> Self {
        let moved = |id: u32| id.checked_add_signed(offset).unwrap_or_default();
        let action = |action: NpcAiAction| match action {
            NpcAiAction::Skill(id) => {
                let id = moved(id);
                knows(id).then_some(NpcAiAction::Skill(id))
            }
            NpcAiAction::Move(point) => point.relative.then_some(action),
            NpcAiAction::Event(_) | NpcAiAction::Spawn(_) => None,
            NpcAiAction::Flee(_)
            | NpcAiAction::Social(_)
            | NpcAiAction::Rotate(_)
            | NpcAiAction::Walk(_) => Some(action),
        };
        let conditions = |own: &[NpcAiCondition]| {
            let mut own = own.to_vec();
            for condition in &mut own {
                if let NpcAiCondition::TargetInSector { skill_id: id, .. }
                | NpcAiCondition::InSkillRange(id, ..) = condition
                {
                    *id = moved(*id);
                }
            }
            own
        };
        let mut ai = self.clone();
        ai.spawns.clear();
        ai.attacks.retain_mut(|work| {
            let Some(own) = action(work.action) else {
                return false;
            };
            work.action = own;
            work.anger_action = work.anger_action.and_then(action);
            work.conditions = conditions(&work.conditions);
            true
        });
        let works: HashSet<u32> = ai.attacks.iter().map(|work| work.id).collect();
        ai.triggers.retain_mut(|trigger| {
            trigger.conditions = conditions(&trigger.conditions);
            works.contains(&trigger.attack)
        });
        ai.last = ai.last.filter(|work| works.contains(work));
        if let Some(new_target) = &mut ai.new_target {
            new_target.near = new_target.near.filter(|work| works.contains(work));
            new_target.far = new_target.far.filter(|work| works.contains(work));
        }
        ai.counter_flee = ai.counter_flee.filter(|rule| works.contains(&rule.work));
        ai.cuts.retain_mut(|cut| {
            cut.conditions = conditions(&cut.conditions);
            works.contains(&cut.work)
        });
        let triggers: HashSet<u32> = ai.triggers.iter().map(|trigger| trigger.id).collect();
        for work in &mut ai.attacks {
            work.nexts.retain(|next| works.contains(&next.attack));
            work.next_trigger = work
                .next_trigger
                .filter(|link| triggers.contains(&link.trigger));
        }
        for phase in &mut ai.phases {
            phase.works.retain(|weight| works.contains(&weight.work));
            phase
                .triggers
                .retain(|weight| triggers.contains(&weight.trigger));
            phase.last = phase.last.filter(|work| works.contains(work));
            if let Some(rage) = &mut phase.rage {
                rage.last = rage.last.filter(|work| works.contains(work));
                if let Some(own) = &mut rage.works {
                    own.retain(|weight| works.contains(&weight.work));
                }
                if let Some(own) = &mut rage.triggers {
                    own.retain(|weight| triggers.contains(&weight.trigger));
                }
            }
        }
        ai
    }

    pub fn attack(&self, id: u32) -> Option<&NpcAiAttack> {
        self.attacks.iter().find(|attack| attack.id == id)
    }

    /// The works tried in `phase` with their weights, calm or enraged. The first one that can run
    /// and whose chance comes up is taken, so the order counts: that of the pattern.
    pub fn works_in(
        &self,
        phase: Option<&NpcAiPhase>,
        enraged: bool,
    ) -> Vec<(&NpcAiAttack, NpcAiWeight)> {
        match phase {
            Some(phase) => {
                let works = phase.works(enraged).iter();
                works
                    .filter_map(|&weight| Some((self.attack(weight.work)?, weight)))
                    .collect()
            }
            None => {
                let own = |work: &NpcAiAttack| NpcAiWeight {
                    work: work.id,
                    probability: work.probability,
                    distance_rate: work.distance_rate,
                };
                self.attacks.iter().map(|work| (work, own(work))).collect()
            }
        }
    }

    /// The work that plays when none of [`Self::works_in`] can.
    pub fn last_in(&self, phase: Option<&NpcAiPhase>, enraged: bool) -> Option<&NpcAiAttack> {
        let last = match phase {
            Some(phase) => {
                let rage = phase.rage.as_ref().filter(|_| enraged);
                rage.and_then(|rage| rage.last).or(phase.last)
            }
            None => self.last,
        };
        self.attack(last?)
    }

    /// The triggers tried in `phase` with their chances, in the order of the pattern.
    pub fn triggers_in(
        &self,
        phase: Option<&NpcAiPhase>,
        enraged: bool,
    ) -> Vec<(&NpcAiTrigger, f32)> {
        let own = self.triggers.iter();
        match phase {
            Some(phase) => {
                let triggers = phase.triggers(enraged).iter();
                triggers
                    .filter_map(|weight| {
                        let trigger = own.clone().find(|own| own.id == weight.trigger)?;
                        Some((trigger, weight.probability))
                    })
                    .collect()
            }
            None => own.map(|trigger| (trigger, trigger.probability)).collect(),
        }
    }

    pub fn trigger(&self, id: u32) -> Option<&NpcAiTrigger> {
        self.triggers.iter().find(|trigger| trigger.id == id)
    }

    pub fn spawn(&self, id: u32) -> Option<&NpcAiSpawn> {
        self.spawns.iter().find(|spawn| spawn.id == id)
    }

    pub fn rotation(&self, id: u32) -> Option<&NpcAiRotation> {
        self.rotations.iter().find(|rotation| rotation.id == id)
    }

    /// The pattern for pattern list `list` (the first list when `None`) at HP ratio `health`:
    /// the first non-default pattern whose range holds it, else the list's default pattern.
    /// `None` without phases, or when the list is unknown.
    pub fn phase(&self, list: Option<u32>, health: f32) -> Option<&NpcAiPhase> {
        self.phase_index(list, health)
            .and_then(|index| self.phases.get(index))
    }

    /// The index in `phases` of [`Self::phase`].
    pub fn phase_index(&self, list: Option<u32>, health: f32) -> Option<usize> {
        let list = list.or_else(|| self.phases.first().map(|phase| phase.list))?;
        let in_list = || {
            self.phases
                .iter()
                .enumerate()
                .filter(move |(_, phase)| phase.list == list)
        };
        in_list()
            .find(|(_, phase)| {
                !phase.default
                    && health >= phase.min_health
                    && (health < phase.max_health || (phase.max_health >= 1.0 && health >= 1.0))
            })
            .or_else(|| in_list().find(|(_, phase)| phase.default))
            .map(|(index, _)| index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boss_without_an_ai_borrows_the_one_of_its_relative() {
        let directory = tempfile::tempdir().unwrap();
        let row = |zone, id| format!("{zone}\t{id}\t61\t20\t4000\t1\t0\tBoss\n");
        let skills = |zone: u16, id: u32, own: [u32; 2]| {
            let own = own.map(|skill| {
                format!(
                    r#"{{"SkillId":{skill},"DurationMs":1000,"HitDelayMs":0,"AttackRange":100.0}}"#
                )
            });
            let own = own.join(",");
            format!(r#"{{"HuntingZoneId":{zone},"TemplateId":{id},"Skills":[{own}]}}"#)
        };
        let npcs = format!("header\n{}{}{}", row(1, 10), row(2, 20), row(2, 30));
        let attacks = [
            (1, 10, [1101, 1102]),
            (2, 20, [3101, 3102]),
            (2, 30, [3101, 3102]),
        ];
        let attacks = attacks
            .map(|(zone, id, own)| skills(zone, id, own))
            .join(",");
        for (name, text) in [
            ("npcs.tsv", npcs),
            ("npc_skills.json", format!("[{attacks}]")),
        ] {
            std::fs::write(directory.path().join(name), text).unwrap();
        }
        let mut catalog = crate::RuntimeCatalog::from_cache(directory.path()).unwrap();
        let work = |id: u32| {
            format!(
                r#"{{"id":{id},"action":{{"skill":{}}},"probability":1.0,"distanceRate":1.0,
                    "cooldownMs":0,"conditions":[]}}"#,
                1100 + id
            )
        };
        let own = r#"{"npc":{"huntingZoneId":2,"templateId":30},"flee":null,"attacks":[]}"#;
        let ai = format!(
            r#"{{"npc":{{"huntingZoneId":1,"templateId":10}},"flee":null,"attacks":[{},{}]}}"#,
            work(1),
            work(2)
        );
        let relative = |id: u32| {
            format!(
                r#"{{"npc":{{"huntingZoneId":2,"templateId":{id}}},"skillOffset":2000,
                    "relative":{{"huntingZoneId":1,"templateId":10}},"unlike":[3102]}}"#
            )
        };
        let content = format!(
            r#"{{"npcCombatAi":[{ai},{own}],"npcAiRelatives":[{},{}]}}"#,
            relative(20),
            relative(30)
        );
        catalog.apply_world_content(&content).unwrap();
        let works = |template_id| {
            let key = crate::QuestNpc {
                hunting_zone_id: 2,
                template_id,
            };
            let ai = &catalog.combat.npc(key).unwrap().behavior.combat_ai;
            let works = ai.as_ref().unwrap().attacks.iter();
            works.map(|work| work.action).collect::<Vec<_>>()
        };
        assert_eq!(works(20), [NpcAiAction::Skill(3101)]);
        assert!(works(30).is_empty(), "its own AI goes first");
    }

    #[test]
    fn a_relative_gets_the_works_its_skills_allow() {
        let ai: NpcCombatAi = serde_json::from_str(
            r#"{"flee": null, "newTarget": {"near": 1, "far": 3},
              "cuts": [{"work": 2}, {"work": 3}], "attacks": [
                {"id": 1, "action": {"skill": 1101}, "angerAction": {"skill": 2101},
                 "probability": 1.0, "distanceRate": 1.0, "cooldownMs": 0,
                 "conditions": [{"inSkillRange": [1102, 1.0, 1.0]}],
                 "nexts": [{"attack": 2, "probability": 0.5}, {"attack": 3, "probability": 0.5}],
                 "nextTrigger": {"trigger": 1, "probability": 1.0}},
                {"id": 2, "action": {"skill": 1102}, "probability": 0.0, "distanceRate": 1.0,
                 "cooldownMs": 0, "conditions": [],
                 "nextTrigger": {"trigger": 2, "probability": 1.0}},
                {"id": 3, "action": {"skill": 1103}, "probability": 0.0, "distanceRate": 1.0,
                 "cooldownMs": 0, "conditions": []},
                {"id": 4, "action": {"event": 601}, "probability": 1.0, "distanceRate": 1.0,
                 "cooldownMs": 0, "conditions": []},
                {"id": 5, "action": {"social": 4}, "probability": 1.0, "distanceRate": 1.0,
                 "cooldownMs": 0, "conditions": []},
                {"id": 6, "action": {"move": {"x": 5.0, "y": 5.0, "z": 0.0}}, "probability": 1.0,
                 "distanceRate": 1.0, "cooldownMs": 0, "conditions": []}],
              "triggers": [
                {"id": 1, "attack": 2, "probability": 1.0, "cooldownMs": 0, "conditions": []},
                {"id": 2, "attack": 3, "probability": 1.0, "cooldownMs": 0, "conditions": []}],
              "phases": [{"list": 1, "works": [
                  {"work": 1, "probability": 1.0, "distanceRate": 1.0},
                  {"work": 3, "probability": 1.0, "distanceRate": 1.0}],
                "rage": {"works": [{"work": 3, "probability": 1.0, "distanceRate": 1.0},
                    {"work": 2, "probability": 0.5, "distanceRate": 1.0}]},
                "triggers": [{"trigger": 1, "probability": 1.0},
                    {"trigger": 2, "probability": 1.0}]}]}"#,
        )
        .unwrap();
        let ai = ai.for_relative(2000, |id| [3101, 3102].contains(&id));
        let works: Vec<_> = ai
            .attacks
            .iter()
            .map(|work| (work.id, work.action))
            .collect();
        assert_eq!(
            works,
            [
                (1, NpcAiAction::Skill(3101)),
                (2, NpcAiAction::Skill(3102)),
                (5, NpcAiAction::Social(4)),
            ]
        );
        let first = &ai.attacks[0];
        assert!(first.anger_action.is_none(), "it has no 4101");
        assert!(matches!(
            first.conditions[..],
            [NpcAiCondition::InSkillRange(3102, ..)]
        ));
        let nexts: Vec<_> = first.nexts.iter().map(|next| next.attack).collect();
        assert_eq!(nexts, [2]);
        assert_eq!(first.next_trigger.unwrap().trigger, 1);
        assert!(ai.attacks[1].next_trigger.is_none());
        let triggers: Vec<_> = ai.triggers.iter().map(|trigger| trigger.id).collect();
        assert_eq!(triggers, [1]);
        assert_eq!(ai.phases[0].works.len(), 1);
        let new_target = ai.new_target.unwrap();
        assert_eq!((new_target.near, new_target.far), (Some(1), None));
        assert_eq!(ai.cuts.iter().map(|cut| cut.work).collect::<Vec<_>>(), [2]);
        assert_eq!(ai.phases[0].triggers.len(), 1);
        let chosen = |enraged| {
            let works = ai.works_in(ai.phases.first(), enraged).into_iter();
            works.map(|(work, _)| work.id).collect::<Vec<_>>()
        };
        assert_eq!((chosen(false), chosen(true)), (vec![1], vec![2]));
        // Nothing is said of the triggers of its rage.
        assert_eq!(ai.triggers_in(ai.phases.first(), true).len(), 1);
    }
}
