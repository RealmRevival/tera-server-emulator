// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    handlers::guild,
    online::Players,
    party::Parties,
    persistence::{Database, with_database},
};
use std::{io, sync::Arc};
use tera_database::Container;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{frame, invalid, opcode, packets::*, wire::Packet};
pub async fn dispatch(
    db: Database,
    (players, parties): (Players, Parties),
    catalog: Arc<RuntimeCatalog>,
    account: String,
    code: u16,
    packet: Vec<u8>,
) -> io::Result<Option<Vec<u8>>> {
    with_database(db, move |db| {
        let valid =
            |name: &str| !name.trim().is_empty() && (2..=16).contains(&name.encode_utf16().count());
        let reply = match code {
            opcode::C_GET_USER_LIST => {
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
                }
                S_GET_USER_LIST {
                    Characters: characters,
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
                let available = !name.trim().is_empty()
                    && db.name_available(&name).map_err(io::Error::other)?;
                frame(opcode::S_CHECK_USERNAME, &[available as u8])?
            }
            opcode::C_STR_EVALUATE_LIST => {
                let req = C_STR_EVALUATE_LIST::decode(&packet)?;
                S_STR_EVALUATE_LIST {
                    Result: (!valid(&req.Name)) as u32,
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
                let created = if valid(&req.Name) && exists {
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
                let left = match db.guild_of(id).map_err(io::Error::other)? {
                    Some(guild) => db.guild(guild).map_err(io::Error::other)?,
                    None => None,
                };
                let applied = db.applied_guilds(id).map_err(io::Error::other)?;
                let deleted = db.delete(&account, id).map_err(io::Error::other)?;
                if deleted {
                    parties.lock().forget(id)?;
                    guild::after_deletion(db, &players, &catalog, left.as_ref(), &applied, id)?;
                }
                frame(opcode::S_DELETE_USER, &[deleted as u8])?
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
