// SPDX-License-Identifier: AGPL-3.0-only
//! Notice boards: everybody can leave one message a day on each, for all who come after.

use std::io;

use tera_protocol::{opcode, packets::*, wire::Packet};

use super::{
    interactions::has_walked_away,
    text::{fitted, plain_line},
};
use crate::{
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Messages on a board (GF `BoardData@listMaxCount`), and letters of one (GF
/// `SMT_BOARD_INPUT_MESSAGE`).
const MESSAGES: u32 = 500;
const LETTERS: usize = 80;

/// Opens the window at a board; the client asks for the messages then.
pub(crate) fn open(visit: &mut Visit, board: i32) -> io::Result<Vec<u8>> {
    visit.contracts.board = Some((board, visit.location()));
    S_OPEN_BOARD { Board: board }.encode()
}

/// Requests at the board that is open. Those for another one, or from too far away, get no answer.
pub(crate) async fn dispatch(
    db: Database,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let (board, text) = match code {
        opcode::C_BOARD_ITEM_LIST => (C_BOARD_ITEM_LIST::decode(packet)?.Board, None),
        opcode::C_REQUEST_WRITE_BOARD => (C_REQUEST_WRITE_BOARD::decode(packet)?.Board, None),
        _ => {
            let request = C_WRITE_BOARD::decode(packet)?;
            (request.Board, Some(plain_line(&request.Text)))
        }
    };
    let open = visit.contracts.board;
    let here = open.is_some_and(|(known, at)| known == board && !has_walked_away(visit, at));
    if !here || !visit.board_lists.allows(tokio::time::Instant::now()) {
        return Ok(Vec::new());
    }
    let player = visit.character().Id;
    if code == opcode::C_REQUEST_WRITE_BOARD {
        let allowed = with_database(db, move |db| {
            db.may_write_on_board(player, board)
                .map_err(io::Error::other)
        });
        let answer = S_REQUEST_WRITE_BOARD_RESULT {
            Board: board,
            Allowed: allowed.await?,
        };
        return Ok(vec![answer.encode()?]);
    }
    if let Some(text) = text {
        if !(1..=LETTERS).contains(&text.encode_utf16().count()) {
            return system_message("SMT_BOARD_WRITE_FAIL", &[]);
        }
        let written = with_database(db.clone(), move |db| {
            db.write_on_board(player, board, &text, MESSAGES)
                .map_err(io::Error::other)
        });
        if !written.await? {
            return system_message("SMT_BOARD_INPUT_WARNING_MESSAGE", &[]);
        }
    }
    let list = with_database(db, move |db| {
        let messages = db.board_messages(board, player).map_err(io::Error::other)?;
        let messages = messages.into_iter().map(|message| BoardMessage {
            Name: message.name,
            Text: message.text,
            Time: message.at,
        });
        // The oldest are left out when they do not fit.
        fitted(
            messages.collect(),
            |_| {},
            |messages| {
                S_BOARD_ITEM_LIST {
                    Messages: messages,
                    Board: board,
                }
                .encode()
            },
        )
    });
    Ok(vec![list.await?])
}
