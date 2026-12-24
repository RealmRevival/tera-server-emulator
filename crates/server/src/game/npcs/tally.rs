// SPDX-License-Identifier: AGPL-3.0-only
//! Who has fought an NPC, in which order and how hard. Its death goes by it.

use std::collections::HashSet;
use tera_datacenter::NpcTemplate;

use super::WorldSpace;

/// What a player has taken from an NPC for one party, or alone.
#[derive(Clone, Debug, PartialEq)]
pub struct Strike {
    pub player: i32,
    pub by: Striker,
    pub dealt: i64,
}

/// For whom a player struck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Striker {
    Party(u64),
    Alone,
    /// Only its debuffs, its summons or the damage it reflects took something so far, which do not
    /// know its party. The one it has at the death counts.
    Unasked,
}

/// The fight against one NPC, until it dies or gives up.
#[derive(Clone, Debug, Default)]
pub struct Tally {
    /// The players who took HP from the NPC, or helped to fight one that is back for a quest.
    pub hitters: HashSet<i32>,
    /// In the order of the first blows.
    strikes: Vec<Strike>,
    /// What players took alone before they struck for a party.
    left_behind: i64,
    by_npcs: i64,
}

/// The parts of the reward that the owners of a kill get.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reward {
    pub exp: f64,
    /// Of the chance of each drop.
    pub loot: f64,
}

/// An NPC that has died, and the fight against it.
#[derive(Clone)]
pub struct Kill {
    pub npc_id: u64,
    pub space: WorldSpace,
    pub xyz: [f32; 3],
    pub max_hp: i64,
    pub template: NpcTemplate,
    pub tally: Tally,
    /// See [`crate::online::KillShare::encore`].
    pub encore: bool,
    /// The session of another player has handed it on to one of its owners.
    pub handed_on: bool,
}

impl super::DamageResult {
    /// The death of the NPC this blow has killed in `space`.
    pub fn kill(self, space: WorldSpace) -> Kill {
        Kill {
            npc_id: self.npc_id,
            space,
            xyz: self.xyz,
            max_hp: self.max_hp,
            template: self.template,
            tally: self.tally,
            encore: self.encore,
            handed_on: false,
        }
    }
}

impl Tally {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn strikes(&self) -> &[Strike] {
        &self.strikes
    }

    /// `player` takes `dealt` HP for its `party`, or alone without one.
    ///
    /// Whoever has fought alone and now strikes for a party gives it its own place in the order,
    /// but not what it took before.
    pub fn strike(&mut self, player: i32, party: Option<u64>, dealt: i64) {
        self.hitters.insert(player);
        let by = party.map_or(Striker::Alone, Striker::Party);
        let own = |strike: &&mut Strike| strike.player == player;
        let mut strikes = self.strikes.iter_mut().filter(own);
        if let Some(strike) = strikes.find(|it| it.by == by || it.by == Striker::Unasked) {
            strike.by = by;
            strike.dealt = strike.dealt.saturating_add(dealt);
            return;
        }
        let mut strikes = self.strikes.iter_mut().filter(own);
        let strike = Strike { player, by, dealt };
        match strikes.find(|it| it.by == Striker::Alone) {
            Some(alone) => {
                self.left_behind = self.left_behind.saturating_add(alone.dealt);
                *alone = strike;
            }
            None => self.strikes.push(strike),
        }
    }

    /// A debuff, a summon or the reflected damage of `player` takes `dealt` HP: it counts for
    /// whom the player last struck.
    pub fn strike_indirectly(&mut self, player: i32, dealt: i64) {
        self.hitters.insert(player);
        match self.strikes.iter_mut().rfind(|it| it.player == player) {
            Some(strike) => strike.dealt = strike.dealt.saturating_add(dealt),
            None => self.strikes.push(Strike {
                player,
                by: Striker::Unasked,
                dealt,
            }),
        }
    }

    /// Another NPC takes `dealt` HP.
    pub fn struck_by_npc(&mut self, dealt: i64) {
        self.by_npcs = self.by_npcs.saturating_add(dealt);
    }

    /// What owners get who took `dealt` of all the HP: that share of it, and of the experience
    /// also not what other NPCs took of `max_hp`. Without any blow of a player it is all theirs.
    pub fn reward(&self, dealt: i64, max_hp: i64) -> Reward {
        let players = self.strikes.iter().map(|strike| strike.dealt);
        let all = players.fold(
            self.left_behind.saturating_add(self.by_npcs),
            i64::saturating_add,
        );
        let loot = if self.strikes.is_empty() || all <= 0 {
            1.0
        } else {
            dealt as f64 / all as f64
        };
        let to_npcs = self.by_npcs as f64 / max_hp.max(1) as f64;
        Reward {
            exp: loot * (1.0 - to_npcs.min(1.0)),
            loot,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strikes(tally: &Tally) -> Vec<(i32, Striker, i64)> {
        let strikes = tally.strikes().iter();
        strikes.map(|it| (it.player, it.by, it.dealt)).collect()
    }

    #[test]
    fn the_first_blow_keeps_its_place_whatever_party_follows() {
        let mut tally = Tally::default();
        tally.strike(1, None, 30);
        tally.strike(2, Some(7), 20);
        tally.strike(1, None, 10);
        assert_eq!(
            strikes(&tally),
            [(1, Striker::Alone, 40), (2, Striker::Party(7), 20)]
        );
        // The first joins a party: it stands where the first stood, without the 40.
        tally.strike(1, Some(8), 40);
        assert_eq!(
            strikes(&tally),
            [(1, Striker::Party(8), 40), (2, Striker::Party(7), 20)]
        );
        assert_eq!(tally.reward(40, 100).loot, 0.4);
        // Whoever leaves a party begins again behind the others.
        tally.strike(1, None, 5);
        assert_eq!(strikes(&tally)[2], (1, Striker::Alone, 5));
    }

    #[test]
    fn a_debuff_counts_for_the_party_of_the_next_blow() {
        let mut tally = Tally::default();
        tally.strike_indirectly(1, 10);
        assert_eq!(strikes(&tally), [(1, Striker::Unasked, 10)]);
        tally.strike(1, Some(8), 10);
        tally.strike_indirectly(1, 5);
        assert_eq!(strikes(&tally), [(1, Striker::Party(8), 25)]);
    }

    #[test]
    fn what_other_npcs_take_costs_experience_twice() {
        let mut tally = Tally::default();
        assert_eq!(
            tally.reward(0, 100),
            Reward {
                exp: 1.0,
                loot: 1.0
            }
        );
        tally.strike(1, None, 75);
        tally.struck_by_npc(25);
        let reward = tally.reward(75, 100);
        assert_eq!(reward.loot, 0.75);
        assert_eq!(reward.exp, 0.75 * 0.75);
    }
}
