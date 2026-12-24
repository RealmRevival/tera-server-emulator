// SPDX-License-Identifier: AGPL-3.0-only
//! Quest journal, task, work-object, and reward data structures loaded by RuntimeCatalog.

use super::null_to_default;
use crate::QuestArea;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::HashMap, io, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestNpc {
    #[serde(alias = "huntingZoneId")]
    pub hunting_zone_id: u16,
    #[serde(alias = "templateId")]
    pub template_id: u32,
}

impl QuestNpc {
    /// The template whose skills it uses: itself, or the one it borrows them from. The client
    /// knows the skills by that template too, so packets about them name it.
    pub fn skill_lender(self) -> Self {
        let lender = tera_assets::npc_skill_lender(self.hunting_zone_id, self.template_id);
        Self {
            template_id: lender,
            ..self
        }
    }
}

/// What the conditions of a quest look at.
#[derive(Clone, Copy, Debug)]
pub struct Applicant {
    pub level: i32,
    pub class: i32,
    pub race: i32,
    pub item_level: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct JournalQuest {
    pub quest_id: i32,
    pub is_mission: bool,
    /// It takes one of the thirty places in the journal. Missions, daily and guild quests do not.
    #[serde(default)]
    pub fills_journal: bool,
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
    pub(super) required_quest_ids: Vec<i32>,
    /// One completed prerequisite is enough.
    #[serde(default)]
    pub(super) any_prerequisite: bool,
    #[serde(default)]
    pub min_level: i32,
    /// 0 without a limit.
    #[serde(default)]
    pub max_level: i32,
    #[serde(default)]
    pub min_item_level: i32,
    /// Empty for every class.
    #[serde(default)]
    pub(super) classes: Vec<i32>,
    /// Empty for every race.
    #[serde(default)]
    pub(super) races: Vec<i32>,
    /// The quest starts by itself as soon as its conditions hold (`즉시수주`).
    #[serde(default)]
    pub starts_itself: bool,
    /// Only a running festival offers the quest.
    #[serde(default)]
    pub festival: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub requires_explicit_start: bool,
    #[serde(default)]
    #[serde(alias = "BlockedBranch")]
    pub(super) unavailable: bool,
    #[serde(skip)]
    pub(super) blocked_routes: bool,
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
    pub(super) zone_id: i32,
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
    /// `WorkObjectData@volumeInteractionDist`: how close a player must stand to start the work;
    /// zero uses the common distance.
    #[serde(default, deserialize_with = "null_to_default")]
    pub interaction_distance: f32,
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
    /// `S1ActionScripts.Script@playingTime` of the departure script: how long the client plays
    /// it before the server moves the player.
    #[serde(default, deserialize_with = "null_to_default")]
    pub departure_script_ms: u64,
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

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct JournalTask {
    pub id: i32,
    pub next_id: Option<i32>,
    pub(super) kind: u8,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) objectives: Vec<JournalObjective>,
    pub(super) area: Option<QuestArea>,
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
    pub(super) turn_in_npc: Option<QuestNpc>,
    /// Paths of a branch task.
    #[serde(default, deserialize_with = "null_to_default")]
    pub branches: Vec<BranchOption>,
    /// The server picks the branch by chance instead of offering a choice.
    #[serde(default)]
    pub branch_auto: bool,
    /// Recipes for the items a delivery asks for.
    #[serde(default)]
    pub crafts: Vec<TaskCraft>,
    /// Abnormality applied when this task completes (`완료시이상상태적용`).
    #[serde(default, deserialize_with = "null_to_default")]
    pub complete_abnormality_id: u32,
    /// `제한시간` in seconds; 0 without a limit.
    #[serde(default)]
    pub time_limit_s: u32,
}

/// A recipe that makes an item a delivery asks for: using the tool uses it up together with the
/// materials.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct TaskCraft {
    pub tool: u32,
    pub materials: Vec<QuestItemAmount>,
    pub result: QuestItemAmount,
    pub duration_ms: u32,
    pub social: u32,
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
pub(super) struct JournalObjective {
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) targets: Vec<QuestNpc>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) required_count: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) work_object_id: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) collection_id: i32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) item_id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) territory_id: i32,
    /// Hunt-and-deliver credit chance per target in percent (`수여확률`); empty means always.
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) credit_percents: Vec<u8>,
    /// Skill a condition task waits for the player to learn.
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) skill_id: u32,
    /// Abnormality an abnormality task's monster has to give the player.
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) abnormality_id: u32,
    /// The battleground a task wants won.
    #[serde(default)]
    pub(super) battleground_id: i32,
    /// Emote animation ID a social task (`소셜Task`) waits for.
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) social_id: u32,
    /// What this NPC says when a task visits several.
    #[serde(default, deserialize_with = "null_to_default")]
    pub(super) dialog_text_id: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestReward {
    pub exp: i64,
    pub money: i64,
    #[serde(default)]
    pub skill_polishing_exp: i64,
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

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestItemAmount {
    #[serde(alias = "itemId")]
    pub item_id: u32,
    #[serde(alias = "amount")]
    pub amount: i32,
}

/// Kind of a quest task. The catalog stores the number; the names follow the
/// quest task types (`방문Task`, `사냥Task`, ...).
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
    /// Hunt-and-collect (`사냥수집Task`): kills of the listed monsters fill each objective with
    /// its authored chance (`획득확률`); there is no delivery.
    HuntCollect = 17,
    /// Dungeon event (`던전이벤트Task`): finished when a scripted event of the player's space
    /// runs `updateQuest` for this quest and task.
    DungeonEvent = 18,
    /// Abnormality (`이상상태Task`): take the listed abnormality from the listed monster.
    Abnormality = 19,
    /// Skill hit (`스킬타격Task`): strike the listed NPC with the listed skill.
    SkillHit = 20,
    /// Social (`소셜Task`): perform the listed social emote.
    Social = 21,
    /// Escort (`호위Task`): bring the listed NPC, which follows the player, into the goal
    /// territory within the time limit.
    Escort = 22,
    /// Condition task completed by enchanting equipment (`조건Task` with `강화시도`).
    ConditionEnchant = 23,
    /// Defend (`수호Task`): keep the listed NPC alive until the time limit runs out.
    Defend = 24,
    /// Catch fish (`낚시성공Task`), whatever they are.
    Fish = 25,
    /// Claim rewards of Guardian Legion missions (`수호자임무보상획득Task`).
    GuardianReward = 26,
    /// Earn points in Guardian Legion missions (`수호자임무점수획득Task`).
    GuardianPoints = 27,
    /// Condition task completed by winning a battleground (`조건Task` with `전장승리`).
    WinBattleground = 28,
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
            17 => HuntCollect,
            18 => DungeonEvent,
            19 => Abnormality,
            20 => SkillHit,
            21 => Social,
            22 => Escort,
            23 => ConditionEnchant,
            24 => Defend,
            25 => Fish,
            26 => GuardianReward,
            27 => GuardianPoints,
            28 => WinBattleground,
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
