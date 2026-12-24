// SPDX-License-Identifier: AGPL-3.0-only
//! Players and parties that wait in the pool of the instance matching window
//! ([`crate::matching`]). A match makes one party of them, which goes to its dungeon as in
//! `matched.rs`. Whatever changes a waiting party takes it out of the pool.

use std::io;

use tera_datacenter::{Composition, MatchRole};
use tera_protocol::{packets::*, wire::Packet};

use super::{Content, Directory, send};
use crate::{
    matching::{Unit, Wish},
    online::Player,
    social::system_message,
};

impl Directory {
    /// Lets `members`, the leader first, wait for `contents`, or for more if they wait
    /// already. Each request keeps its own roles. The first match is made at once. False when
    /// the party has changed in the meantime.
    pub fn enqueue(
        &mut self,
        members: Vec<(Player, MatchRole)>,
        contents: Vec<Content>,
        wants_lead: bool,
        needed: impl Fn(Content) -> Option<Composition>,
    ) -> io::Result<bool> {
        let players: Vec<i32> = members.iter().map(|(player, _)| player.id).collect();
        if !self.are_a_party(&players) || self.is_away(players[0]) || !self.are_all_there(&members)
        {
            return Ok(false);
        }
        let leader = players[0];
        let added = S_ADD_INTER_PARTY_MATCH_POOL {
            Contents: contents
                .iter()
                .map(|content| MatchPoolContent {
                    Members: members
                        .iter()
                        .enumerate()
                        .map(|(index, (player, role))| MatchPoolMember {
                            PlayerId: player.id as u32,
                            WantsLead: wants_lead && index == 0,
                            Role: *role as i32,
                            ..Default::default()
                        })
                        .collect(),
                    Id: content.dungeon,
                    FreeRoles: content.free_roles.into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
        .encode()?;
        let notice = system_message(
            if members.len() > 1 {
                "SMT_DUNGEONMATCHING_PARTYREQUEST"
            } else {
                "SMT_DUNGEONMATCHING_REQUEST"
            },
            &[],
        )?;
        for (player, _) in &members {
            send(player, added.clone());
            for frame in &notice {
                send(player, frame.clone());
            }
        }
        let wishes = contents.iter().map(|&content| Wish {
            content,
            roles: members.iter().map(|&(_, role)| role).collect(),
            wants_lead,
        });
        if let Some(unit) = self.pool.unit(leader) {
            // The unit keeps its order when the lead changes, and roles go by that order.
            let role = |id| members.iter().find(|(player, _)| player.id == id);
            let roles: Vec<_> = unit.members.iter().filter_map(|&id| role(id)).collect();
            let roles: Vec<_> = roles.iter().map(|(_, role)| *role).collect();
            unit.wishes.extend(wishes.map(|wish| Wish {
                roles: roles.clone(),
                ..wish
            }));
        } else {
            self.pool.add(Unit {
                members: players,
                wishes: wishes.collect(),
                held: false,
            });
            let players = members.into_iter().map(|(player, _)| (player.id, player));
            self.waiting.extend(players);
        }
        for content in contents {
            if let Some(composition) = needed(content) {
                self.compositions.insert(content, composition);
            }
        }
        self.match_waiting()?;
        Ok(true)
    }

    /// Asks those who fit into parties that recruit, and makes new parties of the others.
    pub(super) fn match_waiting(&mut self) -> io::Result<()> {
        self.ask_to_join()?;
        loop {
            let contents = self.pool.contents();
            let needed = |content| self.compositions.get(&content).copied();
            let Some((content, units)) = self.pool.take_match(&contents, needed) else {
                return Ok(());
            };
            let seats = self.compositions[&content].members;
            self.unite(units, content, seats)?;
        }
    }

    /// What `player` or its party waits for.
    pub fn waits_for(&mut self, player: i32) -> Vec<Content> {
        let unit = self.pool.unit(player);
        unit.map_or_else(Vec::new, |unit| unit.contents())
    }

    /// Takes off what `player` waits for and `may` no longer enter, since its level or gear has
    /// changed.
    pub fn look_again(&mut self, player: i32, may: impl Fn(Content) -> bool) -> io::Result<()> {
        let mut gone = self.waits_for(player);
        gone.retain(|&content| !may(content));
        self.withdraw(player, &gone).map(|_| ())
    }

    /// Makes one party of `units` and sends it to its dungeon. The first who would like to
    /// lead does, otherwise who has waited longest.
    fn unite(&mut self, units: Vec<Unit<Content>>, content: Content, seats: u32) -> io::Result<()> {
        for unit in &units {
            self.tell_unit_gone(unit, &unit.contents())?;
        }
        let wishes: Vec<_> = units.iter().map(|unit| unit.wish(content)).collect();
        let leads = |wish: &Option<&Wish<Content>>| wish.is_some_and(|wish| wish.wants_lead);
        let first = wishes.iter().position(leads).unwrap_or(0);
        let mut members = Vec::new();
        for (index, unit) in units.iter().enumerate() {
            let at = if index == first { 0 } else { members.len() };
            let roles = wishes[index].map_or(&[][..], |wish| &wish.roles);
            let known = unit.members.iter().zip(roles);
            let known =
                known.filter_map(|(player, &role)| Some((self.waiting.remove(player)?, role)));
            let mut known: Vec<_> = known.collect();
            // Who leads the party now may not have asked first.
            let party = self.members(unit.members[0]).first();
            if let Some(leader) = party.map(|leader| leader.id) {
                known.sort_by_key(|(player, _)| player.id != leader);
            }
            members.splice(at..at, known);
        }
        for unit in &units {
            if let Some(party) = self.group(unit.members[0]) {
                self.dissolve(party)?;
            }
        }
        self.next_id += 1;
        let id = u64::from(self.next_id) | (1 << 42);
        let players = members.iter().map(|(player, _)| player.clone());
        self.groups.insert(id, players.collect());
        self.begin_run(members, content, seats)?;
        self.bind_run(id)
    }

    /// Takes `contents` off what `player`'s party waits for. The party is out of the pool with
    /// the last of them. False when it waits for none of them.
    pub fn withdraw(&mut self, player: i32, contents: &[Content]) -> io::Result<bool> {
        let Some(unit) = self.pool.unit(player) else {
            return Ok(false);
        };
        let mut gone = unit.contents();
        gone.retain(|content| contents.contains(content));
        if gone.is_empty() {
            return Ok(false);
        }
        unit.wishes.retain(|wish| !gone.contains(&wish.content));
        let unit = if unit.wishes.is_empty() {
            self.pool.remove(player)
        } else {
            Some(unit.clone())
        };
        if let Some(unit) = unit {
            self.tell_unit_gone(&unit, &gone)?;
            self.notify_unit(&unit, "SMT_DUNGEONMATCHING_CANCEL")?;
            if unit.wishes.is_empty() {
                self.forget_waiting(&unit);
                self.forget_question(unit.members[0]);
            } else {
                self.withdraw_question(unit.members[0], &gone)?;
            }
        }
        Ok(true)
    }

    /// `player` goes to a battleground and waits for no dungeon any more.
    pub(crate) fn stop_waiting(&mut self, player: i32) -> io::Result<()> {
        self.leave_queue(player, "SMT_DUNGEONMATCHING_CANCEL")
    }

    /// Takes the unit of `player` out of the pool, because of what `reason` tells its members.
    pub(super) fn leave_queue(&mut self, player: i32, reason: &str) -> io::Result<()> {
        if let Some(unit) = self.pool.remove(player) {
            self.tell_unit_gone(&unit, &unit.contents())?;
            self.notify_unit(&unit, reason)?;
            self.forget_waiting(&unit);
            self.forget_question(unit.members[0]);
        }
        Ok(())
    }

    fn forget_waiting(&mut self, unit: &Unit<Content>) {
        for player in &unit.members {
            self.waiting.remove(player);
        }
    }

    /// Takes `contents` out of the members' windows.
    pub(super) fn tell_unit_gone(
        &self,
        unit: &Unit<Content>,
        contents: &[Content],
    ) -> io::Result<()> {
        let gone = S_DEL_INTER_PARTY_MATCH_POOL {
            Contents: contents
                .iter()
                .map(|content| MatchContent {
                    Id: content.dungeon,
                    FreeRoles: content.free_roles.into(),
                    ..Default::default()
                })
                .collect(),
        }
        .encode()?;
        for player in unit.members.iter().filter_map(|id| self.waiting.get(id)) {
            send(player, gone.clone());
        }
        Ok(())
    }

    fn notify_unit(&self, unit: &Unit<Content>, message: &str) -> io::Result<()> {
        let frames = system_message(message, &[])?;
        for player in unit.members.iter().filter_map(|id| self.waiting.get(id)) {
            for frame in &frames {
                send(player, frame.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::party::testing::player;
    use MatchRole::{Damage, Healer, Tank};

    const HIDEOUT: Content = Content {
        dungeon: 9087,
        free_roles: false,
    };

    fn trio(_: Content) -> Option<Composition> {
        Some(Composition {
            id: 1,
            members: 3,
            least: [1, 1, 1],
            most: [1, 1, 1],
            free: 0,
        })
    }

    fn codes(inbox: &mut mpsc::Receiver<Vec<u8>>) -> Vec<u16> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .map(|frame| field_u16(&frame, 2).unwrap())
            .collect()
    }

    #[test]
    fn a_match_makes_one_party_led_by_the_first_who_wants_to() {
        let mut parties = Directory::default();
        let (alice, mut to_alice, _) = player(1);
        let (boris, _boris, _) = player(2);
        let (clara, _clara, _) = player(3);
        parties
            .gm_make_party(alice.clone(), vec![boris.clone()])
            .unwrap();
        let pair = vec![(alice, Tank), (boris, Damage)];
        parties.enqueue(pair, vec![HIDEOUT], false, trio).unwrap();
        assert_eq!(parties.waits_for(2), [HIDEOUT]);
        codes(&mut to_alice);

        parties
            .enqueue(vec![(clara, Healer)], vec![HIDEOUT], true, trio)
            .unwrap();
        let members: Vec<_> = parties.members(1).iter().map(|member| member.id).collect();
        assert_eq!(members, [3, 1, 2]);
        assert!(parties.waits_for(1).is_empty() && parties.waiting.is_empty());
        assert!(parties.may_enter(2, 9087));
        // The window's queue is empty before it asks, or it would not.
        let codes = codes(&mut to_alice);
        let at = |code| codes.iter().position(|known| *known == code).unwrap();
        assert!(at(S_DEL_INTER_PARTY_MATCH_POOL::OPCODE) < at(S_FIN_INTER_PARTY_MATCH::OPCODE));
        assert!(at(S_PARTY_MEMBER_LIST::OPCODE) < at(S_FIN_INTER_PARTY_MATCH::OPCODE));
    }

    #[test]
    fn each_request_keeps_its_own_roles() {
        let mut parties = Directory::default();
        let other = Content {
            dungeon: 9088,
            free_roles: false,
        };
        let (alice, mut to_alice, _) = player(1);
        let mut wait = |player: Player, role, content, lead| {
            let alone = vec![(player, role)];
            assert!(parties.enqueue(alone, vec![content], lead, trio).unwrap());
        };
        wait(alice.clone(), Tank, HIDEOUT, true);
        wait(alice, Healer, other, false);
        let (boris, _boris, _) = player(2);
        wait(boris, Tank, other, true);
        let (clara, _clara, _) = player(3);
        wait(clara, Damage, other, false);
        // Alice heals there, and only at the hideout she wanted to lead.
        let members: Vec<_> = parties.members(1).iter().map(|member| member.id).collect();
        assert_eq!(members, [2, 1, 3]);
        let roles = std::iter::from_fn(|| to_alice.try_recv().ok())
            .find(|frame| field_u16(frame, 2).unwrap() == S_SYS_PARTY_INFO::OPCODE)
            .unwrap();
        let roles = S_SYS_PARTY_INFO::decode(&roles).unwrap().Members;
        assert_eq!((roles[1].PlayerId, roles[1].Role), (1, Healer as i32));
        assert!(parties.waits_for(1).is_empty());
    }

    #[test]
    fn a_new_leader_asks_with_the_right_roles_and_leads_the_match() {
        let mut parties = Directory::default();
        let other = Content {
            dungeon: 9088,
            free_roles: false,
        };
        let (alice, _alice, _) = player(1);
        let (boris, _boris, _) = player(2);
        parties
            .gm_make_party(alice.clone(), vec![boris.clone()])
            .unwrap();
        let pair = vec![(alice.clone(), Tank), (boris.clone(), Damage)];
        parties.enqueue(pair, vec![HIDEOUT], false, trio).unwrap();
        assert!(parties.gm_manage(1, 2, false).unwrap());
        let pair = vec![(boris, Damage), (alice, Tank)];
        assert!(parties.enqueue(pair, vec![other], false, trio).unwrap());

        let (clara, mut to_clara, _) = player(3);
        parties
            .enqueue(vec![(clara, Healer)], vec![other], false, trio)
            .unwrap();
        let members: Vec<_> = parties.members(1).iter().map(|member| member.id).collect();
        assert_eq!(members, [2, 1, 3]);
        let roles = std::iter::from_fn(|| to_clara.try_recv().ok())
            .find(|frame| field_u16(frame, 2).unwrap() == S_SYS_PARTY_INFO::OPCODE)
            .unwrap();
        let roles = S_SYS_PARTY_INFO::decode(&roles).unwrap().Members;
        let roles: Vec<_> = roles.iter().map(|one| (one.PlayerId, one.Role)).collect();
        let wanted = [(2, Damage), (1, Tank), (3, Healer)];
        assert_eq!(roles, wanted.map(|(id, role)| (id, role as i32)));
    }

    #[test]
    fn who_outgrows_a_dungeon_waits_for_the_others() {
        let mut parties = Directory::default();
        let free = Content {
            free_roles: true,
            ..HIDEOUT
        };
        let (alice, _alice, _) = player(1);
        parties
            .enqueue(vec![(alice, Tank)], vec![HIDEOUT, free], false, trio)
            .unwrap();
        parties.look_again(1, |_| true).unwrap();
        assert_eq!(parties.waits_for(1), [HIDEOUT, free]);
        parties.look_again(1, |content| content.free_roles).unwrap();
        assert_eq!(parties.waits_for(1), [free]);
        parties.look_again(1, |_| false).unwrap();
        assert!(parties.waiting.is_empty());
    }

    #[test]
    fn a_party_that_changes_or_goes_into_a_dungeon_waits_no_longer() {
        let mut parties = Directory::default();
        let (alice, mut to_alice, _) = player(1);
        let (boris, _boris, _) = player(2);
        let queue = |parties: &mut Directory| {
            let pair = vec![(alice.clone(), Tank), (boris.clone(), Damage)];
            parties
                .gm_make_party(alice.clone(), vec![boris.clone()])
                .unwrap();
            parties.enqueue(pair, vec![HIDEOUT], false, trio).unwrap();
            assert_eq!(parties.waits_for(1), [HIDEOUT]);
        };
        queue(&mut parties);
        codes(&mut to_alice);
        parties.disconnect(2);
        assert!(parties.waits_for(1).is_empty() && parties.waiting.is_empty());
        assert!(codes(&mut to_alice).contains(&S_DEL_INTER_PARTY_MATCH_POOL::OPCODE));

        queue(&mut parties);
        parties.moved(2, 7001).unwrap();
        assert_eq!(parties.waits_for(1), [HIDEOUT], "any other place will do");
        parties.moved(2, 9088).unwrap();
        assert!(parties.waits_for(1).is_empty());
    }

    #[test]
    fn what_a_party_waits_for_can_be_withdrawn_one_by_one() {
        let mut parties = Directory::default();
        let (alice, mut to_alice, _) = player(1);
        let free = Content {
            free_roles: true,
            ..HIDEOUT
        };
        let alone = vec![(alice, Tank)];
        parties
            .enqueue(alone.clone(), vec![HIDEOUT], false, trio)
            .unwrap();
        parties.enqueue(alone, vec![free], false, trio).unwrap();
        assert_eq!(parties.waits_for(1), [HIDEOUT, free]);
        assert!(parties.withdraw(1, &[HIDEOUT]).unwrap());
        assert!(!parties.withdraw(1, &[HIDEOUT]).unwrap());
        assert_eq!(parties.waits_for(1), [free]);
        assert!(parties.withdraw(1, &[free]).unwrap());
        assert!(parties.waits_for(1).is_empty() && parties.waiting.is_empty());
        let deleted = codes(&mut to_alice);
        let deleted = deleted
            .iter()
            .filter(|code| **code == S_DEL_INTER_PARTY_MATCH_POOL::OPCODE);
        assert_eq!(deleted.count(), 2);
    }
}
