// SPDX-License-Identifier: AGPL-3.0-only
//! The number of hits in a row on the screen (`S_HIT_COMBO`). Every strike that costs somebody
//! HP counts once, however many it hits. Four seconds without one or a blow against the player
//! end it. Only the blow is told; after a pause the next strike begins with one again.

use std::time::Duration;
use tera_protocol::{packets::S_HIT_COMBO, wire::Packet};
use tokio::time::Instant;

#[derive(Clone, Default)]
pub struct Combo {
    hits: i32,
    last: Option<Instant>,
}

impl Combo {
    fn runs(&self, now: Instant) -> bool {
        let lasts = Duration::from_millis(tera_assets::constant("hit_combo_ms") as u64);
        self.last.is_some_and(|last| now < last + lasts)
    }

    /// A strike landed. Returns what the player sees now.
    pub(crate) fn count(&mut self, now: Instant) -> Option<Vec<u8>> {
        self.hits = if self.runs(now) {
            self.hits.saturating_add(1)
        } else {
            1
        };
        self.last = Some(now);
        S_HIT_COMBO { Hits: self.hits }.encode().ok()
    }

    pub(crate) fn hits(&self) -> i32 {
        self.hits
    }

    /// The player was struck. Returns what it sees now, if it had a combo.
    pub(crate) fn end(&mut self, now: Instant) -> Option<Vec<u8>> {
        let runs = self.runs(now);
        *self = Self::default();
        runs.then(|| S_HIT_COMBO { Hits: 0 }.encode().ok())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_seconds_or_a_blow_end_a_combo() {
        let mut combo = Combo::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let shown = |frame: Option<Vec<u8>>| frame.map(|it| S_HIT_COMBO::decode(&it).unwrap().Hits);
        assert_eq!(shown(combo.end(at(0))), None);
        assert_eq!(shown(combo.count(at(0))), Some(1));
        assert_eq!(shown(combo.count(at(3_999))), Some(2));
        assert_eq!(shown(combo.count(at(7_999))), Some(1));
        assert_eq!(shown(combo.count(at(8_000))), Some(2));
        assert_eq!(shown(combo.end(at(8_100))), Some(0));
        assert_eq!(shown(combo.end(at(8_200))), None);
        assert_eq!(shown(combo.count(at(8_300))), Some(1));
        assert_eq!(shown(combo.end(at(12_300))), None);
    }
}
