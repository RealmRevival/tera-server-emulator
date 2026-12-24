// SPDX-License-Identifier: AGPL-3.0-only
//! Quest extraction from GF `115.02` DataCenter (`Quest`, `StrSheet_Quest`, `QuestCompensationData`)
//! into `quests.json` and `unsupported_quests.json`.

mod hunts;
mod items;
mod objectives;
mod rewards;

use objectives::{read_objectives, task_objectives};

use hunts::{gather_delivery, hunt_collect, hunt_delivery, repeat_hunt, repeat_limit};

use items::{
    QuestItemRecipe, apply_item_effects, delivery_crafts, delivery_task, direct_document_body,
    is_zero, item_amount, tool_recipes,
};

use rewards::read_reward;

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
};

use serde::Serialize;

use crate::{
    Document, Element, QuestNpc, QuestPosition, QuestReward, QuestRewardItem, Value,
    cache::{QuestCollectionEntry, QuestItemAmount, TaskCraft},
};

use super::{fields, first_child, read_position, rows, sheets};

#[derive(Clone, Copy)]
pub(super) struct Node<'a> {
    doc: &'a Document,
    element: Option<Element<'a>>,
}

impl<'a> Node<'a> {
    pub(super) fn new(doc: &'a Document, element: Element<'a>) -> Self {
        Self {
            doc,
            element: Some(element),
        }
    }

    pub(super) fn child(self, name: &str) -> io::Result<Self> {
        Ok(Self {
            element: first_child(self.doc, self.element, name)?,
            ..self
        })
    }

    pub(super) fn children(self) -> io::Result<impl Iterator<Item = Self>> {
        let children = self
            .element
            .map(|element| self.doc.children(element))
            .transpose()?;
        Ok(children
            .into_iter()
            .flatten()
            .map(move |element| Self::new(self.doc, element)))
    }

    pub(super) fn named_children(self, name: &str) -> io::Result<Vec<Self>> {
        let mut rows = Vec::new();
        for child in self.children()? {
            if child.name()? == name {
                rows.push(child);
            }
        }
        Ok(rows)
    }

    pub(super) fn name(self) -> io::Result<String> {
        self.element
            .map(|element| self.doc.name(element))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    pub(super) fn value(self, key: &str) -> io::Result<String> {
        let attrs = fields(self.doc, self.element)?;
        Ok(match attrs.value(key) {
            Some(Value::Text(s)) => s.clone(),
            Some(Value::Integer(value)) => value.to_string(),
            Some(Value::Float(value)) => value.to_string(),
            Some(Value::Bool(value)) => if *value { "True" } else { "False" }.into(),
            None => String::new(),
        })
    }

    pub(super) fn number<T: std::str::FromStr>(self, key: &str) -> io::Result<Option<T>> {
        Ok(self.value(key)?.trim().parse().ok())
    }

    /// How many of something a task asks for. A row that leaves it out asks for one.
    pub(super) fn amount(self, child: &str) -> io::Result<i32> {
        Ok(match self.text(child)?.trim() {
            "" => 1,
            text => text.parse().unwrap_or(0),
        })
    }

    pub(super) fn text(self, child: &str) -> io::Result<String> {
        self.child(child)?.value("__value__")
    }

    pub(super) fn number_at(self, child: &str) -> io::Result<i32> {
        Ok(self.child(child)?.number("__value__")?.unwrap_or(0))
    }

    pub(super) fn has_child(self, name: &str) -> io::Result<bool> {
        Ok(self.child(name)?.element.is_some())
    }

    fn npc(self, child: &str) -> io::Result<Option<QuestNpc>> {
        Ok(npc_pair(&self.text(child)?))
    }
}

pub(super) fn pair<A: std::str::FromStr, B: std::str::FromStr>(value: &str) -> Option<(A, B)> {
    let (a, b) = value.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn npc_pair(value: &str) -> Option<QuestNpc> {
    let (hunting_zone_id, template_id) = pair(value)?;
    (hunting_zone_id != 0 && template_id != 0).then_some(QuestNpc {
        hunting_zone_id,
        template_id,
    })
}

pub(super) fn position(zone_id: i32, text: &str) -> Option<QuestPosition> {
    let mut parts = text.split(',');
    let xyz @ [x, y, z] = read_position(&mut parts)?;
    (parts.next().is_none()
        && xyz
            .into_iter()
            .all(|coordinate| coordinate.abs() <= 1_000_000.0))
    .then_some(QuestPosition { zone_id, x, y, z })
}

/// Task kinds share their catalog numbers with the runtime cache.
use crate::TaskKind as Kind;

/// One path of a `분기Task`: its `연결Task`, `확률` for automatic branches and `선택지Text`.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct BranchOption {
    next_id: i32,
    #[serde(skip_serializing_if = "is_zero")]
    percent: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Objective {
    targets: Vec<QuestNpc>,
    required_count: i32,
    work_object_id: i32,
    collection_id: i32,
    item_id: u32,
    territory_id: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    credit_percents: Vec<u8>,
    #[serde(skip_serializing_if = "is_zero")]
    skill_id: u32,
    #[serde(skip_serializing_if = "is_zero")]
    abnormality_id: u32,
    #[serde(skip_serializing_if = "is_zero")]
    battleground_id: u32,
    #[serde(skip_serializing_if = "is_zero")]
    social_id: u32,
    /// What this NPC says when a task visits several.
    #[serde(skip_serializing_if = "is_zero")]
    dialog_text_id: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Area {
    pub(super) zone_id: i32,
    pub(super) territory_id: i32,
    pub(super) fence: Vec<QuestPosition>,
    pub(super) min_z: f32,
    pub(super) max_z: f32,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Task {
    id: i32,
    next_id: Option<i32>,
    kind: Kind,
    objectives: Vec<Objective>,
    position: Option<QuestPosition>,
    sample_name: Option<String>,
    dialog_text_id: i32,
    /// `완료버튼Text`: the label of the conversation button that completes the task
    /// (`quest/complete_buttons.tsv`).
    #[serde(skip_serializing_if = "Option::is_none")]
    complete_button: Option<String>,
    area: Option<Area>,
    reward_group: i32,
    consumed_items: Vec<QuestItemAmount>,
    granted_items: Vec<QuestItemAmount>,
    complete_abnormality_id: u32,
    #[serde(skip_serializing_if = "is_zero")]
    time_limit_s: u32,
    #[serde(skip_serializing_if = "is_zero")]
    item_use_duration_ms: u32,
    #[serde(skip_serializing_if = "is_zero")]
    item_use_social: u32,
    /// Turn-ins a repeatable task allows; zero repeats without limit.
    #[serde(skip_serializing_if = "is_zero")]
    repeat_limit: u32,
    /// The NPC a repeatable task is turned in to, when it is not the quest's start NPC.
    #[serde(skip_serializing_if = "Option::is_none")]
    turn_in_npc: Option<QuestNpc>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    branches: Vec<BranchOption>,
    /// Recipes for the items a delivery asks for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    crafts: Vec<TaskCraft>,
    /// `분기유형` 자동: the server picks a branch by `확률` instead of offering a choice.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    branch_auto: bool,
    #[serde(skip)]
    source_task_name: String,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Quest {
    quest_id: i32,
    start_npc: Option<QuestNpc>,
    tasks: Vec<Task>,
    title: Option<String>,
    required_quest_id: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    required_quest_ids: Vec<i32>,
    #[serde(flatten)]
    conditions: Conditions,
    is_mission: bool,
    /// `퀘스트종류` of an ordinary or recommended quest: only these count toward the thirty that the
    /// journal of the client holds.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    fills_journal: bool,
    offer_text_id: i32,
    requires_explicit_start: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    starting_items: Vec<QuestItemAmount>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unavailable: bool,
    rewards: Vec<Option<QuestReward>>,
}

/// Who may take a quest (`수행조건`) and whether it starts by itself.
#[derive(Default, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Conditions {
    /// `선행퀘스트논리식` OR: one completed prerequisite is enough.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    any_prerequisite: bool,
    /// `최소레벨`.
    #[serde(skip_serializing_if = "is_zero")]
    min_level: u32,
    /// `최대레벨`; 0 without a limit.
    #[serde(skip_serializing_if = "is_zero")]
    max_level: u32,
    /// `최소장비레벨`: the least item level.
    #[serde(skip_serializing_if = "is_zero")]
    min_item_level: u32,
    /// `클래스`; empty for every class.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    classes: Vec<i32>,
    /// `종족`; empty for every race.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    races: Vec<i32>,
    /// `즉시수주` 1: the quest starts by itself as soon as its conditions hold.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    starts_itself: bool,
    /// The quest belongs to a festival, a story group (`스토리그룹Id`) titled `[Festival]`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    festival: bool,
}

impl Conditions {
    fn read(header: Node<'_>, festivals: &HashSet<i32>) -> io::Result<Self> {
        let conditions = header.child("수행조건")?;
        let level = |name| Ok::<_, io::Error>(conditions.number_at(name)?.max(0) as u32);
        let named = |list: &str, index: fn(&str) -> Option<i32>| {
            let mut ids = Vec::new();
            for entry in conditions.child(list)?.children()? {
                ids.extend(index(&entry.name()?));
            }
            Ok::<_, io::Error>(ids)
        };
        Ok(Self {
            any_prerequisite: conditions.text("선행퀘스트논리식")?.trim() == "OR",
            min_level: level("최소레벨")?,
            max_level: level("최대레벨")?,
            min_item_level: level("최소장비레벨")?,
            classes: named("클래스", super::class_index)?,
            races: named("종족", super::race_index)?,
            starts_itself: header.child("발생조건")?.number_at("즉시수주")? == 1,
            festival: festivals.contains(&header.number_at("스토리그룹Id")?),
        })
    }
}

impl Quest {
    pub(super) fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub(super) fn is_mission(&self) -> bool {
        self.is_mission
    }

    pub(super) fn work_destination(
        &self,
        template_id: i32,
        tasks: std::ops::RangeInclusive<i32>,
        zone_id: i32,
    ) -> Option<QuestPosition> {
        let mut task = self.tasks.iter().find(|task| {
            task.kind == Kind::WorkObject
                && tasks.contains(&task.id)
                && task
                    .objectives
                    .iter()
                    .any(|goal| goal.work_object_id == template_id)
        })?;
        while let Some(next) = task.next_id.filter(|id| *id > task.id) {
            task = self.tasks.iter().find(|task| task.id == next)?;
            if let Some(position) = task.position {
                return (position.zone_id == zone_id).then_some(position);
            }
            if task.kind != Kind::Unsupported {
                break;
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
struct Dialogue {
    id: i32,
    speaker: Option<QuestNpc>,
    has_previous: bool,
}

struct Reader<'a> {
    strings: HashMap<i32, String>,
    dialogues: HashMap<(i32, i32), Vec<Dialogue>>,
    compensation: HashMap<i32, Vec<Node<'a>>>,
    geography: super::quest_geography::Geography<'a>,
    tool_recipes: HashMap<u32, QuestItemRecipe>,
    direct_documents: HashSet<u32>,
    collections: HashSet<i32>,
    /// Story groups that only a running festival opens.
    festivals: HashSet<i32>,
}

pub(crate) fn read(
    doc: &Document,
    collections: &[QuestCollectionEntry],
) -> io::Result<BTreeMap<i32, Quest>> {
    let mut strings = HashMap::new();
    for sheet in sheets(doc, "StrSheet_Quest")? {
        for row in doc.children(sheet)? {
            let node = Node::new(doc, row);
            let attrs = fields(doc, Some(row))?;
            if let Some(id) = node.number("id")?
                && let Some(Value::Text(text)) = attrs.value("string")
            {
                strings.entry(id).or_insert_with(|| text.clone());
            }
        }
    }
    let mut dialogues = HashMap::<_, Vec<_>>::new();
    for sheet in sheets(doc, "QuestDialog")? {
        let sheet = Node::new(doc, sheet);
        let key = (
            sheet.number("huntingZoneId")?.unwrap_or(0),
            sheet.number("id")?.unwrap_or(0),
        );
        for row in sheet.named_children("Text")? {
            if row.child("Page")?.element.is_some() {
                let zone = row.number("huntingZoneId")?;
                let template = row.number("villagerId")?;
                dialogues.entry(key).or_default().push(Dialogue {
                    id: row.number("id")?.unwrap_or(0),
                    speaker: zone
                        .zip(template)
                        .map(|(hunting_zone_id, template_id)| QuestNpc {
                            hunting_zone_id,
                            template_id,
                        }),
                    has_previous: row.number::<i32>("prevId")?.is_some_and(|id| id > 0),
                });
            }
        }
    }
    let mut compensation = HashMap::<_, Vec<_>>::new();
    for sheet in sheets(doc, "QuestCompensationData")? {
        for row in Node::new(doc, sheet).children()? {
            let group = compensation
                .entry(row.number("questId")?.unwrap_or(0))
                .or_default();
            group.extend(row.named_children("Compensation")?);
        }
    }
    let mut direct_documents = HashSet::new();
    super::rows(doc, "ItemData", |row| {
        let id = row.number("id");
        if id > 0
            && row.text("category") == "document"
            && row.text("combatItemType") == "DOCUMENT"
            && row.integer("linkSkillId", -1) == 0
            && !row.flag("useOnlyTerritory")
        {
            direct_documents.insert(id);
        }
    })?;
    let mut festivals = HashSet::new();
    for sheet in sheets(doc, "QuestGroupList")? {
        for group in Node::new(doc, sheet)
            .child("StoryGroupList")?
            .named_children("StoryGroup")?
        {
            if group.value("name")?.starts_with("[Festival]") {
                festivals.extend(group.number::<i32>("id")?);
            }
        }
    }
    let reader = Reader {
        strings,
        dialogues,
        compensation,
        geography: super::quest_geography::Geography::read(doc)?,
        tool_recipes: tool_recipes(doc)?,
        direct_documents,
        collections: collections.iter().map(|entry| entry.template_id).collect(),
        festivals,
    };
    let mut quests = BTreeMap::new();
    for sheet in sheets(doc, "Quest")? {
        let sheet = Node::new(doc, sheet);
        if let Some(id) = sheet.number("id")?.filter(|&id| id > 0) {
            quests.insert(id, reader.quest(sheet, id)?);
        }
    }
    Ok(quests)
}

pub(super) fn work_task_scopes(quests: &BTreeMap<i32, Quest>) -> BTreeMap<i32, Option<(i32, i32)>> {
    let mut scopes = BTreeMap::new();
    for (&quest_id, quest) in quests {
        for task in quest
            .tasks
            .iter()
            .filter(|task| task.kind == Kind::WorkObject)
        {
            let scope = Some((quest_id, task.id));
            for goal in &task.objectives {
                scopes
                    .entry(goal.work_object_id)
                    .and_modify(|saved| {
                        if *saved != scope {
                            *saved = None;
                        }
                    })
                    .or_insert(scope);
            }
        }
    }
    scopes
}

impl<'a> Reader<'a> {
    fn resolve_string(&self, reference: &str) -> Option<String> {
        let id = reference
            .strip_prefix("@quest:")?
            .trim()
            .parse::<i32>()
            .ok()?;
        self.strings.get(&id).cloned()
    }

    /// A reference to a text of the client, which shows it in its own language, when there is
    /// such a text.
    fn known_text(&self, reference: &str) -> Option<String> {
        self.resolve_string(reference)
            .filter(|text| !text.trim().is_empty())
            .map(|_| reference.trim().to_owned())
    }

    fn branches(
        &self,
        body: Node<'a>,
        quest: i32,
        task: i32,
    ) -> io::Result<(bool, Vec<BranchOption>)> {
        let rows: Vec<_> = body.child("분기작성")?.children()?.collect();
        let automatic = body.text("분기유형")?.trim() == "자동";
        let mut options = Vec::new();
        for &row in &rows {
            let next_id = row.number_at("연결Task")?;
            if next_id <= 0 {
                options.clear();
                break;
            }
            options.push(BranchOption {
                next_id,
                percent: row.number_at("확률")?.max(0) as u32,
                label: self.known_text(&row.text("선택지Text")?),
            });
        }
        if !options.is_empty() {
            return Ok((automatic, options));
        }
        let Some(npc) = body.npc("대상NPC지정")? else {
            return Ok((false, Vec::new()));
        };
        let authored =
            tera_assets::quest_branches(quest, task, npc.hunting_zone_id, npc.template_id);
        let Some(first) = authored.first().filter(|_| authored.len() == rows.len()) else {
            return Ok((false, Vec::new()));
        };
        Ok((
            first.automatic,
            authored
                .iter()
                .map(|option| BranchOption {
                    next_id: option.next_task,
                    percent: option.percent,
                    label: self.known_text(&format!("@quest:{}", option.label_id)),
                })
                .collect(),
        ))
    }

    fn quest(&self, sheet: Node<'a>, quest_id: i32) -> io::Result<Quest> {
        let header = sheet.child("Header")?;
        let start = header.child("발생조건")?;
        let mut explicit_start = false;
        for child in start.children()? {
            // `NPC대화` starts from an NPC dialog and `즉시수주` auto-accepts as soon as the
            // prerequisite quest finishes (e.g. Stepstone `59910` after `59912`).
            if !matches!(child.name()?.as_str(), "NPC대화" | "즉시수주")
                && (child.children()?.next().is_some() || !child.value("__value__")?.is_empty())
            {
                explicit_start = true;
                break;
            }
        }
        let dialogue = self
            .dialogues
            .get(&(quest_id / 100, quest_id % 100))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut tasks = Vec::new();
        let task_nodes = sheet.child("Tasks")?.named_children("Task")?;
        for &node in &task_nodes {
            if let Some(id) = node.number("id")?.filter(|&id| id > 0) {
                tasks.push(self.task(node, quest_id, id, &task_nodes)?);
            }
        }
        tasks.sort_by_key(|task| task.id);
        let mut missing_collection = false;
        for task in tasks
            .iter_mut()
            .filter(|task| task.kind == Kind::GatherDeliver)
        {
            if !self.collections.contains(&task.objectives[0].collection_id) {
                task.kind = Kind::Unsupported;
                task.objectives.clear();
                missing_collection = true;
            }
        }
        // Preserve branch edges until the world stages have restored their targets.
        let unavailable = missing_collection
            || tasks
                .iter()
                .any(|task| task.source_task_name == "분기Task" && task.kind != Kind::Branch);
        apply_item_effects(quest_id, &mut tasks, &self.tool_recipes);
        let sample_deliveries: HashSet<_> = tasks
            .iter()
            .filter(|task| {
                task.kind == Kind::WorkObject
                    && task
                        .objectives
                        .iter()
                        .map(|goal| i64::from(goal.required_count))
                        .sum::<i64>()
                        == 1
            })
            .filter_map(|task| task.next_id)
            .collect();
        let mut used = HashSet::new();
        for task in &mut tasks {
            // A granted item delivered without a work object sample is a visit: the quest
            // gives a flag item the player only brings to the NPC.
            if task.kind == Kind::DeliverWorkSample && !sample_deliveries.contains(&task.id) {
                task.kind = Kind::VisitNpc;
            }
            // A hunt-and-deliver task speaks through its delivery NPC, not its monsters.
            let start_npc = start.npc("NPC대화")?;
            let speaker = if matches!(task.kind, Kind::HuntDeliver | Kind::GatherDeliver) {
                task.objectives.last().and_then(|goal| goal.targets.first())
            } else if task.kind == Kind::RepeatHunt {
                task.turn_in_npc.as_ref().or(start_npc.as_ref())
            } else {
                task.objectives.iter().flat_map(|goal| &goal.targets).next()
            };
            if let Some(speaker) = speaker {
                task.dialog_text_id = dialogue
                    .iter()
                    .filter(|row| row.speaker == Some(*speaker) && row.id > 1)
                    .min_by_key(|row| (used.contains(&row.id), !row.has_previous, row.id))
                    .map_or(0, |row| row.id);
                used.insert(task.dialog_text_id);
            }
            // Each NPC of a round of visits speaks its own lines.
            if task.kind == Kind::VisitNpc && task.objectives.len() > 1 {
                for goal in &mut task.objectives {
                    goal.dialog_text_id = dialogue
                        .iter()
                        .filter(|row| {
                            row.id > 1
                                && row
                                    .speaker
                                    .is_some_and(|speaker| goal.targets.contains(&speaker))
                        })
                        .min_by_key(|row| (used.contains(&row.id), !row.has_previous, row.id))
                        .map_or(0, |row| row.id as u32);
                }
                used.extend(
                    task.objectives
                        .iter()
                        .map(|goal| goal.dialog_text_id as i32),
                );
            }
        }
        let mut rewards = Vec::new();
        for &reward in self.compensation.get(&quest_id).into_iter().flatten() {
            rewards.push(read_reward(reward)?);
        }
        let prerequisites = prerequisites(header.child("수행조건")?)?;
        Ok(Quest {
            quest_id,
            start_npc: start.npc("NPC대화")?,
            tasks,
            title: self.resolve_string(&header.text("Quest제목")?),
            required_quest_id: prerequisites.first().copied().unwrap_or_default(),
            required_quest_ids: prerequisites.into_iter().skip(1).collect(),
            conditions: Conditions::read(header, &self.festivals)?,
            is_mission: header.text("퀘스트종류")? == "미션",
            fills_journal: matches!(header.text("퀘스트종류")?.trim(), "일반" | "추천일반"),
            offer_text_id: i32::from(dialogue.iter().any(|row| row.id == 1)),
            requires_explicit_start: explicit_start,
            starting_items: tera_assets::quest_starting_items(quest_id)
                .iter()
                .map(|&(item_id, amount)| QuestItemAmount { item_id, amount })
                .collect(),
            unavailable,
            rewards,
        })
    }

    fn task(
        &self,
        node: Node<'a>,
        quest_id: i32,
        id: i32,
        task_nodes: &[Node<'a>],
    ) -> io::Result<Task> {
        let header = node.child("Header")?;
        let body = node.child("Body")?;
        let next = header.text("다음Task")?;
        let next_id = match next.as_str() {
            "" | "0" => None,
            value => Some(
                value
                    .trim()
                    .parse::<i32>()
                    .ok()
                    .filter(|&id| id > 0)
                    .unwrap_or(-1),
            ),
        };
        let zone = header.number_at("ContinentId")?;
        let task_position = if zone > 0 {
            position(zone, &header.text("Pos")?)
        } else {
            None
        };
        let name = header.text("이름")?;
        let area = match name.as_str() {
            "PC이동Task" => self
                .geography
                .resolve(node, task_nodes)?
                .ok()
                .map(|(area, _)| area),
            "호위Task" => self
                .geography
                .resolve(node, task_nodes)?
                .ok()
                .map(|(area, _)| area),
            _ => None,
        };
        let time_limit_s = task_time_limit(body)?;
        let (kind, objectives) = if name != "PC이동Task" && progress_conditions(body)? {
            (Kind::Unsupported, Vec::new())
        } else {
            task_objectives(body, &name, area.as_ref(), (quest_id, id))?
        };
        let kind = if objectives.is_empty() {
            Kind::Unsupported
        } else if name == "아이템사용Task"
            && (self.tool_recipes.contains_key(&objectives[0].item_id)
                || self.direct_documents.contains(&objectives[0].item_id)
                    && direct_document_body(body)?)
            || kind == Kind::ConditionUseItem
                && self.tool_recipes.contains_key(&objectives[0].item_id)
        {
            // Reading a document, or using a crafting tool to craft its recipe.
            // Other item uses stay unsupported until a client sends them.
            Kind::UseItem
        } else {
            kind
        };
        let (branch_auto, branches) = if kind == Kind::Branch {
            self.branches(body, quest_id, id)?
        } else {
            (false, Vec::new())
        };
        Ok(Task {
            id,
            next_id: if kind == Kind::Branch { None } else { next_id },
            kind,
            position: task_position,
            sample_name: if kind == Kind::DeliverWorkSample {
                self.resolve_string(&body.text("Flag아이템이름")?)
            } else {
                None
            },
            dialog_text_id: 0,
            complete_button: tera_assets::quest_complete_button(quest_id, id)
                .and_then(|string| self.known_text(&format!("@quest:{string}"))),
            area,
            reward_group: body.number_at("보상")?,
            consumed_items: if kind == Kind::DeliverItem {
                objectives
                    .iter()
                    .map(|goal| QuestItemAmount {
                        item_id: goal.item_id,
                        amount: goal.required_count,
                    })
                    .collect()
            } else {
                Vec::new()
            },
            // What the task gathers lies in the bag once it is done.
            granted_items: if matches!(kind, Kind::Gather | Kind::HuntCollect) {
                objectives
                    .iter()
                    .filter(|goal| goal.item_id > 0)
                    .map(|goal| QuestItemAmount {
                        item_id: goal.item_id,
                        amount: goal.required_count,
                    })
                    .collect()
            } else {
                Vec::new()
            },
            item_use_duration_ms: 0,
            item_use_social: 0,
            time_limit_s,
            complete_abnormality_id: {
                let from_gf = body.number_at("완료시이상상태적용")?.max(0) as u32;
                if from_gf != 0 {
                    from_gf
                } else {
                    tera_assets::quest_task_complete_abnormality(quest_id, id).unwrap_or(0)
                }
            },
            repeat_limit: if kind == Kind::RepeatHunt {
                repeat_limit(body)?.unwrap_or(0)
            } else {
                0
            },
            turn_in_npc: if kind == Kind::RepeatHunt {
                body.npc("대상NPC지정")?
            } else {
                None
            },
            branches,
            branch_auto,
            crafts: if kind == Kind::DeliverItem {
                delivery_crafts(&objectives, &self.tool_recipes)
            } else {
                Vec::new()
            },
            objectives,
            source_task_name: name,
        })
    }
}

/// Stands for a prerequisite nobody can complete.
const NEVER: i32 = 999_999_999;

/// `선행퀘스트`. The client data withdraws a quest by asking for one that cannot exist (`99,9999`,
/// `60,00`), so such an entry stays a prerequisite.
fn prerequisites(conditions: Node<'_>) -> io::Result<Vec<i32>> {
    let mut required = BTreeSet::new();
    for entry in conditions.child("선행퀘스트")?.children()? {
        let quest = pair::<i32, i32>(&entry.text("퀘스트Id")?)
            .filter(|(group, index)| (1..=9999).contains(group) && (1..=99).contains(index))
            .map_or(NEVER, |(group, index)| group * 100 + index);
        required.insert(quest);
    }
    Ok(required.into_iter().collect())
}

/// The time limit of a task in seconds, 0 without one. Its place depends on the task kind.
fn task_time_limit(body: Node<'_>) -> io::Result<u32> {
    Ok([
        body.text("제한시간")?,
        body.child("진행조건")?.text("제한시간")?,
        body.child("제한시간설정")?.text("제한시간")?,
    ]
    .iter()
    .map(|text| time_limit(text))
    .max()
    .unwrap_or(0))
}

/// `제한시간` (`unused,minutes`) in seconds. Some rows carry a unit after the minutes (`0,0분`).
fn time_limit(text: &str) -> u32 {
    let minutes = text.split(',').nth(1).unwrap_or_default().trim();
    let digits = minutes
        .find(|c: char| !c.is_ascii_digit())
        .map_or(minutes, |end| &minutes[..end]);
    digits.parse::<u32>().unwrap_or(0).saturating_mul(60)
}

/// Whether the task has a progress condition the server does not run. Time limits and hunting
/// alone are fine.
pub(super) fn progress_conditions(body: Node<'_>) -> io::Result<bool> {
    for node in body.child("진행조건")?.children()? {
        if node.children()?.next().is_some() {
            return Ok(true);
        }
        match (node.name()?.as_str(), node.value("__value__")?.as_str()) {
            (_, "") | ("제한시간", _) | ("사냥인원", "혼자") => {}
            _ => return Ok(true),
        }
    }
    Ok(false)
}

#[derive(Serialize)]
pub(crate) struct UnsupportedTask<'a> {
    quest_id: i32,
    task_id: i32,
    source_task_name: &'a str,
}

pub(crate) fn task_inventory(quests: &BTreeMap<i32, Quest>) -> (usize, Vec<UnsupportedTask<'_>>) {
    let mut tasks = 0;
    let mut unsupported = Vec::new();
    for quest in quests.values() {
        for task in &quest.tasks {
            tasks += 1;
            if task.kind == Kind::Unsupported {
                unsupported.push(UnsupportedTask {
                    quest_id: quest.quest_id,
                    task_id: task.id,
                    source_task_name: &task.source_task_name,
                });
            }
        }
    }
    (tasks, unsupported)
}
