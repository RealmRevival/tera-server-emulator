// SPDX-License-Identifier: AGPL-3.0-only

//! Curated gameplay tables from `assets/game`, embedded at compile time.
//!
//! Each table is parsed once on first use;
//! a malformed table is a build defect, so parsing panics with the file and line.

mod air;
mod area;
mod battlegrounds;
mod combat;
mod crafting;
pub mod effects;
mod enchanting;
mod gathering;
mod noctenium;

mod fishing;
pub mod gm;
mod progression;
mod quest;
mod services;
mod table;
pub mod tables;
#[cfg(test)]
mod tests;

pub use air::*;
pub use area::*;
pub use battlegrounds::*;
pub use combat::*;
pub use crafting::*;
pub use enchanting::*;
pub use gathering::*;
pub use noctenium::*;

pub use fishing::*;
pub use progression::*;
pub use quest::*;
pub use services::*;

/// What whoever opens the game port to other computers has to know. The server log and the
/// launcher show it.
pub const OPEN_SERVER_WARNING: &str = "Accounts have no passwords: anybody who can reach this \
    server can play every character and use GM commands. Open it only to a trusted network or a \
    VPN, never to the internet.";
