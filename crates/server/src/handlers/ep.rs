// SPDX-License-Identifier: AGPL-3.0-only
//! Enhancement points (EP), a second kind of level from level 65 on. Its levels give points, and
//! those pay for perks on up to five pages, of which one works at a time. Perks are learned in a
//! window (contract 78) and never given back, but an item clears the page in use (contract 79).
//! Every request is checked against what the character has when it is carried out; the rules of
//! the perks are in [`EpSystem::learn`].

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_assets::{EpItem, constant};
use tera_database::{EpChange, EpCost, EpState};
use tera_datacenter::{EpOwner, EpPage, EpSystem, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};

use super::enchanting::{cancelled, may_open, opened};
use crate::{
    inventory,
    persistence::{Database, with_database},
    social::{system_chat, system_message},
    world::{StackRef, Visit},
};

pub(crate) const CONTRACT: i32 = 78;
pub(crate) const RESET_CONTRACT: i32 = 79;
static NEXT_ID: AtomicI32 = AtomicI32::new(70_000);

/// An item that clears the page once the player agrees.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EpReset {
    pub id: i32,
    item: u32,
    instance: Option<i64>,
}

impl EpReset {
    pub(crate) fn holds(&self, stack: StackRef) -> bool {
        stack.overlaps(StackRef::new(self.instance.unwrap_or(0), self.item))
    }
}

/// The level from which on a character has EP.
pub(crate) fn from_level() -> i32 {
    constant("ep_from_level") as i32
}

/// The experience of a character that begins: the first level is over, and then some.
fn first_exp(ep: &EpSystem) -> i64 {
    let first = ep.levels.first().map_or(0, |level| level.ends);
    first + constant("ep_first_exp") as i64
}

fn owner(ep: &EpSystem, (class, level): (i32, i32), state: &EpState) -> EpOwner {
    EpOwner {
        character_class: class,
        level,
        ep_level: ep.level(state.exp),
        points: ep.points(state.exp, state.extra_points),
    }
}

fn character(visit: &Visit) -> (i32, i32) {
    (visit.character().Class, visit.character().Level)
}

fn begun(visit: &Visit) -> bool {
    visit.character().Level >= from_level() && visit.ep().exp > 0
}

/// Perks change neither in a fight nor on the dead.
fn may_change(visit: &Visit) -> bool {
    begun(visit) && visit.vitals().hp > 0 && !visit.combat.in_combat()
}

fn entries(page: &EpPage) -> Vec<EpPerkEntry> {
    let entry = |(&id, &level)| EpPerkEntry {
        Id: id,
        Level: level,
    };
    page.iter().map(entry).collect()
}

/// The state of the window, also asked for before the character stands in the world. The client
/// shows none to a character without EP.
pub(crate) fn info(catalog: &RuntimeCatalog, visit: &Visit) -> io::Result<Vec<u8>> {
    let (ep, state) = (catalog.ep(), visit.ep());
    if !begun(visit) {
        return S_LOAD_EP_INFO::default().encode();
    }
    let owner = owner(ep, character(visit), state);
    S_LOAD_EP_INFO {
        Perks: entries(state.perks()),
        Level: owner.ep_level,
        Exp: state.exp,
        Points: owner.points,
        PointsUsed: ep.used(state.perks()),
        SeenLevel: state.seen.0,
        SeenPoints: state.seen.1,
        Page: state.page as i32,
        Pages: state.pages.len() as i32 - 1,
        ..Default::default()
    }
    .encode()
}

fn page(catalog: &RuntimeCatalog, visit: &Visit) -> io::Result<Vec<u8>> {
    let state = visit.ep();
    S_LOAD_EP_PAGE {
        Perks: entries(state.perks()),
        PointsUsed: catalog.ep().used(state.perks()),
        Page: state.page as i32,
        Pages: state.pages.len() as i32 - 1,
    }
    .encode()
}

/// Changes what is stored; what the character has follows.
async fn change(
    db: Database,
    visit: &mut Visit,
    cost: EpCost,
    change: impl FnOnce(&mut EpState) -> bool + Send + 'static,
) -> io::Result<EpChange> {
    let owner = visit.character().Id;
    let outcome = with_database(db, move |store| {
        store
            .change_ep(owner, cost, change)
            .map_err(io::Error::other)
    })
    .await?;
    if matches!(outcome, EpChange::Done(_)) {
        visit.refresh_stat_inputs().await?;
    }
    Ok(outcome)
}

/// Begins the EP of a character that has reached the level, also of one that did so long ago,
/// and clears pages that it could not have learned like this; it is told.
pub(crate) async fn settle(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let ep = catalog.ep();
    if ep.perks.is_empty() || visit.character().Level < from_level() {
        return Ok(Vec::new());
    }
    let who = character(visit);
    let begins = visit.ep().exp == 0;
    let now = owner(ep, who, visit.ep());
    let wrong = visit.ep().pages.iter().any(|page| !ep.allows(&now, page));
    if !begins && !wrong {
        return Ok(Vec::new());
    }
    let known = catalog.clone();
    change(db, visit, EpCost::default(), move |state| {
        let ep = known.ep();
        if state.exp == 0 {
            state.exp = first_exp(ep);
        }
        let now = owner(ep, who, state);
        for page in &mut state.pages {
            if !ep.allows(&now, page) {
                page.clear();
            }
        }
        true
    })
    .await?;
    let mut frames = vec![info(catalog, visit)?];
    if wrong {
        frames.push(visit.build_stat_update().encode()?);
        frames.extend(system_chat(
            "A page of your perks is empty now: you could not have learned them like this. Choose \
             again in the window for enhancement points.",
        )?);
    }
    Ok(frames)
}

pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let frames = match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            open(db, &catalog, visit).await?
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            let contracts = &mut visit.contracts;
            let open = match request.Type {
                CONTRACT => contracts.ep.take_if(|id| *id == request.Id),
                RESET_CONTRACT => {
                    let reset = contracts.ep_reset.take_if(|open| open.id == request.Id);
                    reset.map(|open| open.id)
                }
                _ => return Ok(None),
            };
            match open {
                Some(id) => vec![cancelled(visit, request.Type, id)?],
                None => Vec::new(),
            }
        }
        opcode::C_LEARN_EP_PERK => learn(db, &catalog, visit, packet).await?,
        opcode::C_LOAD_EP_PAGE => {
            let wanted = C_LOAD_EP_PAGE::decode(packet)?.Page;
            switch(db, &catalog, visit, wanted).await?
        }
        opcode::C_EXPAND_EP_PAGE => expand(db, &catalog, visit).await?,
        opcode::C_REQUEST_RESET_EPPERK => reset(db, catalog, visit).await?,
        _ => return Ok(None),
    };
    Ok(Some(frames))
}

/// Opens the window. What it shows then is no news any more.
async fn open(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if !may_change(visit) || !may_open(visit) {
        return system_message("SMT_EP_CANT_OPEN_WINDOW_WHEN_ACTION", &[]);
    }
    let known = catalog.clone();
    let seen = move |state: &mut EpState| {
        let ep = known.ep();
        let now = (
            ep.level(state.exp),
            ep.points(state.exp, state.extra_points),
        );
        std::mem::replace(&mut state.seen, now) != now
    };
    change(db, visit, EpCost::default(), seen).await?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.ep = Some(id);
    opened(visit, CONTRACT, id)
}

/// Learns all perks of the request, or none.
async fn learn(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    if visit.contracts.ep.is_none() {
        return Ok(Vec::new());
    }
    let request = C_LEARN_EP_PERK::decode(packet)?;
    let wanted: Vec<_> = request.Perks.iter().map(|it| (it.Id, it.Level)).collect();
    let learned = may_change(visit) && buy(db, catalog, visit, wanted).await?;
    let perks = visit.ep().perks();
    let answer = S_LEARN_EP_PERK {
        Perks: entries(perks),
        Success: learned,
        PointsUsed: catalog.ep().used(perks),
    };
    let mut frames = vec![answer.encode()?];
    if learned {
        frames.push(visit.build_stat_update().encode()?);
    }
    Ok(frames)
}

/// Adds the perks `wanted` to the page in use, each with the level it shall have.
pub(crate) async fn buy(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    wanted: Vec<(i32, i32)>,
) -> io::Result<bool> {
    let (known, who) = (catalog.clone(), character(visit));
    let outcome = change(db, visit, EpCost::default(), move |state| {
        let ep = known.ep();
        let now = owner(ep, who, state);
        let Some(learned) = ep.learn(&now, state.perks(), &wanted) else {
            return false;
        };
        let page = state.page;
        state.pages[page] = learned;
        true
    });
    Ok(matches!(outcome.await?, EpChange::Done(_)))
}

async fn switch(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    wanted: i32,
) -> io::Result<Vec<Vec<u8>>> {
    if !may_change(visit) {
        let mut frames = system_message("SMT_EP_PAGE_CANT_CHANGE_PAGE_ON_COMBAT_STATE", &[])?;
        frames.push(page(catalog, visit)?);
        return Ok(frames);
    }
    let turn = move |state: &mut EpState| {
        let there = usize::try_from(wanted).ok();
        let there = there.filter(|&page| page < state.pages.len());
        state.page = there.unwrap_or(state.page);
        there.is_some()
    };
    change(db, visit, EpCost::default(), turn).await?;
    Ok(vec![
        page(catalog, visit)?,
        visit.build_stat_update().encode()?,
    ])
}

/// Buys an empty page and turns to it.
async fn expand(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if !may_change(visit) {
        return system_message("SMT_EP_PAGE_CANT_CHANGE_PAGE_ON_COMBAT_STATE", &[]);
    }
    let cost = EpCost {
        money: catalog.ep().page_cost,
        item: None,
    };
    let most = usize::try_from(catalog.ep().pages).unwrap_or(1);
    let add = move |state: &mut EpState| {
        state.page = state.pages.len();
        state.pages.push(EpPage::new());
        state.pages.len() <= most
    };
    match change(db.clone(), visit, cost, add).await? {
        EpChange::Done(_) => {}
        EpChange::NoMoney => {
            return system_message("SMT_EP_PAGE_CANT_EXPAND_PAGE_NOT_ENOUGH_GOLD", &[]);
        }
        _ => return system_message("SMT_EP_PAGE_CANT_EXPAND_OVER_MAX_VALUE", &[]),
    }
    let mut frames = vec![page(catalog, visit)?, visit.build_stat_update().encode()?];
    frames.extend(inventory::initial(db, catalog.clone(), visit).await?);
    Ok(frames)
}

/// Uses an item for EP; `None` when `item` is none. One that clears a page asks first.
pub(crate) async fn use_item(
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(gives) = tera_assets::ep_item(item) else {
        return Ok(None);
    };
    if visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    if !begun(visit) {
        return system_message("SMT_EP_CANT_USE_ITEM_BY_EP_LEVEL_ZERO", &[]).map(Some);
    }
    match gives {
        EpItem::Reset => ask_reset(visit, item, instance).map(Some),
    }
}

fn ask_reset(visit: &mut Visit, item: u32, instance: Option<i64>) -> io::Result<Vec<Vec<u8>>> {
    if visit.ep().perks().is_empty() {
        return system_message("SMT_EP_CANT_RESET_NO_USED_EP", &[]);
    }
    let stack = StackRef::new(instance.unwrap_or(0), item);
    if !may_change(visit) || !may_open(visit) || visit.contracts.holds(stack) {
        return system_message("SMT_EP_CANT_USE_RESET_EP_ITEM", &[]);
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.ep_reset = Some(EpReset { id, item, instance });
    let mut frames = opened(visit, RESET_CONTRACT, id)?;
    frames.push(S_OPEN_EPPERK_RESET_POPUP {}.encode()?);
    Ok(frames)
}

/// The player agrees to clear the page.
async fn reset(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(open) = visit.contracts.ep_reset.take() else {
        return Ok(Vec::new());
    };
    let mut frames = vec![cancelled(visit, RESET_CONTRACT, open.id)?];
    let cost = EpCost {
        money: 0,
        item: Some((open.item, open.instance)),
    };
    let clear = |state: &mut EpState| {
        let page = state.page;
        !std::mem::take(&mut state.pages[page]).is_empty()
    };
    let cleared = may_change(visit)
        && matches!(
            change(db.clone(), visit, cost, clear).await?,
            EpChange::Done(_)
        );
    frames.push(S_RESET_EP_PERK { Success: cleared }.encode()?);
    if !cleared {
        frames.extend(system_message("SMT_EP_CANT_RESET_EP_PERK", &[])?);
        return Ok(frames);
    }
    frames.push(page(&catalog, visit)?);
    frames.push(visit.build_stat_update().encode()?);
    frames.extend(system_message("SMT_EP_RESET_EP_PERK", &[])?);
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

/// What GM commands do to EP, without items, money or a window.
pub(crate) enum GmChange {
    /// Points beyond those of the level, added or taken.
    Points(i32),
    /// Empties the page in use.
    Clear,
    /// Begins anew.
    Restart,
}

pub(crate) async fn gm_change(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    wanted: GmChange,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if !begun(visit) {
        return Ok(None);
    }
    let most = catalog.ep().max_points;
    change(db.clone(), visit, EpCost::default(), move |state| {
        match wanted {
            GmChange::Points(more) => {
                state.extra_points = state.extra_points.saturating_add(more).clamp(0, most);
            }
            GmChange::Clear => {
                let page = state.page;
                state.pages[page].clear();
            }
            GmChange::Restart => *state = EpState::default(),
        }
        true
    })
    .await?;
    let mut frames = settle(db, catalog, visit).await?;
    frames.push(info(catalog, visit)?);
    frames.push(visit.build_stat_update().encode()?);
    Ok(Some(frames))
}
