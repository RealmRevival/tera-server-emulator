// SPDX-License-Identifier: AGPL-3.0-only
//! Player-to-world interactions outside combat: placed signs (build objects), shuttles,
//! another player's name card and aiming.

use std::io;

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{session::ServerContext, world::Visit};

/// Whether a player at `xyz` reaches `target`: within `distance` over the ground and 150 units up
/// or down. Whole units count for the height.
pub(crate) fn within_reach(xyz: [f32; 3], target: [f32; 3], distance: f32) -> bool {
    let [dx, dy, dz] = std::array::from_fn(|axis| target[axis] - xyz[axis]);
    dx.hypot(dy) <= distance && dz.trunc().abs() <= tera_assets::constant("interact_height") as f32
}

pub fn dispatch(
    ctx: &ServerContext,
    active: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    match code {
        opcode::C_SPAWN_BUILD_OBJECT => {
            let request = C_SPAWN_BUILD_OBJECT::decode(packet)?;
            let message: String = request.Message.chars().take(64).collect();
            let (space, (_, xyz)) = (active.world_space(), active.location());
            let owner = (active.character().Id, active.character().Name.clone());
            let mut npcs = ctx.npcs.lock();
            let online = ctx.players.lock();
            npcs.place_sign(
                &online,
                space,
                (owner.0, &owner.1),
                (request.ItemId, xyz, request.Heading, message),
            );
            Ok(Vec::new())
        }
        opcode::C_DESPAWN_BUILD_OBJECT => {
            let id = C_DESPAWN_BUILD_OBJECT::decode(packet)?.GameId;
            let mut npcs = ctx.npcs.lock();
            let online = ctx.players.lock();
            npcs.remove_sign(&online, active.character().Id, id);
            Ok(Vec::new())
        }
        // The client moves its player on the shuttle; the others see it board and leave, and
        // a `moveWhenStepOn` shuttle answers the call.
        opcode::C_GET_IN_SHUTTLE => {
            let request = C_GET_IN_SHUTTLE::decode(packet)?;
            ctx.npcs
                .lock()
                .board_shuttle(active.world_space(), request.GameId);
            let frame = S_GET_IN_SHUTTLE {
                Shuttle: request.GameId,
                GameId: active.game_id(),
                ShuttleX: request.ShuttleX,
                ShuttleY: request.ShuttleY,
                ShuttleZ: request.ShuttleZ,
            }
            .encode()?;
            active.broadcast_space_except(&frame);
            Ok(vec![frame])
        }
        opcode::C_GET_OUT_SHUTTLE => {
            let request = C_GET_OUT_SHUTTLE::decode(packet)?;
            let frame = S_GET_OUT_SHUTTLE {
                Shuttle: request.GameId,
                GameId: active.game_id(),
                X: request.X,
                Y: request.Y,
                Z: request.Z,
            }
            .encode()?;
            active.broadcast_space_except(&frame);
            Ok(vec![frame])
        }
        // A player's name card: class, level and whether a party or guild invite fits.
        opcode::C_ASK_INTERACTIVE => {
            let request = C_ASK_INTERACTIVE::decode(packet)?;
            let Some(player) = crate::online::find_player(&ctx.players, &request.Name) else {
                return Ok(Vec::new());
            };
            let has_party = !ctx.parties.lock().members(player.id).is_empty();
            let has_guild = ctx.players.lock().guilds.tag(player.id).is_some();
            let template =
                crate::world::player_template_id(player.race, player.gender, player.class);
            Ok(vec![
                S_ANSWER_INTERACTIVE {
                    Name: player.name.clone(),
                    Type: request.Type,
                    PlayerId: player.id as u32,
                    TemplateId: template as i32,
                    Level: player.level,
                    HasParty: has_party,
                    HasGuild: has_guild,
                    ServerId: request.ServerId,
                }
                .encode()?,
            ])
        }
        // Aiming (gunners, archers): the others see the aim.
        opcode::C_REQUEST_USER_PAPERDOLL_INFO
        | opcode::C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID => {
            crate::handlers::paperdoll::dispatch(ctx, active, code, packet)
        }
        opcode::C_USER_AIM => {
            let request = C_USER_AIM::decode(packet)?;
            active.broadcast_space_except(
                &S_USER_AIM {
                    GameId: active.game_id(),
                    Yaw: request.Yaw,
                    Pitch: request.Pitch,
                    ToYaw: request.ToYaw,
                    ToPitch: request.ToPitch,
                    ..Default::default()
                }
                .encode()?,
            );
            Ok(Vec::new())
        }
        _ => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::within_reach;

    #[test]
    fn reach_is_measured_over_the_ground_and_in_height_apart() {
        let node = [100.0, 200.0, 50.0];
        assert!(within_reach([170.0, 200.0, 50.0], node, 70.0));
        assert!(!within_reach([170.1, 200.0, 50.0], node, 70.0));
        // Height does not add to the distance; parts of a unit are dropped.
        assert!(within_reach([170.0, 200.0, 200.9], node, 70.0));
        assert!(!within_reach([170.0, 200.0, 201.0], node, 70.0));
        assert!(within_reach([170.0, 200.0, -100.9], node, 70.0));
        assert!(!within_reach([170.0, 200.0, -101.0], node, 70.0));
    }
}
