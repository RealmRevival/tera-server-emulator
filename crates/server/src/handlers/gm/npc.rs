// SPDX-License-Identifier: AGPL-3.0-only
//! NPCs around the GM: spawning, damage, AI switches and territories.

use super::*;

pub(super) async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    match name {
        "damage" => {
            let range = int(args, 0).clamp(1, 10_000) as f32;
            let damage = int(args, 1).max(1);
            let (space, (_, xyz)) = (visit.world_space(), visit.location());
            let attacker = (owner, visit.party_id());
            let hit = {
                let mut npcs = ctx.npcs.lock();
                let online = ctx.players.lock();
                npcs.gm_damage(&online, space, xyz, range, (attacker, damage))
            };
            Ok(Outcome::done(
                format!("Dealt {damage} damage to {hit} NPC(s)."),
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
        "startfieldevent" | "endfieldevent" => {
            let mission = (int(args, 0) as i32, int(args, 1) as i32);
            let start = name == "startfieldevent";
            let found = {
                let mut npcs = ctx.npcs.lock();
                let mut online = ctx.players.lock();
                npcs.gm_mission(&mut online, &ctx.catalog, mission, start)
            };
            let (map, id) = mission;
            Ok(if found {
                let what = if start { "runs from now on" } else { "is over" };
                Outcome::done(format!("Mission {id} of map {map} {what}."), Vec::new())
            } else {
                Outcome::fail(format!("Map {map} has no mission {id}."))
            })
        }
        _ => Ok(Outcome::unhandled()),
    }
}
