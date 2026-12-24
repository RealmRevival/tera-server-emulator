// SPDX-License-Identifier: AGPL-3.0-only
//! The players in the world by ID, and who is in which space.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Deref,
};

use super::Player;
use crate::{npcs::WorldSpace, party::CopyId};

/// Reads like the map of all players. One who goes to another continent or into another copy of
/// a dungeon leaves and is inserted again, so [`Self::within`] always knows where it is.
#[derive(Default)]
pub struct Crowd {
    all: BTreeMap<i32, Player>,
    /// Who is on a continent, or in one of its copies.
    places: HashMap<(i32, Option<CopyId>), BTreeSet<i32>>,
}

fn place(player: &Player) -> (i32, Option<CopyId>) {
    (player.zone, player.instance)
}

impl Crowd {
    pub fn insert(&mut self, id: i32, player: Player) -> Option<Player> {
        let before = self.remove(&id);
        self.places.entry(place(&player)).or_default().insert(id);
        self.all.insert(id, player);
        before
    }

    pub fn remove(&mut self, id: &i32) -> Option<Player> {
        let player = self.all.remove(id)?;
        if let Some(there) = self.places.get_mut(&place(&player)) {
            there.remove(id);
            if there.is_empty() {
                self.places.remove(&place(&player));
            }
        }
        Some(player)
    }

    /// The player to change it, but not its continent or copy.
    pub fn get_mut(&mut self, id: &i32) -> Option<&mut Player> {
        self.all.get_mut(id)
    }

    /// All players to change them, but not their continents or copies.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Player> {
        self.all.values_mut()
    }

    /// The players in `space`, by ID.
    pub(crate) fn within(&self, space: WorldSpace) -> impl Iterator<Item = &Player> + Clone {
        debug_assert!(
            self.all.values().all(|player| {
                let there = self.places.get(&place(player));
                there.is_some_and(|there| there.contains(&player.id))
            }),
            "a player has moved without being inserted again"
        );
        let there = self.places.get(&(space.zone_id(), space.copy()));
        let ids = there.into_iter().flatten().copied();
        ids.filter_map(|id| self.all.get(&id))
            .filter(move |player| space.contains_player(player))
    }
}

impl Deref for Crowd {
    type Target = BTreeMap<i32, Player>;

    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_is_only_where_it_was_inserted_last() {
        let mut crowd = Crowd::default();
        let ids = |crowd: &Crowd, space| -> Vec<i32> {
            crowd.within(space).map(|player| player.id).collect()
        };
        let (open, copy) = (
            WorldSpace::Shared(5),
            WorldSpace::Copy(5, CopyId::matched(7)),
        );
        for id in [3, 1, 2] {
            crowd.insert(id, crate::npcs::bench_player(id, 5));
        }
        assert_eq!(ids(&crowd, open), [1, 2, 3]);
        assert!(ids(&crowd, WorldSpace::Copy(5, CopyId::private(2))).is_empty());
        let mut second = crowd.remove(&2).unwrap();
        second.instance = copy.copy();
        crowd.insert(2, second);
        assert_eq!(
            (ids(&crowd, open), ids(&crowd, copy)),
            (vec![1, 3], vec![2])
        );
        // Without leaving first, as a relog in another place would.
        let before = crowd.insert(2, crate::npcs::bench_player(2, 6));
        assert_eq!(before.unwrap().instance, copy.copy());
        assert!(ids(&crowd, copy).is_empty());
        assert_eq!(ids(&crowd, WorldSpace::Shared(6)), [2]);
        assert_eq!((crowd.len(), crowd.places.len()), (3, 2));
    }
}
