// SPDX-License-Identifier: AGPL-3.0-only
//! The leaderboard window: 13 dungeons by the time their bosses take, and four battlegrounds
//! (`services/leaderboards.tsv`). The client only shows the rankings it hears of at login.
//! Whatever this server has no numbers for stays empty. What a time needs is in
//! `game/npcs/records.rs`.

use std::{io, time::Duration};

use tera_assets::{constant, leaderboards};
use tera_database::Board;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    npcs::WorldNpcs,
    persistence::{Database, with_database},
    social::system_chat,
    world::Visit,
};

const CLASSES: std::ops::Range<i32> = 0..13;

/// The running season. Its times go into a ranking of their own.
fn season() -> i32 {
    constant("leaderboard_season") as i32
}

/// The seasons a player can look at, the running one first.
fn seasons() -> impl Iterator<Item = i32> {
    let shown = constant("leaderboard_seasons_shown") as i32;
    (1..=season()).rev().take(shown.max(1) as usize)
}

/// Tells the client which rankings there are.
pub(crate) fn enter() -> io::Result<Vec<Vec<u8>>> {
    let contents = |kind: &'static str| {
        let boards = leaderboards()
            .iter()
            .filter(move |board| board.kind == kind);
        let contents = boards.zip(1..).map(|(board, place)| LeaderBoardContent {
            Rewards: Vec::new(),
            Id: board.content,
            Place: place,
        });
        contents.collect::<Vec<_>>()
    };
    let dungeons = contents("dungeon");
    let past = seasons().skip(1).map(|season| LeaderBoardPastSeason {
        Contents: dungeons
            .iter()
            .map(|content| LeaderBoardContentId { Id: content.Id })
            .collect(),
        Season: season,
    });
    Ok(vec![
        S_PVE_LEADER_BOARD_INFO {
            Past: past.collect(),
            Contents: dungeons.clone(),
            Season: season(),
            ..Default::default()
        }
        .encode()?,
        S_PVP_LEADER_BOARD_INFO {
            Contents: contents("battlefield"),
            Season: season(),
            ..Default::default()
        }
        .encode()?,
    ])
}

/// The ranking of dungeon times a request is about, if there is one.
fn board(season: i32, content: i32, class: i32) -> Option<Board> {
    let known =
        seasons().any(|one| one == season) && !tera_assets::ranked_bosses(content).is_empty();
    // The client has a number of its own for all classes.
    known.then_some(Board {
        season,
        continent: content,
        class: Some(class).filter(|class| CLASSES.contains(class)),
    })
}

pub(super) async fn dispatch(
    db: Database,
    visit: &Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let frame = match code {
        opcode::C_REQUEST_PVE_RANKING => {
            let asked = C_REQUEST_PVE_RANKING::decode(packet)?;
            let most = constant("leaderboard_places") as u32;
            let ranking = match board(asked.Season, asked.Content, asked.Class) {
                Some(board) => {
                    with_database(db, move |store| {
                        let ranking = store.dungeon_ranking(board, most);
                        ranking.map_err(io::Error::other)
                    })
                    .await?
                }
                None => Vec::new(),
            };
            let places = ranking
                .into_iter()
                .zip(1..)
                .map(|(one, rank)| PveRankingEntry {
                    Name: one.name,
                    Rank: rank,
                    TimeMs: one.time_ms,
                    Class: one.class,
                    ..Default::default()
                });
            S_PVE_RANKING_LIST {
                Places: places.collect(),
                Season: asked.Season,
                Content: asked.Content,
                Class: asked.Class,
            }
            .encode()?
        }
        opcode::C_REQUEST_USER_PVE_RANKING => {
            let asked = C_REQUEST_USER_PVE_RANKING::decode(packet)?;
            let most = constant("leaderboard_own_places") as u32;
            let own = match board(asked.Season, asked.Content, asked.Class) {
                Some(board) => {
                    with_database(db, move |store| {
                        let own = store.dungeon_rank(owner, board, most);
                        own.map_err(io::Error::other)
                    })
                    .await?
                }
                None => None,
            };
            let (rank, time) = own.unwrap_or_default();
            S_USER_PVE_RANKING {
                Season: asked.Season,
                Content: asked.Content,
                Class: asked.Class,
                Rank: rank as i32,
                TimeMs: time,
                ..Default::default()
            }
            .encode()?
        }
        opcode::C_REQUEST_PVP_RANKING => {
            let asked = C_REQUEST_PVP_RANKING::decode(packet)?;
            S_PVP_RANKING_LIST {
                Places: Vec::new(),
                Season: asked.Season,
                Content: asked.Content,
                Class: asked.Class,
            }
            .encode()?
        }
        opcode::C_REQUEST_USER_PVP_RANKING => {
            let asked = C_REQUEST_USER_PVP_RANKING::decode(packet)?;
            S_USER_PVP_RANKING {
                Season: asked.Season,
                Content: asked.Content,
                Class: asked.Class,
                ..Default::default()
            }
            .encode()?
        }
        _ => return Ok(Vec::new()),
    };
    Ok(vec![frame])
}

/// A time as players read it, such as 4:05.32.
fn shown(time: Duration) -> String {
    let (seconds, hundredths) = (time.as_secs(), time.subsec_millis() / 10);
    format!("{}:{:02}.{hundredths:02}", seconds / 60, seconds % 60)
}

/// Books the time of the attempt with which the player has just cleared the dungeon `continent`.
pub(crate) async fn on_clear(
    db: Database,
    npcs: &WorldNpcs,
    visit: &Visit,
    continent: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let Some(time) = npcs.lock().take_time(visit.world_space(), owner) else {
        return Ok(Vec::new());
    };
    let ms = time.as_millis() as i64;
    let best = with_database(db, move |store| {
        let best = store.record_dungeon_time(owner, season(), continent, ms);
        best.map_err(io::Error::other)
    });
    let ending = match best.await? {
        true => ", your best time of the season!",
        false => ".",
    };
    system_chat(&format!("Time against the bosses: {}{ending}", shown(time)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_like_those_of_the_window() {
        assert_eq!(shown(Duration::from_millis(245_329)), "4:05.32");
        assert_eq!(shown(Duration::from_millis(3_600_000)), "60:00.00");
    }

    #[test]
    fn only_known_rankings_are_looked_up() {
        assert_eq!(board(1, 9982, 3).unwrap().class, Some(3));
        for all in [14, 16, -1, i32::MAX] {
            assert_eq!(board(1, 9982, all).unwrap().class, None);
        }
        for (season, content) in [(0, 9982), (2, 9982), (1, 3205), (1, 37), (1, 13)] {
            assert_eq!(board(season, content, 0), None);
        }
    }

    #[test]
    fn the_client_hears_of_all_rankings_with_the_running_season_first() {
        let frames = enter().unwrap();
        let dungeons = S_PVE_LEADER_BOARD_INFO::decode(&frames[0]).unwrap();
        assert_eq!((dungeons.Season, dungeons.Contents.len()), (season(), 13));
        let last = S_PVP_LEADER_BOARD_INFO::decode(frames.last().unwrap()).unwrap();
        let ids: Vec<i32> = last.Contents.iter().map(|content| content.Id).collect();
        assert_eq!(ids, [37, 26, 10, 30]);
    }
}
