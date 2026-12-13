// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::Path,
};

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};

pub(crate) fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

use crate::{
    ActorTemplate, CombatCatalog, ConfiguredNpcRule, GatheringNode, ItemCatalog, QuestActor,
    QuestArea, Storefront,
};

mod journal;
mod load;
mod quests;
mod services;
mod skills;
mod world_content;

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Workshop {
    pub recipes: Vec<WorkshopRecipe>,
    pub pocket_cost: i64,
    pub unbind_cost: i64,
    pub repair_per_point: i64,
    pub revive_wear: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopRecipe {
    pub operation: String,
    pub input: u32,
    pub required: u32,
    pub output: u32,
    pub amount: u32,
    pub cost: i64,
}

#[derive(Default)]
pub struct RuntimeCatalog {
    pub workshop: Workshop,
    pub items: ItemCatalog,
    pub combat: CombatCatalog,
    quests: HashMap<i32, JournalQuest>,
    encounters: HashMap<i32, BTreeMap<(i32, i32), Vec<EncounterSpawn>>>,
    opening_quests: HashMap<i32, OpeningQuest>,
    work_objects: HashMap<i32, QuestWorkObject>,
    work_headings: HashMap<i32, Vec<(QuestPosition, i16)>>,
    quest_collections: HashMap<i32, Vec<QuestPosition>>,
    quests_by_territory: HashMap<i32, Vec<i32>>,
    class_skills: HashMap<i32, Vec<SkillGrant>>,
    template_skills: HashMap<u32, Vec<u64>>,
    upgrades: HashMap<u32, UpgradeRule>,
    storefronts: Vec<Storefront>,
    companion_items: HashMap<u32, Option<ActorTemplate>>,
    gathering_nodes: HashMap<i32, Vec<GatheringNode>>,
    quest_actors: Vec<QuestActor>,
    document_texts: HashMap<u32, u32>,
    quests_by_npc: HashMap<QuestNpc, Vec<i32>>,
    shop_items: Vec<ShopCatalogItem>,
    abnormalities: HashMap<u32, AbnormalityEntry>,
    crests: HashMap<i32, Crest>,
    passivities: HashMap<i32, Passivity>,
    crest_points: std::collections::BTreeMap<i32, i32>,
    achievements: Vec<Achievement>,
}

/// An achievement with its conditions and rewards (`AchievementList`).
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Achievement {
    pub id: i32,
    #[serde(default)]
    pub classes: String,
    /// The quest of a single quest-completion condition (template 4012), when that is all.
    #[serde(default)]
    pub quest_id: i32,
    #[serde(default)]
    pub reward_items: Vec<QuestRewardItem>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub points: i32,
    #[serde(default)]
    pub money: i64,
    /// The title the achievement unlocks.
    #[serde(default)]
    pub title: i32,
    /// Accomplished by any one condition instead of all of them.
    #[serde(default)]
    pub any_condition: bool,
    #[serde(default)]
    pub conditions: Vec<AchievementCondition>,
}

/// One achievement condition: a state `check` or an event `count` of `template` that must
/// reach `value`.
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AchievementCondition {
    pub id: i32,
    #[serde(default)]
    pub count: bool,
    pub template: i32,
    /// The authored `value1`: a level, quest, abnormality or item.
    #[serde(default)]
    pub param: i64,
    #[serde(default)]
    pub value: i64,
}

impl Achievement {
    /// Empty and `common` class lists apply to every class.
    pub fn eligible(&self, class: i32) -> bool {
        let classes = self.classes.trim();
        classes.is_empty()
            || classes.eq_ignore_ascii_case("common")
            || classes
                .split([',', '|'])
                .filter_map(|name| crate::runtime_extraction::class_index(name.trim()))
                .any(|index| index == class)
    }
}

/// A class skill the character has not reached yet.
pub struct LearnableSkill {
    pub skill_id: u64,
    pub is_active: bool,
    pub required_level: i32,
    pub cost: u32,
    pub prev_skill_id: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ShopCatalogItem {
    #[serde(alias = "templateId")]
    pub template_id: u32,
    #[serde(alias = "name", default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(alias = "shopCategory", default, deserialize_with = "null_to_default")]
    pub shop_category: String,
    #[serde(alias = "rawCategory", default, deserialize_with = "null_to_default")]
    pub raw_category: String,
    #[serde(alias = "source", default, deserialize_with = "null_to_default")]
    pub source: String,
    #[serde(alias = "price", default, deserialize_with = "null_to_default")]
    pub price: u32,
    #[serde(alias = "amount", default = "default_shop_amount")]
    pub amount: u32,
}

fn default_shop_amount() -> u32 {
    1
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct UpgradeRule {
    #[serde(alias = "itemId")]
    pub item_id: u32,
    #[serde(alias = "materialId")]
    pub material_id: u32,
    #[serde(alias = "materialAmount")]
    pub material_amount: u32,
    #[serde(alias = "cost")]
    pub cost: i64,
    #[serde(alias = "maximumLevel")]
    pub maximum_level: u32,
}

#[derive(Deserialize)]
struct GameplayRules {
    #[serde(rename = "Upgrades", alias = "upgrades", default)]
    upgrades: Vec<UpgradeRule>,
    #[serde(rename = "Storefronts", alias = "storefronts", default)]
    storefronts: Vec<Storefront>,
    #[serde(rename = "Companions", alias = "companions", default)]
    companions: Vec<CompanionRegistration>,
    #[serde(rename = "GatheringNodes", alias = "gatheringNodes", default)]
    gathering_nodes: Vec<GatheringNode>,
    #[serde(rename = "QuestActors", alias = "questActors", default)]
    quest_actors: Vec<QuestActor>,
    #[serde(rename = "Npcs", alias = "npcs", default)]
    npcs: Vec<ConfiguredNpcRule>,
}

#[derive(Deserialize)]
struct CompanionRegistration {
    #[serde(rename = "ItemId", alias = "itemId")]
    item_id: u32,
    #[serde(rename = "Template", alias = "template", default)]
    template: Option<ActorTemplate>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestNpc {
    #[serde(alias = "huntingZoneId")]
    pub hunting_zone_id: u16,
    #[serde(alias = "templateId")]
    pub template_id: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct JournalQuest {
    pub quest_id: i32,
    pub is_mission: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(crate) tasks: Vec<JournalTask>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub title: String,
    #[serde(default)]
    pub start_npc: Option<QuestNpc>,
    #[serde(default)]
    pub starting_items: Vec<QuestItemAmount>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub offer_text_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub rewards: Vec<Option<QuestReward>>,
    #[serde(default)]
    pub start_area: Option<QuestArea>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub required_quest_id: i32,
    #[serde(default)]
    required_quest_ids: Vec<i32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub requires_explicit_start: bool,
    #[serde(default)]
    #[serde(alias = "BlockedBranch")]
    unavailable: bool,
    #[serde(skip)]
    blocked_routes: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub auto_complete: bool,
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestPosition {
    pub zone_id: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub struct EncounterSpawn {
    pub npc: QuestNpc,
    pub position: QuestPosition,
    pub heading: i16,
    pub delay_ms: u32,
    pub boss: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpeningQuest {
    zone_id: i32,
    pub quest_id: i32,
    #[serde(default)]
    pub movie_id: u32,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestWorkObject {
    pub template_id: i32,
    pub quest_id: i32,
    pub first_task: i32,
    pub last_task: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub despawn_after_work: Option<bool>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub prepare_ms: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub locations: Vec<QuestPosition>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub social_motion_id: i32,
    #[serde(default)]
    pub visual_npc: Option<QuestNpc>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub start_script_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub end_script_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub departure_script_id: u32,
    #[serde(default)]
    pub destination: Option<QuestPosition>,
    #[serde(default)]
    pub teleport_heading: Option<i16>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub grant_items: Vec<QuestItemAmount>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub teleport_id: i32,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub outcomes: Vec<WorkOutcome>,
}

impl QuestWorkObject {
    /// GF `WorkObjectData@despawnAfterWork`; an absent flag despawns the object.
    pub fn stays_after_work(&self) -> bool {
        self.despawn_after_work == Some(false)
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WorkOutcome {
    #[serde(alias = "probability")]
    pub probability: f32,
    #[serde(default, alias = "spawns")]
    pub spawns: Vec<WorkNpcSpawn>,
    #[serde(default, alias = "abnormalities")]
    pub abnormalities: Vec<WorkAreaAbnormality>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WorkNpcSpawn {
    #[serde(alias = "npc")]
    pub npc: QuestNpc,
    #[serde(alias = "count")]
    pub count: u32,
    #[serde(alias = "minDistance")]
    pub min_distance: f32,
    #[serde(alias = "maxDistance")]
    pub max_distance: f32,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WorkAreaAbnormality {
    #[serde(alias = "id")]
    pub id: u32,
    #[serde(alias = "radius")]
    pub radius: f32,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
#[serde(default)]
pub struct AbnormalityStats {
    id: u32,
    duration_ms: i64,
    pub speed_bonus: i32,
    pub combat_speed_bonus: i32,
    pub attack_speed_bonus: i32,
    pub stack_trigger: Option<AbnormalityStackTrigger>,
    /// Damage the abnormality absorbs before HP drops (`AbnormalityEffect` type 227).
    pub shield: i64,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AbnormalityStackTrigger {
    pub abnormality_id: u32,
    pub threshold: u32,
    pub no_refresh: bool,
    #[serde(default)]
    pub remaining_stacks: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AbnormalityEntry {
    #[serde(default)]
    by_skill_category: Vec<i32>,
    #[serde(flatten)]
    stats: AbnormalityStats,
    #[serde(default)]
    stat_effects: Vec<StatEffect>,
    #[serde(default)]
    ticks: Vec<AbnormalityTick>,
    #[serde(default)]
    tooltip_values: Vec<AbnormalityTooltipValue>,
    #[serde(default)]
    then_apply: Vec<u32>,
    #[serde(default)]
    ends_with: Vec<u32>,
    #[serde(default)]
    hp_on_end: Option<HpChange>,
    #[serde(default)]
    cooldown_scale: Option<f32>,
    #[serde(default)]
    blocks_skills: bool,
}

/// An HP change an abnormality makes when it finishes (`AbnormalityEffect` type 221): method
/// 1 sets HP, 2 adds `value`, 3 adds `value − 1` times the maximum.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct HpChange {
    pub method: u8,
    pub value: f64,
}

impl HpChange {
    /// HP after the change, between zero and `max`.
    pub fn apply(&self, hp: i64, max: i64) -> i64 {
        let next = match self.method {
            1 => self.value,
            2 => hp as f64 + self.value,
            _ => hp as f64 + max as f64 * (self.value - 1.0),
        };
        (next.round() as i64).clamp(0, max)
    }
}

/// One authored stat change (`AbnormalityEffect` or passivity `type`, `method`, `value`).
///
/// Methods, in the order the historical server applies them: `1` sets the stat, `2` adds to
/// it, `3` adds a share of the stat as it stands after methods 1 and 2 (so percentages add up
/// rather than compound), `4` multiplies the result.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct StatEffect {
    #[serde(rename = "Type")]
    pub kind: u16,
    pub method: u8,
    pub value: f32,
}

/// Resource a periodic abnormality effect changes (`AbnormalityEffect` types 51 and 52).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum TickResource {
    Hp,
    Mp,
}

/// One periodic HP or MP change of an abnormality.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct AbnormalityTick {
    pub resource: TickResource,
    /// Milliseconds between changes; zero changes once when the abnormality begins.
    pub interval_ms: u32,
    /// Fraction of the maximum when `percent`, otherwise a flat amount. Negative drains.
    pub value: f32,
    pub percent: bool,
}

impl AbnormalityTick {
    /// The signed change this tick applies to a resource with maximum `max`.
    pub fn amount(&self, max: i64) -> i64 {
        if self.percent {
            (max as f64 * f64::from(self.value)).round() as i64
        } else {
            f64::from(self.value).round() as i64
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AbnormalityTooltipValue {
    pub effect_type: u32,
    pub value: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Crest {
    id: i32,
    character_class: i32,
    required_level: i32,
    cost_points: i32,
    passivity_id: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Passivity {
    id: i32,
    r#type: i32,
    method: i32,
    value: f32,
    condition: i32,
    #[serde(default)]
    condition_value: f32,
    #[serde(default)]
    mob_size: Option<crate::NpcSize>,
    #[serde(default)]
    skill_category: Option<i32>,
}

/// A passivity that changes damage only when its condition holds (`Passive@condition`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConditionalPassive {
    /// `102` damage taken, `152` damage dealt, `161` skill power.
    pub kind: u16,
    pub value: f32,
    pub condition: i32,
    pub condition_value: f32,
    pub mob_size: Option<crate::NpcSize>,
    /// The skill category the effect is limited to, when any (`9999` and `0` mean any).
    pub skill_category: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct JournalTask {
    pub id: i32,
    pub next_id: Option<i32>,
    kind: u8,
    #[serde(default, deserialize_with = "null_to_default")]
    objectives: Vec<JournalObjective>,
    area: Option<QuestArea>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub consumed_items: Vec<QuestItemAmount>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub granted_items: Vec<QuestItemAmount>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub reward_group: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub dialog_text_id: u32,
    /// `완료버튼Text`: the label of the conversation button that completes the task.
    #[serde(default)]
    pub complete_button: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub movie_id: u32,
    #[serde(default)]
    pub item_use_duration_ms: u32,
    #[serde(default)]
    pub item_use_social: u32,
    #[serde(default)]
    pub position: Option<QuestPosition>,
    #[serde(default)]
    pub destination: Option<QuestPosition>,
    #[serde(default)]
    pub arrival_heading: Option<i16>,
    /// Turn-ins a repeatable task allows; zero repeats without limit.
    #[serde(default)]
    pub repeat_limit: u32,
    #[serde(default)]
    turn_in_npc: Option<QuestNpc>,
    /// Paths of a branch task.
    #[serde(default, deserialize_with = "null_to_default")]
    pub branches: Vec<BranchOption>,
    /// The server picks the branch by chance instead of offering a choice.
    #[serde(default)]
    pub branch_auto: bool,
}

/// One path of a branch task.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BranchOption {
    pub next_id: i32,
    /// Weight of an automatic branch.
    #[serde(default)]
    pub percent: u32,
    /// Choice text of a manual branch.
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct QuestCollectionEntry {
    pub(crate) template_id: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(crate) locations: Vec<QuestPosition>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct JournalObjective {
    #[serde(default, deserialize_with = "null_to_default")]
    targets: Vec<QuestNpc>,
    #[serde(default, deserialize_with = "null_to_default")]
    required_count: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    work_object_id: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    collection_id: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    item_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    territory_id: i32,
    /// Hunt-and-deliver credit chance per target in percent (`수여확률`); empty means always.
    #[serde(default, deserialize_with = "null_to_default")]
    credit_percents: Vec<u8>,
    /// Skill a condition task waits for the player to learn.
    #[serde(default, deserialize_with = "null_to_default")]
    skill_id: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestReward {
    pub exp: i64,
    pub money: i64,
    #[serde(default)]
    pub items: Vec<QuestRewardItem>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestRewardItem {
    pub item_id: u32,
    pub amount: u32,
    pub character_class: Option<i32>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestItemAmount {
    #[serde(alias = "itemId")]
    pub item_id: u32,
    #[serde(alias = "amount")]
    pub amount: i32,
}

/// Kind of a quest task. The catalog stores the number; the names follow the historical
/// datasheet task types (`방문Task`, `사냥Task`, ...).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TaskKind {
    /// A task type the server does not run.
    #[default]
    Unsupported = 0,
    /// Talk to an NPC (`방문Task`).
    VisitNpc = 1,
    /// Kill the listed monsters (`사냥Task`, `그룹사냥Task`).
    Kill = 2,
    /// Use a work object (`오브젝트동작Task`).
    WorkObject = 3,
    /// Bring a work-object sample to an NPC (`찔러준아이템전달Task`).
    DeliverWorkSample = 4,
    /// Gather the listed collections (`채집완료Task`).
    Gather = 5,
    /// Use a quest item (`아이템사용Task`).
    UseItem = 6,
    /// Deliver items to an NPC (`아이템전달Task`).
    DeliverItem = 7,
    /// Reach an area (`PC이동Task`).
    ReachArea = 8,
    /// Watch a movie (`동영상재생Task`).
    Movie = 9,
    /// Automatic teleport (`텔레포트Task`).
    Teleport = 10,
    /// Hunt-and-deliver (`사냥전달Task`): kills of the listed monsters grant quest items, and
    /// the last objective is their delivery to an NPC once every collection objective is full.
    HuntDeliver = 11,
    /// Repeatable hunt (`반복Task`): kills grant quest items, and a turn-in pays the reward and
    /// starts the next round.
    RepeatHunt = 12,
    /// Gather-and-deliver (`채집Task`): gathering fills the first objective, and the last
    /// objective delivers the gathered items to an NPC.
    GatherDeliver = 13,
    /// Condition task completed by using an item (`조건Task` with `아이템사용`).
    ConditionUseItem = 14,
    /// Condition task completed by learning a skill (`조건Task` with `스킬습득`).
    ConditionLearnSkill = 15,
    /// Branch (`분기Task`): at its NPC the quest continues on one of several paths, chosen by
    /// the player or by chance.
    Branch = 16,
}

impl Serialize for TaskKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl TaskKind {
    pub fn from_number(number: u8) -> Self {
        use TaskKind::*;
        match number {
            1 => VisitNpc,
            2 => Kill,
            3 => WorkObject,
            4 => DeliverWorkSample,
            5 => Gather,
            6 => UseItem,
            7 => DeliverItem,
            8 => ReachArea,
            9 => Movie,
            10 => Teleport,
            11 => HuntDeliver,
            12 => RepeatHunt,
            13 => GatherDeliver,
            14 => ConditionUseItem,
            15 => ConditionLearnSkill,
            16 => Branch,
            _ => Unsupported,
        }
    }

    /// A task whose last objective delivers what the others collected.
    pub fn delivers(self) -> bool {
        matches!(self, Self::HuntDeliver | Self::GatherDeliver)
    }

    /// A task finished by talking to its target NPC.
    pub fn is_contact(self) -> bool {
        matches!(
            self,
            Self::VisitNpc | Self::DeliverWorkSample | Self::DeliverItem
        )
    }
}

fn default_auto_learn() -> bool {
    true
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct SkillGrant {
    pub(crate) required_level: i32,
    pub(crate) skill_id: u64,
    pub(crate) is_active: bool,
    pub(crate) race: i32,
    pub(crate) gender: i32,
    #[serde(default = "default_auto_learn")]
    pub(crate) auto_learn: bool,
    #[serde(default)]
    pub(crate) cost: u32,
    #[serde(default)]
    pub(crate) prev_skill_id: u64,
}

/// The skill an active skill ID is a rank of: its group and variant, without the rank.
pub fn skill_rank_key(id: u64) -> (u64, u64) {
    (id / 10_000, id % 100)
}

/// Keeps the highest rank of each active skill. An active skill ID is
/// `group * 10000 + rank * 100 + variant`; a higher rank replaces the lower ones, and the client
/// lists one entry per skill, so sending every rank only multiplies the skill window's work.
/// Passive IDs follow other numbering and stay as they are.
pub fn current_ranks(skills: Vec<(u64, bool)>) -> Vec<(u64, bool)> {
    let key = skill_rank_key;
    let mut best = HashMap::<(u64, u64), u64>::new();
    for &(id, active) in &skills {
        if active {
            best.entry(key(id))
                .and_modify(|current| *current = (*current).max(id))
                .or_insert(id);
        }
    }
    skills
        .into_iter()
        .filter(|&(id, active)| !active || best.get(&key(id)) == Some(&id))
        .collect()
}

pub(crate) fn read_json<T: Default + DeserializeOwned>(path: &Path) -> io::Result<T> {
    match crate::catalog::binary::read(path) {
        Ok(value) => Ok(value),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error),
    }
}

impl RuntimeCatalog {
    /// Counts after deserialization, filtering and key collisions.
    pub fn projection_counts(&self) -> BTreeMap<&'static str, usize> {
        BTreeMap::from([
            ("AchievementList", self.achievements.len()),
            ("Quest", self.quests.len()),
            ("ItemData", self.items.categories.len()),
            ("NpcData", self.combat.npc_template_count()),
            ("SkillData", self.combat.player_skill_count()),
            (
                "SkillGetConList",
                self.class_skills.values().map(Vec::len).sum(),
            ),
            ("CrestData", self.crests.len()),
            ("Passivity", self.passivities.len()),
            ("Abnormality", self.abnormalities.len()),
            ("WorkObjectData", self.work_objects.len()),
        ])
    }
}

#[cfg(test)]
mod rank_tests {
    use super::current_ranks;

    #[test]
    fn keeps_the_highest_rank_of_each_active_skill() {
        let skills = vec![
            (10100, true),
            (10200, true),
            (11200, true),
            (10101, true),
            (9020100, true),
            (19100, false),
            (19101, false),
        ];
        assert_eq!(
            current_ranks(skills),
            [
                (11200, true),
                (10101, true),
                (9020100, true),
                (19100, false),
                (19101, false)
            ]
        );
    }
}
