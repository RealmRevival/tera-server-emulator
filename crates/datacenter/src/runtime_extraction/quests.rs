// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
};

use serde::Serialize;

use crate::{
    Document, Element, QuestNpc, QuestPosition, QuestReward, QuestRewardItem, Value,
    cache::{QuestCollectionEntry, QuestItemAmount},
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

    fn children(self) -> io::Result<impl Iterator<Item = Self>> {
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

    fn name(self) -> io::Result<String> {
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
    /// `완료버튼Text`: the label of the conversation button that completes the task. GF strips
    /// the reference; `quest/complete_buttons.tsv` restores its string ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    complete_button: Option<String>,
    area: Option<Area>,
    reward_group: i32,
    consumed_items: Vec<QuestItemAmount>,
    granted_items: Vec<QuestItemAmount>,
    complete_abnormality_id: u32,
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
    is_mission: bool,
    offer_text_id: i32,
    requires_explicit_start: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unavailable: bool,
    rewards: Vec<Option<QuestReward>>,
}

impl Quest {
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
    let reader = Reader {
        strings,
        dialogues,
        compensation,
        geography: super::quest_geography::Geography::read(doc)?,
        tool_recipes: tool_recipes(doc)?,
        direct_documents,
        collections: collections.iter().map(|entry| entry.template_id).collect(),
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
                label: self.resolve_string(&row.text("선택지Text")?),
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
                    label: self.strings.get(&option.label_id).cloned(),
                })
                .collect(),
        ))
    }

    fn quest(&self, sheet: Node<'a>, quest_id: i32) -> io::Result<Quest> {
        let header = sheet.child("Header")?;
        let start = header.child("발생조건")?;
        let mut explicit_start = false;
        for child in start.children()? {
            if child.name()? != "NPC대화"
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
            is_mission: header.text("퀘스트종류")? == "미션",
            offer_text_id: i32::from(dialogue.iter().any(|row| row.id == 1)),
            requires_explicit_start: explicit_start,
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
        let area = if name == "PC이동Task" {
            self.geography
                .resolve(node, task_nodes)?
                .ok()
                .map(|(area, _)| area)
        } else {
            None
        };
        let (kind, objectives) = if name != "PC이동Task"
            && progress_conditions(body, matches!(name.as_str(), "사냥Task" | "그룹사냥Task"))?
        {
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
        {
            // Reading a document, or using a crafting tool, which crafts like the historical
            // server's item use. Other item uses stay unsupported until a client sends them.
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
                .and_then(|string| self.strings.get(&string).cloned())
                .filter(|label| !label.trim().is_empty()),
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
            granted_items: if kind == Kind::Gather {
                vec![QuestItemAmount {
                    item_id: objectives[0].item_id,
                    amount: 1,
                }]
            } else {
                Vec::new()
            },
            item_use_duration_ms: 0,
            item_use_social: 0,
            complete_abnormality_id: body.number_at("완료시이상상태적용")?.max(0) as u32,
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
            objectives,
            source_task_name: name,
        })
    }
}

fn prerequisites(conditions: Node<'_>) -> io::Result<Vec<i32>> {
    let mut required = BTreeSet::new();
    for entry in conditions.child("선행퀘스트")?.children()? {
        let Some((group, index)) = pair::<i32, i32>(&entry.text("퀘스트Id")?)
            .filter(|(group, index)| (1..=9999).contains(group) && (1..=99).contains(index))
        else {
            return Ok(Vec::new());
        };
        required.insert(group * 100 + index);
    }
    Ok(required.into_iter().collect())
}

pub(super) fn progress_conditions(body: Node<'_>, kill: bool) -> io::Result<bool> {
    for node in body.child("진행조건")?.children()? {
        if node.children()?.next().is_some() {
            return Ok(true);
        }
        match (node.name()?.as_str(), node.value("__value__")?.as_str()) {
            (_, "") | ("제한시간", "0,0") => {}
            ("사냥인원", "혼자") if kill => {}
            _ => return Ok(true),
        }
    }
    Ok(false)
}

fn read_objectives<'a>(
    container: Node<'a>,
    read: impl Fn(Node<'a>) -> io::Result<Option<Objective>>,
) -> io::Result<Vec<Objective>> {
    let mut objectives = Vec::new();
    for row in container.children()? {
        let Some(objective) = read(row)? else {
            return Ok(Vec::new());
        };
        objectives.push(objective);
    }
    Ok(objectives)
}

fn task_objectives(
    body: Node<'_>,
    name: &str,
    area: Option<&Area>,
    (quest_id, task_id): (i32, i32),
) -> io::Result<(Kind, Vec<Objective>)> {
    let result = match name {
        "사냥Task" => (
            Kind::Kill,
            read_objectives(body.child("몬스터지정")?, |node| {
                let count = node.number_at("사냥마리수")?;
                Ok(node
                    .npc("몬스터Id")?
                    .filter(|_| count > 0)
                    .map(|npc| Objective {
                        targets: vec![npc],
                        required_count: count,
                        ..Objective::default()
                    }))
            })?,
        ),
        "그룹사냥Task" => (
            Kind::Kill,
            read_objectives(body.child("몬스터그룹")?, |node| {
                let count = node.number_at("사냥마리수")?;
                let mut seen = HashSet::new();
                let mut targets = Vec::new();
                for entry in node.child("몬스터지정")?.children()? {
                    let Some(target) = entry.npc("몬스터Id")? else {
                        return Ok(None);
                    };
                    if seen.insert(target) {
                        targets.push(target);
                    }
                }
                Ok((count > 0 && !targets.is_empty()).then_some(Objective {
                    targets,
                    required_count: count,
                    ..Objective::default()
                }))
            })?,
        ),
        "방문Task" => {
            let mut groups = body.child("방문그룹")?.children()?;
            let target = match (groups.next(), groups.next()) {
                (Some(group), None) if group.children()?.count() == 1 => group.npc("NPCId")?,
                _ => None,
            };
            (
                Kind::VisitNpc,
                target
                    .into_iter()
                    .map(|npc| Objective {
                        targets: vec![npc],
                        required_count: 1,
                        ..Objective::default()
                    })
                    .collect(),
            )
        }
        "오브젝트동작Task" => (
            Kind::WorkObject,
            read_objectives(body.child("오브젝트지정")?, |node| {
                let work_object_id = node.number_at("오브젝트Id")?;
                let required_count = node.number_at("동작횟수")?;
                Ok(
                    (work_object_id > 0 && required_count > 0).then_some(Objective {
                        work_object_id,
                        required_count,
                        ..Objective::default()
                    }),
                )
            })?,
        ),
        "채집완료Task" => (Kind::Gather, gather(body)?.into_iter().collect()),
        "아이템사용Task" => (
            Kind::Unsupported,
            item_use_objective(body)?.into_iter().collect(),
        ),
        "아이템전달Task" => delivery_task(body)?,
        "PC이동Task" => (
            Kind::ReachArea,
            area.into_iter()
                .map(|area| Objective {
                    territory_id: area.territory_id,
                    required_count: 1,
                    ..Objective::default()
                })
                .collect(),
        ),
        "사냥전달Task" => (Kind::HuntDeliver, hunt_delivery(body)?),
        "사냥수집Task" => match hunt_collect(body)? {
            objectives if objectives.is_empty() => (Kind::Unsupported, objectives),
            objectives => (Kind::HuntCollect, objectives),
        },
        "이상상태Task" => (
            Kind::Abnormality,
            // GF keeps only the monster; the abnormality comes from the curated table.
            read_objectives(body.child("이상상태지정")?, |node| {
                Ok(node.npc("몬스터Id")?.and_then(|npc| {
                    let abnormality_id = tera_assets::quest_task_abnormality(
                        quest_id,
                        task_id,
                        npc.hunting_zone_id,
                        npc.template_id,
                    )?;
                    Some(Objective {
                        targets: vec![npc],
                        required_count: 1,
                        abnormality_id,
                        ..Objective::default()
                    })
                }))
            })?,
        ),
        // The body names only the dungeon; the dungeon's own events finish the task.
        "던전이벤트Task" => (
            Kind::DungeonEvent,
            vec![Objective {
                required_count: 1,
                ..Objective::default()
            }],
        ),
        "반복Task" => (Kind::RepeatHunt, repeat_hunt(body)?.into_iter().collect()),
        "채집Task" => (Kind::GatherDeliver, gather_delivery(body)?),
        "조건Task" => condition(body)?,
        "분기Task" => (
            Kind::Branch,
            body.npc("대상NPC지정")?
                .into_iter()
                .map(|npc| Objective {
                    targets: vec![npc],
                    required_count: 1,
                    ..Objective::default()
                })
                .collect(),
        ),
        "찔러준아이템전달Task" => {
            let objectives = body
                .npc("대상NPC지정")?
                .into_iter()
                .map(|npc| Objective {
                    targets: vec![npc],
                    required_count: 1,
                    ..Objective::default()
                })
                .collect();
            (Kind::DeliverWorkSample, objectives)
        }
        _ => (Kind::Unsupported, Vec::new()),
    };
    Ok(result)
}

/// Each `아이템작성` row collects `전달수량` quest items from its monsters, each kill granting one
/// with the monster's `수여확률` percent. A final objective delivers them to `대상NPC지정`.
fn hunt_delivery(body: Node<'_>) -> io::Result<Vec<Objective>> {
    let Some(delivery) = body.npc("대상NPC지정")? else {
        return Ok(Vec::new());
    };
    let mut objectives = Vec::new();
    for item in body.child("아이템작성")?.children()? {
        let count = item.number_at("전달수량")?;
        let mut targets = Vec::new();
        let mut credit_percents = Vec::new();
        for monster in item.child("몬스터지정")?.children()? {
            let Some(npc) = monster.npc("몬스터Id")? else {
                return Ok(Vec::new());
            };
            let percent = match monster.text("수여확률")?.trim() {
                "" => 100,
                text => match text.parse::<u8>() {
                    Ok(percent @ 1..=100) => percent,
                    _ => return Ok(Vec::new()),
                },
            };
            if !targets.contains(&npc) {
                targets.push(npc);
                credit_percents.push(percent);
            }
        }
        if count <= 0 || targets.is_empty() {
            return Ok(Vec::new());
        }
        if credit_percents.iter().all(|&percent| percent == 100) {
            credit_percents.clear();
        }
        objectives.push(Objective {
            targets,
            required_count: count,
            credit_percents,
            ..Objective::default()
        });
    }
    if objectives.is_empty() {
        return Ok(Vec::new());
    }
    objectives.push(Objective {
        targets: vec![delivery],
        required_count: 1,
        ..Objective::default()
    });
    Ok(objectives)
}

/// Each `수집아이템지정` row is one objective: kills of its monster fill `목표수량` with
/// `획득확률` percent. Rows that grant more than one per kill (`획득수량`) are not modelled.
fn hunt_collect(body: Node<'_>) -> io::Result<Vec<Objective>> {
    let mut objectives = Vec::new();
    for row in body.child("수집아이템지정")?.children()? {
        let Some(npc) = row.npc("몬스터Id")? else {
            return Ok(Vec::new());
        };
        let count = row.number_at("목표수량")?;
        let per_kill = match row.text("획득수량")?.trim() {
            "" => 1,
            text => text.parse::<i32>().unwrap_or(0),
        };
        let percent = match row.text("획득확률")?.trim() {
            "" => 100,
            text => match text.parse::<u8>() {
                Ok(percent @ 1..=100) => percent,
                _ => return Ok(Vec::new()),
            },
        };
        if count <= 0 || per_kill != 1 {
            return Ok(Vec::new());
        }
        objectives.push(Objective {
            targets: vec![npc],
            required_count: count,
            credit_percents: if percent == 100 {
                Vec::new()
            } else {
                vec![percent]
            },
            ..Objective::default()
        });
    }
    Ok(objectives)
}

/// A `반복Task` hunting for its items (`반복목표` 사냥): kills of the `몬스터지정` monsters grant
/// one item each with `수여확률` percent, and `아이템작성/전달수량` items complete one round.
fn repeat_hunt(body: Node<'_>) -> io::Result<Option<Objective>> {
    if body.text("반복목표")?.trim() != "사냥" || repeat_limit(body)?.is_none() {
        return Ok(None);
    }
    let count = body.child("아이템작성")?.number_at("전달수량")?;
    let mut targets = Vec::new();
    let mut credit_percents = Vec::new();
    for monster in body.child("몬스터지정")?.children()? {
        let Some(npc) = monster.npc("몬스터Id")? else {
            return Ok(None);
        };
        let percent = match monster.text("수여확률")?.trim() {
            "" => 100,
            text => match text.parse::<u8>() {
                Ok(percent @ 1..=100) => percent,
                _ => return Ok(None),
            },
        };
        if !targets.contains(&npc) {
            targets.push(npc);
            credit_percents.push(percent);
        }
    }
    if count <= 0 || targets.is_empty() {
        return Ok(None);
    }
    if credit_percents.iter().all(|&percent| percent == 100) {
        credit_percents.clear();
    }
    Ok(Some(Objective {
        targets,
        required_count: count,
        credit_percents,
        ..Objective::default()
    }))
}

/// `반복방식` 무한 repeats without limit (0); 유한 allows `반복횟수` turn-ins.
fn repeat_limit(body: Node<'_>) -> io::Result<Option<u32>> {
    Ok(match body.text("반복방식")?.trim() {
        "무한" => Some(0),
        "유한" => u32::try_from(body.number_at("반복횟수")?)
            .ok()
            .filter(|&limit| limit > 0),
        _ => None,
    })
}

/// `채집Task`: gather `채집물지정/콜렉션Id` until `전달아이템지정/전달수량` items are held, then
/// deliver them to `대상NPC지정`. Timed gathers are not supported.
fn gather_delivery(body: Node<'_>) -> io::Result<Vec<Objective>> {
    let timer = body.child("제한시간설정")?.text("제한시간")?;
    let mut nodes = body.child("채집물지정")?.children()?;
    let mut items = body.child("전달아이템지정")?.children()?;
    let (Some(node), None, Some(item), None, Some(delivery)) = (
        nodes.next(),
        nodes.next(),
        items.next(),
        items.next(),
        body.npc("대상NPC지정")?,
    ) else {
        return Ok(Vec::new());
    };
    let collection_id = node.number_at("콜렉션Id")?;
    let item_id = item.number_at("아이템Id")?;
    let count = item.number_at("전달수량")?;
    if !matches!(timer.trim(), "" | "0,0") || collection_id <= 0 || item_id <= 0 || count <= 0 {
        return Ok(Vec::new());
    }
    Ok(vec![
        Objective {
            collection_id,
            item_id: item_id as u32,
            required_count: count,
            ..Objective::default()
        },
        Objective {
            targets: vec![delivery],
            required_count: 1,
            ..Objective::default()
        },
    ])
}

/// `조건Task` completed by one `완료조건`: using `아이템갯수` of `아이템사용/아이템Id`, or learning
/// `스킬습득/스킬Id`. Battlefield wins, enchant and gamble attempts are not supported.
fn condition(body: Node<'_>) -> io::Result<(Kind, Vec<Objective>)> {
    let mut conditions = body.child("완료조건")?.children()?;
    let (Some(condition), None) = (conditions.next(), conditions.next()) else {
        return Ok((Kind::Unsupported, Vec::new()));
    };
    Ok(match condition.name()?.as_str() {
        "아이템사용" => {
            let item = condition.number_at("아이템Id")?;
            let count = condition.number_at("아이템갯수")?.max(1);
            (
                Kind::ConditionUseItem,
                (item > 0)
                    .then_some(Objective {
                        item_id: item as u32,
                        required_count: count,
                        ..Objective::default()
                    })
                    .into_iter()
                    .collect(),
            )
        }
        "스킬습득" => {
            let skill = condition.number_at("스킬Id")?;
            (
                Kind::ConditionLearnSkill,
                (skill > 0)
                    .then_some(Objective {
                        skill_id: skill as u32,
                        required_count: 1,
                        ..Objective::default()
                    })
                    .into_iter()
                    .collect(),
            )
        }
        _ => (Kind::Unsupported, Vec::new()),
    })
}

fn gather(body: Node<'_>) -> io::Result<Option<Objective>> {
    let timer = body.child("제한시간설정")?.text("제한시간")?;
    let mut nodes = body.child("채집물지정")?.children()?;
    let mut rewards = body.child("수집아이템지정")?.children()?;
    let (Some(node), None, Some(reward), None) =
        (nodes.next(), nodes.next(), rewards.next(), rewards.next())
    else {
        return Ok(None);
    };
    let collection_id = node.number_at("콜렉션Id")?;
    let item = reward.number_at("획득아이템Id")?;
    Ok((matches!(timer.as_str(), "" | "0,0")
        && collection_id > 0
        && item > 0
        && reward.number_at("목표수량")? == 1)
        .then_some(Objective {
            collection_id,
            item_id: item as u32,
            required_count: 1,
            ..Objective::default()
        }))
}

fn item_use_objective(body: Node<'_>) -> io::Result<Option<Objective>> {
    let mut rows = body.child("아이템지정")?.children()?;
    let (Some(row), None) = (rows.next(), rows.next()) else {
        return Ok(None);
    };
    let item = row.number_at("아이템Id")?;
    Ok((item > 0).then_some(Objective {
        item_id: item as u32,
        required_count: 1,
        ..Objective::default()
    }))
}

fn direct_document_body(body: Node<'_>) -> io::Result<bool> {
    if body.number_at("보상")? != 0 {
        return Ok(false);
    }
    for field in body.children()? {
        if !matches!(field.name()?.as_str(), "아이템지정" | "저널Text" | "보상") {
            return Ok(false);
        }
    }
    Ok(true)
}

fn delivery_task(body: Node<'_>) -> io::Result<(Kind, Vec<Objective>)> {
    let Some(recipient) = body.npc("대상NPC지정")? else {
        return Ok((Kind::Unsupported, Vec::new()));
    };
    let objectives = read_objectives(body.child("아이템지정")?, |row| {
        let item_id = row.number_at("아이템Id")?;
        let required_count = row.number_at("전달수량")?;
        Ok((item_id > 0 && required_count > 0).then_some(Objective {
            targets: vec![recipient],
            item_id: item_id as u32,
            required_count,
            ..Objective::default()
        }))
    })?;
    let timer = body.child("제한시간설정")?;
    let timed = [timer.value("__value__")?, timer.text("제한시간")?]
        .iter()
        .any(|value| !matches!(value.trim(), "" | "0,0"));
    let kind = if timed {
        Kind::Unsupported
    } else {
        Kind::DeliverItem
    };
    Ok((kind, objectives))
}

fn item_amount(node: Node<'_>, id: &str, count: &str) -> io::Result<Option<QuestItemAmount>> {
    let id = node.number::<i32>(id)?.unwrap_or(0);
    let amount = node.number::<i32>(count)?.unwrap_or(0);
    Ok((id > 0 && amount > 0).then_some(QuestItemAmount {
        item_id: id as u32,
        amount,
    }))
}

fn read_reward(compensation: Node<'_>) -> io::Result<Option<QuestReward>> {
    for reward in compensation.named_children("CompensationType")? {
        if reward.value("type")? != "normal" {
            continue;
        }
        let mut items = Vec::new();
        let selectable = reward.value("itemBag")?.eq_ignore_ascii_case("selectable");
        for node in reward.named_children("Item")? {
            let Some(item) = item_amount(node, "templateId", "quantity")? else {
                continue;
            };
            let class = node.value("class")?;
            let class = class.trim();
            if class.is_empty()
                || class.eq_ignore_ascii_case("all")
                || class.eq_ignore_ascii_case("common")
            {
                items.push(QuestRewardItem {
                    item_id: item.item_id,
                    amount: item.amount as u32,
                    character_class: None,
                });
                if selectable {
                    break;
                }
            } else if let Some(class) = super::class_index(class) {
                items.push(QuestRewardItem {
                    item_id: item.item_id,
                    amount: item.amount as u32,
                    character_class: Some(class),
                });
            }
        }
        return Ok(Some(QuestReward {
            exp: reward.number::<i64>("exp")?.unwrap_or(0).max(0),
            money: reward.number::<i64>("gold")?.unwrap_or(0).max(0),
            items,
        }));
    }
    Ok(None)
}

#[derive(Clone)]
struct QuestItemRecipe {
    result: QuestItemAmount,
    ingredients: Vec<QuestItemAmount>,
    duration_ms: u32,
    social: u32,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// Recipes started by using an item, keyed by that item: `ItemData@itemMixId` pointing at a
/// certain (`successRate` 1) `ItemMixData` recipe with a result. As on the historical server,
/// using such an item crafts; a use-item task only counts the use.
fn tool_recipes(doc: &Document) -> io::Result<HashMap<u32, QuestItemRecipe>> {
    let mut recipes = HashMap::new();
    for sheet in sheets(doc, "ItemMixData")? {
        for recipe in Node::new(doc, sheet).children()? {
            let Some(id) = recipe.number::<u32>("itemMixId")?.filter(|&id| id > 0) else {
                continue;
            };
            if recipe.value("successRate")? != "1" {
                continue;
            }
            let Some(result) =
                item_amount(recipe.child("Result")?, "successItemId", "successCount")?
            else {
                continue;
            };
            let mut ingredients = Vec::new();
            for item in recipe.child("Materials")?.children()? {
                ingredients.extend(item_amount(item, "itemId", "count")?);
            }
            recipes.entry(id).or_insert(QuestItemRecipe {
                result,
                ingredients,
                duration_ms: recipe
                    .number::<u32>("progressTime")?
                    .unwrap_or_default()
                    .saturating_mul(1_000),
                social: recipe.number::<u32>("progressSocial")?.unwrap_or_default(),
            });
        }
    }
    let mut tools = HashMap::new();
    rows(doc, "ItemData", |row| {
        let (item, mix) = (row.number("id"), row.number("itemMixId"));
        if item > 0
            && let Some(recipe) = recipes.get(&mix)
        {
            tools.entry(item).or_insert_with(|| recipe.clone());
        }
    })?;
    Ok(tools)
}

/// Item effects GF strips from its quest data. A use-item task of a crafting tool spends the
/// recipe's ingredients and yields its result. Every task applies the items it inserts and
/// deletes on completion (`quest/task_items.tsv`, generated from the historical datasheets).
fn apply_item_effects(quest_id: i32, tasks: &mut [Task], tools: &HashMap<u32, QuestItemRecipe>) {
    for task in tasks.iter_mut().filter(|task| task.kind == Kind::UseItem) {
        let [goal] = task.objectives.as_slice() else {
            continue;
        };
        if let Some(recipe) = tools.get(&goal.item_id) {
            task.consumed_items = recipe.ingredients.clone();
            task.granted_items = vec![recipe.result];
            task.item_use_duration_ms = recipe.duration_ms;
            task.item_use_social = recipe.social;
        }
    }
    let merge = |into: &mut Vec<QuestItemAmount>, items: &[(u32, i32)]| {
        for &(item_id, amount) in items {
            if !into.iter().any(|entry| entry.item_id == item_id) {
                into.push(QuestItemAmount { item_id, amount });
            }
        }
    };
    for rule in tera_assets::quest_task_items(quest_id) {
        if let Some(task) = tasks
            .iter_mut()
            .find(|task| task.id == rule.task && task.kind != Kind::Unsupported)
        {
            merge(&mut task.granted_items, &rule.granted);
            merge(&mut task.consumed_items, &rule.consumed);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_destination_requires_the_declared_zone_and_a_forward_task_link() {
        let position = QuestPosition {
            zone_id: 7,
            x: 10.0,
            y: 20.0,
            z: 30.0,
        };
        let mut quest = Quest {
            tasks: vec![
                Task {
                    id: 1,
                    next_id: Some(2),
                    kind: Kind::WorkObject,
                    objectives: vec![Objective {
                        work_object_id: 23,
                        ..Objective::default()
                    }],
                    ..Task::default()
                },
                Task {
                    id: 2,
                    next_id: Some(3),
                    ..Task::default()
                },
                Task {
                    id: 3,
                    position: Some(position),
                    ..Task::default()
                },
            ],
            ..Quest::default()
        };
        assert!(quest.work_destination(23, 1..=1, 7) == Some(position));
        assert!(quest.work_destination(23, 1..=1, 8).is_none());
        assert!(quest.work_destination(24, 1..=1, 7).is_none());
        quest.tasks[1].next_id = Some(1);
        assert!(quest.work_destination(23, 1..=1, 7).is_none());
    }
}
