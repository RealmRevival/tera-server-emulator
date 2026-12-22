// SPDX-License-Identifier: AGPL-3.0-only
//! Party dice rolls for rare drops (`methodRare` 1). When a member picks up a drop of the
//! leader's rare grade or above (or any gear with `rareEquipment`), the members in the space
//! roll for it (`S_ASK_BIDDING_RARE_ITEM`, `C_TRY_ITEM_BIDDING`).
//! Each roll is a distinct number from 1 to 100, a party rolls for one drop at a
//! time and the highest roll takes it. When everyone passes the drop goes back on the ground
//! for the next pickup.

use std::{
    collections::{HashMap, VecDeque},
    io,
    time::{Duration, Instant},
};

use tera_protocol::{packets::*, wire::Packet};

use super::{Directory, send};
use crate::{
    npcs::LootDrop,
    online::{Online, Player, WorkEvent},
    social::system_message,
};

/// How long members have to roll or pass (`DroppedItem@divideSec`).
fn roll_time() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("party_roll_sec"))
}
/// The roll stays open this much longer than the window the client shows.
const ROLL_GRACE: Duration = Duration::from_millis(500);
/// `C_PARTY_LOOTING_METHOD.MethodRare` for dice rolls.
const DICE: i32 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    Waiting,
    Passed,
    Rolled(i32),
}

struct Roll {
    index: u32,
    drop: LootDrop,
    /// The members in the space when the roll began, with their answers.
    members: Vec<(i32, Answer)>,
    /// Set when the roll is shown; queued rolls wait for the one before.
    deadline: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Rolls {
    queues: HashMap<u64, VecDeque<Roll>>,
    next_index: u32,
}

/// Sends a system message to a member.
fn notice(player: &Player, name: &str, params: &[(&str, &str)]) -> io::Result<()> {
    for frame in system_message(name, params)? {
        send(player, frame);
    }
    Ok(())
}

impl Directory {
    /// Starts a dice roll for `drop` when `looter`'s party rolls for it: the looting rule is
    /// dice, the item is rare enough (`grade`, or `gear` with `rareEquipment`) and another
    /// member is in the space. Gives the drop back when no roll starts.
    pub fn start_roll(
        &mut self,
        online: &Online,
        looter: i32,
        drop: LootDrop,
        (grade, gear): (u8, bool),
    ) -> io::Result<Option<LootDrop>> {
        let Some(group) = self.group(looter) else {
            return Ok(Some(drop));
        };
        let rare = self.looting.get(&group).is_some_and(|(settings, _)| {
            settings.MethodRare == DICE
                && ((grade > 0 && i32::from(grade) >= settings.RareGrade)
                    || (settings.RareEquipment && gear))
        });
        let Some(picker) = online.players.get(&looter) else {
            return Ok(Some(drop));
        };
        let members: Vec<(i32, Answer)> = self.groups[&group]
            .iter()
            .filter_map(|member| online.players.get(&member.id))
            .filter(|member| online.same_space(picker, member))
            .map(|member| (member.id, Answer::Waiting))
            .collect();
        if drop.rolled || !rare || members.len() < 2 {
            return Ok(Some(drop));
        }
        self.rolls.next_index = self.rolls.next_index.wrapping_add(1).max(1);
        let roll = Roll {
            index: self.rolls.next_index,
            drop,
            members,
            deadline: None,
        };
        let queue = self.rolls.queues.entry(group).or_default();
        queue.push_back(roll);
        if queue.len() == 1 {
            self.show_roll(online, group)?;
        }
        Ok(None)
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
        roll.deadline = Some(Instant::now() + roll_time() + ROLL_GRACE);
        let frame = S_ASK_BIDDING_RARE_ITEM {
            Options: Vec::new(),
            Index: roll.index as i32,
            Method: DICE,
            Item: roll.drop.item_id,
            Amount: roll.drop.amount,
            Duration: roll_time().as_secs() as i32,
            CanBid: 1,
            Remaining: remaining,
            ..Default::default()
        }
        .encode()?;
        for (member, _) in &roll.members {
            if let Some(player) = online.players.get(member) {
                send(player, frame.clone());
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
            let value = loop {
                let value = (getrandom::u32().unwrap_or(0) % 100) as i32 + 1;
                if !roll
                    .members
                    .iter()
                    .any(|&(_, answer)| answer == Answer::Rolled(value))
                {
                    break value;
                }
            };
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
        if roll
            .members
            .iter()
            .any(|&(_, answer)| answer == Answer::Waiting)
        {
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
    /// session; then the next queued roll shows. Returns the drop when nobody won it.
    fn finish_roll(&mut self, online: &Online, group: u64) -> io::Result<Option<LootDrop>> {
        let Some(queue) = self.rolls.queues.get_mut(&group) else {
            return Ok(None);
        };
        let Some(mut roll) = queue.pop_front() else {
            return Ok(None);
        };
        if queue.is_empty() {
            self.rolls.queues.remove(&group);
        } else {
            self.show_roll(online, group)?;
        }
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
        roll.drop.rolled = true;
        if let Some(winner) = winner {
            roll.drop.owners = vec![winner];
            if let Some(player) = online.players.get(&winner) {
                match player
                    .work_mailbox
                    .try_send(WorkEvent::RollWon(Box::new(roll.drop)))
                {
                    Ok(()) => return Ok(None),
                    Err(error) => {
                        let WorkEvent::RollWon(drop) = error.into_inner() else {
                            return Ok(None);
                        };
                        return Ok(Some(*drop));
                    }
                }
            }
        } else {
            roll.drop.owners = roll.members.iter().map(|&(member, _)| member).collect();
        }
        Ok(Some(roll.drop))
    }

    /// A member left or went offline: their open answers become passes.
    pub(super) fn leave_rolls(&mut self, player: i32) {
        for queue in self.rolls.queues.values_mut() {
            for roll in queue.iter_mut() {
                for (member, answer) in &mut roll.members {
                    if *member == player && *answer == Answer::Waiting {
                        *answer = Answer::Passed;
                    }
                }
            }
        }
    }
}
