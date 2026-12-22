// SPDX-License-Identifier: AGPL-3.0-only

//! Curated gameplay tables from `assets/game`, embedded at compile time.
//!
//! Each table is parsed once on first use;
//! a malformed table is a build defect, so parsing panics with the file and line.

mod area;
mod combat;
pub mod effects;
mod enchanting;
pub mod gm;
mod progression;
mod quest;
mod services;
mod table;
pub mod tables;
#[cfg(test)]
mod tests;

pub use area::*;
pub use combat::*;
pub use enchanting::*;
pub use progression::*;
pub use quest::*;
pub use services::*;
