// SPDX-License-Identifier: AGPL-3.0-only
//! Projectiles that help whom they fly through (Holy Burst, Boomerang Pulse).

use super::*;

/// How far apart in time the way of a projectile is looked at.
const STEP_MS: u64 = 50;

/// A flying projectile with friendly areas.
pub(in crate::game::combat) struct Flying {
    pub(in crate::game::combat) skill_id: u32,
    /// The action that must still run when it leaves its caster; `None` once it has left.
    pub(in crate::game::combat) action: Option<u32>,
    pub(in crate::game::combat) launch_at: tokio::time::Instant,
    pub(in crate::game::combat) lasts_ms: u64,
    /// When it turns around and flies back to its caster.
    pub(in crate::game::combat) turns_ms: Option<u64>,
    pub(in crate::game::combat) xyz: [f32; 3],
    pub(in crate::game::combat) dir: [f32; 2],
    pub(in crate::game::combat) speed: f32,
    pub(in crate::game::combat) flown_ms: u64,
    pub(in crate::game::combat) reached: Reached,
}

impl Flying {
    /// End of the next stretch of its way: it never goes on beyond the turn.
    fn next_ms(&self) -> u64 {
        let end = (self.flown_ms + STEP_MS).min(self.lasts_ms);
        match self.turns_ms {
            Some(turn) if self.flown_ms < turn => end.min(turn),
            _ => end,
        }
    }

    pub(in crate::game::combat) fn deadline(&self) -> tokio::time::Instant {
        let next = if self.action.is_some() {
            0
        } else {
            self.next_ms()
        };
        self.launch_at + Duration::from_millis(next)
    }

    /// Flies the next stretch; `home` is where it returns to. Returns its former place and time.
    fn advance(&mut self, home: [f32; 3]) -> ([f32; 3], u64) {
        let (from, start) = (self.xyz, self.flown_ms);
        self.flown_ms = self.next_ms();
        let way = self.speed * (self.flown_ms - start) as f32 / 1000.0;
        if self.turns_ms.is_some_and(|turn| start >= turn) {
            let back: [f32; 3] = std::array::from_fn(|axis| home[axis] - from[axis]);
            let left = back.iter().map(|part| part * part).sum::<f32>().sqrt();
            let share = if left > way { way / left } else { 1.0 };
            self.xyz = std::array::from_fn(|axis| from[axis] + back[axis] * share);
        } else {
            self.xyz[0] += self.dir[0] * way;
            self.xyz[1] += self.dir[1] * way;
        }
        (from, start)
    }
}

/// Whether `area` works on the stretch between two times. A repeating one goes on until the next
/// targeting begins.
fn works(area: &FriendlyArea, next: Option<i32>, start: u64, end: u64) -> bool {
    let (start, end) = (start as i32, end as i32);
    if area.interval_ms <= 0 {
        return (start..end).contains(&area.delay_ms);
    }
    end > area.delay_ms
        && next.is_none_or(|next| start < next)
        && (area.until_ms <= 0 || start <= area.until_ms)
}

/// Lets the projectiles fly on until `now` and help whom they pass.
pub(in crate::game::combat) fn tick_flying(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    now: tokio::time::Instant,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if visit.combat.flying.is_empty() {
        return Ok(frames);
    }
    let running = visit
        .combat
        .active_skill
        .as_ref()
        .map(|active| active.action_id);
    let mut kept = Vec::new();
    for mut flying in std::mem::take(&mut visit.combat.flying) {
        let skill = catalog
            .combat
            .player_skill(visit.template_id(), flying.skill_id);
        let stopped = flying.action.is_some() && flying.action != running;
        let Some(skill) = skill.filter(|_| !stopped && visit.vitals().hp > 0 && !visit.flying())
        else {
            continue;
        };
        if flying.launch_at <= now {
            flying.action = None;
        }
        while flying.action.is_none()
            && flying.flown_ms < flying.lasts_ms
            && flying.deadline() <= now
        {
            let (from, start) = flying.advance(visit.location().1);
            let center = Center {
                xyz: flying.xyz,
                heading: visit.heading(),
            };
            for (index, area) in skill.friendly.iter().enumerate() {
                let next = skill
                    .friendly
                    .iter()
                    .map(|other| other.delay_ms)
                    .filter(|&delay| delay > area.delay_ms)
                    .min();
                if area.after_hit.is_none() && works(area, next, start, flying.flown_ms) {
                    support(
                        npcs,
                        visit,
                        (skill, index, None),
                        Spot::Path(from, center),
                        Some(&mut flying.reached),
                        &mut frames,
                    )?;
                }
            }
        }
        if flying.flown_ms < flying.lasts_ms {
            kept.push(flying);
        }
    }
    kept.append(&mut visit.combat.flying);
    visit.combat.flying = kept;
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boomerang() -> Flying {
        Flying {
            skill_id: 420_120,
            action: None,
            launch_at: tokio::time::Instant::now(),
            lasts_ms: 1_500,
            turns_ms: Some(682),
            xyz: [0.0; 3],
            dir: [1.0, 0.0],
            speed: 600.0,
            flown_ms: 0,
            reached: Reached::new(),
        }
    }

    #[test]
    fn a_boomerang_turns_at_its_second_targeting_and_returns_to_its_caster() {
        let mut flying = boomerang();
        let mut farthest = 0.0_f32;
        // The caster walked aside meanwhile.
        while flying.flown_ms < flying.lasts_ms {
            flying.advance([0.0, 100.0, 0.0]);
            farthest = farthest.max(flying.xyz[0]);
        }
        assert!((farthest - 409.2).abs() < 0.1, "{farthest}");
        assert_eq!(flying.xyz, [0.0, 100.0, 0.0]);
    }

    #[test]
    fn an_area_works_until_the_next_targeting_begins() {
        let area = |delay_ms, interval_ms| FriendlyArea {
            delay_ms,
            interval_ms,
            ..Default::default()
        };
        let out = area(0, 45);
        assert!(works(&out, Some(682), 0, 50) && works(&out, Some(682), 650, 682));
        assert!(!works(&out, Some(682), 682, 732));
        let back = area(682, 45);
        assert!(!works(&back, None, 650, 682) && works(&back, None, 682, 732));
        assert!(works(&area(100, 0), None, 100, 150) && !works(&area(100, 0), None, 150, 200));
    }

    #[test]
    fn the_whole_way_counts_not_only_its_ends() {
        let end = Center {
            xyz: [100.0, 0.0, 20.0],
            heading: 0,
        };
        let spot = Spot::Path([0.0, 0.0, 0.0], end);
        assert_eq!(spot.nearest([50.0, 30.0, 0.0]).xyz, [50.0, 0.0, 10.0]);
        assert_eq!(spot.nearest([500.0, 30.0, 0.0]).xyz, end.xyz);
        assert_eq!(Spot::At(end).nearest([50.0, 30.0, 0.0]).xyz, end.xyz);
    }
}
