// SPDX-License-Identifier: AGPL-3.0-only
//! Item use (`C_USE_ITEM`), consumables, mounts, documents, crafting tools (`MIX_DISPOSAL`),
//! and quest item-use triggers.

use std::{io, sync::Arc, time::Duration};

use tera_database::{Container, Item, SkillLesson};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    handlers::{combining, currency_shop, etching},
    inventory,
    persistence::{Database, with_database},
    quests::engine::{self, Progress, Scope},
    social::{system_chat, system_message},
    world::{ItemCooldown, StackRef, Visit},
};

/// What a player combines, and with which item of the bag.
pub(super) struct Work {
    pub item: u32,
    pub item_instance: i64,
    /// How often; more than once outside of quests only.
    pub times: u32,
    /// The step of the quest it is for.
    pub task: Option<(i32, i32)>,
    pub motion: u32,
    pub duration_ms: u32,
}

pub(crate) struct PendingRecipe {
    work: Work,
    zone: i32,
    ready_at: tokio::time::Instant,
    contract: Option<i32>,
    execute_requested: bool,
}

const MERGE_CONTRACT: i32 = 33;
const MERGE_GRACE: Duration = Duration::from_secs(30);
static NEXT_MERGE_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

impl PendingRecipe {
    pub(crate) fn deadline(&self) -> tokio::time::Instant {
        if self.contract.is_some() && !self.execute_requested {
            self.ready_at + MERGE_GRACE
        } else {
            self.ready_at
        }
    }
}

enum QuestItemResult {
    Unmatched,
    Rejected,
    Delivery,
    /// The recipe made this item; the bag slots it changed.
    Crafted {
        item: tera_datacenter::QuestItemAmount,
        slots: Vec<i32>,
    },
    Applied(Box<Progress>),
    Prepare {
        duration: u32,
        motion: u32,
        task: (i32, i32),
        item_instance: i64,
    },
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let boxes = super::boxes::dispatch(db.clone(), catalog.clone(), visit, code, packet);
    if let Some(frames) = boxes.await? {
        return Ok(Some(frames));
    }
    let crafting = super::crafting::dispatch(db.clone(), catalog.clone(), visit, code, packet);
    if let Some(frames) = crafting.await? {
        return Ok(Some(frames));
    }
    match code {
        opcode::C_USE_ITEM => use_configured_item(db, catalog, visit, packet).await,
        opcode::C_MERGE_ITEM => open_merge_contract(db, catalog, visit, packet).await,
        opcode::C_MERGE_ITEM_EXECUTE => {
            let id = C_MERGE_ITEM_EXECUTE::decode(packet)?.ContractId;
            if let Some(recipe) = visit.contracts.pending_recipe.as_mut()
                && recipe.contract == Some(id)
                && tokio::time::Instant::now() < recipe.ready_at + MERGE_GRACE
            {
                recipe.execute_requested = true;
                // Whoever asks early gets it once the time is up.
                if tokio::time::Instant::now() < recipe.ready_at {
                    return Ok(Some(Vec::new()));
                }
                return finish_recipe(db, catalog, visit).await.map(Some);
            }
            Ok(Some(Vec::new()))
        }
        opcode::C_CANCEL_CONTRACT => {
            if let Some(frames) = super::looks::cancel(visit, packet)? {
                return Ok(Some(frames));
            }
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != MERGE_CONTRACT {
                return Ok(None);
            }
            if visit
                .contracts
                .pending_recipe
                .as_ref()
                .is_some_and(|recipe| recipe.contract == Some(request.Id))
            {
                let recipe = visit.contracts.pending_recipe.take().unwrap();
                return finish_recipe_frames(visit, &recipe, false).map(Some);
            }
            Ok(Some(Vec::new()))
        }
        _ => Ok(None),
    }
}

async fn open_merge_contract(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let request = C_MERGE_ITEM::decode(packet)?;
    let owner = visit.character().Id;
    let places = [
        (request.FirstPocket, request.FirstSlot),
        (request.SecondPocket, request.SecondSlot),
    ];
    if places[0] == places[1] || visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    let bag = with_database(db.clone(), move |store| {
        let items = |bag| store.items(owner, bag).map_err(io::Error::other);
        let mut both = items(Container::Inventory)?;
        both.extend(items(Container::Pocket)?);
        Ok(both)
    })
    .await?;
    let find = |(pocket, slot): (i32, i32)| {
        let container = match pocket {
            0 => Container::Inventory,
            1 => Container::Pocket,
            _ => return None,
        };
        bag.iter().find(|item| {
            item.position.container == container && u32::try_from(slot) == Ok(item.position.slot)
        })
    };
    let (Some(first), Some(second)) = (find(places[0]), find(places[1])) else {
        return Ok(Some(Vec::new()));
    };
    if first.ends_at.is_some() && second.ends_at.is_some() {
        return extend(db, catalog, visit, first, second).await.map(Some);
    }
    if places.iter().any(|&(pocket, _)| pocket != 0) {
        return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]).map(Some);
    }
    // The one whose recipe takes the other starts it, above all the one it was dropped on.
    let starts = |tool: &Item, other: &Item| {
        let items = &catalog.items;
        items.mix(tool.template).map_or_else(
            || items.mix_timing(tool.template).is_some(),
            |mix| {
                mix.materials
                    .iter()
                    .any(|&(kind, _)| kind == other.template)
            },
        )
    };
    let tool = [(second, first), (first, second)]
        .into_iter()
        .find_map(|(tool, other)| starts(tool, other).then_some(tool));
    let Some((id, instance)) = tool.map(|tool| (tool.template, tool.db_id)) else {
        return Ok(Some(Vec::new()));
    };
    if !crate::item_sections::allows(visit, id) {
        return system_message("SMT_CANT_USE_ITEM_MISS_AREA", &[]).map(Some);
    }
    let quest = try_use_quest_item(
        db.clone(),
        catalog.clone(),
        visit,
        id,
        Some(instance),
        None,
        true,
    );
    if let Some(frames) = quest.await? {
        return Ok(Some(frames));
    }
    let begun = combining::begin(db, &catalog, visit, (id, Some(instance)), 1).await?;
    Ok(Some(begun.unwrap_or_default()))
}

/// Adds the time that `dragged` has left to `target` and uses it up. Only an item that is bound
/// while the other is not stays instead, so that no bound time gets onto a free item.
async fn extend(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    dragged: &Item,
    target: &Item,
) -> io::Result<Vec<Vec<u8>>> {
    if [dragged, target].iter().any(|item| {
        visit
            .contracts
            .holds(StackRef::new(item.db_id, item.template))
    }) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let group = |item: &Item| catalog.items.lifetime_group(item.template);
    match (group(dragged), group(target)) {
        (Some(one), Some(other)) if one == other => {}
        (Some(_), Some(_)) => return system_message("SMT_PERIOD_ITEM_CANT_MERGE_CATEGORY", &[]),
        _ => return system_message("SMT_PERIOD_ITEM_CANT_MERGE_ITEM", &[]),
    }
    let (spent, kept) = if dragged.soulbound && !target.soulbound {
        (target, dragged)
    } else {
        (dragged, target)
    };
    let (owner, spent, id) = (visit.character().Id, spent.db_id, kept.db_id);
    let known = catalog.clone();
    let extended = with_database(db.clone(), move |store| {
        let binds = |crystal| known.items.crystal_binds(crystal);
        store
            .extend_item(owner, spent, id, binds)
            .map_err(io::Error::other)
    })
    .await?;
    let Some((ends_at, mailed)) = extended else {
        return system_message("SMT_PERIOD_ITEM_CANT_MERGE_FAIL", &[]);
    };
    visit.lifetimes.extended(id);
    let left = ends_at - visit.clock.now();
    let mut frames = inventory::initial(db.clone(), catalog, visit).await?;
    if mailed {
        frames.push(crate::handlers::mail::counters(db, owner).await?);
    }
    frames.extend(system_message(
        "SMT_PERIOD_ITEM_CANT_MERGE_SUCCESS",
        &[
            ("ItemName", &format!("@item:{}", kept.template)),
            ("Day", &(left / 86_400).to_string()),
            ("Hour", &(left % 86_400 / 3_600).to_string()),
            ("Min", &(left % 3_600 / 60).to_string()),
        ],
    )?);
    Ok(frames)
}

/// Uses one `item` of the player as if they had clicked on it.
pub(crate) async fn use_one(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let click = C_USE_ITEM {
        OwnerId: visit.game_id(),
        ItemId: item,
        ..Default::default()
    };
    let used = use_configured_item(db, catalog, visit, &click.encode()?).await?;
    Ok(used.unwrap_or_default())
}

async fn use_configured_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let request = C_USE_ITEM::decode(packet)?;
    let item = request.ItemId;
    let owner = visit.character().Id;
    let game_id = visit.game_id();
    if request.OwnerId != 0 && request.OwnerId != game_id && request.OwnerId != owner as u64 {
        return Ok(Some(Vec::new()));
    }
    // Territory-only items work only where an area section enables them, as the client
    // already enforces once the section's lists arrive.
    if !crate::item_sections::allows(visit, item) {
        return system_message("SMT_CANT_USE_ITEM_MISS_AREA", &[]).map(Some);
    }
    let id = match request.DbId {
        0 => None,
        id => match i64::try_from(id) {
            Ok(id) => Some(id),
            Err(_) => return Ok(Some(Vec::new())),
        },
    };
    if let Some(frames) = try_use_quest_item(
        db.clone(),
        catalog.clone(),
        visit,
        item,
        id,
        None,
        catalog.items.mix_timing(item).is_some(),
    )
    .await?
    {
        return Ok(Some(frames));
    }
    let etching = etching::use_item(db.clone(), &catalog, visit, (item, id), request.Target);
    if let Some(frames) = etching.await? {
        return Ok(Some(frames));
    }
    if let Some(frames) =
        super::travel::use_item(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    if let Some(frames) = super::resurrection::read(db.clone(), &catalog, visit, item, id).await? {
        return Ok(Some(frames));
    }
    if let Some(frames) =
        super::boxes::use_item(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    if let Some(frames) =
        super::cubes::use_item(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    if let Some(frames) = super::noctenium::use_item(db.clone(), &catalog, visit, item).await? {
        return Ok(Some(frames));
    }
    if let Some(frames) = super::fishing::use_rod(db.clone(), &catalog, visit, item, id).await? {
        return Ok(Some(frames));
    }
    if let Some(frames) = super::fishing::use_bait(db.clone(), catalog.clone(), visit, item).await?
    {
        return Ok(Some(frames));
    }
    if let Some(frames) =
        super::crafting::use_design(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    if tera_assets::token_shop(item).is_some() || catalog.items.is_token(item) {
        return currency_shop::use_token(db, &catalog, visit, item, id)
            .await
            .map(Some);
    }
    // A box or token with a recipe is opened by itself and combined by dropping a material on it.
    // "Combine all" asks for as many as the materials allow.
    let times = u32::try_from(request.Amount).unwrap_or(0).max(1);
    let begun = combining::begin(db.clone(), &catalog, visit, (item, id), times);
    if let Some(frames) = begun.await? {
        return Ok(Some(frames));
    }
    if let Some(page) = catalog.document_page(item) {
        if visit.vitals().hp <= 0 {
            return Ok(Some(Vec::new()));
        }
        let document_db = db.clone();
        let held = with_database(db, move |store| {
            Ok(store
                .items(owner, Container::Inventory)
                .map_err(io::Error::other)?
                .iter()
                .any(|entry| entry.template == item && id.is_none_or(|key| key == entry.db_id)))
        })
        .await?;
        if !held {
            return Ok(Some(Vec::new()));
        }
        let mut frames = visit.dialogs.read_document(game_id, item, page)?;
        frames.extend(credit_use(document_db, catalog, visit, item).await?);
        return Ok(Some(frames));
    }
    if let Some(skill_id) = catalog.items.skillbook_skill(item) {
        if visit.vitals().hp <= 0 {
            return Ok(Some(Vec::new()));
        }
        if visit.character().Level < catalog.items.book_level(item) {
            return system_message("SMT_SKILLBOOK_REQUIRED_LEVEL_MISMATCH", &[]).map(Some);
        }
        let time = catalog.items.skill_time(item);
        let lesson = with_database(db.clone(), move |store| {
            store
                .learn_from_item(owner, item, id, u64::from(skill_id), time)
                .map_err(io::Error::other)
        })
        .await?;
        let mut frames = match lesson {
            SkillLesson::Refused => return Ok(Some(Vec::new())),
            SkillLesson::Known => {
                return system_message("SMT_SKILLBOOK_ALREADY_LEARNED", &[]).map(Some);
            }
            SkillLesson::Learned => vec![
                S_SKILL_LEARN_RESULT {
                    Success: true,
                    NewSkill: skill_id,
                    ..Default::default()
                }
                .encode()?,
            ],
            SkillLesson::Extended => {
                let name = format!("@skill:{skill_id}");
                system_message("SMT_EXTEND_SKILL_PERIOD", &[("SkillName", &name)])?
            }
        };
        frames.extend(crate::quests::skills::skills(db.clone(), catalog.clone(), visit).await?);
        frames.extend(inventory::initial(db, catalog, visit).await?);
        return Ok(Some(frames));
    }
    if let Some(frames) =
        crate::handlers::polishing::use_item(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    if let Some(frames) =
        crate::handlers::coins::use_item(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    if let Some(frames) =
        crate::handlers::glyphs::use_item(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    if let Some(frames) =
        crate::handlers::ep::use_item(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    let registered =
        crate::handlers::cards::use_item(db.clone(), &catalog, visit, item, request.Amount);
    if let Some(frames) = registered.await? {
        return Ok(Some(frames));
    }
    if let Some(frames) =
        super::looks::use_item(db.clone(), catalog.clone(), visit, item, id).await?
    {
        return Ok(Some(frames));
    }
    if let Some(gives) = catalog.items.companion(item) {
        return crate::companions::adopt(db, catalog, visit, item, id, gives)
            .await
            .map(Some);
    }
    if let Some(more) = catalog.items.companion_places(item) {
        return crate::companions::make_room(db, catalog, visit, (item, id), more)
            .await
            .map(Some);
    }
    let Some(effect) = catalog.items.use_effect(item).cloned() else {
        return use_for_task(db, catalog, visit, item, id).await;
    };
    let cooldown_key = catalog
        .items
        .cooldown_group(item)
        .map_or(ItemCooldown::Item(item), ItemCooldown::Group);
    let mut vitals = visit.vitals();
    if vitals.hp <= 0 || !visit.item_ready(cooldown_key) {
        return Ok(Some(Vec::new()));
    }
    // The linked common skill's `HpDiff`, `MpDiff` and abnormalities define the effect.
    let hp_gain = if effect.hp_diff > 0 {
        (f64::from(effect.hp_diff) * visit.healing_received()).round() as i64
    } else {
        i64::from(effect.hp_diff)
    };
    let mp_gain = effect.mp_for(visit.character().Class);
    let apply = move |vitals: &mut crate::vitals::Vitals| {
        vitals.hp = (vitals.hp + hp_gain).clamp(0, vitals.max_hp);
        vitals.mp = (vitals.mp + mp_gain).clamp(0, vitals.max_mp);
    };
    apply(&mut vitals);
    let (hp, mp) = (vitals.hp, vitals.mp);
    if !with_database(db.clone(), move |db| {
        db.consume_healing_item(owner, item, id, hp, mp)
            .map_err(io::Error::other)
    })
    .await?
    {
        return Ok(Some(Vec::new()));
    }
    let cooldown = catalog.items.cooldown_sec(item);
    // Hits landed while the store was busy: the item changes what they left, and does nothing
    // for a character they killed.
    let mut frames = Vec::new();
    if let Some(changed) = visit.change_vitals(apply)? {
        frames.extend(changed);
        for &abnormality in &effect.abnormalities {
            let duration = catalog.abnormality_duration(abnormality).unwrap_or(10_000);
            frames.extend(visit.apply_abnormality(abnormality, duration)?);
        }
    }
    if cooldown > 0 {
        visit.start_item_cooldown(cooldown_key, Duration::from_secs(cooldown as u64));
        frames.push(
            S_START_COOLTIME_ITEM {
                ItemId: item,
                Cooldown: cooldown,
            }
            .encode()?,
        );
    }
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    visit
        .achievement_events
        .push(crate::achievements::Event::ItemUsed(item));
    frames.extend(credit_use(db, catalog, visit, item).await?);
    Ok(Some(frames))
}

/// Condition tasks count uses of `item` after its normal effect.
async fn credit_use(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
) -> io::Result<Vec<Vec<u8>>> {
    crate::quests::credit_objectives(db, catalog, visit, move |_, task| {
        task.condition_item_credits(item)
    })
    .await
}

/// Uses an item that does nothing but what a quest task waits for: its skill plays, and the use
/// counts and takes one of the item (an emulator choice). `None` when no task waits.
async fn use_for_task(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    id: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let rows = crate::quests::cached_journal(db.clone(), visit).await?;
    let waits = rows.iter().any(|row| {
        !row.completed
            && row.step > 0
            && catalog
                .quest(row.id)
                .and_then(|quest| quest.task(row.step))
                .is_some_and(|task| !task.condition_item_credits(item).is_empty())
    });
    if !waits {
        return Ok(None);
    }
    if !super::travel::scrolls::ready(&catalog, visit, item) {
        return Ok(Some(Vec::new()));
    }
    let (owner, class) = (visit.character().Id, visit.character().Class);
    let rules = catalog.clone();
    let (progress, slots) = with_database(db.clone(), move |store| {
        let scope = Scope {
            only: None,
            item: Some((item, id)),
            ..Default::default()
        };
        let before = inventory::bag_snapshot(store, owner)?;
        let progress = engine::run(store, &rules, owner, class, scope, |_, task| {
            let credits = task.condition_item_credits(item);
            Ok((!credits.is_empty()).then(|| engine::Finish {
                credits,
                ..Default::default()
            }))
        })?;
        if !progress.is_empty() {
            let used = tera_database::QuestItemChange {
                item,
                amount: -1,
                mode: tera_database::QuestItemMode::DiscardOwned,
            };
            store
                .change_items(owner, &[used])
                .map_err(io::Error::other)?;
        }
        let after = inventory::bag_snapshot(store, owner)?;
        Ok((progress, inventory::changed_slots(&before, &after)))
    })
    .await?;
    if progress.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let mut frames = Vec::new();
    if let Some(skill) = catalog
        .items
        .link_skill(item)
        .and_then(|skill| u32::try_from(skill).ok())
        .filter(|&skill| skill > 0)
    {
        frames.extend(crate::combat::play_item_skill(visit, skill)?);
    }
    frames.extend(super::travel::scrolls::used(&catalog, visit, item)?);
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    frames.extend(inventory::changed_slot_frame(slots)?);
    frames.extend(engine::publish(db, catalog, visit, progress).await?);
    Ok(Some(frames))
}

async fn try_use_quest_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item_id: u32,
    item_instance: Option<i64>,
    finishing: Option<(i32, i32)>,
    native_merge: bool,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if item_id == 0 {
        return Ok(None);
    }
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let cat = catalog.clone();
    let recipe_pending =
        visit.contracts.pending_recipe.is_some() || visit.contracts.crafting.is_some();
    let alive = visit.vitals().hp > 0;
    let result = with_database(db.clone(), move |store| {
        let rows = store.quest_journal(owner).map_err(io::Error::other)?;
        let mut deliver_hint = false;
        let mut matched = false;
        for row in rows.into_iter().filter(|r| !r.completed && r.step > 0) {
            if finishing.is_some_and(|task| task != (row.id, row.step)) {
                continue;
            }
            let Some(quest) = cat.quest(row.id) else {
                continue;
            };
            let Some(task) = quest.task(row.step) else {
                continue;
            };
            let credits = task.use_item_credits(item_id);
            if !credits.is_empty() {
                matched = true;
                if !alive {
                    continue;
                }
                let (duration, motion) = if task.item_use_duration_ms > 0 {
                    (task.item_use_duration_ms, task.item_use_social)
                } else {
                    cat.items
                        .mix_timing(item_id)
                        .map_or((0, 0), |timing| (timing.duration_ms, timing.social))
                };
                if duration > 0 && finishing.is_none() {
                    if recipe_pending {
                        return Ok(QuestItemResult::Rejected);
                    }
                    let bag = store
                        .items(owner, Container::Inventory)
                        .map_err(io::Error::other)?;
                    let Some(tool) = bag.iter().find(|item| {
                        item.template == item_id && item_instance.is_none_or(|id| id == item.db_id)
                    }) else {
                        return Ok(QuestItemResult::Rejected);
                    };
                    if task.consumed_items.iter().any(|required| {
                        bag.iter()
                            .filter(|item| item.template == required.item_id)
                            .map(|item| i64::from(item.amount))
                            .sum::<i64>()
                            < i64::from(required.amount)
                    }) {
                        return Ok(QuestItemResult::Rejected);
                    }
                    return Ok(QuestItemResult::Prepare {
                        duration,
                        motion,
                        task: (row.id, row.step),
                        item_instance: tool.db_id,
                    });
                }
                let progress = engine::credit(
                    store,
                    &cat,
                    owner,
                    class,
                    Scope {
                        only: Some((row.id, row.step)),
                        item: Some((item_id, item_instance)),
                        ..Default::default()
                    },
                    |_, task| task.use_item_credits(item_id),
                )?;
                if !progress.is_empty() {
                    return Ok(QuestItemResult::Applied(Box::new(progress)));
                }
            } else if let Some(craft) = task.crafts.iter().find(|craft| craft.tool == item_id) {
                matched = true;
                if !alive {
                    continue;
                }
                let change = |item: u32, amount| tera_database::QuestItemChange {
                    item,
                    amount,
                    mode: tera_database::QuestItemMode::Exact,
                };
                if craft.duration_ms > 0 && finishing.is_none() {
                    if recipe_pending {
                        return Ok(QuestItemResult::Rejected);
                    }
                    let bag = store
                        .items(owner, Container::Inventory)
                        .map_err(io::Error::other)?;
                    let holds = |item: u32| {
                        bag.iter()
                            .filter(|held| held.template == item)
                            .map(|held| i64::from(held.amount))
                            .sum::<i64>()
                    };
                    let tool = bag.iter().find(|item| {
                        item.template == item_id && item_instance.is_none_or(|id| id == item.db_id)
                    });
                    let Some(tool) = tool.filter(|_| {
                        craft
                            .materials
                            .iter()
                            .all(|material| holds(material.item_id) >= i64::from(material.amount))
                    }) else {
                        return Ok(QuestItemResult::Rejected);
                    };
                    return Ok(QuestItemResult::Prepare {
                        duration: craft.duration_ms,
                        motion: craft.social,
                        task: (row.id, row.step),
                        item_instance: tool.db_id,
                    });
                }
                let before = inventory::bag_snapshot(store, owner)?;
                let mut changes = Vec::new();
                if cat.items.mix(craft.tool).is_none_or(|mix| mix.uses_start) {
                    changes.push(change(craft.tool, -1));
                }
                changes.extend(
                    craft
                        .materials
                        .iter()
                        .map(|material| change(material.item_id, -material.amount)),
                );
                changes.push(change(craft.result.item_id, craft.result.amount));
                if store
                    .change_items(owner, &changes)
                    .map_err(io::Error::other)?
                {
                    let after = inventory::bag_snapshot(store, owner)?;
                    return Ok(QuestItemResult::Crafted {
                        item: craft.result,
                        slots: inventory::changed_slots(&before, &after),
                    });
                }
            } else if task.matches_deliver_item(item_id) {
                deliver_hint = true;
            }
        }
        Ok(if deliver_hint {
            QuestItemResult::Delivery
        } else if matched {
            QuestItemResult::Rejected
        } else {
            QuestItemResult::Unmatched
        })
    })
    .await?;
    match result {
        QuestItemResult::Applied(progress) => {
            let document = catalog.document_page(item_id);
            let mut frames = Vec::new();
            if document.is_none()
                && let Some(skill_id) = catalog.items.link_skill(item_id)
                && let Ok(raw) = u32::try_from(skill_id)
            {
                frames.extend(crate::combat::play_item_skill(visit, raw)?);
            }
            frames.extend(engine::publish(db, catalog.clone(), visit, *progress).await?);
            if let Some(page) = document {
                frames.extend(
                    visit
                        .dialogs
                        .read_document(visit.game_id(), item_id, page)?,
                );
            }
            Ok(Some(frames))
        }
        QuestItemResult::Crafted { item, slots } => {
            let mut frames = vec![crate::combat::loot::loot_item_popup(
                &catalog,
                &visit.character().Name,
                item.item_id,
                item.amount,
            )?];
            frames.extend(inventory::initial(db, catalog, visit).await?);
            frames.extend(inventory::changed_slot_frame(slots)?);
            Ok(Some(frames))
        }
        QuestItemResult::Prepare {
            duration,
            motion,
            task,
            item_instance,
        } => {
            let work = Work {
                item: item_id,
                item_instance,
                times: 1,
                task: Some(task),
                motion,
                duration_ms: duration,
            };
            prepare(visit, work, native_merge).map(Some)
        }
        QuestItemResult::Delivery if finishing.is_none() => Ok(Some(system_chat(
            "Bring this quest item to the NPC marked on your quest tracker.",
        )?)),
        QuestItemResult::Rejected if finishing.is_none() => Ok(Some(Vec::new())),
        _ => Ok(None),
    }
}

/// Begins `work`, in the client's window for combining or with a bar alone.
pub(super) fn prepare(
    visit: &mut Visit,
    work: Work,
    by_contract: bool,
) -> io::Result<Vec<Vec<u8>>> {
    let contract = by_contract.then(|| {
        (NEXT_MERGE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) & (i32::MAX as u32))
            as i32
    });
    let opening = if let Some(id) = contract {
        S_REQUEST_CONTRACT {
            SenderName: visit.character().Name.clone(),
            SenderId: visit.game_id(),
            Type: MERGE_CONTRACT,
            Id: id,
            ..Default::default()
        }
        .encode()?
    } else {
        S_START_PRODUCE {
            DurationMs: i64::from(work.duration_ms),
        }
        .encode()?
    };
    let mut frames = vec![opening];
    if work.motion != 0 {
        let social = S_SOCIAL {
            Target: visit.game_id(),
            Animation: work.motion,
            ..Default::default()
        }
        .encode()?;
        visit.broadcast_space_except(&social);
        frames.push(social);
    }
    visit.contracts.pending_recipe = Some(PendingRecipe {
        zone: visit.location().0,
        ready_at: tokio::time::Instant::now() + Duration::from_millis(u64::from(work.duration_ms)),
        contract,
        execute_requested: false,
        work,
    });
    Ok(frames)
}

pub(crate) async fn finish_recipe(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(recipe) = visit.contracts.pending_recipe.take() else {
        return Ok(Vec::new());
    };
    let ready = visit.location().0 == recipe.zone
        && (recipe.contract.is_none() || recipe.execute_requested);
    let Work {
        item,
        item_instance,
        times,
        task,
        ..
    } = recipe.work;
    if ready && task.is_none() {
        let (success, frames) =
            combining::finish(db, catalog, visit, (item, item_instance), times).await?;
        let mut all = finish_recipe_frames(visit, &recipe, success)?;
        all.extend(frames);
        return Ok(all);
    }
    let result = if ready && !crate::item_sections::allows(visit, item) {
        let mut frames = finish_recipe_frames(visit, &recipe, false)?;
        frames.extend(system_message("SMT_CANT_USE_ITEM_MISS_AREA", &[])?);
        return Ok(frames);
    } else if ready {
        try_use_quest_item(db, catalog, visit, item, Some(item_instance), task, false).await?
    } else {
        None
    };
    let mut frames = finish_recipe_frames(visit, &recipe, result.is_some())?;
    frames.extend(result.into_iter().flatten());
    Ok(frames)
}

pub(super) fn finish_recipe_frames(
    visit: &Visit,
    recipe: &PendingRecipe,
    success: bool,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = if let Some(id) = recipe.contract {
        vec![
            S_MERGE_ITEM_EXECUTE_RESULT {
                ContractId: id,
                Success: success,
            }
            .encode()?,
            S_CANCEL_CONTRACT {
                SenderId: visit.game_id(),
                Type: MERGE_CONTRACT,
                Id: id,
                ..Default::default()
            }
            .encode()?,
        ]
    } else {
        vec![S_END_PRODUCE { Success: success }.encode()?]
    };
    if recipe.work.motion != 0 {
        let cancel = S_SOCIAL_CANCEL {
            Target: visit.game_id(),
        }
        .encode()?;
        visit.broadcast_space_except(&cancel);
        frames.push(cancel);
    }
    Ok(frames)
}
