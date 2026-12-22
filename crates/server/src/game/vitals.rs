// SPDX-License-Identifier: AGPL-3.0-only

pub const USER_HEARTBEAT_MS: u32 = 1_000;

#[derive(Clone, Default)]
pub struct ManaState {
    ticks: u32,
    decay_left_ms: Option<u32>,
}

impl ManaState {
    pub fn record_gain(&mut self, class: i32, before: i32, after: i32, max: i32) {
        if after > before
            && let Some(profile) = tera_assets::mana_profile(class)
            && profile.decays
        {
            let delay = if after == max {
                profile.decay_full_ms
            } else {
                profile.decay_ms
            };
            self.decay_left_ms = Some(delay);
        }
    }

    #[cfg(test)]
    pub fn heartbeat(&mut self, class: i32, current: i32, max: i32) -> i32 {
        self.heartbeat_with_bonus(class, current, max, 0)
    }

    pub fn heartbeat_with_bonus(&mut self, class: i32, current: i32, max: i32, bonus: i32) -> i32 {
        let Some(profile) = tera_assets::mana_profile(class) else {
            return current;
        };
        if current == 0 {
            self.decay_left_ms = None;
        }
        if let Some(left) = &mut self.decay_left_ms {
            *left = left.saturating_sub(USER_HEARTBEAT_MS);
        }
        self.ticks += 1;
        if self.ticks < profile.tick_cycle {
            return current;
        }
        self.ticks = 0;
        if profile.decays && self.decay_left_ms != Some(0) {
            return current;
        }
        let delta = if profile.decays {
            profile.effect
        } else {
            profile.effect.saturating_add(bonus)
        };
        current.saturating_add(delta).clamp(0, max)
    }
}

#[derive(Clone, Copy)]
pub struct Vitals {
    pub hp: i64,
    pub mp: i32,
    pub max_hp: i64,
    pub max_mp: i32,
}

impl Vitals {
    pub fn from_saved(class: i32, level: i32, hp: i64, mp: i32) -> Self {
        let (max_hp, max_mp) = tera_database::class_max_vitals(class, level);
        Self::within(hp, mp, max_hp, max_mp)
    }

    /// Saved HP and MP within the given maxima; zero HP means full.
    pub fn within(hp: i64, mp: i32, max_hp: i64, max_mp: i32) -> Self {
        Self {
            hp: if hp > 0 { hp.min(max_hp) } else { max_hp },
            mp: mp.clamp(0, max_mp),
            max_hp,
            max_mp,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mana_uses_the_class_tick_cycle_and_arms_decay_after_gain() {
        let mut slayer = ManaState::default();
        assert_eq!(slayer.heartbeat(2, 20, 100), 20);
        assert_eq!(slayer.heartbeat(2, 20, 100), 40);
        let mut sorcerer = ManaState::default();
        assert_eq!(sorcerer.heartbeat(4, 50, 100), 100);
        let mut berserker = ManaState::default();
        assert_eq!(berserker.heartbeat(3, 5, 100), 5);
        assert_eq!(berserker.heartbeat(3, 5, 100), 5);
        berserker.record_gain(3, 5, 14, 100);
        assert_eq!(berserker.heartbeat(3, 14, 100), 14);
        assert_eq!(berserker.heartbeat(3, 14, 100), 4);
        assert_eq!(berserker.heartbeat(3, 4, 100), 4);
        assert_eq!(berserker.heartbeat(3, 4, 100), 0);
    }
}
