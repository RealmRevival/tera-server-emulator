// SPDX-License-Identifier: AGPL-3.0-only
//! Party requests: invitations through the contract and arbiter packets, member management
//! and the party board (LFG), which the party directory (`state/party.rs`) carries out.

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

/// Party board (LFG) requests; `None` for other packets.
fn board(
    players: &Players,
    parties: &Parties,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let frames = match code {
        opcode::C_REGISTER_PARTY_INFO => {
            let request = C_REGISTER_PARTY_INFO::decode(packet)?;
            parties
                .lock()
                .post_listing(player, &request.Message, request.IsRaid != 0)?
        }
        opcode::C_UNREGISTER_PARTY_INFO => parties.lock().remove_listing(player)?,
        opcode::C_REQUEST_MY_PARTY_MATCH_INFO => parties.lock().my_listing(player)?,
        opcode::C_REQUEST_PARTY_MATCH_INFO => {
            let request = C_REQUEST_PARTY_MATCH_INFO::decode(packet)?;
            parties.lock().search_listings(
                &players.lock(),
                player,
                request.MinLevel.into(),
                request.MaxLevel.into(),
                &request.Purpose,
            )?
        }
        opcode::C_REQUEST_PARTY_MATCH_INFO_PAGE => {
            let page = C_REQUEST_PARTY_MATCH_INFO_PAGE::decode(packet)?.Page;
            parties
                .lock()
                .listing_page(&players.lock(), player, page.into())?
        }
        opcode::C_PARTY_MATCH_WINDOW_CLOSED => {
            parties.lock().close_board(player);
            Vec::new()
        }
        opcode::C_REQUEST_PARTY_INFO => {
            let target = C_REQUEST_PARTY_INFO::decode(packet)?.PlayerId as i32;
            parties.lock().listing_members(&players.lock(), target)?
        }
        opcode::C_APPLY_PARTY => {
            let poster = C_APPLY_PARTY::decode(packet)?.PlayerId as i32;
            parties
                .lock()
                .apply_to_listing(&players.lock(), player, poster)?
        }
        opcode::C_PARTY_APPLICATION_DENIED => {
            let applicant = C_PARTY_APPLICATION_DENIED::decode(packet)?.PlayerId as i32;
            parties
                .lock()
                .deny_application(&players.lock(), player, applicant)?;
            Vec::new()
        }
        _ => return Ok(None),
    };
    Ok(Some(frames))
}

/// Dice rolls for rare drops and `/roll`; `false` for other packets. A drop nobody won goes
/// back on the ground.
fn rolls(
    (players, parties, npcs): (&Players, &Parties, &crate::npcs::WorldNpcs),
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<bool> {
    let unclaimed = match code {
        opcode::C_TRY_ITEM_BIDDING => {
            let request = C_TRY_ITEM_BIDDING::decode(packet)?;
            parties
                .lock()
                .answer_roll(&players.lock(), player, request.Index, request.Bid != 0)?
        }
        opcode::C_END_ITEM_BIDDING => {
            let index = C_END_ITEM_BIDDING::decode(packet)?.Index;
            parties
                .lock()
                .answer_roll(&players.lock(), player, index, false)?
        }
        opcode::C_REQUEST_DICE_THROW => {
            let request = C_REQUEST_DICE_THROW::decode(packet)?;
            parties
                .lock()
                .throw_dice(&players.lock(), player, request.MinRoll, request.MaxRoll)?;
            None
        }
        _ => return Ok(false),
    };
    if let Some(drop) = unclaimed {
        npcs.lock().restore_drop(drop);
    }
    Ok(true)
}

pub async fn dispatch(
    db: Database,
    (players, parties, npcs): (&Players, &Parties, &crate::npcs::WorldNpcs),
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    if let Some(frames) = board(players, parties, player, code, packet)? {
        return Ok(frames);
    }
    if rolls((players, parties, npcs), player, code, packet)? {
        return Ok(Vec::new());
    }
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
