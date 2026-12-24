// SPDX-License-Identifier: AGPL-3.0-only
//! The runemarks of the Valkyrie: a counter of its own that lies on the last enemy it marked.
//!
//! Marking another enemy takes the counter along. When the marked one dies, the marks stay with
//! the Valkyrie and go to whomever it marks next. Some strikes need a number of marks, are
//! stronger the more there are, or spend them (`combat/skills/runemarks.tsv`).

use super::*;
use crate::game::npcs::TargetQuery;
use tera_assets::{CancelCondition, RunemarkRule, constant, runemark_gifts};
use tera_datacenter::PlayerSkill;

/// Most marks there are.
fn most() -> u32 {
    constant("runemark_max") as u32
}

/// How long marks last after the last change.
fn life() -> Duration {
    Duration::from_millis(constant("runemark_life_ms") as u64)
}

/// How often the server looks whether the marked enemy still lives.
const BEAT: Duration = Duration::from_secs(1);

/// `S_WEAK_POINT` reasons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    Gained = 0,
    Spent = 1,
    /// The marks the Valkyrie held itself are gone.
    Lost = 2,
    /// They moved away, or there are as many as before.
    Moved = 3,
}

/// A change of the marks that `target` shows; `None` stands for the Valkyrie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Change {
    target: Option<u64>,
    before: u32,
    after: u32,
    reason: Reason,
}

impl Change {
    fn new(target: Option<u64>, (before, after): (u32, u32), reason: Reason) -> Self {
        Self {
            target,
            before,
            after,
            reason,
        }
    }
}

/// What happened to the counter as a whole.
#[derive(Debug, Default, PartialEq, Eq)]
struct Outcome {
    shown: Vec<Change>,
    before: u32,
    after: u32,
    /// The marked enemy died and left them to the Valkyrie.
    left: bool,
}

#[derive(Default)]
pub(super) struct Runemarks {
    count: u32,
    /// Whom they lie on; `None` when the Valkyrie holds them itself.
    target: Option<u64>,
    changed: Option<tokio::time::Instant>,
    looks_at: Option<tokio::time::Instant>,
}

impl Runemarks {
    /// The marks on `target`; `None` asks for those the Valkyrie holds itself.
    fn on(&self, target: Option<u64>, now: tokio::time::Instant) -> u32 {
        let fresh = self.changed.is_some_and(|at| now < at + life());
        if fresh && self.target == target {
            self.count
        } else {
            0
        }
    }

    /// The marked enemy.
    pub(super) fn target(&self, now: tokio::time::Instant) -> Option<u64> {
        self.target.filter(|_| self.on(self.target, now) > 0)
    }

    pub(super) fn deadline(&self) -> Option<tokio::time::Instant> {
        self.looks_at
    }

    /// Changes the marks by `amount` with a hit on `target`.
    fn add(&mut self, target: Option<u64>, amount: i32, now: tokio::time::Instant) -> Outcome {
        let before = self.on(self.target, now);
        let after = before.saturating_add_signed(amount).min(most());
        let from = std::mem::replace(&mut self.target, target.filter(|_| after > 0));
        (self.count, self.changed) = (after, Some(now));
        self.looks_at = (after > 0).then_some(now + BEAT);
        let mut shown = Vec::new();
        if from != target {
            if before > 0 {
                shown.push(Change::new(from, (before, 0), Reason::Moved));
            }
            shown.push(Change::new(target, (0, after), Reason::Gained));
        } else {
            let reason = match after.cmp(&before) {
                std::cmp::Ordering::Greater => Reason::Gained,
                std::cmp::Ordering::Equal => Reason::Moved,
                std::cmp::Ordering::Less if target.is_some() => Reason::Spent,
                std::cmp::Ordering::Less => Reason::Lost,
            };
            shown.push(Change::new(target, (before, after), reason));
        }
        Outcome {
            shown,
            before,
            after,
            left: false,
        }
    }

    /// Takes all marks away.
    fn clear(&mut self) -> Outcome {
        let Self { count, target, .. } = std::mem::take(self);
        let lost = (count > 0).then(|| Change::new(target, (count, 0), Reason::Lost));
        Outcome {
            shown: lost.into_iter().collect(),
            before: count,
            ..Outcome::default()
        }
    }

    /// Looks after the marks: they run out, or lose the enemy that carried them.
    fn look(&mut self, now: tokio::time::Instant, lives: bool) -> Outcome {
        let (count, target) = (self.count, self.target);
        if count == 0 {
            self.looks_at = None;
            return Outcome::default();
        }
        if self.on(target, now) == 0 {
            return self.clear();
        }
        self.looks_at = Some(now + BEAT);
        if target.is_none() || lives {
            return Outcome {
                before: count,
                after: count,
                ..Outcome::default()
            };
        }
        (self.target, self.changed) = (None, Some(now));
        Outcome {
            shown: vec![
                Change::new(target, (count, 0), Reason::Moved),
                Change::new(None, (0, count), Reason::Gained),
            ],
            before: count,
            after: count,
            left: true,
        }
    }
}

/// What the marks on a target make of a strike.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Marked {
    /// Of the power of the strongest area.
    pub(super) share: f64,
    count: i32,
    /// The marks it found, and the targeting that asked for them.
    marks: u32,
    targeting: u32,
}

/// Somebody a strike met.
pub(super) struct Met {
    pub(super) target: u64,
    pub(super) at: [f32; 3],
    pub(super) marked: Marked,
    /// Marks that a critical hit adds by a passivity.
    pub(super) more: u32,
    /// A blocked hit adds no marks, but it spends them.
    pub(super) blocked: bool,
}

impl Met {
    pub(super) fn plain(target: u64, at: [f32; 3], marked: Marked) -> Self {
        Self {
            target,
            at,
            marked,
            more: 0,
            blocked: false,
        }
    }

    fn count(&self) -> i32 {
        let count = self.marked.count.saturating_add(self.more as i32);
        if self.blocked { count.min(0) } else { count }
    }
}

/// The one of those a strike `met` whose marks it changes, and by how many: marks belong to the
/// strike, not to each hit. The `carrier` of the marks comes first, even when nothing changes
/// there, and then whoever was struck first.
fn changed(met: &[Met], carrier: Option<u64>) -> Option<(&Met, i32)> {
    let order = |(place, met): (usize, &Met)| match (met.count(), carrier == Some(met.target)) {
        (..0, true) => Some(0),
        (1.., true) => Some(1),
        (0, true) => Some(2),
        (1.., false) => Some(3 + place),
        _ => None,
    };
    met.iter()
        .enumerate()
        .filter_map(|(place, met)| Some((order((place, met))?, met)))
        .min_by_key(|&(order, _)| order)
        .map(|(_, met)| (met, met.count()))
        .filter(|&(_, count)| count != 0)
}

impl Marked {
    /// The marks the strike found on its target.
    pub(super) fn marks(&self) -> u32 {
        self.marks
    }

    /// The targeting that asked for so many.
    pub(super) fn targeting(&self) -> u32 {
        self.targeting
    }
}

/// The marks and one strike of a skill.
pub(super) struct Marking {
    rules: &'static [RunemarkRule],
    areas: Arc<[tera_datacenter::SkillArea]>,
    targeting: u32,
}

impl Marking {
    pub(super) fn of(template_id: u32, skill_id: u32, reach: &Reach, targeting: u32) -> Self {
        Self {
            rules: tera_assets::runemark_rules(template_id, skill_id),
            areas: reach.areas.clone(),
            targeting,
        }
    }

    /// The strike on a target with `marks`; `None` when none of its areas is meant for it.
    fn on(&self, marks: u32) -> Option<Marked> {
        let plain = Marked {
            share: 1.0,
            count: 0,
            marks,
            targeting: self.targeting,
        };
        if self.rules.is_empty() {
            return Some(plain);
        }
        let found = |rule: &RunemarkRule| Marked {
            count: rule.count,
            targeting: rule.targeting,
            ..plain
        };
        let enemies = || self.rules.iter().filter(|rule| !rule.own);
        if self.areas.iter().all(|area| area.place.is_none()) {
            // A projectile in flight has no areas of its own.
            let mut here = enemies()
                .filter(|rule| rule.targeting == self.targeting)
                .peekable();
            if here.peek().is_none() {
                return Some(plain);
            }
            return here.find(|rule| rule.marks.contains(&marks)).map(found);
        }
        let strongest = self.areas.iter().map(|area| area.atk).fold(0.0, f32::max);
        self.areas
            .iter()
            .filter_map(|area| {
                let place = area.place?;
                let rule = enemies().find(|rule| (rule.targeting, rule.area) == place);
                let marked = match rule {
                    Some(rule) if rule.marks.contains(&marks) => found(rule),
                    Some(_) => return None,
                    None => Marked {
                        targeting: place.0,
                        ..plain
                    },
                };
                let share = if strongest > 0.0 {
                    f64::from(area.atk / strongest)
                } else {
                    1.0
                };
                Some(Marked { share, ..marked })
            })
            // With equal strength the one that changes the marks counts.
            .max_by(|a, b| (a.share.total_cmp(&b.share)).then(a.count.abs().cmp(&b.count.abs())))
    }

    /// The targetings beside `struck` that are meant for these marks and struck with it: each
    /// has gains of its own (Backstab).
    pub(super) fn others(&self, marks: u32, struck: u32) -> impl Iterator<Item = u32> + '_ {
        let enemies = self.rules.iter().filter(move |rule| {
            !rule.own && marks > 0 && rule.targeting != struck && rule.marks.contains(&marks)
        });
        enemies
            .filter(|rule| {
                let place = Some((rule.targeting, rule.area));
                self.areas.iter().any(|area| area.place == place)
            })
            .map(|rule| rule.targeting)
    }

    /// Whether what comes with the area at `place` is meant for a target with these marks.
    pub(super) fn allows(&self, place: (u32, u32), marked: &Marked) -> bool {
        self.rules
            .iter()
            .find(|rule| (rule.targeting, rule.area) == place)
            .is_none_or(|rule| rule.marks.contains(&marked.marks))
    }
}

impl Visit {
    /// [`Marking::on`] for the enemy `target`.
    pub(super) fn marked(&self, marking: &Marking, target: u64) -> Option<Marked> {
        let now = tokio::time::Instant::now();
        marking.on(self.combat.runemarks.on(Some(target), now))
    }

    /// The living rivals and where they stand.
    pub(super) fn rivals(&self) -> Vec<(u64, [f32; 3])> {
        let online = self.online().lock();
        let rivals = online.rivals(self.character().Id).into_iter();
        rivals
            .filter(|rival| rival.hp > 0)
            .map(|rival| (rival.game_id(), rival.place(Instant::now())))
            .collect()
    }

    /// The enemy that carries the marks.
    fn marked_enemy(&self) -> Option<u64> {
        self.combat.runemarks.target(tokio::time::Instant::now())
    }

    /// Changes the marks after a strike of `skill_id`, and lets go what spends them.
    pub(super) fn mark(
        &mut self,
        skill: Option<&PlayerSkill>,
        skill_id: u32,
        met: &[Met],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        // A strike that adds none may still take along those the Valkyrie holds itself.
        let categories = skill.map_or(&[][..], |skill| &skill.categories);
        let carried = || {
            let now = tokio::time::Instant::now();
            let holds = self.combat.runemarks.on(None, now) > 0;
            (holds && self.runemark_gains(categories).any(|gain| gain == 0))
                .then(|| met.iter().find(|met| !met.blocked))
                .flatten()
                .map(|met| (met, 0))
        };
        if let Some((met, count)) = changed(met, self.marked_enemy()).or_else(carried) {
            let now = tokio::time::Instant::now();
            let outcome = self.combat.runemarks.add(Some(met.target), count, now);
            frames.extend(self.show_marks(&outcome, skill_id)?);
        }
        if let Some(skill) = skill {
            for met in met {
                let after = met.marked.targeting;
                frames.extend(self.burst(skill, after, (Some(met.target), met.at))?);
            }
        }
        Ok(frames)
    }

    /// Whether the Valkyrie itself holds as many marks as there are.
    pub(super) fn holds_all_marks(&self) -> bool {
        self.combat.runemarks.on(None, tokio::time::Instant::now()) == most()
    }

    /// Takes the marks back from the enemy that carries them (Reclamation).
    pub(super) fn take_marks_back(
        &mut self,
        categories: &[i32],
        skill_id: u32,
    ) -> io::Result<Vec<Vec<u8>>> {
        let gain = self.runemark_gains(categories).sum();
        let now = tokio::time::Instant::now();
        let outcome = self.combat.runemarks.add(None, gain, now);
        self.show_marks(&outcome, skill_id)
    }

    /// Marks go when their Valkyrie dies and when a duel ends, whoever carries them.
    pub(crate) fn clear_runemarks(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let outcome = self.combat.runemarks.clear();
        self.show_marks(&outcome, 0)
    }

    /// The part of a strike that is meant for the marks the Valkyrie holds itself.
    pub(super) fn strike_own_marks(
        &mut self,
        skill: &PlayerSkill,
        reach: &Reach,
    ) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        let marks = self.combat.runemarks.on(None, now);
        let strikes = |targeting| {
            let places = reach.areas.iter().filter_map(|area| area.place);
            places.into_iter().any(|place| place.0 == targeting)
        };
        let rules = tera_assets::runemark_rules(self.template_id(), skill.skill_id);
        let Some(rule) = rules
            .iter()
            .filter(|rule| rule.own && marks > 0 && rule.marks.contains(&marks))
            .find(|rule| strikes(rule.targeting))
        else {
            return Ok(Vec::new());
        };
        let mut frames = Vec::new();
        if rule.count != 0 {
            let outcome = self.combat.runemarks.add(None, rule.count, now);
            frames.extend(self.show_marks(&outcome, skill.skill_id)?);
        }
        let at = self.location().1;
        frames.extend(self.burst(skill, rule.targeting, (None, at))?);
        Ok(frames)
    }

    /// Puts the projectiles on their time that follow the targeting at `after`. They chase the
    /// struck enemy, or look for another one around `from`. Each gives what its targeting gains.
    fn burst(
        &mut self,
        skill: &PlayerSkill,
        after: u32,
        (target, from): (Option<u64>, [f32; 3]),
    ) -> io::Result<Vec<Vec<u8>>> {
        let gained: f64 = skill
            .bursts
            .iter()
            .filter(|burst| burst.after == after)
            .flat_map(|burst| {
                let targeting = burst.targeting as i32;
                tera_assets::on_hit_gains(skill.template_id, skill.skill_id, targeting)
            })
            .map(|gain| gain.mp)
            .sum();
        let speed = self.cast_speed(&skill.categories);
        let now = tokio::time::Instant::now();
        let bursts = skill.bursts.iter().filter(|burst| burst.after == after);
        let running = self.combat.active_skill.as_ref();
        let cast = running.map(|active| active.action_id);
        self.combat.placements.extend(bursts.map(|burst| {
            let delay = scale_ms(burst.delay_ms, speed).max(0) as u64;
            Placement::new(
                burst.skill_id,
                now + Duration::from_millis(delay),
                Place::Chase(target, from),
                None,
            )
            .of_cast(cast)
        }));
        let mut vitals = self.vitals();
        if gained <= 0.0 || vitals.hp <= 0 {
            return Ok(Vec::new());
        }
        let most = vitals.max_mp.max(vitals.mp);
        vitals.mp = vitals.mp.saturating_add(gained.round() as i32).min(most);
        self.apply_vitals(vitals)
    }

    /// Runs out marks and leaves those of the dead with the Valkyrie.
    pub(super) fn tick_runemarks(&mut self, npcs: &WorldNpcs) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        let marks = &self.combat.runemarks;
        if marks.deadline().is_none_or(|due| due > now) {
            return Ok(Vec::new());
        }
        let space = self.world_space();
        let lives = marks.target.is_some_and(|target| {
            npcs.lock()
                .npc_hp(space, target)
                .is_some_and(|(hp, _, _)| hp > 0)
                || self.rivals().iter().any(|&(id, _)| id == target)
        });
        let outcome = self.combat.runemarks.look(now, lives);
        self.show_marks(&outcome, 0)
    }

    /// Shows what happened to the marks and gives or takes what comes with their number.
    fn show_marks(&mut self, outcome: &Outcome, skill_id: u32) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        for change in &outcome.shown {
            frames.push(
                S_WEAK_POINT {
                    Target: change.target.unwrap_or(self.game_id()),
                    RunemarksRemoved: change.before,
                    RunemarksAdded: change.after,
                    Type: change.reason as u32,
                    SkillId: skill_id,
                }
                .encode()?,
            );
        }
        let Outcome { before, after, .. } = *outcome;
        let mut given: Vec<u32> = if outcome.left {
            vec![runemark_gifts(after).1]
        } else if before == after && !outcome.shown.is_empty() {
            // As many as before: what comes with the number starts anew.
            vec![runemark_gifts(after).0]
        } else {
            (before + 1..=after)
                .map(|mark| runemark_gifts(mark).0)
                .collect()
        };
        given.retain(|&id| id != 0);
        given.dedup();
        for id in given {
            frames.extend(self.receive_from_skill(id, &[])?);
        }
        let taken: Vec<u32> = (after + 1..=before)
            .map(|mark| runemark_gifts(mark).0)
            .collect();
        if !taken.is_empty() {
            frames.extend(self.end_abnormalities(|id| taken.contains(&id))?);
        }
        if after == 0 && before > 0 {
            frames.extend(self.cancel_abnormalities(CancelCondition::RunemarksGone)?);
        }
        Ok(frames)
    }
}

/// Where a burst goes: to `target` while it lives, or to the nearest enemy around `from`.
pub(super) fn chased(
    npcs: &WorldNpcs,
    visit: &Visit,
    target: Option<u64>,
    from: [f32; 3],
) -> Option<([f32; 3], i16)> {
    let range = constant("rune_burst_range") as f32;
    let mut rivals = visit.rivals();
    rivals.retain(|&(id, at)| {
        let near = dist_sq(at, from) <= range * range;
        target.map_or(near, |target| target == id)
    });
    let nearest = |a: &(u64, [f32; 3]), b: &(u64, [f32; 3])| {
        dist_sq(a.1, from).total_cmp(&dist_sq(b.1, from))
    };
    if let Some((_, at)) = rivals.into_iter().min_by(nearest) {
        return Some((at, 0));
    }
    let space = visit.world_space();
    let registry = npcs.lock();
    let alive = |id: u64| registry.npc_hp(space, id).is_some_and(|(hp, _, _)| hp > 0);
    let found = target.filter(|&id| alive(id)).or_else(|| {
        let around = TargetQuery {
            origin: from,
            heading: 0,
            areas: &[],
            range,
            angle_deg: 360.0,
            max_targets: 1,
            explicit_target: 0,
            explicit_locked: false,
            explicit_only: false,
        };
        let near = registry.find_targets(space, &visit.visible_npcs, around);
        near.first().copied()
    })?;
    registry
        .npc_body(space, found)
        .map(|(at, facing, _)| (at, facing))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Option<u64> = Some(10);
    const B: Option<u64> = Some(20);

    fn shown(outcome: &Outcome) -> Vec<(Option<u64>, u32, u32, u32)> {
        let row = |it: &Change| (it.target, it.before, it.after, it.reason as u32);
        outcome.shown.iter().map(row).collect()
    }

    #[test]
    fn marks_add_up_to_seven_and_move_with_the_strikes() {
        let now = tokio::time::Instant::now();
        let mut marks = Runemarks::default();
        assert_eq!(shown(&marks.add(A, 2, now)), [(A, 0, 2, 0)]);
        assert_eq!(shown(&marks.add(A, 3, now)), [(A, 2, 5, 0)]);
        // The next enemy takes them over.
        assert_eq!(shown(&marks.add(B, 3, now)), [(A, 5, 0, 3), (B, 0, 7, 0)]);
        assert_eq!((marks.on(A, now), marks.on(B, now)), (0, 7));
        assert_eq!(shown(&marks.add(B, 1, now)), [(B, 7, 7, 3)]);
        // They are spent once.
        assert_eq!(shown(&marks.add(B, -7, now)), [(B, 7, 0, 1)]);
        assert_eq!((marks.target(now), marks.deadline()), (None, None));
    }

    #[test]
    fn marks_outlive_their_enemy_but_not_fifteen_seconds() {
        let now = tokio::time::Instant::now();
        let mut marks = Runemarks::default();
        marks.add(A, 4, now);
        assert!(marks.look(now + BEAT, true).shown.is_empty());
        let left = marks.look(now + BEAT * 2, false);
        assert_eq!(shown(&left), [(A, 4, 0, 3), (None, 0, 4, 0)]);
        assert!(left.left);
        let now = now + BEAT * 3;
        assert_eq!((marks.on(None, now), marks.on(A, now)), (4, 0));
        assert_eq!(
            shown(&marks.add(B, 1, now)),
            [(None, 4, 0, 3), (B, 0, 5, 0)]
        );
        let late = now + life();
        assert_eq!(marks.on(B, late), 0);
        assert_eq!(shown(&marks.look(late, true)), [(B, 5, 0, 2)]);
        assert_eq!(marks.deadline(), None);
    }

    #[test]
    fn a_strike_changes_the_marks_of_one_target_once() {
        let met = |target, count, blocked| Met {
            target,
            at: [0.0; 3],
            marked: Marked {
                share: 1.0,
                count,
                marks: 0,
                targeting: 0,
            },
            more: 0,
            blocked,
        };
        let pick =
            |met: &[Met], carrier| changed(met, carrier).map(|(met, count)| (met.target, count));
        // Four enemies struck at once give as many marks as one, to the first or to the one that
        // has some.
        let four = [1, 2, 3, 4].map(|id| met(id, 2, false));
        assert_eq!(pick(&four, None), Some((1, 2)));
        assert_eq!(pick(&four, Some(3)), Some((3, 2)));
        assert_eq!(pick(&four, Some(9)), Some((1, 2)));
        // Spending comes first; there is nothing to spend elsewhere.
        let mixed = [met(1, 2, false), met(2, -7, false)];
        assert_eq!(pick(&mixed, Some(2)), Some((2, -7)));
        assert_eq!(pick(&mixed, Some(9)), Some((1, 2)));
        // The marked one was struck without a change, so nobody else takes its marks.
        assert_eq!(pick(&[met(1, 2, false), met(2, 0, false)], Some(2)), None);
        // A block keeps marks away, but not from being spent.
        assert_eq!(pick(&[met(1, 2, true)], None), None);
        assert_eq!(pick(&[met(1, -7, true)], Some(1)), Some((1, -7)));
    }

    #[test]
    fn cleared_marks_are_gone_wherever_they_lay() {
        let now = tokio::time::Instant::now();
        let mut marks = Runemarks::default();
        assert!(marks.clear().shown.is_empty());
        marks.add(A, 4, now);
        assert_eq!(shown(&marks.clear()), [(A, 4, 0, 2)]);
        assert_eq!((marks.on(A, now), marks.deadline()), (0, None));
    }

    #[test]
    fn a_strike_picks_the_area_for_the_marks_it_finds() {
        let area = |targeting, atk| tera_datacenter::SkillArea {
            atk,
            place: Some((targeting, 0)),
            ..Default::default()
        };
        // Shining Crescent: 65% without marks, 5% more for each.
        let areas: Vec<_> = (1..=8).map(|at| area(at, 0.6 + 0.05 * at as f32)).collect();
        let crescent = Marking::of(
            10_113,
            110_100,
            &Reach::authored(&areas, Default::default()),
            8,
        );
        for (marks, share, count) in [(0, 0.65, 0), (3, 0.8, -7), (7, 1.0, -7)] {
            let found = crescent.on(marks).unwrap();
            assert!((found.share - share).abs() < 1e-6, "{marks}: {found:?}");
            assert_eq!(found.count, count);
        }
        // Runeburst has nothing for an enemy without marks.
        let areas: Vec<_> = (0..7).map(|at| area(at, 0.0)).collect();
        let burst = Marking::of(
            10_113,
            160_100,
            &Reach::authored(&areas, Default::default()),
            0,
        );
        assert_eq!(burst.on(0), None);
        assert_eq!(burst.on(4).unwrap().targeting, 3);
        // Dream Slash flies without areas: it adds marks only where there are some.
        let slash = Marking::of(10_113, 100_120, &Reach::area(100.0, 360.0, 1), 0);
        assert_eq!(slash.on(0).unwrap().count, 0);
        assert_eq!(slash.on(1).unwrap().count, 2);
        let other = Marking::of(10_101, 110_100, &Reach::area(100.0, 360.0, 1), 0);
        assert_eq!(other.on(0).unwrap().share, 1.0);
    }
}
