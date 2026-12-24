// SPDX-License-Identifier: AGPL-3.0-only
//! Cards. Their fragments are items: a player registers them in the collection book of the
//! account, and a card with enough of them is complete. Completed cards go into presets, whose
//! bonuses the character has while the preset is in use, and make up sets, of which the player
//! chooses some. The points of the book raise its level and bring rewards. Every request is
//! checked against what the account has when it is carried out; the rules are in [`CardSystem`].
//! Making better fragments from others is in [`fusion`].

pub(crate) mod fusion;

use std::{io, sync::Arc};

use tera_database::{CardChange, CardDeal, CardState, NewParcel};
use tera_datacenter::{CardSystem, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, sysmsg, wire::Packet};

use super::name_cards::SeenPlayers;
use crate::{
    achievements, inventory, online,
    persistence::{Database, with_database},
    session::ServerContext,
    social::system_message,
    world::{StackRef, Visit},
};

/// Cards change neither in a fight nor on the dead.
fn may_change(visit: &Visit) -> bool {
    visit.vitals().hp > 0 && !visit.combat.in_combat()
}

fn busy() -> io::Result<Vec<Vec<u8>>> {
    system_message("SMT_CANNOT_CHANGE_EQUIPPOS_IN_BATTLE", &[])
}

fn index(number: i32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

fn book(system: &CardSystem, state: &CardState, (owner, name): (i32, &str)) -> S_CARD_DATA {
    let points = system.points(&state.copies);
    let preset = |(number, cards): (usize, &Vec<i32>)| CardPreset {
        Cards: cards.iter().map(|&card| WornCard { Id: card }).collect(),
        Index: number as i32,
    };
    let card = |(&id, &copies): (&i32, &i32)| OwnedCard {
        Id: id,
        Copies: copies,
    };
    let rewards = state.rewards.iter();
    S_CARD_DATA {
        Cards: state.copies.iter().map(card).collect(),
        Presets: state.presets.iter().enumerate().map(preset).collect(),
        Rewards: rewards
            .map(|&reward| TakenBookReward { Id: reward })
            .collect(),
        Name: name.into(),
        GameId: online::game_id(owner),
        PresetCount: state.presets.len() as i32,
        Preset: state.preset as i32,
        Level: system.level(points).0,
        Points: points,
        ..Default::default()
    }
}

fn chosen_sets(system: &CardSystem, state: &CardState) -> S_ACTIVATE_CARD_COMBINE_LIST_DATA {
    let chosen = |&id: &i32| {
        let rank = system.set_rank(&state.copies, system.set(id)?)?;
        Some(ChosenCardSet { Id: id, Rank: rank })
    };
    S_ACTIVATE_CARD_COMBINE_LIST_DATA {
        Sets: state.sets.iter().filter_map(chosen).collect(),
    }
}

/// The book of the player, for a client that has just come in.
pub(crate) fn enter(catalog: &RuntimeCatalog, visit: &Visit) -> io::Result<Vec<u8>> {
    let who = (visit.character().Id, visit.character().Name.as_str());
    book(&catalog.cards, visit.cards(), who).encode()
}

/// What a request takes and gives, in a form that can go to the store.
#[derive(Default)]
struct Deal {
    money: i64,
    takes: Vec<(u32, u32)>,
    gives: Vec<(u32, u32)>,
    room: usize,
    /// Sender, title and body of the mail for what finds no room.
    letter: Option<[String; 3]>,
}

/// Changes what is stored; what the character has follows. What only cards brought that it has
/// no more ends, and `frames` show that.
async fn change(
    db: Database,
    visit: &mut Visit,
    frames: &mut Vec<Vec<u8>>,
    deal: Deal,
    change: impl FnOnce(&mut CardState) -> bool + Send + 'static,
) -> io::Result<CardChange> {
    let owner = visit.character().Id;
    let outcome = with_database(db, move |store| {
        let letter = deal.letter.as_ref().map(|[sender, title, body]| NewParcel {
            sender,
            title,
            body,
            money: 0,
            item_id: 0,
            item_amount: 0,
        });
        let deal = CardDeal {
            money: deal.money,
            takes: &deal.takes,
            gives: &deal.gives,
            room: deal.room,
            letter: letter.as_ref(),
        };
        store
            .change_cards(owner, deal, change)
            .map_err(io::Error::other)
    })
    .await?;
    if matches!(outcome, CardChange::Done { .. }) {
        let before = visit.card_passives().to_vec();
        visit.refresh_stat_inputs().await?;
        frames.extend(visit.end_what_perks_brought(&before)?);
    }
    Ok(outcome)
}

/// Requests about the own book, and questions about those of others.
pub(crate) async fn dispatch(
    ctx: &ServerContext,
    visit: &mut Visit,
    seen: &SeenPlayers,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let (db, catalog) = (ctx.db.clone(), &ctx.catalog);
    match code {
        opcode::C_REQUEST_MY_ACTIVATE_CARD_COMBINE_LIST_DATA => {
            Ok(vec![chosen_sets(&catalog.cards, visit.cards()).encode()?])
        }
        opcode::C_REQUEST_OTHERS_CARD_DATA
        | opcode::C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID
        | opcode::C_REQUEST_OTHERS_ACTIVATE_CARD_COMBINE_LIST_DATA_WITH_GAMEID => {
            if !visit.name_questions.allows(tokio::time::Instant::now()) {
                return Ok(Vec::new());
            }
            others(ctx, visit, seen, code, packet).await
        }
        opcode::C_RECEIVE_COLLECTION_BOOK_REWARD => {
            let request = C_RECEIVE_COLLECTION_BOOK_REWARD::decode(packet)?;
            reward(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_INCREASE_CARD_PRESET => expand(db, catalog, visit).await,
        _ if !may_change(visit) => busy(),
        opcode::C_MOUNT_CARD => {
            let request = C_MOUNT_CARD::decode(packet)?;
            mount(db, catalog, visit, request).await
        }
        opcode::C_UNMOUNT_CARD => {
            let request = C_UNMOUNT_CARD::decode(packet)?;
            unmount(db, visit, request).await
        }
        opcode::C_CHANGE_CARD_PRESET => {
            let preset = C_CHANGE_CARD_PRESET::decode(packet)?.Preset;
            let turn = move |state: &mut CardState| {
                let there = index(preset) < state.presets.len();
                state.preset = if there { index(preset) } else { state.preset };
                there
            };
            let done = S_CHANGE_CARD_PRESET { Preset: preset }.encode()?;
            apply(db, visit, done, turn).await
        }
        opcode::C_ACTIVATE_CARD_COMBINE_LIST => {
            let id = C_ACTIVATE_CARD_COMBINE_LIST::decode(packet)?.Id;
            choose(db, catalog, visit, id).await
        }
        opcode::C_DEACTIVATE_CARD_COMBINE_LIST => {
            let id = C_DEACTIVATE_CARD_COMBINE_LIST::decode(packet)?.Id;
            let leave = move |state: &mut CardState| {
                let before = state.sets.len();
                state.sets.retain(|&set| set != id);
                state.sets.len() < before
            };
            let done = S_DEACTIVATE_CARD_COMBINE_LIST { Id: id }.encode()?;
            apply(db, visit, done, leave).await
        }
        _ => Ok(Vec::new()),
    }
}

/// A change without a price. The client has checked it before it asked, so a refusal is silent.
async fn apply(
    db: Database,
    visit: &mut Visit,
    done: Vec<u8>,
    how: impl FnOnce(&mut CardState) -> bool + Send + 'static,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = vec![done];
    match change(db, visit, &mut frames, Deal::default(), how).await? {
        CardChange::Done { .. } => frames.push(visit.build_stat_update().encode()?),
        _ => frames.clear(),
    }
    Ok(frames)
}

async fn mount(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_MOUNT_CARD,
) -> io::Result<Vec<Vec<u8>>> {
    let (known, card) = (catalog.clone(), request.Card);
    let put = move |state: &mut CardState| {
        let fits = known.cards.may_wear(&state.copies, state.worn(), card);
        let fits = index(request.Preset) == state.preset && fits.is_ok();
        if fits {
            state.presets[state.preset].push(card);
        }
        fits
    };
    let done = S_MOUNT_CARD {
        Preset: request.Preset,
        Card: card,
    };
    apply(db, visit, done.encode()?, put).await
}

async fn unmount(
    db: Database,
    visit: &mut Visit,
    request: C_UNMOUNT_CARD,
) -> io::Result<Vec<Vec<u8>>> {
    let take = move |state: &mut CardState| {
        let preset = &mut state.presets[state.preset];
        let before = preset.len();
        preset.retain(|&card| card != request.Card);
        index(request.Preset) == state.preset && preset.len() < before
    };
    let done = S_UNMOUNT_CARD {
        Preset: request.Preset,
        Card: request.Card,
    };
    apply(db, visit, done.encode()?, take).await
}

async fn choose(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    id: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let known = catalog.clone();
    let add = move |state: &mut CardState| {
        let system = &known.cards;
        let (_, allows) = system.level(system.points(&state.copies));
        let complete = system
            .set(id)
            .and_then(|set| system.set_rank(&state.copies, set));
        let fits = complete.is_some()
            && !state.sets.contains(&id)
            && (state.sets.len() as i32) < allows.most_sets;
        if fits {
            state.sets.push(id);
        }
        fits
    };
    let done = S_ACTIVATE_CARD_COMBINE_LIST { Id: id }.encode()?;
    apply(db, visit, done, add).await
}

/// Buys one more preset, for every character of the account.
async fn expand(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let system = &catalog.cards;
    let owned = visit.cards().presets.len();
    let price = system.preset_costs.get(owned - 1).copied();
    let Some(money) = price.filter(|_| (owned as i32) < system.most_presets) else {
        return Ok(Vec::new());
    };
    // Another character of the account may have bought one, and the next is dearer.
    let add = move |state: &mut CardState| {
        let same = state.presets.len() == owned;
        state.presets.push(Vec::new());
        same
    };
    let deal = Deal {
        money,
        ..Default::default()
    };
    let mut frames = Vec::new();
    match change(db.clone(), visit, &mut frames, deal, add).await? {
        CardChange::Done { state, .. } => {
            let count = state.presets.len() as i32;
            frames.push(S_INCREASE_CARD_PRESET { PresetCount: count }.encode()?);
            frames.extend(inventory::initial(db, catalog.clone(), visit).await?);
            Ok(frames)
        }
        CardChange::NoMoney => system_message("SMT_NOT_ENOUGH_MONEY", &[]),
        _ => {
            visit.refresh_stat_inputs().await?;
            Ok(vec![enter(catalog, visit)?])
        }
    }
}

/// Gives a reward of the book, once for each account. Without room it goes by mail.
async fn reward(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_RECEIVE_COLLECTION_BOOK_REWARD,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(&reward) = catalog.cards.reward(request.Id) else {
        return Ok(Vec::new());
    };
    let known = catalog.clone();
    let take = move |state: &mut CardState| {
        let earned = known.cards.points(&state.copies) >= reward.points;
        let fresh = !state.rewards.contains(&reward.id);
        state.rewards.push(reward.id);
        earned && fresh
    };
    let deal = Deal {
        gives: vec![(reward.item, reward.amount)],
        letter: Some(
            ["SENDER", "TITLE", "BODY"]
                .map(|part| format!("SMT_CARD_COLLECTION_REWARD_TO_PARCEL_{part}"))
                .map(|name| sysmsg::format(&name, &[])),
        ),
        ..Default::default()
    };
    let mut frames = Vec::new();
    let CardChange::Done { mailed, .. } =
        change(db.clone(), visit, &mut frames, deal, take).await?
    else {
        return Ok(Vec::new());
    };
    let taken = S_RECEIVE_COLLECTION_BOOK_REWARD {
        Book: request.Book,
        Id: request.Id,
    };
    frames.push(taken.encode()?);
    if mailed {
        frames.push(super::mail::counters(db.clone(), visit.character().Id).await?);
    }
    frames.extend(inventory::initial(db, catalog.clone(), visit).await?);
    Ok(frames)
}

/// The book of another player, also of one who is offline. A client may ask for everybody by
/// name; by number it hears only of players it knows, as numbers count up.
async fn others(
    ctx: &ServerContext,
    visit: &Visit,
    seen: &SeenPlayers,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let own = visit.character().Id;
    let (name, id) = match code {
        opcode::C_REQUEST_OTHERS_CARD_DATA => {
            (Some(C_REQUEST_OTHERS_CARD_DATA::decode(packet)?.Name), None)
        }
        opcode::C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID => {
            let asked = C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID::decode(packet)?.GameId;
            let id = online::character_id(asked);
            (None, id.filter(|&id| id == own || seen.contains(id)))
        }
        // The sets alone name nobody.
        _ => {
            type Asked = C_REQUEST_OTHERS_ACTIVATE_CARD_COMBINE_LIST_DATA_WITH_GAMEID;
            (None, online::character_id(Asked::decode(packet)?.GameId))
        }
    };
    let found = with_database(ctx.db.clone(), move |store| {
        let id = match name {
            Some(name) => store.character_named(&name).map_err(io::Error::other)?,
            None => id,
        };
        let card = id.map_or(Ok(None), |id| store.character_card(id));
        let Some(card) = card.map_err(io::Error::other)? else {
            return Ok(None);
        };
        let state = store.cards(card.id).map_err(io::Error::other)?;
        Ok(Some((card, state)))
    })
    .await?;
    let Some((card, state)) = found else {
        return system_message("SMT_PAPERDOLL_CANNOT_FIND_TARGET", &[]);
    };
    let system = &ctx.catalog.cards;
    let frame = if code == opcode::C_REQUEST_OTHERS_ACTIVATE_CARD_COMBINE_LIST_DATA_WITH_GAMEID {
        chosen_sets(system, &state).encode()?
    } else {
        book(system, &state, (card.id, &card.name)).encode()?
    };
    Ok(vec![frame])
}

/// Whether a trade or an open window has fragments of this kind. A change takes from any stack.
fn is_promised(visit: &Visit, item: u32) -> bool {
    let stack = StackRef::new(0, item);
    let owner = visit.character().Id;
    visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack)
}

/// Registers up to `amount` fragments; `None` when `item` is none.
pub(crate) async fn use_item(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    amount: i32,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(card) = catalog.cards.fragment(item) else {
        return Ok(None);
    };
    if !may_change(visit) {
        return system_message("SMT_BATTLE_CANT_USE_ITEM_THIS_STATUS", &[]).map(Some);
    }
    if is_promised(visit, item) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]).map(Some);
    }
    let held = |state: &CardState| state.copies.get(&card.id).copied().unwrap_or(0);
    let missing = card.needed - held(visit.cards());
    if missing <= 0 {
        return system_message("SMT_CANT_REGISTER_CARD_MESSAGE", &[]).map(Some);
    }
    let more = amount.clamp(1, missing);
    let deal = Deal {
        takes: vec![(item, more as u32)],
        ..Default::default()
    };
    let (id, needed) = (card.id, card.needed);
    let add = move |state: &mut CardState| {
        let copies = state.copies.entry(id).or_default();
        *copies += more;
        *copies <= needed
    };
    let level = |visit: &Visit| {
        let points = catalog.cards.points(&visit.cards().copies);
        (points, catalog.cards.level(points).0)
    };
    let (_, before) = level(visit);
    let mut frames = Vec::new();
    if !matches!(
        change(db.clone(), visit, &mut frames, deal, add).await?,
        CardChange::Done { .. }
    ) {
        // Another character of the account was faster, or the fragments are gone.
        visit.refresh_stat_inputs().await?;
        return Ok(Some(vec![enter(catalog, visit)?]));
    }
    let (points, now) = level(visit);
    let news = S_REGISTER_CARD {
        Id: card.id,
        Copies: held(visit.cards()),
        Points: points,
    };
    frames.push(news.encode()?);
    for level in before + 1..=now {
        frames.push(S_CARD_COLLECTION_BOOK_LEVEL_UP { Level: level }.encode()?);
    }
    // A completed card may give a chosen set a better rank.
    frames.push(visit.build_stat_update().encode()?);
    let used = achievements::Event::ItemUsed(item);
    visit.achievement_events.push(used);
    frames.extend(inventory::initial(db, catalog.clone(), visit).await?);
    Ok(Some(frames))
}
