// SPDX-License-Identifier: AGPL-3.0-only
//! What a player takes in the air of a mission: the client asks as soon as it is near enough,
//! the server decides. Several in a row are worth more.

use std::{collections::HashMap, io, time::Duration};

use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use super::Frames;
use crate::{npcs::Taker, session::ServerContext, world::Visit};

/// Emulator choice: how far, in time at its speed, a player may be from where the server knows
/// it when it takes something, and the least way for it.
const AHEAD_S: f32 = 1.0;
const AHEAD_LEAST: f32 = 200.0;

/// The row a player is in, and what it cannot take again yet.
#[derive(Default)]
pub(crate) struct Passing {
    row: Option<Row>,
    /// The NPCs and when the player can take what they have again.
    rests: HashMap<u64, Instant>,
    /// Those of them that are gone for this player until then.
    gone: HashMap<u64, Instant>,
}

#[derive(Clone, Copy)]
struct Row {
    combo: u32,
    count: u32,
    until: Instant,
}

impl Passing {
    /// The NPCs that are not there for the player, and until when.
    pub(crate) fn gone(&mut self, now: Instant) -> &HashMap<u64, Instant> {
        self.gone.retain(|_, until| *until > now);
        &self.gone
    }

    fn rested(&self, npc: u64, now: Instant) -> bool {
        self.rests.get(&npc).is_none_or(|until| *until <= now)
    }

    fn rest(&mut self, npc: u64, interval: Duration, for_each: bool, now: Instant) {
        self.rests.retain(|_, until| *until > now);
        self.rests.insert(npc, now + interval);
        if for_each {
            self.gone.insert(npc, now + interval);
        }
    }

    /// Goes on with the row of `combo` or begins a new one. Returns how long it is now.
    fn go_on(&mut self, combo: u32, chain: Duration, now: Instant) -> u32 {
        let row = self.row.filter(|row| row.combo == combo && now < row.until);
        let count = row.map_or(0, |row| row.count) + 1;
        self.row = Some(Row {
            combo,
            count,
            until: now + chain,
        });
        count
    }
}

/// The player takes what an NPC has to give in passing.
pub(super) fn take(
    ctx: &ServerContext,
    visit: &mut Visit,
    wanted: &C_TRY_NPC_INTERACTION,
) -> Frames {
    let (_, known) = visit.location();
    let here = [wanted.X, wanted.Y, wanted.Z];
    let away = (0..3).map(|axis| (here[axis] - known[axis]).powi(2));
    let away = away.sum::<f32>().sqrt();
    let ahead = (visit.pace(visit.soaring()) * AHEAD_S).max(AHEAD_LEAST);
    // The dead take nothing, and a client that is somewhere else hears nothing either.
    if visit.vitals().hp <= 0 || !away.is_finite() || away > ahead {
        return Ok(Vec::new());
    }
    let now = Instant::now();
    let player = visit.character().Id;
    let taken = {
        let who = Taker {
            player,
            here,
            flies: visit.soaring(),
            rested: visit.passing.rested(wanted.Npc, now),
            carries: &|id| visit.has_abnormality(id),
        };
        let mut npcs = ctx.npcs.lock();
        let online = ctx.players.lock();
        npcs.take(&online, &ctx.catalog, wanted.Npc, &who, now)
    };
    let taken = match taken {
        Ok(taken) => taken,
        Err(refusal) => return Ok(vec![result(wanted.Npc, refusal as i32)?]),
    };
    let object = taken.object;
    let passing = &mut visit.passing;
    passing.rest(wanted.Npc, taken.interval, object.for_each, now);
    let mut frames = vec![result(wanted.Npc, 0)?];
    let mut points = taken.points;
    if let Some(combo) = tera_assets::interaction_combo(object.combo) {
        let chain = Duration::from_millis(u64::from(combo.chain_ms));
        let count = passing.go_on(object.combo, chain, now);
        let extra = combo.extra(count);
        points += extra;
        let row = S_NPC_INTERACTION_COMBO_INFO {
            Npc: wanted.Npc,
            Count: count as i32,
            Points: taken.points,
            Extra: extra,
        };
        frames.push(row.encode()?);
    }
    {
        let mut npcs = ctx.npcs.lock();
        let points = (points as f64 * taken.rate).round() as i64;
        npcs.earn_in_passing(&mut ctx.players.lock(), player, points);
    }
    if let Some(lasts) = ctx.catalog.abnormality_duration(object.abnormality) {
        frames.extend(visit.apply_abnormality(object.abnormality, lasts)?);
    }
    if object.energy != 0.0 {
        frames.extend(visit.feed_wings(object.energy)?);
    }
    Ok(frames)
}

fn result(npc: u64, code: i32) -> io::Result<Vec<u8>> {
    S_INTERACTION_RESULT {
        Npc: npc,
        Taken: code == 0,
        Result: code,
    }
    .encode()
}

/// Where a flying NPC is.
pub(super) fn flight(ctx: &ServerContext, visit: &Visit, npc: u64) -> Frames {
    if !visit.visible_npcs.contains(&npc) {
        return Ok(Vec::new());
    }
    let space = visit.world_space();
    let flight = ctx.npcs.lock().flight_of(&ctx.catalog, space, npc);
    flight.map(|flight| flight.encode()).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_row_goes_on_in_time_and_begins_anew_with_another_kind() {
        let mut passing = Passing::default();
        let chain = Duration::from_secs(10);
        let mut take = |combo, after| {
            let now = Instant::now() + Duration::from_secs(after);
            passing.go_on(combo, chain, now)
        };
        assert_eq!([take(1, 0), take(1, 9), take(1, 18)], [1, 2, 3]);
        assert_eq!([take(2, 19), take(2, 20)], [1, 2]);
        assert_eq!([take(1, 21), take(1, 31)], [1, 1]);
    }
}
