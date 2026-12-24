// SPDX-License-Identifier: AGPL-3.0-only
//! What a companion uses by itself: potions for its owner, and food or presents for itself. It
//! uses them as its owner would, one at a time, and nothing that lies in a trade, a letter or
//! another open window.

use tera_database::{CompanionCare, Container};
use tera_datacenter::CareSlot;

use crate::world::ItemCooldown;

use super::*;

/// `Ability@type` of what this module does.
const HP_POTION: i32 = 6;
const MP_POTION: i32 = 7;
/// Potions for both, chosen in a window.
const POTIONS: i32 = 8;
/// Food or presents, chosen in a window.
const MEALS: i32 = 10;

/// The kinds in `character_companion_care`.
const FOOD_CARE: u8 = 0;
const POTION_CARE: u8 = 1;
/// The client opens a window that nobody has filled in with these percentages.
const UNSET: CompanionCare = [(0, 50), (0, 50)];

/// How long it waits after it has used something, or found nothing to use (emulator choices).
const AFTER_USE: Duration = Duration::from_secs(2);
const AFTER_NOTHING: Duration = Duration::from_secs(5);

/// What a player has chosen for each kind, as far as it was read.
pub(super) type Chosen = [Option<CompanionCare>; 2];

pub(super) fn is_help(work: i32) -> bool {
    [HP_POTION, MP_POTION, POTIONS, MEALS].contains(&work)
}

/// What the companion that is out does of this now.
fn active<'a>(catalog: &'a RuntimeCatalog, visit: &Visit) -> Vec<&'a CompanionAbility> {
    let own = visit.companion().map(|actor| actor.Abilities);
    let on = own.into_iter().flatten().filter(|ability| ability.Active);
    on.filter_map(|ability| catalog.companions.ability(ability.Id))
        .filter(|ability| is_help(ability.work))
        .collect()
}

pub(super) fn helps(catalog: &RuntimeCatalog, visit: &Visit) -> bool {
    !active(catalog, visit).is_empty()
}

/// What the player has chosen. It is read once for each time a companion comes: many of them look
/// at it twice a second.
async fn care(db: Database, visit: &mut Visit, kind: u8) -> io::Result<CompanionCare> {
    if let Some(known) = visit.outing.care[usize::from(kind)] {
        return Ok(known);
    }
    let owner = visit.character().Id;
    let care = with_database(db, move |store| {
        store.companion_care(owner, kind).map_err(io::Error::other)
    });
    let care = care.await?.unwrap_or(UNSET);
    visit.outing.care[usize::from(kind)] = Some(care);
    Ok(care)
}

/// The windows in which a player chooses what companions use.
pub(super) async fn settings(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let frame = match code {
        opcode::C_REQUEST_SERVANT_AUTO_FEED_INFO => {
            let [first, second] = care(db, visit, FOOD_CARE).await?;
            S_REQUEST_SERVANT_AUTO_FEED_INFO {
                FirstItem: first.0 as i32,
                FirstPercent: first.1,
                SecondItem: second.0 as i32,
                SecondPercent: second.1,
            }
            .encode()?
        }
        opcode::C_REQUEST_SERVANT_AUTO_POTION_INFO => {
            let [first, second] = care(db, visit, POTION_CARE).await?;
            S_REQUEST_SERVANT_AUTO_POTION_INFO {
                FirstItem: first.0 as i32,
                FirstPercent: first.1,
                SecondItem: second.0 as i32,
                SecondPercent: second.1,
            }
            .encode()?
        }
        opcode::C_CONFIRM_SERVANT_AUTO_FEED_INFO => {
            let wish = C_CONFIRM_SERVANT_AUTO_FEED_INFO::decode(packet)?;
            let places = [
                (wish.FirstItem, wish.FirstPercent),
                (wish.SecondItem, wish.SecondPercent),
            ];
            keep(db, visit, FOOD_CARE, places, &catalog.companions.auto_meals).await?;
            S_CONFIRM_SERVANT_AUTO_FEED_INFO::default().encode()?
        }
        _ => {
            let wish = C_CONFIRM_SERVANT_AUTO_POTION_INFO::decode(packet)?;
            let places = [
                (wish.FirstItem, wish.FirstPercent),
                (wish.SecondItem, wish.SecondPercent),
            ];
            keep(
                db,
                visit,
                POTION_CARE,
                places,
                &catalog.companions.auto_potions,
            )
            .await?;
            S_CONFIRM_SERVANT_AUTO_POTION_INFO::default().encode()?
        }
    };
    Ok(vec![frame])
}

/// Remembers what a player chose. A place whose item does not belong there stays empty.
async fn keep(
    db: Database,
    visit: &mut Visit,
    kind: u8,
    places: [(i32, i32); 2],
    slots: &[CareSlot],
) -> io::Result<()> {
    let mut chosen = UNSET;
    for ((place, (item, percent)), slot) in chosen.iter_mut().zip(places).zip(slots) {
        let item = u32::try_from(item).ok();
        let item = item.filter(|item| slot.items.contains(item)).unwrap_or(0);
        *place = (item, percent.max(slot.least).min(slot.most));
    }
    if let Some(at) = visit.outing.cares_at.as_mut() {
        *at = (*at).min(Instant::now() + LOOK);
    }
    let owner = visit.character().Id;
    with_database(db, move |store| {
        store
            .set_companion_care(owner, kind, chosen)
            .map_err(io::Error::other)
    })
    .await?;
    visit.outing.care[usize::from(kind)] = Some(chosen);
    Ok(())
}

/// The first of `items` that the owner could use now, and that does not work already.
async fn usable(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    items: &[u32],
) -> io::Result<Option<u32>> {
    let owner = visit.character().Id;
    let bag = with_database(db, move |store| {
        store
            .items(owner, Container::Inventory)
            .map_err(io::Error::other)
    })
    .await?;
    let free = |item: u32| {
        let stack = StackRef::new(0, item);
        let group = catalog.items.cooldown_group(item);
        let cooldown = group.map_or(ItemCooldown::Item(item), ItemCooldown::Group);
        let works = catalog.items.use_effect(item).is_some_and(|effect| {
            let mut running = effect.abnormalities.iter();
            running.any(|&id| visit.has_abnormality(id))
        });
        !works
            && visit.item_ready(cooldown)
            && crate::item_sections::allows(visit, item)
            && !visit.contracts.holds(stack)
            && !visit.online().lock().offers(owner, stack)
    };
    let held = |item: u32| bag.iter().any(|stack| stack.template == item);
    Ok(items.iter().copied().find(|&item| held(item) && free(item)))
}

/// Uses a potion or a meal if one is due.
pub(super) async fn help(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let abilities = active(&catalog, visit);
    let Some(actor) = visit.companion().filter(|_| !abilities.is_empty()) else {
        visit.outing.cares_at = None;
        return Ok(Vec::new());
    };
    visit.outing.cares_at = Some(Instant::now() + LOOK);
    let vitals = visit.vitals();
    if vitals.hp <= 0 || !visit.entered() {
        return Ok(Vec::new());
    }
    let below = |now: f64, most: f64, part: f64| now < most * part;
    let (hp, mp) = (
        (vitals.hp as f64, vitals.max_hp as f64),
        (f64::from(vitals.mp), f64::from(vitals.max_mp)),
    );
    let mut wanted = false;
    for ability in abilities {
        // It works for its owner only while it has the strength, but eats always.
        if ability.work == MEALS {
            let chosen = care(db.clone(), visit, FOOD_CARE).await?;
            let (food, percent) = chosen[usize::from(actor.Type == 1)];
            let (energy, most) = (f64::from(actor.Energy), f64::from(actor.MaxEnergy));
            if food == 0 || !below(energy, most, f64::from(percent) / 100.0) {
                continue;
            }
            wanted = true;
            if usable(db.clone(), &catalog, visit, &[food])
                .await?
                .is_none()
            {
                continue;
            }
            visit.outing.cares_at = Some(Instant::now() + AFTER_USE);
            let meal = C_USE_SERVANT_FEED_ITEM {
                CompanionId: actor.CompanionId,
                Item: i64::from(food),
                Amount: 1,
            };
            return feed(db, catalog, visit, meal).await;
        }
        if is_tired(&actor) {
            continue;
        }
        let due: Vec<u32> = match ability.work {
            HP_POTION if below(hp.0, hp.1, ability.below) => ability.potions.clone(),
            MP_POTION if below(mp.0, mp.1, ability.below) => ability.potions.clone(),
            POTIONS => {
                let chosen = care(db.clone(), visit, POTION_CARE).await?;
                let places = chosen.into_iter().zip([hp, mp]);
                places
                    .filter(|&((item, percent), (now, most))| {
                        item != 0 && below(now, most, f64::from(percent) / 100.0)
                    })
                    .map(|((item, _), _)| item)
                    .collect()
            }
            _ => Vec::new(),
        };
        wanted |= !due.is_empty();
        if due.is_empty() {
            continue;
        }
        if let Some(potion) = usable(db.clone(), &catalog, visit, &due).await? {
            visit.outing.cares_at = Some(Instant::now() + AFTER_USE);
            return crate::handlers::consumables::use_one(db, catalog, visit, potion).await;
        }
    }
    if wanted {
        visit.outing.cares_at = Some(Instant::now() + AFTER_NOTHING);
    }
    Ok(Vec::new())
}
