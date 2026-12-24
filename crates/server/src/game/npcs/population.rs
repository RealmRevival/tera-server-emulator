// SPDX-License-Identifier: AGPL-3.0-only
//! The NPCs of the world by the space they are in.
//!
//! What happens in one space costs nothing for the NPCs of the others, and a space without
//! players rests: once all of its NPCs are at peace the tick leaves it out until a player
//! comes, one of its dead is due to come back, or anything changes in it. NPCs without viewers
//! stand still anyway, so nobody can tell.

use std::{collections::HashMap, ops::Index};
use tokio::time::Instant;

use super::{NpcStatus, SpawnedNpc, WorldSpace};

#[derive(Default)]
struct Room {
    npcs: HashMap<u64, SpawnedNpc>,
    rest: Option<Rest>,
    /// Something has changed since the last tick ended. The next one has to see it first.
    touched: bool,
}

impl Room {
    fn touch(&mut self) {
        self.rest = None;
        self.touched = true;
    }
}

/// A space nobody has to look after for now.
struct Rest {
    /// When the first of its dead comes back.
    until: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Population {
    rooms: HashMap<WorldSpace, Room>,
    /// Where each NPC is; none ever changes its space.
    homes: HashMap<u64, WorldSpace>,
}

impl Population {
    pub(super) fn insert(&mut self, id: u64, npc: SpawnedNpc) {
        self.homes.insert(id, npc.space);
        let room = self.rooms.entry(npc.space).or_default();
        room.npcs.insert(id, npc);
        room.touch();
    }

    pub(super) fn remove(&mut self, id: &u64) -> Option<SpawnedNpc> {
        let space = self.homes.remove(id)?;
        let room = self.rooms.get_mut(&space)?;
        room.touch();
        room.npcs.remove(id)
    }

    pub(super) fn get(&self, id: &u64) -> Option<&SpawnedNpc> {
        self.rooms.get(self.homes.get(id)?)?.npcs.get(id)
    }

    /// The NPC to change it, so its space wakes.
    pub(super) fn get_mut(&mut self, id: &u64) -> Option<&mut SpawnedNpc> {
        let room = self.rooms.get_mut(self.homes.get(id)?)?;
        room.touch();
        room.npcs.get_mut(id)
    }

    /// Every NPC of the world. Most questions are about one space ([`Self::within`]) or about
    /// those that do something ([`Self::awake`]).
    pub(super) fn values(&self) -> impl Iterator<Item = &SpawnedNpc> + Clone {
        self.rooms.values().flat_map(|room| room.npcs.values())
    }

    pub(super) fn within(&self, space: WorldSpace) -> impl Iterator<Item = &SpawnedNpc> + Clone {
        let room = self.rooms.get(&space);
        room.into_iter().flat_map(|room| room.npcs.values())
    }

    /// The NPCs of `space` to change them, so it wakes.
    pub(super) fn within_mut(
        &mut self,
        space: WorldSpace,
    ) -> impl Iterator<Item = &mut SpawnedNpc> {
        let room = self.rooms.get_mut(&space);
        room.into_iter().flat_map(|room| {
            room.touch();
            room.npcs.values_mut()
        })
    }

    /// The NPCs of the spaces that do not rest: all that fight, move, wait for something or
    /// belong to a player are among them.
    pub(super) fn awake(&self) -> impl Iterator<Item = &SpawnedNpc> + Clone {
        let rooms = self.rooms.values().filter(|room| room.rest.is_none());
        rooms.flat_map(|room| room.npcs.values())
    }

    pub(super) fn awake_mut(&mut self) -> impl Iterator<Item = &mut SpawnedNpc> {
        let rooms = self.rooms.values_mut().filter(|room| room.rest.is_none());
        rooms.flat_map(|room| room.npcs.values_mut())
    }

    /// Keeps the NPCs of `space` that `stays` wants.
    pub(super) fn retain_within(
        &mut self,
        space: WorldSpace,
        mut stays: impl FnMut(&SpawnedNpc) -> bool,
    ) {
        if let Some(room) = self.rooms.get_mut(&space) {
            room.touch();
            room.npcs.retain(|id, npc| {
                let stays = stays(npc);
                if !stays {
                    self.homes.remove(id);
                }
                stays
            });
        }
    }

    pub(super) fn forget_spaces(&mut self, gone: impl Fn(WorldSpace) -> bool) {
        self.rooms.retain(|space, _| !gone(*space));
        self.homes.retain(|_, space| !gone(*space));
    }

    /// The spaces that have NPCs.
    pub(super) fn spaces(&self) -> impl Iterator<Item = WorldSpace> {
        self.rooms.keys().copied()
    }

    /// Before a tick: wakes the spaces with players, and those whose dead come back.
    pub(super) fn wake(&mut self, occupied: impl Fn(WorldSpace) -> bool, now: Instant) {
        for (space, room) in &mut self.rooms {
            let due = |rest: &Rest| rest.until.is_some_and(|at| now >= at);
            if room.rest.as_ref().is_some_and(due) || occupied(*space) {
                room.rest = None;
            }
        }
    }

    /// After a tick: lets the spaces rest that have no players and nothing left to do. One that
    /// has changed stays awake for another tick: the events run last, and what they do to an NPC
    /// can concern others.
    pub(super) fn settle(&mut self, occupied: impl Fn(WorldSpace) -> bool) {
        self.rooms.retain(|_, room| !room.npcs.is_empty());
        for (space, room) in &mut self.rooms {
            if !std::mem::take(&mut room.touched)
                && room.rest.is_none()
                && !occupied(*space)
                && room.npcs.values().all(SpawnedNpc::is_at_rest)
            {
                let dead = room.npcs.values().filter_map(|npc| npc.respawn_at);
                room.rest = Some(Rest { until: dead.min() });
            }
        }
    }
}

impl Index<&u64> for Population {
    type Output = SpawnedNpc;

    fn index(&self, id: &u64) -> &SpawnedNpc {
        self.get(id).expect("the NPC exists")
    }
}

impl SpawnedNpc {
    /// Whether a tick without players would leave the NPC as it is, but for its return from the
    /// dead.
    fn is_at_rest(&self) -> bool {
        !self.alive && self.last_act.is_none()
            || self.state == NpcStatus::Peace
                && !self.returning
                && !self.in_fight
                && self.alert_target.is_none()
                && self.aggro_target.is_none()
                && self.npc_target.is_none()
                && self.decoy.is_none()
                && self.threat.is_empty()
                && self.spread.is_empty()
                && self.enraged_until.is_none()
                && self.active_attack.is_none()
                && self.air_reaction.is_none()
                && self.reaction.is_none()
                && self.fear.is_none()
                && self.abnormalities.is_empty()
                && self.abnormality_frames.is_empty()
                && self.effects == Default::default()
                && self.aftermath.is_empty()
                && self.dialog_partners.is_empty()
                && self.player_owner.is_none()
                && self.combat_ai.is_idle()
                && !self.is_recovering()
    }
}

#[cfg(test)]
impl Population {
    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut SpawnedNpc> {
        self.rooms.values_mut().flat_map(|room| {
            room.touch();
            room.npcs.values_mut()
        })
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &u64> {
        self.homes.keys()
    }

    pub(super) fn len(&self) -> usize {
        self.homes.len()
    }

    pub(super) fn contains_key(&self, id: &u64) -> bool {
        self.homes.contains_key(id)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.homes.is_empty()
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn drain(&mut self) -> impl Iterator<Item = (u64, SpawnedNpc)> {
        let rooms = std::mem::take(self).rooms.into_values();
        rooms.flat_map(|room| room.npcs)
    }

    pub(super) fn retain(&mut self, mut stays: impl FnMut(&u64, &SpawnedNpc) -> bool) {
        for space in self.spaces().collect::<Vec<_>>() {
            self.retain_within(space, |npc| stays(&npc.game_id, npc));
        }
    }

    /// The spaces that rest.
    fn resting(&self) -> Vec<WorldSpace> {
        let rooms = self.rooms.iter();
        let resting = rooms.filter(|(_, room)| room.rest.is_some());
        resting.map(|(space, _)| *space).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        super::{NpcRegistry, tick_bench},
        *,
    };
    use crate::{fallbacks::Usage, online::Players};

    const HERE: WorldSpace = WorldSpace::Shared(1);

    /// Ticks until the first space rests; returns how often.
    fn ticks_to_rest(registry: &mut NpcRegistry, players: &Players) -> usize {
        let resting = |registry: &mut NpcRegistry| {
            registry.tick(players, &Usage::default(), None);
            registry.npcs.resting() == [HERE]
        };
        let ticks = (1..500).find(|_| resting(registry));
        ticks.expect("the space comes to rest")
    }

    #[test]
    fn a_space_rests_without_players_until_there_is_something_to_do() {
        let (mut registry, players) = tick_bench::build(2, 3, 1);
        let usage = Usage::default();
        for _ in 0..5 {
            registry.tick(&players, &usage, None);
        }
        assert!(registry.npcs.resting().is_empty(), "somebody is there");
        let gone = players.lock().players.remove(&1).unwrap();

        // One is far from home: it goes back first.
        let id = registry.npcs.within(HERE).next().unwrap().game_id;
        let npc = registry.npcs.get_mut(&id).unwrap();
        npc.xyz[0] += 300.0;
        npc.returning = true;
        npc.state = NpcStatus::Return;
        assert!(ticks_to_rest(&mut registry, &players) > 3);
        let npc = &registry.npcs[&id];
        assert_eq!((npc.xyz, npc.state), (npc.spawn_xyz, NpcStatus::Peace));

        // A change wakes the space, and it rests until its dead come back.
        let online = players.lock();
        registry.kill_npc(&online, id, None, Instant::now());
        drop(online);
        assert!(registry.npcs.resting().is_empty());
        let soon = Instant::now() + Duration::from_millis(60);
        registry.npcs.get_mut(&id).unwrap().respawn_at = Some(soon);
        assert_eq!(ticks_to_rest(&mut registry, &players), 2);
        assert!(!registry.npcs[&id].alive);
        std::thread::sleep(Duration::from_millis(70));
        registry.tick(&players, &usage, None);
        assert!(registry.npcs[&id].alive);

        // So does a player.
        assert_eq!(registry.npcs.resting(), [HERE]);
        players.lock().players.insert(1, gone);
        registry.tick(&players, &usage, None);
        assert!(registry.npcs.resting().is_empty());
    }

    #[test]
    fn a_tick_follows_every_change_before_a_space_rests() {
        let (mut registry, players) = tick_bench::build(1, 2, 0);
        let ids: Vec<u64> = registry.npcs.keys().copied().collect();
        registry.npcs.get_mut(&ids[1]).unwrap().summoner = Some(super::super::summons::Summoner {
            id: ids[0],
            leaves_with_owner: true,
            ..Default::default()
        });
        ticks_to_rest(&mut registry, &players);
        // An event kills the summoner at the end of a tick.
        registry.kill_npc(&players.lock(), ids[0], None, Instant::now());
        registry.npcs.settle(|_| false);
        assert!(registry.npcs.resting().is_empty());
        ticks_to_rest(&mut registry, &players);
        assert!(!registry.npcs.contains_key(&ids[1]), "the summon has left");
    }

    #[test]
    fn nothing_that_a_player_left_behind_keeps_a_space_awake() {
        let (mut registry, players) = tick_bench::build(1, 2, 1);
        let ids: Vec<u64> = registry.npcs.keys().copied().collect();
        // One NPC that never moves talks to the player when its line breaks.
        let talk = std::sync::Arc::new(());
        registry
            .npcs
            .get_mut(&ids[0])
            .unwrap()
            .presentation
            .fixed_pose = true;
        let conversation = std::sync::Arc::downgrade(&talk);
        let now = Instant::now();
        registry.dialog_event(&players.lock(), ids[0], 1, (0, 1, 0), conversation, now);
        assert_eq!(registry.npcs[&ids[0]].dialog_partners.len(), 1);
        // The other watches the player when an event turns its AI off.
        let watching = registry.npcs.get_mut(&ids[1]).unwrap();
        (watching.alert_target, watching.state) = (Some(1), NpcStatus::Caution);
        watching.turn_ai(&players.lock(), false);
        players.lock().players.remove(&1);
        ticks_to_rest(&mut registry, &players);
        assert!(registry.npcs[&ids[1]].ai_off);
    }

    #[test]
    fn every_npc_is_in_its_space_and_leaves_with_it() {
        let (mut registry, _) = tick_bench::build(2, 3, 0);
        let there = WorldSpace::Shared(2);
        let ids = |registry: &NpcRegistry, space| -> Vec<u64> {
            let npcs = registry.npcs.within(space);
            npcs.map(|npc| npc.game_id).collect()
        };
        let (here, elsewhere) = (ids(&registry, HERE), ids(&registry, there));
        assert_eq!((here.len(), elsewhere.len()), (3, 3));
        assert_eq!(registry.npcs.remove(&here[0]).unwrap().game_id, here[0]);
        assert!(registry.npcs.get(&here[0]).is_none());
        registry
            .npcs
            .retain_within(HERE, |npc| npc.game_id == here[1]);
        assert_eq!(ids(&registry, HERE), [here[1]]);
        registry.forget_spaces(|space| space == there);
        assert_eq!(registry.npcs.len(), 1);
        assert!(!registry.npcs.contains_key(&elsewhere[0]));
        assert_eq!(registry.npcs.within(there).count(), 0);
    }
}
