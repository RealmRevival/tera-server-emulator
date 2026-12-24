// SPDX-License-Identifier: AGPL-3.0-only
//! Duels between two players: the request (contract 11), the five second countdown, the
//! fight and its end. A duel lives on both players in the online registry, so everything
//! that removes a player or its HP sees it.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    time::Duration,
};
use tokio::time::Instant;

use tera_protocol::{packets::*, wire::Packet};

use crate::online::{Online, Player, WorkEvent, game_id};

pub(crate) const CONTRACT: i32 = 11;
/// How far apart two players may stand when they agree to a duel.
const RANGE: f32 = 250.0;
const REQUEST_DURATION: Duration = Duration::from_secs(30);
const COUNTDOWN: Duration = Duration::from_secs(5);
/// The longest duel, countdown included.
const LIMIT: Duration = Duration::from_secs(180);
/// Time left when the client is warned (`S_DUEL_TIME`).
const ALERT: Duration = Duration::from_secs(10);
/// `S_CHANGE_RELATION` value of a duel opponent.
pub(crate) const RELATION_DUEL: i32 = 5;
pub(crate) const RELATION_NEUTRAL: i32 = 1;
pub(crate) const RELATION_PARTY: i32 = 2;

/// `S_DUEL_END` result, as the client's message for each value reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i16)]
enum End {
    Won = 0,
    Lost = 1,
    Withdrew = 2,
    TimeUp = 4,
    /// The duel fell apart before it began.
    Changed = 5,
}

/// The duel a player is in.
#[derive(Clone, Debug)]
pub struct Duel {
    opponent: i32,
    accepted: Instant,
    /// The countdown is over: the opponents can hurt each other.
    begun: bool,
    alerted: bool,
    /// How the client sees the opponent once the duel is over.
    relation_after: i32,
    /// Debuffs the opponent put on this player; they end with the duel.
    debuffs: BTreeSet<u32>,
}

#[cfg(test)]
impl Duel {
    /// A duel with player `opponent` that is under way.
    pub(crate) fn under_way(opponent: i32) -> Self {
        Self {
            opponent,
            accepted: Instant::now(),
            begun: true,
            alerted: false,
            relation_after: 0,
            debuffs: BTreeSet::new(),
        }
    }
}

/// Open duel requests by contract ID.
#[derive(Default)]
pub struct Requests {
    next_id: i32,
    open: BTreeMap<i32, Request>,
}

struct Request {
    sender: i32,
    recipient: i32,
    expires: Instant,
}

/// Why two players cannot duel, as the client's system message.
pub(crate) type Refusal = &'static str;

impl Online {
    /// Whether `sender` may duel `recipient` now.
    fn duel_refusal(&self, sender: i32, recipient: i32) -> Option<Refusal> {
        let Some(own) = self.players.get(&sender) else {
            return Some("SMT_DUEL_ME_BUSY");
        };
        let Some(other) = self
            .players
            .get(&recipient)
            .filter(|other| self.same_space(own, other))
        else {
            return Some("SMT_DUEL_NO_TARGET");
        };
        let elsewhere = |one: &Player| one.side.is_some() || self.in_group_duel(one.id);
        if own.duel.is_some() || own.hp <= 0 || elsewhere(own) {
            return Some("SMT_DUEL_ME_BUSY");
        }
        if other.duel.is_some() || other.hp <= 0 || elsewhere(other) {
            return Some("SMT_DUEL_TARGET_BUSY");
        }
        let distance = (own.x - other.x)
            .hypot(own.y - other.y)
            .hypot(own.z - other.z);
        (distance > RANGE).then_some("SMT_DUEL_TOO_FAR")
    }

    /// Opens a duel request and shows it to both players.
    pub(crate) fn request_duel(
        &mut self,
        sender: i32,
        recipient: i32,
        now: Instant,
    ) -> io::Result<Option<Refusal>> {
        if sender == recipient {
            return Ok(None);
        }
        if let Some(refusal) = self.duel_refusal(sender, recipient) {
            return Ok(Some(refusal));
        }
        self.expire_duel_requests(now)?;
        let busy = |id: i32| self.has_duel_request(id) || self.is_trading(id);
        if busy(sender) || busy(recipient) {
            return Ok(Some("SMT_CANNOT_CONTINUE_CONTRACT"));
        }
        self.duels.next_id += 1;
        let id = self.duels.next_id;
        let frame = S_REQUEST_CONTRACT {
            SenderName: self.players[&sender].name.clone(),
            RecipientName: self.players[&recipient].name.clone(),
            SenderId: game_id(sender),
            RecipientId: game_id(recipient),
            Type: CONTRACT,
            Id: id,
            ServerId: 2800,
            Time: REQUEST_DURATION.as_millis() as i32,
            ..Default::default()
        }
        .encode()?;
        self.duels.open.insert(
            id,
            Request {
                sender,
                recipient,
                expires: now + REQUEST_DURATION,
            },
        );
        self.tell(sender, &frame);
        self.tell(recipient, &frame);
        Ok(None)
    }

    /// The recipient's answer. An accepted duel counts down when both can still fight.
    pub(crate) fn answer_duel(
        &mut self,
        player: i32,
        id: i32,
        accept: bool,
        relation_after: i32,
        now: Instant,
    ) -> io::Result<()> {
        if self
            .duels
            .open
            .get(&id)
            .is_none_or(|request| request.recipient != player || request.expires <= now)
        {
            return Ok(());
        }
        let Some(request) = self.duels.open.remove(&id) else {
            return Ok(());
        };
        let (sender, recipient) = (request.sender, request.recipient);
        let (sender_id, recipient_id) = (game_id(sender), game_id(recipient));
        let frame = if accept {
            S_ACCEPT_CONTRACT {
                SenderId: sender_id,
                RecipientId: recipient_id,
                Type: CONTRACT,
                Id: id,
            }
            .encode()?
        } else {
            S_REJECT_CONTRACT {
                SenderId: sender_id,
                RecipientId: recipient_id,
                Type: CONTRACT,
                Id: id,
            }
            .encode()?
        };
        self.tell(sender, &frame);
        self.tell(recipient, &frame);
        if !accept {
            return Ok(());
        }
        if let Some(refusal) = self.duel_refusal(sender, recipient) {
            for frame in crate::social::system_message(refusal, &[])? {
                self.tell(sender, &frame);
            }
            return Ok(());
        }
        let start = S_DUEL_START {
            Countdown: COUNTDOWN.as_millis() as i16,
        }
        .encode()?;
        let relation_after = self.relation_at_rest(sender, recipient, relation_after);
        for (own, opponent) in [(sender, recipient), (recipient, sender)] {
            if let Some(player) = self.players.get_mut(&own) {
                player.duel = Some(Duel {
                    opponent,
                    accepted: now,
                    begun: false,
                    alerted: false,
                    relation_after,
                    debuffs: BTreeSet::new(),
                });
            }
            self.tell(own, &start);
        }
        Ok(())
    }

    /// The sender takes the request back.
    pub(crate) fn cancel_duel_request(&mut self, player: i32, id: i32) -> io::Result<()> {
        if self
            .duels
            .open
            .get(&id)
            .is_some_and(|request| request.sender == player || request.recipient == player)
        {
            self.close_duel_request(id)?;
        }
        Ok(())
    }

    fn close_duel_request(&mut self, id: i32) -> io::Result<()> {
        let Some(request) = self.duels.open.remove(&id) else {
            return Ok(());
        };
        let frame = S_CANCEL_CONTRACT {
            SenderId: game_id(request.sender),
            RecipientId: game_id(request.recipient),
            Type: CONTRACT,
            Id: id,
        }
        .encode()?;
        self.tell(request.sender, &frame);
        self.tell(request.recipient, &frame);
        Ok(())
    }

    fn expire_duel_requests(&mut self, now: Instant) -> io::Result<()> {
        let expired: Vec<_> = self
            .duels
            .open
            .iter()
            .filter(|(_, request)| request.expires <= now)
            .map(|(&id, _)| id)
            .collect();
        for id in expired {
            self.close_duel_request(id)?;
        }
        Ok(())
    }

    /// Ends countdowns, warns of the time limit and ends duels that ran out or whose player
    /// died to something else.
    pub(crate) fn tick_duels(&mut self, now: Instant) -> io::Result<()> {
        self.expire_duel_requests(now)?;
        let duelists: Vec<_> = self
            .players
            .values()
            .filter(|player| player.duel.is_some())
            .map(|player| player.id)
            .collect();
        for id in duelists {
            // An earlier player of this pass may have ended the duel.
            let Some(player) = self.players.get_mut(&id) else {
                continue;
            };
            let dead = player.hp <= 0;
            let Some(duel) = player.duel.as_mut() else {
                continue;
            };
            let age = now.saturating_duration_since(duel.accepted);
            if dead {
                if duel.begun {
                    self.lose_duel(id)?;
                } else {
                    self.end_duel(id, End::Changed, End::Changed)?;
                }
            } else if age >= LIMIT {
                self.end_duel(id, End::TimeUp, End::TimeUp)?;
            } else if !duel.begun && age >= COUNTDOWN {
                self.begin_duel(id)?;
            } else if duel.begun && !duel.alerted && age >= LIMIT - ALERT {
                duel.alerted = true;
                let frame = S_DUEL_TIME {
                    Seconds: ALERT.as_secs() as i16,
                }
                .encode()?;
                self.tell(id, &frame);
            }
        }
        Ok(())
    }

    /// The countdown is over: both sides turn hostile and see each other's HP.
    fn begin_duel(&mut self, id: i32) -> io::Result<()> {
        let Some(opponent) = self.opponent(id) else {
            return Ok(());
        };
        for (own, other) in [(id, opponent), (opponent, id)] {
            let Some(target) = self.players.get(&other) else {
                continue;
            };
            let frames = [
                S_CHANGE_RELATION {
                    Target: game_id(other),
                    Relation: RELATION_DUEL,
                }
                .encode()?,
                S_SHOW_HP {
                    GameId: game_id(other),
                    CurHp: target.hp,
                    MaxHp: target.max_hp,
                    Enemy: true,
                    ..Default::default()
                }
                .encode()?,
            ];
            for frame in &frames {
                self.tell(own, frame);
            }
            if let Some(duel) = self.players.get_mut(&own).and_then(|own| own.duel.as_mut()) {
                duel.begun = true;
            }
        }
        Ok(())
    }

    /// The number of a new contract about a duel.
    pub(crate) fn next_contract(&mut self) -> i32 {
        self.duels.next_id += 1;
        self.duels.next_id
    }

    /// Whether `id` has asked for a duel or been asked for one.
    pub(crate) fn has_duel_request(&self, id: i32) -> bool {
        self.duels
            .open
            .values()
            .any(|request| request.sender == id || request.recipient == id)
    }

    /// Who asked for the duel of an open request.
    pub(crate) fn duel_sender(&self, id: i32) -> Option<i32> {
        Some(self.duels.open.get(&id)?.sender)
    }

    /// The other one in the duel of `id`, also before it has begun.
    pub(crate) fn opponent(&self, id: i32) -> Option<i32> {
        Some(self.players.get(&id)?.duel.as_ref()?.opponent)
    }

    /// The opponent `id` may hurt: the one of its running duel.
    pub(crate) fn duel_opponent(&self, id: i32) -> Option<&Player> {
        let duel = self.players.get(&id)?.duel.as_ref()?;
        duel.begun.then(|| self.players.get(&duel.opponent))?
    }

    /// Remembers a debuff the opponent put on `id`.
    pub(crate) fn note_duel_debuff(&mut self, id: i32, abnormality: u32) {
        if let Some(duel) = self.players.get_mut(&id).and_then(|own| own.duel.as_mut()) {
            duel.debuffs.insert(abnormality);
        }
    }

    /// `id` was beaten: everyone who sees it learns who won.
    pub(crate) fn lose_duel(&mut self, id: i32) -> io::Result<()> {
        let Some(opponent) = self.opponent(id) else {
            return Ok(());
        };
        let frame = S_DUEL_TAG {
            Winner: game_id(opponent),
            Loser: game_id(id),
        }
        .encode()?;
        for viewer in self
            .players
            .values()
            .filter(|viewer| viewer.displayed.contains(&id))
        {
            let _ = viewer.mailbox.try_send(frame.clone());
        }
        self.end_duel(id, End::Lost, End::Won)
    }

    /// `id` gives up its running duel (`C_DUEL_CANCEL`).
    pub(crate) fn withdraw_duel(&mut self, id: i32) -> io::Result<()> {
        if self.duel_opponent(id).is_some() {
            self.end_duel(id, End::Withdrew, End::Won)?;
        }
        Ok(())
    }

    /// `id` leaves the world or this place: its request closes and its duel ends.
    pub(crate) fn leave_duel(&mut self, id: i32) -> io::Result<()> {
        let requests: Vec<_> = self
            .duels
            .open
            .iter()
            .filter(|(_, request)| request.sender == id || request.recipient == id)
            .map(|(&id, _)| id)
            .collect();
        for request in requests {
            self.close_duel_request(request)?;
        }
        if self.duel_opponent(id).is_some() {
            self.end_duel(id, End::Withdrew, End::Won)
        } else {
            self.end_duel(id, End::Changed, End::Changed)
        }
    }

    fn end_duel(&mut self, id: i32, result: End, opponent_result: End) -> io::Result<()> {
        let Some(opponent) = self.opponent(id) else {
            return Ok(());
        };
        for (own, other, result) in [(id, opponent, result), (opponent, id, opponent_result)] {
            let Some(player) = self.players.get_mut(&own) else {
                continue;
            };
            let Some(duel) = player.duel.take() else {
                continue;
            };
            let _ = player.work_mailbox.try_send(WorkEvent::DuelEnded);
            for debuff in duel.debuffs {
                let _ = player
                    .work_mailbox
                    .try_send(WorkEvent::EndAbnormality(debuff));
            }
            let mut frames = Vec::with_capacity(3);
            if duel.begun {
                frames.push(
                    S_HIDE_HP {
                        GameId: game_id(other),
                    }
                    .encode()?,
                );
                frames.push(
                    S_CHANGE_RELATION {
                        Target: game_id(other),
                        Relation: duel.relation_after,
                    }
                    .encode()?,
                );
            }
            frames.push(
                S_DUEL_END {
                    Result: result as i16,
                }
                .encode()?,
            );
            for frame in frames {
                let _ = player.mailbox.try_send(frame);
            }
        }
        Ok(())
    }

    pub(crate) fn tell(&self, id: i32, frame: &[u8]) {
        if let Some(player) = self.players.get(&id) {
            let _ = player.mailbox.try_send(frame.to_vec());
        }
    }
}
