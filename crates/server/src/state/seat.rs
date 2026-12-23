// SPDX-License-Identifier: AGPL-3.0-only
//! One session at a time plays a character. A line that broke without a word leaves its session
//! in the world for minutes, so whoever selects the character again takes it over (an emulator
//! choice): the old session is told to leave, and the new one waits until it has saved the
//! character.

use std::{collections::HashMap, sync::Arc, time::Duration};

use parking_lot::Mutex;
use tokio::{
    sync::{OwnedMutexGuard, watch},
    time::Instant,
};

/// The shortest time between two takeovers of a character. Two clients that log in by themselves
/// would push each other out without end.
const PAUSE: Duration = Duration::from_secs(3);
/// How long a session waits for another one to leave a character.
const PATIENCE: Duration = Duration::from_secs(10);

/// The seats of all characters selected since the start.
#[derive(Clone)]
pub(crate) struct Seats {
    places: Arc<Mutex<HashMap<i32, Arc<Place>>>>,
    pause: Duration,
    patience: Duration,
}

/// Why a session does not get a character.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Another session has asked for it after this one.
    Newer,
    /// Whoever plays it does not leave.
    Taken,
}

struct Place {
    free: Arc<tokio::sync::Mutex<()>>,
    asked: watch::Sender<Asked>,
}

/// Sessions are numbered in the order in which they ask for a character.
#[derive(Default)]
struct Asked {
    /// The last one that came. Those that still wait give up for it.
    last: u64,
    /// The last one that pushes: the sessions before it leave.
    pushing: u64,
    pushed_at: Option<Instant>,
}

/// Holds a character for a session until it is dropped.
pub(crate) struct Seat {
    _taken: OwnedMutexGuard<()>,
    takeover: Takeover,
}

/// Tells the session of a character that another one takes it over.
#[derive(Clone)]
pub(crate) struct Takeover {
    number: u64,
    asked: watch::Receiver<Asked>,
}

impl Default for Seats {
    fn default() -> Self {
        Self::with(PAUSE, PATIENCE)
    }
}

impl Seats {
    fn with(pause: Duration, patience: Duration) -> Self {
        Self {
            places: Arc::default(),
            pause,
            patience,
        }
    }

    /// Waits until nobody plays `character` any more, and tells whoever does to leave.
    pub(crate) async fn take(&self, character: i32) -> Result<Seat, Refusal> {
        let place = {
            let mut places = self.places.lock();
            let place = places.entry(character).or_insert_with(|| {
                Arc::new(Place {
                    free: Arc::default(),
                    asked: watch::Sender::new(Asked::default()),
                })
            });
            place.clone()
        };
        let mut number = 0;
        place.asked.send_modify(|asked| {
            asked.last += 1;
            number = asked.last;
        });
        let mut newer = place.asked.subscribe();
        let push_at = newer.borrow().pushed_at.map(|last| last + self.pause);
        let push = async {
            if let Some(push_at) = push_at {
                tokio::time::sleep_until(push_at).await;
            }
            place.asked.send_modify(|asked| {
                asked.pushing = number;
                asked.pushed_at = Some(Instant::now());
            });
            std::future::pending::<()>().await;
        };
        let seat = |taken| Seat {
            _taken: taken,
            takeover: Takeover {
                number,
                asked: place.asked.subscribe(),
            },
        };
        tokio::select! {
            biased;
            _ = newer.wait_for(|asked| asked.last > number) => Err(Refusal::Newer),
            taken = place.free.clone().lock_owned() => Ok(seat(taken)),
            () = tokio::time::sleep(self.patience) => Err(Refusal::Taken),
            () = push => Err(Refusal::Taken),
        }
    }
}

impl Seat {
    pub(crate) fn takeover(&self) -> Takeover {
        self.takeover.clone()
    }
}

impl Takeover {
    /// Waits until another session takes the character over.
    pub(crate) async fn pushed(&mut self) {
        let number = self.number;
        let pushed = self.asked.wait_for(|asked| asked.pushing > number);
        if pushed.await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{pin::Pin, task::Context};

    const HOUR: Duration = Duration::from_secs(3_600);

    /// Polls `future` once.
    fn is_pending(future: Pin<&mut impl Future>) -> bool {
        let mut context = Context::from_waker(std::task::Waker::noop());
        future.poll(&mut context).is_pending()
    }

    fn stays(seat: &Seat) -> bool {
        is_pending(std::pin::pin!(seat.takeover().pushed()))
    }

    #[tokio::test]
    async fn the_last_session_that_asks_gets_the_character_once_it_is_free() {
        let seats = Seats::with(Duration::ZERO, HOUR);
        let first = seats.take(1).await.unwrap();
        // Somebody else's character is another matter.
        drop(seats.take(2).await.unwrap());
        assert!(stays(&first));

        let mut second = std::pin::pin!(seats.take(1));
        assert!(is_pending(second.as_mut()), "the first is still there");
        first.takeover().pushed().await;
        let mut third = std::pin::pin!(seats.take(1));
        assert!(is_pending(third.as_mut()));
        assert_eq!(second.await.err(), Some(Refusal::Newer));
        drop(first);
        assert!(stays(&third.await.unwrap()));
    }

    #[tokio::test]
    async fn two_clients_cannot_push_each_other_out_without_a_pause() {
        let seats = Seats::with(HOUR, HOUR);
        let first = seats.take(1).await.unwrap();
        let mut second = std::pin::pin!(seats.take(1));
        assert!(is_pending(second.as_mut()));
        assert!(!stays(&first), "the first takeover is at once");
        drop(first);
        let second = second.await.unwrap();
        let mut third = std::pin::pin!(seats.take(1));
        assert!(is_pending(third.as_mut()));
        assert!(stays(&second), "the next one has to wait");
        // Who leaves by itself makes room at once.
        drop(second);
        assert!(third.await.is_ok());
    }

    #[tokio::test]
    async fn nobody_waits_for_ever_for_a_session_that_does_not_leave() {
        let seats = Seats::with(Duration::ZERO, Duration::ZERO);
        // A free character is had at once, however little patience there is.
        let first = seats.take(1).await.unwrap();
        assert_eq!(seats.take(1).await.err(), Some(Refusal::Taken));
        drop(first);
        assert!(seats.take(1).await.is_ok());
    }
}
