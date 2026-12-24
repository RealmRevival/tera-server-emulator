// SPDX-License-Identifier: AGPL-3.0-only
//! "Reset all instances" (`C_RESET_ALL_DUNGEON`): the dungeons somebody has begin anew. A player
//! without a party does it at once, and so does everybody in a party with the dungeons made for
//! one player. For those of the party or raid the leader asks, and everybody who is there has to
//! agree ([`super::votes`]). The entries of the day stay used.

use std::io;

use super::{
    Directory,
    copies::{Asker, Reset},
    rolls::notice,
};
use crate::social::system_message;

/// What a player reads about its request.
fn told(reset: Reset) -> &'static str {
    match reset {
        Reset::Nothing => "SMT_YOU_CANT_RESET_DUNGEON_NO_NOTHING",
        Reset::Occupied => "SMT_DUNGEON_CANT_RESET",
        Reset::Done => "SMT_RESET_DUNGEON_GET_OUT",
    }
}

impl Directory {
    /// `player` wants its dungeons to begin anew. Returns the frames for it.
    pub fn ask_reset(&mut self, player: i32) -> io::Result<Vec<Vec<u8>>> {
        let own = self.reset_copies(Asker::Player(player));
        let Some(id) = self.group(player) else {
            return system_message(told(own), &[]);
        };
        let shared = match self.can_reset(Asker::Party(id)) {
            _ if self.runs.contains_key(&id) => Reset::Nothing,
            shared => shared,
        };
        let leads = self.groups[&id][0].id == player;
        let answer = match (shared, own) {
            (Reset::Nothing, own) => Some(own),
            (Reset::Occupied, _) if leads => Some(Reset::Occupied),
            (_, Reset::Nothing) => None,
            (_, own) => Some(own),
        };
        if leads && shared == Reset::Done {
            self.ask_party_reset(id)?;
        }
        let answer = answer.map(|answer| system_message(told(answer), &[]));
        Ok(answer.transpose()?.unwrap_or_default())
    }

    /// Party `id` has agreed: its dungeons begin anew, unless somebody has gone into one meanwhile.
    pub(super) fn reset_together(&mut self, id: u64) -> io::Result<()> {
        let done = told(self.reset_copies(Asker::Party(id)));
        for member in &self.groups[&id] {
            notice(member, done, &[])?;
        }
        Ok(())
    }
}
