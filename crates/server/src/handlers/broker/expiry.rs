// SPDX-License-Identifier: AGPL-3.0-only
//! What happens to offers and sales by themselves after some days.

use std::{io, time::Duration};

use tera_protocol::sysmsg;

use crate::{
    handlers::mail,
    online::Players,
    persistence::{Database, with_database},
};

pub(super) const DAY_S: i64 = 86_400;
/// How often old offers are looked for, and how many go at once.
const SWEEP: Duration = Duration::from_secs(20);
const SWEEP_SIZE: u32 = 50;

/// Ends offers that have run for `days` and forgets old sales, until `closing` changes.
pub(crate) async fn sweep(
    db: Database,
    players: Players,
    days: i64,
    mut closing: tokio::sync::watch::Receiver<bool>,
) {
    let mut interval = tokio::time::interval(SWEEP);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = closing.changed() => break,
            _ = interval.tick() => {}
        }
        if let Err(error) = expire(db.clone(), &players, days).await {
            tracing::warn!("Expired offers: {error}");
        }
    }
}

async fn expire(db: Database, players: &Players, days: i64) -> io::Result<()> {
    let history = tera_assets::trade_broker().history_days * DAY_S;
    let sellers = with_database(db.clone(), move |store| {
        store
            .forget_sales(history, SWEEP_SIZE)
            .map_err(io::Error::other)?;
        store
            .expire_offers(days * DAY_S, SWEEP_SIZE, letter)
            .map_err(io::Error::other)
    })
    .await?;
    for seller in sellers {
        mail::notify(db.clone(), players, seller).await?;
    }
    Ok(())
}

/// Sender, title and text of the mail that brings an item back. The client puts its own words for
/// these, as for a system message (inferred: its mailbox reads both with the same routine).
fn letter(item: u32) -> [String; 3] {
    let name = format!("@item:{item}");
    [
        sysmsg::format("SMT_TRADEBROKER_EXPIRE_ITEM_NAME", &[]),
        sysmsg::format("SMT_TRADEBROKER_EXPIRE_ITEM_TITLE", &[]),
        sysmsg::format(
            "SMT_TRADEBROKER_EXPIRE_ITEM_CONTENTS",
            &[("ItemName", &name)],
        ),
    ]
}
