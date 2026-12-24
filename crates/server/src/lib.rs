// SPDX-License-Identifier: AGPL-3.0-only
mod config;
mod fallbacks;
mod frontend;
mod game;
mod handlers;
pub mod logging;
mod persistence;
mod runtime;
mod state;
mod timing;

pub use config::ServerConfig;
pub use game::terrain::install as install_geometry;
pub use persistence::Database;
pub use runtime::{RunningServer, spawn_server};

use frontend::{admission, http, packet_trace, session};
use game::{
    abnormality_rules, achievements, combat, damage, npcs, passive_conditions, progression,
    skill_effects, stat_sheet, stats, territory, vitals,
};
use handlers::{
    ace, channels, companions, consumables, dialog, dungeons, enchanting, fishing, gathering, gm,
    ingame_store, inventory, item_sections, lobby, merchant, quests, retry, services, social,
    teleports, work_objects,
};
use state::{
    actors, battlegrounds, duel, followers, group_duel, guild, matching, online, party, seat,
    trade, world,
};

const NPC_TICK_MS: u64 = 200;
