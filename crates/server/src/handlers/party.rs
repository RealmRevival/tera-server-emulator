// SPDX-License-Identifier: AGPL-3.0-only
//! Party requests: invitations through the contract and arbiter packets, then member
//! management, which the party directory (`state/party.rs`) carries out.

use std::io;

use tera_protocol::{
    opcode,
    packets::*,
    wire::{Packet, Record},
};

use crate::{
    online::{Players, find_player},
    party::{INVITE_TYPE, Parties},
    persistence::{Database, with_database},
    social::system_message,
};

fn arbiter_response(packet: &[u8]) -> Option<(u32, bool)> {
    [4, 12].into_iter().find_map(|mut position| {
        let offset = usize::from(u16::read(packet, &mut position).ok()?);
        let kind = i32::read(packet, &mut position).ok()?;
        let id = u32::try_from(u64::read(packet, &mut position).ok()?).ok()?;
        let accept = u32::read(packet, &mut position).ok()? != 0;
        (kind == INVITE_TYPE && (position..=packet.len()).contains(&offset)).then_some((id, accept))
    })
}

pub async fn dispatch(
    db: Database,
    players: &Players,
    parties: &Parties,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    if code == opcode::C_REQUEST_CONTRACT {
        if packet.len() < 34 {
            return Ok(Vec::new());
        }
        let request = C_REQUEST_CONTRACT::decode(packet)?;
        if request.Type != INVITE_TYPE {
            return Ok(Vec::new());
        }
        let Some(sender) = players.lock().players.get(&player).cloned() else {
            return Ok(Vec::new());
        };
        let Some(recipient) = find_player(players, request.Name.trim()) else {
            return system_message("SMT_GENERAL_NOT_IN_THE_WORLD", &[]);
        };
        let sender_name = sender.name.clone();
        let recipient_id = recipient.id;
        if with_database(db, move |db| {
            db.blocks(recipient_id, &sender_name)
                .map_err(io::Error::other)
        })
        .await?
        {
            return system_message("SMT_FRIEND_BLOCKED_USER", &[]);
        }
        return parties.lock().invite(sender, recipient);
    }

    if matches!(
        code,
        opcode::C_ACCEPT_CONTRACT | opcode::C_REJECT_CONTRACT | opcode::C_CANCEL_CONTRACT
    ) && packet.len() < 20
    {
        return Ok(Vec::new());
    }

    let mut directory = parties.lock();
    match code {
        opcode::C_REPLY_THROUGH_ARBITER_CONTRACT => {
            if let Some((id, accept)) = arbiter_response(packet) {
                directory.respond(player, id, accept, true)?;
            }
        }
        opcode::C_ACCEPT_CONTRACT => {
            let request = C_ACCEPT_CONTRACT::decode(packet)?;
            if request.Type == INVITE_TYPE {
                directory.respond(player, request.Id as u32, true, false)?;
            }
        }
        opcode::C_REJECT_CONTRACT => {
            let request = C_REJECT_CONTRACT::decode(packet)?;
            if request.Type == INVITE_TYPE {
                directory.respond(player, request.Id as u32, false, false)?;
            }
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            let id = request.Id as u32;
            if request.Type == INVITE_TYPE {
                directory.cancel(player, id)?;
            }
        }
        _ => directory.manage(code, player, packet)?,
    }
    Ok(Vec::new())
}
