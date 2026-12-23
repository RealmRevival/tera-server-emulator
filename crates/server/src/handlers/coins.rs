// SPDX-License-Identifier: AGPL-3.0-only
//! Adventure coins: their growth, items that give some, and the lobby. What a dungeon takes is in
//! [`crate::dungeons`].

use std::{io, time::Duration};

use tera_database::{CoinItem, CoinRules, Coins, Store};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// What a character of `level` holds and gains.
pub(crate) fn rules(catalog: &RuntimeCatalog, level: i32) -> CoinRules {
    let row = catalog.adventure_coins.level(level);
    CoinRules {
        most: row.most,
        growth: row.growth,
        every_s: tera_assets::constant("adventure_coin_growth_sec") as i64,
    }
}

/// The coins of a character in the world, as the client knows them.
#[derive(Clone, Copy, Default)]
pub(crate) struct Purse {
    pub(crate) coins: Coins,
    grows_at: Option<Instant>,
}

impl Purse {
    pub(crate) fn new(coins: Coins) -> Self {
        let wait = |seconds: i64| Duration::from_secs(seconds.max(1) as u64);
        Self {
            coins,
            grows_at: coins.grows_in.map(|left| Instant::now() + wait(left)),
        }
    }

    /// When more coins grow.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.grows_at
    }

    pub(crate) fn frame(&self) -> io::Result<Vec<u8>> {
        S_PLAYER_CHANGE_ACTPOINT {
            Current: self.coins.amount,
            Max: self.coins.most,
        }
        .encode()
    }
}

/// Tells the player what it holds now.
pub(crate) fn changed(visit: &mut Visit, coins: Coins) -> io::Result<Vec<u8>> {
    visit.purse = Purse::new(coins);
    visit.purse.frame()
}

/// Books what has grown and tells the player.
pub(crate) async fn grow(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let coins = with_database(db, move |store| {
        store.coins(owner).map_err(io::Error::other)
    })
    .await?;
    Ok(vec![changed(visit, coins)?])
}

/// Uses an item that gives coins; `None` when `item` is not one.
pub(crate) async fn use_item(
    db: Database,
    catalog: std::sync::Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let skill = catalog.items.link_skill(item);
    let Some(coins) = skill.and_then(tera_assets::adventure_coin_skill) else {
        return Ok(None);
    };
    if visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    let owner = visit.character().Id;
    let used = with_database(db.clone(), move |store| {
        store
            .use_coin_item(owner, item, instance, coins)
            .map_err(io::Error::other)
    })
    .await?;
    Ok(Some(match used {
        CoinItem::NotHeld => Vec::new(),
        CoinItem::Full => system_message("SMT_ALREADY_MAXIMUM_ACTPOINT", &[])?,
        CoinItem::Used(held) => {
            let mut frames = vec![changed(visit, held)?];
            if coins > 0 {
                let point = coins.to_string();
                frames.extend(system_message(
                    "SMT_ACTPOINT_LOOTING",
                    &[("point", &point)],
                )?);
            }
            frames.extend(inventory::initial(db, catalog, visit).await?);
            frames
        }
    }))
}

/// The coins of the account's characters, which grow while the lobby is open.
pub(crate) fn lobby(store: &Store, account: &str) -> io::Result<Vec<u8>> {
    let coins = store.account_coins(account).map_err(io::Error::other)?;
    let characters = coins.into_iter().map(|(id, coins)| LobbyCoins {
        CharacterId: id,
        Current: coins.amount,
        Max: coins.most,
    });
    S_LOBBY_REFRESH_ACTPOINT {
        Characters: characters.collect(),
    }
    .encode()
}
