// SPDX-License-Identifier: AGPL-3.0-only
//! Haggling at the trade broker. A buyer names a price below the one asked, and the seller finds it
//! in the chat, wherever it is. If the seller wants to talk, the buyer is asked (contract 35), and
//! both see the window of the talk (contract 36). There only the buyer changes the price, never
//! below what it named first, and the sale takes place once both have agreed to the same price.
//!
//! The item stays on offer all the time and the money in the buyer's purse: the store sells it in
//! one step, or says why not. All of this ends with the session, and a talk with the map too.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io,
    time::Duration,
};
use tokio::time::Instant;

use tera_database::Offer;
use tera_protocol::{packets::*, wire::Packet};

use crate::{
    online::{Online, game_id},
    social::system_message,
};

pub(crate) const QUESTION: i32 = 35;
pub(crate) const TALK: i32 = 36;
/// How long a named price stands, and how many a seller keeps; the oldest goes first (GF
/// `TradeBrokerSetting` `Deal.Suggest`). A buyer whom the seller refused waits as long before it
/// names another price for the same offer (inferred).
const STANDS: Duration = Duration::from_secs(180);
const KEPT: usize = 20;
/// How long the buyer has to answer; the client counts down from the same number.
const ANSWER: Duration = Duration::from_secs(30);
/// UTF-16 units of a name in the data of a talk, with a closing zero.
const NAME: usize = 37;

type Frames = Vec<Vec<u8>>;

/// Prices named, questions asked and talks held.
#[derive(Default)]
pub struct Haggling {
    next_id: i32,
    /// By seller, the oldest first.
    named: HashMap<i32, VecDeque<Named>>,
    /// Until when a buyer names no price for an offer, because its seller refused.
    refused: HashMap<(i32, i32), Instant>,
    asked: BTreeMap<i32, Question>,
    talks: BTreeMap<i32, Talk>,
}

struct Named {
    offer: i32,
    buyer: i32,
    price: i64,
    lapses: Instant,
}

struct Question {
    seller: Party,
    buyer: Party,
    offer: Offer,
    price: i64,
    lapses: Instant,
}

/// One of the two, whose name stays known when it is gone.
#[derive(Clone)]
struct Party {
    id: i32,
    name: String,
}

struct Talk {
    seller: Party,
    buyer: Party,
    offer: i32,
    /// What the buyer named first.
    least: i64,
    price: i64,
    /// How far seller and buyer have agreed.
    agreed: [i32; 2],
    /// The store sells it at this moment.
    selling: bool,
}

/// A button of the talk: 0 takes back, 1 is the seller's before it is asked whether it is sure.
const AGREED: i32 = 2;

/// What both have agreed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Agreement {
    pub talk: i32,
    pub offer: i32,
    pub buyer: i32,
    pub seller: i32,
    pub price: i64,
}

/// The item of an offer in the data of question and talk.
fn item_data(offer: &Offer) -> Vec<u8> {
    let numbers = [
        offer.id,
        offer.item as i32,
        offer.amount as i32,
        offer.enchant as i32,
    ];
    numbers.into_iter().flat_map(i32::to_le_bytes).collect()
}

fn name_data(name: &str) -> impl Iterator<Item = u8> {
    let letters = name.encode_utf16().take(NAME - 1);
    letters
        .chain(std::iter::repeat(0))
        .take(NAME)
        .flat_map(u16::to_le_bytes)
}

impl Question {
    fn data(&self) -> Vec<u8> {
        let mut data = self.seller.id.to_le_bytes().to_vec();
        data.extend(item_data(&self.offer));
        data.extend(self.offer.unidentified.to_le_bytes());
        // The second one is for awakened items.
        data.extend([u8::from(self.offer.masterwork), 0]);
        data
    }

    /// The data of the talk as the seller or the buyer gets it.
    fn talk_data(&self, fee: i64, to_seller: bool) -> Vec<u8> {
        let mut data = item_data(&self.offer);
        for money in [self.offer.price, self.price, fee] {
            data.extend(money.to_le_bytes());
        }
        data.extend([u8::from(to_seller), 0]);
        data.extend(name_data(&self.seller.name));
        data.extend(name_data(&self.buyer.name));
        data.extend(self.offer.unidentified.to_le_bytes());
        // The second one is for awakened items.
        data.extend([u8::from(self.offer.masterwork), 0]);
        data.extend([0; 4]);
        data
    }

    fn cancel(&self, id: i32) -> io::Result<Vec<u8>> {
        cancel(self.seller.id, self.buyer.id, QUESTION, id)
    }
}

fn cancel(sender: i32, recipient: i32, contract: i32, id: i32) -> io::Result<Vec<u8>> {
    S_CANCEL_CONTRACT {
        SenderId: game_id(sender),
        RecipientId: game_id(recipient),
        Type: contract,
        Id: id,
    }
    .encode()
}

fn about(text: &str, name: &str) -> io::Result<Frames> {
    system_message(text, &[("UserName", name)])
}

impl Haggling {
    /// Whether two talk about this offer now.
    pub(crate) fn is_talked_about(&self, offer: i32) -> bool {
        self.talks.values().any(|talk| talk.offer == offer)
    }

    /// How long `buyer` has to wait until it can name a price for this offer again.
    pub(crate) fn wait(&self, buyer: i32, offer: i32, now: Instant) -> Duration {
        let until = self.refused.get(&(buyer, offer));
        until.map_or(Duration::ZERO, |until| until.saturating_duration_since(now))
    }

    /// Whether `player` talks about a price or is asked to.
    pub(crate) fn talks(&self, player: i32) -> bool {
        self.talks
            .values()
            .any(|talk| talk.seller.id == player || talk.buyer.id == player)
            || self
                .asked
                .values()
                .any(|open| open.seller.id == player || open.buyer.id == player)
    }

    fn take_named(&mut self, seller: i32, buyer: i32, offer: i32) -> Option<Named> {
        let named = self.named.get_mut(&seller)?;
        let place = named
            .iter()
            .position(|named| named.buyer == buyer && named.offer == offer)?;
        named.remove(place)
    }
}

impl Online {
    fn send_all(&self, player: i32, frames: &[Vec<u8>]) {
        if let Some(player) = self.players.get(&player) {
            for frame in frames {
                let _ = player.mailbox.try_send(frame.clone());
            }
        }
    }

    /// `buyer` names `price` for a running offer. A seller who is offline does not hear of it.
    /// Returns what the buyer is told instead when it cannot.
    pub(crate) fn name_price(
        &mut self,
        buyer: i32,
        offer: &Offer,
        price: i64,
        now: Instant,
    ) -> io::Result<Option<Frames>> {
        let Some(name) = self.players.get(&buyer).map(|buyer| buyer.name.clone()) else {
            return Ok(Some(Vec::new()));
        };
        if self.haggling.is_talked_about(offer.id) {
            return Ok(Some(system_message("SMT_MEDIATE_CANT_BUY_ITEM", &[])?));
        }
        if !self.haggling.wait(buyer, offer.id, now).is_zero() {
            return Ok(Some(system_message(
                "SMT_MEDIATE_CANT_OFFER_ALREADY_OFFER",
                &[],
            )?));
        }
        if !self.players.contains_key(&offer.seller) {
            return Ok(Some(system_message("SMT_GENERAL_NOT_IN_THE_WORLD", &[])?));
        }
        self.haggling.take_named(offer.seller, buyer, offer.id);
        let named = self.haggling.named.entry(offer.seller).or_default();
        named.retain(|named| named.lapses > now);
        while named.len() >= KEPT {
            named.pop_front();
        }
        named.push_back(Named {
            offer: offer.id,
            buyer,
            price,
            lapses: now + STANDS,
        });
        let told = S_TRADE_BROKER_DEAL_SUGGESTED {
            Buyer: name,
            BuyerId: buyer,
            TradeId: offer.id,
            ItemId: offer.item,
            Amount: offer.amount as i32,
            Enchant: offer.enchant as i32,
            Price: offer.price,
            Suggested: price,
        };
        self.send_all(offer.seller, &[told.encode()?]);
        Ok(None)
    }

    /// `seller` turns the price down that `buyer` named.
    pub(crate) fn refuse_price(
        &mut self,
        seller: i32,
        buyer: i32,
        offer: i32,
        now: Instant,
    ) -> io::Result<Frames> {
        let refused = self.haggling.take_named(seller, buyer, offer);
        if refused.is_none_or(|named| named.lapses <= now) {
            return system_message("SMT_CHAT_LINKTEXT_DISCONNECT", &[]);
        }
        let waits = &mut self.haggling.refused;
        waits.retain(|_, until| *until > now);
        waits.insert((buyer, offer), now + STANDS);
        let name = |id| {
            let player = self.players.get(&id);
            player.map(|player| player.name.clone()).unwrap_or_default()
        };
        let (seller_name, buyer_name) = (name(seller), name(buyer));
        let mut told = about(
            "SMT_MEDIATE_DISCONNECT_CANCEL_OFFER_BY_OPPONENT",
            &seller_name,
        )?;
        let wait = S_TRADE_BROKER_DEAL_REJECTED {
            TradeId: offer,
            Wait: STANDS.as_millis() as i64,
        };
        told.push(wait.encode()?);
        self.send_all(buyer, &told);
        about("SMT_MEDIATE_DISCONNECT_CANCEL_OFFER_BY_ME", &buyer_name)
    }

    /// Whether `seller` can ask `buyer` for a talk about the price it named for `offer`; `Err` has
    /// what the seller is told otherwise.
    fn may_ask(
        &self,
        seller: i32,
        buyer: i32,
        offer: i32,
        now: Instant,
    ) -> io::Result<Result<i64, Frames>> {
        let named = self.haggling.named.get(&seller);
        let named = named.and_then(|named| {
            named
                .iter()
                .find(|named| named.buyer == buyer && named.offer == offer && named.lapses > now)
        });
        let Some(named) = named else {
            return Ok(Err(system_message("SMT_CHAT_LINKTEXT_DISCONNECT", &[])?));
        };
        let Some(other) = self.players.get(&buyer) else {
            return Ok(Err(system_message("SMT_GENERAL_NOT_IN_THE_WORLD", &[])?));
        };
        if self.haggling.talks(seller) {
            let busy = "SMT_MEDIATE_CANT_CONTRACT_ALREADY_CONTRACT";
            return Ok(Err(system_message(busy, &[])?));
        }
        if self.haggling.talks(buyer) {
            let busy = "SMT_MEDIATE_CANT_CONTRACT_ALREADY_CONTRACT_OPPONENT";
            return Ok(Err(about(busy, &other.name)?));
        }
        Ok(Ok(named.price))
    }

    /// `seller` wants to talk about the price that `buyer` named: the buyer is asked. `offer` is
    /// `None` when it runs no more. Returns what the seller gets.
    pub(crate) fn ask_for_talk(
        &mut self,
        seller: i32,
        (buyer, offer_id): (i32, i32),
        offer: Option<Offer>,
        now: Instant,
    ) -> io::Result<Frames> {
        let asked = self.may_ask(seller, buyer, offer_id, now)?;
        let (price, offer) = match (asked, offer) {
            (Ok(price), Some(offer)) if offer.seller == seller => (price, offer),
            (asked, _) => {
                let gone = || system_message("SMT_CHAT_LINKTEXT_DISCONNECT", &[]);
                let mut frames = asked.err().map_or_else(gone, Ok)?;
                let no = S_TRADE_BROKER_REQUEST_DEAL_RESULT { Success: false };
                frames.push(no.encode()?);
                return Ok(frames);
            }
        };
        let party = |id: i32| Party {
            id,
            name: self.players[&id].name.clone(),
        };
        let question = Question {
            seller: party(seller),
            buyer: party(buyer),
            offer,
            price,
            lapses: now + ANSWER,
        };
        self.haggling.next_id += 1;
        let id = self.haggling.next_id;
        let request = S_REQUEST_CONTRACT {
            SenderName: question.seller.name.clone(),
            RecipientName: question.buyer.name.clone(),
            Data: question.data(),
            SenderId: game_id(seller),
            RecipientId: game_id(buyer),
            Type: QUESTION,
            Id: id,
            ServerId: 2800,
            Time: ANSWER.as_millis() as i32,
            ..Default::default()
        };
        let begin = S_BEGIN_THROUGH_ARBITER_CONTRACT {
            SenderName: question.seller.name.clone(),
            Data: question.data(),
            Type: QUESTION as u32,
            Id: id as u32,
            ArbiterId: id as u32,
            ..Default::default()
        };
        self.send_all(buyer, &[begin.encode()?]);
        self.haggling.asked.insert(id, question);
        let yes = S_TRADE_BROKER_REQUEST_DEAL_RESULT { Success: true };
        Ok(vec![request.encode()?, yes.encode()?])
    }

    /// The buyer answers. `fee` is what the broker takes for a price. The price it named is used
    /// up with a yes.
    pub(crate) fn answer_talk(
        &mut self,
        buyer: i32,
        id: i32,
        yes: bool,
        fee: impl Fn(i64) -> i64,
        now: Instant,
    ) -> io::Result<()> {
        let asked = self.haggling.asked.get(&id);
        if asked.is_none_or(|question| question.buyer.id != buyer || question.lapses <= now) {
            return Ok(());
        }
        let Some(question) = self.haggling.asked.remove(&id) else {
            return Ok(());
        };
        let end = S_END_THROUGH_ARBITER_CONTRACT {
            Type: QUESTION as u32,
            Id: id as u32,
            Success: yes,
        };
        self.send_all(buyer, &[end.encode()?]);
        let seller = question.seller.id;
        let mut frames = vec![question.cancel(id)?];
        if !yes {
            frames.extend(about(
                "SMT_MEDIATE_DISCONNECT_CANCEL_OFFER_BY_OPPONENT",
                &question.buyer.name,
            )?);
            self.send_all(seller, &frames);
            return Ok(());
        }
        self.send_all(seller, &frames);
        self.haggling.take_named(seller, buyer, question.offer.id);
        self.haggling.next_id += 1;
        let talk = self.haggling.next_id;
        let fee = fee(question.price);
        for (player, to_seller) in [(seller, true), (buyer, false)] {
            let open = S_REQUEST_CONTRACT {
                SenderName: question.seller.name.clone(),
                RecipientName: question.buyer.name.clone(),
                Data: question.talk_data(fee, to_seller),
                SenderId: game_id(seller),
                RecipientId: game_id(buyer),
                Type: TALK,
                Id: talk,
                ServerId: 2800,
                ..Default::default()
            };
            self.send_all(player, &[open.encode()?]);
        }
        self.haggling.talks.insert(
            talk,
            Talk {
                offer: question.offer.id,
                least: question.price,
                price: question.price,
                seller: question.seller,
                buyer: question.buyer,
                agreed: [0; 2],
                selling: false,
            },
        );
        Ok(())
    }

    /// The talk about `offer` in which `player` takes part. The window names the offer, not the
    /// contract.
    fn talk_of(&self, player: i32, offer: i32) -> Option<i32> {
        let mut talks = self.haggling.talks.iter();
        let (&id, _) = talks.find(|(_, talk)| {
            talk.offer == offer
                && !talk.selling
                && (talk.seller.id == player || talk.buyer.id == player)
        })?;
        Some(id)
    }

    /// Shows both the price and who has agreed.
    fn show_talk(&self, id: i32, fee: i64) -> io::Result<()> {
        let talk = &self.haggling.talks[&id];
        let [seller, buyer] = talk.agreed;
        let state = S_TRADE_BROKER_DEAL_INFO_UPDATE {
            Price: talk.price,
            Fee: i32::try_from(fee).unwrap_or(i32::MAX),
            SellerAgreed: seller,
            BuyerAgreed: buyer,
        }
        .encode()?;
        for player in [talk.seller.id, talk.buyer.id] {
            self.send_all(player, std::slice::from_ref(&state));
        }
        Ok(())
    }

    /// The buyer changes the price; nobody has agreed to the new one yet.
    pub(crate) fn change_price(
        &mut self,
        buyer: i32,
        offer: i32,
        price: i64,
        highest: i64,
        fee: impl Fn(i64) -> i64,
    ) -> io::Result<Frames> {
        let Some(id) = self.talk_of(buyer, offer) else {
            return Ok(Vec::new());
        };
        let Some(talk) = self.haggling.talks.get_mut(&id) else {
            return Ok(Vec::new());
        };
        if talk.buyer.id != buyer {
            return Ok(Vec::new());
        }
        if price > highest {
            return system_message(
                "SMT_MEDIATE_CANT_REG_ITEM_PRICE_LIMITED",
                &[("money", &highest.to_string())],
            );
        }
        if price < talk.least {
            return system_message("SMT_MEDIATE_TRADE_CANT_INPUT_MONEY", &[]);
        }
        talk.price = price;
        talk.agreed = [0; 2];
        self.show_talk(id, fee(price))?;
        Ok(Vec::new())
    }

    /// One of the two agrees or takes that back. Returns what the store has to sell once both
    /// have; [`Self::end_sale`] must follow.
    pub(crate) fn agree(
        &mut self,
        player: i32,
        offer: i32,
        state: i32,
        fee: impl Fn(i64) -> i64,
    ) -> io::Result<Option<Agreement>> {
        if !(0..=AGREED).contains(&state) {
            return Ok(None);
        }
        let Some(id) = self.talk_of(player, offer) else {
            return Ok(None);
        };
        let Some(talk) = self.haggling.talks.get_mut(&id) else {
            return Ok(None);
        };
        talk.agreed[usize::from(talk.buyer.id == player)] = state;
        let price = talk.price;
        let agreed = talk.agreed == [AGREED; 2];
        talk.selling = agreed;
        let agreement = Agreement {
            talk: id,
            offer: talk.offer,
            buyer: talk.buyer.id,
            seller: talk.seller.id,
            price,
        };
        self.show_talk(id, fee(price))?;
        Ok(agreed.then_some(agreement))
    }

    /// The store has tried to sell what both agreed on: the talk is over.
    pub(crate) fn end_sale(&mut self, agreement: &Agreement) -> io::Result<()> {
        if self.haggling.talks.remove(&agreement.talk).is_some() {
            let (seller, buyer) = (agreement.seller, agreement.buyer);
            let end = cancel(seller, buyer, TALK, agreement.talk)?;
            for player in [seller, buyer] {
                self.send_all(player, std::slice::from_ref(&end));
            }
        }
        Ok(())
    }

    /// `player` closes the question it asked or the talk it is in; `None` for another contract.
    pub(crate) fn cancel_haggling(
        &mut self,
        player: i32,
        contract: i32,
        id: i32,
    ) -> io::Result<Option<()>> {
        match contract {
            QUESTION => {
                let asked = self.haggling.asked.get(&id);
                if asked.is_some_and(|question| question.seller.id == player) {
                    self.end_question(id, None)?;
                }
            }
            TALK => {
                let talk = self.haggling.talks.get(&id);
                if talk.is_some_and(|talk| {
                    !talk.selling && (talk.seller.id == player || talk.buyer.id == player)
                }) {
                    self.end_talk(id, player)?;
                }
            }
            _ => return Ok(None),
        }
        Ok(Some(()))
    }

    /// Takes a question back; the seller reads `why`, with the buyer's name.
    fn end_question(&mut self, id: i32, why: Option<&str>) -> io::Result<()> {
        let Some(question) = self.haggling.asked.remove(&id) else {
            return Ok(());
        };
        let end = S_END_THROUGH_ARBITER_CONTRACT {
            Type: QUESTION as u32,
            Id: id as u32,
            Success: false,
        };
        self.send_all(question.buyer.id, &[end.encode()?]);
        let mut frames = vec![question.cancel(id)?];
        if let Some(why) = why {
            frames.extend(about(why, &question.buyer.name)?);
        }
        self.send_all(question.seller.id, &frames);
        Ok(())
    }

    fn end_talk(&mut self, id: i32, by: i32) -> io::Result<()> {
        let Some(talk) = self.haggling.talks.remove(&id) else {
            return Ok(());
        };
        let end = cancel(talk.seller.id, talk.buyer.id, TALK, id)?;
        let (own, other) = if talk.seller.id == by {
            (&talk.seller, &talk.buyer)
        } else {
            (&talk.buyer, &talk.seller)
        };
        let mut frames = system_message("SMT_MEDIATE_TRADE_CANCEL_ME", &[])?;
        frames.push(end.clone());
        self.send_all(own.id, &frames);
        let mut frames = about("SMT_MEDIATE_TRADE_CANCEL_OPPONENT", &own.name)?;
        frames.push(end);
        self.send_all(other.id, &frames);
        Ok(())
    }

    /// `player` leaves its map: its questions and talks end. A sale under way goes on.
    pub(crate) fn leave_talk(&mut self, player: i32) -> io::Result<()> {
        let asked = self.haggling.asked.iter();
        let asked = asked
            .filter(|(_, open)| open.seller.id == player || open.buyer.id == player)
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        for id in asked {
            self.end_question(id, Some("SMT_MEDIATE_DISCONNECT_TIMEOUT"))?;
        }
        let talks = self.haggling.talks.iter();
        let talks = talks
            .filter(|(_, talk)| {
                !talk.selling && (talk.seller.id == player || talk.buyer.id == player)
            })
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        for id in talks {
            self.end_talk(id, player)?;
        }
        Ok(())
    }

    /// `player` logs out: the prices it named and those named to it are void.
    pub(crate) fn forget_prices(&mut self, player: i32) {
        let haggling = &mut self.haggling;
        haggling.named.remove(&player);
        for named in haggling.named.values_mut() {
            named.retain(|named| named.buyer != player);
        }
        haggling.named.retain(|_, named| !named.is_empty());
    }

    /// Ends the questions that nobody answered in time.
    pub(crate) fn tick_haggling(&mut self, now: Instant) -> io::Result<()> {
        let asked = self.haggling.asked.iter();
        let over = asked.filter(|(_, question)| question.lapses <= now);
        for id in over.map(|(&id, _)| id).collect::<Vec<_>>() {
            self.end_question(id, Some("SMT_MEDIATE_DISCONNECT_TIMEOUT"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_of_question_and_talk_are_as_long_as_the_client_reads() {
        let party = |id, name: &str| Party {
            id,
            name: name.into(),
        };
        let question = Question {
            seller: party(7, "Alice"),
            buyer: party(8, &"B".repeat(60)),
            offer: Offer {
                id: 3,
                seller: 7,
                instance: 900,
                item: 10_001,
                amount: 1,
                enchant: 12,
                masterwork: true,
                unidentified: 0,
                price: 5_000,
                registered_at: 0,
            },
            price: 4_000,
            lapses: Instant::now(),
        };
        let number =
            |data: &[u8], at: usize| i32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let asked = question.data();
        assert_eq!(asked.len(), 26);
        assert_eq!(
            [0, 4, 8, 12, 16].map(|at| number(&asked, at)),
            [7, 3, 10_001, 1, 12]
        );
        assert_eq!(asked[24..], [1, 0]);

        let talk = question.talk_data(600, true);
        assert_eq!(talk.len(), 200);
        assert_eq!(
            [0, 4, 8, 12].map(|at| number(&talk, at)),
            [3, 10_001, 1, 12]
        );
        assert_eq!(
            [16, 24, 32].map(|at| number(&talk, at)),
            [5_000, 4_000, 600]
        );
        assert_eq!((talk[0x28], &talk[0x2a..0x2e]), (1, &b"A\0l\0"[..]));
        assert_eq!(
            (&talk[0x74..0x76], &talk[0xbc..0xbe]),
            (&b"B\0"[..], &[0, 0][..])
        );
        assert_eq!(talk[0xc2], 1);
        assert_eq!(question.talk_data(600, false)[0x28], 0);
    }
}
