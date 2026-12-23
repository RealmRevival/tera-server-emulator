// SPDX-License-Identifier: AGPL-3.0-only
//! Pets and partners: adopting one from its item, the companion list, summoning and dismissing.
//! The companion that is out when its owner leaves a map comes back on the next one.
//!
//! While it is out it loses energy, and leaves when none is left; food gives it back. Its
//! abilities are switches. One that loots walks to what its owner may take and takes it for the
//! owner, by the same rules as if the owner had bent down.

mod adventures;
mod care;
mod clothes;
mod growth;
mod helps;
mod looks;
pub(crate) mod raising;

use std::{f32::consts::PI, io, sync::Arc, time::Duration};

use tera_assets::constant;
use tera_database::{AdoptOutcome, Companion, Meal, MealOutcome, NewCompanion};
use tera_datacenter::{CompanionAbility, CompanionItem, CompanionTemplate, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

pub(crate) use clothes::{dress, may_dress};
pub(crate) use growth::make_room;

use crate::{
    actors,
    followers::{self, ERRAND_RANGE, Follower, FollowerKind},
    game::terrain,
    inventory,
    npcs::{GOLD_ITEM_ID, LootDrop, PLAYER_BODY, WorldNpcs, dist_sq_3d},
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

const DAY_SECONDS: i64 = 86_400;
/// `Mode` of a list the client did not ask for at login.
const WINDOW_LIST: u8 = 0;
/// A companion appears this far from its owner: both bodies side by side. The client data has
/// no body for companions, so the player's stands for both.
const SPAWN_DISTANCE: f32 = PLAYER_BODY.0 * 2.0;
/// Sides of the owner tried in turn, relative to the heading: left, right, behind, in front.
const SPAWN_SIDES: [i16; 4] = [-0x4000, 0x4000, -0x8000, 0];
/// What an ability does (`Ability@type`).
const LOOT: i32 = 3;
const LOOT_GOLD: i32 = 4;
/// How often a companion looks for loot, how long it walks to a drop at most, how long it leaves
/// one alone that it could not take, and how often its owner hears why (emulator choices).
const LOOK: Duration = Duration::from_millis(500);
const WALK: Duration = Duration::from_secs(10);
const LEAVE_ALONE: Duration = Duration::from_secs(10);
const COMPLAIN: Duration = Duration::from_secs(60);
/// How many drops it considers in one look, and how much farther than when it set out for a drop
/// this may lie from its owner (emulator choices).
const CONSIDERS: usize = 8;
const LOOT_MARGIN: f32 = 100.0;

/// What the companion that is out does. What it is stands in its actor.
#[derive(Default)]
pub(crate) struct Outing {
    /// When its time is over, for one that stays some days only.
    leaves_at: Option<Instant>,
    /// When it loses its next energy.
    tires_at: Option<Instant>,
    /// What was left of that time when the last one went. Sending it away saves no energy. A
    /// logout does: it forgets the begun minute, which is accepted, since coming back takes
    /// longer than it is worth.
    rest: Option<Duration>,
    /// When it looks for loot again.
    looks_at: Option<Instant>,
    /// When it looks after its owner and itself again.
    cares_at: Option<Instant>,
    /// What the player has chosen for that, once it was read.
    care: helps::Chosen,
    errand: Option<Errand>,
    /// Drops it could not take, and until when it leaves them alone.
    refused: Vec<(u64, Instant)>,
    complained_at: Option<Instant>,
}

/// A drop on which a companion has set its mind.
struct Errand {
    drop: u64,
    place: [f32; 3],
    gives_up: Instant,
}

impl Outing {
    /// When the companion does something by itself.
    pub fn deadline(&self) -> Option<Instant> {
        let all = [self.leaves_at, self.tires_at, self.cares_at, self.looks_at];
        all.into_iter().flatten().min()
    }

    /// Where the companion is sent.
    pub fn goal(&self) -> Option<[f32; 3]> {
        self.errand.as_ref().map(|errand| errand.place)
    }

    /// The companion has gone, for good or until its owner arrives somewhere else.
    pub fn end(&mut self) {
        let now = Instant::now();
        let rest = self.tires_at.map(|at| at.saturating_duration_since(now));
        *self = Self {
            rest: rest.or(self.rest),
            ..Default::default()
        };
    }
}

fn energy_time() -> Duration {
    Duration::from_secs_f64(constant("companion_energy_sec"))
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    match code {
        opcode::C_REQUEST_SERVANT_INFO_LIST => {
            let request = C_REQUEST_SERVANT_INFO_LIST::decode(packet)?;
            Ok(vec![list(db, &catalog, visit, request.Mode).await?])
        }
        opcode::C_REQUEST_SERVANT_ADVENTURE_LIST => {
            let request = C_REQUEST_SERVANT_ADVENTURE_LIST::decode(packet)?;
            adventures::list(db, visit, request.Login).await
        }
        opcode::C_REQUEST_SPAWN_SERVANT if visit.entered() => {
            let request = C_REQUEST_SPAWN_SERVANT::decode(packet)?;
            toggle(db, &catalog, visit, request).await
        }
        opcode::C_REQUEST_DESPAWN_SERVANT if visit.entered() => {
            C_REQUEST_DESPAWN_SERVANT::decode(packet)?;
            dismiss(db, visit).await
        }
        opcode::C_SERVANT_ABILITY if visit.entered() => {
            let request = C_SERVANT_ABILITY::decode(packet)?;
            switch(db, &catalog, visit, request).await
        }
        opcode::C_REQUEST_ACTIVE_SERVANT_ENERGY if visit.entered() => {
            C_REQUEST_ACTIVE_SERVANT_ENERGY::decode(packet)?;
            let Some(actor) = visit.companion() else {
                return Ok(Vec::new());
            };
            let answer = S_RESPONSE_ACTIVE_SERVANT_ENERGY {
                CompanionId: actor.CompanionId,
                Energy: actor.Energy,
                MaxEnergy: actor.MaxEnergy,
            };
            Ok(vec![answer.encode()?])
        }
        opcode::C_USE_SERVANT_FEED_ITEM if visit.entered() => {
            let request = C_USE_SERVANT_FEED_ITEM::decode(packet)?;
            feed(db, catalog, visit, request).await
        }
        opcode::C_CHANGE_SERVANT_NAME if visit.entered() => {
            let request = C_CHANGE_SERVANT_NAME::decode(packet)?;
            care::rename(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_SERVANT_AUTO_FEED_INFO
        | opcode::C_CONFIRM_SERVANT_AUTO_FEED_INFO
        | opcode::C_REQUEST_SERVANT_AUTO_POTION_INFO
        | opcode::C_CONFIRM_SERVANT_AUTO_POTION_INFO
            if visit.entered() =>
        {
            helps::settings(db, &catalog, visit, code, packet).await
        }
        opcode::C_DELETE_SERVANT if visit.entered() => {
            let request = C_DELETE_SERVANT::decode(packet)?;
            care::release(db, visit, request).await
        }
        opcode::C_EQUIP_SERVANT_ITEM if visit.entered() => {
            let request = C_EQUIP_SERVANT_ITEM::decode(packet)?;
            clothes::equip(db, catalog, visit, request).await
        }
        opcode::C_UNEQUIP_SERVANT_ITEM if visit.entered() => {
            let request = C_UNEQUIP_SERVANT_ITEM::decode(packet)?;
            clothes::unequip(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_SERVANT_LEAVING_FOR_ADVENTURE if visit.entered() => {
            let request = C_REQUEST_SERVANT_LEAVING_FOR_ADVENTURE::decode(packet)?;
            adventures::leave(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_SERVANT_CANCEL_ADVENTURE if visit.entered() => {
            let request = C_REQUEST_SERVANT_CANCEL_ADVENTURE::decode(packet)?;
            adventures::cancel(db, visit, request).await
        }
        opcode::C_REQUEST_SERVANT_ADVENTURE_REDUCE_TIME if visit.entered() => {
            let request = C_REQUEST_SERVANT_ADVENTURE_REDUCE_TIME::decode(packet)?;
            adventures::shorten(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_RECEIVE_SERVANT_ADVENTURE_REWARD if visit.entered() => {
            let request = C_REQUEST_RECEIVE_SERVANT_ADVENTURE_REWARD::decode(packet)?;
            adventures::fetch(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID if visit.entered() => {
            let request = C_REQUEST_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID::decode(packet)?;
            adventures::time(&catalog, request)
        }
        opcode::C_REQUEST_CHANGE_LOOKS_SERVANT if visit.entered() => {
            C_REQUEST_CHANGE_LOOKS_SERVANT::decode(packet)?;
            looks::offer(db, &catalog, visit).await
        }
        opcode::C_CHANGE_LOOKS_SERVANT if visit.entered() => {
            let request = C_CHANGE_LOOKS_SERVANT::decode(packet)?;
            looks::change(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_SERVANT_LEVEL_UP if visit.entered() => {
            let request = C_REQUEST_SERVANT_LEVEL_UP::decode(packet)?;
            growth::promote(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_SERVANT_EVOLUTION if visit.entered() => {
            let request = C_REQUEST_SERVANT_EVOLUTION::decode(packet)?;
            growth::evolve(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_SERVANT_COMPOSE if visit.entered() => {
            let request = C_REQUEST_SERVANT_COMPOSE::decode(packet)?;
            growth::combine(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_ABILITY_TRANSFER if visit.entered() => {
            let request = C_REQUEST_ABILITY_TRANSFER::decode(packet)?;
            growth::transfer(db, catalog, visit, request).await
        }
        opcode::C_DELETE_SERVANT_ABILITY if visit.entered() => {
            let request = C_DELETE_SERVANT_ABILITY::decode(packet)?;
            growth::forget(db, catalog, visit, request).await
        }
        opcode::C_CHANGE_SERVANT_CONDITIONAL_SKILL if visit.entered() => {
            let request = C_CHANGE_SERVANT_CONDITIONAL_SKILL::decode(packet)?;
            growth::change_gift(db, catalog, visit, request).await
        }
        opcode::C_PET_LEVEL_UP_ITEM_ADD_TO_LIST if visit.entered() => {
            let request = C_PET_LEVEL_UP_ITEM_ADD_TO_LIST::decode(packet)?;
            raising::add(db, catalog, visit, request).await
        }
        opcode::C_PET_LEVEL_UP_ITEM_REMOVE_FROM_LIST if visit.entered() => {
            let request = C_PET_LEVEL_UP_ITEM_REMOVE_FROM_LIST::decode(packet)?;
            raising::remove(db, catalog, visit, request).await
        }
        opcode::C_REQUEST_PET_CONSUME_EXP_ITEM if visit.entered() => {
            let request = C_REQUEST_PET_CONSUME_EXP_ITEM::decode(packet)?;
            raising::consume(db, catalog, visit, request).await
        }
        _ => Ok(Vec::new()),
    }
}

fn wire_type(template: &CompanionTemplate) -> i32 {
    i32::from(template.partner)
}

/// The name its owner gave it, or the default one, which the client looks up.
fn shown_name(companion: &Companion, template: &CompanionTemplate) -> String {
    if companion.name.is_empty() {
        template.name.clone()
    } else {
        companion.name.clone()
    }
}

/// What a companion can do.
fn own_abilities(companion: &Companion) -> Vec<i32> {
    let first = || tera_assets::companion_abilities(companion.template).to_vec();
    companion.abilities.clone().unwrap_or_else(first)
}

/// What a companion can do, and what of it is turned on.
fn abilities(catalog: &RuntimeCatalog, companion: &Companion) -> Vec<ServantAbility> {
    let own = own_abilities(companion).into_iter();
    let known = own.filter(|&id| catalog.companions.ability(id).is_some());
    known
        .map(|id| ServantAbility {
            Id: id,
            Active: companion.switches.contains(&id),
        })
        .collect()
}

/// All companions of the player. A partner that has no gift yet gets one.
async fn owned(db: Database, visit: &Visit) -> io::Result<Vec<Companion>> {
    let owner = visit.character().Id;
    with_database(db, move |store| {
        let now = store.clock().now();
        store
            .companions_with_gifts(owner, now, |one| growth::first_gifts(one.template))
            .map_err(io::Error::other)
    })
    .await
}

/// How many companions the player can keep.
async fn storage(db: Database, catalog: &RuntimeCatalog, visit: &Visit) -> io::Result<u32> {
    let owner = visit.character().Id;
    let more = with_database(db, move |store| {
        store.companion_places(owner).map_err(io::Error::other)
    });
    Ok(catalog.companions.storage + more.await?)
}

async fn list(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    mode: u8,
) -> io::Result<Vec<u8>> {
    let storage = storage(db.clone(), catalog, visit).await?;
    let owned = owned(db, visit).await?;
    let servants = owned
        .iter()
        .filter_map(|companion| {
            let template = catalog.companions.get(companion.template)?;
            Some(ServantInfo {
                Gifts: growth::shown_gifts(companion),
                Abilities: abilities(catalog, companion),
                Name: shown_name(companion, template),
                CompanionId: companion.id as u64,
                Type: wire_type(template),
                ServantId: companion.template,
                Level: companion.level,
                Exp: companion.exp,
                Energy: companion.energy,
                MaxEnergy: template.max_energy,
                Fellowship: companion.fellowship,
                ExpiresAt: companion.expires_at,
                SlotOrder: companion.slot_order,
                StyleItem: companion.clothes.map_or(0, |worn| worn.template as i32),
                StyleItemId: companion.clothes.map_or(0, |worn| worn.db_id as u64),
                ChangedLook: companion.look,
            })
        })
        .collect();
    S_REQUEST_SERVANT_INFO_LIST {
        Servants: servants,
        Mode: mode,
        Storage: storage as i32,
    }
    .encode()
}

/// Uses an item that gives a companion.
pub async fn adopt(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    item: u32,
    db_id: Option<i64>,
    gives: CompanionItem,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(template) = catalog.companions.get(gives.companion) else {
        return Ok(Vec::new());
    };
    let owner = visit.character().Id;
    let storage = storage(db.clone(), &catalog, visit).await?;
    let now = visit.clock.now();
    let new = NewCompanion {
        template: template.id,
        level: tera_assets::companion_level(template.id),
        energy: template.max_energy,
        expires_at: match gives.days {
            0 => 0,
            days => now + i64::from(days) * DAY_SECONDS,
        },
    };
    let outcome = with_database(db.clone(), move |store| {
        store
            .adopt_companion(owner, item, db_id, new, storage, now)
            .map_err(io::Error::other)
    })
    .await?;
    let id = match outcome {
        AdoptOutcome::Adopted(id) => id,
        AdoptOutcome::StorageFull => {
            return system_message("SMT_CANNOT_GET_SERVANT_FULL_STORAGE", &[]);
        }
        AdoptOutcome::NoItem => return Ok(Vec::new()),
    };
    let mut frames = vec![
        S_REGISTER_SERVANT_RESULT {
            CompanionId: id as u64,
            Type: wire_type(template),
            ServantId: template.id,
            ..Default::default()
        }
        .encode()?,
    ];
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    frames.push(list(db, &catalog, visit, WINDOW_LIST).await?);
    Ok(frames)
}

/// Naming the companion that is out dismisses it; naming another one swaps them.
async fn toggle(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    request: C_REQUEST_SPAWN_SERVANT,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.companion_id() == Some(request.CompanionId) {
        return dismiss(db, visit).await;
    }
    let owner = visit.character().Id;
    let companion = with_database(db.clone(), move |store| {
        let owned = store
            .companions(owner, store.clock().now())
            .map_err(io::Error::other)?;
        let named = owned.into_iter().find(|companion| {
            companion.id as u64 == request.CompanionId && companion.template == request.ServantId
        });
        Ok(named)
    })
    .await?;
    if companion.as_ref().is_some_and(|companion| companion.away) {
        return system_message("SMT_CANNOT_TARGET_ADVENTURING_SERVANT", &[]);
    }
    if let Some(tired) = companion.as_ref().filter(|companion| companion.energy <= 0) {
        let template = catalog.companions.get(tired.template);
        let partner = template.is_some_and(|template| template.partner);
        return system_message(
            if partner {
                "SMT_CANNOT_SPAWN_PARTNER_LACK_ENERGY"
            } else {
                "SMT_CANNOT_SPAWN_PET_LACK_ENERGY"
            },
            &[],
        );
    }
    let Some((companion, actor)) = companion.and_then(|companion| {
        let actor = actor(catalog, visit, &companion)?;
        Some((companion, actor))
    }) else {
        return Ok(Vec::new());
    };
    let frames = show(catalog, visit, &companion, actor)?;
    remember(db, owner, Some(companion.id)).await?;
    Ok(frames)
}

/// Puts `companion` beside its owner until it is dismissed or its time is over.
fn show(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    companion: &Companion,
    actor: Follower,
) -> io::Result<Vec<Vec<u8>>> {
    visit.outing.end();
    let now = Instant::now();
    visit.outing.leaves_at = (companion.expires_at > 0).then(|| {
        let left = (companion.expires_at - visit.clock.now()).max(0) as u64;
        now + Duration::from_secs(left)
    });
    visit.outing.tires_at = Some(now + visit.outing.rest.unwrap_or_else(energy_time));
    let frames = visit.set_follower(FollowerKind::Companion, Some(actor))?;
    visit.outing.looks_at = looting(catalog, visit).map(|_| now + LOOK);
    visit.outing.cares_at = helps::helps(catalog, visit).then(|| now + LOOK);
    Ok(frames)
}

/// Takes the companion from its owner's side, also when its time is over.
pub fn hide(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    visit.outing.end();
    visit.set_follower(FollowerKind::Companion, None)
}

async fn dismiss(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let frames = hide(visit)?;
    remember(db, visit.character().Id, None).await?;
    Ok(frames)
}

async fn remember(db: Database, owner: i32, companion: Option<i64>) -> io::Result<()> {
    with_database(db, move |store| {
        store
            .set_active_companion(owner, companion)
            .map_err(io::Error::other)
    })
    .await
}

/// Brings the active companion back after a login or a map change, unless its owner is dead.
pub async fn enter(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    let mut frames = let_expired_go(db.clone(), visit).await?;
    let owner = visit.character().Id;
    let active = with_database(db, move |store| {
        store
            .active_companion(owner, store.clock().now())
            .map_err(io::Error::other)
    })
    .await?;
    if let Some(companion) = active
        && let Some(actor) = actor(catalog, visit, &companion)
    {
        frames.extend(show(catalog, visit, &companion, actor)?);
    }
    Ok(frames)
}

/// Lets companions go whose time is over. What they wore comes back by mail.
async fn let_expired_go(db: Database, visit: &Visit) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let mailed = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        let gone = store.release_expired_companions(owner, now);
        gone.map_err(io::Error::other)
    })
    .await?;
    if mailed {
        Ok(vec![crate::handlers::mail::counters(db, owner).await?])
    } else {
        Ok(Vec::new())
    }
}

/// The actor of `companion` beside its owner; `None` without energy.
fn actor(catalog: &RuntimeCatalog, visit: &Visit, companion: &Companion) -> Option<Follower> {
    let template = catalog.companions.get(companion.template)?;
    let npc = catalog.combat.npc(template.npc)?;
    if companion.energy <= 0 {
        return None;
    }
    let (zone, owner) = visit.location();
    let [x, y, z] = beside(zone, owner, visit.heading());
    Some(Follower::Companion(S_REQUEST_SPAWN_SERVANT {
        Abilities: abilities(catalog, companion),
        Name: shown_name(companion, template),
        GameId: actors::next_id(),
        CompanionId: companion.id as u64,
        X: x,
        Y: y,
        Z: z,
        Heading: visit.heading(),
        Type: wire_type(template),
        ServantId: template.id,
        TemplateId: template.npc.template_id,
        HuntingZoneId: template.npc.hunting_zone_id,
        WalkSpeed: npc.walk_speed,
        RunSpeed: npc.run_speed,
        Owner: visit.game_id(),
        Energy: companion.energy,
        MaxEnergy: template.max_energy,
        Level: companion.level,
        Fellowship: if template.partner {
            companion.fellowship
        } else {
            -1
        },
        StyleItem: companion.clothes.map_or(0, |worn| worn.template as i32),
        ChangedLook: companion.look,
        ..Default::default()
    }))
}

/// Whether too little energy is left for work.
fn is_tired(actor: &S_REQUEST_SPAWN_SERVANT) -> bool {
    f64::from(actor.Energy) < f64::from(actor.MaxEnergy) * constant("companion_least_energy")
}

/// How the companion that is out loots, if it does.
fn looting<'a>(catalog: &'a RuntimeCatalog, visit: &Visit) -> Option<&'a CompanionAbility> {
    let on = visit.companion()?.Abilities.into_iter();
    let mut on = on.filter_map(|ability| {
        let known = catalog.companions.ability(ability.Id);
        known.filter(|_| ability.Active)
    });
    on.find(|ability| [LOOT, LOOT_GOLD].contains(&ability.work))
}

/// Turns an ability of the companion that is out on or off.
async fn switch(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    request: C_SERVANT_ABILITY,
) -> io::Result<Vec<Vec<u8>>> {
    let actor = visit.companion();
    let Some(actor) = actor.filter(|actor| actor.GameId == request.GameId) else {
        return Ok(Vec::new());
    };
    let known = catalog.companions.ability(request.Ability);
    let own = actor.Abilities.iter().find(|own| own.Id == request.Ability);
    let (Some(ability), Some(own)) = (known.filter(|ability| ability.switch), own) else {
        return Ok(Vec::new());
    };
    let turn_on = !own.Active;
    if turn_on && ![LOOT, LOOT_GOLD].contains(&ability.work) && !helps::is_help(ability.work) {
        return system_message("SMT_PET_CANT_ACTION_ORDER", &[]);
    }
    if turn_on && is_tired(&actor) {
        return system_message("SMT_PET_CANT_ACTION_NO_ENERGY", &[]);
    }
    let mut abilities = actor.Abilities;
    for other in &mut abilities {
        let kind = catalog.companions.ability(other.Id).map(|known| known.kind);
        if other.Id == ability.id {
            other.Active = turn_on;
        } else if turn_on && ability.kind != 0 && kind == Some(ability.kind) {
            other.Active = false;
        }
    }
    let on = abilities.iter().filter(|ability| ability.Active);
    let on: Vec<i32> = on.map(|ability| ability.Id).collect();
    if on.len() > constant("companion_switches") as usize {
        return system_message("SMT_CANT_ACTIVE_SERVANT_ABILITY", &[]);
    }
    let (owner, id) = (visit.character().Id, actor.CompanionId as i64);
    with_database(db, move |store| {
        let set = store.set_companion_switches(owner, id, &on);
        set.map_err(io::Error::other)
    })
    .await?;
    let answer = S_SERVANT_ABILITY {
        Abilities: abilities.clone(),
        GameId: actor.GameId,
    };
    visit.change_companion(|actor| actor.Abilities = abilities);
    call_back(visit);
    visit.outing.looks_at = looting(catalog, visit).map(|_| Instant::now());
    visit.outing.cares_at = helps::helps(catalog, visit).then(Instant::now);
    Ok(vec![answer.encode()?])
}

/// Does what the companion does by itself when its time has come.
pub(crate) async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let now = Instant::now();
    let due = |at: Option<Instant>| at.is_some_and(|at| at <= now);
    if due(visit.outing.leaves_at) {
        let mut frames = hide(visit)?;
        frames.extend(let_expired_go(db, visit).await?);
        Ok(frames)
    } else if due(visit.outing.tires_at) {
        tire(db, visit).await
    } else if due(visit.outing.cares_at) {
        helps::help(db, catalog, visit).await
    } else if due(visit.outing.looks_at) {
        look(db, catalog, npcs, visit).await
    } else {
        Ok(Vec::new())
    }
}

/// Tells the owner the energy of the companion that is out, and everybody who meets it later.
fn set_energy(visit: &Visit, actor: &S_REQUEST_SPAWN_SERVANT, energy: i32) -> io::Result<Vec<u8>> {
    visit.change_companion(|actor| actor.Energy = energy);
    S_CHANGE_SERVANT_ENERGY {
        GameId: actor.GameId,
        CompanionId: actor.CompanionId,
        Energy: energy,
        ..Default::default()
    }
    .encode()
}

/// The companion loses energy. Without any it leaves.
async fn tire(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(actor) = visit.companion() else {
        visit.outing.end();
        return Ok(Vec::new());
    };
    visit.outing.tires_at = Some(Instant::now() + energy_time());
    let (owner, id) = (visit.character().Id, actor.CompanionId as i64);
    let left = with_database(db.clone(), move |store| {
        let left = store.tire_companion(owner, id);
        left.map_err(io::Error::other)
    });
    let left = left.await?;
    let mut frames = vec![set_energy(visit, &actor, left)?];
    if left == 0 {
        let message = if actor.Type == 1 {
            "SMT_DESPAWN_PARTNER_LACK_ENERGY"
        } else {
            "SMT_DESPAWN_PET_LACK_ENERGY"
        };
        frames.extend(system_message(message, &[("ServantName", &actor.Name)])?);
        frames.extend(dismiss(db, visit).await?);
    }
    Ok(frames)
}

/// The companion gives up what it was after, and goes to its owner. Returns the drop.
fn call_back(visit: &mut Visit) -> Option<u64> {
    let errand = visit.outing.errand.take()?;
    visit.follower_tick = Some(followers::next_tick());
    Some(errand.drop)
}

/// Looks for loot, or takes what the companion has reached.
async fn look(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let now = Instant::now();
    let (Some(actor), Some(ability)) = (visit.companion(), looting(&catalog, visit)) else {
        visit.outing.looks_at = None;
        return Ok(Vec::new());
    };
    visit.outing.looks_at = Some(now + LOOK);
    if visit.vitals().hp <= 0 || visit.airborne() || is_tired(&actor) {
        call_back(visit);
        return Ok(Vec::new());
    }
    visit.outing.refused.retain(|&(_, until)| until > now);
    let (space, mut here) = (visit.world_space(), [actor.X, actor.Y, actor.Z]);
    let (zone, stands) = visit.location();
    let range = constant("companion_loot_range") as f32;
    if let Some(errand) = &visit.outing.errand {
        let (drop, waits) = (errand.drop, now < errand.gives_up);
        let near = |a, b, most: f32| dist_sq_3d(a, b) <= most.powi(2);
        let place = npcs.lock().drop_place(space, drop);
        // The owner may have gone on meanwhile.
        let place = place.filter(|&place| near(place, stands, range + LOOT_MARGIN));
        if place.is_some_and(|place| near(here, place, ERRAND_RANGE + 1.0)) {
            call_back(visit);
            return take(db, catalog, npcs, visit, drop, here).await;
        }
        if place.is_some() && waits {
            return Ok(Vec::new());
        }
        call_back(visit);
        visit.outing.refused.push((drop, now + LEAVE_ALONE));
    }
    let walks = |from, to| terrain::walk_reachable(zone, from, to, true).reached;
    let gold_only = ability.work == LOOT_GOLD;
    let mut frames = Vec::new();
    for _ in 0..CONSIDERS {
        let refused = &visit.outing.refused;
        let wanted = |drop: &LootDrop| {
            (!gold_only || drop.item_id == GOLD_ITEM_ID)
                // A mote would work on the owner at once, who may want it later or for a friend.
                && catalog.items.pickup_effect(drop.item_id).is_none()
                && refused.iter().all(|&(id, _)| id != drop.game_id)
        };
        let owner = (visit.character().Id, stands, range);
        let found = npcs.lock().nearest_drop(space, owner, here, wanted);
        let Some((drop, place)) = found else {
            break;
        };
        // It brings what its owner could get, and nothing from behind a wall. It follows its
        // owner through walls itself, and starts from the owner's side then.
        let mut reaches = walks(stands, place);
        if reaches && !(walks(stands, here) && walks(here, place)) {
            here = beside(zone, stands, visit.heading());
            frames.extend(visit.put_companion(here)?);
            reaches = walks(here, place);
        }
        if reaches {
            visit.outing.errand = Some(Errand {
                drop,
                place,
                gives_up: now + WALK,
            });
            visit.follower_tick = Some(followers::next_tick());
            break;
        }
        visit.outing.refused.push((drop, now + LEAVE_ALONE));
    }
    Ok(frames)
}

/// Takes a drop for the owner. What the owner cannot have stays there, and the companion leaves
/// it alone for a while; the owner hears the reason only now and then.
async fn take(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    drop: u64,
    here: [f32; 3],
) -> io::Result<Vec<Vec<u8>>> {
    let space = visit.world_space();
    let taken = crate::combat::loot::pick_up(db, catalog, npcs.clone(), visit, drop, here);
    let mut frames = taken.await?;
    // On to the next one, or back to the owner. This one it leaves alone, whatever came of it: a
    // member of the party whose turn it was may put it back later.
    let now = Instant::now();
    visit.outing.looks_at = Some(now);
    visit.outing.refused.push((drop, now + LEAVE_ALONE));
    let stays = npcs.lock().drop_place(space, drop).is_some();
    if stays {
        let outing = &mut visit.outing;
        let quiet = |at: Instant| now.duration_since(at) < COMPLAIN;
        if outing.complained_at.is_some_and(quiet) {
            frames.clear();
        } else {
            outing.complained_at = Some(now);
        }
    }
    Ok(frames)
}

/// Gives a companion food or a present, whether it is out or not.
async fn feed(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_USE_SERVANT_FEED_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let (Ok(item), Ok(amount)) = (u32::try_from(request.Item), u32::try_from(request.Amount))
    else {
        return Ok(Vec::new());
    };
    let (owner, id) = (visit.character().Id, request.CompanionId as i64);
    // Any stack of the food may be eaten.
    let stack = StackRef::new(0, item);
    if visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let rules = catalog.clone();
    let fed = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        let owned = store.companions(owner, now).map_err(io::Error::other)?;
        let Some(eater) = owned.into_iter().find(|companion| companion.id == id) else {
            return Ok(None);
        };
        let all = &rules.companions;
        let template = all.get(eater.template);
        let food = template.and_then(|template| all.food(item, template.partner));
        let (Some(template), Some(food)) = (template, food) else {
            return Ok(None);
        };
        let meal = Meal {
            item,
            amount,
            energy: food.energy,
            experience: tera_assets::companion_food_experience(item),
            max_energy: template.max_energy,
            max_level: template.max_level,
            levels: &all.levels,
        };
        let outcome = store.feed_companion(owner, id, meal, now);
        Ok(Some((eater, outcome.map_err(io::Error::other)?)))
    });
    let Some((before, outcome)) = fed.await? else {
        return Ok(Vec::new());
    };
    let Some(template) = catalog.companions.get(before.template) else {
        return Ok(Vec::new());
    };
    let (full, used) = if template.partner {
        (
            "SMT_CANNOT_USE_PARTNER_PRESENT_FULL",
            "SMT_USE_PARTNER_PRESENT",
        )
    } else {
        ("SMT_CANNOT_USE_PET_FEED_FULL", "SMT_USE_PET_FEED")
    };
    let eater = match outcome {
        MealOutcome::Eaten(eater) => eater,
        MealOutcome::Full => return system_message(full, &[]),
        MealOutcome::Away => return system_message("SMT_CANNOT_TARGET_ADVENTURING_SERVANT", &[]),
        MealOutcome::Nothing => return Ok(Vec::new()),
    };
    let name = shown_name(&eater, template);
    let gained = (eater.energy - before.energy).to_string();
    let item = format!("@item:{item}");
    let mut frames = system_message(
        used,
        &[
            ("itemName", &item),
            ("ServantName", &name),
            ("Num", &gained),
        ],
    )?;
    if eater.level > before.level {
        let level = eater.level.to_string();
        let words = [("ServantName", name.as_str()), ("level", level.as_str())];
        frames.extend(system_message("SMT_PET_LEVELUP", &words)?);
    }
    let out = visit.companion();
    if let Some(actor) = out.filter(|actor| actor.CompanionId == request.CompanionId) {
        visit.change_companion(|actor| actor.Level = eater.level);
        frames.push(set_energy(visit, &actor, eater.energy)?);
    }
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    frames.push(list(db, &catalog, visit, WINDOW_LIST).await?);
    Ok(frames)
}

/// The first side of the owner with open ground, else the owner's own place.
fn beside(zone: i32, owner: [f32; 3], heading: i16) -> [f32; 3] {
    SPAWN_SIDES
        .iter()
        .find_map(|&side| {
            let angle = f32::from(heading.wrapping_add(side)) * (PI / 32_768.0);
            let place = [
                owner[0] + angle.cos() * SPAWN_DISTANCE,
                owner[1] + angle.sin() * SPAWN_DISTANCE,
                owner[2],
            ];
            let walk = terrain::walk_reachable(zone, owner, place, true);
            walk.reached.then_some(walk.end)
        })
        .unwrap_or(owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The client reads both packets at fixed offsets.
    #[test]
    fn spawn_and_list_fields_sit_where_the_client_reads_them() {
        let int =
            |frame: &[u8], at: usize| i32::from_le_bytes(frame[at..at + 4].try_into().unwrap());
        let spawn = S_REQUEST_SPAWN_SERVANT {
            ServantId: 84,
            TemplateId: 80_011_000,
            HuntingZoneId: 1023,
            RunSpeed: 280,
            Owner: 7,
            Energy: 90,
            Level: 3,
            ..Default::default()
        }
        .encode()
        .unwrap();
        assert_eq!(spawn.len(), 98 + 2);
        assert_eq!((int(&spawn, 48), int(&spawn, 52)), (84, 80_011_000));
        assert_eq!((spawn[56], spawn[57]), (0xff, 0x03));
        assert_eq!(int(&spawn, 60) as i16, 280);
        assert_eq!((int(&spawn, 62), int(&spawn, 70)), (7, 90));
        assert_eq!((int(&spawn, 82), int(&spawn, 86)), (3, -1));

        let entry = ServantInfo {
            Gifts: vec![ServantGift::default(); 3],
            CompanionId: 5,
            ServantId: 84,
            ExpiresAt: 6,
            ..Default::default()
        };
        let list = S_REQUEST_SERVANT_INFO_LIST {
            Servants: vec![entry],
            Mode: 1,
            Storage: 10,
        }
        .encode()
        .unwrap();
        assert_eq!((list[8], int(&list, 9)), (1, 10));
        // One entry of 78 bytes, its empty name and three gifts of 9 bytes.
        assert_eq!(list.len(), 13 + 78 + 2 + 3 * 9);
        let at = 13;
        assert_eq!((int(&list, at + 14), int(&list, at + 26)), (5, 84));
        assert_eq!((int(&list, at + 50), int(&list, at + 58)), (6, -1));
    }

    #[test]
    fn a_companion_appears_at_its_owners_left_side() {
        // Heading 0 looks along +x; the first side tried is a quarter turn less.
        let [x, y, z] = beside(1, [100.0, 200.0, 30.0], 0);
        assert!((x - 100.0).abs() < 0.01, "{x}");
        assert!((y - (200.0 - SPAWN_DISTANCE)).abs() < 0.01, "{y}");
        assert_eq!(z, 30.0);
    }
}
