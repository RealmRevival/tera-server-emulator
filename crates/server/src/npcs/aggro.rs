// SPDX-License-Identifier: AGPL-3.0-only
//! The NPC hate list and anger mode, following the historical server.
//!
//! Aggro: damage adds its amount to the attacker's entry and the NPC targets the highest entry.
//! A newly chosen target receives `newTargetAggroBonus` (`WorldData/Aggro`). Once per second,
//! every entry other than the current target loses `aggroDecreaseRate` of itself plus
//! `basicAggroDecreaseAmount`, never dropping below zero.
//!
//! Anger: damage taken outside anger mode fills the gauge. When the gauge reaches the template's
//! `Anger@gaugeSize`, anger mode lasts for `Anger@time`, and leaving it empties the gauge.
//! Templates whose gauge is below one, and villagers, never enter anger mode. While angry, the NPC
//! runs at `moveSpeedUpRate` times its run speed.

use super::*;

/// How often non-target hate entries decay.
const AGGRO_DECAY_INTERVAL: Duration = Duration::from_secs(1);

impl SpawnedNpc {
    /// Adds `amount` aggro for `char_id` and retargets the highest entry.
    pub(super) fn add_aggro(&mut self, char_id: i32, amount: f64) {
        *self.threat.entry(char_id).or_insert(0.0) += amount.max(0.0);
        self.retarget_by_aggro();
    }

    /// Targets the highest hate entry. A tie keeps the current target, and then the lowest
    /// character ID wins, so the choice does not depend on map order.
    pub(super) fn retarget_by_aggro(&mut self) -> Option<i32> {
        let current = self.aggro_target;
        let top = self
            .threat
            .iter()
            .max_by(|(a_id, a), (b_id, b)| {
                a.total_cmp(b)
                    .then_with(|| (current == Some(**a_id)).cmp(&(current == Some(**b_id))))
                    .then_with(|| b_id.cmp(a_id))
            })
            .map(|(&id, _)| id);
        if top.is_some() && top != current {
            self.aggro_target = top;
            if let Some(entry) = top.and_then(|id| self.threat.get_mut(&id)) {
                *entry += constant("aggro_new_target_bonus");
            }
        }
        self.aggro_target
    }

    /// Removes `char_id` from the hate list (dead, gone or out of reach) and returns the next
    /// target, if any entry remains.
    pub(super) fn drop_aggro(&mut self, char_id: i32) -> Option<i32> {
        self.threat.remove(&char_id);
        if self.aggro_target == Some(char_id) {
            self.aggro_target = None;
        }
        self.retarget_by_aggro()
    }

    /// Forgets every hate entry.
    pub(super) fn clear_aggro(&mut self) {
        self.threat.clear();
        self.aggro_target = None;
        self.aggro_decay_at = None;
    }

    /// Applies the once-per-second decay to every entry except the current target.
    pub(super) fn decay_aggro(&mut self, now: Instant) {
        if self.threat.is_empty() {
            self.aggro_decay_at = None;
            return;
        }
        let Some(due) = self.aggro_decay_at else {
            self.aggro_decay_at = Some(now + AGGRO_DECAY_INTERVAL);
            return;
        };
        if now < due {
            return;
        }
        self.aggro_decay_at = Some(now + AGGRO_DECAY_INTERVAL);
        let rate = constant("aggro_decrease_rate");
        let amount = constant("aggro_decrease_amount");
        for (&id, value) in &mut self.threat {
            if Some(id) != self.aggro_target {
                // The historical server truncates the decrement to a whole amount.
                *value = (*value - (*value * rate + amount).trunc()).max(0.0);
            }
        }
    }

    /// The authored anger mode of this NPC's template.
    fn anger_profile(&self) -> tera_assets::NpcAnger {
        tera_assets::npc_anger(
            self.template.key.hunting_zone_id,
            self.template.key.template_id,
        )
    }

    /// Adds `amount` anger from damage taken. Returns `true` when this starts anger mode.
    pub(super) fn add_anger(&mut self, amount: i64, now: Instant) -> bool {
        if self.template.is_villager || self.is_enraged(now) || amount <= 0 {
            return false;
        }
        self.anger = self.anger.saturating_add(amount);
        if self.template.anger_gauge < 1 || self.anger < self.template.anger_gauge {
            return false;
        }
        let duration = Duration::from_millis(u64::from(self.anger_profile().time_ms));
        self.enraged_until = Some(now + duration);
        true
    }

    /// Leaves anger mode and empties the gauge.
    pub(super) fn end_anger(&mut self) {
        self.anger = 0;
        self.enraged_until = None;
    }

    /// Run speed with the anger-mode multiplier applied.
    pub(super) fn angry_run_speed(&self, base: i16, now: Instant) -> i16 {
        if !self.is_enraged(now) {
            return base;
        }
        let scaled = f32::from(base) * self.anger_profile().move_speed_up_rate;
        scaled.round().clamp(0.0, f32::from(i16::MAX)) as i16
    }
}
