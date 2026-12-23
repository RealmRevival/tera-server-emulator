// SPDX-License-Identifier: AGPL-3.0-only
//! Skill presses, connections, lock-on, cancel and the cast itself.

mod cooldowns;
pub(super) use cooldowns::{Debt, settle_debts};
pub(crate) use cooldowns::{change_cooldowns, close_chains, reset_cooldowns, show_cooldowns};
use cooldowns::{debt_of, forgive, owed};
mod validation;
use validation::PreparedCast;
use validation::prepare_cast;
pub(crate) use validation::shorten_cooldowns;
pub(super) use validation::start_cooldown;
use validation::{cooldown_time, crest_message};
mod lifecycle;
pub(super) use lifecycle::{
    handle_action_location, handle_cancel_skill, handle_lockon, handle_release_press_skill,
    stop_action,
};
mod connections;
use connections::chains_from_previous;
pub(super) use connections::{connected_cast, opened_by};
mod execution;
pub(super) use execution::{Aim, clear_range, end_cast, launch_due, play_skill, scale_ms};
pub use execution::{Reading, ScrollEffect, play_item_skill, read_scroll};
pub use lifecycle::settle_block;
mod motion;
pub(crate) use motion::Motion;
pub(super) use motion::{StageMove, follow};
mod movement;
mod projectile;
use projectile::{PROJECTILE_BODY_ALLOWANCE, aim_projectile, shot_targets};

use super::*;

/// How long after its end an action still opens the next skill of its chain (emulator choice):
/// the client plays the action later than the server by the way of the packets.
const CHAIN_LATENCY: Duration = Duration::from_millis(250);

/// How much longer a client may ask by name for the next step of its chain, as it does for basic
/// attacks. In a recording of the GF client it still went on 657 ms after the end of a step, and
/// began anew from 1,126 ms on.
const CHAIN_MEMORY: Duration = Duration::from_secs(1);
/// How long a held charge or press skill lasts without a release.
const HELD_SKILL_LIMIT_MS: u64 = 8_000;
/// Safety cap on a held block; release or an empty stamina pool ends it first.
const HELD_BLOCK_LIMIT_MS: u64 = 3_600_000;

/// `S_CREST_MESSAGE` type for a skill whose cooldown a passive or glyph reset.
const CREST_MESSAGE_COOLDOWN_RESET: u32 = 6;
/// `S_CREST_MESSAGE` type for a cast that a glyph made free of MP.
const CREST_MESSAGE_FREE_MP: u32 = 7;

/// Most targets one lock-on skill can hold; the client enforces each skill's own limit.
pub(super) const MAX_LOCKED_TARGETS: usize = 16;
