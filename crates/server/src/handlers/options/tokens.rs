// SPDX-License-Identifier: AGPL-3.0-only
//! Tokens that draw the options of an item anew (contract 108). Depending on its kind a token
//! also draws how many options the item has, spares the locked ones, or adds to those it has.
//! Enchant effects never change. The window stays open for the next use.
//!
//! The last draw can be taken back once, until the item is stored, traded or sent: the client
//! says so and names no price. What was used for the draw stays spent.

use tera_database::Drawn;
use tera_datacenter::{OptionToken, TokenGroup, TokenKind};
use tera_protocol::wire::{Cursor, Record};

use super::*;

pub(super) const CONTRACT: i32 = 108;
/// Size of an [`OptionTokenContract`].
const DATA: usize = 12;
/// Options a token can change.
const MOST: usize = 5;

/// The message that keeps `token` from changing `item`, if any.
fn refusal(catalog: &RuntimeCatalog, item: &Item, token: &OptionToken) -> Option<&'static str> {
    let state = &item.state;
    let options = catalog.option_count(item.template);
    let draws = options > 0 || matches!(token.kind, TokenKind::All | TokenKind::Lines);
    // Unknown: one token that is said to lead to one more option draws none to three of them
    // instead, for three copies. Whether it keeps those the item has is not known.
    let known = |group: &TokenGroup| token.kind != TokenKind::Lines || group.results.len() == 1;
    if !token.group(item.template).is_some_and(known)
        || !draws
        || options > MOST
        || state.traits.unidentified > 0
        || state.traits.extra_sets > 0
        || item.damaged
        || !state.crystals.is_empty()
    {
        Some("SMT_ITEM_RESET_CANT")
    } else if token.bound_only && !item.soulbound {
        Some("SMT_ITEM_RESET_BIND")
    } else {
        None
    }
}

pub(super) async fn open(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    data: Vec<u8>,
) -> io::Result<Vec<Vec<u8>>> {
    if data.len() != DATA {
        return Ok(Vec::new());
    }
    let asked = OptionTokenContract::read(&data, &mut Cursor::at(&data, 0))?;
    let item = match usable(db.clone(), visit, asked.DbId).await? {
        Ok(item) => item,
        Err(refusal) => return system_message(refusal, &[]),
    };
    let Some(token) = catalog.option_changes.token(asked.Token as u32) else {
        return system_message("SMT_ITEM_RESET_CANT", &[]);
    };
    if let Some(refusal) = refusal(&catalog, &item, token) {
        return system_message(refusal, &[]);
    }
    let (owner, kind) = (visit.character().Id, token.item);
    let id = item.db_id;
    let (held, before) = with_database(db, move |store| {
        let held = store.amount_in_bag(owner, kind);
        let before = store.draw_to_take_back(owner, id);
        Ok((
            held.map_err(io::Error::other)?,
            before.map_err(io::Error::other)?,
        ))
    })
    .await?;
    if held < u64::from(token.amount) {
        return system_message("SMT_NOT_ENOUGH_MATERIAL", &[]);
    }
    let mut frames = super::open(visit, (CONTRACT, token.item), &item, data)?;
    if let Some(before) = before {
        frames.push(offer(&catalog, id, before)?);
    }
    Ok(frames)
}

fn lines(catalog: &RuntimeCatalog, template: u32, options: &[i32]) -> Vec<ItemPassivityEntry> {
    let own = options.iter().take(catalog.option_count(template));
    own.map(|&id| ItemPassivityEntry { Id: id as u32 })
        .collect()
}

/// Shows what taking the last draw back would bring.
fn offer(catalog: &RuntimeCatalog, id: i64, (template, options): Drawn) -> io::Result<Vec<u8>> {
    S_RANDOM_OPTION_CHANGE_VIEW_REVERT_INFO {
        Options: lines(catalog, template, &options[0]),
        DbId: id as u64,
        Possible: true,
    }
    .encode()
}

/// Takes the last draw of the item in the window back. The window stays open.
pub(super) async fn take_back(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    id: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let named = |open: &OptionContract| (open.kind, open.id) == (CONTRACT, id);
    let Some(contract) = visit.contracts.options.filter(named) else {
        return Ok(Vec::new());
    };
    let answer = |success| S_RANDOM_OPTION_CHANGE_RESET { Success: success }.encode();
    if visit.combat.in_combat() || !may_work(visit) {
        let mut frames = system_message(FIGHTING, &[])?;
        frames.push(answer(false)?);
        return Ok(frames);
    }
    let owner = visit.character().Id;
    let taken = with_database(db.clone(), move |store| {
        let taken = store.take_back_draw(owner, contract.item);
        taken.map_err(io::Error::other)
    });
    let Some((template, _)) = taken.await? else {
        let mut frames = system_message("SMT_ITEM_RESET_CANT", &[])?;
        frames.push(answer(false)?);
        return Ok(frames);
    };
    visit.contracts.options = Some(OptionContract {
        template,
        ..contract
    });
    // The window reads the item from the bag, so the new list comes first.
    let mut frames = inventory::initial(db, catalog, visit).await?;
    frames.push(answer(true)?);
    Ok(frames)
}

/// What a use makes of an item.
#[derive(Debug, PartialEq)]
struct Redrawn {
    template: u32,
    options: [Vec<i32>; 2],
}

/// Uses `token` on `item`, which it may change. `None` when the `locks` are none this token can
/// have: only one kind takes them, each names another option, and one option must be free.
fn redrawn(
    catalog: &RuntimeCatalog,
    item: &Item,
    token: &OptionToken,
    locks: &[i32],
    rng: &mut impl Roll,
) -> Option<Redrawn> {
    let options = catalog.option_count(item.template);
    let places: Option<Vec<_>> = locks
        .iter()
        .map(|&lock| usize::try_from(lock).ok().filter(|&place| place < options))
        .collect();
    let mut places = places?;
    places.sort_unstable();
    places.dedup();
    if places.len() != locks.len()
        || (!locks.is_empty() && (token.kind != TokenKind::Unlocked || locks.len() >= options))
    {
        return None;
    }
    if token.kind == TokenKind::Lines {
        places = (0..options).collect();
    }
    let [first, second] = &item.state.options;
    let kept: Vec<_> = places
        .into_iter()
        .filter_map(|place| Some((place, *first.get(place)?)))
        .collect();
    let template = token
        .group(item.template)?
        .result(item.template, rng.unit());
    let mut draw = |choices: usize| {
        let last = i32::try_from(choices).unwrap_or(i32::MAX) - 1;
        rng.between(0, last) as usize
    };
    let mut lines = catalog.draw_options(template, &kept, &mut draw);
    // Another item draws all else that is random about it as a new one does; the same item keeps
    // it.
    let (rest, other) = if template == item.template {
        (first.clone(), second.clone())
    } else {
        let [rest, other] = catalog
            .roll_options(template, &mut draw)
            .unwrap_or_default();
        (rest, other)
    };
    lines.extend(rest.into_iter().skip(lines.len()));
    Some(Redrawn {
        template,
        options: [lines, other],
    })
}

/// Draws once, if the request belongs to the open window. A refused use closes the window: the
/// client waits for an answer before it lets the player press the button again.
pub(super) async fn r#use(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_RANDOM_OPTION_CHANGE_USE_TOKEN,
) -> io::Result<Vec<Vec<u8>>> {
    let named = (
        CONTRACT,
        request.ContractId,
        request.DbId as i64,
        request.Token as u32,
    );
    let Some(contract) = visit
        .contracts
        .options
        .filter(|open| (open.kind, open.id, open.item, open.token) == named)
    else {
        return Ok(Vec::new());
    };
    let refused = |visit: &mut Visit, refusal| {
        let mut frames = system_message(refusal, &[])?;
        frames.extend(close(visit, CONTRACT, contract.id)?);
        Ok(frames)
    };
    if visit.combat.in_combat() {
        return refused(visit, FIGHTING);
    }
    if !may_work(visit) {
        return refused(visit, "SMT_CANNOT_CONTINUE_CONTRACT");
    }
    let locks: Vec<_> = request.Locks.iter().map(|lock| lock.Index).collect();
    let (owner, rules) = (visit.character().Id, catalog.clone());
    let result = with_database(db.clone(), move |store| {
        let item = store.item(owner, contract.item).map_err(io::Error::other)?;
        let item = item.filter(|item| {
            item.template == contract.template
                && item.position.container == Container::Inventory
                && item.amount == 1
        });
        let (Some(item), Some(token)) = (item, rules.option_changes.token(contract.token)) else {
            return Ok(Err("SMT_ITEM_RESET_CANT"));
        };
        if let Some(refusal) = refusal(&rules, &item, token) {
            return Ok(Err(refusal));
        }
        let seed = getrandom::u64().map_err(|error| io::Error::other(error.to_string()))?;
        let Some(redrawn) = redrawn(&rules, &item, token, &locks, &mut SplitMix(seed)) else {
            return Ok(Err("SMT_ITEM_RESET_CANT"));
        };
        let used = [token.item];
        let mut costs = vec![(&used[..], token.amount)];
        let lock = token.lock.filter(|_| !locks.is_empty());
        let lock = lock.map(|(item, amount)| ([item], amount * locks.len() as u32));
        if let Some((item, amount)) = &lock {
            costs.push((item, *amount));
        }
        let change = OptionChange {
            item: &item,
            template: redrawn.template,
            options: redrawn.options.clone(),
            costs: &costs,
            returnable: true,
        };
        let before = (item.template, item.state.options.clone());
        let outcome = store
            .change_options(owner, &change)
            .map_err(io::Error::other)?;
        Ok(match outcome {
            OptionOutcome::Changed => Ok((redrawn, before)),
            OptionOutcome::BadItem => Err("SMT_ITEM_RESET_CANT"),
            OptionOutcome::MissingCost => Err("SMT_NOT_ENOUGH_MATERIAL"),
        })
    })
    .await?;
    let (redrawn, before) = match result {
        Ok(done) => done,
        Err(refusal) => return refused(visit, refusal),
    };
    visit.contracts.options = Some(OptionContract {
        template: redrawn.template,
        ..contract
    });
    let options = lines(&catalog, redrawn.template, &redrawn.options[0]);
    let offer = offer(&catalog, contract.item, before)?;
    // The window reads the item from the bag, so the new list comes first.
    let mut frames = inventory::initial(db, catalog, visit).await?;
    let result = S_RANDOM_OPTION_CHANGE_USE_TOKEN {
        Options: options,
        Success: true,
        ItemId: redrawn.template as i32,
        DbId: contract.item as u64,
    };
    frames.push(result.encode()?);
    frames.push(offer);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handlers::options::tests::item;

    /// Swords 20 to 23 have none to three options of one pool of five and a fixed effect. Token 1
    /// draws the sword, 2 its options, 3 spares locked ones for 2 of item 9 each and wants bound
    /// swords, 4 adds an option, and 6 is said to but draws the sword.
    fn catalog() -> RuntimeCatalog {
        let temp = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},
                    "option_pools":{"21":[1],"22":[1,1],"23":[1,1,1],"24":[1,1,1,1,1,1]},
                    "enchant_profiles":{"20":1,"21":1,"22":1,"23":1}}"#,
            ),
            (
                "enchant_profiles.json",
                r#"[{"Id":1,"Effects":[{"Step":0,"PassivityId":90}]}]"#,
            ),
            (
                "passivity_pools.json",
                r#"[{"Id":1,"Passivities":[11,12,13,14,15]}]"#,
            ),
            (
                "option_changes.json",
                r#"{"MaterialsPerLine":1,"Materials":[],"Tokens":[
                    {"Item":1,"Kind":"All","Amount":1,"Groups":[{"Items":[20,21,22,23],
                        "Results":[[20,0.39],[21,0.38],[22,0.21],[23,0.02]]}]},
                    {"Item":2,"Kind":"Options","Amount":2,"Groups":[{"Items":[20,21,22,23,24]}]},
                    {"Item":3,"Kind":"Unlocked","Amount":1,"BoundOnly":true,"Lock":[9,2],
                        "Groups":[{"Items":[20,21,22,23]}]},
                    {"Item":4,"Kind":"Lines","Amount":1,"Groups":[
                        {"Items":[21],"Results":[[22,1.0]]},{"Items":[20],"Results":[[21,1.0]]}]},
                    {"Item":6,"Kind":"Lines","Amount":3,"Groups":[{"Items":[20,21,22,23],
                        "Results":[[20,0.4],[21,0.35],[22,0.2],[23,0.05]]}]}]}"#,
            ),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        RuntimeCatalog::from_cache(temp.path()).unwrap()
    }

    /// Draws the listed values, and no more than those.
    struct Fixed<'a>(&'a [f64]);

    impl Roll for Fixed<'_> {
        fn unit(&mut self) -> f64 {
            let (&next, rest) = self.0.split_first().expect("no further draw");
            self.0 = rest;
            next
        }
    }

    fn redraw(item: &Item, token: u32, locks: &[i32], rolls: &[f64]) -> Option<Redrawn> {
        let catalog = catalog();
        let token = catalog.option_changes.token(token).unwrap();
        assert_eq!(refusal(&catalog, item, token), None);
        let mut rng = Fixed(rolls);
        let redrawn = redrawn(&catalog, item, token, locks, &mut rng);
        assert!(redrawn.is_none() || rng.0.is_empty(), "left: {:?}", rng.0);
        redrawn
    }

    fn expect(template: u32, first: &[i32], second: &[i32]) -> Option<Redrawn> {
        Some(Redrawn {
            template,
            options: [first.to_vec(), second.to_vec()],
        })
    }

    fn bound(mut item: Item) -> Item {
        item.soulbound = true;
        item
    }

    #[test]
    fn a_token_draws_the_item_and_then_all_of_its_options() {
        let sword = item(22, [&[11, 12, 90], &[13, 14, 90]], 0);
        // The same sword again keeps its second set. The second option draws from the four left.
        let same = redraw(&sword, 1, &[], &[0.78, 0.99, 0.0]);
        assert_eq!(same, expect(22, &[15, 11, 90], &[13, 14, 90]));
        // Another sword draws a second set that fits it: the first draw is of the sword, the next
        // three are its options, and six more both sets of a new one.
        let more = redraw(
            &sword,
            1,
            &[],
            &[0.99, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 0.99, 0.99, 0.99],
        );
        assert_eq!(more, expect(23, &[11, 12, 13, 90], &[15, 14, 13, 90]));
        // None at all.
        assert_eq!(redraw(&sword, 1, &[], &[0.1]), expect(20, &[], &[]));
        let bare = item(20, [&[], &[]], 0);
        let one = redraw(&bare, 1, &[], &[0.5, 0.0, 0.0, 0.2]);
        assert_eq!(one, expect(21, &[11, 90], &[12, 90]));
    }

    #[test]
    fn locked_options_stay_where_they_are() {
        let sword = bound(item(23, [&[11, 12, 13, 90], &[13, 14, 15, 90]], 0));
        let second = [13, 14, 15, 90];
        let all = redraw(&sword, 2, &[], &[0.0, 0.99, 0.99, 0.99]);
        assert_eq!(all, expect(23, &[15, 14, 13, 90], &second));
        // Without locks the same; with the last one locked its passivity is not drawn again.
        let none = redraw(&sword, 3, &[], &[0.0, 0.99, 0.99, 0.99]);
        assert_eq!(none, all);
        let last = redraw(&sword, 3, &[2], &[0.0, 0.5, 0.5]);
        assert_eq!(last, expect(23, &[14, 12, 13, 90], &second));
        let two = redraw(&sword, 3, &[2, 0], &[0.0, 0.99]);
        assert_eq!(two, expect(23, &[11, 15, 13, 90], &second));
        // All, twice the same, none there, and more than there are options.
        for locks in [
            &[0, 1, 2][..],
            &[1, 1],
            &[3],
            &[4],
            &[-1],
            &[i32::MAX],
            &[i32::MIN],
            &[0, 1, 2, 3, 4, 5],
        ] {
            assert_eq!(redraw(&sword, 3, locks, &[]), None, "{locks:?}");
        }
        // Another kind of token takes no locks.
        for token in [1, 2] {
            assert_eq!(redraw(&sword, token, &[0], &[]), None);
        }
    }

    #[test]
    fn a_new_option_joins_those_that_stay() {
        let sword = item(21, [&[14, 90], &[12, 90]], 0);
        let two = redraw(&sword, 4, &[], &[0.5, 0.99, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(two, expect(22, &[14, 15, 90], &[11, 12, 90]));
        assert_eq!(redraw(&sword, 4, &[0], &[]), None);
    }

    #[test]
    fn what_a_token_cannot_change_is_refused() {
        let catalog = catalog();
        let sword = || item(22, [&[11, 12, 90], &[13, 14, 90]], 0);
        let refused = |item: &Item, token| {
            let token = catalog.option_changes.token(token).unwrap();
            refusal(&catalog, item, token)
        };
        let cant = Some("SMT_ITEM_RESET_CANT");
        assert_eq!(refused(&sword(), 1), None);
        assert_eq!(refused(&sword(), 3), Some("SMT_ITEM_RESET_BIND"));
        assert_eq!(refused(&bound(sword()), 3), None);
        // In no group of the token, without options to draw, and with too many.
        assert_eq!(refused(&sword(), 4), cant);
        assert_eq!(refused(&item(20, [&[], &[]], 0), 2), cant);
        // Its rule is unknown, for swords with and without options.
        assert_eq!(refused(&sword(), 6), cant);
        assert_eq!(refused(&item(20, [&[], &[]], 0), 6), cant);
        assert_eq!(refused(&item(24, [&[11], &[11]], 0), 2), cant);
        for change in [
            |item: &mut Item| item.damaged = true,
            |item: &mut Item| item.state.traits.extra_sets = 1,
            |item: &mut Item| item.state.traits.unidentified = 1,
            |item: &mut Item| {
                item.state.crystals = vec![tera_database::Crystal {
                    socket: 0,
                    item: 5,
                    bound: false,
                }];
            },
        ] {
            let mut sword = sword();
            change(&mut sword);
            assert_eq!(refused(&sword, 1), cant);
        }
        assert!(catalog.option_changes.token(5).is_none());
    }
}
