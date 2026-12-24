// SPDX-License-Identifier: AGPL-3.0-only
//! Party requests: invitations through the contract and arbiter packets, member management
//! and the party board (LFG), which the party directory (`state/party.rs`) carries out.

use std::io;

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    online::{Players, find_player},
    party::{INVITE_TYPE, Parties},
    persistence::{Database, with_database},
    social::system_message,
};

/// `C_REPLY_THROUGH_ARBITER_CONTRACT@Answer` of a yes; 2 is a no.
pub(crate) const ARBITER_YES: i32 = 1;

/// The data of an invitation has two bytes when it is for the whole party of the other one.
const WHOLE_PARTY: usize = 2;

/// The contract of the command that applies to a listed party by the name of a member.
const APPLY_TYPE: i32 = 5;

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
        opcode::C_REQUEST_PARTY_MATCH_LINK => {
            let now = tokio::time::Instant::now();
            parties
                .lock()
                .announce_listing(&players.lock(), player, now)?
        }
        opcode::C_SHARE_USER_PING => {
            let ping = C_SHARE_USER_PING::decode(packet)?;
            parties.lock().share_ping(&players.lock(), player, ping)?;
            Vec::new()
        }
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
        opcode::C_PARTY_APPLICATION_DENIED => {
            let applicant = C_PARTY_APPLICATION_DENIED::decode(packet)?.PlayerId as i32;
            let now = tokio::time::Instant::now();
            parties
                .lock()
                .deny_application(&players.lock(), player, applicant, now)?;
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

/// `applicant` asks to join the listed party of `member`, unless its leader blocks them.
async fn apply(
    db: Database,
    (players, parties): (&Players, &Parties),
    applicant: i32,
    member: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let leader = parties.lock().leader_of(member);
    let name = players
        .lock()
        .players
        .get(&applicant)
        .map(|player| player.name.clone());
    let Some(name) = name else {
        return Ok(Vec::new());
    };
    let blocked = with_database(db, move |db| {
        db.blocks(leader, &name).map_err(io::Error::other)
    });
    if blocked.await? {
        return system_message("SMT_FRIEND_BLOCKED_USER", &[]);
    }
    let now = tokio::time::Instant::now();
    let mut parties = parties.lock();
    parties.apply_to_listing(&players.lock(), applicant, member, now)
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
    if code == opcode::C_APPLY_PARTY {
        let member = C_APPLY_PARTY::decode(packet)?.PlayerId as i32;
        return apply(db, (players, parties), player, member).await;
    }
    if code == opcode::C_REQUEST_CONTRACT {
        if packet.len() < 34 {
            return Ok(Vec::new());
        }
        let request = C_REQUEST_CONTRACT::decode(packet)?;
        if request.Type == APPLY_TYPE {
            let Some(target) = find_player(players, request.Name.trim()) else {
                return system_message("SMT_GENERAL_NOT_IN_THE_WORLD", &[]);
            };
            return apply(db, (players, parties), player, target.id).await;
        }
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
        let whole_party = request.Data.len() == WHOLE_PARTY;
        // Whoever answers may have blocked the sender.
        let recipient_id = if whole_party {
            parties.lock().leader_of(recipient.id)
        } else {
            recipient.id
        };
        if with_database(db, move |db| {
            db.blocks(recipient_id, &sender_name)
                .map_err(io::Error::other)
        })
        .await?
        {
            return system_message("SMT_FRIEND_BLOCKED_USER", &[]);
        }
        let mut parties = parties.lock();
        let hostile = {
            let online = players.lock();
            let mut own = parties.members(sender.id).iter().map(|member| member.id);
            let foe = |id| online.are_war_foes(id, recipient.id);
            foe(sender.id) || own.any(foe)
        };
        if hostile {
            return system_message("SMT_GUILDWAR_CANNOT_JOIN", &[]);
        }
        return if whole_party {
            parties.invite_party(sender, recipient)
        } else {
            parties.invite(sender, recipient)
        };
    }
    if code == opcode::C_EXTEND_PARTY {
        let leader = players.lock().players.get(&player).cloned();
        if let Some(leader) = leader.filter(|_| packet.get(4) == Some(&1)) {
            let in_dungeon = tera_assets::dungeon_place(leader.zone).is_some();
            parties.lock().form_raid(&leader, in_dungeon)?;
        }
        return Ok(Vec::new());
    }

    if code == opcode::C_PARTY_LOOTING_METHOD {
        let parties = parties.lock();
        let online = players.lock();
        let mut members = parties.members(player).iter();
        let fights = |id| online.players.get(&id).is_some_and(|one| one.in_combat);
        if parties.leader_of(player) == player && members.any(|member| fights(member.id)) {
            return system_message("SMT_CANT_PARTY_ROUTINGRULES", &[]);
        }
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
            let answer = C_REPLY_THROUGH_ARBITER_CONTRACT::decode(packet)?;
            if answer.Type == INVITE_TYPE {
                let accept = answer.Answer == ARBITER_YES;
                directory.respond(player, answer.Id as u32, accept, true)?;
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
