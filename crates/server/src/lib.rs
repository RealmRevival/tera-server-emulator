// SPDX-License-Identifier: AGPL-3.0-only
mod config;
mod fallbacks;
mod frontend;
mod game;
mod handlers;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod headless;
pub mod logging;
mod persistence;
mod runtime;
mod state;
#[cfg(test)]
mod tests;
mod timing;

pub use config::ServerConfig;
pub use persistence::Database;
pub use runtime::{RunningServer, spawn_server};

use frontend::{http, packet_trace, session};
use game::{
    achievements, combat, damage, npcs, passive_conditions, progression, stat_sheet, stats,
    territory, vitals,
};
use handlers::{
    companions, consumables, dialog, enchanting, gathering, gm, ingame_store, inventory,
    item_sections, lobby, merchant, quests, services, social, work_objects,
};
use state::{actors, online, party, world};

const NPC_TICK_MS: u64 = 200;
