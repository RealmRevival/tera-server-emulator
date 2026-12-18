// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::Container;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_chat,
    world::Visit,
};

const CONTRACT: i32 = 88;
static NEXT_ID: AtomicI32 = AtomicI32::new(10000);

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.enchant = Some((id, 0));
            let frame = S_REQUEST_CONTRACT {
                SenderName: visit.character().Name.clone(),
                SenderId: visit.game_id(),
                Type: CONTRACT,
                Id: id,
                ..Default::default()
            }
            .encode()?;
            Ok(Some(vec![frame]))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if visit
                .contracts
                .enchant
                .is_some_and(|(id, _)| id == request.Id)
            {
                visit.contracts.enchant = None;
                return Ok(Some(vec![
                    S_CANCEL_CONTRACT {
                        SenderId: visit.game_id(),
                        Type: CONTRACT,
                        Id: request.Id,
                        ..Default::default()
                    }
                    .encode()?,
                ]));
            }
            Ok(Some(Vec::new()))
        }
        opcode::C_REGISTER_ENCHANT_ITEM => {
            let request = C_REGISTER_ENCHANT_ITEM::decode(packet)?;
            if let Some((id, target)) = &mut visit.contracts.enchant
                && *id == request.ContractId
            {
                *target = request.DbId;
            }
            Ok(Some(Vec::new()))
        }
        opcode::C_REQUEST_ENCHANT => {
            let request = C_REQUEST_ENCHANT::decode(packet)?;
            let Some((id, registered)) = visit.contracts.enchant else {
                return Ok(Some(Vec::new()));
            };
            if request.ContractId != id
                || (registered != 0 && request.DbId != 0 && request.DbId != registered)
            {
                return Ok(Some(Vec::new()));
            }
            let target = if request.DbId == 0 {
                registered
            } else {
                request.DbId
            };
            let Ok(target) = i64::try_from(target) else {
                return Ok(Some(Vec::new()));
            };
            let owner = visit.character().Id;
            let rules = catalog.clone();
            let result = with_database(db.clone(), move |db| {
                let Some(item) = db.item(owner, target).map_err(io::Error::other)? else {
                    return Ok(None);
                };
                if request.ItemId != 0 && request.ItemId as u32 != item.template {
                    return Ok(None);
                }
                let Some(rule) = rules.upgrade(item.template) else {
                    return Ok(None);
                };
                let upgraded = db
                    .upgrade_inventory(
                        owner,
                        target,
                        item.enchant,
                        rule.maximum_level,
                        Some((rule.material_id, rule.material_amount)),
                        rule.cost,
                    )
                    .map_err(io::Error::other)?;
                Ok(upgraded.map(|_| {
                    (
                        item.template,
                        item.enchant + 1,
                        item.position.container == Container::Equipment,
                    )
                }))
            })
            .await?;
            let Some((item, level, equipped)) = result else {
                return Ok(Some(system_chat(
                    "Enchant failed: check item, materials and gold.",
                )?));
            };
            visit
                .achievement_events
                .push(crate::achievements::Event::Enchanted(i64::from(level)));
            let mut frames =
                inventory::refresh_after_upgrade(db.clone(), catalog.clone(), visit, equipped)
                    .await?;
            // An enchant counts for `강화시도` condition tasks.
            frames.extend(
                crate::quests::credit_objectives(db, catalog, visit, |_, task| {
                    task.enchant_credits()
                })
                .await?,
            );
            frames.extend(system_chat(&format!(
                "Enchanted item #{item} to +{level}!"
            ))?);
            Ok(Some(frames))
        }
        _ => Ok(None),
    }
}
