// SPDX-License-Identifier: AGPL-3.0-only
//! Movement, parties, presence and server information.

use super::*;

pub(super) async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    match name {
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
        "remove_guildlogo" => {
            let guild = args.text(0);
            match crate::handlers::guild::remove_emblem(ctx, guild).await? {
                Some(true) => Ok(Outcome::done(
                    format!("{guild} has no emblem any more."),
                    Vec::new(),
                )),
                Some(false) => Ok(Outcome::fail(format!("{guild} has no emblem."))),
                None => Ok(Outcome::fail(format!("There is no guild called {guild}."))),
            }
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
            if let Some(copy) = target.instance
                && !ctx.parties.lock().visit_copy(owner, target.zone, copy)
            {
                let ends = format!("The dungeon {} is in has just ended.", target.name);
                return Ok(Outcome::fail(ends));
            }
            let frames = crate::teleports::travel(
                ctx.db.clone(),
                visit,
                target.zone,
                [target.x, target.y, target.z],
                target.heading,
            )
            .await;
            if frames.is_err() {
                ctx.parties.lock().cancel_visit(owner);
            }
            let frames = frames?;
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
        "trust_clock" => {
            let (before, now) = with_database(ctx.db.clone(), |db| {
                let before = db.trust_computer_clock().map_err(io::Error::other)?;
                Ok::<_, io::Error>((before, db.clock().now()))
            })
            .await?;
            Ok(Outcome::done(
                format!(
                    "The server goes by this computer's clock now, {} s from before.",
                    now - before
                ),
                vec![S_SERVER_TIME { Time: now }.encode()?],
            ))
        }
        "show_time" => {
            let now = ctx.clock.now();
            let day = now % 86_400;
            let ahead = now - tera_database::computer_time();
            let apart = match ahead {
                -60..=60 => String::new(),
                _ => format!(" The computer's clock differs by {} s.", -ahead),
            };
            Ok(Outcome::done(
                format!(
                    "Server time {:02}:{:02}:{:02} UTC (unix {now}).{apart}",
                    day / 3600,
                    day / 60 % 60,
                    day % 60
                ),
                Vec::new(),
            ))
        }
        _ => Ok(Outcome::unhandled()),
    }
}
