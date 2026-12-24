// SPDX-License-Identifier: AGPL-3.0-only
//! How long a party fights the bosses of a ranked dungeon (`services/leaderboards.tsv`).
//!
//! The rules are those the client tells its players: a time is the sum of the fights against the
//! bosses, from the moment each of them enters combat to its death. Who is inside at the first of
//! them is the party of the attempt, and nobody may leave or join while a boss is fought, or the
//! attempt counts for no ranking. A fight a boss gives up does not count.
//!
//! A time needs every boss of the dungeon, killed in a fight of this very party since it came in.
//! So nobody gets one in a dungeon that others have cleared, or by passing a boss, or for one that
//! falls without a fight.

use std::{
    collections::{BTreeSet, HashMap},
    time::Duration,
};
use tokio::time::Instant;

use tera_datacenter::QuestNpc;

use super::{NpcRegistry, WorldSpace};

/// The way of a party through one copy.
#[derive(Default)]
struct Attempt {
    /// Who was inside when the first boss entered combat.
    party: Option<BTreeSet<i32>>,
    /// It counts for no ranking any more.
    void: bool,
    /// The bosses that fight now, and since when.
    fights: HashMap<QuestNpc, Instant>,
    /// The bosses that fell, and how long each fight took.
    fallen: HashMap<QuestNpc, Duration>,
}

/// The attempts that run, and the last time of each copy with those it still belongs to.
#[derive(Default)]
pub(super) struct Records {
    attempts: HashMap<WorldSpace, Attempt>,
    times: HashMap<WorldSpace, (Duration, BTreeSet<i32>)>,
    /// How often a player has got up for gold in a copy.
    retries: HashMap<(WorldSpace, i32), u32>,
}

impl Records {
    pub(super) fn forget_spaces(&mut self, gone: impl Fn(WorldSpace) -> bool) {
        self.attempts.retain(|space, _| !gone(*space));
        self.times.retain(|space, _| !gone(*space));
        self.retries.retain(|(space, _), _| !gone(*space));
    }
}

fn is_ranked(space: WorldSpace, npc: QuestNpc) -> bool {
    tera_assets::ranked_bosses(space.zone_id()).contains(&(npc.hunting_zone_id, npc.template_id))
}

impl NpcRegistry {
    /// Looks at the bosses of `space` and at who is inside.
    pub(super) fn watch_attempt(
        &mut self,
        space: WorldSpace,
        inside: impl Iterator<Item = i32>,
        now: Instant,
    ) {
        if tera_assets::ranked_bosses(space.zone_id()).is_empty() {
            return;
        }
        let bosses = self.npcs.within(space);
        let bosses = bosses.filter(|npc| npc.alive && is_ranked(space, npc.template.key));
        let fighting: Vec<QuestNpc> = bosses
            .filter(|npc| npc.in_fight && !npc.returning)
            .map(|npc| npc.template.key)
            .collect();
        let known = self.records.attempts.contains_key(&space);
        if fighting.is_empty() && !known {
            return;
        }
        let inside: BTreeSet<i32> = inside.collect();
        let attempt = self.records.attempts.entry(space).or_default();
        attempt.fights.retain(|boss, _| fighting.contains(boss));
        for boss in fighting {
            attempt.fights.entry(boss).or_insert(now);
        }
        if !attempt.fights.is_empty() {
            let party = attempt.party.get_or_insert_with(|| inside.clone());
            attempt.void |= *party != inside;
        }
    }

    /// How often `player` has got up for gold in `space`.
    pub(crate) fn retries(&self, space: WorldSpace, player: i32) -> u32 {
        let used = self.records.retries.get(&(space, player));
        used.copied().unwrap_or(0)
    }

    pub(crate) fn note_retry(&mut self, space: WorldSpace, player: i32) {
        *self.records.retries.entry((space, player)).or_default() += 1;
    }

    /// Forgets the attempts in copies without anybody inside.
    pub(super) fn end_attempts(&mut self, occupied: impl Fn(WorldSpace) -> bool) {
        self.records.attempts.retain(|space, _| occupied(*space));
    }

    /// A console command changed something in `space`: the attempt there counts no more.
    pub(super) fn void_attempt(&mut self, space: WorldSpace) {
        if !tera_assets::ranked_bosses(space.zone_id()).is_empty() {
            self.records.attempts.entry(space).or_default().void = true;
        }
    }

    /// Notes the death of an NPC, which may end the attempt.
    pub(super) fn note_fall(&mut self, space: WorldSpace, npc: QuestNpc, now: Instant) {
        let bosses = tera_assets::ranked_bosses(space.zone_id());
        if !is_ranked(space, npc) {
            return;
        }
        let attempt = self.records.attempts.entry(space).or_default();
        match attempt.fights.remove(&npc) {
            // The first time counts: nobody betters it by waiting for the boss to come back.
            Some(since) => {
                attempt.fallen.entry(npc).or_insert(now - since);
            }
            None => attempt.void = true,
        }
        let clears =
            tera_assets::dungeon_clear(space.zone_id(), npc.hunting_zone_id, npc.template_id);
        if clears.is_none() {
            return;
        }
        self.records.times.remove(&space);
        let Some(attempt) = self.records.attempts.remove(&space) else {
            return;
        };
        if !attempt.void && attempt.fallen.len() == bosses.len() {
            let time = attempt.fallen.values().sum();
            let party = attempt.party.unwrap_or_default();
            self.records.times.insert(space, (time, party));
        }
    }

    /// The time of the attempt that has just cleared `space`, once for each of its party.
    pub(crate) fn take_time(&mut self, space: WorldSpace, player: i32) -> Option<Duration> {
        let (time, party) = self.records.times.get_mut(&space)?;
        party.remove(&player).then_some(*time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: WorldSpace = WorldSpace::Copy(
        9982,
        crate::party::CopyId {
            number: 7,
            kind: crate::party::CopyKind::Private,
        },
    );

    fn boss(template_id: u32) -> QuestNpc {
        QuestNpc {
            hunting_zone_id: 982,
            template_id,
        }
    }

    /// Fights the bosses one after the other, ten seconds each, with those `inside`.
    fn fight(registry: &mut NpcRegistry, inside: &[&[i32]], bosses: &[u32]) -> Instant {
        let mut now = Instant::now();
        for (index, &one) in bosses.iter().enumerate() {
            let attempt = registry.records.attempts.entry(SPACE).or_default();
            attempt.fights.insert(boss(one), now);
            let here: BTreeSet<i32> = inside[index.min(inside.len() - 1)]
                .iter()
                .copied()
                .collect();
            let party = attempt.party.get_or_insert_with(|| here.clone());
            attempt.void |= *party != here;
            now += Duration::from_secs(10);
            registry.note_fall(SPACE, boss(one), now);
        }
        now
    }

    fn times(registry: &mut NpcRegistry, players: &[i32]) -> Vec<Option<u64>> {
        let time = |&player| registry.take_time(SPACE, player).map(|time| time.as_secs());
        players.iter().map(time).collect()
    }

    #[test]
    fn a_time_is_the_sum_of_all_boss_fights_of_one_party() {
        let mut registry = NpcRegistry::default();
        fight(&mut registry, &[&[1, 2]], &[1000, 2000, 3000]);
        // Once for each member, and for nobody else.
        assert_eq!(
            times(&mut registry, &[1, 2, 3, 1]),
            [Some(30), Some(30), None, None]
        );
    }

    #[test]
    fn who_comes_later_passes_a_boss_or_strikes_it_down_at_once_gets_no_time() {
        let mut registry = NpcRegistry::default();
        // Another player for the last boss.
        fight(
            &mut registry,
            &[&[1, 2], &[1, 2], &[1, 3]],
            &[1000, 2000, 3000],
        );
        assert_eq!(times(&mut registry, &[1, 2, 3]), [None, None, None]);
        // Only the last boss of a dungeon where others killed the first two.
        fight(&mut registry, &[&[4]], &[3000]);
        assert_eq!(times(&mut registry, &[4]), [None]);
        // A boss that dies without a fight.
        fight(&mut registry, &[&[1]], &[1000, 2000]);
        registry.note_fall(SPACE, boss(3000), Instant::now());
        assert_eq!(times(&mut registry, &[1]), [None]);
        // A console command helped.
        fight(&mut registry, &[&[1]], &[1000, 2000]);
        registry.void_attempt(SPACE);
        fight(&mut registry, &[&[1]], &[3000]);
        assert_eq!(times(&mut registry, &[1]), [None]);
        // A bad attempt does not leave the good time of the one before it to anybody.
        fight(&mut registry, &[&[1, 2]], &[1000, 2000, 3000]);
        fight(&mut registry, &[&[2]], &[3000]);
        assert_eq!(times(&mut registry, &[1, 2]), [None, None]);
    }

    #[test]
    fn whoever_leaves_with_everybody_begins_again() {
        let mut registry = NpcRegistry::default();
        fight(&mut registry, &[&[1]], &[1000, 2000]);
        registry.end_attempts(|_| false);
        fight(&mut registry, &[&[1]], &[3000]);
        assert_eq!(times(&mut registry, &[1]), [None]);
    }

    #[test]
    fn a_boss_killed_twice_counts_with_its_first_fight() {
        let mut registry = NpcRegistry::default();
        let mut now = fight(&mut registry, &[&[1]], &[1000]);
        let attempt = registry.records.attempts.get_mut(&SPACE).unwrap();
        attempt.fights.insert(boss(1000), now);
        now += Duration::from_secs(1);
        registry.note_fall(SPACE, boss(1000), now);
        fight(&mut registry, &[&[1]], &[2000, 3000]);
        assert_eq!(times(&mut registry, &[1]), [Some(30)]);
    }
}
