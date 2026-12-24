// SPDX-License-Identifier: AGPL-3.0-only
//! Haggling at the trade broker: Alice (1) sells a sword for 10,000, Boris (2) wants it for less.
use super::broker::{Market, PURSE, SWORD, VOUCHER, offer, offers, search};
use super::*;

const QUESTION: i32 = 35;
const TALK: i32 = 36;
const ASKED: i64 = 10_000;

struct Haggle {
    market: Market,
    alice: TestClient,
    boris: TestClient,
    trade: i32,
}

impl Haggle {
    async fn new() -> Self {
        let market = Market::new(&[(100, 1, SWORD, 0, 1, 9)], 2).await;
        let mut alice = market.enter(1).await;
        alice.send(offer(100, SWORD, 1, ASKED)).await;
        let trade = offers(&mut alice).await[0].TradeId;
        let boris = market.enter(2).await;
        Self {
            market,
            alice,
            boris,
            trade,
        }
    }

    fn price(&self, price: i64) -> C_TRADE_BROKER_SUGGEST_DEAL {
        C_TRADE_BROKER_SUGGEST_DEAL {
            TradeId: self.trade,
            Price: price,
        }
    }

    /// The request that the client writes for "Negotiate" in the chat.
    fn wish(&self) -> C_REQUEST_CONTRACT {
        let mut data = 2_i32.to_le_bytes().to_vec();
        data.extend(self.trade.to_le_bytes());
        data.resize(30, 0);
        C_REQUEST_CONTRACT {
            Type: QUESTION,
            Data: data,
            ..Default::default()
        }
    }

    fn agree(&self, state: i32) -> C_TRADE_BROKER_DEAL_CONFIRM {
        C_TRADE_BROKER_DEAL_CONFIRM {
            TradeId: self.trade,
            State: state,
        }
    }

    fn change(&self, price: i64) -> C_TRADE_BROKER_DEAL_PRICE_UPDATE {
        C_TRADE_BROKER_DEAL_PRICE_UPDATE {
            TradeId: self.trade,
            Price: price,
        }
    }

    /// Boris names `price`, Alice wants to talk and Boris is asked. Returns the question's number.
    async fn asked(&mut self, price: i64) -> i32 {
        let named = self.price(price);
        self.boris.send(named).await;
        self.alice
            .receive_next::<S_TRADE_BROKER_DEAL_SUGGESTED>()
            .await;
        let wish = self.wish();
        self.alice.send(wish).await;
        let result = self
            .alice
            .receive_next::<S_TRADE_BROKER_REQUEST_DEAL_RESULT>()
            .await;
        assert!(result.Success);
        let question = self
            .boris
            .receive_next::<S_BEGIN_THROUGH_ARBITER_CONTRACT>()
            .await;
        assert_eq!((question.Type, question.Data.len()), (QUESTION as u32, 26));
        question.Id as i32
    }

    async fn answer(&mut self, id: i32, yes: bool) {
        let answer = C_REPLY_THROUGH_ARBITER_CONTRACT {
            Type: QUESTION,
            Id: id,
            ArbiterId: id,
            Answer: if yes { 1 } else { 2 },
            ..Default::default()
        };
        self.boris.send(answer).await;
    }

    /// Both have the window open. Returns the talk's number.
    async fn talking(&mut self, price: i64) -> i32 {
        let id = self.asked(price).await;
        self.answer(id, true).await;
        let mut talk = 0;
        for (client, seller) in [(&mut self.alice, 1), (&mut self.boris, 0)] {
            let open = loop {
                let open = client.receive_next::<S_REQUEST_CONTRACT>().await;
                if open.Type == TALK {
                    break open;
                }
            };
            assert_eq!((open.Data.len(), open.Data[0x28]), (200, seller));
            assert_eq!(
                [0x10, 0x18, 0x20].map(|at| i64_at(&open.Data, at)),
                [ASKED, price, price * 15 / 100]
            );
            talk = open.Id;
        }
        talk
    }

    async fn end(self) {
        self.market.end(vec![self.alice, self.boris]).await;
    }
}

fn closed(frames: &[Vec<u8>], contract: i32) -> bool {
    let ends = all::<S_CANCEL_CONTRACT>(frames);
    ends.iter().any(|end| end.Type == contract)
}

#[tokio::test]
async fn both_agree_on_a_price_and_the_offer_is_sold_for_it() {
    let mut haggle = Haggle::new().await;
    let named = haggle.price(6_000);
    let frames = ask(&mut haggle.boris, named).await;
    assert!(says(&frames, "SMT_MEDIATE_CONTRACT_BARGAIN"));
    assert!(all::<S_TRADE_BROKER_SUGGEST_DEAL>(&frames)[0].Success);
    let heard = haggle
        .alice
        .receive_next::<S_TRADE_BROKER_DEAL_SUGGESTED>()
        .await;
    assert_eq!((heard.Buyer.as_str(), heard.BuyerId), ("Boris", 2));
    assert_eq!((heard.Price, heard.Suggested), (ASKED, 6_000));

    haggle.talking(6_500).await;
    // The seller cannot change the price, and the buyer only upwards.
    let more = haggle.change(9_000);
    ask(&mut haggle.alice, more).await;
    let less = haggle.change(6_499);
    let frames = ask(&mut haggle.boris, less).await;
    assert!(says(&frames, "SMT_MEDIATE_TRADE_CANT_INPUT_MONEY"));
    let yes = haggle.agree(2);
    haggle.alice.send(yes).await;
    let state = haggle
        .boris
        .receive_next::<S_TRADE_BROKER_DEAL_INFO_UPDATE>()
        .await;
    assert_eq!((state.Price, state.Fee), (6_500, 975));
    assert_eq!((state.SellerAgreed, state.BuyerAgreed), (2, 0));

    // A new price takes the seller's yes back: the buyer's alone sells nothing.
    let change = haggle.change(7_000);
    haggle.boris.send(change).await;
    let yes = haggle.agree(2);
    let frames = ask(&mut haggle.boris, yes).await;
    let states = all::<S_TRADE_BROKER_DEAL_INFO_UPDATE>(&frames);
    let states = states.iter();
    let states = states.map(|it| (it.Price, it.SellerAgreed, it.BuyerAgreed));
    assert_eq!(states.collect::<Vec<_>>(), [(7_000, 0, 0), (7_000, 0, 2)]);
    assert_eq!(haggle.market.money(2), PURSE);

    // Nobody else buys it meanwhile, and the seller does not take it back.
    let take_back = C_TRADE_BROKER_UNREGISTER_ITEM {
        TradeId: haggle.trade,
    };
    let frames = ask(&mut haggle.alice, take_back).await;
    assert!(says(&frames, "SMT_MEDIATE_CANT_CONTRACT_ALREADY_CONTRACT"));
    let buy = C_TRADE_BROKER_BUY_IT_NOW {
        TradeId: haggle.trade,
        ..Default::default()
    };
    let frames = ask(&mut haggle.boris, buy).await;
    assert!(says(&frames, "SMT_MEDIATE_CANT_BUY_ITEM"));

    let yes = haggle.agree(2);
    let frames = ask(&mut haggle.alice, yes).await;
    assert!(closed(&frames, TALK) && says(&frames, "SMT_MEDIATE_SUCCESS_SELL"));
    let frames = haggle.boris.frames_so_far().await;
    assert!(closed(&frames, TALK) && says(&frames, "SMT_MEDIATE_SUCCESS_BUY"));
    // 15% on top for the buyer; the seller collects the price.
    assert_eq!(haggle.market.money(2), PURSE - 8_050);
    let sold = haggle.market.db.lock().sold_offers(1).unwrap();
    assert_eq!(
        (sold.len(), sold[0].offer.price, sold[0].paid),
        (1, 7_000, 8_050)
    );
    let bought = haggle.market.db.lock().bought_offers(2).unwrap();
    assert_eq!((bought.len(), bought[0].offer.instance), (1, 100));
    // Another yes changes nothing any more.
    let yes = haggle.agree(2);
    ask(&mut haggle.alice, yes).await;
    assert_eq!(haggle.market.money(2), PURSE - 8_050);
    haggle.end().await;
}

#[tokio::test]
async fn a_refused_price_makes_the_buyer_wait() {
    let mut haggle = Haggle::new().await;
    let named = haggle.price(5_000);
    ask(&mut haggle.boris, named).await;
    let refuse = C_TRADE_BROKER_REJECT_SUGGEST {
        BuyerId: 2,
        TradeId: haggle.trade,
    };
    let frames = ask(&mut haggle.alice, refuse.clone()).await;
    assert!(says(&frames, "SMT_MEDIATE_DISCONNECT_CANCEL_OFFER_BY_ME"));
    let frames = haggle.boris.frames_so_far().await;
    let wait = &all::<S_TRADE_BROKER_DEAL_REJECTED>(&frames)[0];
    assert_eq!((wait.TradeId, wait.Wait), (haggle.trade, 180_000));
    // The link in the chat works once.
    let frames = ask(&mut haggle.alice, refuse).await;
    assert!(says(&frames, "SMT_CHAT_LINKTEXT_DISCONNECT"));

    let named = haggle.price(6_000);
    let frames = ask(&mut haggle.boris, named).await;
    assert!(says(&frames, "SMT_MEDIATE_CANT_OFFER_ALREADY_OFFER"));
    let everything = C_TRADE_BROKER_WAITING_ITEM_LIST_NEW {
        Everything: true,
        ..search()
    };
    let frames = ask(&mut haggle.boris, everything).await;
    let list = all::<S_TRADE_BROKER_WAITING_ITEM_LIST>(&frames);
    let row = &list[0].Offers[0];
    assert_eq!(row.SellerState, 0, "Alice is there");
    assert!((170_000..=180_000).contains(&row.BargainWait));

    tokio::time::sleep(Duration::from_secs(180)).await;
    let named = haggle.price(6_000);
    let frames = ask(&mut haggle.boris, named).await;
    assert!(says(&frames, "SMT_MEDIATE_CONTRACT_BARGAIN"));

    // What is named stands for three minutes, too.
    tokio::time::sleep(Duration::from_secs(181)).await;
    let wish = haggle.wish();
    let frames = ask(&mut haggle.alice, wish).await;
    assert!(says(&frames, "SMT_CHAT_LINKTEXT_DISCONNECT"));
    assert!(!all::<S_TRADE_BROKER_REQUEST_DEAL_RESULT>(&frames)[0].Success);
    haggle.end().await;
}

#[tokio::test]
async fn prices_that_cannot_be_reach_no_seller() {
    let mut haggle = Haggle::new().await;
    let trade = haggle.trade;
    let mut refused = Vec::new();
    for price in [0, -5, 4_999, i64::MAX, 99_900_000_001] {
        let named = haggle.price(price);
        refused.extend(ask(&mut haggle.boris, named).await);
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
    let own = haggle.price(6_000);
    refused.extend(ask(&mut haggle.alice, own).await);
    let results = all::<S_TRADE_BROKER_SUGGEST_DEAL>(&refused);
    assert_eq!(results.len(), 6);
    assert!(results.iter().all(|result| !result.Success));
    let gone = C_TRADE_BROKER_SUGGEST_DEAL {
        TradeId: trade + 1,
        Price: 6_000,
    };
    let frames = ask(&mut haggle.boris, gone).await;
    assert!(says(&frames, "SMT_CANT_BUY_ALREADY_SELLOUT"));

    // Forged requests of somebody who takes part in nothing.
    let mut wish = haggle.wish();
    ask(&mut haggle.boris, wish.clone()).await;
    wish.Data.clear();
    ask(&mut haggle.alice, wish).await;
    for state in [2, 1, 0, 7, -1] {
        let yes = haggle.agree(state);
        haggle.boris.send(yes.clone()).await;
        haggle.alice.send(yes).await;
    }
    let change = haggle.change(1);
    ask(&mut haggle.boris, change).await;

    // Whom Alice blocks does not reach her, and a flood stops soon.
    haggle.market.db.lock().block_user(1, "Boris").unwrap();
    let named = haggle.price(6_000);
    let frames = ask(&mut haggle.boris, named).await;
    assert!(says(&frames, "SMT_BANLIST_CANT_CONTRACT_YOUR_SMH"));
    haggle.market.db.lock().unblock_user(1, 1).unwrap();
    let heard = |frames: &[Vec<u8>]| all::<S_TRADE_BROKER_DEAL_SUGGESTED>(frames).len();
    assert_eq!(heard(&haggle.alice.frames_so_far().await), 0);
    tokio::time::sleep(Duration::from_secs(60)).await;
    for _ in 0..40 {
        let named = haggle.price(6_000);
        haggle.boris.send(named).await;
    }
    ping_through(&mut haggle.boris).await;
    let named = heard(&haggle.alice.frames_so_far().await);
    assert!((5..=6).contains(&named), "{named}");
    assert_eq!(haggle.market.money(2), PURSE);
    haggle.end().await;
}

#[tokio::test]
async fn a_question_ends_with_a_no_with_time_and_with_the_seller() {
    let mut haggle = Haggle::new().await;
    let id = haggle.asked(6_000).await;
    haggle.answer(id, false).await;
    ping_through(&mut haggle.boris).await;
    let frames = haggle.alice.frames_so_far().await;
    let declined = "SMT_MEDIATE_DISCONNECT_CANCEL_OFFER_BY_OPPONENT";
    assert!(closed(&frames, QUESTION) && says(&frames, declined));

    let late = haggle.asked(6_000).await;
    tokio::time::sleep(Duration::from_secs(31)).await;
    let frames = haggle.alice.frames_so_far().await;
    assert!(closed(&frames, QUESTION) && says(&frames, "SMT_MEDIATE_DISCONNECT_TIMEOUT"));
    haggle.answer(late, true).await;
    ping_through(&mut haggle.boris).await;
    let opened = all::<S_REQUEST_CONTRACT>(&haggle.alice.frames_so_far().await);
    assert!(opened.is_empty());

    let id = haggle.asked(6_000).await;
    // While one question is open, no other is.
    let wish = haggle.wish();
    let frames = ask(&mut haggle.alice, wish).await;
    assert!(says(&frames, "SMT_MEDIATE_CANT_CONTRACT_ALREADY_CONTRACT"));
    let back = C_CANCEL_CONTRACT {
        Type: QUESTION,
        Id: id,
    };
    // Boris cannot take back what Alice asked.
    ask(&mut haggle.boris, back.clone()).await;
    ask(&mut haggle.alice, back).await;
    let frames = haggle.boris.frames_so_far().await;
    let ends = all::<S_END_THROUGH_ARBITER_CONTRACT>(&frames);
    assert_eq!((ends.len(), ends[0].Id), (1, id as u32));
    haggle.end().await;
}

#[tokio::test]
async fn a_talk_ends_with_a_cancel_a_journey_or_a_logout_and_nothing_is_sold() {
    let mut haggle = Haggle::new().await;
    let id = haggle.talking(6_000).await;
    let yes = haggle.agree(2);
    ask(&mut haggle.alice, yes).await;
    let cancel = C_CANCEL_CONTRACT { Type: TALK, Id: id };
    let frames = ask(&mut haggle.boris, cancel).await;
    assert!(closed(&frames, TALK) && says(&frames, "SMT_MEDIATE_TRADE_CANCEL_ME"));
    let frames = haggle.alice.frames_so_far().await;
    assert!(closed(&frames, TALK) && says(&frames, "SMT_MEDIATE_TRADE_CANCEL_OPPONENT"));
    let yes = haggle.agree(2);
    ask(&mut haggle.boris, yes).await;

    haggle.talking(6_000).await;
    console(&mut haggle.alice, "/@force_load_topo").await;
    haggle.alice.receive_next::<S_LOAD_TOPO>().await;
    arrive(&mut haggle.alice).await;
    ping_through(&mut haggle.alice).await;
    let frames = haggle.boris.frames_so_far().await;
    assert!(closed(&frames, TALK) && says(&frames, "SMT_MEDIATE_TRADE_CANCEL_OPPONENT"));

    haggle.talking(6_000).await;
    let Haggle {
        market,
        alice,
        mut boris,
        trade,
    } = haggle;
    drop(alice);
    let end = boris.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!(end.Type, TALK);
    // Alice is gone, and her offer runs on.
    boris
        .send(C_TRADE_BROKER_SUGGEST_DEAL {
            TradeId: trade,
            Price: 6_000,
        })
        .await;
    told(&mut boris, "SMT_GENERAL_NOT_IN_THE_WORLD").await;
    assert_eq!(market.money(2), PURSE);
    assert!(market.db.lock().running_offer(trade).unwrap().is_some());
    market.end(vec![boris]).await;
}

/// The purse is looked at when the offer is sold, not before.
#[tokio::test]
async fn an_agreement_without_money_sells_nothing() {
    let mut haggle = Haggle::new().await;
    haggle.talking(6_000).await;
    let poor = "UPDATE characters SET money=6899 WHERE id=2";
    haggle.market.sql.execute_batch(poor).unwrap();
    let yes = haggle.agree(2);
    ask(&mut haggle.alice, yes.clone()).await;
    let frames = ask(&mut haggle.boris, yes).await;
    assert!(closed(&frames, TALK) && says(&frames, "SMT_INVEN_NOT_ENOUGH_MONEY"));
    assert!(closed(&haggle.alice.frames_so_far().await, TALK));
    assert_eq!(haggle.market.money(2), 6_899);
    let trade = haggle.trade;
    assert!(
        haggle
            .market
            .db
            .lock()
            .running_offer(trade)
            .unwrap()
            .is_some()
    );
    haggle.end().await;
}

/// The windows of both show the names until the talk ends.
#[tokio::test]
async fn nobody_takes_a_new_name_during_a_talk() {
    let mut haggle = Haggle::new().await;
    haggle
        .market
        .sql
        .execute(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot) VALUES (200,2,?1,0,5)",
            [VOUCHER],
        )
        .unwrap();
    let voucher = C_USE_ITEM {
        OwnerId: player_game_id(2),
        ItemId: VOUCHER,
        ..Default::default()
    };
    let rename = C_REQUEST_CHANGE_CHARACTER_NAME {
        Name: "Selene".into(),
    };
    let frames = ask(&mut haggle.boris, voucher.clone()).await;
    assert_eq!(all::<S_OPEN_CHANGE_CHARACTER_NAME_POPUP>(&frames).len(), 1);
    // The window was open before.
    let id = haggle.talking(6_000).await;
    for frames in [
        ask(&mut haggle.boris, rename.clone()).await,
        ask(&mut haggle.boris, voucher).await,
    ] {
        assert!(says(&frames, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT"));
    }
    ask(&mut haggle.boris, C_CANCEL_CONTRACT { Type: TALK, Id: id }).await;
    haggle.boris.send(rename).await;
    haggle.boris.name = "Selene".into();
    let frames = haggle.boris.frames_so_far().await;
    assert!(all::<S_RESULT_CHANGE_CHARACTER_NAME>(&frames)[0].Success);
    haggle.end().await;
}
