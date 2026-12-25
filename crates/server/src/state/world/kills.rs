// SPDX-License-Identifier: AGPL-3.0-only
//! Whose kill the death of a monster is.
//!
//! It belongs to the first party that took HP from the monster, or to the player who did so alone.
//! Those of them count who are near when it dies. If none of them is, the next party that struck
//! follows, and so on.

use super::*;
use crate::{
    npcs::{Kill, Reward},
    party::DropOwners,
};

/// An owner of a kill, and where it hears of it.
#[derive(Clone)]
pub struct Owner {
    pub id: i32,
    pub class: i32,
    pub level: i32,
    pub alive: bool,
    /// Near enough to the monster for experience and loot.
    pub near: bool,
    pub mailbox: tokio::sync::mpsc::Sender<crate::online::WorkEvent>,
}

/// What the owners of a kill get. Settled before the first of several kills at once: any of them
/// may take the player elsewhere.
pub struct KillScene {
    pub space: WorldSpace,
    /// All owners in the world space of the monster.
    pub owners: Vec<Owner>,
    /// Who may pick up its drops.
    pub finders: DropOwners,
    /// How much more likely loot is, by what the party carries.
    pub loot_chance: f64,
    pub reward: Reward,
    /// Class and damage of the owners who are near, for the loot of one class.
    pub fighters: Vec<(i32, i64)>,
}

/// Who sees to a kill.
pub enum Taker {
    /// This player, who is one of its owners.
    Here(KillScene),
    There(tokio::sync::mpsc::Sender<crate::online::WorkEvent>),
    /// None of those who struck is there any more.
    Nobody,
}

impl Visit {
    /// Decides who owns `kill`.
    pub fn taker(&self, kill: &Kill) -> Taker {
        let me = self.character().Id;
        let claims = self.parties.lock().claims(&kill.tally, me);
        let reach = tera_assets::constant("loot_distribution_distance") as f32;
        let anywhere = kill.space.is_dungeon();
        let (claim, owners) = {
            let online = self.online.lock();
            let owner = |id: &i32| {
                let players = online.players.get(id);
                let player = players.filter(|player| kill.space.contains_player(player))?;
                let at = [player.x, player.y, player.z];
                let distance = tera_datacenter::distance_squared(at, kill.xyz);
                Some(Owner {
                    id: player.id,
                    class: player.class,
                    level: player.level,
                    alive: player.hp > 0,
                    near: anywhere || distance <= reach * reach,
                    mailbox: player.work_mailbox.clone(),
                })
            };
            let mut there = claims
                .into_iter()
                .map(|claim| {
                    let owners: Vec<Owner> = claim.members.iter().filter_map(owner).collect();
                    (claim, owners)
                })
                .filter(|(_, owners)| !owners.is_empty())
                .collect::<Vec<_>>();
            let near = |(_, owners): &(_, Vec<Owner>)| owners.iter().any(|owner| owner.near);
            let first = there.iter().position(near).unwrap_or(0);
            if there.is_empty() {
                return Taker::Nobody;
            }
            there.swap_remove(first)
        };
        if owners.iter().all(|owner| owner.id != me) {
            if kill.handed_on {
                return Taker::Nobody;
            }
            let best = owners.iter().max_by_key(|owner| (owner.near, owner.alive));
            return best.map_or(Taker::Nobody, |owner| Taker::There(owner.mailbox.clone()));
        }
        let near = |id| owners.iter().any(|owner| owner.id == id && owner.near);
        let dealt = claim.dealt.iter().filter(|&&(id, _)| near(id));
        let dealt = dealt.fold(0_i64, |sum, &(_, dealt)| sum.saturating_add(dealt));
        let took = |id: i32| {
            let own = claim.dealt.iter().filter(|&&(player, _)| player == id);
            own.fold(0_i64, |sum, &(_, dealt)| sum.saturating_add(dealt))
        };
        let fighters = owners.iter().filter(|owner| owner.near);
        let fighters = fighters.map(|owner| (owner.class, took(owner.id)));
        let fighters = fighters.collect();
        KillScene {
            fighters,
            space: kill.space,
            finders: match claim.party {
                Some(_) => self.drop_owners(),
                None => DropOwners::alone(me),
            },
            loot_chance: self.party_loot_chance(&owners) * self.rookie_luck(kill),
            reward: kill.tally.reward(dealt, kill.max_hp),
            owners,
        }
        .into()
    }
}

impl Visit {
    /// How much more likely the loot of a dungeon's last boss is with a rookie within 100 m.
    fn rookie_luck(&self, kill: &Kill) -> f64 {
        const REACH: f32 = 2_500.0;
        const LUCK: f64 = 1.25;
        let (zone, key) = (self.state.zone, kill.template.key);
        let last = tera_assets::dungeon_clears().iter().any(|clear| {
            (clear.continent_id, clear.hunting_zone_id, clear.template_id)
                == (zone, key.hunting_zone_id, key.template_id)
        });
        let bonus = tera_assets::dungeon_bonus(zone).filter(|bonus| !bonus.party.is_empty());
        let Some(bonus) = bonus.filter(|_| last) else {
            return 1.0;
        };
        let now = Instant::now();
        let online = self.online.lock();
        let near = online.players.values().any(|one| {
            let runs = |id| one.abnormalities.get(id).is_some_and(|&until| until > now);
            let away = [one.x, one.y, one.z];
            let away = away.iter().zip(kill.xyz).map(|(a, b)| (a - b).powi(2));
            bonus.rookie.iter().any(runs)
                && away.sum::<f32>() <= REACH * REACH
                && WorldSpace::for_player(&online, one.zone, one.id) == kill.space
        });
        if near { LUCK } else { 1.0 }
    }
}

impl From<KillScene> for Taker {
    fn from(scene: KillScene) -> Self {
        Self::Here(scene)
    }
}

#[cfg(test)]
mod tests {
    use super::{Taker, Visit};
    use crate::{
        npcs::{Kill, Tally, WorldSpace},
        party::testing::player,
    };
    use std::sync::Arc;

    const SPACE: WorldSpace = WorldSpace::Shared(5);

    /// Alice (1) in the world with Boris (2), Clara (3) and Dora (4), all at the same place.
    async fn world(folder: &std::path::Path) -> Visit {
        let store = tera_database::Store::open(&folder.join("test.db")).unwrap();
        let db = Arc::new(parking_lot::Mutex::new(store));
        let alice = tera_protocol::packets::C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        db.lock().create("first", &alice).unwrap();
        let choice =
            tera_protocol::frame(tera_protocol::opcode::C_SELECT_USER, &1i32.to_le_bytes())
                .unwrap();
        let visit = Visit::select(
            db,
            Default::default(),
            Default::default(),
            Arc::default(),
            Arc::default(),
            "first".into(),
            &choice,
        );
        let visit = visit.await.unwrap().unwrap();
        for id in 1..=4 {
            let (player, ..) = player(id);
            visit.online().lock().players.insert(id, player);
        }
        visit
    }

    /// Makes a party of `members` and returns its number.
    fn team(visit: &Visit, members: &[i32]) -> u64 {
        let mut players: Vec<_> = {
            let online = visit.online().lock();
            members
                .iter()
                .map(|id| online.players[id].clone())
                .collect()
        };
        let leader = players.remove(0);
        let mut parties = visit.parties.lock();
        parties.gm_make_party(leader, players).unwrap();
        parties.party_id(members[0]).unwrap()
    }

    fn prey() -> tera_datacenter::NpcTemplate {
        let dir = tempfile::tempdir().unwrap();
        let rules = dir.path().join("rules.json");
        let npc = r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"MaxHp":100}]}"#;
        std::fs::write(&rules, npc).unwrap();
        let mut catalog = tera_datacenter::RuntimeCatalog::default();
        catalog.load_gameplay_rules(&rules).unwrap();
        let key = tera_datacenter::QuestNpc {
            hunting_zone_id: 9,
            template_id: 502,
        };
        catalog.combat.npc(key).unwrap().clone()
    }

    fn kill(strikes: &[(i32, Option<u64>, i64)]) -> Kill {
        let mut tally = Tally::default();
        for &(player, party, dealt) in strikes {
            tally.strike(player, party, dealt);
        }
        Kill {
            npc_id: 9,
            space: SPACE,
            xyz: [0.0; 3],
            max_hp: 100,
            template: prey(),
            tally,
            encore: false,
            handed_on: false,
        }
    }

    /// The owners of `kill` and their part of the loot when the session of Alice settles it, if
    /// she is one of them.
    fn own(visit: &Visit, kill: &Kill) -> Option<(Vec<i32>, f64)> {
        match visit.taker(kill) {
            Taker::Here(scene) => {
                let mut owners: Vec<i32> = scene.owners.iter().map(|owner| owner.id).collect();
                owners.sort_unstable();
                Some((owners, scene.reward.loot))
            }
            _ => None,
        }
    }

    fn change(visit: &Visit, id: i32, change: impl FnOnce(&mut crate::online::Player)) {
        change(visit.online().lock().players.get_mut(&id).unwrap());
    }

    #[tokio::test]
    async fn the_first_to_strike_owns_the_kill() {
        let dir = tempfile::tempdir().unwrap();
        let visit = world(dir.path()).await;
        let first = kill(&[(1, None, 25), (2, None, 75)]);
        assert_eq!(own(&visit, &first), Some((vec![1], 0.25)));
        // Whoever strikes harder or last gets nothing: the session of Boris hears of it.
        let second = kill(&[(2, None, 25), (1, None, 75)]);
        assert!(matches!(visit.taker(&second), Taker::There(_)));
        // It is not passed around.
        let handed_on = Kill {
            handed_on: true,
            ..second
        };
        assert!(matches!(visit.taker(&handed_on), Taker::Nobody));
        // Nobody struck it: it is of the player it was after.
        assert_eq!(own(&visit, &kill(&[])), Some((vec![1], 1.0)));
    }

    #[tokio::test]
    async fn the_party_of_the_first_blow_owns_the_kill_whoever_of_it_strikes() {
        let dir = tempfile::tempdir().unwrap();
        let visit = world(dir.path()).await;
        let party = Some(team(&visit, &[1, 2]));
        let shared = kill(&[(2, party, 30), (3, None, 50), (1, party, 20)]);
        assert_eq!(own(&visit, &shared), Some((vec![1, 2], 0.5)));
        // The fallen count, those too far away do not.
        change(&visit, 2, |boris| boris.hp = 0);
        assert_eq!(own(&visit, &shared), Some((vec![1, 2], 0.5)));
        change(&visit, 2, |boris| boris.x = 3_100.0);
        assert_eq!(own(&visit, &shared), Some((vec![1, 2], 0.2)));
    }

    #[tokio::test]
    async fn owners_who_are_gone_make_room_for_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let visit = world(dir.path()).await;
        let fight = kill(&[(2, None, 25), (1, None, 75)]);
        assert_eq!(own(&visit, &fight), None);
        // Dead beside the monster it stays the owner.
        change(&visit, 2, |boris| boris.hp = 0);
        assert_eq!(own(&visit, &fight), None);
        // Too far away, in another world or offline it does not.
        change(&visit, 2, |boris| boris.x = 3_100.0);
        assert_eq!(own(&visit, &fight), Some((vec![1], 0.75)));
        change(&visit, 2, |boris| (boris.x, boris.zone) = (0.0, 6));
        assert_eq!(own(&visit, &fight), Some((vec![1], 0.75)));
        visit.online().lock().players.remove(&2);
        assert_eq!(own(&visit, &fight), Some((vec![1], 0.75)));
        change(&visit, 1, |alice| alice.zone = 6);
        assert!(matches!(visit.taker(&fight), Taker::Nobody));
    }

    #[tokio::test]
    async fn a_party_keeps_the_kill_when_the_first_striker_leaves_it() {
        let dir = tempfile::tempdir().unwrap();
        let visit = world(dir.path()).await;
        let party = Some(team(&visit, &[2, 1, 3]));
        let fight = kill(&[(2, party, 50), (1, party, 50), (2, None, 0)]);
        assert_eq!(own(&visit, &fight), Some((vec![1, 2, 3], 1.0)));
        visit.parties.lock().leave(2).unwrap();
        // What the one who left took is lost to them.
        assert_eq!(own(&visit, &fight), Some((vec![1, 3], 0.5)));
        // The end of the party gives its place to the first of its strikers, with the party of
        // now.
        visit.parties.lock().leave(3).unwrap();
        assert_eq!(visit.party_id(), None);
        assert!(matches!(visit.taker(&fight), Taker::There(_)));
        team(&visit, &[2, 1]);
        assert_eq!(own(&visit, &fight), Some((vec![1, 2], 1.0)));
    }

    #[tokio::test]
    async fn a_lone_striker_brings_its_new_party_in_with_the_next_blow() {
        let dir = tempfile::tempdir().unwrap();
        let visit = world(dir.path()).await;
        let party = Some(team(&visit, &[2, 1]));
        // Boris struck alone, then joined Alice.
        assert_eq!(own(&visit, &kill(&[(2, None, 50), (1, party, 50)])), None);
        let fight = kill(&[(2, None, 40), (3, None, 10), (2, party, 25), (1, party, 25)]);
        assert_eq!(own(&visit, &fight), Some((vec![1, 2], 0.5)));
    }
}
