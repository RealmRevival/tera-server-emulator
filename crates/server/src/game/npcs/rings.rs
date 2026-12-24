// SPDX-License-Identifier: AGPL-3.0-only
//! The rings at the feet of the players a boss is after: one under whom it hates most, another
//! under whom it picked for an attack in between. The player and its party see them. Which
//! monsters have them is up to their data (`showAggroTarget`, `showShorttermTarget`).
//!
//! A ring appears with the first monster that is after the player and goes with the last; what
//! changes in between is not told. Only news are sent, also to members who come near, join or
//! leave.

use super::*;
use crate::party::Parties;

/// `S_USER_EFFECT` changes.
const SHOW: i32 = 1;
const HIDE: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RingKind {
    Hated = 2,
    Picked = 3,
}

/// A monster that is after a player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pursuit {
    player: i32,
    kind: RingKind,
    npc: u64,
}

struct Ring {
    /// The monster it began with, which decides about its look.
    npc: u64,
    /// Who sees it.
    told: HashSet<i32>,
}

#[derive(Default)]
pub(crate) struct Rings(HashMap<(i32, RingKind), Ring>);

impl NpcRegistry {
    /// Whom the monsters with rings are after now.
    pub(crate) fn pursuits(&self) -> Vec<Pursuit> {
        let after = |npc: &SpawnedNpc| {
            let template = &npc.template;
            if !(template.shows_target || template.shows_pick)
                || !npc.alive
                || npc.state != NpcStatus::Combat
            {
                return [None; 2];
            }
            let one = |player: Option<i32>, kind| {
                player.map(|player| Pursuit {
                    player,
                    kind,
                    npc: npc.game_id,
                })
            };
            let hated = npc.aggro_target.filter(|_| template.shows_target);
            let picked = npc.combat_ai.picked(npc.active_attack.is_some());
            [one(hated, RingKind::Hated), one(picked, RingKind::Picked)]
        };
        self.npcs.awake().flat_map(after).flatten().collect()
    }
}

impl Rings {
    /// Tells who may see them what has changed since the last call.
    pub(crate) fn update(&mut self, pursuits: &[Pursuit], parties: &Parties, players: &Players) {
        if pursuits.is_empty() && self.0.is_empty() {
            return;
        }
        let members: HashMap<i32, Vec<i32>> = {
            let parties = parties.lock();
            let after = pursuits.iter().map(|pursuit| pursuit.player);
            let ids = |player| parties.members(player).iter().map(|member| member.id);
            after.map(|id| (id, ids(id).collect())).collect()
        };
        let online = players.lock();
        for pursuit in pursuits {
            let ring = self.0.entry((pursuit.player, pursuit.kind));
            ring.or_insert_with(|| Ring {
                npc: pursuit.npc,
                told: HashSet::new(),
            });
        }
        self.0.retain(|&(id, kind), ring| {
            let goes_on = |one: &Pursuit| (one.player, one.kind) == (id, kind);
            let lasts = pursuits.iter().any(goes_on);
            let send = |to: i32, change| {
                let frame = S_USER_EFFECT {
                    Player: game_id(id),
                    Npc: ring.npc,
                    Kind: kind as i32,
                    Change: change,
                };
                let to = online.players.get(&to);
                to.zip(frame.encode().ok())
                    .is_some_and(|(to, frame)| to.mailbox.try_send(frame).is_ok())
            };
            // An avatar that left the screen took its ring along.
            let sees = |viewer: i32| {
                let there = online.players.get(&viewer);
                there.is_some_and(|there| viewer == id || there.displayed.contains(&id))
            };
            let mut viewers = Vec::new();
            if lasts {
                let party = members.get(&id).into_iter().flatten().copied();
                viewers.push(id);
                viewers.extend(party.filter(|&member| member != id));
                viewers.retain(|&viewer| sees(viewer));
            }
            let gone = |one: &i32| !viewers.contains(one);
            let gone: Vec<i32> = ring.told.iter().copied().filter(gone).collect();
            let news: Vec<i32> = viewers
                .into_iter()
                .filter(|viewer| !ring.told.contains(viewer))
                .collect();
            for viewer in gone {
                // A full mailbox hears of it with the next call.
                if !sees(viewer) || send(viewer, HIDE) {
                    ring.told.remove(&viewer);
                }
            }
            for viewer in news {
                if send(viewer, SHOW) {
                    ring.told.insert(viewer);
                }
            }
            lasts || !ring.told.is_empty()
        });
    }
}

#[cfg(test)]
mod tests;
