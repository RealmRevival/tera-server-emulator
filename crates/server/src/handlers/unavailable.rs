// SPDX-License-Identifier: AGPL-3.0-only
//! Buttons of the client for systems that this server does not have. Without an answer nothing
//! happens at a click, and the player cannot tell why.

use std::{
    collections::HashSet,
    io,
    sync::OnceLock,
    time::Duration,
};
use tokio::time::Instant;

use tera_protocol::opcode;

/// One click can send several requests, and one message is enough for them.
const PAUSE: Duration = Duration::from_secs(1);

/// When the player was told last.
#[derive(Default)]
pub(crate) struct Notices {
    last: Option<Instant>,
}

impl Notices {
    /// Says that the service is unavailable if `code` is the request of such a button.
    pub(crate) fn answer(&mut self, code: u16, now: Instant) -> io::Result<Vec<Vec<u8>>> {
        let told = |last| now.saturating_duration_since(last) < PAUSE;
        if !is_unavailable(code) || self.last.is_some_and(told) {
            return Ok(Vec::new());
        }
        self.last = Some(now);
        super::social::system_message("SMT_CANNOT_USE_SERVICE", &[])
    }
}

fn is_unavailable(code: u16) -> bool {
    static NAMES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let rows = tera_assets::unavailable().iter();
        rows.map(|(request, _)| request.as_str()).collect()
    });
    opcode::name(code).is_some_and(|name| names.contains(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_requests_that_nobody_answers_are_unavailable() {
        let known: HashSet<_> = (0..=u16::MAX)
            .filter(|&code| is_unavailable(code))
            .filter_map(opcode::name)
            .collect();
        let rows = tera_assets::unavailable();
        assert!(!rows.is_empty());
        for (request, reason) in rows {
            assert!(request.starts_with("C_") && !reason.is_empty(), "{request}");
            assert!(
                known.contains(request.as_str()),
                "no request is called {request}"
            );
        }
        assert_eq!(known.len(), rows.len(), "a request is listed twice");
        for code in (0..=u16::MAX).filter(|&code| is_unavailable(code)) {
            assert!(
                crate::handlers::Registry::routes(code).next().is_none(),
                "{} has an answer now: delete its row in services/unavailable.tsv",
                opcode::name(code).unwrap()
            );
        }
    }

    #[test]
    fn one_message_is_enough_for_one_click() {
        let mut notices = Notices::default();
        let now = Instant::now();
        let mut told = |code, after| {
            let frames = notices
                .answer(code, now + Duration::from_millis(after))
                .unwrap();
            frames.len()
        };
        assert_eq!(told(opcode::C_PONG, 0), 0);
        assert_eq!(told(opcode::C_REQUEST_PVE_RANKING, 0), 1);
        assert_eq!(told(opcode::C_REQUEST_PVP_RANKING, 500), 0);
        assert_eq!(told(opcode::C_REQUEST_PVP_RANKING, 1_000), 1);
    }
}
