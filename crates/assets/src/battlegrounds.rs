// SPDX-License-Identifier: AGPL-3.0-only
//! The battlegrounds the server runs (`services/battlegrounds.tsv`). The client knows more of
//! them; those without a row are not offered.

use std::{sync::OnceLock, time::Duration};

use crate::table::{Row, rows};

/// Where a team begins, and the door that keeps it there until the battle begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TeamBase {
    pub xyz: [f32; 3],
    pub heading: i16,
    pub door: u32,
}

/// What the members of a team get at the end of a match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BattlegroundPay {
    /// Points of [`Battleground::reputation`].
    pub points: i32,
    /// How many of [`Battleground::item`].
    pub items: u32,
}

/// A battleground of rounds: a round is won when nobody of the other team is left.
#[derive(Clone, Debug, PartialEq)]
pub struct Battleground {
    pub id: i32,
    /// `BattleField@type` as the packets number it.
    pub kind: i32,
    pub continent: i32,
    /// Only for players who come alone; the server makes the teams. Otherwise a party is a team.
    pub solo: bool,
    pub team_size: usize,
    pub min_level: i32,
    pub max_level: i32,
    /// How long the doors stay closed before each round.
    pub prepare: Duration,
    /// The longest a round goes on.
    pub round: Duration,
    pub rounds: i32,
    pub rounds_to_win: i32,
    /// From the end of a round until everybody is back at its base.
    pub round_result: Duration,
    /// From the end of the match until everybody has to leave.
    pub exit: Duration,
    /// Until somebody who has been in a match may ask for another one.
    pub cooldown: Duration,
    /// Whoever does not move for so long in a round has deserted.
    pub idle: Duration,
    pub kill_points: i32,
    pub assist_points: i32,
    pub reputation: i32,
    pub item: u32,
    pub win: BattlegroundPay,
    /// Also for a draw.
    pub lose: BattlegroundPay,
    pub bases: [TeamBase; 2],
}

fn base(row: &Row, from: usize) -> TeamBase {
    let degrees: f32 = row.get(from + 3);
    TeamBase {
        xyz: [row.get(from), row.get(from + 1), row.get(from + 2)],
        heading: (degrees * 65_536.0 / 360.0) as i32 as i16,
        door: row.get(from + 4),
    }
}

/// Every battleground that is offered.
pub fn battlegrounds() -> &'static [Battleground] {
    static TABLE: OnceLock<Vec<Battleground>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::BATTLEGROUNDS)
            .map(|row| {
                let seconds = |column| Duration::from_secs(row.get(column));
                Battleground {
                    id: row.get(0),
                    kind: row.get(1),
                    continent: row.get(2),
                    solo: row.get::<u8>(3) != 0,
                    team_size: row.get(4),
                    min_level: row.get(5),
                    max_level: row.get(6),
                    prepare: seconds(7),
                    round: seconds(8),
                    rounds: row.get(9),
                    rounds_to_win: row.get(10),
                    round_result: seconds(11),
                    exit: seconds(12),
                    cooldown: seconds(13) * 60,
                    idle: seconds(14),
                    kill_points: row.get(15),
                    assist_points: row.get(16),
                    reputation: row.get(17),
                    win: BattlegroundPay {
                        points: row.get(18),
                        items: row.get(21),
                    },
                    lose: BattlegroundPay {
                        points: row.get(19),
                        items: row.get(22),
                    },
                    item: row.get(20),
                    bases: [base(&row, 23), base(&row, 28)],
                }
            })
            .collect()
    })
}

pub fn battleground(id: i32) -> Option<&'static Battleground> {
    battlegrounds().iter().find(|known| known.id == id)
}

/// Whether matches are fought on the continent `continent`.
pub fn is_battleground(continent: i32) -> bool {
    battlegrounds()
        .iter()
        .any(|known| known.continent == continent)
}
