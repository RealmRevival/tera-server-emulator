// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn direct_document_body(body: Node<'_>) -> io::Result<bool> {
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

/// A delivery whose task names no item is a visit: the flag item it speaks of is only cleaned up.
pub(super) fn delivery_task(body: Node<'_>) -> io::Result<(Kind, Vec<Objective>)> {
    let Some(recipient) = body.npc("대상NPC지정")? else {
        return Ok((Kind::Unsupported, Vec::new()));
    };
    let items = body.child("아이템지정")?;
    if items.children()?.next().is_none() {
        let visit = Objective {
            targets: vec![recipient],
            required_count: 1,
            ..Objective::default()
        };
        return Ok((Kind::VisitNpc, vec![visit]));
    }
    let objectives = read_objectives(items, |row| {
        let item_id = row.number_at("아이템Id")?;
        let required_count = row.amount("전달수량")?;
        Ok((item_id > 0 && required_count > 0).then_some(Objective {
            targets: vec![recipient],
            item_id: item_id as u32,
            required_count,
            ..Objective::default()
        }))
    })?;
    Ok((Kind::DeliverItem, objectives))
}

pub(super) fn item_amount(
    node: Node<'_>,
    id: &str,
    count: &str,
) -> io::Result<Option<QuestItemAmount>> {
    let id = node.number::<i32>(id)?.unwrap_or(0);
    let amount = node.number::<i32>(count)?.unwrap_or(0);
    Ok((id > 0 && amount > 0).then_some(QuestItemAmount {
        item_id: id as u32,
        amount,
    }))
}

#[derive(Clone)]
pub(super) struct QuestItemRecipe {
    result: QuestItemAmount,
    ingredients: Vec<QuestItemAmount>,
    duration_ms: u32,
    social: u32,
}

pub(super) fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// Recipes started by using an item, keyed by that item: `ItemData@itemMixId` pointing at a
/// certain (`successRate` 1) `ItemMixData` recipe with a result. Using such an item
/// crafts; a use-item task only counts the use.
pub(super) fn tool_recipes(doc: &Document) -> io::Result<HashMap<u32, QuestItemRecipe>> {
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

/// The recipes whose result a delivery asks for, with the tool that starts each.
pub(super) fn delivery_crafts(
    wanted: &[Objective],
    tools: &HashMap<u32, QuestItemRecipe>,
) -> Vec<TaskCraft> {
    let mut crafts: Vec<_> = tools
        .iter()
        .filter(|(_, recipe)| {
            wanted
                .iter()
                .any(|goal| goal.item_id == recipe.result.item_id)
        })
        .map(|(&tool, recipe)| TaskCraft {
            tool,
            materials: recipe.ingredients.clone(),
            result: recipe.result,
            duration_ms: recipe.duration_ms,
            social: recipe.social,
        })
        .collect();
    crafts.sort_unstable_by_key(|craft| craft.tool);
    crafts
}

/// Item effects applied on quest task completion. A use-item task of a crafting tool spends the
/// recipe's ingredients and yields its result. Every task applies the items it inserts and
/// deletes on completion (`quest/task_items.tsv`).
pub(super) fn apply_item_effects(
    quest_id: i32,
    tasks: &mut [Task],
    tools: &HashMap<u32, QuestItemRecipe>,
) {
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
    // A list may name an item several times; what the task itself moves already is not repeated.
    let merge = |into: &mut Vec<QuestItemAmount>, items: &[(u32, i32)]| {
        let own = into.len();
        for &(item_id, amount) in items {
            match into.iter().position(|entry| entry.item_id == item_id) {
                Some(index) if index < own => {}
                Some(index) => into[index].amount += amount,
                None => into.push(QuestItemAmount { item_id, amount }),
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
