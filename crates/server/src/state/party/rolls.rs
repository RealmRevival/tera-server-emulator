// SPDX-License-Identifier: AGPL-3.0-only
//! The dice window of a party. For the special items its looting rule names (`loot.rs`), the
//! members in range roll or pass (`S_ASK_BIDDING_RARE_ITEM`, `C_TRY_ITEM_BIDDING`).
//! Each roll is a distinct number from 1 to 100, a party rolls for one drop at a
//! time and the highest roll takes it. When everyone passes the drop goes back on the ground
//! for the next pickup. Members whose class cannot use the item see the window without rolling.
//! Bidding with gold is not modelled; the dice window stands in for it.

use std::{
    collections::{HashMap, VecDeque},
    io,
    time::Duration,
};
use tokio::time::Instant;

use tera_assets::constant;
use tera_protocol::{packets::*, wire::Packet};

use super::{
    Directory,
    loot::{award, distinct_roll},
    send,
};
use crate::{
    npcs::LootDrop,
    online::{Online, Player},
    social::system_message,
};

/// How long members have to roll or pass.
fn roll_time() -> Duration {
    Duration::from_secs_f64(constant("loot_roll_sec"))
}
/// The roll stays open this much longer than the window the client shows.
const ROLL_GRACE: Duration = Duration::from_millis(500);

/// `S_ASK_BIDDING_RARE_ITEM.Method` for dice rolls.
const DICE: i32 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// Only watches the others roll.
    Excluded,
    Waiting,
    Passed,
    Rolled(i32),
}

struct Roll {
    index: u32,
    drop: LootDrop,
    /// The members in range when the roll began, with their answers.
    members: Vec<(i32, Answer)>,
    /// Set when the roll is shown; queued rolls wait for the one before.
    deadline: Option<Instant>,
}

impl Roll {
    fn is_open(&self) -> bool {
        self.members
            .iter()
            .any(|&(_, answer)| answer == Answer::Waiting)
    }

    /// Counts the missing answers of `player`, or of everybody, as passes and ends a shown
    /// roll nobody has to answer any more.
    fn pass_for(&mut self, player: Option<i32>) {
        for (member, answer) in &mut self.members {
            if player.is_none_or(|player| player == *member) && *answer == Answer::Waiting {
                *answer = Answer::Passed;
            }
        }
        if !self.is_open() && self.deadline.is_some() {
            self.deadline = Some(Instant::now());
        }
    }
}

#[derive(Default)]
pub(crate) struct Rolls {
    queues: HashMap<u64, VecDeque<Roll>>,
    next_index: u32,
}

impl Rolls {
    /// Whether `group` rolls for a drop.
    pub(super) fn running(&self, group: u64) -> bool {
        self.queues.contains_key(&group)
    }

    /// Whether `group` rolls for a drop of the kind `item`, now or later.
    fn offers(&self, group: u64, item: u32) -> bool {
        let mut rolls = self.queues.get(&group).into_iter().flatten();
        rolls.any(|roll| roll.drop.item_id == item)
    }

    /// Whether `player` can still win the roll shown to `group`. Who passed or only watches
    /// cannot.
    pub(super) fn takes_part(&self, group: u64, player: i32) -> bool {
        self.queues
            .get(&group)
            .and_then(VecDeque::front)
            .is_some_and(|roll| {
                roll.members.iter().any(|&(member, answer)| {
                    member == player && matches!(answer, Answer::Waiting | Answer::Rolled(_))
                })
            })
    }
}

/// Sends a system message to a member.
pub(super) fn notice(player: &Player, name: &str, params: &[(&str, &str)]) -> io::Result<()> {
    for frame in system_message(name, params)? {
        send(player, frame);
    }
    Ok(())
}

impl Directory {
    /// Whether the party of `player` rolls for a drop of the kind `item`.
    pub(crate) fn rolls_for(&self, player: i32, item: u32) -> bool {
        self.group(player)
            .is_some_and(|group| self.rolls.offers(group, item))
    }

    /// Starts a roll for `drop` among the members `near` it, of whom `rolling` take part. A
    /// party that already rolls hears how many drops wait.
    pub(super) fn start_roll(
        &mut self,
        online: &Online,
        group: u64,
        drop: LootDrop,
        (near, rolling): (Vec<i32>, Vec<i32>),
    ) -> io::Result<()> {
        self.rolls.next_index = self.rolls.next_index.wrapping_add(1).max(1);
        let members = near
            .into_iter()
            .map(|member| {
                let answer = if rolling.contains(&member) {
                    Answer::Waiting
                } else {
                    Answer::Excluded
                };
                (member, answer)
            })
            .collect();
        let queue = self.rolls.queues.entry(group).or_default();
        queue.push_back(Roll {
            index: self.rolls.next_index,
            drop,
            members,
            deadline: None,
        });
        if queue.len() == 1 {
            return self.show_roll(online, group);
        }
        let waiting = S_UPDATE_BIDDING_COUNT {
            Count: queue.len() as i32 - 1,
        }
        .encode()?;
        for member in &self.groups[&group] {
            send(member, waiting.clone());
        }
        Ok(())
    }

    /// Shows the first queued roll of `group` to its members.
    fn show_roll(&mut self, online: &Online, group: u64) -> io::Result<()> {
        let Some(queue) = self.rolls.queues.get_mut(&group) else {
            return Ok(());
        };
        let remaining = queue.len().saturating_sub(1) as i32;
        let Some(roll) = queue.front_mut() else {
            return Ok(());
        };
        if !roll.is_open() {
            // Everybody who could roll has left the party meanwhile.
            roll.deadline = Some(Instant::now());
            return Ok(());
        }
        let time = roll_time();
        roll.deadline = Some(Instant::now() + time + ROLL_GRACE);
        let mut question = S_ASK_BIDDING_RARE_ITEM {
            Options: Vec::new(),
            Index: roll.index as i32,
            Method: DICE,
            Item: roll.drop.item_id,
            Amount: roll.drop.amount,
            Duration: time.as_secs() as i32,
            Remaining: remaining,
            ..Default::default()
        };
        for (member, answer) in &roll.members {
            if let Some(player) = online.players.get(member) {
                question.CanBid = (*answer == Answer::Waiting).into();
                send(player, question.encode()?);
            }
        }
        Ok(())
    }

    /// `C_TRY_ITEM_BIDDING` (and `C_END_ITEM_BIDDING` as a pass): `player` rolls or passes on
    /// roll `index`. Returns a drop nobody won, to put back on the ground.
    pub fn answer_roll(
        &mut self,
        online: &Online,
        player: i32,
        index: u32,
        rolls: bool,
    ) -> io::Result<Option<LootDrop>> {
        let Some(group) = self.group(player) else {
            return Ok(None);
        };
        let Some(roll) = self
            .rolls
            .queues
            .get_mut(&group)
            .and_then(VecDeque::front_mut)
            .filter(|roll| roll.index == index && roll.deadline.is_some())
        else {
            return Ok(None);
        };
        let Some(position) = roll
            .members
            .iter()
            .position(|&(member, answer)| member == player && answer == Answer::Waiting)
        else {
            return Ok(None);
        };
        let name = online
            .players
            .get(&player)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        if rolls {
            let taken: Vec<i32> = roll
                .members
                .iter()
                .filter_map(|&(_, answer)| match answer {
                    Answer::Rolled(value) => Some(value),
                    _ => None,
                })
                .collect();
            let value = distinct_roll(&taken);
            roll.members[position].1 = Answer::Rolled(value);
            let thrown = S_RESULT_BIDDING_DICE_THROW {
                PlayerId: player as u32,
                Roll: value,
                ..Default::default()
            }
            .encode()?;
            for (member, _) in &roll.members {
                let Some(peer) = online.players.get(member) else {
                    continue;
                };
                send(peer, thrown.clone());
                if *member == player {
                    notice(peer, "SMT_JOIN_DIVIDE_DICE", &[])?;
                } else {
                    notice(
                        peer,
                        "SMT_JOIN_DIVIDE_DICE_PATYPLAYER",
                        &[("UserName", &name)],
                    )?;
                }
            }
        } else {
            roll.members[position].1 = Answer::Passed;
            for (member, _) in &roll.members {
                let Some(peer) = online.players.get(member) else {
                    continue;
                };
                if *member == player {
                    notice(peer, "SMT_ABANDON_DIVIDE_DICE", &[])?;
                } else {
                    notice(
                        peer,
                        "SMT_ABANDON_DIVIDE_DICE_PARTYPLAYER",
                        &[("UserName", &name)],
                    )?;
                }
            }
        }
        if roll.is_open() {
            return Ok(None);
        }
        self.finish_roll(online, group)
    }

    /// Ends the rolls whose window closed: members who did not answer pass. Returns the drops
    /// nobody won, to put back on the ground.
    pub fn expire_rolls(&mut self, online: &Online, now: Instant) -> io::Result<Vec<LootDrop>> {
        let expired: Vec<u64> = self
            .rolls
            .queues
            .iter()
            .filter(|(_, queue)| {
                queue
                    .front()
                    .and_then(|roll| roll.deadline)
                    .is_some_and(|deadline| deadline <= now)
            })
            .map(|(&group, _)| group)
            .collect();
        let mut unclaimed = Vec::new();
        for group in expired {
            if let Some(roll) = self
                .rolls
                .queues
                .get_mut(&group)
                .and_then(VecDeque::front_mut)
            {
                for (member, answer) in &mut roll.members {
                    if *answer == Answer::Waiting {
                        *answer = Answer::Passed;
                        if let Some(player) = online.players.get(member) {
                            notice(player, "SMT_BIDDING_DICE_TIMEOUT", &[])?;
                        }
                    }
                }
            }
            unclaimed.extend(self.finish_roll(online, group)?);
        }
        Ok(unclaimed)
    }

    /// Closes the first roll of `group`: the highest roll wins and receives the drop in its
    /// session. Then the kicks that waited for it happen and the next queued roll shows.
    /// Returns the drop when nobody won it.
    fn finish_roll(&mut self, online: &Online, group: u64) -> io::Result<Option<LootDrop>> {
        let Some(queue) = self.rolls.queues.get_mut(&group) else {
            return Ok(None);
        };
        let Some(mut roll) = queue.pop_front() else {
            return Ok(None);
        };
        let winner = roll
            .members
            .iter()
            .filter_map(|&(member, answer)| match answer {
                Answer::Rolled(value) => Some((value, member)),
                _ => None,
            })
            .max()
            .map(|(_, member)| member);
        let result = S_RESULT_ITEM_BIDDING {
            WinnerPlayerId: winner.unwrap_or(0) as u32,
            ..Default::default()
        }
        .encode()?;
        for (member, _) in &roll.members {
            if let Some(player) = online.players.get(member) {
                send(player, result.clone());
            }
        }
        let unclaimed = if let Some(winner) = winner {
            roll.drop.hold_for(vec![winner]);
            award(online, winner, roll.drop)
        } else {
            let members = roll.members.iter().map(|&(member, _)| member).collect();
            roll.drop.hold_for(members);
            Some(roll.drop)
        };
        self.carry_out_kicks(group)?;
        if self
            .rolls
            .queues
            .get(&group)
            .is_some_and(VecDeque::is_empty)
        {
            self.rolls.queues.remove(&group);
        } else {
            self.show_roll(online, group)?;
        }
        Ok(unclaimed)
    }

    /// Ends every roll of a party that no longer exists; the numbers thrown so far count.
    pub(super) fn close_rolls(&mut self, group: u64) {
        for roll in self.rolls.queues.get_mut(&group).into_iter().flatten() {
            roll.pass_for(None);
        }
    }

    /// A member left or went offline: they take no part in the rolls any more, even when they
    /// already rolled.
    pub(super) fn leave_rolls(&mut self, player: i32) {
        for roll in self.rolls.queues.values_mut().flatten() {
            roll.pass_for(Some(player));
            roll.members.retain(|&(member, _)| member != player);
        }
    }
}

#[cfg(test)]
mod tests {
    use tera_protocol::{field_u16, opcode};

    use super::*;
    use crate::{
        npcs::WorldSpace,
        online::WorkEvent,
        party::{DropOwners, testing::player},
    };

    fn drop_of(id: u64) -> LootDrop {
        let now = Instant::now();
        LootDrop {
            game_id: id,
            space: WorldSpace::Shared(5),
            item_id: 5000,
            amount: 1,
            xyz: [0.0; 3],
            owners: DropOwners {
                players: vec![1, 2, 3],
                party: None,
            },
            owner_name: String::new(),
            owner_game_id: 1,
            source: 0,
            reserved_until: now,
            expires_at: now,
            binds: false,
        }
    }

    fn request(packet: &impl Packet) -> Vec<u8> {
        packet.encode().unwrap()
    }

    /// The rolls `inbox` holds a question for.
    fn asked(inbox: &mut tokio::sync::mpsc::Receiver<Vec<u8>>) -> Vec<i32> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_ASK_BIDDING_RARE_ITEM)
            .map(|frame| S_ASK_BIDDING_RARE_ITEM::decode(&frame).unwrap().Index)
            .collect()
    }

    #[test]
    fn a_silent_member_delays_a_kick_for_one_roll_only() {
        let (alice, mut alice_inbox, mut alice_work) = player(1);
        let (boris, mut boris_inbox, mut boris_work) = player(2);
        let (clara, _clara_inbox, _clara_work) = player(3);
        let mut online = Online::default();
        for member in [&alice, &boris, &clara] {
            online.players.insert(member.id, member.clone());
        }
        let mut parties = Directory::default();
        parties.gm_make_party(alice, vec![boris, clara]).unwrap();
        let group = parties.group(1).unwrap();
        for id in 1..=3 {
            let everybody = (vec![1, 2, 3], vec![1, 2, 3]);
            parties
                .start_roll(&online, group, drop_of(id), everybody)
                .unwrap();
        }
        let now = Instant::now();
        let kick = request(&C_BAN_PARTY_MEMBER {
            PlayerId: 2,
            ..Default::default()
        });
        parties
            .manage(opcode::C_BAN_PARTY_MEMBER, 1, &kick)
            .unwrap();
        let agree = request(&C_ANSWER_BANNING_PARTY_MEMBER {
            PlayerId: 2,
            Agrees: true,
            ..Default::default()
        });
        parties
            .manage(opcode::C_ANSWER_BANNING_PARTY_MEMBER, 3, &agree)
            .unwrap();
        // Neither a kick nor a dismissal decides a roll.
        parties.answer_roll(&online, 1, 1, true).unwrap();
        let dismiss = request(&C_DISMISS_PARTY {});
        parties
            .manage(opcode::C_DISMISS_PARTY, 1, &dismiss)
            .unwrap();
        assert_eq!(parties.members(2).len(), 3);
        assert!(alice_work.try_recv().is_err());

        // Boris stays silent: the first roll times out, and the others go on without him.
        parties
            .expire_rolls(&online, now + 2 * roll_time())
            .unwrap();
        assert!(matches!(alice_work.try_recv(), Ok(WorkEvent::Loot(drop)) if drop.game_id == 1));
        assert!(parties.members(2).is_empty());
        assert_eq!(asked(&mut alice_inbox), [1, 2]);
        assert_eq!(asked(&mut boris_inbox), [1]);
        parties.answer_roll(&online, 1, 2, false).unwrap();
        parties.answer_roll(&online, 3, 2, false).unwrap();
        assert_eq!(asked(&mut alice_inbox), [3]);
        assert!(asked(&mut boris_inbox).is_empty());

        // Who passed can be kicked at once; the party of two ends with the next one.
        parties.answer_roll(&online, 3, 3, false).unwrap();
        let kick = request(&C_BAN_PARTY_MEMBER {
            PlayerId: 3,
            ..Default::default()
        });
        parties
            .manage(opcode::C_BAN_PARTY_MEMBER, 1, &kick)
            .unwrap();
        assert!(parties.members(1).is_empty());
        let left = parties.expire_rolls(&online, Instant::now()).unwrap();
        assert_eq!((left.len(), &left[0].owners.players), (1, &vec![1]));
        assert!(parties.rolls.queues.is_empty() && boris_work.try_recv().is_err());
    }

    #[test]
    fn the_last_member_of_a_party_keeps_the_roll() {
        let (alice, _alice_inbox, mut alice_work) = player(1);
        let (boris, _boris_inbox, _boris_work) = player(2);
        let mut online = Online::default();
        for member in [&alice, &boris] {
            online.players.insert(member.id, member.clone());
        }
        let mut parties = Directory::default();
        parties.gm_make_party(alice, vec![boris]).unwrap();
        let group = parties.group(1).unwrap();
        parties
            .start_roll(&online, group, drop_of(1), (vec![1, 2], vec![1, 2]))
            .unwrap();
        // Alice rolls and leaves as the second-last member: Boris, who has not answered, does
        // not lose the drop to her.
        parties.answer_roll(&online, 1, 1, true).unwrap();
        parties.manage(opcode::C_LEAVE_PARTY, 1, &[]).unwrap();
        let left = parties.expire_rolls(&online, Instant::now()).unwrap();
        assert_eq!((left.len(), &left[0].owners.players), (1, &vec![2]));
        assert!(alice_work.try_recv().is_err());
    }
}
