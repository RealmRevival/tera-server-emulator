// SPDX-License-Identifier: AGPL-3.0-only
//! Inventory, money, bank, parcels and ground drops.

use super::*;

pub(super) async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    match name {
        "item_add" | "insert_item" | "makeitem" => {
            let item = int(args, 0) as u32;
            let amount = args.int(1).unwrap_or(1) as u32;
            let granted = with_database(ctx.db.clone(), move |db| {
                db.grant_loot(owner, item, amount, GOLD_ITEM_ID)
                    .map_err(io::Error::other)
            })
            .await?;
            if granted.is_none() {
                return Ok(Outcome::fail("The inventory has no room for that item."));
            }
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Granted item #{item} x{amount}."),
                frames,
            ))
        }
        "item_list" | "showinven" => {
            let target = match Some(args.text(0)).filter(|name| !name.is_empty()) {
                Some(name) => match crate::online::find_player(&ctx.players, name) {
                    Some(player) => player.id,
                    None => return Ok(Outcome::fail(format!("{name} is not online."))),
                },
                None => owner,
            };
            let items = with_database(ctx.db.clone(), move |db| {
                db.bag_items(target).map_err(io::Error::other)
            })
            .await?;
            let listed: Vec<String> = items
                .iter()
                .take(40)
                .map(|item| format!("{}:#{}x{}", item.position.slot, item.template, item.amount))
                .collect();
            Ok(Outcome::done(
                if listed.is_empty() {
                    "The inventory is empty.".to_owned()
                } else {
                    format!("{} stack(s): {}", items.len(), listed.join(", "))
                },
                Vec::new(),
            ))
        }
        "list_ended" | "return_ended" => {
            let listing = name == "list_ended";
            let wanted = args.text(usize::from(!listing)).to_owned();
            let own = visit.character().Name.clone();
            let id = args.int(0).filter(|&id| !listing && id != 0);
            let found = with_database(ctx.db.clone(), move |db| {
                let name = if wanted.is_empty() { &own } else { &wanted };
                let Some(target) = db.character_named(name).map_err(io::Error::other)? else {
                    return Ok(None);
                };
                if !listing {
                    let items = db
                        .return_ended_items(target, id)
                        .map_err(io::Error::other)?;
                    let skills = db
                        .return_ended_skills(target, id.map(|id| id as u64))
                        .map_err(io::Error::other)?;
                    let text = format!(
                        "{items} item(s) went back by mail, {skills} skill(s) are learned again."
                    );
                    return Ok(Some((target, items, skills, text)));
                }
                let mut lines = Vec::new();
                for item in db.ended_items(target).map_err(io::Error::other)? {
                    lines.push(format!(
                        "{}: item #{}x{}",
                        item.db_id, item.template, item.amount
                    ));
                }
                for (skill, _) in db.ended_skills(target).map_err(io::Error::other)? {
                    lines.push(format!("{skill}: skill"));
                }
                let count = lines.len();
                lines.truncate(40);
                let text = format!("{count} ended and still kept. {}", lines.join(", "));
                Ok::<_, io::Error>(Some((target, 0, 0, text)))
            })
            .await?;
            let Some((target, items, skills, text)) = found else {
                return Ok(Outcome::fail("No character has that name."));
            };
            let mut frames = Vec::new();
            if items > 0 {
                crate::handlers::mail::notify(ctx.db.clone(), &ctx.players, target).await?;
            }
            // Somebody else who is online sees the skill after the next login.
            if skills > 0 && target == owner {
                frames = crate::quests::skills::skills(ctx.db.clone(), ctx.catalog.clone(), visit)
                    .await?;
            }
            Ok(Outcome::done(text, frames))
        }
        "identify_items" => {
            let wanted = args.text(0).to_owned();
            let own = visit.character().Name.clone();
            let catalog = ctx.catalog.clone();
            let found = with_database(ctx.db.clone(), move |db| {
                let name = if wanted.is_empty() { &own } else { &wanted };
                let Some(target) = db.character_named(name).map_err(io::Error::other)? else {
                    return Ok(None);
                };
                let count = db
                    .identify_items(Some(target), |item| {
                        let sets = crate::handlers::options::draw(&catalog, item)?;
                        Ok(sets.map(tera_database::NewOptions::Drawn))
                    })
                    .map_err(io::Error::other)?;
                Ok::<_, io::Error>(Some((target, count)))
            })
            .await?;
            let Some((target, count)) = found else {
                return Ok(Outcome::fail("No character has that name."));
            };
            let frames = if target == owner {
                inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?
            } else {
                let online = ctx.players.lock();
                if let Some(player) = online.players.get(&target) {
                    let event = crate::online::WorkEvent::InventoryChanged;
                    let _ = player.work_mailbox.try_send(event);
                }
                Vec::new()
            };
            Ok(Outcome::done(
                format!("Identified {count} item(s)."),
                frames,
            ))
        }
        "item_del" => {
            let item = int(args, 0) as u32;
            let mut left = args.int(1).unwrap_or(1).max(1) as u32;
            let removed = with_database(ctx.db.clone(), move |db| {
                let stacks = db.bag_items(owner).map_err(io::Error::other)?;
                let mut removed = 0;
                for stack in stacks.iter().filter(|stack| stack.template == item) {
                    if left == 0 {
                        break;
                    }
                    let take = left.min(stack.amount);
                    if db
                        .remove_bag_amount(owner, stack.position, take)
                        .map_err(io::Error::other)?
                    {
                        removed += take;
                        left -= take;
                    }
                }
                Ok::<_, io::Error>(removed)
            })
            .await?;
            if removed == 0 {
                return Ok(Outcome::fail(format!("No item #{item} in the inventory.")));
            }
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Deleted item #{item} x{removed}."),
                frames,
            ))
        }
        "increaseinvensize" => {
            // Whole steps of eight slots, one when no amount is given.
            let steps = (args.int(0).unwrap_or(8) + 7) / 8;
            let slots = with_database(ctx.db.clone(), move |db| {
                let mut reached = None;
                for _ in 0..steps {
                    match db
                        .expand_container(owner, Container::Inventory, ExpansionCost::Free)
                        .map_err(io::Error::other)?
                    {
                        ExpandOutcome::Expanded(slots) => reached = Some(slots),
                        _ => break,
                    }
                }
                Ok::<_, io::Error>(reached)
            })
            .await?;
            let Some(slots) = slots else {
                return Ok(Outcome::fail("The inventory is already at its largest."));
            };
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Inventory expanded to {slots} slots."),
                frames,
            ))
        }
        "makemoney" | "setmoney" | "set_money" => {
            let amount = int(args, 0);
            let adding = name == "makemoney";
            let updated = edit_progression(ctx.db.clone(), owner, move |current| {
                let money = if adding {
                    current.money.saturating_add(amount)
                } else {
                    amount
                };
                CharacterProgression { money, ..current }
            })
            .await?;
            let money = updated.money;
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Money is now {money} copper."),
                frames,
            ))
        }
        "parcel_send" => {
            let target_name = args.text(0);
            let Some(target) = crate::online::find_player(&ctx.players, target_name) else {
                return Ok(Outcome::fail(format!("{target_name} is not online.")));
            };
            let item = args.int(1).unwrap_or(0) as u32;
            let amount = args.int(2).unwrap_or(1) as u32;
            let money = args.int(3).unwrap_or(0);
            let sender = visit.character().Name.clone();
            let id = with_database(ctx.db.clone(), move |db| {
                db.create_parcel(
                    target.id,
                    &tera_database::NewParcel {
                        sender: &sender,
                        title: "GM Delivery",
                        body: "",
                        money,
                        item_id: item,
                        item_amount: amount,
                    },
                )
                .map_err(io::Error::other)
            })
            .await?;
            if id.is_some() {
                crate::handlers::mail::notify(ctx.db.clone(), &ctx.players, target.id).await?;
            }
            let Some(id) = id else {
                return Ok(Outcome::fail(format!(
                    "{amount} of item #{item} do not fit a parcel. It holds up to five full stacks."
                )));
            };
            Ok(Outcome::done(
                format!("Sent parcel #{id} to {target_name}."),
                Vec::new(),
            ))
        }
        "parcel_recv" | "recv_all_parcel" => {
            let only = (name == "parcel_recv").then(|| int(args, 0) as u32);
            let claimed = with_database(ctx.db.clone(), move |db| {
                let ids = match only {
                    Some(id) => vec![id],
                    // A hundred at a time, as in the mailbox window.
                    None => db.full_parcels(owner, 100).map_err(io::Error::other)?,
                };
                let result = db.claim_parcels(owner, &ids).map_err(io::Error::other)?;
                Ok::<_, io::Error>(result.taken.len())
            })
            .await?;
            if claimed == 0 {
                return Ok(Outcome::fail("No parcel to receive."));
            }
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Received {claimed} parcel(s)."),
                frames,
            ))
        }
        "show_items" | "ware_list" => {
            let container = if name == "ware_list" {
                tera_database::Container::Vault
            } else {
                tera_database::Container::Inventory
            };
            let (items, money) = with_database(ctx.db.clone(), move |db| {
                let items = if container.is_bag() {
                    db.bag_items(owner)
                } else {
                    db.items(owner, container)
                };
                let items = items.map_err(io::Error::other)?;
                let money = if container == tera_database::Container::Vault {
                    db.vault_money(owner).map_err(io::Error::other)?
                } else {
                    0
                };
                Ok::<_, io::Error>((items, money))
            })
            .await?;
            let listed: Vec<String> = items
                .iter()
                .take(40)
                .map(|item| {
                    format!(
                        "{}:#{}x{} (db {})",
                        item.position.slot, item.template, item.amount, item.db_id
                    )
                })
                .collect();
            let money = if name == "ware_list" {
                format!(" Money {money}.")
            } else {
                String::new()
            };
            Ok(Outcome::done(
                format!("{} stack(s): {}.{money}", items.len(), listed.join(", ")),
                Vec::new(),
            ))
        }
        "clearware" => {
            let removed = with_database(ctx.db.clone(), move |db| {
                db.clear_vault(owner).map_err(io::Error::other)
            })
            .await?;
            Ok(Outcome::done(
                format!("Emptied the bank ({removed} stack(s))."),
                Vec::new(),
            ))
        }
        "lootitem" => {
            let range = int(args, 0).clamp(1, 10_000) as f32;
            let (_, xyz) = visit.location();
            let drops = ctx
                .npcs
                .lock()
                .gm_take_drops(visit.world_space(), xyz, range);
            let count = drops.len();
            let mut frames = Vec::new();
            for drop in drops {
                frames.extend(
                    crate::combat::take_drop(
                        ctx.db.clone(),
                        ctx.catalog.clone(),
                        ctx.npcs.clone(),
                        visit,
                        drop,
                    )
                    .await?,
                );
            }
            Ok(Outcome::done(format!("Looted {count} drop(s)."), frames))
        }
        "makeitem_range" | "makeitems" => {
            let wanted: Vec<(u32, u32)> = if name == "makeitem_range" {
                let first = int(args, 0) as u32;
                let last = (args.int(1).unwrap_or(i64::from(first)) as u32)
                    .clamp(first, first.saturating_add(199));
                let amount = args.int(2).unwrap_or(1).max(1) as u32;
                (first..=last).map(|item| (item, amount)).collect()
            } else {
                let numbers: Vec<u32> = args
                    .text(0)
                    .split_whitespace()
                    .filter_map(|part| part.parse().ok())
                    .collect();
                numbers
                    .chunks(2)
                    .map(|pair| (pair[0], pair.get(1).copied().unwrap_or(1).max(1)))
                    .take(200)
                    .collect()
            };
            let granted = with_database(ctx.db.clone(), move |db| {
                let mut granted = 0;
                for (item, amount) in wanted {
                    if db
                        .grant_loot(owner, item, amount, GOLD_ITEM_ID)
                        .map_err(io::Error::other)?
                        .is_some()
                    {
                        granted += 1;
                    }
                }
                Ok::<_, io::Error>(granted)
            })
            .await?;
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Created {granted} item stack(s)."),
                frames,
            ))
        }
        "dropitem" => {
            let item = int(args, 0) as u32;
            let amount = args.int(1).unwrap_or(1).clamp(1, i64::from(i32::MAX)) as i32;
            let (_, xyz) = visit.location();
            let name = visit.character().Name.clone();
            // The party's looting rule shares it like the drop of a kill.
            let owners = visit.drop_owners();
            let frame = ctx.npcs.lock().place_drop(
                visit.world_space(),
                [xyz[0] + 30.0, xyz[1], xyz[2]],
                (&owners, &name),
                (item, amount),
                0,
            )?;
            visit.broadcast_space_except(&frame);
            Ok(Outcome::done(
                format!("Dropped item #{item} x{amount}."),
                vec![frame],
            ))
        }
        _ => Ok(Outcome::unhandled()),
    }
}
