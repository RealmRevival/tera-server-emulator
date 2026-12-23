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
    /// Says that the service is unavailable if `code` is the request of such a button. A request
    /// for a contract comes with its type.
    pub(crate) fn answer(
        &mut self,
        code: u16,
        contract: Option<i32>,
        now: Instant,
    ) -> io::Result<Vec<Vec<u8>>> {
        let told = |last| now.saturating_duration_since(last) < PAUSE;
        if !is_unavailable(code, contract) || self.last.is_some_and(told) {
            return Ok(Vec::new());
        }
        self.last = Some(now);
        super::social::system_message("SMT_CANNOT_USE_SERVICE", &[])
    }
}

fn is_unavailable(code: u16, contract: Option<i32>) -> bool {
    static BUTTONS: OnceLock<HashSet<(&'static str, Option<i32>)>> = OnceLock::new();
    let buttons = BUTTONS.get_or_init(|| {
        let rows = tera_assets::unavailable().iter();
        rows.map(|row| (row.request.as_str(), row.contract))
            .collect()
    });
    opcode::name(code).is_some_and(|name| buttons.contains(&(name, contract)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn only_requests_that_nobody_answers_are_unavailable() {
        let codes: HashMap<_, _> = (0..=u16::MAX)
            .filter_map(|code| Some((opcode::name(code)?, code)))
            .collect();
        let rows = tera_assets::unavailable();
        let mut seen = HashSet::new();
        for row in rows {
            let request = row.request.as_str();
            assert!(
                request.starts_with("C_") && !row.reason.is_empty(),
                "{row:?}"
            );
            assert!(seen.insert((request, row.contract)), "twice: {row:?}");
            let code = *codes.get(request).expect(request);
            assert!(is_unavailable(code, row.contract));
            let contract = code == opcode::C_REQUEST_CONTRACT;
            assert_eq!(contract, row.contract.is_some(), "{row:?}");
            assert!(
                contract || crate::handlers::Registry::routes(code).next().is_none(),
                "{request} has an answer now: delete its row in services/unavailable.tsv"
            );
        }
        assert!(!is_unavailable(opcode::C_REQUEST_CONTRACT, Some(4)));
        assert!(!is_unavailable(opcode::C_PONG, None));
    }

    #[test]
    fn one_message_is_enough_for_one_click() {
        let mut notices = Notices::default();
        let now = Instant::now();
        let mut told = |code, after| {
            let now = now + Duration::from_millis(after);
            notices.answer(code, None, now).unwrap().len()
        };
        assert_eq!(told(opcode::C_PONG, 0), 0);
        assert_eq!(told(opcode::C_REQUEST_PVE_RANKING, 0), 1);
        assert_eq!(told(opcode::C_REQUEST_PVP_RANKING, 500), 0);
        assert_eq!(told(opcode::C_REQUEST_PVP_RANKING, 1_000), 1);
    }
}
