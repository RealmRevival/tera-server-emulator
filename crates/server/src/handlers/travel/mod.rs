// SPDX-License-Identifier: AGPL-3.0-only
//! Journeys a player chooses: teleport scrolls, the Village Atlas, "Unstuck" of the system menu,
//! and the camps and Pegasus flights of an NPC. They all end in [`crate::teleports`].

pub(crate) mod camps;
pub(crate) mod jump_gears;
pub(crate) mod pegasus;
pub(crate) mod scrolls;
mod unstuck;
mod villages;

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    handlers::{
        binding, consumables, dismantling, enchanting, evolution, expansion, ingame_store,
        interactions::has_walked_away, inventory::warehouse, mail, merchant, repair,
    },
    persistence::Database,
    world::{Contracts, Visit},
};

/// The contract of the journey being chosen. A player has one at a time.
#[derive(Clone, Copy)]
pub(crate) struct TravelContract {
    id: i32,
    offer: Offer,
    /// Where the player stood when it was opened, and when.
    opened_at: [f32; 3],
    opened: Instant,
}

#[derive(Clone, Copy)]
enum Offer {
    /// The countdown of "Unstuck".
    Unstuck,
    /// The village list of an atlas: the item and its instance.
    Villages { item: u32, db_id: Option<i64> },
    /// The camp list of an NPC.
    Camps { menu: i32 },
    /// The routes of an NPC's Pegasus.
    Pegasus { menu: i32 },
}

impl Offer {
    /// The client's contract type.
    fn kind(self) -> i32 {
        match self {
            Self::Pegasus { .. } => 14,
            Self::Unstuck => 16,
            Self::Camps { .. } => 17,
            Self::Villages { .. } => 54,
        }
    }
}

/// Answers the requests of a journey; `None` leaves the packet to another handler.
pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_RET_VILLAGE_INFO => scrolls::describe(db, &catalog, visit, packet)
            .await
            .map(Some),
        opcode::C_TELEPORT_TO_VILLAGE => villages::choose(&catalog, visit, packet).map(Some),
        opcode::C_RIDE_PEGASUS => pegasus::choose(db, catalog, visit, packet).await.map(Some),
        opcode::C_TELEPORT_TO_CAMP => camps::choose(db, visit, packet).await.map(Some),
        opcode::C_MAIN_MENU_COMMAND_EXEC => unstuck::command(db, visit, packet).await.map(Some),
        opcode::C_REQUEST_CONTRACT => {
            let kind = C_REQUEST_CONTRACT::decode(packet)?.Type;
            if kind == Offer::Unstuck.kind() {
                unstuck::count_down(visit).map(Some)
            } else if kind == (Offer::Pegasus { menu: 0 }).kind() {
                pegasus::show_map(visit)
            } else {
                Ok(None)
            }
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            match visit.contracts.travel {
                Some(open) if open.offer.kind() == request.Type && open.id == request.Id => {
                    close(visit).map(Some)
                }
                _ => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

/// Uses a travel item; `None` when `item` is none.
pub async fn use_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    db_id: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if catalog.items.is_village_atlas(item) {
        return villages::open(db, &catalog, visit, item, db_id)
            .await
            .map(Some);
    }
    scrolls::read(db, &catalog, visit, item, db_id).await
}

/// Whether the story still keeps a character of `class` on the map `zone`, where it begins: nothing
/// leads back there.
pub(crate) fn is_confined(
    store: &tera_database::Store,
    (owner, class, zone): (i32, i32, i32),
) -> tera_database::StoreResult<bool> {
    let Some((quest, task)) = tera_assets::class_confinement(class, zone) else {
        return Ok(false);
    };
    let rows = store.quest_journal(owner)?;
    let past = |row: &tera_database::SavedQuest| row.completed || row.step == 0 || row.step > task;
    Ok(!rows.iter().any(|row| row.id == quest && past(row)))
}

/// [`is_confined`] for the player of `visit`.
pub(crate) async fn confined(db: Database, visit: &Visit) -> io::Result<bool> {
    let me = visit.character();
    let who = (me.Id, me.Class, visit.location().0);
    crate::persistence::with_database(db, move |store| {
        is_confined(store, who).map_err(io::Error::other)
    })
    .await
}

/// Whether the player is dead, casting or already flying, and so cannot leave.
pub(crate) fn occupied(visit: &Visit) -> bool {
    visit.vitals().hp <= 0 || visit.airborne() || visit.combat.active_skill_id().is_some()
}

/// Opens the contract of `offer` in place of the one before.
fn open(visit: &mut Visit, offer: Offer) -> io::Result<Vec<Vec<u8>>> {
    static NEXT_ID: AtomicI32 = AtomicI32::new(70_000);
    let mut frames = close(visit)?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.travel = Some(TravelContract {
        id,
        offer,
        opened_at: visit.location().1,
        opened: Instant::now(),
    });
    frames.push(
        S_REQUEST_CONTRACT {
            SenderName: visit.character().Name.clone(),
            SenderId: visit.game_id(),
            Type: offer.kind(),
            Id: id,
            ..Default::default()
        }
        .encode()?,
    );
    Ok(frames)
}

/// Ends the open contract, if any, and the window that goes with it. A fight does so when it
/// begins.
pub(crate) fn close(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    visit.contracts.pegasus_map = None;
    let Some(open) = visit.contracts.travel.take() else {
        return Ok(Vec::new());
    };
    let mut frames = Vec::new();
    if matches!(open.offer, Offer::Camps { .. }) {
        frames.push(S_DONE_TEL_CAMP::default().encode()?);
    }
    frames.push(
        S_CANCEL_CONTRACT {
            SenderId: visit.game_id(),
            Type: open.offer.kind(),
            Id: open.id,
            ..Default::default()
        }
        .encode()?,
    );
    Ok(frames)
}

/// Closes every window and ends the trade and the guild founding of a player who leaves on a
/// Pegasus: nothing begun on the ground goes on in the air. A duel has rules of its own.
fn end_dealings(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = close(visit)?;
    frames.extend(merchant::cancel_all(visit)?);
    if let Some(recipe) = visit.contracts.pending_recipe.take() {
        frames.extend(consumables::finish_recipe_frames(visit, &recipe, false)?);
    }
    frames.extend(crate::handlers::crafting::cancel(visit)?);
    // Named one by one, so that a new contract cannot be forgotten here.
    let Contracts {
        warehouse,
        enchant,
        repair,
        evolution,
        dismantling,
        binding,
        options,
        expansion,
        raising,
        boxes,
        parcel,
        ingame_store,
        dressing_room,
        polishing,
        ep,
        ep_reset,
        fusion,
        gear,
        cube,
        scroll,
        travel: _,
        pegasus_map: _,
        merchant: _,
        currency_shop: _,
        broker: _,
        training: _,
        broker_asked,
        pending_recipe: _,
        crafting: _,
        board: _,
        new_name,
        dyeing,
        makeover,
        coupon,
        fitting,
    } = std::mem::take(&mut visit.contracts);
    visit.contracts.broker_asked = broker_asked;
    // Its window stays open on the way.
    visit.contracts.new_name = new_name;
    visit.contracts.makeover = makeover;
    frames.extend(crate::handlers::looks::makeover::cancel(visit)?);
    for (kind, open) in [
        (warehouse::WAREHOUSE_CONTRACT, warehouse),
        (enchanting::CONTRACT, enchant.map(|open| open.id)),
        (repair::CONTRACT, repair.map(|open| open.id)),
        (binding::CONTRACT, binding.map(|open| open.id)),
        (
            options.map_or(0, |open| open.kind),
            options.map(|open| open.id),
        ),
        (evolution::CONTRACT, evolution),
        (dismantling::CONTRACT, dismantling.map(|open| open.id)),
        (expansion::CONTRACT, expansion),
        (
            crate::companions::raising::CONTRACT,
            raising.map(|open| open.id),
        ),
        (crate::handlers::boxes::CONTRACT, boxes.map(|open| open.id)),
        (mail::CONTRACT, parcel.map(|open| open.id)),
        (crate::handlers::dressing_room::CONTRACT_TYPE, dressing_room),
        (ingame_store::CONTRACT_TYPE, ingame_store),
        (
            crate::handlers::looks::dyes::CONTRACT,
            dyeing.map(|open| open.id),
        ),
        (
            crate::handlers::looks::coupons::CONTRACT,
            coupon.map(|open| open.id),
        ),
        (crate::handlers::looks::fitting::CONTRACT, fitting),
        (crate::handlers::ep::CONTRACT, ep),
        (
            crate::handlers::ep::RESET_CONTRACT,
            ep_reset.map(|open| open.id),
        ),
        (
            crate::handlers::cards::fusion::CONTRACT,
            fusion.map(|open| open.id),
        ),
        (gear.map_or(0, |open| open.kind), gear.map(|open| open.id)),
        (
            cube.as_ref().map_or(0, |open| open.kind),
            cube.map(|open| open.id),
        ),
        (crate::handlers::enchant_scrolls::CONTRACT, scroll),
    ] {
        if let Some(id) = open {
            frames.push(enchanting::cancelled(visit, kind, id)?);
        }
    }
    if let Some((kind, id)) = polishing {
        frames.push(enchanting::cancelled(visit, kind, id)?);
    }
    let player = visit.character().Id;
    let online = visit.online();
    let mut online = online.lock();
    online.leave_trade(player)?;
    online.leave_talk(player)?;
    online.cancel_founding(player)?;
    Ok(frames)
}

fn is_away(visit: &Visit, from: [f32; 3]) -> bool {
    has_walked_away(visit, (visit.location().0, from))
}

/// Ends the contract with an NPC once the player walks away.
pub(crate) fn close_if_away(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    match visit.contracts.travel {
        Some(open)
            if matches!(open.offer, Offer::Camps { .. } | Offer::Pegasus { .. })
                && is_away(visit, open.opened_at) =>
        {
            close(visit)
        }
        _ => Ok(Vec::new()),
    }
}
