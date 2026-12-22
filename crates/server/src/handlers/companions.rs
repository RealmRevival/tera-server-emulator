// SPDX-License-Identifier: AGPL-3.0-only
//! Pets and partners: adopting one from its item, the companion list, summoning and dismissing.
//! The companion that is out when its owner leaves a map comes back on the next one.
//! Energy never drops: what the historical server does once it is used up is not known.

use std::{f32::consts::PI, io, sync::Arc, time::Duration};

use tera_database::{AdoptOutcome, Companion, NewCompanion};
use tera_datacenter::{CompanionItem, CompanionTemplate, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    achievements::unix_seconds,
    actors,
    followers::{Follower, FollowerKind},
    game::terrain,
    inventory,
    npcs::PLAYER_BODY,
    persistence::{Database, with_database},
    world::Visit,
};

const DAY_SECONDS: i64 = 86_400;
/// `Mode` of a list the client did not ask for at login.
const WINDOW_LIST: u8 = 0;
/// A companion appears this far from its owner: both bodies side by side. The client data has
/// no body for companions, so the player's stands for both.
const SPAWN_DISTANCE: f32 = PLAYER_BODY.0 * 2.0;
/// Sides of the owner tried in turn, relative to the heading: left, right, behind, in front.
const SPAWN_SIDES: [i16; 4] = [-0x4000, 0x4000, -0x8000, 0];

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
        opcode::C_REQUEST_SPAWN_SERVANT if visit.entered() => {
            let request = C_REQUEST_SPAWN_SERVANT::decode(packet)?;
            toggle(db, &catalog, visit, request).await
        }
        opcode::C_REQUEST_DESPAWN_SERVANT if visit.entered() => {
            C_REQUEST_DESPAWN_SERVANT::decode(packet)?;
            dismiss(db, visit).await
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

async fn list(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    mode: u8,
) -> io::Result<Vec<u8>> {
    let owner = visit.character().Id;
    let owned = with_database(db, move |store| {
        store
            .companions(owner, unix_seconds())
            .map_err(io::Error::other)
    })
    .await?;
    let servants = owned
        .iter()
        .filter_map(|companion| {
            let template = catalog.companions.get(companion.template)?;
            Some(ServantInfo {
                // Three gift places, all of them empty.
                Gifts: vec![ServantGift::default(); 3],
                Abilities: Vec::new(),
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
                ..Default::default()
            })
        })
        .collect();
    S_REQUEST_SERVANT_INFO_LIST {
        Servants: servants,
        Mode: mode,
        Storage: catalog.companions.storage as i32,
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
    let storage = catalog.companions.storage;
    let now = unix_seconds();
    let new = NewCompanion {
        template: template.id,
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
            return crate::social::system_message("SMT_CANNOT_GET_SERVANT_FULL_STORAGE", &[]);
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
            .companions(owner, unix_seconds())
            .map_err(io::Error::other)?;
        let named = owned.into_iter().find(|companion| {
            companion.id as u64 == request.CompanionId && companion.template == request.ServantId
        });
        Ok(named)
    })
    .await?;
    let Some((companion, actor)) = companion.and_then(|companion| {
        let actor = actor(catalog, visit, &companion)?;
        Some((companion, actor))
    }) else {
        return Ok(Vec::new());
    };
    let frames = show(visit, &companion, actor)?;
    remember(db, owner, Some(companion.id)).await?;
    Ok(frames)
}

/// Puts `companion` beside its owner until it is dismissed or its time is over.
fn show(visit: &mut Visit, companion: &Companion, actor: Follower) -> io::Result<Vec<Vec<u8>>> {
    visit.companion_leaves_at = (companion.expires_at > 0).then(|| {
        let left = (companion.expires_at - unix_seconds()).max(0) as u64;
        Instant::now() + Duration::from_secs(left)
    });
    visit.set_follower(FollowerKind::Companion, Some(actor))
}

/// Takes the companion from its owner's side, also when its time is over.
pub fn hide(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    visit.companion_leaves_at = None;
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
    let owner = visit.character().Id;
    let active = with_database(db, move |store| {
        store
            .active_companion(owner, unix_seconds())
            .map_err(io::Error::other)
    })
    .await?;
    let Some(companion) = active else {
        return Ok(Vec::new());
    };
    match actor(catalog, visit, &companion) {
        Some(actor) => show(visit, &companion, actor),
        None => Ok(Vec::new()),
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
        ..Default::default()
    }))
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
