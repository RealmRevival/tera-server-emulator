// SPDX-License-Identifier: AGPL-3.0-only
//! Vouchers for a new appearance, gender or race. The character leaves the world for the screen
//! that makes characters, and comes back when the player has decided. While the screen is open the
//! character is like one that nobody plays: a lost connection changes nothing, and the voucher
//! goes in the same transaction as the change.

use std::time::Duration;

use tera_database::{BodyOutcome, NewLook, Voucher};
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use super::*;
use crate::{persistence::with_database, social::system_message};

/// How long the player can still think better of it, as before leaving for the character list
/// (emulator choice; the client counts down from the number it gets).
const WAIT_S: i32 = 10;

/// What a voucher lets the player choose. The client knows the kinds by these numbers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    Race = 1,
    Gender = 2,
    Appearance = 3,
}

/// The change that begins at `at`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Waiting {
    kind: Kind,
    offer: Offer,
    pub at: Instant,
}

/// The change under way of a character that is out of the world for it.
pub(crate) struct Makeover {
    pub character: i32,
    kind: Kind,
    voucher: Voucher,
    before: LobbyEntry,
}

/// Why nobody may change now. The client refuses the first two itself.
fn refusal(catalog: &RuntimeCatalog, visit: &Visit) -> Option<&'static str> {
    let zone = visit.location().0;
    if catalog.items.is_battlefield(zone) {
        Some("SMT_GMEVENT_CANNOT_USE_ITEM_IN_STADIUM")
    } else if visit.world_space().is_dungeon() {
        Some("SMT_CANNOT_USE_ITEM_IN_DUNGEON")
    } else if visit.combat.in_combat() || visit.vitals().hp <= 0 || visit.flying() {
        Some("SMT_CANT_USE_ITEM_NOW")
    } else {
        None
    }
}

/// Whether characters of this class exist in another race or gender than theirs.
fn has_choice(catalog: &RuntimeCatalog, kind: Kind, now: &LobbyEntry) -> bool {
    let looks = catalog.items.looks();
    let mut bodies = (0..6).flat_map(|race| (0..2).map(move |gender| (race, gender)));
    bodies.any(|(race, gender)| {
        allowed(kind, now, (race, gender))
            && (race, gender) != (now.Race, now.Gender)
            && looks.exists((race, gender, now.Class))
    })
}

/// Whether the voucher lets `now` become somebody of this race and gender.
fn allowed(kind: Kind, now: &LobbyEntry, (race, gender): (i32, i32)) -> bool {
    match kind {
        // Popori and elin are the genders of one race for the client, but not for the players.
        Kind::Gender => race == now.Race && (race != POPORI || gender == now.Gender),
        Kind::Appearance => (race, gender) == (now.Race, now.Gender),
        Kind::Race => true,
    }
}

const POPORI: i32 = 4;

pub(super) async fn open(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    kind: Kind,
    offer: Offer,
) -> io::Result<Vec<Vec<u8>>> {
    if let Some(message) = refusal(catalog, visit) {
        return system_message(message, &[]);
    }
    if kind != Kind::Appearance && !has_choice(catalog, kind, visit.character()) {
        let message = match kind {
            Kind::Race => "SMT_CANNOT_USE_CHANGE_RACE_ITEM",
            _ => "SMT_CANNOT_USE_CHANGE_GENDER_ITEM",
        };
        let name = format!("@item:{}", offer.item);
        return system_message(message, &[("ItemName", &name)]);
    }
    if visit.contracts.makeover.is_some() || !holds(db, visit, offer).await? {
        return Ok(Vec::new());
    }
    visit.contracts.makeover = Some(Waiting {
        kind,
        offer,
        at: Instant::now() + Duration::from_secs(WAIT_S as u64),
    });
    let countdown = S_PREPARE_CHANGE_USER_APPEARANCE {
        Kind: kind as i32,
        Seconds: WAIT_S,
    };
    Ok(vec![countdown.encode()?])
}

pub(crate) fn cancel(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let waited = visit.contracts.makeover.take();
    let answer = waited.map(|_| S_CANCEL_PREPARE_CHANGE_USER_APPEARANCE {}.encode());
    answer.into_iter().collect()
}

/// The countdown is over. Returns the change under way and what opens the screen, or tells why
/// nothing comes of it. With a change the character has to leave the world.
pub(crate) async fn begin(
    ctx: &ServerContext,
    visit: &mut Visit,
) -> io::Result<(Option<Makeover>, Vec<Vec<u8>>)> {
    let Some(waited) = visit.contracts.makeover else {
        return Ok((None, Vec::new()));
    };
    let refused = refusal(&ctx.catalog, visit);
    if refused.is_some() || !holds(ctx.db.clone(), visit, waited.offer).await? {
        let mut frames = cancel(visit)?;
        let message = refused.unwrap_or("SMT_CANT_USE_ITEM_NOW");
        frames.extend(system_message(message, &[])?);
        return Ok((None, frames));
    }
    visit.contracts.makeover = None;
    let now = visit.character().clone();
    let (mut gear, mut dyes) = ([0; 40], [0; 40]);
    gear.copy_from_slice(&now.Equipment[..40]);
    dyes.copy_from_slice(&now.Dyes[..40]);
    let start = S_START_CHANGE_USER_APPEARANCE {
        Details: now.Details.clone(),
        Shape: now.Shape.clone(),
        Kind: waited.kind as i32,
        PlayerId: now.Id,
        Gender: now.Gender,
        Race: now.Race,
        Class: now.Class,
        Equipment: gear,
        Appearance: now.Appearance,
        Dyes: dyes,
        WeaponEnchant: now.WeaponEnchant,
        Appearance2: now.Appearance2,
    };
    let makeover = Makeover {
        character: now.Id,
        kind: waited.kind,
        voucher: Voucher {
            item: waited.offer.item,
            instance: waited.offer.instance,
        },
        before: now,
    };
    Ok((Some(makeover), vec![start.encode()?]))
}

/// Carries out what the player has decided. The character enters the world after it either way.
pub(crate) async fn finish(
    ctx: &ServerContext,
    makeover: Makeover,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let changed = code == opcode::C_COMMIT_CHANGE_USER_APPEARANCE
        && change(
            ctx,
            &makeover,
            C_COMMIT_CHANGE_USER_APPEARANCE::decode(packet)?,
        )
        .await?;
    let end = S_END_CHANGE_USER_APPEARANCE {
        Changed: changed,
        Restart: false,
    };
    let mut frames = vec![end.encode()?];
    let message = if changed {
        "SMT_CHANGE_APPEARANCE_SUCCESS"
    } else {
        "SMT_CHANGE_APPEARANCE_FAIL"
    };
    frames.extend(system_message(message, &[])?);
    Ok(frames)
}

async fn change(
    ctx: &ServerContext,
    makeover: &Makeover,
    request: C_COMMIT_CHANGE_USER_APPEARANCE,
) -> io::Result<bool> {
    let now = &makeover.before;
    let body = (request.Race, request.Gender);
    let looks = ctx.catalog.items.looks();
    let kept = (body == (now.Race, now.Gender)).then_some(now.Appearance);
    if request.Class != now.Class
        || !allowed(makeover.kind, now, body)
        || !looks.exists((request.Race, request.Gender, now.Class))
        || !looks.is_face(body, request.Appearance, kept)
        || !crate::handlers::lobby::is_body(&request.Details, &request.Shape)
    {
        return Ok(false);
    }
    let look = NewLook {
        gender: request.Gender,
        race: request.Race,
        appearance: request.Appearance,
        details: request.Details,
        shape: request.Shape,
        appearance2: request.Appearance2,
    };
    let (owner, voucher, class) = (makeover.character, makeover.voucher, now.Class);
    let catalog = Arc::clone(&ctx.catalog);
    let outcome = with_database(ctx.db.clone(), move |store| {
        let wears = |item: u32| {
            let wearers = catalog.items.wearers(item);
            wearers.fits_race(look.race) && wearers.fits_gender(look.gender)
        };
        let knows = |skill: u64| catalog.skill_fits((class, look.race, look.gender), skill);
        store
            .change_character_look(owner, voucher, &look, wears, knows)
            .map_err(io::Error::other)
    });
    Ok(outcome.await? == BodyOutcome::Changed)
}
