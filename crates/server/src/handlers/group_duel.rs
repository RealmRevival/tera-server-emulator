// SPDX-License-Identifier: AGPL-3.0-only
//! Requests about duels between groups, and what such a duel forbids. The duel itself lives in
//! `state/group_duel.rs`.

use std::io;
use tokio::time::Instant;

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    group_duel::CONTRACT,
    online::{Players, find_player},
    party::Parties,
    persistence::with_database,
    session::ServerContext,
    social::system_message,
};

type Frames = Vec<Vec<u8>>;

/// The contract that invites to a party.
const PARTY: i32 = 4;

/// Says why the player cannot do something while its duel lasts; `None` where nothing is in the
/// way.
pub(crate) fn refusal(
    ctx: &ServerContext,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Frames>> {
    let message = match code {
        opcode::C_RIDE_PEGASUS => "SMT_GROUP_DUEL_CANT_PEGASUS_IS_GROUP_DUEL",
        opcode::C_TELEPORT_TO_VILLAGE
        | opcode::C_TELEPORT_TO_CAMP
        | opcode::C_TELEPORT_TO_POS
        | opcode::C_REPLY_TELEPORT
        | opcode::C_REQUEST_EVENT_MATCHING_TELEPORT
        | opcode::C_REQUEST_REPUTATION_STORE_TELEPORT
        | opcode::C_MAIN_MENU_COMMAND_EXEC => "SMT_GROUP_DUEL_CANT_TELEPORT_IS_DUEL",
        opcode::C_SELECT_CHANNEL => "SMT_GROUP_DUEL_CANT_CHANNEL_CHANGE",
        opcode::C_MATCH_ADD => "SMT_GROUP_DUEL_CANT_OPEN_DUNGEON_MATCHING_WINDOW",
        opcode::C_LEAVE_PARTY => "SMT_GROUP_DUEL_CANT_EXIT_PARTY",
        opcode::C_DISMISS_PARTY => "SMT_GROUP_DUEL_CANT_DISSOLUTION_PARTY",
        opcode::C_BAN_PARTY_MEMBER => "SMT_GROUP_DUEL_CANT_BAN_PARTY",
        opcode::C_CHANGE_PARTY_MANAGER | opcode::C_EXTEND_PARTY => {
            "SMT_GROUP_DUEL_CANT_RESET_PARTY"
        }
        opcode::C_APPLY_PARTY => "SMT_GROUP_DUEL_CANT_JOIN_PARTY",
        // A jump would carry its player out of reach.
        opcode::C_USE_JUMPGEAR => "",
        opcode::C_USE_ITEM => {
            let item = C_USE_ITEM::decode(packet)?.ItemId;
            let items = &ctx.catalog.items;
            if items.recall(item).is_none() && !items.is_village_atlas(item) {
                return Ok(None);
            }
            "SMT_GROUP_DUEL_CANT_TELEPORT_IS_DUEL"
        }
        opcode::C_REQUEST_CONTRACT => return invites_to_party(&ctx.players, player, packet),
        _ => return Ok(None),
    };
    if !ctx.players.lock().bound_by_group_duel(player) {
        return Ok(None);
    }
    if message.is_empty() {
        return Ok(Some(Vec::new()));
    }
    system_message(message, &[]).map(Some)
}

/// Nobody in a duel between groups invites to a party or is invited.
fn invites_to_party(players: &Players, player: i32, packet: &[u8]) -> io::Result<Option<Frames>> {
    let request = C_REQUEST_CONTRACT::decode(packet)?;
    if request.Type != PARTY {
        return Ok(None);
    }
    let other = find_player(players, request.Name.trim());
    let online = players.lock();
    if online.in_group_duel(player) {
        return system_message("SMT_GROUP_DUEL_CANT_INVITE_PARTY", &[]).map(Some);
    }
    if other.is_some_and(|other| online.in_group_duel(other.id)) {
        return system_message("SMT_PARTY_CANT_INVITE_IS_GROUP_DUEL", &[]).map(Some);
    }
    Ok(None)
}

/// `None` for packets that are not about duels between groups.
pub(crate) async fn dispatch(
    ctx: &ServerContext,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Frames>> {
    let players = &ctx.players;
    let in_party = |player| !ctx.parties.lock().members(player).is_empty();
    let now = Instant::now();
    let refused = match code {
        opcode::C_CREATE_GROUP_DUEL => {
            let new = C_CREATE_GROUP_DUEL::decode(packet)?;
            let party = in_party(player);
            let rules = (new.Message.as_str(), new.Goal, new.AnybodyMayJoin);
            players.lock().create_group_duel(player, party, rules)?
        }
        opcode::C_CHANGE_GROUP_DUEL_SETTING => {
            let new = C_CHANGE_GROUP_DUEL_SETTING::decode(packet)?;
            let rules = (new.Message.as_str(), new.Goal, new.AnybodyMayJoin);
            players.lock().set_group_duel(player, rules)?;
            None
        }
        opcode::C_JOIN_GROUP_DUEL => {
            let name = C_JOIN_GROUP_DUEL::decode(packet)?.Name;
            let Some(other) = find_player(players, name.trim()) else {
                return Ok(Some(Vec::new()));
            };
            let party = in_party(player);
            players.lock().join_group_duel(player, other.id, party)?
        }
        opcode::C_LEAVE_GROUP_DUEL => {
            players.lock().leave_group_duel(player)?;
            None
        }
        opcode::C_BAN_FROM_GROUP_DUEL => {
            let banned = C_BAN_FROM_GROUP_DUEL::decode(packet)?;
            if let Some(place) = place(banned.Team, banned.Slot) {
                players.lock().ban_from_group_duel(player, place)?;
            }
            None
        }
        opcode::C_TOGGLE_GROUP_DUEL_SLOT => {
            let slot = C_TOGGLE_GROUP_DUEL_SLOT::decode(packet)?;
            if let Some(place) = place(slot.Team, slot.Slot) {
                players
                    .lock()
                    .open_group_duel_slot(player, place, slot.Open)?;
            }
            None
        }
        opcode::C_MOVE_SLOT_IN_GROUP_DUEL => {
            let moved = C_MOVE_SLOT_IN_GROUP_DUEL::decode(packet)?;
            let from = place(moved.FromTeam, moved.FromSlot);
            if let Some((from, to)) = from.zip(place(moved.ToTeam, moved.ToSlot)) {
                players.lock().move_in_group_duel(player, from, to)?;
            }
            None
        }
        opcode::C_TOGGLE_GROUP_DUEL_READY => {
            let ready = C_TOGGLE_GROUP_DUEL_READY::decode(packet)?.Ready;
            let mut parties = ctx.parties.lock();
            let mut online = players.lock();
            if let Some(teams) = online.ready_for_group_duel(player, ready, now)? {
                for team in teams {
                    let members = team.iter().filter_map(|one| online.players.get(one));
                    parties.team_up(members.cloned().collect())?;
                }
            }
            None
        }
        opcode::C_GROUP_DUEL_RECORD => {
            players.lock().show_group_duel_record(player)?;
            None
        }
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            return invite(ctx, player, request.Name.trim()).await.map(Some);
        }
        opcode::C_ACCEPT_CONTRACT => {
            let answer = C_ACCEPT_CONTRACT::decode(packet)?;
            if answer.Type != CONTRACT {
                return Ok(None);
            }
            let party = in_party(player);
            let mut online = players.lock();
            online.answer_group_duel(player, answer.Id, true, party, now)?
        }
        opcode::C_REJECT_CONTRACT => {
            let answer = C_REJECT_CONTRACT::decode(packet)?;
            if answer.Type != CONTRACT {
                return Ok(None);
            }
            let mut online = players.lock();
            online.answer_group_duel(player, answer.Id, false, false, now)?
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            let mut online = players.lock();
            online.cancel_group_duel_invitation(player, request.Id)?;
            None
        }
        _ => return Ok(None),
    };
    refused
        .map_or(Ok(Vec::new()), |refusal| system_message(refusal, &[]))
        .map(Some)
}

fn place(team: u8, slot: i32) -> Option<(usize, usize)> {
    Some((team.into(), slot.try_into().ok()?))
}

/// The master of a duel asks the player `name`, unless one of them blocks the other.
async fn invite(ctx: &ServerContext, sender: i32, name: &str) -> io::Result<Frames> {
    let Some(recipient) = find_player(&ctx.players, name) else {
        return system_message("SMT_DUEL_NO_TARGET", &[]);
    };
    let own = ctx
        .players
        .lock()
        .players
        .get(&sender)
        .map(|own| own.name.clone());
    let own = own.unwrap_or_default();
    let (other, other_name) = (recipient.id, recipient.name.clone());
    let (blocked, blocked_by) = with_database(ctx.db.clone(), move |db| {
        let blocks = |owner, name: &str| db.blocks(owner, name).map_err(io::Error::other);
        Ok((blocks(sender, &other_name)?, blocks(other, &own)?))
    })
    .await?;
    let target = [("UserName", recipient.name.as_str())];
    if blocked {
        return system_message("SMT_CANT_CONTRACT_BLOCK_USER", &target);
    }
    if blocked_by {
        return system_message("SMT_BANLIST_CANT_CONTRACT_YOUR_SMH", &target);
    }
    let party = !ctx.parties.lock().members(other).is_empty();
    let mut online = ctx.players.lock();
    match online.invite_to_group_duel(sender, other, party, Instant::now())? {
        Some(refusal) => system_message(refusal, &[]),
        None => Ok(Vec::new()),
    }
}

/// The parties of teams end with their duel.
pub(crate) fn end_teams(parties: &Parties, players: &Players) -> io::Result<()> {
    let over = players.lock().take_disbanded_duelists();
    if over.is_empty() {
        return Ok(());
    }
    let mut parties = parties.lock();
    for player in over {
        parties.gm_leave(player)?;
    }
    Ok(())
}
