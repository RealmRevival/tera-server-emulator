// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    handlers::{guild, text},
    online::Players,
    party::Parties,
    persistence::{Database, with_database},
};
use std::{io, sync::Arc};
use tera_database::{Container, Store};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{frame, invalid, opcode, packets::*, wire::Packet};
/// Characters below this level are deleted at once, the others after some hours, in which their
/// owner can take it back.
fn deletion_level() -> i32 {
    tera_assets::constant("deletion_level") as i32
}

fn deletion_hours() -> i32 {
    tera_assets::constant("deletion_hours") as i32
}

/// Deletes a character for good.
fn delete(
    db: &mut Store,
    (players, parties): (&Players, &Parties),
    catalog: &RuntimeCatalog,
    account: &str,
    id: i32,
) -> io::Result<bool> {
    let left = match db.guild_of(id).map_err(io::Error::other)? {
        Some(guild) => db.guild(guild).map_err(io::Error::other)?,
        None => None,
    };
    let applied = db.applied_guilds(id).map_err(io::Error::other)?;
    let deleted = db.delete(account, id).map_err(io::Error::other)?;
    if deleted {
        parties.lock().forget(id)?;
        guild::after_deletion(db, players, catalog, left.as_ref(), &applied, id)?;
    }
    Ok(deleted)
}

/// Why the client is told that it cannot delete a character or keep it; the texts are its own.
pub(crate) fn refusal(
    db: &Store,
    account: &str,
    code: u16,
    id: i32,
) -> io::Result<Option<&'static str>> {
    Ok(match code {
        // Its offers would end without a word.
        opcode::C_DELETE_USER if db.is_busy_at_broker(id).map_err(io::Error::other)? => {
            Some("SMT_LOBBY_CANNOT_DELETE_CHARACTER_WITH_REG_ITEM")
        }
        opcode::C_CANCEL_DELETE_USER
            if db.deletion(id).map_err(io::Error::other)?.is_some()
                && !db.can_create(account).map_err(io::Error::other)? =>
        {
            Some("SMT_CANNOT_CANCEL_DEL_CHARACTER")
        }
        _ => None,
    })
}

/// Whether a character may have `name`: two to 16 letters and digits that can be told apart.
pub(crate) fn is_name(name: &str) -> bool {
    (2..=16).contains(&name.encode_utf16().count()) && text::is_plain_name(name)
}

/// Whether the sliders of face and body have the size that every client sends, or are missing.
/// Other clients take them as they come.
pub(crate) fn is_body(details: &[u8], shape: &[u8]) -> bool {
    matches!(details.len(), 0 | 32) && matches!(shape.len(), 0 | 64)
}

pub async fn dispatch(
    db: Database,
    (players, parties): (Players, Parties),
    catalog: Arc<RuntimeCatalog>,
    account: String,
    code: u16,
    packet: Vec<u8>,
) -> io::Result<Option<Vec<u8>>> {
    with_database(db, move |db| {
        let reply = match code {
            opcode::C_GET_USER_LIST => {
                let over = db.characters_to_delete(&account);
                for id in over.map_err(io::Error::other)? {
                    delete(db, (&players, &parties), &catalog, &account, id)?;
                }
                let now = db.clock().now();
                let mut characters = db.list(&account).map_err(io::Error::other)?;
                let mut seeded = false;
                for entry in &characters {
                    if entry.Equipment == [0; 48] {
                        db.ensure_starter_equipment(entry.Id, entry.Class)
                            .map_err(io::Error::other)?;
                        seeded = true;
                    }
                }
                if seeded {
                    characters = db.list(&account).map_err(io::Error::other)?;
                }
                for entry in &mut characters {
                    let equipment = db
                        .items(entry.Id, Container::Equipment)
                        .map_err(io::Error::other)?;
                    entry.ItemLevel = crate::stats::item_level(&catalog, &equipment);
                    let coins = db.coins(entry.Id).map_err(io::Error::other)?;
                    entry.AdventureCoins = coins.amount as u32;
                    entry.MaxAdventureCoins = coins.most as u32;
                    entry.GuildLogo = db.lobby_emblem(entry.Id).map_err(io::Error::other)?;
                    if let Some((asked, ends)) = db.deletion(entry.Id).map_err(io::Error::other)? {
                        entry.Deleting = true;
                        entry.DeletionTime = asked;
                        entry.DeletionLeft = (ends - now).max(0) as i32;
                    }
                }
                S_GET_USER_LIST {
                    Characters: characters,
                    DeletionLevel: deletion_level(),
                    ExpireHour1: 0,
                    ExpireHour2: deletion_hours(),
                    ..Default::default()
                }
                .encode()?
            }
            opcode::C_GET_USER_GUILD_LOGO => {
                let C_GET_USER_GUILD_LOGO {
                    PlayerId,
                    GuildLogo,
                } = C_GET_USER_GUILD_LOGO::decode(&packet)?;
                let picture = db
                    .lobby_emblem_picture(&account, PlayerId, GuildLogo)
                    .map_err(io::Error::other)?;
                let Some(picture) = picture else {
                    return Ok(None);
                };
                S_GET_USER_GUILD_LOGO {
                    Data: picture,
                    PlayerId,
                    GuildLogo,
                }
                .encode()?
            }
            opcode::C_LOBBY_REFRESH_ACTPOINT => crate::handlers::coins::lobby(db, &account)?,
            opcode::C_CAN_CREATE_USER => frame(
                opcode::S_CAN_CREATE_USER,
                &[db.can_create(&account).map_err(io::Error::other)? as u8],
            )?,
            opcode::C_CHECK_USERNAME => {
                let name = C_CHECK_USERNAME::decode(&packet)?.Name;
                let available =
                    is_name(&name) && db.name_available(&name).map_err(io::Error::other)?;
                frame(opcode::S_CHECK_USERNAME, &[available as u8])?
            }
            opcode::C_STR_EVALUATE_LIST => {
                let req = C_STR_EVALUATE_LIST::decode(&packet)?;
                S_STR_EVALUATE_LIST {
                    Result: (!is_name(&req.Name)) as u32,
                    Type: req.Type,
                    Name: req.Name,
                }
                .encode()?
            }
            opcode::C_CREATE_USER => {
                let req = C_CREATE_USER::decode(&packet)?;
                // Thirteen classes, six races and two genders exist; a forged request can name
                // anything.
                let exists = (0..13).contains(&req.Class)
                    && (0..6).contains(&req.Race)
                    && (0..2).contains(&req.Gender);
                let looks = catalog.items.looks();
                let body = (req.Race, req.Gender);
                let exists = exists
                    && looks.exists((req.Race, req.Gender, req.Class))
                    && is_body(&req.Details, &req.Shape)
                    && looks.is_face(body, req.Appearance, None);
                let created = if is_name(&req.Name) && exists {
                    if let Some(id) = db
                        .create_with_id(&account, &req)
                        .map_err(io::Error::other)?
                    {
                        db.ensure_starter_equipment(id, req.Class)
                            .map_err(io::Error::other)?;
                        db.ensure_starter_items(id, req.Class)
                            .map_err(io::Error::other)?;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                frame(opcode::S_CREATE_USER, &[created as u8])?
            }
            opcode::C_DELETE_USER => {
                let id =
                    i32::from_le_bytes(packet.get(4..8).ok_or_else(invalid)?.try_into().unwrap());
                let characters = db.list(&account).map_err(io::Error::other)?;
                let level = characters.iter().find(|it| it.Id == id).map(|it| it.Level);
                let deleted = match level {
                    None => false,
                    Some(_) if refusal(db, &account, code, id)?.is_some() => false,
                    Some(level) if level < deletion_level() => {
                        delete(db, (&players, &parties), &catalog, &account, id)?
                    }
                    Some(_) => db
                        .delete_later(&account, id, i64::from(deletion_hours()) * 3_600)
                        .map_err(io::Error::other)?,
                };
                frame(opcode::S_DELETE_USER, &[deleted as u8])?
            }
            opcode::C_CANCEL_DELETE_USER => {
                let id = C_CANCEL_DELETE_USER::decode(&packet)?.CharacterId;
                let kept = db.keep_character(&account, id).map_err(io::Error::other)?;
                S_CANCEL_DELETE_USER {
                    Success: kept == Some(true),
                }
                .encode()?
            }
            opcode::C_CHANGE_USER_LOBBY_SLOT_ID => {
                let req = C_CHANGE_USER_LOBBY_SLOT_ID::decode(&packet)?;
                db.slots(&account, &req.Positions)
                    .map_err(io::Error::other)?;
                return Ok(None);
            }
            _ => return Err(invalid()),
        };
        Ok(Some(reply))
    })
    .await
}
