// SPDX-License-Identifier: AGPL-3.0-only
//! Wars between guilds as the logged-in players feel them: the members of two guilds at war are
//! hostile to each other wherever everybody meets, and a blow between them kills. In a dungeon or
//! a battleground the war rests.

use std::collections::BTreeSet;

use super::*;
use crate::{npcs::WorldSpace, online::Player};

/// `S_CHANGE_RELATION` and `S_SPAWN_USER` value of a member of a guild at war with the own one.
/// Inferred from the numbers of a neighbouring version, whose other values are GF's too.
pub(crate) const RELATION_WAR: i32 = 28;

impl Guilds {
    /// The wars the server starts with.
    pub(crate) fn load_wars(&mut self, wars: Vec<[i32; 2]>) {
        self.wars = wars;
    }

    fn are_at_war(&self, guild: i32, other: i32) -> bool {
        self.wars.contains(&[guild, other]) || self.wars.contains(&[other, guild])
    }

    /// The wars of `guild`; whoever began one comes first in it.
    pub(crate) fn wars_of(&self, guild: i32) -> Vec<[i32; 2]> {
        let wars = self.wars.iter().filter(|war| war.contains(&guild));
        wars.copied().collect()
    }

    /// Sends `frames` to everybody in the world.
    pub(crate) fn tell_everybody(&mut self, frames: &[Vec<u8>]) {
        for session in self.sessions.values_mut().filter(|one| one.entered) {
            for frame in frames {
                session.send(frame.clone());
            }
        }
    }

    /// Who killed `victim` in a war since its last death.
    pub(crate) fn take_slayer(&mut self, victim: i32) -> Option<i32> {
        self.slain.remove(&victim)
    }
}

impl Online {
    /// Whether the two meet as members of guilds at war.
    pub(crate) fn are_war_foes(&self, id: i32, other: i32) -> bool {
        if self.guilds.wars.is_empty() {
            return false;
        }
        let guilds = self.guilds.tag(id).zip(self.guilds.tag(other));
        let at_war = guilds.is_some_and(|(own, its)| self.guilds.are_at_war(own.guild, its.guild));
        let outside = |id| {
            let player = self.players.get(&id);
            player.is_some_and(|player| player.side.is_none() && player.instance.is_none())
        };
        at_war && outside(id) && outside(other)
    }

    /// The members of guilds at war with that of `own` who are where it is.
    pub(crate) fn war_foes(&self, own: &Player) -> Vec<&Player> {
        if self.guilds.wars.is_empty() || own.instance.is_some() {
            return Vec::new();
        }
        let there = self.players.within(WorldSpace::Shared(own.zone));
        there
            .filter(|other| self.are_war_foes(own.id, other.id))
            .collect()
    }

    /// Whether a blow of `by` can kill `victim`. In a duel it cannot.
    pub(crate) fn can_kill(&self, by: i32, victim: i32) -> bool {
        let in_match = self
            .players
            .get(&victim)
            .is_some_and(|player| player.side.is_some());
        let in_duel = self.duel_opponent(victim).is_some_and(|one| one.id == by)
            || self.are_group_rivals(by, victim);
        in_match || !in_duel && self.are_war_foes(by, victim)
    }

    /// Remembers who killed `victim`, if that counts in a war.
    pub(crate) fn note_war_kill(&mut self, victim: i32, by: i32) {
        if self.are_war_foes(by, victim) {
            self.guilds.slain.insert(victim, by);
        }
    }

    /// What `other` is to `viewer` when they fight no duel or match.
    pub(crate) fn relation_at_rest(&self, viewer: i32, other: i32, peaceful: i32) -> i32 {
        if self.are_war_foes(viewer, other) {
            RELATION_WAR
        } else {
            peaceful
        }
    }

    /// Who sees whom as a foe: all, or those pairs that `about` is part of.
    pub(super) fn war_sights(&self, about: Option<i32>) -> BTreeSet<(i32, i32)> {
        if self.guilds.wars.is_empty() {
            return BTreeSet::new();
        }
        let players = self.players.values();
        let sights = players.flat_map(|viewer| viewer.displayed.iter().map(|&it| (viewer.id, it)));
        sights
            .filter(|&(viewer, seen)| about.is_none_or(|id| id == viewer || id == seen))
            .filter(|&(viewer, seen)| self.are_war_foes(viewer, seen))
            .collect()
    }

    /// Shows who has become a foe since `before`, and who is none any more.
    pub(super) fn show_war_sights(
        &mut self,
        before: &BTreeSet<(i32, i32)>,
        about: Option<i32>,
    ) -> io::Result<()> {
        let after = self.war_sights(about);
        let begun = after.difference(before).map(|&sight| (sight, RELATION_WAR));
        let over = before.difference(&after);
        let over = over.map(|&sight| (sight, crate::duel::RELATION_NEUTRAL));
        for ((viewer, seen), relation) in begun.chain(over) {
            let frame = S_CHANGE_RELATION {
                Target: game_id(seen),
                Relation: relation,
            };
            self.guilds.tell(viewer, &[frame.encode()?]);
        }
        Ok(())
    }

    /// `war` begins, or is over.
    pub(crate) fn set_war(&mut self, war: [i32; 2], runs: bool) -> io::Result<()> {
        let [one, other] = war;
        if self.guilds.are_at_war(one, other) == runs {
            return Ok(());
        }
        let before = self.war_sights(None);
        if runs {
            self.guilds.wars.push(war);
        } else {
            let ended = [war, [other, one]];
            self.guilds.wars.retain(|war| !ended.contains(war));
        }
        self.show_war_sights(&before, None)
    }
}
