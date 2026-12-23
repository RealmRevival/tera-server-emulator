// SPDX-License-Identifier: AGPL-3.0-only
//! The window of a trainer for learning skills (contract type 27). It only opens the window: the
//! client asks for the skills itself (`C_SKILL_LEARN_LIST`) and learns them with
//! `C_SKILL_LEARN_REQUEST`, as from the window that players open themselves.

use std::{
    io,
    sync::atomic::{AtomicI32, Ordering},
};

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{merchant, world::Visit};

pub(super) const CONTRACT: i32 = 27;
/// Moving this far from where the window was opened closes it, as with a shop.
const MAX_DISTANCE: f32 = 200.0;
static NEXT_ID: AtomicI32 = AtomicI32::new(110_000);

/// The open window of a player.
pub(crate) struct Window {
    contract: i32,
    opened_at: (i32, [f32; 3]),
}

/// Opens the window at a trainer. A shop that is open ends.
pub(crate) fn open(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = merchant::cancel_all(visit)?;
    let contract = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    frames.push(
        S_REQUEST_CONTRACT {
            SenderName: visit.character().Name.clone(),
            SenderId: visit.game_id(),
            Type: CONTRACT,
            Id: contract,
            ..Default::default()
        }
        .encode()?,
    );
    visit.contracts.training = Some(Window {
        contract,
        opened_at: visit.location(),
    });
    Ok(frames)
}

/// Closes the window, if it is open.
pub(crate) fn cancel(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(window) = visit.contracts.training.take() else {
        return Ok(Vec::new());
    };
    Ok(vec![
        S_CANCEL_CONTRACT {
            SenderId: visit.game_id(),
            Type: CONTRACT,
            Id: window.contract,
            ..Default::default()
        }
        .encode()?,
    ])
}

/// Closes the window once the player has moved away from where it was opened.
pub(crate) fn close_if_outside(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let (zone, xyz) = visit.location();
    let outside = visit.contracts.training.as_ref().is_some_and(|window| {
        let (opened_in, from) = window.opened_at;
        zone != opened_in || (xyz[0] - from[0]).hypot(xyz[1] - from[1]) >= MAX_DISTANCE
    });
    if outside {
        cancel(visit)
    } else {
        Ok(Vec::new())
    }
}

/// Answers the contract requests of this window; `None` leaves those of others alone.
pub(crate) fn contract(
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        // Only a trainer opens the window, by the server's contract.
        opcode::C_REQUEST_CONTRACT => {
            let ours = C_REQUEST_CONTRACT::decode(packet)?.Type == CONTRACT;
            Ok(ours.then(Vec::new))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            // A late answer to an older window leaves the new one open.
            let open = visit.contracts.training.as_ref();
            if open.is_some_and(|window| window.contract != request.Id) {
                return Ok(Some(Vec::new()));
            }
            cancel(visit).map(Some)
        }
        _ => Ok(None),
    }
}
