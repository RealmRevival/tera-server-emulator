// SPDX-License-Identifier: AGPL-3.0-only
//! Player teleports: the saved position list (`C_ADD_TELEPORT_TO_POS_LIST`,
//! `C_TELEPORT_TO_POS`) and teleport offers a player accepts or declines (`S_ASK_TELEPORT`,
//! `C_REPLY_TELEPORT`), such as the GM party summon (`summonParty`). Layouts follow tera-data.

use std::io;

use tera_database::{Fare, SavedPosition};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::{Duration, Instant};

use crate::{
    handlers::travel::confined,
    online::WorkEvent,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Saved positions a character keeps (`WorldData/BookmarkTeleport@maxTeleportPosCount`).
const POSITION_LIMIT: usize = 15;
/// How long a teleport offer waits for an answer.
const OFFER_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the offer of Summon: Group waits, by the text of the skill.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// A teleport another player or a GM offered this player.
pub struct TeleportOffer {
    pub zone: i32,
    pub xyz: [f32; 3],
    pub heading: i16,
    pub expires: Instant,
    /// The master of its guild called: it only goes from where guild skills reach it.
    pub by_guild: bool,
}

pub async fn dispatch(
    db: Database,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    match code {
        opcode::C_ADD_TELEPORT_TO_POS_LIST => {
            let request = C_ADD_TELEPORT_TO_POS_LIST::decode(packet)?;
            let (zone, xyz) = visit.location();
            if is_unsaved(visit, zone) {
                return system_message("SMT_TELEPORT_CANNOT_ADD_IN_COMBAT_OR_PEGASUS", &[]);
            }
            let name = request.Name.trim().chars().take(32).collect::<String>();
            let position = SavedPosition { zone, xyz, name };
            let added = with_database(db.clone(), move |store| {
                store
                    .add_teleport_position(owner, &position, POSITION_LIMIT)
                    .map_err(io::Error::other)
            })
            .await?;
            if !added {
                return system_message("SMT_TELEPORT_NO_MORE_TELEPORT_POSITION", &[]);
            }
            Ok(vec![position_list(db, owner).await?])
        }
        opcode::C_RENAME_TELEPORT_TO_POS_LIST => {
            let request = C_RENAME_TELEPORT_TO_POS_LIST::decode(packet)?;
            let name = request.Name.trim().chars().take(32).collect::<String>();
            if !name.is_empty() {
                with_database(db.clone(), move |store| {
                    store
                        .rename_teleport_position(owner, request.Index, &name)
                        .map_err(io::Error::other)
                })
                .await?;
            }
            Ok(vec![position_list(db, owner).await?])
        }
        opcode::C_DELETE_TELEPORT_TO_POS_LIST => {
            let index = C_DELETE_TELEPORT_TO_POS_LIST::decode(packet)?.Index;
            with_database(db.clone(), move |store| {
                store
                    .delete_teleport_position(owner, index)
                    .map_err(io::Error::other)
            })
            .await?;
            Ok(vec![position_list(db, owner).await?])
        }
        opcode::C_TELEPORT_TO_POS => {
            let index = C_TELEPORT_TO_POS::decode(packet)?.Index;
            let positions = with_database(db.clone(), move |store| {
                store.teleport_positions(owner).map_err(io::Error::other)
            })
            .await?;
            let Some(target) = usize::try_from(index)
                .ok()
                .and_then(|index| positions.get(index).cloned())
            else {
                return Ok(Vec::new());
            };
            if visit.vitals().hp <= 0 || visit.airborne() {
                return Ok(Vec::new());
            }
            // Older servers saved places in dungeons, too.
            if is_unsaved(visit, target.zone)
                || target.zone != visit.location().0 && confined(db.clone(), visit).await?
            {
                return system_message("SMT_TOWN_TELEPORT_CANT_USE", &[]);
            }
            travel(db, visit, target.zone, target.xyz, visit.heading()).await
        }
        opcode::C_REPLY_TELEPORT => {
            let accept = C_REPLY_TELEPORT::decode(packet)?.Accept != 0;
            let Some(offer) = visit.teleport_offer.take() else {
                return Ok(Vec::new());
            };
            if !accept
                || Instant::now() > offer.expires
                || visit.vitals().hp <= 0
                || visit.airborne()
            {
                return Ok(Vec::new());
            }
            let called = offer.by_guild;
            if called && !crate::handlers::guild::skills::may_be_summoned(visit)
                || offer.zone != visit.location().0 && confined(db.clone(), visit).await?
            {
                return system_message("SMT_TOWN_TELEPORT_CANT_USE", &[]);
            }
            travel(db, visit, offer.zone, offer.xyz, offer.heading).await
        }
        _ => Ok(Vec::new()),
    }
}

/// Whether nobody saves a place on the continent `zone`: a dungeon or battleground, or another
/// map of which everybody has a copy. It would lead past everything in a new copy.
fn is_unsaved(visit: &Visit, zone: i32) -> bool {
    let fought = |zone| {
        tera_assets::battlegrounds()
            .iter()
            .any(|field| field.continent == zone)
    };
    tera_assets::dungeon_place(zone).is_some() || visit.is_copied(zone) || fought(zone)
}

/// The saved position list, sent after every change and on request.
pub async fn position_list(db: Database, owner: i32) -> io::Result<Vec<u8>> {
    let positions = with_database(db, move |store| {
        store.teleport_positions(owner).map_err(io::Error::other)
    })
    .await?;
    S_LOAD_TELEPORT_TO_POS_LIST {
        Locations: positions
            .into_iter()
            .map(|position| TeleportPosition {
                Zone: position.zone,
                X: position.xyz[0],
                Y: position.xyz[1],
                Z: position.xyz[2],
                Name: position.name,
                ..Default::default()
            })
            .collect(),
    }
    .encode()
}

/// Offers this player a teleport and asks them (`S_ASK_TELEPORT`).
pub fn offer(visit: &mut Visit, from: &str, offer: TeleportOffer) -> io::Result<Vec<Vec<u8>>> {
    let timeout = offer.expires.saturating_duration_since(Instant::now());
    visit.teleport_offer = Some(offer);
    Ok(vec![
        S_ASK_TELEPORT {
            Timeout: timeout.as_secs() as u32,
            Name: from.to_owned(),
        }
        .encode()?,
    ])
}

/// Offers every other party member a teleport to this player (`summonParty`); returns how
/// many were asked.
pub fn summon_party(visit: &Visit) -> usize {
    let (zone, xyz) = visit.location();
    visit
        .party_member_names()
        .iter()
        .filter(|name| {
            visit.send_to_player_named(
                name,
                WorkEvent::TeleportOffer {
                    from: visit.character().Name.clone(),
                    zone,
                    xyz,
                    heading: visit.heading(),
                    timeout: OFFER_TIMEOUT,
                },
            )
        })
        .count()
}

/// Offers the party members on the map of this player a teleport to it (Summon: Group). Those
/// elsewhere are not asked.
pub fn call_party(visit: &Visit) {
    let (zone, xyz) = visit.location();
    let id = visit.character().Id;
    let members = visit.party_member_names();
    let online = visit.online().lock();
    let Some(caller) = online.players.get(&id) else {
        return;
    };
    for player in online.players.values() {
        let asked = player.id != id
            && player.hp > 0
            && !player.flying
            && player.soaring.is_none()
            && online.same_space(caller, player)
            && members.contains(&player.name);
        if asked {
            let _ = player.work_mailbox.try_send(WorkEvent::TeleportOffer {
                from: visit.character().Name.clone(),
                zone,
                xyz,
                heading: visit.heading(),
                timeout: CALL_TIMEOUT,
            });
        }
    }
}

pub fn offer_from_event(
    visit: &mut Visit,
    from: &str,
    (zone, xyz, heading): (i32, [f32; 3], i16),
    timeout: Duration,
) -> io::Result<Vec<Vec<u8>>> {
    offer(
        visit,
        from,
        TeleportOffer {
            zone,
            xyz,
            heading,
            expires: Instant::now() + timeout,
            by_guild: false,
        },
    )
}

/// Asks a member of a guild whether it follows the call of the guild master, if it can.
pub(crate) fn offer_from_guild(
    visit: &mut Visit,
    from: &str,
    zone: i32,
    xyz: [f32; 3],
    heading: i16,
) -> io::Result<Vec<Vec<u8>>> {
    if !crate::handlers::guild::skills::may_be_summoned(visit) {
        return Ok(Vec::new());
    }
    let call = TeleportOffer {
        zone,
        xyz,
        heading,
        expires: Instant::now() + OFFER_TIMEOUT,
        by_guild: true,
    };
    offer(visit, from, call)
}

/// Saves and loads the destination.
pub async fn travel(
    db: Database,
    visit: &mut Visit,
    zone: i32,
    xyz: [f32; 3],
    heading: i16,
) -> io::Result<Vec<Vec<u8>>> {
    if zone == visit.location().0 && visit.is_stranger_here() {
        return crate::dungeons::leave(db, visit).await;
    }
    let owner = visit.character().Id;
    with_database(db, move |store| {
        store
            .save_location(owner, zone, xyz, heading)
            .map_err(io::Error::other)
    })
    .await?;
    visit.teleport_to(zone, xyz, heading)
}

/// [`travel`] for one of `fares`, taken together with saving the destination. `None` when the
/// player can pay none of them: nothing is taken then, and the player stays.
pub async fn travel_for(
    db: Database,
    visit: &mut Visit,
    (zone, xyz): (i32, [f32; 3]),
    heading: i16,
    fares: Vec<Fare>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let owner = visit.character().Id;
    let paid = with_database(db, move |store| {
        store
            .depart(owner, (zone, xyz), heading, &fares)
            .map_err(io::Error::other)
    })
    .await?;
    paid.then(|| visit.teleport_to(zone, xyz, heading))
        .transpose()
}
