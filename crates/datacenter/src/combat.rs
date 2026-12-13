// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, fs, io, path::Path, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    QuestNpc,
    cache::{null_to_default, read_json},
};

pub(crate) const NPC_TABLE_HEADER: &str = "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\tappear_quest_id\tappear_quest_task_id\thide_quest_id\thide_quest_task_id\texp\thide_at_task_start\tattack\tdefence\tsize\twide_broadcaster\twalk_speed\trun_speed\thit_cylinders";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillImpact {
    #[serde(default, deserialize_with = "null_to_default")]
    pub delay_ms: i32,
    #[serde(default = "default_one_f32")]
    pub damage_multiplier: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub areas: Vec<SkillArea>,
    /// Hit power of the strongest area at this time: `totalAtk × Effect@atk` when the share
    /// is in `[0, 1]` and the skill has a positive `totalAtk`, otherwise the raw `Effect@atk`.
    #[serde(default)]
    pub power: f64,
    /// `Targeting@id` of the strongest area. Targetings sharing a positive ID are one hit: a
    /// later slice (a sweep, or the same area again) only reaches targets the earlier ones
    /// missed. `-1` marks an independent hit; `0` is a catalog from before this field.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub targeting_id: i32,
    /// A `super_armor_reflect` targeting: a reaction to striking super armor, not a hit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub super_armor_reflect: bool,
}

fn is_zero_i32(value: &i32) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillArea {
    pub radius: f32,
    #[serde(default)]
    pub min_radius: f32,
    #[serde(default = "default_full_angle")]
    pub angle: f32,
    #[serde(default)]
    pub offset: f32,
    #[serde(default)]
    pub offset_angle: f32,
    #[serde(default)]
    pub rotate_angle: f32,
    #[serde(default)]
    pub max_targets: i32,
    /// Authored `Effect@atk`: the share of the skill's `totalAtk` dealt by this area.
    #[serde(default)]
    pub atk: f32,
    /// Authored `Area@subIgnoreDefence`: a block does not stop a hit from this area.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_defence: bool,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProjectileSpec {
    pub speed: f32,
    pub range: f32,
    pub radius: f32,
    #[serde(default)]
    pub launch_delay_ms: i32,
    #[serde(default)]
    pub visual_skill_id: u32,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillAnimSeq {
    #[serde(default, deserialize_with = "null_to_default")]
    pub duration_ms: u32,
    #[serde(default = "default_one_f32")]
    pub xy_rate: f32,
    #[serde(default = "default_one_f32")]
    pub z_rate: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub distance: f32,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PlayerSkill {
    pub template_id: u32,
    pub skill_id: u32,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub categories: Vec<i32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub redirect_skill_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mp_cost: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hp_cost: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamina_cost: Option<i32>,
    /// Time after this skill spends stamina before the pool regenerates again. GF strips the
    /// historical `stRecoveryDelay`; `combat/stamina_recovery_delays.tsv` restores it.
    #[serde(default, skip_serializing_if = "zero_u32")]
    pub stamina_recovery_delay_ms: u32,
    /// Authored `Property@afterDefenceSuccess="onlyAfter"`: the skill (Riposte, Shield
    /// Counter) can only follow a successful block.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_after_defence: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cooldown_ms: i32,
    /// Authored `showCoolTime`: the cooldown the client displays for a skill without its own
    /// `coolTime`, such as the first part of a chained dash whose follow-up holds the real one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub show_cooldown_ms: i32,
    #[serde(default = "default_one")]
    pub max_stacks: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cooldown_group: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub shared_cooldown_ms: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub invincible_ms: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_invincibility: Option<HitInvincibility>,
    /// Block stance of an authored defence skill (`Property@defence`): while the skill is
    /// held, attacks it covers are blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defence: Option<SkillDefence>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hit_delay_ms: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub attack_range: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub attack_angle: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub offset_distance: f32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub is_non_damaging: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hit_on_release: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub moves_caster: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub root_motion_distance: f32,
    #[serde(default = "default_one_f32")]
    pub damage_multiplier: f32,
    #[serde(default = "default_one_f32")]
    pub physical_factor: f32,
    #[serde(default = "default_one_f32")]
    pub magical_factor: f32,
    #[serde(default = "default_crit_bp")]
    pub critical_chance_basis_points: u32,
    /// Authored `totalAtk`.
    #[serde(default)]
    pub total_atk: f64,
    /// Authored `skillDamageType`.
    #[serde(default)]
    pub damage_type: DamageType,
    #[serde(default, deserialize_with = "null_to_default")]
    pub impacts: Vec<SkillImpact>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub stage_durations_ms: Vec<i32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub stage_anim_seqs: Vec<Vec<SkillAnimSeq>>,
    #[serde(default)]
    pub next_skill_id: u32,
    #[serde(default, skip_serializing_if = "zero_u32")]
    pub connect_next_skill_id: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_connect: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_held: bool,
    #[serde(default, skip_serializing_if = "zero_u32")]
    pub rear_cancel_ms: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<SkillConnection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_effect: Option<SelfAbnormality>,
    #[serde(default)]
    pub projectile: Option<ProjectileSpec>,
    /// Abnormalities the skill applies to its caster: `Targeting` areas of type `me` at their
    /// targeting time, and `abnormalityOnShot` at its invoke time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub self_abnormalities: Vec<SelfAbnormality>,
    /// Abnormalities the skill applies to the enemies a targeting strikes (`Targeting` areas
    /// of type `enemy` or `enemyOrPvp`), at that targeting's time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_abnormalities: Vec<TargetAbnormality>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub struct TargetAbnormality {
    pub delay_ms: u32,
    pub abnormality_id: u32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillDefence {
    /// Authored `Defence@allDirection`: blocks attacks from every side, not only the front.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_direction: bool,
    /// Stamina the held stance spends: the repeating `Targeting` (`interval`, `until=-1`)
    /// with a `Cost@st`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamina_drain: Option<StaminaDrain>,
}

/// Stamina a held skill spends: `amount` at `first_ms` after the start, then every
/// `interval_ms` while it is held.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct StaminaDrain {
    pub amount: i32,
    pub first_ms: u32,
    pub interval_ms: u32,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct HitInvincibility {
    pub start_ms: u32,
    pub end_ms: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exception_categories: Vec<i32>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillConnection {
    pub skill_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_abnormality: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_categories: Vec<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_categories: Vec<i32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SelfAbnormality {
    pub delay_ms: u32,
    pub abnormality_id: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_hit: bool,
}

/// `skillDamageType` of a skill.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum DamageType {
    #[default]
    None,
    Physical,
    Magical,
}

impl DamageType {
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "physical" => Self::Physical,
            "magical" => Self::Magical,
            _ => Self::None,
        }
    }
}

/// NPC `size` used by the critical power multiplier.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub enum NpcSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl NpcSize {
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "small" => Self::Small,
            "large" => Self::Large,
            _ => Self::Medium,
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::Small => 0,
            Self::Medium => 1,
            Self::Large => 2,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Small,
            2 => Self::Large,
            _ => Self::Medium,
        }
    }
}

fn default_crit_bp() -> u32 {
    2500
}

fn default_one() -> i32 {
    1
}

fn default_one_f32() -> f32 {
    1.0
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct LootRule {
    #[serde(alias = "itemId")]
    pub item_id: u32,
    #[serde(alias = "minAmount", default = "default_one")]
    pub min_amount: i32,
    #[serde(alias = "maxAmount", default = "default_one")]
    pub max_amount: i32,
    #[serde(alias = "chanceBasisPoints", default = "default_ten_thousand")]
    pub chance_basis_points: u32,
}

fn default_ten_thousand() -> u32 {
    10_000
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcBehaviorRule {
    #[serde(alias = "aggressive", default)]
    pub aggressive: bool,
    #[serde(alias = "passiveCaution", default)]
    pub passive_caution: bool,
    #[serde(alias = "aggroRadius", default)]
    pub aggro_radius: f32,
    #[serde(alias = "alertRadius", default)]
    pub alert_radius: f32,
    #[serde(alias = "alertAngle", default = "default_full_angle")]
    pub alert_angle: f32,
    #[serde(alias = "viewAngle", default = "default_full_angle")]
    pub view_angle: f32,
    #[serde(alias = "attackRange", default = "default_attack_range")]
    pub attack_range: f32,
    #[serde(alias = "leashRange", default = "default_leash_range")]
    pub leash_range: f32,
    #[serde(alias = "respawnMs", default = "default_respawn_ms")]
    pub respawn_ms: u64,
    #[serde(alias = "attackDamage", default)]
    pub attack_damage: i64,
    #[serde(alias = "attackCooldownMs", default = "default_attack_cooldown_ms")]
    pub attack_cooldown_ms: u64,
    #[serde(alias = "attackPriority", default)]
    pub attack_priority: Vec<u32>,
    #[serde(alias = "attackPhases", default)]
    pub attack_phases: Vec<NpcAttackPhase>,
    /// Historical peace-state `RandomMove` from the NPC's AI.
    #[serde(skip)]
    pub random_move: Option<NpcRandomMove>,
    /// Historical peace-state ambient speech balloons (`popupMsg`/`msgProb`/`msgInterval`).
    #[serde(skip)]
    pub balloon: Option<NpcBalloonRule>,
    #[serde(skip)]
    pub combat_ai: Option<crate::NpcCombatAi>,
}

/// Peace-state ambient speech balloon emitted periodically via `S_QUEST_BALLOON` (`@npc:<id>`).
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcBalloonRule {
    pub interval_ms: u64,
    pub probability: f32,
    #[serde(default)]
    pub messages: Vec<i32>,
}

/// Peace-state wandering: every `check_interval_ms` the NPC walks a random
/// `min_distance..=max_distance` step inside `radius` of its spawn with `move_probability`,
/// otherwise plays one of `socials` with `social_probability`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcRandomMove {
    pub check_interval_ms: u64,
    pub move_probability: f32,
    pub social_probability: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub radius: f32,
    #[serde(default)]
    pub socials: Vec<u32>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcAttackPhase {
    #[serde(alias = "healthPercentAtMost")]
    pub health_percent_at_most: u8,
    #[serde(alias = "attackPriority")]
    pub attack_priority: Vec<u32>,
}

fn default_full_angle() -> f32 {
    360.0
}

fn default_attack_range() -> f32 {
    140.0
}

/// NPCs without an authored return distance use the world default (`Aggro@returnDistance`).
fn default_leash_range() -> f32 {
    tera_assets::constant("aggro_return_distance") as f32
}

fn default_respawn_ms() -> u64 {
    15_000
}

pub(crate) fn is_zero_f32(value: &f32) -> bool {
    *value == 0.0
}

pub(crate) fn is_zero(value: &i32) -> bool {
    *value == 0
}

fn zero_u32(value: &u32) -> bool {
    *value == 0
}

fn default_attack_cooldown_ms() -> u64 {
    2_200
}

impl Default for NpcBehaviorRule {
    fn default() -> Self {
        Self {
            aggressive: false,
            passive_caution: false,
            aggro_radius: 0.0,
            alert_radius: 0.0,
            alert_angle: 360.0,
            view_angle: 360.0,
            attack_range: default_attack_range(),
            leash_range: default_leash_range(),
            respawn_ms: default_respawn_ms(),
            attack_damage: 0,
            attack_cooldown_ms: default_attack_cooldown_ms(),
            attack_priority: Vec::new(),
            attack_phases: Vec::new(),
            random_move: None,
            balloon: None,
            combat_ai: None,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ConfiguredNpcRule {
    #[serde(alias = "npc")]
    pub npc: QuestNpc,
    #[serde(alias = "name", default)]
    pub name: String,
    #[serde(alias = "level", default = "default_one")]
    pub level: i32,
    #[serde(alias = "maxHp", default = "default_npc_hp")]
    pub max_hp: i64,
    #[serde(alias = "shapeId", default)]
    pub shape_id: u32,
    #[serde(alias = "isVillager", default)]
    pub is_villager: bool,
    #[serde(alias = "isBoss", default)]
    pub is_boss: bool,
    #[serde(alias = "exp", default)]
    pub exp: i64,
    #[serde(alias = "behavior", default)]
    pub behavior: NpcBehaviorRule,
    #[serde(alias = "loot", default)]
    pub loot: Vec<LootRule>,
    #[serde(alias = "spawns", default)]
    pub spawns: Vec<ConfiguredSpawn>,
}

fn default_npc_hp() -> i64 {
    1_000
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ConfiguredSpawn {
    #[serde(alias = "zoneId")]
    pub zone_id: i32,
    #[serde(alias = "x")]
    pub x: f32,
    #[serde(alias = "y")]
    pub y: f32,
    #[serde(alias = "z")]
    pub z: f32,
    #[serde(alias = "heading", default)]
    pub heading: i16,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NpcLootItem {
    pub item_id: u32,
    pub min_amount: i32,
    pub max_amount: i32,
    /// Relative selection weight within its bag (`Item@probability`, scaled to basis points).
    pub weight_bp: u32,
}

/// One monster loot bag: it drops with `chance_bp` and then yields one item picked by weight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NpcLootBag {
    /// Drop chance in basis points (`0..=10_000`, from `GoldBag@probability` / `ItemBag@probability`).
    pub chance_bp: u32,
    /// The shared item list of this bag (`lootBags`).
    pub items: Arc<[NpcLootItem]>,
}

#[derive(Clone)]
pub struct NpcTemplate {
    pub key: QuestNpc,
    pub name: String,
    pub shape_id: u32,
    pub level: i32,
    pub max_hp: i64,
    pub is_villager: bool,
    pub is_boss: bool,
    pub exp: i64,
    pub appear_quest_id: i32,
    pub appear_quest_task_id: i32,
    pub hide_quest_id: i32,
    pub hide_quest_task_id: i32,
    pub hide_at_task_start: bool,
    /// The NPC appears once its appear task is complete instead of when that task starts.
    /// Objective markers use this window: they float over the next task's target.
    pub appear_after_task: bool,
    pub behavior: NpcBehaviorRule,
    pub loot: Option<Vec<LootRule>>,
    /// Weighted monster loot bags imported from `ECompensation_*.xml`.
    pub loot_bags: Vec<NpcLootBag>,
    /// Authored `Stat@atk`.
    pub attack: f32,
    /// Authored `Stat@def`.
    pub defence: f32,
    pub size: NpcSize,
    /// `isWideBroadcaster`: seen from twice the normal area-of-interest distance.
    pub wide_broadcaster: bool,
    pub walk_speed: i16,
    pub run_speed: i16,
    pub hit_cylinders: Vec<HitCylinder>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct HitCylinder {
    pub radius: f32,
    pub angle: f32,
    pub distance: f32,
    pub z: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct NpcSpawn {
    pub zone_id: i32,
    pub npc: QuestNpc,
    pub xyz: [f32; 3],
    pub heading: i16,
    pub passive: bool,
    pub patrol_points: Vec<[f32; 3]>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcAttackSkill {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaction_skill_id: Option<u32>,
    pub skill_id: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<i32>,
    #[serde(
        default = "default_npc_duration_ms",
        deserialize_with = "null_to_default"
    )]
    pub duration_ms: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub hit_delay_ms: u64,
    #[serde(default = "default_attack_range", deserialize_with = "null_to_default")]
    pub attack_range: f32,
    #[serde(default = "default_one_f32")]
    pub damage_multiplier: f32,
    /// Authored `totalAtk`.
    #[serde(default)]
    pub total_atk: f64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub impacts: Vec<SkillImpact>,
    /// Duration of each authored stage in milliseconds.
    #[serde(default, deserialize_with = "null_to_default")]
    pub stage_durations_ms: Vec<i32>,
    /// Animation sequences of each stage.
    #[serde(default, deserialize_with = "null_to_default")]
    pub stage_anim_seqs: Vec<Vec<SkillAnimSeq>>,
    #[serde(default)]
    pub root_motion_distance: f32,
    /// Authored `Skill@ignoreDefence`: no block stops this attack.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_defence: bool,
    #[serde(default, skip_serializing_if = "NpcAttackFallbacks::is_empty")]
    pub fallbacks: NpcAttackFallbacks,
    /// The skill authors `totalAtk="0"`: a roar, back jump or summon motion that only AI works
    /// and scripted phases play.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub motion_only: bool,
}

impl NpcAttackSkill {
    /// Whether the skill can be chosen as an attack.
    pub fn deals_damage(&self) -> bool {
        !self.motion_only
    }

    /// Whether the skill can hit anything: an attack, or authored hit areas without `totalAtk`
    /// (guards and quest companions author their attacks on monsters this way).
    pub fn hits(&self) -> bool {
        self.deals_damage() || !self.impacts.is_empty()
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct NpcAttackFallbacks {
    pub hit_delay: bool,
    pub range: bool,
}

impl NpcAttackFallbacks {
    fn is_empty(&self) -> bool {
        !self.hit_delay && !self.range
    }
}

fn default_npc_duration_ms() -> u64 {
    1_400
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct NpcSkillGroup {
    pub(crate) hunting_zone_id: u16,
    pub(crate) template_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(crate) skills: Vec<NpcAttackSkill>,
}

#[derive(Default)]
pub struct CombatCatalog {
    player_skills: HashMap<(u32, u32), PlayerSkill>,
    cooldown_redirects: HashMap<(u32, u32), PlayerSkill>,
    change_skill_buttons: HashMap<(u32, u32), u32>,
    npc_attack_skills: HashMap<QuestNpc, Vec<NpcAttackSkill>>,
    npcs: HashMap<QuestNpc, NpcTemplate>,
    spawns_by_zone: HashMap<i32, Vec<NpcSpawn>>,
    dungeon_events: crate::DungeonEvents,
}

impl CombatCatalog {
    pub(crate) fn player_skill_count(&self) -> usize {
        self.player_skills.len()
    }

    pub fn from_cache(directory: &Path) -> io::Result<Self> {
        let player_skills: HashMap<(u32, u32), PlayerSkill> =
            read_json::<Vec<PlayerSkill>>(&directory.join("player_skills.json"))?
                .into_iter()
                .map(|skill| ((skill.template_id, skill.skill_id), skill))
                .collect();
        let mut redirect_groups: HashMap<(u32, u32), Vec<PlayerSkill>> = HashMap::new();
        for skill in player_skills.values() {
            if skill.cooldown_ms > 0 && skill.redirect_skill_id != 0 {
                redirect_groups
                    .entry((skill.template_id, skill.redirect_skill_id))
                    .or_default()
                    .push(skill.clone());
            }
        }
        let cooldown_redirects = redirect_groups
            .into_iter()
            .filter_map(|(key, mut group)| (group.len() == 1).then(|| (key, group.remove(0))))
            .collect();
        let mut change_skills = HashMap::new();
        for skill in player_skills
            .values()
            .filter(|skill| skill.redirect_skill_id != 0 && skill.stage_durations_ms.is_empty())
        {
            let aliases = std::iter::once(skill.redirect_skill_id).chain(
                skill
                    .connections
                    .iter()
                    .filter(|rule| rule.required_abnormality.is_some())
                    .map(|rule| rule.skill_id),
            );
            for alias in aliases {
                let entry = change_skills
                    .entry((skill.template_id, alias))
                    .or_insert(skill.skill_id);
                if *entry != skill.skill_id {
                    *entry = 0;
                }
            }
        }
        change_skills.retain(|_, id| *id != 0);
        let npc_attack_skills: HashMap<QuestNpc, Vec<NpcAttackSkill>> =
            read_json::<Vec<NpcSkillGroup>>(&directory.join("npc_skills.json"))?
                .into_iter()
                .filter(|g| !g.skills.is_empty())
                .map(|g| {
                    (
                        QuestNpc {
                            hunting_zone_id: g.hunting_zone_id,
                            template_id: g.template_id,
                        },
                        g.skills,
                    )
                })
                .collect();
        let npcs = load_npcs_tsv(&directory.join("npcs.tsv"))?;
        let mut spawns_by_zone = load_spawns_tsv(&directory.join("spawns.tsv"))?;
        load_ambient_npcs(&directory.join("ambient_npcs.json"), &mut spawns_by_zone)?;
        Ok(Self {
            player_skills,
            cooldown_redirects,
            change_skill_buttons: change_skills,
            npc_attack_skills,
            npcs,
            spawns_by_zone,
            dungeon_events: Default::default(),
        })
    }

    pub fn apply_npc_rules(&mut self, rules: Vec<ConfiguredNpcRule>) {
        for rule in rules {
            let entry = self.npcs.entry(rule.npc).or_insert_with(|| NpcTemplate {
                key: rule.npc,
                name: rule.name.clone(),
                shape_id: rule.shape_id,
                level: rule.level.max(1),
                max_hp: rule.max_hp.max(1),
                is_villager: rule.is_villager,
                is_boss: rule.is_boss,
                exp: rule.exp.max(0),
                appear_quest_id: 0,
                appear_quest_task_id: 0,
                hide_quest_id: 0,
                hide_quest_task_id: 0,
                hide_at_task_start: false,
                appear_after_task: false,
                behavior: rule.behavior.clone(),
                loot: None,
                loot_bags: Vec::new(),
                attack: 0.0,
                defence: 0.0,
                size: NpcSize::default(),
                wide_broadcaster: false,
                walk_speed: 0,
                run_speed: 0,
                hit_cylinders: Vec::new(),
            });
            if !rule.name.is_empty() {
                entry.name = rule.name;
            }
            if rule.shape_id != 0 {
                entry.shape_id = rule.shape_id;
            }
            if rule.level > 0 {
                entry.level = rule.level;
            }
            if rule.max_hp > 0 {
                entry.max_hp = rule.max_hp;
            }
            entry.is_villager = rule.is_villager;
            entry.is_boss = rule.is_boss;
            if rule.exp > 0 {
                entry.exp = rule.exp;
            }
            entry.behavior = rule.behavior;
            if !rule.loot.is_empty() {
                entry.loot = Some(rule.loot);
            }
            for spawn in rule.spawns {
                self.spawns_by_zone
                    .entry(spawn.zone_id)
                    .or_default()
                    .push(NpcSpawn {
                        zone_id: spawn.zone_id,
                        npc: rule.npc,
                        xyz: [spawn.x, spawn.y, spawn.z],
                        heading: spawn.heading,
                        passive: false,
                        patrol_points: Vec::new(),
                    });
            }
        }
    }

    pub fn player_skill(&self, template_id: u32, skill_id: u32) -> Option<&PlayerSkill> {
        self.player_skills.get(&(template_id, skill_id))
    }

    pub fn skill_cooldown(&self, template_id: u32, skill_id: u32) -> Option<&PlayerSkill> {
        self.cooldown_redirects
            .get(&(template_id, skill_id))
            .or_else(|| self.player_skill(template_id, skill_id))
    }

    pub fn change_skill_button(&self, template_id: u32, skill_id: u32) -> Option<u32> {
        self.change_skill_buttons
            .get(&(template_id, skill_id))
            .copied()
    }

    pub fn npc(&self, key: QuestNpc) -> Option<&NpcTemplate> {
        self.npcs.get(&key)
    }

    pub fn npc_attack_skills(&self, key: QuestNpc) -> &[NpcAttackSkill] {
        self.npc_attack_skills.get(&key).map_or(&[], Vec::as_slice)
    }

    pub fn npc_template_count(&self) -> usize {
        self.npcs.len()
    }

    pub fn dungeon_events(&self) -> &crate::DungeonEvents {
        &self.dungeon_events
    }

    pub fn spawns(&self, zone_id: i32) -> &[NpcSpawn] {
        self.spawns_by_zone.get(&zone_id).map_or(&[], Vec::as_slice)
    }

    /// Every authored spawn with its continent.
    pub fn all_spawns(&self) -> impl Iterator<Item = (i32, &NpcSpawn)> {
        self.spawns_by_zone
            .iter()
            .flat_map(|(&zone, spawns)| spawns.iter().map(move |spawn| (zone, spawn)))
    }
}

pub(crate) fn load_npcs_tsv(path: &Path) -> io::Result<HashMap<QuestNpc, NpcTemplate>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error),
    };
    let mut npcs = HashMap::new();
    for line in text.lines().skip(1) {
        let parts: Vec<_> = line.split('\t').collect();
        if parts.len() < 8 {
            continue;
        }
        let Ok(hunting_zone_id) = parts[0].parse::<u16>() else {
            continue;
        };
        let Ok(template_id) = parts[1].parse::<u32>() else {
            continue;
        };
        let shape_id = parts[2].parse::<u32>().unwrap_or(0);
        let level = parts[3].parse::<i32>().unwrap_or(1).max(1);
        let max_hp = parts[4].parse::<i64>().unwrap_or(1_000).max(1);
        let is_villager = parts[6] == "1";
        let name = parts[7].to_string();
        let appear_quest_id = parts
            .get(8)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let appear_quest_task_id = parts
            .get(9)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let hide_quest_id = parts
            .get(10)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let hide_quest_task_id = parts
            .get(11)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let exp = parts
            .get(12)
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
            .max(0);
        let hide_at_task_start = parts.get(13).is_some_and(|&s| s == "1");
        let float = |index: usize| {
            parts
                .get(index)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .unwrap_or(0.0)
        };
        let size = parts
            .get(16)
            .and_then(|s| s.parse::<u8>().ok())
            .map_or_else(NpcSize::default, NpcSize::from_code);
        let key = QuestNpc {
            hunting_zone_id,
            template_id,
        };
        npcs.insert(
            key,
            NpcTemplate {
                key,
                name,
                shape_id,
                level,
                max_hp,
                is_villager,
                is_boss: false,
                exp,
                appear_quest_id,
                appear_quest_task_id,
                hide_quest_id,
                hide_quest_task_id,
                hide_at_task_start,
                appear_after_task: false,
                behavior: NpcBehaviorRule::default(),
                loot: None,
                loot_bags: Vec::new(),
                attack: float(14),
                defence: float(15),
                size,
                wide_broadcaster: parts.get(17).is_some_and(|&s| s == "1"),
                // GF DataCenter strips `Stat@walkSpeed`/`runSpeed` (leaving only `NpcShape`
                // animation reference speeds in older catalogs), so resolve authored gameplay
                // speeds from `assets/game/combat/npc_speeds.tsv`.
                walk_speed: tera_assets::npc_speeds(hunting_zone_id, template_id).0,
                run_speed: tera_assets::npc_speeds(hunting_zone_id, template_id).1,
                hit_cylinders: parts
                    .get(20)
                    .filter(|text| !text.is_empty())
                    .map(|text| serde_json::from_str(text))
                    .transpose()?
                    .unwrap_or_default(),
            },
        );
    }
    Ok(npcs)
}

fn load_spawns_tsv(path: &Path) -> io::Result<HashMap<i32, Vec<NpcSpawn>>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(error) => return Err(error),
    };
    let mut spawns: HashMap<i32, Vec<NpcSpawn>> = HashMap::new();
    for line in text.lines().skip(1) {
        let parts: Vec<_> = line.split('\t').collect();
        if parts.len() < 6 {
            continue;
        }
        let (Ok(zone_id), Ok(hunting_zone_id), Ok(template_id), Ok(x), Ok(y), Ok(z)) = (
            parts[0].parse::<i32>(),
            parts[1].parse::<u16>(),
            parts[2].parse::<u32>(),
            parts[3].parse::<f32>(),
            parts[4].parse::<f32>(),
            parts[5].parse::<f32>(),
        ) else {
            continue;
        };
        spawns.entry(zone_id).or_default().push(NpcSpawn {
            zone_id,
            npc: QuestNpc {
                hunting_zone_id,
                template_id,
            },
            xyz: [x, y, z],
            heading: 0,
            passive: false,
            patrol_points: Vec::new(),
        });
    }
    Ok(spawns)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AmbientNpcEntry {
    spawn: AmbientNpcSpawn,
    #[serde(default)]
    heading: i16,
    #[serde(default, deserialize_with = "null_to_default")]
    patrol_points: Vec<crate::QuestPosition>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AmbientNpcSpawn {
    continent_id: i32,
    hunting_zone_id: u16,
    template_id: u32,
    x: f32,
    y: f32,
    z: f32,
}

fn load_ambient_npcs(path: &Path, spawns: &mut HashMap<i32, Vec<NpcSpawn>>) -> io::Result<()> {
    let entries = read_json::<Vec<AmbientNpcEntry>>(path)?;
    for entry in entries {
        let zone_id = entry.spawn.continent_id;
        let patrol_points = entry
            .patrol_points
            .into_iter()
            .filter(|point| point.zone_id == zone_id)
            .map(|point| [point.x, point.y, point.z])
            .filter(|point| point.iter().all(|coordinate| coordinate.is_finite()))
            .collect();
        spawns.entry(zone_id).or_default().push(NpcSpawn {
            zone_id,
            npc: QuestNpc {
                hunting_zone_id: entry.spawn.hunting_zone_id,
                template_id: entry.spawn.template_id,
            },
            xyz: [entry.spawn.x, entry.spawn.y, entry.spawn.z],
            heading: entry.heading,
            passive: true,
            patrol_points,
        });
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldContentFile {
    #[serde(default)]
    npc_phases: Vec<WorldNpcPhase>,
    #[serde(default)]
    npc_placements: Vec<WorldNpcPlacement>,
    #[serde(default)]
    npc_perceptions: Vec<WorldNpcPerception>,
    #[serde(default)]
    npc_patrols: Vec<WorldNpcPatrol>,
    #[serde(default)]
    npc_random_moves: Vec<WorldNpcRandomMove>,
    #[serde(default)]
    npc_balloons: Vec<WorldNpcBalloon>,
    #[serde(default)]
    loot_bags: Vec<WorldLootBag>,
    #[serde(default)]
    npc_loot: Vec<WorldNpcLoot>,
    #[serde(default)]
    npc_combat_ai: Vec<WorldNpcCombatAi>,
    #[serde(default)]
    dungeon_events: Vec<crate::DungeonEvent>,
    #[serde(default)]
    event_territories: Vec<crate::EventTerritory>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcLoot {
    npc: WorldNpcKey,
    #[serde(default)]
    bags: Vec<WorldNpcLootBag>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcLootBag {
    chance_bp: u32,
    /// ID of the shared item list in `lootBags`.
    bag: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldLootBag {
    id: u32,
    items: Vec<NpcLootItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcBalloon {
    npc: WorldNpcKey,
    #[serde(flatten)]
    balloon: NpcBalloonRule,
}

#[derive(Deserialize)]
struct WorldNpcCombatAi {
    npc: WorldNpcKey,
    #[serde(flatten)]
    profile: crate::NpcCombatAi,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcRandomMove {
    npc: WorldNpcKey,
    #[serde(flatten)]
    random_move: NpcRandomMove,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcPatrol {
    npc: WorldNpcKey,
    zone_id: i32,
    points: Vec<[f32; 3]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcPerception {
    npc: WorldNpcKey,
    #[serde(default)]
    shape_id: u32,
    perception: WorldPerceptionSpec,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldPerceptionSpec {
    #[serde(default)]
    alert_radius: f32,
    #[serde(default = "default_full_angle")]
    alert_angle: f32,
    #[serde(default)]
    view_radius: f32,
    #[serde(default = "default_full_angle")]
    view_angle: f32,
    #[serde(default)]
    aggressive: bool,
    #[serde(default)]
    passive_caution: bool,
    #[serde(default)]
    leash_range: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcPhase {
    npc: WorldNpcKey,
    #[serde(default)]
    shape_id: u32,
    #[serde(default)]
    appear: Option<QuestPhaseRef>,
    #[serde(default)]
    hide: Option<QuestPhaseRef>,
    #[serde(default)]
    hide_after_task: bool,
    #[serde(default)]
    appear_after_task: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcKey {
    hunting_zone_id: u16,
    template_id: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuestPhaseRef {
    #[serde(default)]
    quest_id: i32,
    #[serde(default)]
    task_id: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcPlacement {
    continent_id: i32,
    hunting_zone_id: u16,
    template_id: u32,
    x: f32,
    y: f32,
    z: f32,
    #[serde(default)]
    heading: Option<i16>,
}

impl CombatCatalog {
    pub fn apply_world_content(&mut self, text: &str) -> io::Result<()> {
        let content: WorldContentFile = serde_json::from_str(text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        self.dungeon_events
            .extend(content.dungeon_events, content.event_territories);
        for entry in content.npc_combat_ai {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            if let Some(npc) = self.npcs.get_mut(&key) {
                npc.behavior.combat_ai = Some(entry.profile);
            }
        }
        for phase in content.npc_phases {
            let key = QuestNpc {
                hunting_zone_id: phase.npc.hunting_zone_id,
                template_id: phase.npc.template_id,
            };
            let Some(npc) = self.npcs.get_mut(&key) else {
                continue;
            };
            if phase.shape_id != 0 && npc.shape_id != 0 && npc.shape_id != phase.shape_id {
                continue;
            }
            if let Some(appear) = phase.appear {
                npc.appear_quest_id = appear.quest_id;
                npc.appear_quest_task_id = appear.task_id;
                npc.appear_after_task = phase.appear_after_task && appear.task_id > 0;
            }
            if let Some(hide) = phase.hide {
                npc.hide_quest_id = hide.quest_id;
                npc.hide_quest_task_id = hide.task_id;
                npc.hide_at_task_start = !phase.hide_after_task && hide.task_id > 0;
            }
        }
        for placement in content.npc_placements {
            let key = QuestNpc {
                hunting_zone_id: placement.hunting_zone_id,
                template_id: placement.template_id,
            };
            let list = self
                .spawns_by_zone
                .entry(placement.continent_id)
                .or_default();
            // Authored route points have headings and can be very close together. A position
            // without a heading can also describe an approximate match to an existing actor.
            let tolerance = if placement.heading.is_some() {
                1.0
            } else {
                200.0
            };
            let existing = list.iter_mut().find(|existing| {
                existing.npc == key && {
                    let dx = existing.xyz[0] - placement.x;
                    let dy = existing.xyz[1] - placement.y;
                    let dz = existing.xyz[2] - placement.z;
                    dx * dx + dy * dy + dz * dz <= tolerance * tolerance
                }
            });
            if let Some(existing) = existing {
                if let Some(heading) = placement.heading {
                    existing.heading = heading;
                }
            } else {
                list.push(NpcSpawn {
                    zone_id: placement.continent_id,
                    npc: key,
                    xyz: [placement.x, placement.y, placement.z],
                    heading: placement.heading.unwrap_or_default(),
                    passive: false,
                    patrol_points: Vec::new(),
                });
            }
        }
        for route in content.npc_patrols {
            if route.points.is_empty()
                || route
                    .points
                    .iter()
                    .flatten()
                    .any(|value| !value.is_finite())
            {
                continue;
            }
            let Some(spawns) = self.spawns_by_zone.get_mut(&route.zone_id) else {
                continue;
            };
            for spawn in spawns.iter_mut().filter(|spawn| {
                spawn.npc.hunting_zone_id == route.npc.hunting_zone_id
                    && spawn.npc.template_id == route.npc.template_id
            }) {
                spawn.patrol_points.clone_from(&route.points);
            }
        }
        for entry in content.npc_perceptions {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            let Some(npc) = self.npcs.get_mut(&key) else {
                continue;
            };
            if entry.shape_id != 0 && npc.shape_id != 0 && npc.shape_id != entry.shape_id {
                continue;
            }
            npc.behavior.alert_radius = entry.perception.alert_radius.max(0.0);
            npc.behavior.alert_angle = entry.perception.alert_angle.clamp(1.0, 360.0);
            npc.behavior.view_angle = entry.perception.view_angle.clamp(1.0, 360.0);
            npc.behavior.aggressive = entry.perception.aggressive;
            npc.behavior.passive_caution = entry.perception.passive_caution;
            npc.behavior.aggro_radius = if entry.perception.aggressive {
                entry.perception.view_radius.max(0.0)
            } else {
                0.0
            };
            if entry.perception.leash_range > 0.0 {
                npc.behavior.leash_range = entry.perception.leash_range;
            }
        }
        for entry in content.npc_random_moves {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            if let Some(npc) = self.npcs.get_mut(&key) {
                npc.behavior.random_move = Some(entry.random_move);
            }
        }
        for entry in content.npc_balloons {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            if let Some(npc) = self.npcs.get_mut(&key)
                && !entry.balloon.messages.is_empty()
                && entry.balloon.interval_ms > 0
                && entry.balloon.probability > 0.0
            {
                npc.behavior.balloon = Some(entry.balloon);
            }
        }
        let lists: HashMap<u32, Arc<[NpcLootItem]>> = content
            .loot_bags
            .into_iter()
            .map(|bag| (bag.id, Arc::from(bag.items)))
            .collect();
        for entry in content.npc_loot {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            let Some(npc) = self.npcs.get_mut(&key) else {
                continue;
            };
            npc.loot_bags = entry
                .bags
                .into_iter()
                .map(|bag| {
                    let items = lists.get(&bag.bag).cloned().ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!(
                                "NPC {}:{} references missing loot bag {}",
                                key.hunting_zone_id, key.template_id, bag.bag
                            ),
                        )
                    })?;
                    Ok(NpcLootBag {
                        chance_bp: bag.chance_bp.min(10_000),
                        items,
                    })
                })
                .collect::<io::Result<_>>()?;
        }
        Ok(())
    }
}
