// SPDX-License-Identifier: AGPL-3.0-only
//! The time that decides when items and skills end. A computer clock that is set wrong or jumps
//! must never cost a player an item, so the store reads it once, at the start, counts on by
//! itself, and remembers how far it came. A long pause is believed only when a later start
//! confirms it. The rules are an emulator choice.

use crate::Store;
use rusqlite::{OptionalExtension, Result, functions::FunctionFlags, params};
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The longest pause between two runs that is believed at once.
const PAUSE_S: i64 = 3 * 86_400;
/// How much later a start must be, by the computer's own clock, to confirm a longer pause. A clock
/// that was wrong once and is right again shows an earlier time instead.
const PROOF_S: i64 = 6 * 3_600;

/// Tells the time of a store. All copies agree, also after [`Clock::set`].
#[derive(Clone)]
pub struct Clock(Arc<Mutex<State>>);

/// Counts the time that passes, from any point on.
type Counter = Arc<dyn Fn() -> Duration + Send + Sync>;

struct State {
    counter: Counter,
    /// Unix seconds at `since`.
    time: i64,
    /// How many seconds the server had run, in all its runs, at `since`.
    ran: i64,
    /// The counter at that moment; `None` while the clock stands still.
    since: Option<Duration>,
}

impl State {
    fn passed(&self) -> i64 {
        self.since.map_or(0, |since| {
            (self.counter)().saturating_sub(since).as_secs() as i64
        })
    }
}

impl Clock {
    pub(crate) fn new() -> Self {
        let started = Instant::now();
        let counter: Counter = Arc::new(move || started.elapsed());
        Self(Arc::new(Mutex::new(State {
            time: computer_time(),
            ran: 0,
            since: Some(counter()),
            counter,
        })))
    }

    fn with<T>(&self, use_it: impl FnOnce(&mut State) -> T) -> T {
        use_it(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The time in Unix seconds.
    pub fn now(&self) -> i64 {
        self.with(|state| state.time + state.passed())
    }

    /// The time in Unix milliseconds.
    pub fn now_ms(&self) -> i64 {
        self.with(|state| {
            let passed = state.since.map_or(Duration::ZERO, |since| {
                (state.counter)().saturating_sub(since)
            });
            state.time * 1_000 + passed.as_millis() as i64
        })
    }

    /// How many seconds the server has run, in all its runs. No clock can change it.
    pub fn ran(&self) -> i64 {
        self.with(|state| state.ran + state.passed())
    }

    fn start(&self, time: i64, ran: i64) {
        self.with(|state| {
            let since = Some((state.counter)());
            (state.time, state.ran, state.since) = (time, ran, since);
        });
    }

    /// Goes on from the present time by `counter`, the clock of whoever uses the store: what ends
    /// here and what ends there then ends together.
    pub fn count_by(&self, counter: impl Fn() -> Duration + Send + Sync + 'static) {
        self.with(|state| {
            let passed = state.passed();
            state.time += passed;
            state.ran += passed;
            state.since = state.since.map(|_| counter());
            state.counter = Arc::new(counter);
        });
    }

    /// Goes on from `time`.
    pub fn set(&self, time: i64) {
        self.start(time, self.ran());
    }

    /// Stands still at `time` until it is set. For tests.
    pub fn stop(&self, time: i64) {
        let ran = self.ran();
        self.with(|state| (state.time, state.ran, state.since) = (time, ran, None));
    }
}

/// What the computer's clock says, in Unix seconds.
pub fn computer_time() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}

/// How the time of a run was set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockStart {
    /// What the computer clock says, in Unix seconds.
    pub computer: i64,
    /// What the store goes by. The same, unless the computer clock looks wrong.
    pub used: i64,
    /// A later time that the computer clock claimed and that no other start has confirmed yet.
    pub claimed: Option<i64>,
}

impl ClockStart {
    /// `seen` is the last time the store knew, `claimed` what an earlier start left open.
    fn new(computer: i64, seen: Option<i64>, claimed: Option<i64>) -> Self {
        let mut start = Self {
            computer,
            used: computer,
            claimed: None,
        };
        let Some(seen) = seen else {
            return start;
        };
        // The clock went on from what it had claimed, so that pause was real.
        let confirmed = claimed.filter(|&claimed| computer >= claimed + PROOF_S);
        let from = confirmed.map_or(seen, |claimed| claimed.max(seen));
        if computer < from {
            start.used = from;
        } else if computer - from > PAUSE_S {
            start.used = from;
            // The first claim stays, or a server that is started often would never confirm it.
            let open = claimed.filter(|&claimed| confirmed.is_none() && claimed <= computer);
            start.claimed = Some(open.unwrap_or(computer));
        }
        start
    }
}

impl Store {
    /// What this store goes by. Whoever sends a client a time takes it from here too, or the
    /// client shows a wrong rest for everything that ends.
    pub fn clock(&self) -> Clock {
        self.clock.clone()
    }

    /// Leaves it to the computer when changes reach the disk. A crash of the computer may lose or
    /// break the file, so this is for tests, whose files go anyway.
    pub fn write_carelessly(&self) -> Result<()> {
        self.connection.execute_batch("PRAGMA synchronous=OFF;")
    }

    /// Starts the time of this run. From here on jumps of the computer clock change nothing.
    pub fn start_clock(&self) -> Result<ClockStart> {
        self.start_clock_at(computer_time())
    }

    pub(crate) fn start_clock_at(&self, computer: i64) -> Result<ClockStart> {
        let row: Option<(i64, i64, Option<i64>)> = self
            .connection
            .query_row("SELECT seen_at,ran,claimed FROM server_time", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        let (seen, ran, claimed) = match row {
            Some((seen, ran, claimed)) => (Some(seen), ran, claimed),
            // A database from before this table knows when somebody last played. A wrong clock may
            // have written that, so only an earlier time counts.
            None => {
                let played: Option<i64> = self.connection.query_row(
                    "SELECT MAX(last_logout_time) FROM characters WHERE last_logout_time<=?1",
                    [computer],
                    |row| row.get(0),
                )?;
                (played, 0, None)
            }
        };
        let start = ClockStart::new(computer, seen, claimed);
        self.clock.start(start.used, ran);
        self.keep_time()?;
        self.connection
            .execute("UPDATE server_time SET claimed=?1", [start.claimed])?;
        Ok(start)
    }

    /// Takes the time of the computer, whatever the store went by. For the operator, who knows
    /// that the computer's clock is right. Returns the time that counted before.
    pub fn trust_computer_clock(&self) -> Result<i64> {
        self.trust_clock_at(computer_time())
    }

    pub(crate) fn trust_clock_at(&self, computer: i64) -> Result<i64> {
        let before = self.clock.now();
        let tx = self.connection.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO server_time(id,seen_at,ran) VALUES (1,?1,?2)
             ON CONFLICT(id) DO UPDATE SET seen_at=excluded.seen_at,ran=excluded.ran,claimed=NULL",
            params![computer, self.clock.ran()],
        )?;
        if computer < before {
            Self::clock_set_back(&tx, computer)?;
        }
        tx.commit()?;
        self.clock.set(computer);
        Ok(before)
    }

    /// Hands the clock to SQL, for statements deep inside a transaction.
    pub(crate) fn publish_clock(&self) -> Result<()> {
        let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY;
        let clock = self.clock();
        self.connection.create_scalar_function(
            "server_time",
            0,
            flags,
            move |_| Ok(clock.now()),
        )?;
        let clock = self.clock();
        self.connection
            .create_scalar_function("server_ran", 0, flags, move |_| Ok(clock.ran()))
    }

    /// Remembers the time for the next start. It never goes back.
    pub fn keep_time(&self) -> Result<()> {
        self.connection.execute(
            "INSERT INTO server_time(id,seen_at,ran) VALUES (1,server_time(),server_ran())
             ON CONFLICT(id) DO UPDATE
             SET seen_at=MAX(seen_at,excluded.seen_at),ran=MAX(ran,excluded.ran)",
            [],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    const SEEN: i64 = 1_800_000_000;

    #[test]
    fn a_long_pause_counts_once_a_second_start_confirms_it() {
        let start = |computer, claimed| {
            let start = ClockStart::new(computer, Some(SEEN), claimed);
            (start.used - SEEN, start.claimed.map(|time| time - SEEN))
        };
        assert_eq!(ClockStart::new(1_000, None, None).used, 1_000);
        // The longest pause that counts at once, and one second more.
        assert_eq!(start(SEEN + 3 * DAY, None), (3 * DAY, None));
        let pause = 3 * DAY + 1;
        assert_eq!(start(SEEN + pause, None), (0, Some(pause)));
        // Behind, like a computer with an empty battery.
        assert_eq!(start(SEEN - 1, None), (0, None));
        assert_eq!(start(0, None), (0, None));

        // A year ahead, and right again at the next start, with or without a day between.
        let claim = Some(SEEN + 365 * DAY);
        assert_eq!(start(SEEN + 365 * DAY, None), (0, Some(365 * DAY)));
        assert_eq!(start(SEEN + 600, claim), (600, None));
        assert_eq!(start(SEEN + DAY, claim), (DAY, None));

        // Really away for three weeks. Restarts within six hours prove nothing.
        let claim = Some(SEEN + 21 * DAY);
        let soon = SEEN + 21 * DAY + 3_600;
        assert_eq!(start(soon, claim), (0, Some(21 * DAY)));
        let next = SEEN + 22 * DAY;
        assert_eq!(start(next, claim), (22 * DAY, None));
        // The next start is three weeks later again, or shows a wrong clock: the first pause
        // counts, the second one has to be confirmed.
        let later = SEEN + 42 * DAY;
        assert_eq!(start(later, claim), (21 * DAY, Some(42 * DAY)));
    }

    #[test]
    fn the_time_survives_a_restart_and_does_not_go_back() {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let first = db.start_clock().unwrap();
        assert!((first.used - computer_time()).abs() < 5 && first.used == first.computer);
        db.clock().stop(first.used + 5_000);
        db.keep_time().unwrap();
        db.clock().stop(first.used + 10);
        db.keep_time().unwrap();
        let next = db.start_clock().unwrap();
        assert_eq!(next.used, first.used + 5_000);
        assert!((db.clock().now() - next.used).abs() < 5);
        // The operator knows better, in both directions.
        let before = db.trust_computer_clock().unwrap();
        assert!((before - next.used).abs() < 5);
        assert!((db.clock().now() - computer_time()).abs() < 5);
        assert!((db.start_clock().unwrap().used - computer_time()).abs() < 5);
    }

    #[test]
    fn the_running_time_does_not_follow_the_clock() {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.start_clock_at(SEEN).unwrap();
        db.connection
            .execute("UPDATE server_time SET ran=1000", [])
            .unwrap();
        db.start_clock_at(SEEN + DAY).unwrap();
        db.clock().set(SEEN + 300 * DAY);
        assert!((1_000..1_005).contains(&db.clock().ran()));
        let sql: i64 = db
            .connection
            .query_row("SELECT server_time()-server_ran()", [], |row| row.get(0))
            .unwrap();
        assert!((sql - (SEEN + 300 * DAY - 1_000)).abs() < 5);
    }

    #[test]
    fn a_clock_a_year_ahead_costs_no_item() {
        const DRESS: u32 = 10;
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let user = tera_protocol::packets::C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("one", &user).unwrap());
        db.connection
            .execute("UPDATE characters SET last_logout_time=?1", [SEEN])
            .unwrap();
        db.limit_lifetimes(|_| Some(30 * DAY)).unwrap();
        db.start_clock_at(SEEN).unwrap();
        db.grant_loot(1, DRESS, 1, 0).unwrap().unwrap();
        let end = SEEN + 30 * DAY;
        let bag = |db: &Store| -> Vec<Option<i64>> {
            let items = db.items(1, crate::Container::Inventory).unwrap();
            items.iter().map(|item| item.ends_at).collect()
        };
        // One start with the wrong clock, a session, and a start with the right one.
        for computer in [SEEN + 365 * DAY, SEEN + 600] {
            db.start_clock_at(computer).unwrap();
            assert!(db.end_items(1, |_| false).unwrap().items.is_empty());
            db.keep_time().unwrap();
            assert_eq!(bag(&db), [Some(end)]);
        }
        // Wrong for a whole day: the item ends, but it is not lost, and with the right clock it
        // comes back with the end it had.
        for computer in [SEEN + 365 * DAY, SEEN + 366 * DAY] {
            db.start_clock_at(computer).unwrap();
            db.end_items(1, |_| false).unwrap();
        }
        assert!(bag(&db).is_empty());
        db.start_clock_at(SEEN + 2 * DAY).unwrap();
        db.trust_clock_at(SEEN + 2 * DAY).unwrap();
        assert_eq!(db.return_ended_items(1, None).unwrap(), 1);
        let parcels = db.full_parcels(1, 10).unwrap();
        db.claim_parcels(1, &parcels).unwrap();
        assert!(db.end_items(1, |_| false).unwrap().items.is_empty());
        assert_eq!(bag(&db), [Some(end)]);
    }

    #[test]
    fn an_older_database_goes_by_the_last_logout() {
        let start = |logout: i64, computer| {
            let db = Store::open(std::path::Path::new(":memory:")).unwrap();
            let user = tera_protocol::packets::C_CREATE_USER {
                Name: "Alice".into(),
                ..Default::default()
            };
            assert!(db.create("one", &user).unwrap());
            db.connection
                .execute("UPDATE characters SET last_logout_time=?1", [logout])
                .unwrap();
            db.start_clock_at(computer).unwrap().used
        };
        assert_eq!(start(SEEN, SEEN + DAY), SEEN + DAY);
        assert_eq!(start(SEEN, SEEN + 365 * DAY), SEEN);
        assert_eq!(start(SEEN + 365 * DAY, SEEN), SEEN);
    }
}
