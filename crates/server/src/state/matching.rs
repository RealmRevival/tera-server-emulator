// SPDX-License-Identifier: AGPL-3.0-only
//! The pool of those who wait to be matched. It knows no dungeons: `C` is what somebody waits
//! for, and the [`Composition`] a full party needs is asked for. A unit is a lone player or a
//! party, which is never split. Whoever has waited longest is tried first.

use std::collections::HashSet;

use tera_datacenter::{Composition, MatchRole, RoleCounts};

#[derive(Clone, Debug, PartialEq)]
pub struct Unit<C> {
    /// The leader first.
    pub members: Vec<i32>,
    /// What they wait for; the first match counts.
    pub wishes: Vec<Wish<C>>,
    /// They are being asked something, and nobody else can match them meanwhile.
    pub held: bool,
}

/// Something a unit waits for, as it asked for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Wish<C> {
    pub content: C,
    /// The role of each member there.
    pub roles: Vec<MatchRole>,
    /// They would like to lead the matched party.
    pub wants_lead: bool,
}

impl<C> Wish<C> {
    fn counts(&self) -> RoleCounts {
        let mut counts = RoleCounts::default();
        for &role in &self.roles {
            counts[role as usize] += 1;
        }
        counts
    }
}

impl<C: Copy + Eq> Unit<C> {
    pub fn wish(&self, content: C) -> Option<&Wish<C>> {
        self.wishes.iter().find(|wish| wish.content == content)
    }

    pub fn contents(&self) -> Vec<C> {
        self.wishes.iter().map(|wish| wish.content).collect()
    }

    fn has(&self, player: i32) -> bool {
        self.members.contains(&player)
    }
}

pub struct Pool<C> {
    /// In the order they came.
    units: Vec<Unit<C>>,
}

impl<C> Default for Pool<C> {
    fn default() -> Self {
        Self { units: Vec::new() }
    }
}

impl<C: Copy + Eq> Pool<C> {
    pub fn add(&mut self, unit: Unit<C>) {
        self.units.push(unit);
    }

    /// The unit `player` belongs to.
    pub fn unit(&mut self, player: i32) -> Option<&mut Unit<C>> {
        self.units.iter_mut().find(|unit| unit.has(player))
    }

    /// Takes the unit of `player` out.
    pub fn remove(&mut self, player: i32) -> Option<Unit<C>> {
        let index = self.units.iter().position(|unit| unit.has(player))?;
        Some(self.units.remove(index))
    }

    /// Holds the unit that has waited longest for `content` of those that `fits`, given its
    /// members of each role.
    pub fn hold_first(
        &mut self,
        content: C,
        fits: impl Fn(&Unit<C>, RoleCounts) -> bool,
    ) -> Option<&Unit<C>> {
        let fits = |unit: &&mut Unit<C>| {
            let wish = unit.wish(content);
            !unit.held && wish.is_some_and(|wish| fits(unit, wish.counts()))
        };
        let unit = self.units.iter_mut().find(fits)?;
        unit.held = true;
        Some(unit)
    }

    /// Lets the unit of `player` be matched again.
    pub fn release(&mut self, player: i32) {
        if let Some(unit) = self.unit(player) {
            unit.held = false;
        }
    }

    /// Everything somebody waits for, the longest wait first.
    pub fn contents(&self) -> Vec<C> {
        let mut contents = Vec::new();
        for content in self.units.iter().flat_map(Unit::contents) {
            if !contents.contains(&content) {
                contents.push(content);
            }
        }
        contents
    }

    /// Takes out units that make a full party for one of `contents`, the longest waiting
    /// first.
    pub fn take_match(
        &mut self,
        contents: &[C],
        needed: impl Fn(C) -> Option<Composition>,
    ) -> Option<(C, Vec<Unit<C>>)> {
        let (content, mut chosen) = contents.iter().find_map(|&content| {
            let waiting: Vec<(usize, RoleCounts)> = self
                .units
                .iter()
                .enumerate()
                .filter(|(_, unit)| !unit.held)
                .filter_map(|(index, unit)| Some((index, unit.wish(content)?.counts())))
                .collect();
            let mut search = Search {
                needed: needed(content)?,
                waiting: &waiting,
                failed: HashSet::new(),
                chosen: Vec::new(),
            };
            search
                .complete(0, RoleCounts::default())
                .then_some((content, search.chosen))
        })?;
        chosen.sort_unstable();
        let mut units: Vec<_> = chosen
            .iter()
            .rev()
            .map(|&index| self.units.remove(index))
            .collect();
        units.reverse();
        Some((content, units))
    }
}

struct Search<'a> {
    needed: Composition,
    /// Units by their place in the pool, with their members of each role.
    waiting: &'a [(usize, RoleCounts)],
    /// Parties that nobody from a place on can complete.
    failed: HashSet<(usize, RoleCounts)>,
    chosen: Vec<usize>,
}

impl Search<'_> {
    /// Completes a party that has `counts` with units from place `start` on.
    fn complete(&mut self, start: usize, counts: RoleCounts) -> bool {
        if self.needed.completed_by(counts) {
            return true;
        }
        if self.failed.contains(&(start, counts)) {
            return false;
        }
        // A later unit with the same roles leaves fewer to choose from, so it cannot do better.
        let mut tried = HashSet::new();
        for (place, &(index, unit)) in self.waiting.iter().enumerate().skip(start) {
            let joined = std::array::from_fn(|role| counts[role] + unit[role]);
            if !tried.insert(unit) || !self.needed.admits(joined) {
                continue;
            }
            self.chosen.push(index);
            if self.complete(place + 1, joined) {
                return true;
            }
            self.chosen.pop();
        }
        self.failed.insert((start, counts));
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MatchRole::{Damage, Healer, Tank};

    /// One tank, one healer and one to three for damage.
    const FIVE: Composition = Composition {
        id: 17,
        members: 5,
        least: [1, 1, 1],
        most: [1, 3, 1],
        free: 0,
    };

    fn unit(members: Vec<i32>, roles: &[MatchRole], contents: &[char]) -> Unit<char> {
        let wishes = contents.iter().map(|&content| Wish {
            content,
            roles: roles.to_vec(),
            wants_lead: false,
        });
        Unit {
            members,
            wishes: wishes.collect(),
            held: false,
        }
    }

    /// Units numbered by their first member, waiting for `contents`.
    fn pool(units: &[(&[MatchRole], &[char])]) -> Pool<char> {
        let mut pool = Pool::default();
        let mut next = 0;
        for (roles, contents) in units {
            let first = next + 1;
            next += roles.len() as i32;
            pool.add(unit((first..=next).collect(), roles, contents));
        }
        pool
    }

    fn matched(pool: &mut Pool<char>, contents: &[char]) -> Option<(char, Vec<i32>)> {
        let (content, units) = pool.take_match(contents, |_| Some(FIVE))?;
        let players = units.iter().flat_map(|unit| &unit.members);
        Some((content, players.copied().collect()))
    }

    #[test]
    fn five_players_are_matched_by_role_in_the_order_they_came() {
        let one = |role: &'static [MatchRole]| (role, &['a'][..]);
        let mut pool = pool(&[
            one(&[Damage]),
            one(&[Damage]),
            one(&[Damage]),
            one(&[Damage]),
            one(&[Healer]),
        ]);
        assert_eq!(matched(&mut pool, &['a']), None, "nobody can tank");
        pool.add(unit(vec![6], &[Tank], &['a']));
        // The fourth for damage came last and goes on waiting.
        assert_eq!(matched(&mut pool, &['a']), Some(('a', vec![1, 2, 3, 5, 6])));
        assert!(pool.unit(4).is_some() && pool.unit(1).is_none());
        assert_eq!(matched(&mut pool, &['a']), None);
    }

    #[test]
    fn a_party_is_never_split_and_one_that_does_not_fit_is_passed_over() {
        let mut pool = pool(&[
            (&[Damage, Damage], &['a']),
            (&[Damage, Damage], &['a']),
            (&[Tank, Healer, Damage], &['a']),
        ]);
        // 1 and 2 with 5, 6 and 7: the second pair would be too much damage.
        assert_eq!(matched(&mut pool, &['a']), Some(('a', vec![1, 2, 5, 6, 7])));
        assert!(pool.unit(3).is_some());
    }

    #[test]
    fn the_longest_waiting_gives_way_when_only_others_make_a_party() {
        // The tank came first but fits nobody: both groups bring their own.
        let mut pool = pool(&[
            (&[Tank], &['a']),
            (&[Tank, Damage, Damage], &['a']),
            (&[Healer, Damage], &['a']),
        ]);
        assert_eq!(matched(&mut pool, &['a']), Some(('a', vec![2, 3, 4, 5, 6])));
        assert!(pool.unit(1).is_some());
    }

    #[test]
    fn only_those_who_wait_for_the_same_are_matched() {
        let mut pool = pool(&[
            (&[Tank, Damage, Damage], &['a', 'b']),
            (&[Healer, Damage], &['a']),
            (&[Damage, Healer], &['b']),
        ]);
        assert_eq!(matched(&mut pool, &['c']), None);
        assert_eq!(
            matched(&mut pool, &['b', 'a']),
            Some(('b', vec![1, 2, 3, 6, 7]))
        );
        assert_eq!(pool.remove(5).unwrap().members.len(), 2);
        assert!(pool.remove(5).is_none());
    }

    #[test]
    fn a_crowd_without_a_tank_is_searched_quickly() {
        let mut pool = Pool::default();
        for player in 0..5_000 {
            let role = if player % 9 == 0 { Healer } else { Damage };
            pool.add(unit(vec![player], &[role], &['a']));
        }
        let start = tokio::time::Instant::now();
        assert_eq!(matched(&mut pool, &['a']), None);
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
}
