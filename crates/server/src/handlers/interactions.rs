// SPDX-License-Identifier: AGPL-3.0-only
//! Player-to-world interactions outside combat: placed signs (build objects), shuttles,
//! and aiming.

use std::io;

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{handlers::travel::jump_gears, session::ServerContext, world::Visit};

/// Whether a player at `xyz` reaches `target`: within `distance` over the ground and 150 units up
/// or down. Whole units count for the height.
pub(crate) fn within_reach(xyz: [f32; 3], target: [f32; 3], distance: f32) -> bool {
    let height = tera_assets::constant("interact_height") as f32;
    within(xyz, target, (distance, height))
}

fn within(xyz: [f32; 3], target: [f32; 3], (distance, height): (f32, f32)) -> bool {
    let [dx, dy, dz] = std::array::from_fn(|axis| target[axis] - xyz[axis]);
    dx.hypot(dy) <= distance && dz.trunc().abs() <= height
}

/// Whether a player at `xyz` can talk to `npc`, which stands at `place`.
pub(crate) fn reaches_npc(xyz: [f32; 3], npc: tera_datacenter::QuestNpc, place: [f32; 3]) -> bool {
    let reach = tera_assets::talk_reach(npc.hunting_zone_id, npc.template_id);
    let middle = std::array::from_fn(|axis| place[axis] + reach.offset[axis]);
    within(xyz, middle, (reach.distance, reach.height))
}

/// Whether the player has gone so far from where a window of an NPC or a token `opened` that it
/// closes. Heights do not count.
pub(crate) fn has_walked_away(visit: &Visit, opened: (i32, [f32; 3])) -> bool {
    let ((zone, xyz), (opened_in, from)) = (visit.location(), opened);
    let distance = (xyz[0] - from[0]).hypot(xyz[1] - from[1]);
    zone != opened_in || distance >= tera_assets::constant("contract_distance") as f32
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
        opcode::C_USE_JUMPGEAR => jump_gears::jump(active, packet),
        opcode::C_JUMPGEAR_LOCATION => jump_gears::follow(active, packet),
        opcode::C_ARRIVE_AT_JUMPGEAR_DESTINATION => jump_gears::land(active, packet),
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
