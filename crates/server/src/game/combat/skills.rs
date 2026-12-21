// SPDX-License-Identifier: AGPL-3.0-only
//! Skill presses, connections, lock-on, cancel and the cast itself.

mod validation;
use validation::PreparedCast;
use validation::prepare_cast;
mod lifecycle;
pub(super) use lifecycle::{
    handle_action_location, handle_cancel_skill, handle_lockon, handle_release_press_skill,
};
mod connections;
use connections::chains_from_previous;
pub(super) use connections::connected_cast;
mod execution;
pub use execution::play_item_skill;
pub(super) use execution::play_skill;
mod movement;
mod projectile;
use projectile::{PROJECTILE_BODY_ALLOWANCE, aim_projectile};

use super::*;

/// How long a held charge or press skill lasts without a release.
const HELD_SKILL_LIMIT_MS: u64 = 8_000;
/// Safety cap on a held block; release or an empty stamina pool ends it first.
const HELD_BLOCK_LIMIT_MS: u64 = 3_600_000;

/// `S_CREST_MESSAGE` type for a skill whose cooldown a passive or glyph reset.
const CREST_MESSAGE_COOLDOWN_RESET: u32 = 6;

/// Most targets one lock-on skill can hold; the client enforces each skill's own limit.
pub(super) const MAX_LOCKED_TARGETS: usize = 16;
