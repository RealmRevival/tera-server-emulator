// SPDX-License-Identifier: AGPL-3.0-only
//! Resting at a campfire.
//!
//! The world tells everybody near a campfire of it once a second. Whoever rests there gets HP
//! back, its skills cool down faster and the time of some effects stands still. The client works
//! the last two out by itself, from the kind of campfire in its status, so the server has to
//! count in the same way.

use tera_assets::Campfire;
use tokio::time::Instant;

use super::*;

/// Who has not heard of its campfire for so long has left it: one lost word ends nothing.
const HEARD_WITHIN: Duration = Duration::from_millis(2_500);

#[derive(Clone, Copy)]
pub(crate) struct Rest {
    fire: &'static Campfire,
    heard: Instant,
    /// Until when cooldowns and effects have been counted.
    counted: Instant,
    /// When HP come back next.
    heals: Instant,
}

impl Visit {
    /// The kind of campfire the player rests at, or 0.
    pub(super) fn campfire(&self) -> u32 {
        self.rest.map_or(0, |rest| rest.fire.kind)
    }

    /// Whether the player or somebody of its group near it fights: nobody rests then.
    fn group_fights(&self) -> bool {
        let (squad, space) = (self.squad(), self.world_space());
        let online = self.online.lock();
        squad
            .iter()
            .filter_map(|id| online.players.get(id))
            .any(|player| player.in_combat && space.contains_player(player))
    }

    /// The player is near `fire`.
    pub(crate) fn near_campfire(&mut self, fire: &'static Campfire) -> io::Result<Vec<Vec<u8>>> {
        let fights = self.combat.in_combat();
        if fights || self.vitals().hp <= 0 || self.airborne() {
            return self.leave_campfire();
        }
        if self.group_fights() {
            let was = std::mem::replace(&mut self.kept_from_fire, true);
            let mut frames = self.leave_campfire()?;
            if !was {
                frames.extend(crate::social::system_message("SMT_RELAX_COMBAT", &[])?);
            }
            return Ok(frames);
        }
        self.kept_from_fire = false;
        let now = Instant::now();
        if let Some(rest) = self
            .rest
            .as_mut()
            .filter(|rest| rest.fire.kind == fire.kind)
        {
            rest.heard = now;
            self.count_rest();
            return self.warm_up(now);
        }
        self.count_rest();
        self.rest = Some(Rest {
            fire,
            heard: now,
            counted: now,
            heals: now + fire.heals_every,
        });
        self.show_rest()
    }

    fn show_rest(&self) -> io::Result<Vec<Vec<u8>>> {
        let status = S_USER_STATUS {
            GameId: self.game_id(),
            Status: self.user_status(),
            AffectedByCampfire: self.campfire(),
            ..Default::default()
        }
        .encode()?;
        self.broadcast_space_except(&status);
        Ok(vec![status])
    }

    /// Gives the HP that are due.
    fn warm_up(&mut self, now: Instant) -> io::Result<Vec<Vec<u8>>> {
        let Some(rest) = self.rest.as_mut().filter(|rest| rest.heals <= now) else {
            return Ok(Vec::new());
        };
        rest.heals += rest.fire.heals_every;
        let share = rest.fire.heals;
        let vitals = self.vitals();
        if vitals.hp >= vitals.max_hp {
            return Ok(Vec::new());
        }
        let given = self.change_vitals(|vitals| {
            let more = (vitals.max_hp as f64 * share) as i64;
            vitals.hp = (vitals.hp + more).min(vitals.max_hp);
        })?;
        Ok(given.unwrap_or_default())
    }

    /// Brings cooldowns and effects up to now: skills ask for that before they are used.
    pub(crate) fn count_rest(&mut self) {
        let Some(rest) = self.rest.as_mut() else {
            return;
        };
        let now = Instant::now();
        let elapsed = now - std::mem::replace(&mut rest.counted, now);
        let faster = rest.fire.cooldown_speed - 1.0;
        self.combat.cool_faster(elapsed.mul_f32(faster.max(0.0)));
        for (&id, ends) in &mut self.abnormalities.active {
            if tera_assets::rests_at_campfire(id) {
                *ends += elapsed;
            }
        }
    }

    /// The player no longer rests, if it did.
    pub(crate) fn leave_campfire(&mut self) -> io::Result<Vec<Vec<u8>>> {
        if self.rest.is_none() {
            return Ok(Vec::new());
        }
        self.count_rest();
        self.rest = None;
        self.show_rest()
    }

    /// When a player whom nobody tells of a campfire any more has left it.
    pub(crate) fn rest_deadline(&self) -> Option<Instant> {
        Some(self.rest.as_ref()?.heard + HEARD_WITHIN)
    }
}
