// SPDX-License-Identifier: AGPL-3.0-only

//! Curated gameplay tables from `assets/game`, embedded at compile time.
//!
//! `tera-codegen datasheets` regenerates the balance tables. Each table is parsed once on first use;
//! a malformed table is a build defect, so parsing panics with the file and line.

mod area;
mod combat;
pub mod effects;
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
pub use progression::*;
pub use quest::*;
pub use services::*;
