// SPDX-License-Identifier: AGPL-3.0-only

//! GM commands. In-game chat lines starting with `/@` (or `@`) and launcher bridge requests both
//! run here,
//! inside the target player's session, so a command can change live state (level, vitals,
//! quests, cooldowns) and send the matching packets. `assets/gm/commands.tsv` catalogues every
//! command of the historical server's console; `tera_assets::gm::IMPLEMENTED` lists the ones
//! this server runs, and `run` must handle each of them.

mod args;
mod quest;
use args::{Args, int, switch};

use crate::{
    dialog, inventory, npcs::GOLD_ITEM_ID, online::DamageGuard, persistence::with_database,
    quests::journal, services, session::ServerContext, social::system_chat, vitals::Vitals,
    world::Visit,
};
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};
use tera_assets::gm::{self as catalog, IMPLEMENTED, ParamKind};
use tera_database::CharacterProgression;
use tera_protocol::{packets::*, wire::Packet};

pub(crate) struct Outcome {
    pub ok: bool,
    pub message: String,
    pub frames: Vec<Vec<u8>>,
}

impl Outcome {
    fn done(message: impl Into<String>, frames: Vec<Vec<u8>>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            frames,
        }
    }

    fn fail(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            frames: Vec::new(),
        }
    }
}

/// Runs one command line (`/@command` or `@command`, prefix optional) against `visit`.
pub(crate) async fn execute(
    ctx: &ServerContext,
    visit: &mut Visit,
    line: &str,
) -> io::Result<Outcome> {
    let line = line.trim();
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let Some(command) = catalog::command(word) else {
        return Ok(Outcome::fail(format!("Unknown GM command: {word}")));
    };
    if !IMPLEMENTED.contains(&command.name) {
        return Ok(Outcome::fail(format!(
            "/@{} ({}) is catalogued but not implemented yet.",
            command.name,
            catalog::category_title(command.category)
        )));
    }
    let args = match Args::parse(command, rest) {
        Ok(args) => args,
        Err(message) => return Ok(Outcome::fail(message)),
    };
    run(ctx, visit, command.name, &args).await
}
async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    match name {
        "level" | "set_pc_level" | "perfect_level" => {
            set_level(ctx, visit, int(args, 0) as i32).await
        }
        "set_exp" => {
            let level = visit.character().Level;
            let cap = tera_assets::exp_to_next(level).map_or(0, |next| next - 1);
            let exp = int(args, 0).min(cap);
            let progression = progression(ctx, owner).await?;
            save_progression(ctx, owner, CharacterProgression { exp, ..progression }).await?;
            let frames = visit.apply_progression(CharacterProgression { exp, ..progression }, 0)?;
            Ok(Outcome::done(format!("Experience set to {exp}."), frames))
        }
        "add_exp" => {
            let amount = int(args, 0);
            let class = visit.character().Class;
            let current = progression(ctx, owner).await?;
            let updated = crate::progression::calculate_progression(current, amount, 0, class);
            save_progression(ctx, owner, updated).await?;
            let previous = visit.character().Level;
            crate::progression::record(visit.character().Id, "gm", 0, 0, amount, updated);
            let mut frames = visit.apply_progression(updated, amount)?;
            if updated.level != previous {
                frames.extend(journal::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
            }
            Ok(Outcome::done(
                format!("Granted {amount} experience (level {}).", updated.level),
                frames,
            ))
        }
        "add_hp" | "add_mp" | "mpfull" => {
            let mut vitals = visit.vitals();
            if vitals.hp <= 0 {
                return Ok(Outcome::fail("The character is dead; use /@resurrection."));
            }
            match name {
                "add_hp" => vitals.hp = (vitals.hp + int(args, 0)).clamp(1, vitals.max_hp),
                "add_mp" => {
                    vitals.mp = (i64::from(vitals.mp) + int(args, 0))
                        .clamp(0, i64::from(vitals.max_mp)) as i32
                }
                _ => vitals.mp = vitals.max_mp,
            }
            let (hp, mp) = (vitals.hp, vitals.mp);
            save_vitals(ctx, owner, hp, mp).await?;
            let frames = visit.apply_vitals(vitals)?;
            Ok(Outcome::done(format!("HP {hp}, MP {mp}."), frames))
        }
        "invincible" | "itisagooddaytodie" | "nodie" => {
            let guard = if name == "nodie" {
                DamageGuard::Immortal
            } else {
                DamageGuard::Invincible
            };
            let enabled = match switch(args, visit.damage_guard() == guard) {
                Ok(enabled) => enabled,
                Err(message) => return Ok(Outcome::fail(message)),
            };
            let next = if enabled { guard } else { DamageGuard::None };
            visit.set_damage_guard(next);
            let state = match next {
                DamageGuard::None => "off",
                DamageGuard::Immortal => "on: HP stays above 0",
                DamageGuard::Invincible => "on: no damage",
            };
            Ok(Outcome::done(format!("Damage guard {state}."), Vec::new()))
        }
        "killme" | "killme2" => {
            let mut vitals = visit.vitals();
            if vitals.hp <= 0 {
                return Ok(Outcome::fail("The character is already dead."));
            }
            vitals.hp = 0;
            save_vitals(ctx, owner, 0, vitals.mp).await?;
            let mut frames = visit.apply_vitals(vitals)?;
            frames.push(life(visit, false)?);
            frames.push(S_SHOW_REVIVE_UI::default().encode()?);
            Ok(Outcome::done("Killed.", frames))
        }
        "resurrection" => {
            let vitals = visit.vitals();
            let dead = vitals.hp <= 0;
            let full = Vitals {
                hp: vitals.max_hp,
                mp: vitals.max_mp,
                max_hp: vitals.max_hp,
                max_mp: vitals.max_mp,
            };
            save_vitals(ctx, owner, full.hp, full.mp).await?;
            visit.combat.clear_skill_connection();
            let mut frames = visit.apply_vitals(full)?;
            if dead {
                frames.push(life(visit, true)?);
            }
            frames.push(visit.build_stat_update().encode()?);
            Ok(Outcome::done("Resurrected with full HP and MP.", frames))
        }
        "show_user_status" => {
            let character = visit.character();
            let vitals = visit.vitals();
            let progression = progression(ctx, owner).await?;
            let (zone, [x, y, z]) = visit.location();
            Ok(Outcome::done(
                format!(
                    "{} level {}, HP {}/{}, MP {}/{}, EXP {}, {} copper, zone {zone} ({x:.0}, {y:.0}, {z:.0}), damage guard {:?}.",
                    character.Name,
                    character.Level,
                    vitals.hp,
                    vitals.max_hp,
                    vitals.mp,
                    vitals.max_mp,
                    progression.exp,
                    progression.money,
                    visit.damage_guard()
                ),
                Vec::new(),
            ))
        }
        "gopos" | "iwanttomove" | "teleport" | "move_to_village" => {
            let (zone, xyz) = match name {
                "gopos" => (
                    visit.location().0,
                    [int(args, 0), int(args, 1), int(args, 2)].map(|value| value as f32),
                ),
                "iwanttomove" | "teleport" => (
                    int(args, 0) as i32,
                    [int(args, 1), int(args, 2), int(args, 3)].map(|value| value as f32),
                ),
                _ => services::safe_village(),
            };
            let heading = visit.heading();
            with_database(ctx.db.clone(), move |db| {
                db.save_location(owner, zone, xyz, heading)
                    .map_err(io::Error::other)
            })
            .await?;
            let frames = visit.teleport_to(zone, xyz, heading)?;
            Ok(Outcome::done(
                format!(
                    "Teleporting to zone {zone} ({:.0}, {:.0}, {:.0}).",
                    xyz[0], xyz[1], xyz[2]
                ),
                frames,
            ))
        }
        "whereis" | "showpos" => {
            let (zone, [x, y, z]) = visit.location();
            Ok(Outcome::done(
                format!(
                    "{}: zone {zone} ({x:.0}, {y:.0}, {z:.0}), heading {}.",
                    visit.character().Name,
                    visit.heading()
                ),
                Vec::new(),
            ))
        }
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
                db.items(target, tera_database::Container::Inventory)
                    .map_err(io::Error::other)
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
        "item_del" => {
            let item = int(args, 0) as u32;
            let mut left = args.int(1).unwrap_or(1).max(1) as u32;
            let removed = with_database(ctx.db.clone(), move |db| {
                let stacks = db
                    .items(owner, tera_database::Container::Inventory)
                    .map_err(io::Error::other)?;
                let mut removed = 0;
                for stack in stacks.iter().filter(|stack| stack.template == item) {
                    if left == 0 {
                        break;
                    }
                    let take = left.min(stack.amount);
                    if db
                        .remove_inventory_amount(owner, stack.position.slot, take)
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
            let unlocked = with_database(ctx.db.clone(), move |db| {
                db.unlock_pocket(owner, 0).map_err(io::Error::other)
            })
            .await?;
            if !unlocked {
                return Ok(Outcome::fail("The inventory is already expanded."));
            }
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done("Inventory expanded.", frames))
        }
        "makemoney" | "setmoney" | "set_money" => {
            let amount = int(args, 0);
            let current = progression(ctx, owner).await?;
            let money = if name == "makemoney" {
                current.money.saturating_add(amount)
            } else {
                amount
            };
            save_progression(ctx, owner, CharacterProgression { money, ..current }).await?;
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done(
                format!("Money is now {money} copper."),
                frames,
            ))
        }
        "start_quest" | "jump_task" => quest::start_quest(ctx, visit, args).await,
        "next_task" => quest::next_task(ctx, visit, args).await,
        "clear_quest" if args.int(0).is_none() => quest::clear_journal(ctx, visit).await,
        "clear_quest" => quest::clear_quest(ctx, visit, args).await,
        "complete_all_quest" => quest::complete_all_quest(ctx, visit).await,
        "refresh_quest" => quest::refresh_quest(ctx, visit).await,
        "get_quest" => quest::get_quest(ctx, visit, args).await,
        "learn_skill" | "forget_skill" | "clear_all_skill" => {
            let skill = int(args, 0) as u64;
            let changed = with_database(ctx.db.clone(), {
                let name = name.to_owned();
                move |db| {
                    match name.as_str() {
                        "learn_skill" => db.learn_skill(owner, skill).map(usize::from),
                        "forget_skill" => db.gm_forget_skill(owner, skill).map(usize::from),
                        _ => db.gm_forget_all_skills(owner),
                    }
                    .map_err(io::Error::other)
                }
            })
            .await?;
            let frames = journal::skills(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            let message = match name {
                "learn_skill" if changed > 0 => format!("Learned skill {skill}."),
                "learn_skill" => format!("Skill {skill} was already learned."),
                "forget_skill" if changed > 0 => format!("Forgot skill {skill}."),
                "forget_skill" => format!("Skill {skill} was not learned."),
                _ => format!("Forgot {changed} learned skills."),
            };
            Ok(Outcome::done(message, frames))
        }
        "clearcool" => {
            let frames = visit
                .combat
                .reset_cooldowns()
                .into_iter()
                .map(|skill| {
                    S_DECREASE_COOLTIME_SKILL {
                        SkillId: skill,
                        Cooldown: 0,
                        ..Default::default()
                    }
                    .encode()
                })
                .collect::<io::Result<Vec<_>>>()?;
            Ok(Outcome::done(
                format!("Reset {} skill cooldowns.", frames.len()),
                frames,
            ))
        }
        "nocool" => {
            visit.combat.no_cooldown = match switch(args, visit.combat.no_cooldown) {
                Ok(enabled) => enabled,
                Err(message) => return Ok(Outcome::fail(message)),
            };
            let state = if visit.combat.no_cooldown {
                "off"
            } else {
                "on"
            };
            Ok(Outcome::done(
                format!("Skill cooldowns {state}."),
                Vec::new(),
            ))
        }
        "abnormality" | "abnormality_time" => {
            let id = int(args, 0) as u32;
            let duration = args.int(1).unwrap_or(10_000) as u64;
            if visit.vitals().hp <= 0 {
                return Ok(Outcome::fail("The character is dead."));
            }
            let frames = visit.apply_abnormality(id, duration)?;
            Ok(Outcome::done(
                format!("Applied abnormality {id} for {duration} ms."),
                frames,
            ))
        }
        "abnormality_off" => {
            let id = int(args, 0) as u32;
            let frames = visit.end_abnormalities(|active| active == id)?;
            if frames.is_empty() {
                return Ok(Outcome::fail(format!("Abnormality {id} is not active.")));
            }
            Ok(Outcome::done(format!("Removed abnormality {id}."), frames))
        }
        "clearallabnormality" | "clearbuff" => {
            let count = visit.active_abnormalities().len();
            let frames = visit.end_abnormalities(|_| true)?;
            Ok(Outcome::done(
                format!("Removed {count} abnormalities."),
                frames,
            ))
        }
        "abnormality_show" => {
            let list = visit.active_abnormalities();
            let message = if list.is_empty() {
                "No active abnormalities.".to_owned()
            } else {
                list.iter()
                    .map(|(id, ms)| format!("{id} ({} s)", ms / 1000))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            Ok(Outcome::done(message, Vec::new()))
        }
        "jumpto" => {
            let key = tera_datacenter::QuestNpc {
                hunting_zone_id: int(args, 0) as u16,
                template_id: int(args, 1) as u32,
            };
            let Some((zone, xyz)) = ctx.npcs.lock().locate(key) else {
                return Ok(Outcome::fail(format!(
                    "No living NPC {}:{}.",
                    key.hunting_zone_id, key.template_id
                )));
            };
            let frames =
                crate::teleports::travel(ctx.db.clone(), visit, zone, xyz, visit.heading()).await?;
            Ok(Outcome::done(
                format!(
                    "Teleporting to NPC {}:{}.",
                    key.hunting_zone_id, key.template_id
                ),
                frames,
            ))
        }
        "force_load_topo" => {
            let (zone, xyz) = visit.location();
            let frames = visit.teleport_to(zone, xyz, visit.heading())?;
            Ok(Outcome::done("Reloading the zone.", frames))
        }
        "set_pc_loc" => {
            let (zone, xyz) = visit.location();
            let heading = visit.heading();
            with_database(ctx.db.clone(), move |db| {
                db.save_location(owner, zone, xyz, heading)
                    .map_err(io::Error::other)
            })
            .await?;
            Ok(Outcome::done(
                format!(
                    "Saved location: zone {zone} ({:.0}, {:.0}, {:.0}).",
                    xyz[0], xyz[1], xyz[2]
                ),
                Vec::new(),
            ))
        }
        "make_party" | "make_party2" => {
            let names: Vec<String> = args.text(0).split_whitespace().map(str::to_owned).collect();
            let leader = crate::online::find_player(&ctx.players, &visit.character().Name);
            let members: Vec<_> = names
                .iter()
                .filter_map(|name| crate::online::find_player(&ctx.players, name))
                .collect();
            let Some(leader) = leader else {
                return Ok(Outcome::fail("You are not online."));
            };
            let joined = ctx.parties.lock().gm_make_party(leader, members)?;
            Ok(if joined == 0 {
                Outcome::fail("None of those characters is online.")
            } else {
                Outcome::done(
                    format!("Formed a party with {joined} member(s)."),
                    Vec::new(),
                )
            })
        }
        "leave_party" => Ok(if ctx.parties.lock().gm_leave(owner)? {
            Outcome::done("Left the party.", Vec::new())
        } else {
            Outcome::fail("You are not in a party.")
        }),
        "kick_party" | "change_party_manager" => {
            let target_name = args.text(0);
            let Some(target) = crate::online::find_player(&ctx.players, target_name) else {
                return Ok(Outcome::fail(format!("{target_name} is not online.")));
            };
            let done = ctx
                .parties
                .lock()
                .gm_manage(owner, target.id, name == "kick_party")?;
            Ok(if done {
                Outcome::done(format!("/@{name} {} done.", target.name), Vec::new())
            } else {
                Outcome::fail("You must lead a party that includes that character.")
            })
        }
        "fail_quest" => quest::fail_quest(ctx, visit, args).await,
        "damage" => {
            let range = int(args, 0).clamp(1, 10_000) as f32;
            let damage = int(args, 1).max(1);
            let (space, (_, xyz)) = (visit.world_space(), visit.location());
            let hit = ctx
                .npcs
                .lock()
                .gm_damage(space, xyz, range, (owner, damage));
            Ok(Outcome::done(
                format!("Dealt {damage} damage to {hit} NPC(s)."),
                Vec::new(),
            ))
        }
        "crest" | "clear_all_crest" | "crest_all" => {
            let class = visit.character().Class;
            let crests: Vec<i32> = match name {
                "crest" => vec![int(args, 0) as i32],
                "crest_all" => ctx.catalog.class_crests(class),
                _ => Vec::new(),
            };
            let replace = name != "crest";
            let count = crests.len();
            with_database(ctx.db.clone(), move |db| {
                if replace {
                    db.replace_crests(owner, &crests).map_err(io::Error::other)
                } else {
                    db.set_crest(owner, crests[0], true)
                        .map_err(io::Error::other)
                }
            })
            .await?;
            visit.refresh_stat_inputs().await?;
            let frames = vec![services::crest_info(ctx.db.clone(), owner).await?];
            Ok(Outcome::done(
                match name {
                    "crest" => format!("Applied glyph {}.", int(args, 0)),
                    "crest_all" => format!("Applied {count} glyphs."),
                    _ => "Removed every glyph.".to_owned(),
                },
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
                db.create_parcel(target.id, &sender, "GM Delivery", "", money, item, amount)
                    .map_err(io::Error::other)
            })
            .await?;
            Ok(Outcome::done(
                format!("Sent parcel #{id} to {target_name}."),
                Vec::new(),
            ))
        }
        "parcel_recv" | "recv_all_parcel" => {
            let only = (name == "parcel_recv").then(|| int(args, 0) as u32);
            let claimed = with_database(ctx.db.clone(), move |db| {
                let parcels = db.list_parcels(owner).map_err(io::Error::other)?;
                let mut claimed = 0;
                for parcel in parcels
                    .iter()
                    .filter(|parcel| !parcel.claimed && only.is_none_or(|id| id == parcel.id))
                {
                    if db
                        .claim_parcel(owner, parcel.id)
                        .map_err(io::Error::other)?
                    {
                        claimed += 1;
                    }
                }
                Ok::<_, io::Error>(claimed)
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
        "social" => {
            let animation = int(args, 0) as u32;
            let frame = S_SOCIAL {
                Target: visit.game_id(),
                Animation: animation,
                ..Default::default()
            }
            .encode()?;
            visit.broadcast_space_except(&frame);
            Ok(Outcome::done(
                format!("Playing social {animation}."),
                vec![frame],
            ))
        }
        "recalc_stat" => {
            visit.refresh_stat_inputs().await?;
            let frames = inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
            Ok(Outcome::done("Stats recalculated.", frames))
        }
        "invisible" => {
            let on = args.text(0) != "off";
            crate::npcs::set_invisible(owner, on);
            Ok(Outcome::done(
                if on {
                    "Monsters no longer notice you."
                } else {
                    "Monsters notice you again."
                },
                Vec::new(),
            ))
        }
        "msg_dungeon" => {
            let frame = S_DUNGEON_EVENT_MESSAGE {
                Message: format!("@dungeon:{}", int(args, 0)),
                Type: 42,
                Chat: false,
                Channel: 0,
            }
            .encode()?;
            Ok(Outcome::done(
                format!("Shown dungeon string {}.", int(args, 0)),
                vec![frame],
            ))
        }
        "view_channel" => {
            let mut zones: std::collections::BTreeMap<i32, usize> = Default::default();
            for (_, zone, _) in visit.online_roster() {
                *zones.entry(zone).or_default() += 1;
            }
            let listed: Vec<String> = zones
                .iter()
                .map(|(zone, count)| format!("zone {zone} channel 1: {count}"))
                .collect();
            Ok(Outcome::done(listed.join(", "), Vec::new()))
        }
        "show_items" | "ware_list" => {
            let container = if name == "ware_list" {
                tera_database::Container::Vault
            } else {
                tera_database::Container::Inventory
            };
            let (items, money) = with_database(ctx.db.clone(), move |db| {
                let items = db.items(owner, container).map_err(io::Error::other)?;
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
        "despawnallnpc" | "spawnallnpc" => {
            let space = visit.world_space();
            let mut npcs = ctx.npcs.lock();
            let online = ctx.players.lock();
            Ok(if name == "despawnallnpc" {
                let removed = npcs.gm_despawn_all(&online, space);
                Outcome::done(format!("Removed {removed} NPC(s)."), Vec::new())
            } else {
                npcs.gm_spawn_all(&online, &ctx.catalog, space);
                Outcome::done("Placed the zone's NPCs.", Vec::new())
            })
        }
        "dungeon_flag" => {
            let flag = args.text(0).to_owned();
            let value = args.int(1).unwrap_or(1) as i32;
            ctx.npcs.lock().gm_flag(visit.world_space(), &flag, value);
            Ok(Outcome::done(format!("Flag {flag} = {value}."), Vec::new()))
        }
        "leave_dungeon" => {
            let (zone, xyz) = services::safe_village();
            let frames = crate::teleports::travel(ctx.db.clone(), visit, zone, xyz, 0).await?;
            Ok(Outcome::done("Leaving the dungeon.", frames))
        }
        "reset_dungeon_enter_count" | "reset_dungeonhistory" => {
            with_database(ctx.db.clone(), move |db| {
                db.reset_dungeon_entries(owner).map_err(io::Error::other)
            })
            .await?;
            Ok(Outcome::done("Dungeon entries reset.", Vec::new()))
        }
        "set_achievement_accomplished"
        | "set_all_achievement_accomplished"
        | "accomplish_achievement_rate" => {
            let class = visit.character().Class;
            let mut ids: Vec<i32> = ctx
                .catalog
                .achievements(class)
                .filter(|achievement| achievement.active)
                .map(|achievement| achievement.id)
                .collect();
            ids.sort_unstable();
            match name {
                "set_achievement_accomplished" => {
                    let id = int(args, 0) as i32;
                    if !ids.contains(&id) {
                        return Ok(Outcome::fail(format!(
                            "Achievement {id} is not available to your class."
                        )));
                    }
                    ids = vec![id];
                }
                "accomplish_achievement_rate" => {
                    let percent = int(args, 0).clamp(0, 100) as usize;
                    ids.truncate(ids.len() * percent / 100);
                }
                _ => {}
            }
            let (count, frames) =
                crate::achievements::gm_accomplish(ctx.db.clone(), ctx.catalog.clone(), visit, ids)
                    .await?;
            Ok(Outcome::done(
                format!("Accomplished {count} achievement(s)."),
                frames,
            ))
        }
        "clear_achievement" | "clear_all_achievement" => {
            let ids = (name == "clear_achievement").then(|| vec![int(args, 0) as i32]);
            let (removed, frame) =
                crate::achievements::gm_clear(ctx.db.clone(), ctx.catalog.clone(), visit, ids)
                    .await?;
            Ok(Outcome::done(
                format!("Reset {removed} achievement(s)."),
                vec![frame],
            ))
        }
        "set_achievement_cond_value" => {
            let template = int(args, 0) as i32;
            let param = args.int(1).unwrap_or(0);
            let value = args.int(2).unwrap_or(0);
            let frames = crate::achievements::gm_set_counter(
                ctx.db.clone(),
                ctx.catalog.clone(),
                visit,
                (template, param, value),
            )
            .await?;
            Ok(Outcome::done(
                format!("Condition {template}:{param} = {value}."),
                frames,
            ))
        }
        "speed" | "iamtheflashman" | "atk_speed" => {
            let multiplier = args
                .text(0)
                .parse::<f32>()
                .ok()
                .filter(|value| value.is_finite() && *value > 0.0)
                .map(|value| value.clamp(0.1, 10.0));
            let reset = multiplier.is_none_or(|value| value == 1.0);
            let value = if reset { None } else { multiplier };
            if name == "atk_speed" {
                visit.combat.gm_attack_speed = value;
            } else {
                visit.combat.gm_run_speed = value;
            }
            let frame = visit.build_stat_update().encode()?;
            let what = if name == "atk_speed" {
                "Attack"
            } else {
                "Movement"
            };
            Ok(Outcome::done(
                match value {
                    Some(value) => format!("{what} speed x{value}."),
                    None => format!("{what} speed back to normal."),
                },
                vec![frame],
            ))
        }
        "add_st" => {
            let frame = visit.change_stamina(int(args, 0) as i32)?;
            let (current, max) = visit.stamina();
            Ok(Outcome::done(
                format!("Stamina {current}/{max}."),
                frame.into_iter().collect(),
            ))
        }
        "stfull" | "nonrecovery_st" => {
            let current = if name == "stfull" {
                visit.combat.stamina_full
            } else {
                visit.combat.no_stamina_recovery
            };
            let enabled = match switch(args, current) {
                Ok(enabled) => enabled,
                Err(message) => return Ok(Outcome::fail(message)),
            };
            let mut frames = Vec::new();
            if name == "stfull" {
                visit.combat.stamina_full = enabled;
                if enabled {
                    let (_, max) = visit.stamina();
                    frames.extend(visit.change_stamina(max)?);
                }
            } else {
                visit.combat.no_stamina_recovery = enabled;
            }
            let state = if enabled { "on" } else { "off" };
            Ok(Outcome::done(format!("/@{name} {state}."), frames))
        }
        "nonrecovery_hp" | "nonrecovery_mp" => {
            let on = args.text(0) != "off";
            crate::npcs::set_no_recovery(owner, name == "nonrecovery_mp", on);
            let what = if name == "nonrecovery_mp" { "MP" } else { "HP" };
            Ok(Outcome::done(
                format!("Natural {what} recovery {}.", if on { "off" } else { "on" }),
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
        "accept_revival" => {
            if visit.vitals().hp > 0 {
                return Ok(Outcome::fail("You are alive."));
            }
            let frames = crate::combat::dispatch(
                ctx.db.clone(),
                ctx.catalog.clone(),
                ctx.npcs.clone(),
                visit,
                tera_protocol::opcode::C_REVIVE_NOW,
                &C_REVIVE_NOW::default().encode()?,
            )
            .await?;
            Ok(Outcome::done("Revived.", frames))
        }
        "cancelaction" => {
            let Some(skill) = visit.combat.active_skill_id() else {
                return Ok(Outcome::fail("No action is running."));
            };
            let frames = crate::combat::dispatch(
                ctx.db.clone(),
                ctx.catalog.clone(),
                ctx.npcs.clone(),
                visit,
                tera_protocol::opcode::C_CANCEL_SKILL,
                &C_CANCEL_SKILL {
                    SkillId: skill,
                    Type: 2,
                    ..Default::default()
                }
                .encode()?,
            )
            .await?;
            Ok(Outcome::done("Action cancelled.", frames))
        }
        "dropitem" => {
            let item = int(args, 0) as u32;
            let amount = args.int(1).unwrap_or(1).clamp(1, i64::from(i32::MAX)) as i32;
            let (_, xyz) = visit.location();
            let name = visit.character().Name.clone();
            let frame = ctx.npcs.lock().gm_drop(
                visit.world_space(),
                [xyz[0] + 30.0, xyz[1], xyz[2]],
                (owner, &name),
                (item, amount),
            )?;
            visit.broadcast_space_except(&frame);
            Ok(Outcome::done(
                format!("Dropped item #{item} x{amount}."),
                vec![frame],
            ))
        }
        "passive_on" | "passive_off" => {
            let id = args.int(0).map(|id| id as i32);
            if name == "passive_on" {
                let Some(id) = id else {
                    return Ok(Outcome::fail("Name a passivity."));
                };
                visit.combat.gm_passivities.push(id);
            } else {
                match id {
                    Some(id) => visit.combat.gm_passivities.retain(|&known| known != id),
                    None => visit.combat.gm_passivities.clear(),
                }
            }
            visit.refresh_stat_inputs().await?;
            let frame = visit.build_stat_update().encode()?;
            Ok(Outcome::done(
                format!("GM passivities: {:?}.", visit.combat.gm_passivities),
                vec![frame],
            ))
        }
        "passive_show" => {
            let ids = visit.active_passivity_ids();
            let listed: Vec<String> = ids.iter().take(80).map(i32::to_string).collect();
            Ok(Outcome::done(
                format!("{} passivities: {}.", ids.len(), listed.join(", ")),
                Vec::new(),
            ))
        }
        "summonParty" => {
            let asked = crate::teleports::summon_party(visit);
            Ok(if asked == 0 {
                Outcome::fail("No party member is online.")
            } else {
                Outcome::done(
                    format!("Asked {asked} party member(s) to teleport here."),
                    Vec::new(),
                )
            })
        }
        "goto" => {
            let name = args.text(0);
            let Some(target) = crate::online::find_player(&ctx.players, name) else {
                return Ok(Outcome::fail(format!("{name} is not online.")));
            };
            let frames = crate::teleports::travel(
                ctx.db.clone(),
                visit,
                target.zone,
                [target.x, target.y, target.z],
                target.heading,
            )
            .await?;
            Ok(Outcome::done(
                format!("Teleporting to {}.", target.name),
                frames,
            ))
        }
        "notify" | "msg_system" => {
            let message = args.text(0);
            let frames = system_chat(&format!("[GM] {message}"))?;
            for frame in &frames {
                visit.broadcast_all_except(frame);
            }
            Ok(Outcome::done(format!("Announced: {message}"), frames))
        }
        "list" => {
            let roster = visit.online_roster();
            let names: Vec<String> = roster
                .iter()
                .map(|(name, zone, level)| format!("{name} (level {level}, zone {zone})"))
                .collect();
            Ok(Outcome::done(
                format!("{} online: {}", names.len(), names.join(", ")),
                Vec::new(),
            ))
        }
        "show_time" => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_secs();
            let day = now % 86_400;
            Ok(Outcome::done(
                format!(
                    "Server time {:02}:{:02}:{:02} UTC (unix {now}).",
                    day / 3600,
                    day / 60 % 60,
                    day % 60
                ),
                Vec::new(),
            ))
        }
        "spawnnpc" => {
            let Some(key) = parse_npc(args.text(0)) else {
                return Ok(Outcome::fail(
                    "Use hunting zone:template, for example 827:5017.",
                ));
            };
            let count = int(args, 1).clamp(1, 20) as u32;
            let (space, (_, xyz), heading) =
                (visit.world_space(), visit.location(), visit.heading());
            let spawned = {
                let mut npcs = ctx.npcs.lock();
                let online = ctx.players.lock();
                npcs.gm_spawn(&online, &ctx.catalog, space, (key, count), (xyz, heading))
            };
            Ok(if spawned == 0 {
                Outcome::fail(format!(
                    "NPC {}:{} is not in the catalog.",
                    key.hunting_zone_id, key.template_id
                ))
            } else {
                Outcome::done(format!("Spawned {spawned} NPC(s)."), Vec::new())
            })
        }
        "kill" | "angry" | "calmdown" | "clear_aggro" | "pausenpc" | "resumenpc" => {
            let action = match name {
                "kill" => crate::npcs::GmNpcAction::Kill,
                "angry" => crate::npcs::GmNpcAction::Enrage,
                "calmdown" => crate::npcs::GmNpcAction::Calm,
                "clear_aggro" => crate::npcs::GmNpcAction::ClearAggro,
                "pausenpc" => crate::npcs::GmNpcAction::Pause,
                _ => crate::npcs::GmNpcAction::Resume,
            };
            let range = int(args, 0).clamp(1, 10_000) as f32;
            let (space, (_, xyz)) = (visit.world_space(), visit.location());
            let touched = {
                let mut npcs = ctx.npcs.lock();
                let online = ctx.players.lock();
                npcs.gm_act(&online, space, xyz, range, action)
            };
            Ok(Outcome::done(
                format!("/@{name}: {touched} NPC(s) within {range:.0}."),
                Vec::new(),
            ))
        }
        "vaporize" => {
            let (space, (_, xyz)) = (visit.world_space(), visit.location());
            let removed = {
                let mut npcs = ctx.npcs.lock();
                let online = ctx.players.lock();
                npcs.gm_vaporize(&online, space, xyz)
            };
            Ok(match removed {
                Some(key) => Outcome::done(
                    format!("Removed NPC {}:{}.", key.hunting_zone_id, key.template_id),
                    Vec::new(),
                ),
                None => Outcome::fail("No NPC nearby."),
            })
        }
        "spawn_territory" | "despawn_territory" => {
            let territory = int(args, 0) as u32;
            let space = visit.world_space();
            let found = {
                let mut npcs = ctx.npcs.lock();
                let mut online = ctx.players.lock();
                npcs.gm_territory(
                    &mut online,
                    &ctx.catalog,
                    space,
                    territory,
                    name == "spawn_territory",
                )
            };
            Ok(if found {
                Outcome::done(format!("/@{name} {territory} done."), Vec::new())
            } else {
                Outcome::fail(format!("Territory {territory} has no event spawns."))
            })
        }
        _ => Ok(Outcome::fail(format!("/@{name} has no handler."))),
    }
}

/// `hunting zone:template`.
fn parse_npc(text: &str) -> Option<tera_datacenter::QuestNpc> {
    let (zone, template) = text.trim().split_once(':')?;
    Some(tera_datacenter::QuestNpc {
        hunting_zone_id: zone.trim().parse().ok()?,
        template_id: template.trim().parse().ok()?,
    })
}

fn life(visit: &Visit, alive: bool) -> io::Result<Vec<u8>> {
    let (_, [x, y, z]) = visit.location();
    let frame = S_CREATURE_LIFE {
        GameId: visit.game_id(),
        X: x,
        Y: y,
        Z: z,
        Alive: alive,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&frame);
    Ok(frame)
}

async fn progression(ctx: &ServerContext, owner: i32) -> io::Result<CharacterProgression> {
    with_database(ctx.db.clone(), move |db| {
        db.progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "character progression missing"))
    })
    .await
}

async fn save_progression(
    ctx: &ServerContext,
    owner: i32,
    progression: CharacterProgression,
) -> io::Result<()> {
    with_database(ctx.db.clone(), move |db| {
        db.save_progression(owner, progression)
            .map(drop)
            .map_err(io::Error::other)
    })
    .await
}

async fn save_vitals(ctx: &ServerContext, owner: i32, hp: i64, mp: i32) -> io::Result<()> {
    with_database(ctx.db.clone(), move |db| {
        db.save_vitals(owner, hp, mp).map_err(io::Error::other)
    })
    .await
}

/// Sets the level with full HP and MP and no experience in the new level.
async fn set_level(ctx: &ServerContext, visit: &mut Visit, level: i32) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let previous = visit.character().Level;
    let current = progression(ctx, owner).await?;
    let vitals = Vitals::from_saved(class, level, 0, i32::MAX);
    let updated = CharacterProgression {
        level,
        exp: 0,
        hp: vitals.hp,
        mp: vitals.mp,
        money: current.money,
    };
    save_progression(ctx, owner, updated).await?;
    let mut frames = visit.apply_progression(updated, 0)?;
    if level < previous {
        frames.push(visit.build_stat_update().encode()?);
    }
    frames.extend(visit.apply_vitals(vitals)?);
    frames.extend(journal::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
    frames.extend(
        crate::achievements::record(ctx.db.clone(), ctx.catalog.clone(), visit, &[]).await?,
    );
    Ok(Outcome::done(
        format!("Level {previous} -> {level}."),
        frames,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_implemented_command_is_catalogued_once() {
        let mut seen = std::collections::HashSet::new();
        for name in IMPLEMENTED {
            let command = catalog::command(name);
            assert!(
                command.is_some_and(|c| c.in_scope),
                "{name} is not catalogued in scope"
            );
            assert!(seen.insert(name), "{name} is listed twice");
        }
    }

    #[test]
    fn arguments_follow_the_catalogued_parameters() {
        let jump = catalog::command("jump_task").unwrap();
        let args = Args::parse(jump, "59901 3").ok().unwrap();
        assert_eq!((args.int(0), args.int(1)), (Some(59901), Some(3)));
        assert!(
            Args::parse(jump, "59901")
                .err()
                .unwrap()
                .starts_with("Usage")
        );
        assert!(Args::parse(jump, "59901 3 4").is_err());

        let item = catalog::command("item_add").unwrap();
        assert_eq!(Args::parse(item, "6552").ok().unwrap().int(1), Some(1));
        let level = catalog::command("level").unwrap();
        assert!(
            Args::parse(level, "71")
                .err()
                .unwrap()
                .contains("between 1 and 70")
        );

        let notify = catalog::command("notify").unwrap();
        assert_eq!(
            Args::parse(notify, "hello  world").ok().unwrap().text(0),
            "hello world"
        );
    }
}
