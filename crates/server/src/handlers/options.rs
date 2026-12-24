// SPDX-License-Identifier: AGPL-3.0-only
//! Options of gear and the window that changes them. The player picks each line from its pool
//! (contract 52): free while the item is unidentified, which nobody can wear, and for one
//! material per changed line afterwards. Tokens draw new options instead (`tokens`,
//! contract 108).
//!
//! The client sends the wanted passivities, so everything is checked against the pools here.

mod tokens;

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, Item, NewOptions, OptionChange, OptionOutcome};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use super::enchanting::{cancelled, item_link, may_open, may_work};
use crate::{
    damage::{Roll, SplitMix},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(super) const CHOICE: i32 = 52;
static NEXT_ID: AtomicI32 = AtomicI32::new(100_000);
/// Nothing is changed during a fight.
const FIGHTING: &str = "SMT_OPTIONRESET_CANT_BECAUSE_COMBAT";

/// The item an open window changes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OptionContract {
    /// Type and ID of the contract.
    pub kind: i32,
    pub id: i32,
    item: i64,
    template: u32,
    /// The item was unidentified, so the player expects a free choice.
    unidentified: bool,
    /// The token of a window that draws, 0 of one that lets choose.
    token: u32,
}

impl OptionContract {
    /// Whether the window works on this stack.
    pub(crate) fn holds(&self, stack: StackRef) -> bool {
        stack.overlaps(StackRef::new(self.item, self.template))
    }
}

/// Draws both option sets of a new item. Every item draws from a fresh seed of the operating
/// system, so no earlier one tells anything about the next.
pub(crate) fn draw(catalog: &RuntimeCatalog, template: u32) -> io::Result<Option<[Vec<i32>; 2]>> {
    let seed = getrandom::u64().map_err(|error| io::Error::other(error.to_string()))?;
    let mut rng = SplitMix(seed);
    Ok(catalog.roll_options(template, |choices| {
        let last = i32::try_from(choices).unwrap_or(i32::MAX) - 1;
        rng.between(0, last) as usize
    }))
}

/// What a new item of this kind starts with.
pub(crate) fn new(
    catalog: &RuntimeCatalog,
    template: u32,
    dropped: bool,
) -> io::Result<Option<NewOptions>> {
    if let Some(grade) = catalog.unidentified_grade(template, dropped) {
        return Ok(Some(NewOptions::Unidentified(grade)));
    }
    Ok(draw(catalog, template)?.map(NewOptions::Drawn))
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if request.Type == tokens::CONTRACT {
                return tokens::open(db, catalog, visit, request.Data)
                    .await
                    .map(Some);
            }
            if request.Type != CHOICE {
                return Ok(None);
            }
            let Ok(item) = request.Data.try_into().map(u64::from_le_bytes) else {
                return Ok(Some(Vec::new()));
            };
            open_choice(db, catalog, visit, item).await.map(Some)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if ![CHOICE, tokens::CONTRACT].contains(&request.Type) {
                return Ok(None);
            }
            close(visit, request.Type, request.Id).map(Some)
        }
        opcode::C_RANDOM_OPTION_CHANGE_CANCEL => {
            let request = C_RANDOM_OPTION_CHANGE_CANCEL::decode(packet)?;
            close(visit, tokens::CONTRACT, request.ContractId).map(Some)
        }
        opcode::C_RANDOM_OPTION_CHANGE_USE_TOKEN => {
            let request = C_RANDOM_OPTION_CHANGE_USE_TOKEN::decode(packet)?;
            tokens::r#use(db, catalog, visit, request).await.map(Some)
        }
        opcode::C_RANDOM_OPTION_CHANGE_RESET => {
            let request = C_RANDOM_OPTION_CHANGE_RESET::decode(packet)?;
            tokens::take_back(db, catalog, visit, request.ContractId)
                .await
                .map(Some)
        }
        opcode::C_CHANGE_ITEM_PASSIVE_LIST => {
            let request = C_CHANGE_ITEM_PASSIVE_LIST::decode(packet)?;
            // The request names no contract. It ends the open one, whatever comes of it.
            let choosing = |contract: &mut OptionContract| contract.kind == CHOICE;
            let Some(contract) = visit.contracts.options.take_if(choosing) else {
                return Ok(Some(Vec::new()));
            };
            let mut frames = choose(db, catalog, visit, contract, request).await?;
            frames.push(cancelled(visit, CHOICE, contract.id)?);
            Ok(Some(frames))
        }
        _ => Ok(None),
    }
}

/// Closes the window of `kind` with this ID, if it is open.
fn close(visit: &mut Visit, kind: i32, id: i32) -> io::Result<Vec<Vec<u8>>> {
    let named = |contract: &mut OptionContract| (contract.kind, contract.id) == (kind, id);
    if visit.contracts.options.take_if(named).is_none() {
        return Ok(Vec::new());
    }
    Ok(vec![cancelled(visit, kind, id)?])
}

/// The single item `id` in the bag, not in its extra pocket, unless something else uses it.
async fn usable(
    db: Database,
    visit: &mut Visit,
    id: u64,
) -> io::Result<Result<Item, &'static str>> {
    if visit.combat.in_combat() {
        return Ok(Err(FIGHTING));
    }
    if !may_open(visit) {
        return Ok(Err("SMT_CANNOT_CONTINUE_CONTRACT"));
    }
    let owner = visit.character().Id;
    let found = with_database(db, move |store| {
        store.item(owner, id as i64).map_err(io::Error::other)
    })
    .await?;
    let Some(item) =
        found.filter(|item| item.amount == 1 && item.position.container == Container::Inventory)
    else {
        return Ok(Err("SMT_CANNOT_CONTINUE_CONTRACT"));
    };
    // An older window does not stand in the way of a new one, and stays if that is refused.
    let stack = StackRef::new(item.db_id, item.template);
    let older = visit.contracts.options.take();
    let used = visit.contracts.holds(stack);
    visit.contracts.options = older;
    if used || visit.online().lock().offers(owner, stack) {
        return Ok(Err("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT"));
    }
    Ok(Ok(item))
}

/// Opens a window of `kind` for `item`, in place of an older one; `data` is what the client
/// asked with.
fn open(
    visit: &mut Visit,
    (kind, token): (i32, u32),
    item: &Item,
    data: Vec<u8>,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if let Some(older) = visit.contracts.options.take() {
        frames.push(cancelled(visit, older.kind, older.id)?);
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.options = Some(OptionContract {
        kind,
        id,
        item: item.db_id,
        template: item.template,
        unidentified: item.state.traits.unidentified > 0,
        token,
    });
    let contract = S_REQUEST_CONTRACT {
        SenderName: visit.character().Name.clone(),
        SenderId: visit.game_id(),
        Type: kind,
        Id: id,
        Data: data,
        ..Default::default()
    };
    frames.push(contract.encode()?);
    Ok(frames)
}

async fn open_choice(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    id: u64,
) -> io::Result<Vec<Vec<u8>>> {
    let item = match usable(db, visit, id).await? {
        Ok(item) => item,
        Err(refusal) => return system_message(refusal, &[]),
    };
    if catalog.option_choices(item.template).is_empty() {
        let name = item_link(&item, 0);
        return system_message("SMT_OPTIONRESET_CANT", &[("ItemName", &name)]);
    }
    open(visit, (CHOICE, 0), &item, id.to_le_bytes().to_vec())
}

async fn choose(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    contract: OptionContract,
    request: C_CHANGE_ITEM_PASSIVE_LIST,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.in_combat() {
        return system_message(FIGHTING, &[]);
    }
    if !may_work(visit) {
        return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
    }
    let wanted: Vec<_> = request
        .Lines
        .iter()
        .map(|line| (line.Index, line.Passivity))
        .collect();
    let (owner, set) = (visit.character().Id, request.Set);
    let rules = catalog.clone();
    let outcome = with_database(db.clone(), move |store| {
        let item = store.item(owner, contract.item).map_err(io::Error::other)?;
        // Identified meanwhile, the choice would not be free any more.
        let same = |item: &Item| {
            item.template == contract.template
                && (item.state.traits.unidentified > 0) == contract.unidentified
        };
        let Some(item) = item.filter(same) else {
            return Ok(OptionOutcome::BadItem);
        };
        let drawn = draw(&rules, item.template)?.unwrap_or_default();
        let Some((options, changed)) = chosen(&rules, &item, set, wanted, drawn) else {
            return Ok(OptionOutcome::BadItem);
        };
        let costs = &rules.option_changes;
        let change = OptionChange {
            item: &item,
            template: item.template,
            options,
            costs: &[(&costs.materials, changed * costs.materials_per_line)],
            returnable: false,
        };
        store
            .change_options(owner, &change)
            .map_err(io::Error::other)
    })
    .await?;
    let refusal = match outcome {
        OptionOutcome::Changed => None,
        OptionOutcome::BadItem => Some("SMT_OPTIONRESET_FAIL"),
        OptionOutcome::MissingCost => Some("SMT_OPTIONRESET_FAIL_BECAUSE_MATERIAL"),
    };
    if let Some(refusal) = refusal {
        return system_message(refusal, &[]);
    }
    // The window reads the item from the bag, so the new list comes first.
    let mut frames = inventory::initial(db, catalog, visit).await?;
    let result = S_CHANGE_ITEM_PASSIVE_LIST {
        Lines: request.Lines,
        Success: true,
    };
    frames.push(result.encode()?);
    Ok(frames)
}

/// Both option sets of `item` after the player picked the `wanted` passivities (number of the
/// line and passivity) for the set `set`, and how many lines have to be paid. `None` for
/// anything the window would not send: every line that has a choice must be named once, with a
/// passivity of its own pool, and no passivity twice among the options or among the enchant
/// effects.
///
/// `drawn` is a fresh draw. An unidentified item takes the lines without a choice from it, and
/// its second set.
fn chosen(
    catalog: &RuntimeCatalog,
    item: &Item,
    set: i32,
    mut wanted: Vec<(i32, i32)>,
    drawn: [Vec<i32>; 2],
) -> Option<([Vec<i32>; 2], u32)> {
    let set = usize::try_from(set)
        .ok()
        .filter(|&set| set <= 1 && set <= item.state.traits.extra_sets as usize)?;
    let choices = catalog.option_choices(item.template);
    wanted.sort_unstable();
    if choices.is_empty() || !wanted.iter().map(|line| line.0).eq(0..choices.len() as i32) {
        return None;
    }
    let unidentified = item.state.traits.unidentified > 0;
    let stored = &item.state.options;
    let current: Vec<_> = catalog
        .option_lines(item.template, &stored[set])
        .map(|(_, id)| id)
        .collect();
    // The lines as the client lists them. For the line `n` it offers a choice for, it names the
    // `n`th of these as the current one, also where a line without a choice stands between. The
    // line then stays as it is. The wrong name may be a possible choice of the line too, but
    // nothing in the request tells a player who picked it from one who left the line alone, and
    // the client asks no price for it either.
    let listed: Vec<_> = current.iter().copied().filter(|&id| id > 0).collect();
    let mut sets = if stored.iter().all(Vec::is_empty) {
        drawn
    } else {
        stored.clone()
    };
    sets[set].resize(current.len().max(sets[set].len()), 0);
    let mut changed = 0;
    let options = catalog.option_count(item.template);
    let (first, second) = choices.split_at(choices.partition_point(|line| line.0 < options));
    let mut wanted = wanted.iter().map(|line| line.1).enumerate();
    for block in [first, second] {
        let mut picked = Vec::new();
        for (&(place, pool), (number, id)) in block.iter().zip(&mut wanted) {
            let id = if !unidentified && current[place] > 0 && listed.get(number) == Some(&id) {
                current[place]
            } else if pool.contains(&id) {
                id
            } else {
                return None;
            };
            if picked.contains(&id) {
                return None;
            }
            picked.push(id);
            sets[set][place] = id;
        }
        // Lines that only change places cost nothing.
        let before: Vec<_> = block.iter().map(|&(place, _)| current[place]).collect();
        changed += picked.iter().filter(|id| !before.contains(id)).count() as u32;
    }
    if unidentified {
        return Some((sets, 0));
    }
    (changed > 0).then_some((sets, changed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_database::{ItemSlot, ItemState};

    /// Sword 10 has options from the pools A, a fixed one and A again, then a fixed effect at +3
    /// and one from B at +6. The places with a choice are 0, 2 and 4.
    fn catalog() -> RuntimeCatalog {
        let temp = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},
                    "option_pools":{"10":[1,2,1],"11":[2]},"enchant_profiles":{"10":1}}"#,
            ),
            (
                "enchant_profiles.json",
                r#"[{"Id":1,"Effects":[{"Step":3,"PassivityId":90},{"Step":6,"Pool":3}]}]"#,
            ),
            (
                "passivity_pools.json",
                r#"[{"Id":1,"Passivities":[11,11,12,13]},{"Id":2,"Passivities":[20]},
                    {"Id":3,"Passivities":[31,32]}]"#,
            ),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        RuntimeCatalog::from_cache(temp.path()).unwrap()
    }

    /// An item in the bag with these options, read back from a store.
    pub(super) fn item(template: u32, options: [&[i32]; 2], unidentified: u32) -> Item {
        let mut db = tera_database::Store::open(std::path::Path::new(":memory:")).unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("Alice", &user).unwrap());
        db.grant_loot(1, template, 1, 0).unwrap().unwrap();
        let id = db.items(1, Container::Inventory).unwrap()[0].db_id;
        let mut state = ItemState {
            options: options.map(<[i32]>::to_vec),
            ..Default::default()
        };
        state.traits.unidentified = unidentified;
        assert!(db.set_item_state(1, id, &state).unwrap());
        let item = db.item(1, id).unwrap().unwrap();
        let slot = ItemSlot {
            container: Container::Inventory,
            slot: 0,
        };
        assert_eq!(item.position, slot);
        item
    }

    const STORED: [&[i32]; 2] = [&[11, 20, 12, 90, 31], &[13, 20, 11, 90, 32]];

    fn pick(item: &Item, set: i32, wanted: &[i32]) -> Option<([Vec<i32>; 2], u32)> {
        let drawn = [vec![12, 20, 11, 90, 32], vec![11, 20, 13, 90, 31]];
        let wanted = (0..).zip(wanted.iter().copied()).collect();
        chosen(&catalog(), item, set, wanted, drawn)
    }

    #[test]
    fn a_choice_costs_its_changed_lines() {
        let sword = item(10, STORED, 0);
        let second = STORED[1].to_vec();
        for (wanted, lines, changed) in [
            ([13, 12, 31], vec![13, 20, 12, 90, 31], 1),
            ([13, 12, 32], vec![13, 20, 12, 90, 32], 2),
            // The first line changes to what the second was: two lines, one new passivity.
            ([12, 13, 31], vec![12, 20, 13, 90, 31], 1),
        ] {
            let expected = Some(([lines, second.clone()], changed));
            assert_eq!(pick(&sword, 0, &wanted), expected, "{wanted:?}");
        }
        // Nothing changes, or only the order of the lines.
        assert_eq!(pick(&sword, 0, &[11, 12, 31]), None);
        assert_eq!(pick(&sword, 0, &[12, 11, 31]), None);
    }

    #[test]
    fn a_first_choice_is_free_and_draws_the_rest() {
        let sword = item(10, [&[], &[]], 1);
        let expected = [vec![13, 20, 11, 90, 31], vec![11, 20, 13, 90, 31]];
        assert_eq!(pick(&sword, 0, &[13, 11, 31]), Some((expected, 0)));
        // Every line needs a passivity.
        assert_eq!(pick(&sword, 0, &[13, 0, 31]), None);
    }

    #[test]
    fn a_line_after_one_without_a_choice_can_stay() {
        // The client lists 11, 20, 12, 90, 31 and names the second and third of them, 20 and
        // 12, as the current ones of the second and third line with a choice.
        let sword = item(10, STORED, 0);
        let kept = ([vec![13, 20, 12, 90, 31], STORED[1].to_vec()], 1);
        assert_eq!(pick(&sword, 0, &[13, 20, 12]), Some(kept));
        // That passes for no other line, and not for an item without lines yet.
        assert_eq!(pick(&sword, 0, &[20, 12, 31]), None);
        let blank = item(10, [&[], &[]], 1);
        assert_eq!(pick(&blank, 0, &[13, 20, 12]), None);
    }

    #[test]
    fn forged_choices_are_refused() {
        let sword = item(10, STORED, 0);
        for wanted in [
            // Of another line's pool, of no pool, and twice the same.
            &[31, 12, 31][..],
            &[13, 12, 11],
            &[13, 12, 99],
            &[13, 12, -1],
            &[13, 13, 31],
            // Too few and too many.
            &[13, 12],
            &[13, 12, 31, 32],
            &[],
        ] {
            assert_eq!(pick(&sword, 0, wanted), None, "{wanted:?}");
        }
        // A set that is not open, and indexes that repeat or do not exist.
        for set in [1, 2, -1, i32::MAX, i32::MIN] {
            assert_eq!(pick(&sword, set, &[13, 12, 31]), None, "{set}");
        }
        for indexes in [[0, 0, 1], [0, 1, 3], [-1, 0, 1], [1, 2, 3]] {
            let wanted = indexes.into_iter().zip([13, 12, 31]).collect();
            let picked = chosen(&catalog(), &sword, 0, wanted, Default::default());
            assert_eq!(picked, None, "{indexes:?}");
        }
        // Lines come in any order.
        let wanted = vec![(2, 31), (0, 13), (1, 12)];
        assert!(chosen(&catalog(), &sword, 0, wanted, Default::default()).is_some());
        // Nothing to choose at all.
        let ring = item(11, [&[20], &[20]], 0);
        assert_eq!(pick(&ring, 0, &[]), None);
        assert_eq!(pick(&ring, 0, &[20]), None);
    }

    #[test]
    fn gear_from_before_its_options_pays_every_line() {
        let old = item(10, [&[], &[]], 0);
        let expected = [vec![13, 20, 12, 90, 31], vec![11, 20, 13, 90, 31]];
        assert_eq!(pick(&old, 0, &[13, 12, 31]), Some((expected, 3)));
    }
}
