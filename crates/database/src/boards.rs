// SPDX-License-Identifier: AGPL-3.0-only
//! Notice boards, on which characters leave messages.

use rusqlite::{Result, params};

use crate::Store;

const DAY: i64 = 86_400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardMessage {
    pub name: String,
    pub text: String,
    /// Unix seconds.
    pub at: i64,
}

impl Store {
    /// The messages of a board without those of whom `reader` blocks, the newest first.
    pub fn board_messages(&self, board: i32, reader: i32) -> Result<Vec<BoardMessage>> {
        self.connection
            .prepare_cached(
                "SELECT name,text,written_at FROM board_messages
                 WHERE board=?1 AND name NOT IN (SELECT blocked_name FROM character_blocked_users
                                                 WHERE character_id=?2)
                 ORDER BY id DESC",
            )?
            .query_map([board, reader], |row| {
                Ok(BoardMessage {
                    name: row.get(0)?,
                    text: row.get(1)?,
                    at: row.get(2)?,
                })
            })?
            .collect()
    }

    /// Whether `author` has left no message on this board today (UTC).
    pub fn may_write_on_board(&self, author: i32, board: i32) -> Result<bool> {
        self.connection
            .prepare_cached(
                "SELECT NOT EXISTS(SELECT 1 FROM board_messages WHERE author=?1 AND board=?2
                                   AND written_at/?3=server_time()/?3)",
            )?
            .query_row(params![author, board, DAY], |row| row.get(0))
    }

    /// Leaves a message; the oldest goes when there are more than `most`. `false` when `author`
    /// has written there today already.
    pub fn write_on_board(
        &mut self,
        author: i32,
        board: i32,
        text: &str,
        most: u32,
    ) -> Result<bool> {
        let tx = self.connection.transaction()?;
        let written = tx.execute(
            "INSERT INTO board_messages(board,author,name,text,written_at)
             SELECT ?2,id,name,?3,server_time() FROM characters WHERE id=?1
             AND NOT EXISTS(SELECT 1 FROM board_messages WHERE author=?1 AND board=?2
                            AND written_at/?4=server_time()/?4)",
            params![author, board, text, DAY],
        )?;
        tx.execute(
            "DELETE FROM board_messages WHERE board=?1 AND id<=(
                 SELECT id FROM board_messages WHERE board=?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
            params![board, most],
        )?;
        tx.commit()?;
        Ok(written == 1)
    }
}
