// SPDX-License-Identifier: AGPL-3.0-only
//! Fusing fragments of cards into others (contract 103). The client keeps count of how often it
//! wants to and asks for each fusion by itself. What it takes, costs and may give comes from the
//! client data (`CardCompose`), how often it succeeds from `progression/card_fusion.tsv`. What a
//! failure adds to the mileage points is the account's, and a full bar gives tokens.

use std::sync::atomic::{AtomicI32, Ordering};

use tera_assets::{CardOdds, card_odds, constant};
use tera_datacenter::{Fusion, FusionKind};

use super::*;
use crate::{
    damage::{Roll, SplitMix},
    game::vanguard::{period, seconds_left},
    handlers::enchanting::{cancelled, may_open, opened},
};

pub(crate) const CONTRACT: i32 = 103;
const REFUSED: i32 = 1;
static NEXT_ID: AtomicI32 = AtomicI32::new(100_000);

/// An open window and the fragments in its slots.
#[derive(Clone, Debug, Default)]
pub(crate) struct FusionWindow {
    pub id: i32,
    kind: Option<FusionKind>,
    /// Slot and fragment.
    slots: Vec<(i32, u32)>,
}

impl FusionWindow {
    pub(crate) fn holds(&self, stack: StackRef) -> bool {
        let mut slots = self.slots.iter();
        slots.any(|slot| stack.overlaps(StackRef::new(0, slot.1)))
    }
}

fn kind(mode: i32) -> Option<FusionKind> {
    match mode {
        1 => Some(FusionKind::Random),
        2 => Some(FusionKind::Same),
        3 => Some(FusionKind::Season),
        _ => None,
    }
}

/// The fusion that takes `item`. Many of one card become its next rank, so there has to be one.
fn fusion_for(system: &CardSystem, kind: FusionKind, item: u32) -> Option<&Fusion> {
    let rank = system.fusable(item)?;
    let ends = system.fragment(item)?.superior == 0;
    let fusion = system.fusion(kind, rank)?;
    (kind != FusionKind::Same || !ends).then_some(fusion)
}

/// The number of the season at `now` out of `count`, from 0 on, and the Unix time it ends. The
/// seasons take turns (an emulator choice: GF ships two and no dates).
fn season(now: i64, count: usize) -> (usize, i64) {
    let weeks = (constant("card_season_weeks") as i64).max(1);
    let week = period(now, 0).week;
    let (_, left) = seconds_left(now, 0);
    let turn = week.div_euclid(weeks);
    let more = (turn + 1) * weeks - week - 1;
    let number = turn.rem_euclid(count.max(1) as i64) as usize;
    (number, now + left + more * 7 * 86_400)
}

/// What one fusion comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Made {
    success: bool,
    jackpot: bool,
    /// Nothing when many fragments of one card fail.
    good: Option<(u32, u32)>,
}

/// Draws the outcome. `superior` is what fragments of one card can become.
fn draw(
    fusion: &Fusion,
    odds: &CardOdds,
    superior: u32,
    season: usize,
    rng: &mut impl Roll,
) -> Made {
    let one_of = |items: &[u32], rng: &mut dyn FnMut() -> f64| {
        let place = (rng() * items.len() as f64) as usize;
        items.get(place.min(items.len().saturating_sub(1))).copied()
    };
    let success = rng.unit() < odds.chance;
    let mut roll = || rng.unit();
    if !success {
        let good = one_of(&fusion.failure, &mut roll);
        return Made {
            success,
            jackpot: false,
            good: good.map(|item| (item, 1)),
        };
    }
    let jackpot = roll() < odds.jackpot_chance;
    let amount = if jackpot {
        odds.jackpot_amount
    } else {
        odds.amount
    };
    let item = match fusion.kind {
        FusionKind::Same => Some(superior).filter(|&item| item > 0),
        FusionKind::Random => one_of(&fusion.success, &mut roll),
        FusionKind::Season => fusion.seasons.get(season).and_then(|season| {
            let favoured = !season.favoured.is_empty() && roll() < odds.favoured;
            let pool = if favoured {
                &season.favoured
            } else {
                &season.success
            };
            one_of(pool, &mut roll)
        }),
    };
    Made {
        success,
        jackpot,
        good: item.map(|item| (item, amount)),
    }
}

pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let frames = match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            open(&catalog, visit)?
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            let window = &mut visit.contracts.fusion;
            match window.take_if(|window| window.id == request.Id) {
                Some(window) => vec![cancelled(visit, CONTRACT, window.id)?],
                None => Vec::new(),
            }
        }
        opcode::C_RQ_CHANGE_CARD_COMPOSE_CONTRACT_MODE => {
            let request = C_RQ_CHANGE_CARD_COMPOSE_CONTRACT_MODE::decode(packet)?;
            let Some(window) = window(visit, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            window.kind = kind(request.Mode);
            window.slots.clear();
            let changed = S_RP_CHANGE_CARD_COMPOSE_CONTRACT_MODE {
                Requester: request.Requester,
                ContractId: request.ContractId,
                Mode: window.kind.map_or(0, |_| request.Mode),
            };
            vec![changed.encode()?]
        }
        opcode::C_RQ_ADD_ITEM_TO_CARD_COMPOSE_CONTRACT => {
            let request = C_RQ_ADD_ITEM_TO_CARD_COMPOSE_CONTRACT::decode(packet)?;
            let added = add(db, &catalog, visit, &request).await?;
            let answer = S_RP_ADD_ITEM_TO_CARD_COMPOSE_CONTRACT {
                Requester: request.Requester,
                ContractId: request.ContractId,
                Mode: request.Mode,
                ItemId: request.ItemId,
                Slot: request.Slot,
                Amount: request.Amount,
                DbId: request.DbId,
                Error: if added { 0 } else { REFUSED },
            };
            vec![answer.encode()?]
        }
        opcode::C_RQ_DEL_ITEM_FROM_CARD_COMPOSE_CONTRACT => {
            let request = C_RQ_DEL_ITEM_FROM_CARD_COMPOSE_CONTRACT::decode(packet)?;
            let removed = window(visit, request.ContractId).is_some_and(|window| {
                let before = window.slots.len();
                window.slots.retain(|slot| slot.1 != request.ItemId);
                window.slots.len() < before
            });
            let answer = S_RP_DEL_ITEM_FROM_CARD_COMPOSE_CONTRACT {
                Requester: request.Requester,
                ContractId: request.ContractId,
                Mode: request.Mode,
                ItemId: request.ItemId,
                Amount: request.Amount,
                DbId: request.DbId,
                Error: if removed { 0 } else { REFUSED },
            };
            vec![answer.encode()?]
        }
        opcode::C_RQ_EXECUTE_CARD_COMPOSE_CONTRACT => {
            let request = C_RQ_EXECUTE_CARD_COMPOSE_CONTRACT::decode(packet)?;
            fuse(db, catalog, visit, request).await?
        }
        opcode::C_RQ_RECEIVE_CARD_COMPOSE_MILEAGE_POINTS_REWARD => {
            mileage(db, catalog, visit).await?
        }
        _ => return Ok(None),
    };
    Ok(Some(frames))
}

fn window(visit: &mut Visit, id: i32) -> Option<&mut FusionWindow> {
    let open = visit.contracts.fusion.as_mut();
    open.filter(|window| window.id == id)
}

fn open(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if !may_change(visit) || !may_open(visit) || catalog.cards.fusions.is_empty() {
        return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.fusion = Some(FusionWindow {
        id,
        ..Default::default()
    });
    let mut frames = opened(visit, CONTRACT, id)?;
    let mut fusions = catalog.cards.fusions.iter();
    if let Some(seasonal) = fusions.find(|fusion| !fusion.seasons.is_empty()) {
        let (number, until) = season(visit.clock.now(), seasonal.seasons.len());
        let news = S_CARD_COMPOSE_SEASON_INFO {
            Season: seasonal.seasons[number].order,
            Until: until,
        };
        frames.push(news.encode()?);
    }
    frames.push(points(visit)?);
    Ok(frames)
}

fn points(visit: &Visit) -> io::Result<Vec<u8>> {
    S_CARD_COMPOSE_MILEAGE_POINTS {
        Points: visit.cards().mileage,
    }
    .encode()
}

/// Puts a fragment into a slot of the window, where it takes the place of another one.
async fn add(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    request: &C_RQ_ADD_ITEM_TO_CARD_COMPOSE_CONTRACT,
) -> io::Result<bool> {
    let (item, slot, owner) = (request.ItemId, request.Slot, visit.character().Id);
    let offered = (visit.online().lock()).offers(owner, StackRef::new(0, item));
    let Some(window) = window(visit, request.ContractId) else {
        return Ok(false);
    };
    let kind = window.kind.filter(|&open| kind(request.Mode) == Some(open));
    let fusion = kind.and_then(|kind| fusion_for(&catalog.cards, kind, item));
    let Some(fusion) = fusion.filter(|_| !offered) else {
        return Ok(false);
    };
    let others = window.slots.iter().filter(|other| other.0 != slot);
    // All of one rank, and no two alike.
    let fits = others
        .clone()
        .all(|&(_, other)| other != item && catalog.cards.fusable(other) == Some(fusion.level));
    if !fits || !(0..fusion.kinds as i32).contains(&slot) || request.Amount != fusion.each as i32 {
        return Ok(false);
    }
    let each = fusion.each;
    let held = with_database(db, move |store| {
        let bag = store.items(owner, tera_database::Container::Inventory);
        let bag = bag.map_err(io::Error::other)?;
        let stacks = bag.iter().filter(|held| held.template == item);
        Ok(stacks.map(|held| held.amount).sum::<u32>() >= each)
    })
    .await?;
    if held && let Some(window) = self::window(visit, request.ContractId) {
        window.slots.retain(|other| other.0 != slot);
        window.slots.push((slot, item));
    }
    Ok(held)
}

/// One fusion. The window stays full while the bag has fragments for another one.
async fn fuse(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_RQ_EXECUTE_CARD_COMPOSE_CONTRACT,
) -> io::Result<Vec<Vec<u8>>> {
    let system = &catalog.cards;
    let finished = |finished| {
        S_RP_EXECUTE_CARD_COMPOSE_CONTRACT {
            Requester: request.Requester,
            ContractId: request.ContractId,
            Mode: request.Mode,
            Finished: i32::from(finished),
        }
        .encode()
    };
    let Some(window) = window(visit, request.ContractId) else {
        return Ok(Vec::new());
    };
    let items: Vec<u32> = window.slots.iter().map(|slot| slot.1).collect();
    let fusion = (window.kind).and_then(|kind| fusion_for(system, kind, *items.first()?));
    let fusion = fusion.filter(|fusion| items.len() == fusion.kinds as usize);
    let odds = fusion.and_then(|fusion| card_odds(fusion.id));
    let (Some(fusion), Some(odds)) = (fusion, odds) else {
        return Ok(vec![finished(true)?]);
    };
    let owner = visit.character().Id;
    let offered = |&item: &u32| visit.online().lock().offers(owner, StackRef::new(0, item));
    if !may_change(visit) || items.iter().any(offered) {
        let mut frames = system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[])?;
        frames.extend(empty(visit, finished(true)?));
        return Ok(frames);
    }
    let superior = system.fragment(items[0]).map_or(0, |card| card.superior);
    let (number, _) = season(visit.clock.now(), fusion.seasons.len());
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let made = draw(fusion, odds, superior, number, &mut rng);
    let points = if made.success {
        0
    } else {
        fusion.mileage * (fusion.kinds * fusion.each) as i32
    };
    let deal = Deal {
        money: fusion.money,
        takes: items.iter().map(|&item| (item, fusion.each)).collect(),
        gives: made.good.into_iter().collect(),
        room: 1,
        letter: None,
    };
    let earn = move |state: &mut CardState| {
        state.mileage = state.mileage.saturating_add(points);
        true
    };
    let mut frames = Vec::new();
    let refusal = match change(db.clone(), visit, &mut frames, deal, earn).await? {
        CardChange::Done { .. } => None,
        CardChange::NoMoney => Some("SMT_NOT_ENOUGH_MONEY"),
        CardChange::Full => Some("SMT_INVEN_FULL"),
        _ => Some("SMT_CANT_USE_ITEM_NOW"),
    };
    if let Some(refusal) = refusal {
        let mut frames = system_message(refusal, &[])?;
        frames.extend(empty(visit, finished(true)?));
        return Ok(frames);
    }
    let each = fusion.each;
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    let again = with_database(db, move |store| {
        let bag = store.items(owner, tera_database::Container::Inventory);
        let bag = bag.map_err(io::Error::other)?;
        let held = |item: u32| {
            let stacks = bag.iter().filter(|held| held.template == item);
            stacks.map(|held| held.amount).sum::<u32>()
        };
        Ok(items.into_iter().all(|item| held(item) >= each))
    })
    .await?;
    let (item, amount) = made.good.unwrap_or_default();
    let result = S_CARD_COMPOSE_REWARDS {
        Success: made.success,
        ItemId: item,
        Amount: amount as i32,
        Jackpot: made.jackpot,
        ..Default::default()
    };
    frames.push(result.encode()?);
    frames.push(self::points(visit)?);
    let done = finished(!again)?;
    if again {
        frames.push(done);
    } else {
        frames.extend(empty(visit, done));
    }
    Ok(frames)
}

/// Empties the window, as the client does with `finished`.
fn empty(visit: &mut Visit, finished: Vec<u8>) -> [Vec<u8>; 1] {
    if let Some(window) = &mut visit.contracts.fusion {
        window.slots.clear();
    }
    [finished]
}

/// Gives the tokens for a full bar of points.
async fn mileage(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let bar = catalog.cards.mileage;
    let deal = Deal {
        gives: vec![(bar.item, bar.amount)],
        ..Default::default()
    };
    let spend = move |state: &mut CardState| {
        let full = bar.full > 0 && state.mileage >= bar.full;
        state.mileage -= bar.full;
        full
    };
    let mut frames = Vec::new();
    match change(db.clone(), visit, &mut frames, deal, spend).await? {
        CardChange::Done { state, .. } => {
            let answer = S_RP_RECEIVE_CARD_COMPOSE_MILEAGE_POINTS_REWARD {
                Points: state.mileage,
                ..Default::default()
            };
            frames.push(answer.encode()?);
            frames.extend(inventory::initial(db, catalog, visit).await?);
            Ok(frames)
        }
        CardChange::Full => system_message("SMT_INVEN_FULL", &[]),
        _ => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rolls(Vec<f64>);

    impl Roll for Rolls {
        fn unit(&mut self) -> f64 {
            self.0.remove(0)
        }
    }

    const ODDS: CardOdds = CardOdds {
        chance: 0.1,
        amount: 1,
        jackpot_chance: 0.2,
        jackpot_amount: 3,
        favoured: 0.7,
    };

    fn fusion(kind: FusionKind) -> Fusion {
        Fusion {
            id: 1,
            kind,
            level: 0,
            kinds: 4,
            each: 1,
            money: 100,
            mileage: 5,
            failure: vec![10, 11],
            success: vec![20, 21],
            seasons: vec![
                Default::default(),
                tera_datacenter::Season {
                    order: 2,
                    success: vec![30, 31],
                    favoured: vec![32],
                },
            ],
        }
    }

    fn made(kind: FusionKind, rolls: &[f64]) -> (bool, bool, Option<(u32, u32)>) {
        let mut rolls = Rolls(rolls.to_vec());
        let made = draw(&fusion(kind), &ODDS, 99, 1, &mut rolls);
        assert!(rolls.0.is_empty());
        (made.success, made.jackpot, made.good)
    }

    #[test]
    fn a_fusion_gives_what_its_kind_and_the_draw_say() {
        use FusionKind::*;
        assert_eq!(made(Random, &[0.1, 0.99]), (false, false, Some((11, 1))));
        assert_eq!(
            made(Random, &[0.09, 0.2, 0.0]),
            (true, false, Some((20, 1)))
        );
        assert_eq!(made(Random, &[0.0, 0.1, 0.5]), (true, true, Some((21, 3))));
        assert_eq!(made(Same, &[0.0, 0.9]), (true, false, Some((99, 1))));
        assert_eq!(
            made(Season, &[0.0, 0.9, 0.69, 0.5]),
            (true, false, Some((32, 1)))
        );
        assert_eq!(
            made(Season, &[0.0, 0.9, 0.7, 0.5]),
            (true, false, Some((31, 1)))
        );
        let nothing = Fusion {
            failure: Vec::new(),
            ..fusion(Same)
        };
        let lost = draw(&nothing, &ODDS, 99, 0, &mut Rolls(vec![0.5, 0.5]));
        assert_eq!((lost.success, lost.good), (false, None));
    }

    #[test]
    fn the_seasons_take_turns() {
        let now = 1_766_500_000;
        let (first, until) = season(now, 2);
        assert!(until > now && until - now <= 7 * 86_400 * constant("card_season_weeks") as i64);
        assert_eq!(season(until - 1, 2), (first, until));
        let (second, _) = season(until, 2);
        assert_eq!((first + second, season(until, 1).0), (1, 0));
    }
}
