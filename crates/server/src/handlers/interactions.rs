// SPDX-License-Identifier: AGPL-3.0-only
//! Player-to-world interactions outside combat: placed signs (build objects), another
//! player's name card and aiming.

use std::io;

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{session::ServerContext, world::Visit};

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
        // A player's name card: class, level and whether a party or guild invite fits.
        opcode::C_ASK_INTERACTIVE => {
            let request = C_ASK_INTERACTIVE::decode(packet)?;
            let Some(player) = crate::online::find_player(&ctx.players, &request.Name) else {
                return Ok(Vec::new());
            };
            let has_party = !ctx.parties.lock().members(player.id).is_empty();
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
                    HasGuild: false,
                    ServerId: request.ServerId,
                }
                .encode()?,
            ])
        }
        // Aiming (gunners, archers): the others see the aim.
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
