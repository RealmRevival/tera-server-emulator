// SPDX-License-Identifier: AGPL-3.0-only
//! Enchanting (contract 88). An attempt costs its price and materials whether it succeeds or
//! not. A failure raises the item's failure bonus and may cost a level or damage the item,
//! which then needs a repair (`handlers/repair.rs`) before the next attempt. No attempt destroys
//! an item.
//!
//! Which row an item uses and its highest level come from the client's data, chances and costs
//! from `progression/enchanting.tsv`. Items without a known cost are refused.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_assets::{EnchantStep, FULL_FAILURE_BONUS};
use tera_database::{Container, Item, ItemCondition, Store};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, sysmsg, wire::Packet};

use crate::{
    damage::{Roll, SplitMix},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(super) const CONTRACT: i32 = 88;
/// Motions of the running progress bar, a success and a failure.
pub(super) const PROGRESS_MOTION: u32 = 37;
pub(super) const SUCCESS_MOTION: u32 = 20;
const FAILURE_MOTION: u32 = 29;
static NEXT_ID: AtomicI32 = AtomicI32::new(10000);

/// An open window that works on one item, and the item in it: instance and template.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ItemContract {
    pub id: i32,
    pub item: Option<(u64, u32)>,
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let current = visit.contracts.enchant;
    let open = |id| current.filter(|contract| contract.id == id);
    match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            if !may_open(visit) {
                return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]).map(Some);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.enchant = Some(ItemContract { id, item: None });
            opened(visit, CONTRACT, id).map(Some)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if open(request.Id).is_none() {
                return Ok(Some(Vec::new()));
            }
            visit.contracts.enchant = None;
            Ok(Some(vec![cancelled(visit, CONTRACT, request.Id)?]))
        }
        opcode::C_REGISTER_ENCHANT_ITEM => {
            let request = C_REGISTER_ENCHANT_ITEM::decode(packet)?;
            let Some(contract) = open(request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            register(db, catalog, visit, contract, &request)
                .await
                .map(Some)
        }
        opcode::C_UNREGISTER_ENCHANT_ITEM => {
            let request = C_UNREGISTER_ENCHANT_ITEM::decode(packet)?;
            let Some(contract) = open(request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            visit.contracts.enchant = Some(ItemContract {
                item: None,
                ..contract
            });
            let item = (request.DbId, request.ItemId as u32);
            Ok(Some(vec![unregistered(contract.id, item)?]))
        }
        // Only starts the progress bar; the attempt is `C_REQUEST_ENCHANT`.
        opcode::C_START_ENCHANT => {
            let request = C_START_ENCHANT::decode(packet)?;
            if open(request.ContractId).is_none() {
                return Ok(Some(Vec::new()));
            }
            Ok(Some(vec![play(visit, PROGRESS_MOTION)?]))
        }
        opcode::C_REQUEST_ENCHANT => {
            let request = C_REQUEST_ENCHANT::decode(packet)?;
            let Some(contract) = open(request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            enchant(db, catalog, visit, contract, &request)
                .await
                .map(Some)
        }
        _ => Ok(None),
    }
}

/// Whether the player can open a window that works on items: alive, standing still, on foot,
/// and neither acting, reacting nor gathering. Moving later does not close the window.
pub(crate) fn may_open(visit: &Visit) -> bool {
    may_work(visit)
        && !visit.moving()
        && visit.reacting().is_none()
        && !visit.gathering.in_progress()
        && visit.mount_id == 0
        && !visit.airborne()
}

/// Whether the player can work on an item in an open window: alive and not using a skill.
pub(super) fn may_work(visit: &Visit) -> bool {
    visit.vitals().hp > 0 && visit.combat.active_skill_id().is_none()
}

/// Closes the windows of a dying player that work on items; being hit does not.
pub(crate) fn end_on_death(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let enchant = visit.contracts.enchant.take().map(|open| open.id);
    let repair = visit.contracts.repair.take().map(|open| open.id);
    let binding = visit.contracts.binding.take().map(|open| open.id);
    let options = visit.contracts.options.take();
    let boxes = visit.contracts.boxes.take().map(|open| open.id);
    let ep_reset = visit.contracts.ep_reset.take().map(|open| open.id);
    let raising = visit.contracts.raising.take().map(|open| open.id);
    let scroll = visit.contracts.scroll.take();
    // A fusion that has happened still shows its result.
    let cube = &mut visit.contracts.cube;
    let cube = cube.take_if(|open| open.ready_at().is_none());
    [
        (CONTRACT, enchant),
        (super::repair::CONTRACT, repair),
        (super::binding::CONTRACT, binding),
        (super::boxes::CONTRACT, boxes),
        (super::ep::RESET_CONTRACT, ep_reset),
        (super::enchant_scrolls::CONTRACT, scroll),
        (super::companions::raising::CONTRACT, raising),
        (
            options.map_or(0, |open| open.kind),
            options.map(|open| open.id),
        ),
        (
            cube.as_ref().map_or(0, |open| open.kind),
            cube.as_ref().map(|open| open.id),
        ),
    ]
    .into_iter()
    .filter_map(|(kind, id)| Some(cancelled(visit, kind, id?)))
    .collect()
}

pub(super) fn opened(visit: &Visit, kind: i32, id: i32) -> io::Result<Vec<Vec<u8>>> {
    let contract = S_REQUEST_CONTRACT {
        SenderName: visit.character().Name.clone(),
        SenderId: visit.game_id(),
        Type: kind,
        Id: id,
        ..Default::default()
    };
    Ok(vec![contract.encode()?])
}

pub(super) fn cancelled(visit: &Visit, kind: i32, id: i32) -> io::Result<Vec<u8>> {
    S_CANCEL_CONTRACT {
        SenderId: visit.game_id(),
        Type: kind,
        Id: id,
        ..Default::default()
    }
    .encode()
}

fn unregistered(id: i32, (db_id, template): (u64, u32)) -> io::Result<Vec<u8>> {
    S_UNREGISTER_ENCHANT_ITEM {
        ContractId: id,
        DbId: db_id,
        ItemId: template,
    }
    .encode()
}

/// Shows a motion of the player to everyone around; returns the player's own frame.
pub(super) fn play(visit: &Visit, motion: u32) -> io::Result<Vec<u8>> {
    let social = S_SOCIAL {
        Target: visit.game_id(),
        Animation: motion,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&social);
    Ok(social)
}

/// The single item `db_id` the character carries or wears, if it is the `template` the client
/// names.
pub(super) fn owned(
    store: &Store,
    owner: i32,
    db_id: u64,
    template: i32,
) -> io::Result<Option<Item>> {
    let item = store.item(owner, db_id as i64).map_err(io::Error::other)?;
    Ok(item.filter(|item| {
        item.template as i32 == template && item.amount == 1 && item.position.container.is_carried()
    }))
}

/// The message about a material or the money the character lacks, if any.
pub(super) fn missing_cost(
    store: &Store,
    owner: i32,
    price: i64,
    materials: &[(u32, u32)],
) -> io::Result<Option<String>> {
    for &(material, amount) in materials {
        let held = store
            .amount_in_bag(owner, material)
            .map_err(io::Error::other)?;
        if held < u64::from(amount) {
            let (name, amount) = (format!("@item:{material}"), amount.to_string());
            let params = [("ItemName", name.as_str()), ("Amount", amount.as_str())];
            return Ok(Some(sysmsg::format(
                "SMT_CANT_ENCHANT_NEED_SCROLL",
                &params,
            )));
        }
    }
    let money = store.money(owner).map_err(io::Error::other)?;
    Ok((money < price).then(|| sysmsg::format("SMT_NOT_ENOUGH_MONEY", &[])))
}

pub(super) fn show(message: String) -> io::Result<Vec<u8>> {
    S_SYSTEM_MESSAGE { Message: message }.encode()
}

/// The value of an `{ItemName}` parameter that links to an item of the player.
pub(super) fn item_link(item: &Item, enchant: u32) -> String {
    let mut link = format!("@item:{}?dbid:{}", item.template, item.db_id);
    if enchant > 0 {
        link.push_str(&format!("?enchantCount:{enchant}"));
    }
    link
}

/// Level of an item at `enchant`, as the item windows show it.
pub(crate) fn item_level(catalog: &RuntimeCatalog, template: u32, enchant: u32) -> f32 {
    tera_assets::equipment_item_level(template, enchant as i32)
        .unwrap_or_else(|| catalog.items.item_level(template).unwrap_or(0) as f32)
}

/// Highest level of `item` and its next attempt, or the message that refuses it.
fn next_step(
    catalog: &RuntimeCatalog,
    item: &Item,
) -> Result<(u32, &'static EnchantStep), &'static str> {
    let slot = catalog.items.slot(item.template);
    // Weapons and armour for body, hands and feet.
    if !matches!(slot, Some(1 | 3 | 4 | 5)) {
        return Err("SMT_INVALID_ENCHANT_ITEM");
    }
    let (row, limit) = catalog
        .items
        .enchant_row(item.template)
        // Some weapons link a row that allows no level at all.
        .filter(|&(_, limit)| limit > 0)
        .ok_or("SMT_INVALID_MATERIAL_ENCHANT")?;
    if item.enchant >= limit {
        return Err("SMT_CANT_ENCHANT_BECAUSE_ENCAHNT_LIMIT");
    }
    if item.state.traits.unidentified > 0 {
        return Err("SMT_CANT_ENCHANT_UNIDENTIFY_ITEM");
    }
    tera_assets::enchant_step(row, item.enchant)
        .map(|step| (limit, step))
        .ok_or("SMT_INVALID_MATERIAL_ENCHANT")
}

/// Whether `item` can evolve as it is, apart from damage and costs.
pub(super) fn can_evolve(item: &Item) -> bool {
    tera_assets::evolution(item.template, item.enchant)
        .is_some_and(|evolution| item.soulbound || !evolution.bound_only)
}

async fn register(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    contract: ItemContract,
    request: &C_REGISTER_ENCHANT_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (db_id, template) = (request.DbId, request.ItemId);
    let item = with_database(db, move |store| owned(store, owner, db_id, template)).await?;
    let Some(item) = item.filter(|_| contract.item.is_none_or(|(listed, _)| listed != db_id))
    else {
        return system_message("SMT_INVALID_ENCHANT_ITEM", &[]);
    };
    if visit
        .contracts
        .attached(StackRef::new(item.db_id, item.template))
    {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let (limit, step) = match next_step(&catalog, &item) {
        Ok(_) if item.position.container == Container::Equipment => {
            return system_message("SMT_CANT_ENCHANTER_EQUIPPED_ITEM", &[]);
        }
        Ok(found) => found,
        Err(refusal) => return system_message(refusal, &[]),
    };
    let mut frames = Vec::new();
    if let Some(before) = contract.item {
        frames.push(unregistered(contract.id, before)?);
    }
    visit.contracts.enchant = Some(ItemContract {
        item: Some((db_id, item.template)),
        ..contract
    });
    frames.push(registered(&catalog, contract.id, &item, limit, step).encode()?);
    Ok(frames)
}

/// What the enchant window shows about the next attempt.
fn registered(
    catalog: &RuntimeCatalog,
    id: i32,
    item: &Item,
    limit: u32,
    step: &EnchantStep,
) -> S_REGISTER_ENCHANT_ITEM {
    let chances = if step.hide_chance {
        Vec::new()
    } else {
        let bonus = item.failure_bonus as f32 / FULL_FAILURE_BONUS as f32;
        [
            (0, step.chance),
            (2, bonus),
            (6, chance(step, item.failure_bonus)),
        ]
        .map(|(kind, chance)| EvolutionChance {
            Type: kind,
            Chance: chance,
        })
        .into()
    };
    S_REGISTER_ENCHANT_ITEM {
        Materials: step
            .materials
            .iter()
            .zip(0..)
            .map(|(&(id, amount), group)| EnchantMaterial {
                Id: id,
                Amount: amount,
                Order: 0,
                Group: group,
            })
            .collect(),
        Chances: chances,
        ContractId: id,
        DbId: item.db_id as u64,
        ItemId: item.template,
        CanEvolve: can_evolve(item),
        Damaged: item.damaged,
        Enchant: item.enchant,
        EnchantMax: limit,
        ItemLevel: item_level(catalog, item.template, item.enchant),
        ItemLevelMax: item_level(catalog, item.template, limit),
        Price: step.price,
        HideChance: step.hide_chance,
        LevelLossChance: step.level_loss,
        DamageChance: step.damage,
        ..Default::default()
    }
}

/// Chance of success with the bonus earlier failures left on the item.
fn chance(step: &EnchantStep, failure_bonus: u32) -> f32 {
    (step.chance + failure_bonus as f32 / FULL_FAILURE_BONUS as f32).min(1.0)
}

/// Result of an attempt, with the codes of `S_RESULT_ENCHANT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Success = 1,
    Failed = 2,
    LevelLost = 3,
    Damaged = 4,
    LevelLostAndDamaged = 5,
}

impl Outcome {
    /// What becomes of an item in the condition `before`.
    fn applied(self, before: ItemCondition, step: &EnchantStep) -> ItemCondition {
        if self == Self::Success {
            return ItemCondition {
                enchant: before.enchant + 1,
                failure_bonus: 0,
                damaged: false,
            };
        }
        let lost = matches!(self, Self::LevelLost | Self::LevelLostAndDamaged);
        ItemCondition {
            // A failure never takes the first level.
            enchant: if lost && before.enchant > 1 {
                before.enchant - 1
            } else {
                before.enchant
            },
            failure_bonus: (before.failure_bonus + step.failure_bonus).min(FULL_FAILURE_BONUS),
            damaged: matches!(self, Self::Damaged | Self::LevelLostAndDamaged),
        }
    }
}

/// Draws an attempt. The lost level and the damage of a failure are drawn separately.
fn draw(step: &EnchantStep, failure_bonus: u32, rng: &mut impl Roll) -> Outcome {
    if rng.unit() < f64::from(chance(step, failure_bonus)) {
        return Outcome::Success;
    }
    let level_lost = rng.unit() < f64::from(step.level_loss);
    let damaged = rng.unit() < f64::from(step.damage);
    match (level_lost, damaged) {
        (false, false) => Outcome::Failed,
        (true, false) => Outcome::LevelLost,
        (false, true) => Outcome::Damaged,
        (true, true) => Outcome::LevelLostAndDamaged,
    }
}

struct Attempt {
    outcome: Outcome,
    before: Item,
    after: ItemCondition,
    /// The window for the next attempt; none when there is no further one.
    next: Option<S_REGISTER_ENCHANT_ITEM>,
}

/// Checks, draws and stores one attempt, or returns the message that refuses it.
fn attempt(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    contract: i32,
    (db_id, template): (u64, i32),
) -> io::Result<Result<Attempt, String>> {
    let refused = |name| Ok(Err(sysmsg::format(name, &[])));
    let Some(item) = owned(store, owner, db_id, template)? else {
        return refused("SMT_INVALID_ENCHANT_ITEM");
    };
    let step = match next_step(catalog, &item) {
        Ok((_, step)) => step,
        Err(refusal) => return refused(refusal),
    };
    if let Some(refusal) = missing_cost(store, owner, step.price, &step.materials)? {
        return Ok(Err(refusal));
    }
    if item.position.container == Container::Equipment {
        return refused("SMT_CANT_ENCHANTER_EQUIPPED_ITEM");
    }
    if item.damaged {
        return refused("SMT_DAMAGE_CANT_ENCHANT");
    }
    // Every attempt draws from a fresh seed of the operating system, so no earlier result or
    // packet tells anything about it.
    let seed = getrandom::u64().map_err(|error| io::Error::other(error.to_string()))?;
    let outcome = draw(step, item.failure_bonus, &mut SplitMix(seed));
    let after = outcome.applied(item.condition(), step);
    if !store
        .work_on_item(owner, &item, after, step.price, &step.materials)
        .map_err(io::Error::other)?
    {
        return refused("SMT_INVALID_ENCHANT_ITEM");
    }
    let next = owned(store, owner, db_id, template)?.and_then(|item| {
        let (limit, step) = next_step(catalog, &item).ok()?;
        Some(registered(catalog, contract, &item, limit, step))
    });
    Ok(Ok(Attempt {
        outcome,
        before: item,
        after,
        next,
    }))
}

async fn enchant(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    contract: ItemContract,
    request: &C_REQUEST_ENCHANT,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let named = (request.DbId, request.ItemId);
    if contract.item != Some((request.DbId, request.ItemId as u32)) {
        visit.contracts.enchant = None;
        return Ok(vec![cancelled(visit, CONTRACT, contract.id)?]);
    }
    if !may_work(visit) {
        visit.contracts.enchant = None;
        let mut frames = system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[])?;
        frames.push(cancelled(visit, CONTRACT, contract.id)?);
        return Ok(frames);
    }
    // The attempt runs to its end on the store's thread and is stored before anything is sent,
    // so a player who leaves in between neither undoes nor repeats it.
    let rules = catalog.clone();
    let result = with_database(db.clone(), move |store| {
        attempt(store, &rules, owner, contract.id, named)
    })
    .await?;
    let done = match result {
        Ok(done) => done,
        Err(refusal) => {
            visit.contracts.enchant = None;
            let closed = cancelled(visit, CONTRACT, contract.id)?;
            return Ok(vec![show(refusal)?, closed]);
        }
    };
    visit.contracts.enchant = Some(ItemContract {
        item: contract.item.filter(|_| done.next.is_some()),
        ..contract
    });
    let mut frames = inventory::initial(db.clone(), catalog.clone(), visit).await?;
    if done.after.failure_bonus > done.before.failure_bonus {
        frames.extend(system_message("SMT_ENCHANT_BALANCE_MEDIUM", &[])?);
    }
    let (message, level, motion) = if done.outcome == Outcome::Success {
        let level = done.after.enchant;
        visit
            .achievement_events
            .push(crate::achievements::Event::Enchanted(i64::from(level)));
        ("SMT_ENCHANT_SUCCEED", level, SUCCESS_MOTION)
    } else {
        ("SMT_ENCHANT_FAILED", done.before.enchant, FAILURE_MOTION)
    };
    let name = item_link(&done.before, level);
    frames.extend(system_message(message, &[("ItemName", &name)])?);
    frames.push(play(visit, motion)?);
    let result = S_RESULT_ENCHANT {
        ContractId: contract.id,
        Result: done.outcome as i32,
        DbId: request.DbId,
        ItemId: done.before.template,
        Enchant: done.after.enchant,
    };
    frames.push(result.encode()?);
    if done.outcome == Outcome::Success {
        let rank = catalog.items.rank(done.before.template).unwrap_or(0);
        if let Some(everywhere) = tera_assets::enchant_news(rank, done.after.enchant as i32) {
            let user = visit.character().Name.as_str();
            let facts = [("UserName", user), ("ItemName", &*name)];
            for news in system_message("SMT_MAX_ENCHANT_SUCCEED", &facts)? {
                if everywhere {
                    visit.broadcast_all_except(&news);
                } else {
                    visit.broadcast_space_except(&news);
                }
            }
        }
        if let Some(share) = tera_assets::ep_enchant(rank, done.after.enchant) {
            let offer = crate::game::ep::Offer::Level(share);
            frames.extend(super::ep::gain(db.clone(), &catalog, visit, offer).await?);
        }
    }
    // Every attempt counts for `강화시도` condition tasks.
    frames.extend(
        crate::quests::credit_objectives(db, catalog, visit, |_, task| task.enchant_credits())
            .await?,
    );
    if let Some(next) = done.next {
        frames.push(next.encode()?);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws the listed values, and no more than those.
    struct Fixed<'a>(&'a [f64]);

    impl Roll for Fixed<'_> {
        fn unit(&mut self) -> f64 {
            let (&next, rest) = self.0.split_first().expect("no further draw");
            self.0 = rest;
            next
        }
    }

    fn step(chance: f32, level_loss: f32, damage: f32) -> EnchantStep {
        EnchantStep {
            chance,
            failure_bonus: 200,
            level_loss,
            damage,
            hide_chance: false,
            price: 0,
            materials: Vec::new(),
        }
    }

    #[test]
    fn failures_raise_the_chance_up_to_certainty() {
        let oath = step(0.05, 0.0, 0.0);
        assert!((chance(&oath, 200) - 0.07).abs() < 1e-6);
        assert_eq!(chance(&oath, 9_900), 1.0);
        let before = ItemCondition {
            enchant: 2,
            failure_bonus: 9_900,
            damaged: false,
        };
        let failed = Outcome::Failed.applied(before, &oath);
        assert_eq!((failed.enchant, failed.failure_bonus), (2, 10_000));
        let success = Outcome::Success.applied(failed, &oath);
        assert_eq!((success.enchant, success.failure_bonus), (3, 0));
    }

    #[test]
    fn a_failure_draws_the_lost_level_and_the_damage_separately() {
        let risky = step(0.2, 0.12, 0.35);
        for (draws, outcome) in [
            (&[0.1999][..], Outcome::Success),
            (&[0.2001, 0.13, 0.36], Outcome::Failed),
            (&[0.9, 0.11, 0.36], Outcome::LevelLost),
            (&[0.9, 0.13, 0.34], Outcome::Damaged),
            (&[0.9, 0.0, 0.0], Outcome::LevelLostAndDamaged),
        ] {
            assert_eq!(draw(&risky, 0, &mut Fixed(draws)), outcome, "{draws:?}");
        }
        let at = |enchant| ItemCondition {
            enchant,
            ..Default::default()
        };
        let both = Outcome::LevelLostAndDamaged.applied(at(13), &risky);
        assert_eq!((both.enchant, both.damaged), (12, true));
        let first = Outcome::LevelLost.applied(at(1), &risky);
        assert_eq!((first.enchant, first.damaged), (1, false));
        let none = Outcome::LevelLost.applied(at(0), &risky);
        assert_eq!(none.enchant, 0, "no level to lose, and none to gain");
    }

    #[test]
    fn outcomes_come_as_often_as_their_chances_say() {
        const DRAWS: u32 = 200_000;
        let risky = step(0.2, 0.12, 0.35);
        let mut rng = SplitMix(7);
        let mut counts = [0_u32; 6];
        for _ in 0..DRAWS {
            counts[draw(&risky, 0, &mut rng) as usize] += 1;
        }
        for (outcome, share) in [
            (Outcome::Success, 0.2),
            (Outcome::Failed, 0.4576),
            (Outcome::LevelLost, 0.0624),
            (Outcome::Damaged, 0.2464),
            (Outcome::LevelLostAndDamaged, 0.0336),
        ] {
            let seen = f64::from(counts[outcome as usize]) / f64::from(DRAWS);
            assert!((seen - share).abs() < 0.005, "{outcome:?}: {seen}");
        }
    }
}
