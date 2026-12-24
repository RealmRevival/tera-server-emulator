// SPDX-License-Identifier: AGPL-3.0-only
//! Trades between two players (contract 3): the invitation, both offers, the confirmations
//! and the end. A trade lives in the online registry, so everything that removes a player
//! sees it. Items and money stay with their owners until `Store::settle_trade` swaps them.
//!
//! An offer whose box was dropped must not be confirmed: when a player's mailbox has no room
//! for a box, the trade ends. The frames that end a trade wait for room instead.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    time::Duration,
};
use tokio::time::Instant;

use tera_database::{TradeItem, TradeOffer, TradeOutcome};
use tera_protocol::{
    packets::*,
    sysmsg,
    wire::{Packet, Record},
};

use tokio::sync::mpsc::{Sender, error::TrySendError};

use crate::{
    online::{Online, WorkEvent, game_id},
    world::StackRef,
};

pub(crate) const CONTRACT: i32 = 3;
/// How far apart two players may stand when one invites the other.
const RANGE: f32 = 200.0;
const INVITATION: Duration = Duration::from_secs(30);
/// Entries one side can offer.
const MAX_ITEMS: usize = 18;
/// The most money one side can offer.
const MAX_MONEY: i64 = 99_900_000_000;

/// Invitations and trades by contract ID.
#[derive(Default)]
pub struct Trades {
    next_id: i32,
    open: BTreeMap<i32, Trade>,
    /// Players with a contract open at an NPC or another service.
    engaged: BTreeSet<i32>,
    /// What still has to reach a player whose mailbox was full, oldest first.
    unsent: Vec<(i32, Unsent)>,
}

/// A send to retry. It keeps the mailbox itself, which outlives a map load and closes when the
/// player leaves.
enum Unsent {
    Frame(Sender<Vec<u8>>, Vec<u8>),
    Event(Sender<WorkEvent>, WorkEvent),
}

impl Unsent {
    /// What is left to send: nothing once it is queued or its receiver is gone.
    fn send(self) -> Option<Self> {
        match self {
            Self::Frame(mailbox, frame) => match mailbox.try_send(frame) {
                Err(TrySendError::Full(frame)) => Some(Self::Frame(mailbox, frame)),
                _ => None,
            },
            Self::Event(mailbox, event) => match mailbox.try_send(event) {
                Err(TrySendError::Full(event)) => Some(Self::Event(mailbox, event)),
                _ => None,
            },
        }
    }
}

struct Trade {
    /// The requester and the target.
    sides: [Side; 2],
    phase: Phase,
}

struct Side {
    player: i32,
    name: String,
    money: i64,
    items: Vec<TradeItem>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Invited {
        expires: Instant,
    },
    /// Both can change their offers until the side in `ready` has confirmed.
    Open {
        ready: Option<usize>,
    },
    /// Both confirmed and the database swaps the offers. A player who left in the meantime
    /// has `interrupted` the trade: it cannot open again.
    Settling {
        interrupted: bool,
    },
}

/// Why a player cannot be invited, as the client's system message.
type Refusal = &'static str;

impl Trade {
    fn side(&self, player: i32) -> Option<usize> {
        self.sides.iter().position(|side| side.player == player)
    }

    /// The box both windows draw.
    fn view(&self, id: i32) -> io::Result<Vec<u8>> {
        let ready = |side| i32::from(self.phase == Phase::Open { ready: Some(side) });
        let [requester, target] = &self.sides;
        S_TRADE_BOX {
            RequesterItems: records(&requester.items)?,
            TargetItems: records(&target.items)?,
            Requester: game_id(requester.player),
            Target: game_id(target.player),
            Contract: id,
            RequesterReady: ready(0),
            RequesterMoney: requester.money,
            TargetReady: ready(1),
            TargetMoney: target.money,
        }
        .encode()
    }
}

fn records(items: &[TradeItem]) -> io::Result<Vec<u8>> {
    let mut block = Vec::with_capacity(items.len() * 30);
    for (index, item) in items.iter().enumerate() {
        TradeBoxItem {
            Index: index as i32,
            Item: item.template,
            Amount: item.amount,
            DbId: item.db_id as u64,
            Enchant: item.condition.enchant,
            Unidentified: item.state.traits.unidentified as i32,
            ..Default::default()
        }
        .write(&mut block)?;
    }
    Ok(block)
}

fn line(name: &str, params: &[(&str, &str)]) -> io::Result<Vec<u8>> {
    S_TRADE_MESSAGE {
        Message: sysmsg::format(name, params),
    }
    .encode()
}

impl Online {
    /// Records whether `player` has a contract open with an NPC or another service.
    pub(crate) fn set_engaged(&mut self, player: i32, engaged: bool) {
        if engaged {
            self.trades.engaged.insert(player);
        } else {
            self.trades.engaged.remove(&player);
        }
    }

    /// Whether `player` is in a trade or an invitation to one.
    pub(crate) fn is_trading(&self, player: i32) -> bool {
        self.trades
            .open
            .values()
            .any(|trade| trade.side(player).is_some())
    }

    /// Whether `player` offers this stack in a trade.
    pub(crate) fn offers(&self, player: i32, stack: StackRef) -> bool {
        let sides = self.trades.open.values().flat_map(|trade| &trade.sides);
        sides
            .filter(|side| side.player == player)
            .flat_map(|side| &side.items)
            .any(|item| stack.overlaps(StackRef::new(item.db_id, item.template)))
    }

    /// The owner of item `db_id` and the offered amount, when the other side of the trade
    /// `player` has open offers it.
    pub(crate) fn offered_to(&self, player: i32, db_id: i64) -> Option<(i32, u32)> {
        let (trade, own) = self
            .trades
            .open
            .values()
            .find_map(|trade| Some((trade, trade.side(player)?)))?;
        let other = &trade.sides[1 - own];
        let item = other.items.iter().find(|item| item.db_id == db_id)?;
        Some((other.player, item.amount))
    }

    /// Whether `requester` may invite `target` now.
    pub(crate) fn trade_refusal(&self, requester: i32, target: i32) -> Option<Refusal> {
        if requester == target {
            return Some("SMT_CHOOSE_DIF_CHAR");
        }
        let (Some(own), Some(other)) = (self.players.get(&requester), self.players.get(&target))
        else {
            return Some("SMT_OPPONENT_NO_EXIST");
        };
        if !self.same_space(own, other) {
            return Some("SMT_GENERAL_INVALID_TARGET");
        }
        let busy = |id: i32| {
            self.is_trading(id)
                || self.has_duel_request(id)
                || self.trades.engaged.contains(&id)
                // The end of the last trade would close the window of a new one.
                || self.trades.unsent.iter().any(|&(player, _)| player == id)
        };
        if busy(requester) {
            return Some("SMT_YOU_ARE_BUSY");
        }
        if busy(target) {
            return Some("SMT_OPPONENT_IS_BUSY");
        }
        let distance = (own.x - other.x)
            .hypot(own.y - other.y)
            .hypot(own.z - other.z);
        if distance > RANGE {
            return Some("SMT_OPPONENT_TOO_FAR");
        }
        let duels = |id| self.bound_by_group_duel(id);
        if own.duel.is_some() || other.duel.is_some() || duels(requester) || duels(other.id) {
            return Some("SMT_TRADE_CANT_TRADE_PK_OR_DUEL");
        }
        (own.hp <= 0 || other.hp <= 0 || own.off_ground() || other.off_ground())
            .then_some("SMT_CANNOT_CONTINUE_CONTRACT")
    }

    /// Invites `target` and shows the invitation to both players.
    pub(crate) fn request_trade(
        &mut self,
        requester: i32,
        target: i32,
        now: Instant,
    ) -> io::Result<Option<Refusal>> {
        if let Some(refusal) = self.trade_refusal(requester, target) {
            return Ok(Some(refusal));
        }
        let side = |player: i32| Side {
            player,
            name: self.players[&player].name.clone(),
            money: 0,
            items: Vec::new(),
        };
        let sides = [side(requester), side(target)];
        let frame = S_REQUEST_CONTRACT {
            SenderName: sides[0].name.clone(),
            RecipientName: sides[1].name.clone(),
            SenderId: game_id(requester),
            RecipientId: game_id(target),
            Type: CONTRACT,
            Id: self.trades.next_id + 1,
            ServerId: 2800,
            Time: INVITATION.as_millis() as i32,
            ..Default::default()
        }
        .encode()?;
        let notice = line("SMT_REQUEST_TRADE", &[("UserName", &sides[0].name)])?;
        self.trades.next_id += 1;
        self.trades.open.insert(
            self.trades.next_id,
            Trade {
                sides,
                phase: Phase::Invited {
                    expires: now + INVITATION,
                },
            },
        );
        if !self.show_both(self.trades.next_id, &frame) {
            self.end_trade(self.trades.next_id)?;
            return Ok(None);
        }
        self.tell(target, &notice);
        Ok(None)
    }

    /// The target accepts: both windows open.
    pub(crate) fn accept_trade(&mut self, player: i32, id: i32, now: Instant) -> io::Result<()> {
        let Some(trade) = self.trades.open.get_mut(&id) else {
            return Ok(());
        };
        if trade.side(player) != Some(1)
            || !matches!(trade.phase, Phase::Invited { expires } if expires > now)
        {
            return Ok(());
        }
        trade.phase = Phase::Open { ready: None };
        let [requester, target] = &trade.sides;
        let accepted = S_ACCEPT_CONTRACT {
            SenderId: game_id(requester.player),
            RecipientId: game_id(target.player),
            Type: CONTRACT,
            Id: id,
        }
        .encode()?;
        if !self.show_both(id, &accepted) {
            return self.end_trade(id);
        }
        self.show_trade(id)?;
        self.tell_both(id, &line("SMT_BEGINNING_TRADE", &[])?);
        Ok(())
    }

    /// Either player turns the invitation down.
    pub(crate) fn reject_trade(&mut self, player: i32, id: i32) -> io::Result<()> {
        let Some((trade, own)) = self.trade_of(player, id) else {
            return Ok(());
        };
        if !matches!(trade.phase, Phase::Invited { .. }) {
            return Ok(());
        }
        let [requester, target] = &trade.sides;
        let rejected = S_REJECT_CONTRACT {
            SenderId: game_id(requester.player),
            RecipientId: game_id(target.player),
            Type: CONTRACT,
            Id: id,
        }
        .encode()?;
        let opponent = trade.sides[1 - own].player;
        let told = line(
            "SMT_REJECT_TRADE_OPPONENT",
            &[("Opponent", &trade.sides[own].name)],
        )?;
        self.tell(player, &line("SMT_TRADE_CANCEL", &[])?);
        self.tell(opponent, &told);
        self.finish_with(id, &rejected);
        Ok(())
    }

    /// `player` wants to change its offer. `false` when it cannot: the trade is not open or
    /// the player has confirmed. The other side's confirmation is void from here on; the trade
    /// ends when a player cannot be shown that.
    pub(crate) fn change_trade(&mut self, player: i32, id: i32) -> io::Result<bool> {
        let Some((trade, own)) = self.trade_of(player, id) else {
            return Ok(false);
        };
        let Phase::Open { ready } = trade.phase else {
            return Ok(false);
        };
        if ready == Some(own) {
            return Ok(false);
        }
        if ready.is_some() {
            if let Some(trade) = self.trades.open.get_mut(&id) {
                trade.phase = Phase::Open { ready: None };
            }
            self.tell_both(id, &line("SMT_TRADE_CONFIRM_CANCEL", &[])?);
            self.show_trade(id)?;
        }
        Ok(self.trades.open.contains_key(&id))
    }

    /// Adds `item` out of a stack of `held` to the offer. More than the stack holds and more
    /// than 18 entries are ignored.
    pub(crate) fn offer_item(
        &mut self,
        player: i32,
        id: i32,
        item: TradeItem,
        held: u32,
    ) -> io::Result<()> {
        if !self.change_trade(player, id)? {
            return Ok(());
        }
        let Some((trade, own)) = self.trade_of_mut(player, id) else {
            return Ok(());
        };
        let items = &mut trade.sides[own].items;
        let (template, amount) = (item.template, item.amount);
        let known = items.iter().position(|known| known.db_id == item.db_id);
        let offered = known.map_or(0, |index| items[index].amount);
        let fits = amount > 0
            && (known.is_some() || items.len() < MAX_ITEMS)
            && offered
                .checked_add(amount)
                .is_some_and(|total| total <= held);
        if fits {
            match known {
                Some(index) => items[index].amount += amount,
                None => items.push(item),
            }
            let opponent = trade.sides[1 - own].player;
            let (amount, link) = (amount.to_string(), format!("@item:{template}"));
            let own_line = line(
                "SMT_TRADE_ADD_ITEM",
                &[("ItemAmount", &amount), ("ItemName", &link)],
            )?;
            let opponent_line = line(
                "SMT_TRADE_ADD_ITEM_OPPONENT",
                &[
                    ("Opponent", &trade.sides[own].name),
                    ("ItemAmount", &amount),
                    ("ItemName", &link),
                ],
            )?;
            self.tell(player, &own_line);
            self.tell(opponent, &opponent_line);
        }
        self.show_trade(id)
    }

    /// Replaces the money `player` offers; it holds `purse`.
    pub(crate) fn offer_money(
        &mut self,
        player: i32,
        id: i32,
        money: i64,
        purse: i64,
    ) -> io::Result<()> {
        if !self.change_trade(player, id)? {
            return Ok(());
        }
        if !(0..=MAX_MONEY.min(purse)).contains(&money) {
            self.tell_both(id, &line("SMT_INVALID_MONEY", &[])?);
            return Ok(());
        }
        let Some((trade, own)) = self.trade_of_mut(player, id) else {
            return Ok(());
        };
        trade.sides[own].money = money;
        let opponent = trade.sides[1 - own].player;
        let (name, money) = (&trade.sides[own].name, money.to_string());
        let own_line = line(
            "SMT_TRADE_SET_MONEY",
            &[("UserName", name), ("Money", &money)],
        )?;
        let opponent_line = line(
            "SMT_TRADE_SET_MONEY_OPPONENT",
            &[("Opponent", name), ("Money", &money)],
        )?;
        self.tell(player, &own_line);
        self.tell(opponent, &opponent_line);
        self.show_trade(id)
    }

    /// `player` confirms. The second confirmation returns both offers for the exchange, whose
    /// result must come back through [`Online::finish_trade`].
    pub(crate) fn confirm_trade(
        &mut self,
        player: i32,
        id: i32,
    ) -> io::Result<Option<[TradeOffer; 2]>> {
        let Some((trade, own)) = self.trade_of_mut(player, id) else {
            return Ok(None);
        };
        let Phase::Open { ready } = trade.phase else {
            return Ok(None);
        };
        if ready == Some(own) {
            return Ok(None);
        }
        if ready.is_some() {
            trade.phase = Phase::Settling { interrupted: false };
            let offer = |side: &Side| TradeOffer {
                owner: side.player,
                money: side.money,
                items: side.items.clone(),
            };
            let [requester, target] = &trade.sides;
            return Ok(Some([offer(requester), offer(target)]));
        }
        trade.phase = Phase::Open { ready: Some(own) };
        let opponent = trade.sides[1 - own].player;
        let opponent_line = line(
            "SMT_TRADE_CONFIRM_OPPONENT",
            &[("Opponent", &trade.sides[own].name)],
        )?;
        self.tell(player, &line("SMT_TRADE_CONFIRM", &[])?);
        self.tell(opponent, &opponent_line);
        self.show_trade(id)?;
        Ok(None)
    }

    /// The items `player` offers in the trade `id`.
    pub(crate) fn offered_items(&self, player: i32, id: i32) -> Vec<i64> {
        self.trade_of(player, id)
            .map(|(trade, own)| trade.sides[own].items.iter().map(|it| it.db_id).collect())
            .unwrap_or_default()
    }

    /// The exchange is over. A failed one opens the trade again, without confirmations, unless
    /// a player has left. `None` when the database gave no answer.
    pub(crate) fn finish_trade(
        &mut self,
        id: i32,
        outcome: Option<TradeOutcome>,
    ) -> io::Result<()> {
        let Some(trade) = self.trades.open.get_mut(&id) else {
            return Ok(());
        };
        let Phase::Settling { interrupted } = trade.phase else {
            return Ok(());
        };
        trade.phase = Phase::Open { ready: None };
        let result = |result: i32| {
            S_TRADE_ACCEPT {
                Requester: game_id(trade.sides[0].player),
                Target: game_id(trade.sides[1].player),
                Contract: id,
                Result: result,
            }
            .encode()
        };
        let (done, failed) = (result(1)?, result(0)?);
        match outcome {
            Some(TradeOutcome::Done) => {
                self.tell_both(id, &line("SMT_TRADE_DONE", &[])?);
                for player in self.finish_with(id, &done) {
                    if let Some(online) = self.players.get(&player) {
                        let mailbox = online.work_mailbox.clone();
                        self.deliver(player, Unsent::Event(mailbox, WorkEvent::InventoryChanged));
                    }
                }
                return Ok(());
            }
            Some(TradeOutcome::BagFull(full)) => {
                if let Some(own) = trade.side(full) {
                    let opponent = trade.sides[1 - own].player;
                    let opponent_line = line(
                        "SMT_TRADE_CANNOT_FULL_OPPONENT_INVEN",
                        &[("UserName", &trade.sides[own].name)],
                    )?;
                    self.tell(full, &line("SMT_TRADE_CANNOT_FULL_MY_INVEN", &[])?);
                    self.tell(opponent, &opponent_line);
                }
            }
            Some(TradeOutcome::ItemChanged) => self.tell_both(id, &line("SMT_NO_ITEM", &[])?),
            Some(TradeOutcome::MoneyChanged) => {
                self.tell_both(id, &line("SMT_INVALID_MONEY", &[])?);
            }
            None => {}
        }
        if !self.show_both(id, &failed) || interrupted {
            self.end_trade(id)
        } else {
            self.show_trade(id)
        }
    }

    /// `player` closes the trade window.
    pub(crate) fn close_trade(&mut self, player: i32, id: i32) -> io::Result<()> {
        let Some((trade, own)) = self.trade_of(player, id) else {
            return Ok(());
        };
        if !matches!(trade.phase, Phase::Open { .. }) {
            return Ok(());
        }
        let opponent = trade.sides[1 - own].player;
        let params = [("Opponent", trade.sides[own].name.as_str())];
        for (to, name, params) in [
            (player, "SMT_TRADE_CANCEL", &[][..]),
            (opponent, "SMT_TRADE_CANCEL_OPPONENT", &params[..]),
        ] {
            for frame in crate::social::system_message(name, params)? {
                self.tell(to, &frame);
            }
        }
        self.end_trade(id)
    }

    /// `player` cancels the contract itself, as when it takes the invitation back.
    pub(crate) fn cancel_trade(&mut self, player: i32, id: i32) -> io::Result<()> {
        match self.trade_of(player, id) {
            Some((trade, _)) if !matches!(trade.phase, Phase::Settling { .. }) => {
                self.end_trade(id)
            }
            _ => Ok(()),
        }
    }

    /// `player` died or leaves the world or this place: its trade ends.
    pub(crate) fn leave_trade(&mut self, player: i32) -> io::Result<()> {
        let Some((&id, trade)) = self
            .trades
            .open
            .iter_mut()
            .find(|(_, trade)| trade.side(player).is_some())
        else {
            return Ok(());
        };
        if let Phase::Settling { interrupted } = &mut trade.phase {
            // The exchange is under way and both offers move or neither does.
            *interrupted = true;
            return Ok(());
        }
        self.end_trade(id)
    }

    /// Retries what did not fit into a mailbox, then ends invitations nobody answered and
    /// trades with a dead player.
    pub(crate) fn tick_trades(&mut self, now: Instant) -> io::Result<()> {
        for (player, unsent) in std::mem::take(&mut self.trades.unsent) {
            self.deliver(player, unsent);
        }
        let dead: Vec<_> = self
            .trades
            .open
            .values()
            .flat_map(|trade| &trade.sides)
            .map(|side| side.player)
            .filter(|id| self.players.get(id).is_none_or(|player| player.hp <= 0))
            .collect();
        for player in dead {
            self.leave_trade(player)?;
        }
        let expired: Vec<_> = self
            .trades
            .open
            .iter()
            .filter(
                |(_, trade)| matches!(trade.phase, Phase::Invited { expires } if expires <= now),
            )
            .map(|(&id, _)| id)
            .collect();
        for id in expired {
            let [requester, target] = &self.trades.open[&id].sides;
            let frame = S_TIMEOVER_CONTRACT {
                SenderId: game_id(requester.player),
                RecipientId: game_id(target.player),
                Type: CONTRACT,
                Id: id,
            }
            .encode()?;
            self.finish_with(id, &frame);
        }
        Ok(())
    }

    fn end_trade(&mut self, id: i32) -> io::Result<()> {
        let Some(trade) = self.trades.open.get(&id) else {
            return Ok(());
        };
        let [requester, target] = &trade.sides;
        let frame = S_CANCEL_CONTRACT {
            SenderId: game_id(requester.player),
            RecipientId: game_id(target.player),
            Type: CONTRACT,
            Id: id,
        }
        .encode()?;
        self.finish_with(id, &frame);
        Ok(())
    }

    /// The trade `id` and the side of `player` in it.
    fn trade_of(&self, player: i32, id: i32) -> Option<(&Trade, usize)> {
        let trade = self.trades.open.get(&id)?;
        Some((trade, trade.side(player)?))
    }

    fn trade_of_mut(&mut self, player: i32, id: i32) -> Option<(&mut Trade, usize)> {
        let trade = self.trades.open.get_mut(&id)?;
        let own = trade.side(player)?;
        Some((trade, own))
    }

    /// Draws the box in both windows, or ends the trade when one of them cannot get it.
    fn show_trade(&mut self, id: i32) -> io::Result<()> {
        let Some(trade) = self.trades.open.get(&id) else {
            return Ok(());
        };
        let view = trade.view(id)?;
        if self.show_both(id, &view) {
            Ok(())
        } else {
            self.end_trade(id)
        }
    }

    /// Queues a frame both players must have before the trade goes on; `false` when one of
    /// them did not get it.
    fn show_both(&self, id: i32, frame: &[u8]) -> bool {
        self.trades.open.get(&id).is_some_and(|trade| {
            trade.sides.iter().all(|side| {
                self.players
                    .get(&side.player)
                    .is_some_and(|player| player.mailbox.try_send(frame.to_vec()).is_ok())
            })
        })
    }

    /// Lines of text: the box says the same, so a full mailbox may drop them.
    fn tell_both(&self, id: i32, frame: &[u8]) {
        if let Some(trade) = self.trades.open.get(&id) {
            for side in &trade.sides {
                self.tell(side.player, frame);
            }
        }
    }

    /// Removes the trade and sends both players the frame that ends it, now or when their
    /// mailbox has room. Returns who took part.
    fn finish_with(&mut self, id: i32, frame: &[u8]) -> Vec<i32> {
        let Some(trade) = self.trades.open.remove(&id) else {
            return Vec::new();
        };
        let players = trade.sides.map(|side| side.player);
        for player in players {
            if let Some(online) = self.players.get(&player) {
                let unsent = Unsent::Frame(online.mailbox.clone(), frame.to_vec());
                self.deliver(player, unsent);
            }
        }
        players.to_vec()
    }

    /// Sends now, or keeps it for the next tick. What already waits for the player goes first.
    /// Shows `player` its bag and purse again, which something outside its session changed.
    pub(crate) fn show_bag_again(&mut self, player: i32) {
        let mailbox = self.players.get(&player);
        if let Some(mailbox) = mailbox.map(|player| player.work_mailbox.clone()) {
            self.deliver(player, Unsent::Event(mailbox, WorkEvent::InventoryChanged));
        }
    }

    fn deliver(&mut self, player: i32, unsent: Unsent) {
        let waiting = self.trades.unsent.iter().any(|&(other, _)| other == player);
        let left = if waiting { Some(unsent) } else { unsent.send() };
        if let Some(left) = left {
            self.trades.unsent.push((player, left));
        }
    }
}

#[cfg(test)]
mod tests {
    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::handlers::peers::tests::player;

    type Inbox = mpsc::Receiver<Vec<u8>>;

    /// Players 1 and 2 at the same spot.
    fn pair() -> (Online, [Inbox; 2]) {
        let mut online = Online::default();
        let inboxes = [1, 2].map(|id| {
            let (mailbox, inbox) = mpsc::channel(64);
            online.players.insert(id, player(id, mailbox));
            inbox
        });
        (online, inboxes)
    }

    fn opcodes(inbox: &mut Inbox) -> Vec<u16> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .map(|frame| field_u16(&frame, 2).unwrap())
            .collect()
    }

    /// An open trade both sides have confirmed, waiting for the database.
    fn settling(online: &mut Online) -> [TradeOffer; 2] {
        let now = Instant::now();
        assert_eq!(online.request_trade(1, 2, now).unwrap(), None);
        online.accept_trade(2, 1, now).unwrap();
        online.offer_money(1, 1, 40, 100).unwrap();
        assert!(online.confirm_trade(1, 1).unwrap().is_none());
        online.confirm_trade(2, 1).unwrap().unwrap()
    }

    #[test]
    fn an_invitation_lapses_after_thirty_seconds() {
        let (mut online, mut inboxes) = pair();
        let now = Instant::now();
        online.request_trade(1, 2, now).unwrap();
        online
            .tick_trades(now + INVITATION - Duration::from_millis(1))
            .unwrap();
        assert!(online.is_trading(2));
        online.accept_trade(2, 1, now + INVITATION).unwrap();
        online.tick_trades(now + INVITATION).unwrap();
        assert!(!online.is_trading(1) && !online.is_trading(2));
        for inbox in &mut inboxes {
            assert_eq!(opcodes(inbox).last(), Some(&S_TIMEOVER_CONTRACT::OPCODE));
        }
        // An accepted trade has no such limit.
        online.request_trade(1, 2, now).unwrap();
        online.accept_trade(2, 2, now).unwrap();
        online.tick_trades(now + INVITATION * 100).unwrap();
        assert!(online.is_trading(1));
    }

    #[test]
    fn invitations_need_two_free_players_close_together() {
        let (mut online, _inboxes) = pair();
        let own = |online: &mut Online, change: fn(&mut crate::online::Player)| {
            let unchanged = online.players[&2].clone();
            let mut other = unchanged.clone();
            change(&mut other);
            online.players.insert(2, other);
            let refusal = online.trade_refusal(1, 2);
            online.players.insert(2, unchanged);
            refusal
        };
        assert_eq!(own(&mut online, |other| other.x = 200.0), None);
        for (change, refusal) in [
            (
                (|other| other.x = 201.0) as fn(&mut crate::online::Player),
                "SMT_OPPONENT_TOO_FAR",
            ),
            (|other| other.zone = 6, "SMT_GENERAL_INVALID_TARGET"),
            (|other| other.hp = 0, "SMT_CANNOT_CONTINUE_CONTRACT"),
        ] {
            assert_eq!(own(&mut online, change), Some(refusal));
        }
        online.set_engaged(1, true);
        assert_eq!(online.trade_refusal(1, 2), Some("SMT_YOU_ARE_BUSY"));
        assert_eq!(online.trade_refusal(2, 1), Some("SMT_OPPONENT_IS_BUSY"));
        online.set_engaged(1, false);
        // A trade and a duel exclude each other.
        let now = Instant::now();
        online.request_duel(1, 2, now).unwrap();
        assert_eq!(online.trade_refusal(1, 2), Some("SMT_YOU_ARE_BUSY"));
        online.answer_duel(2, 1, true, 1, now).unwrap();
        assert_eq!(
            online.trade_refusal(1, 2),
            Some("SMT_TRADE_CANT_TRADE_PK_OR_DUEL")
        );
        online.leave_duel(1).unwrap();
        online.request_trade(1, 2, now).unwrap();
        assert_eq!(
            online.request_duel(1, 2, now).unwrap(),
            Some("SMT_CANNOT_CONTINUE_CONTRACT")
        );
    }

    /// Fills the mailbox of `id` with frames of no interest here.
    fn stall(online: &Online, id: i32) {
        while online.players[&id].mailbox.try_send(vec![0; 4]).is_ok() {}
    }

    #[test]
    fn an_offer_a_stalled_player_cannot_see_ends_the_trade() {
        // Player 2 stalls before the other side offers money, or right after confirming.
        for confirmed in [false, true] {
            let (mut online, mut inboxes) = pair();
            let now = Instant::now();
            online.request_trade(1, 2, now).unwrap();
            online.accept_trade(2, 1, now).unwrap();
            online.offer_money(2, 1, 90, 100).unwrap();
            if confirmed {
                online.confirm_trade(2, 1).unwrap();
            }
            opcodes(&mut inboxes[0]);
            stall(&online, 2);
            online.offer_money(1, 1, 40, 100).unwrap();
            assert!(!online.is_trading(1) && !online.is_trading(2));
            assert_eq!(online.confirm_trade(1, 1).unwrap(), None);
            assert_eq!(online.confirm_trade(2, 1).unwrap(), None);
            assert_eq!(
                opcodes(&mut inboxes[0]).last(),
                Some(&S_CANCEL_CONTRACT::OPCODE)
            );
            // The stalled window closes as soon as there is room, before any new trade.
            online.tick_trades(now).unwrap();
            assert_eq!(online.trade_refusal(1, 2), Some("SMT_OPPONENT_IS_BUSY"));
            opcodes(&mut inboxes[1]);
            online.tick_trades(now).unwrap();
            assert_eq!(opcodes(&mut inboxes[1]), [S_CANCEL_CONTRACT::OPCODE]);
            assert_eq!(online.trade_refusal(1, 2), None);
        }
    }

    #[test]
    fn a_failed_exchange_a_stalled_player_cannot_see_ends_the_trade() {
        let (mut online, _inboxes) = pair();
        settling(&mut online);
        stall(&online, 1);
        online
            .finish_trade(1, Some(TradeOutcome::ItemChanged))
            .unwrap();
        assert!(!online.is_trading(1) && !online.is_trading(2));
    }

    #[test]
    fn a_stalled_player_still_learns_that_the_exchange_is_done() {
        let (mut online, mut inboxes) = pair();
        let (work_mailbox, mut work) = mpsc::channel(1);
        work_mailbox.try_send(WorkEvent::RefreshNpcs).unwrap();
        online.players.get_mut(&2).unwrap().work_mailbox = work_mailbox;
        settling(&mut online);
        stall(&online, 2);
        online.finish_trade(1, Some(TradeOutcome::Done)).unwrap();
        assert!(!online.is_trading(2));
        let now = Instant::now();
        opcodes(&mut inboxes[1]);
        online.tick_trades(now).unwrap();
        assert_eq!(opcodes(&mut inboxes[1]), [S_TRADE_ACCEPT::OPCODE]);
        assert!(matches!(work.try_recv(), Ok(WorkEvent::RefreshNpcs)));
        online.tick_trades(now).unwrap();
        assert!(matches!(work.try_recv(), Ok(WorkEvent::InventoryChanged)));
        // Nothing waits for a player who left.
        stall(&online, 1);
        online.request_trade(1, 2, now).unwrap();
        assert!(!online.is_trading(1));
        assert_eq!(online.trades.unsent.len(), 1);
        drop(inboxes);
        online.tick_trades(now).unwrap();
        assert!(online.trades.unsent.is_empty());
    }

    #[test]
    fn a_death_ends_the_trade() {
        let (mut online, mut inboxes) = pair();
        let now = Instant::now();
        online.request_trade(1, 2, now).unwrap();
        online.accept_trade(2, 1, now).unwrap();
        online.players.get_mut(&1).unwrap().hp = 0;
        online.tick_trades(now).unwrap();
        assert!(!online.is_trading(2));
        for inbox in &mut inboxes {
            assert_eq!(opcodes(inbox).last(), Some(&S_CANCEL_CONTRACT::OPCODE));
        }
    }

    #[test]
    fn nothing_changes_a_trade_while_the_offers_move() {
        let (mut online, _inboxes) = pair();
        let offers = settling(&mut online);
        assert_eq!((offers[0].owner, offers[0].money), (1, 40));
        assert_eq!((offers[1].owner, offers[1].money), (2, 0));
        assert!(online.confirm_trade(1, 1).unwrap().is_none());
        assert!(online.confirm_trade(2, 1).unwrap().is_none());
        online.offer_money(1, 1, 1, 100).unwrap();
        online.close_trade(1, 1).unwrap();
        online.cancel_trade(2, 1).unwrap();
        assert!(online.is_trading(1));
        // A failure, also of the database itself, opens the trade with the same offers.
        online.finish_trade(1, None).unwrap();
        assert!(online.confirm_trade(1, 1).unwrap().is_none());
        assert_eq!(online.confirm_trade(2, 1).unwrap(), Some(offers));
        online.finish_trade(1, Some(TradeOutcome::Done)).unwrap();
        assert!(!online.is_trading(1));
    }

    #[test]
    fn a_player_who_left_during_the_exchange_does_not_return_to_it() {
        for (outcome, last) in [
            (TradeOutcome::Done, S_TRADE_ACCEPT::OPCODE),
            (TradeOutcome::BagFull(2), S_CANCEL_CONTRACT::OPCODE),
        ] {
            let (mut online, mut inboxes) = pair();
            settling(&mut online);
            online.remove(2);
            online.finish_trade(1, Some(outcome)).unwrap();
            assert!(!online.is_trading(1));
            assert_eq!(opcodes(&mut inboxes[0]).last(), Some(&last));
        }
    }

    #[test]
    fn one_side_offers_at_most_eighteen_stacks() {
        let (mut online, _inboxes) = pair();
        let now = Instant::now();
        online.request_trade(1, 2, now).unwrap();
        online.accept_trade(2, 1, now).unwrap();
        for db_id in 0..19 {
            let item = TradeItem {
                db_id,
                template: 1,
                amount: 1,
                condition: Default::default(),
                state: Default::default(),
                stackable: true,
            };
            online.offer_item(1, 1, item, 2).unwrap();
        }
        let offered = |online: &Online| -> u32 {
            let side = &online.trades.open[&1].sides[0];
            assert_eq!(side.items.len(), 18);
            side.items.iter().map(|item| item.amount).sum()
        };
        assert_eq!(offered(&online), 18);
        // More of a stack that is in the box already still fits.
        let first = online.trades.open[&1].sides[0].items[0].clone();
        online.offer_item(1, 1, first, 2).unwrap();
        assert_eq!(offered(&online), 19);
    }

    #[test]
    fn packets_match_the_client_layout() {
        let sizes = [
            C_ADD_TRADE_BAG::default().encode().unwrap().len(),
            C_TRADE_BAG_DONE::default().encode().unwrap().len(),
            C_TRADE_BAG_CLOSE::default().encode().unwrap().len(),
        ];
        assert_eq!(sizes, [52, 40, 32]);
        let item = TradeItem {
            db_id: 0x0102_0304_0506,
            template: 10001,
            amount: 3,
            condition: tera_database::ItemCondition {
                enchant: 9,
                ..Default::default()
            },
            state: Default::default(),
            stackable: false,
        };
        let side = |player, items| Side {
            player,
            name: String::new(),
            money: i64::from(player) * 100,
            items,
        };
        let trade = Trade {
            sides: [side(1, vec![item.clone(), item]), side(2, Vec::new())],
            phase: Phase::Open { ready: Some(1) },
        };
        let frame = trade.view(7).unwrap();
        assert_eq!(frame.len(), 56 + 60);
        assert_eq!(frame[4..12], [56, 0, 60, 0, 0, 0, 0, 0]);
        let long = |at: usize| i64::from_le_bytes(frame[at..at + 8].try_into().unwrap());
        let int = |at: usize| i32::from_le_bytes(frame[at..at + 4].try_into().unwrap());
        assert_eq!((long(12), long(20)), (game_id(1) as i64, game_id(2) as i64));
        assert_eq!((int(28), int(32), int(44)), (7, 0, 1));
        assert_eq!((long(36), long(48)), (100, 200));
        assert_eq!((int(86), int(90), int(94)), (1, 10001, 3));
        assert_eq!(long(98), 0x0102_0304_0506);
        assert_eq!(int(112), 9);
    }
}
