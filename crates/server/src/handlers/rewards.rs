// SPDX-License-Identifier: AGPL-3.0-only
//! Presents for coming: one for each day an account logs in (`services/login_rewards.tsv`), and a
//! gift for players who return after a long time (`services/return_gifts.tsv`). Everything goes by
//! mail. Days begin with those of the Vanguard requests.
//!
//! The client claims the present of the day by itself as soon as it hears that one waits, and
//! opens the window. So it hears of it at login, and of a day that begins while it plays at its
//! next change of the map: no window opens in the middle of a fight.

use std::io;

use tera_assets::{constant, login_rewards, return_gift};
use tera_database::{LoginRewards, NewParcel};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    game::vanguard::{period, seconds_left},
    persistence::{Database, with_database},
    world::Visit,
};

const DAY_S: i64 = 86_400;
const RECEIVED: i32 = 2;

fn letter<'a>(sender: &'a str, title: &'a str, body: &'a str) -> NewParcel<'a> {
    NewParcel {
        sender,
        title,
        body,
        money: 0,
        item_id: 0,
        item_amount: 0,
    }
}

fn round() -> u32 {
    login_rewards().len() as u32
}

fn next_reset(now: i64) -> i64 {
    now + seconds_left(now, 0).0
}

/// The window of accumulated logins with all its presents.
fn presents(now: i64, state: LoginRewards) -> io::Result<Vec<u8>> {
    let days = login_rewards().iter().zip(1..);
    let days = days.map(|(present, day)| LoginRewardDay {
        Day: day,
        Item: present.item as i32,
        Amount: present.amount.into(),
        Highlight: present.highlight,
    });
    let next = next_reset(now);
    let begins = next - i64::from(state.number()) * DAY_S;
    S_START_STACK_ATTENDANCE_EVENT_INFO {
        Days: days.collect(),
        Start: begins,
        End: begins + i64::from(round()) * DAY_S,
        NextReset: next,
        DayCount: round() as i32,
        ..Default::default()
    }
    .encode()
}

/// Which presents the account has. The client claims the one that `waits` at once.
fn progress(state: LoginRewards, waits: bool) -> io::Result<Vec<u8>> {
    let days = (1..=state.claimed as i32).map(|day| LoginRewardState {
        Day: day,
        State: RECEIVED,
    });
    S_UPDATE_STACK_ATTENDANCE_EVENT_INFO {
        Days: days.collect(),
        Today: state.number() as i32,
        Waiting: waits.into(),
        ..Default::default()
    }
    .encode()
}

async fn logins(db: Database, owner: i32, day: i64) -> io::Result<LoginRewards> {
    with_database(db, move |store| {
        let state = store.login_rewards(owner, day, round());
        state.map_err(io::Error::other)
    })
    .await
}

/// Tells a player that enters a map what waits for it.
pub(crate) async fn enter(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let now = visit.clock.now();
    let day = period(now, 0).day;
    let mut frames = Vec::new();
    if visit.first_entry {
        let days = |name| constant(name) as i64 * DAY_S;
        let (away, open) = (days("return_after_days"), days("return_gift_days"));
        let returned = with_database(db.clone(), move |store| {
            let returned = store.account_comes(owner, away, open);
            returned.map_err(io::Error::other)
        });
        if returned.await? {
            frames.push(S_RETURN_USER::default().encode()?);
        }
    }
    if login_rewards().is_empty() || !visit.first_entry && visit.login_day == day {
        return Ok(frames);
    }
    (visit.login_day, visit.login_told) = (day, day);
    let state = logins(db, owner, day).await?;
    if visit.first_entry || !state.today {
        frames.push(presents(now, state)?);
        frames.push(progress(state, !state.today)?);
    }
    Ok(frames)
}

/// Tells a player in the world that a new day has begun.
pub(crate) fn tick(visit: &mut Visit) -> io::Result<Option<Vec<u8>>> {
    let now = visit.clock.now();
    // `login_day` stays, so that the next map brings the present.
    let begins = period(now, 0).day > visit.login_day && visit.login_day == visit.login_told;
    if login_rewards().is_empty() || !begins {
        return Ok(None);
    }
    visit.login_told = period(now, 0).day;
    let reset = S_UPDATE_STACK_ATTENDANCE_EVENT_RESET_TIME {
        NextReset: next_reset(now),
    };
    Ok(Some(reset.encode()?))
}

pub(super) async fn dispatch(
    db: Database,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let day = period(visit.clock.now(), 0).day;
    match code {
        opcode::C_RETURN_USER_GIFT => take_gift(db, visit).await,
        _ if !visit.entered() || login_rewards().is_empty() => Ok(Vec::new()),
        opcode::C_REQUEST_STACK_ATTENDANCE_EVENT_INFO_UPDATE => {
            let state = logins(db, owner, day).await?;
            Ok(vec![progress(state, !state.today)?])
        }
        opcode::C_REQUEST_STACK_ATTENDANCE_EVENT_REWARD => {
            let asked = C_REQUEST_STACK_ATTENDANCE_EVENT_REWARD::decode(packet)?.Day;
            let present = move |number: u32| {
                let present = login_rewards().get(number as usize - 1)?;
                (asked == number as i32).then_some((present.item, present.amount))
            };
            let claimed = with_database(db.clone(), move |store| {
                let letter = letter(
                    "Admin",
                    "Accumulated Login Reward",
                    "You received a reward!",
                );
                let claimed = store.claim_login_reward(owner, (day, round()), &letter, present);
                claimed.map_err(io::Error::other)
            })
            .await?;
            // Whatever came of it, nothing waits in the answer: the client would ask again at once.
            let Some(state) = claimed else {
                return Ok(vec![progress(logins(db, owner, day).await?, false)?]);
            };
            Ok(vec![
                progress(state, false)?,
                super::mail::counters(db, owner).await?,
            ])
        }
        _ => Ok(Vec::new()),
    }
}

/// Mails the gift for returning players, as the level of the character that asks has it.
async fn take_gift(db: Database, visit: &Visit) -> io::Result<Vec<Vec<u8>>> {
    let (owner, level) = (visit.character().Id, visit.character().Level);
    let Some(gift) = return_gift(level).filter(|_| visit.entered()) else {
        return Ok(Vec::new());
    };
    let open = constant("return_gift_days") as i64 * DAY_S;
    let given = with_database(db.clone(), move |store| {
        let body = "Welcome back! Here are a few things to help you settle in.";
        let letter = letter("Dougal", "Supplies for Those Who Returned", body);
        let given = store.claim_return_gift(owner, open, &letter, gift);
        given.map_err(io::Error::other)
    });
    if !given.await? {
        return Ok(Vec::new());
    }
    Ok(vec![
        S_RETURN_USER_REWARD_END::default().encode()?,
        super::mail::counters(db, owner).await?,
    ])
}
