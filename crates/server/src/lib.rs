// SPDX-License-Identifier: AGPL-3.0-only
mod achievements;
mod actors;
mod combat;
mod companions;
mod consumables;
mod damage;
mod dialog;
mod enchanting;
mod fallbacks;
mod gathering;
mod gm;
mod handlers;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod headless;
mod http;
mod inventory;
mod item_sections;
mod lobby;
pub mod logging;
mod merchant;
mod npcs;
mod online;
mod packet_trace;
mod party;
mod passive_conditions;
mod peers;
mod persistence;
mod progression;
mod quests;
mod services;
mod session;
mod social;
mod stat_sheet;
mod stats;
mod territory;
#[cfg(test)]
mod tests;
mod timing;
mod vitals;
mod work_objects;
mod world;

mod config;
mod runtime;
pub use config::ServerConfig;
pub use persistence::Database;
pub use runtime::{RunningServer, spawn_server};

const NPC_TICK_MS: u64 = 200;
