// SPDX-License-Identifier: AGPL-3.0-only
//! Duel requests: contract 11 and `C_DUEL_CANCEL`. The duel itself lives in `state/duel.rs`.

use std::io;
use tokio::time::Instant;

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    duel::{CONTRACT, RELATION_NEUTRAL, RELATION_PARTY},
    online::{Players, find_player},
    party::Parties,
    persistence::{Database, with_database},
    social::system_message,
};

/// `None` for packets that are not about duels.
pub async fn dispatch(
    db: Database,
    players: &Players,
    parties: &Parties,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            self::request(db, players, player, request.Name.trim())
                .await
                .map(Some)
        }
        opcode::C_ACCEPT_CONTRACT => {
            let answer = C_ACCEPT_CONTRACT::decode(packet)?;
            if answer.Type != CONTRACT {
                return Ok(None);
            }
            self::answer(players, parties, player, answer.Id, true)?;
            Ok(Some(Vec::new()))
        }
        opcode::C_REJECT_CONTRACT => {
            let answer = C_REJECT_CONTRACT::decode(packet)?;
            if answer.Type != CONTRACT {
                return Ok(None);
            }
            self::answer(players, parties, player, answer.Id, false)?;
            Ok(Some(Vec::new()))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            players.lock().cancel_duel_request(player, request.Id)?;
            Ok(Some(Vec::new()))
        }
        opcode::C_DUEL_CANCEL => {
            players.lock().withdraw_duel(player)?;
            Ok(Some(Vec::new()))
        }
        _ => Ok(None),
    }
}

async fn request(
    db: Database,
    players: &Players,
    sender: i32,
    name: &str,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(recipient) = find_player(players, name) else {
        return system_message("SMT_DUEL_NO_TARGET", &[]);
    };
    let Some(sender_name) = players.lock().players.get(&sender).map(|p| p.name.clone()) else {
        return Ok(Vec::new());
    };
    let (recipient_id, recipient_name) = (recipient.id, recipient.name.clone());
    let (blocked, blocked_by) = with_database(db, move |db| {
        let blocks = |owner, name: &str| db.blocks(owner, name).map_err(io::Error::other);
        Ok((
            blocks(sender, &recipient_name)?,
            blocks(recipient_id, &sender_name)?,
        ))
    })
    .await?;
    let target = [("UserName", recipient.name.as_str())];
    if blocked {
        return system_message("SMT_CANT_CONTRACT_BLOCK_USER", &target);
    }
    if blocked_by {
        return system_message("SMT_BANLIST_CANT_CONTRACT_YOUR_SMH", &target);
    }
    match players
        .lock()
        .request_duel(sender, recipient_id, Instant::now())?
    {
        Some(refusal) => system_message(refusal, &[]),
        None => Ok(Vec::new()),
    }
}

fn answer(
    players: &Players,
    parties: &Parties,
    player: i32,
    id: i32,
    accept: bool,
) -> io::Result<()> {
    let party: Vec<_> = parties
        .lock()
        .members(player)
        .iter()
        .map(|member| member.id)
        .collect();
    let mut online = players.lock();
    let ally = online
        .duel_sender(id)
        .is_some_and(|sender| party.contains(&sender));
    let relation = if ally {
        RELATION_PARTY
    } else {
        RELATION_NEUTRAL
    };
    online.answer_duel(player, id, accept, relation, Instant::now())
}
