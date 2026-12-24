// SPDX-License-Identifier: AGPL-3.0-only
//! Boxes: items that turn into others when they are used. Most open in the client's box window
//! (contract 53), one after another; the rest open as soon as they are used. A box gives its
//! fixed goods and one draw. One whose contents or chances nobody knows stays shut.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, NewParcel, OpenedBox};
use tera_datacenter::{BoxContents, BoxDraw, BoxKind, GoodRange, Opener, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, sysmsg, wire::Packet};

use super::{
    enchanting::{cancelled, may_work, opened},
    travel::scrolls,
};
use crate::{
    damage::{Roll, SplitMix},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(super) const CONTRACT: i32 = 53;
static NEXT_ID: AtomicI32 = AtomicI32::new(90_000);
/// Mails of the system that may wait in the mailbox before boxes send no more (emulator choice).
const MOST_MAILS: u32 = 100;

/// The box window and the boxes it opens.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BoxWindow {
    pub(super) id: i32,
    item: u32,
    /// The stack the player used; when it is gone, the others follow.
    instance: Option<i64>,
}

impl BoxWindow {
    /// Whether the window takes from this stack: it opens every box of the kind.
    pub(crate) fn takes(&self, stack: StackRef) -> bool {
        stack.overlaps(StackRef::new(0, self.item))
    }
}

/// What a box gives this time.
#[derive(Debug, Default, PartialEq)]
struct Haul {
    fixed: Vec<(u32, u32)>,
    drawn: Vec<(u32, u32)>,
}

impl Haul {
    fn new(fixed: &[GoodRange], draws: &[BoxDraw], rng: &mut impl Roll) -> Self {
        let some = |goods: &[GoodRange], rng: &mut _| -> Vec<(u32, u32)> {
            let one = |&(item, min, max): &GoodRange| {
                (item, Roll::between(rng, min as i32, max as i32) as u32)
            };
            goods.iter().map(one).collect()
        };
        let drawn = draw(draws, rng.unit()).map(|draw| some(&draw.goods, rng));
        Self {
            fixed: some(fixed, rng),
            drawn: drawn.unwrap_or_default(),
        }
    }

    fn goods(&self) -> Vec<(u32, u32)> {
        self.fixed.iter().chain(&self.drawn).copied().collect()
    }
}

/// The draw a roll in `0..1` falls on. The chances add up to 1 but for rounding, so a box with a
/// draw always gives one.
fn draw(draws: &[BoxDraw], roll: f64) -> Option<&BoxDraw> {
    let total: f64 = draws.iter().map(|draw| draw.chance).sum();
    let mut left = roll * total;
    let found = draws.iter().find(|draw| {
        left -= draw.chance;
        left < 0.0
    });
    found.or(draws.last())
}

/// All that may come out of a box, each at its most.
fn outcomes(fixed: &[GoodRange], draws: &[BoxDraw]) -> Vec<Vec<(u32, u32)>> {
    let most = |goods: &[GoodRange]| -> Vec<(u32, u32)> {
        goods.iter().map(|&(item, _, max)| (item, max)).collect()
    };
    if draws.is_empty() {
        return vec![most(fixed)];
    }
    let with = |draw: &BoxDraw| [most(fixed), most(&draw.goods)].concat();
    draws.iter().map(with).collect()
}

/// Whether a trade has boxes of this kind, or what opens them, on offer. Opening takes from any
/// stack of a kind.
fn on_offer(catalog: &RuntimeCatalog, visit: &Visit, item: u32) -> bool {
    let keys = catalog.item_box(item).map_or(&[][..], |known| &known.keys);
    let (owner, players) = (visit.character().Id, visit.online().lock());
    let mut kinds = keys.iter().chain([&item]);
    kinds.any(|&kind| players.offers(owner, StackRef::new(0, kind)))
}

/// Whether the character is free for the motion of a box that opens at once. It would end a skill
/// or a stagger.
pub(super) fn is_free(visit: &Visit) -> bool {
    may_work(visit)
        && visit.reacting().is_none()
        && !visit.gathering.in_progress()
        && visit.mount_id == 0
}

fn contents(catalog: &RuntimeCatalog, visit: &Visit, item: u32) -> BoxContents {
    let character = visit.character();
    let opener = Opener {
        class: character.Class,
        race: character.Race,
        gender: character.Gender,
    };
    catalog.box_contents(item, opener)
}

/// The mail for goods that find no room in the bag, in the client's own words.
fn letter(item: u32) -> [String; 3] {
    let name = format!("@item:{item}");
    [
        sysmsg::format("SMT_FIELD_EVENT_CLEAR_REWARD_PARCEL_SENDER", &[]),
        sysmsg::format("SMT_GACHA_REWARD_SEND_PARCEL", &[]),
        sysmsg::format(
            "SMT_GACHA_REWARD_SEND_PARCEL_MSG",
            &[("gachaItemName", &name)],
        ),
    ]
}

/// Uses the box `item`; `None` when it is none.
pub(crate) async fn use_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(kind) = catalog.item_box(item).map(|known| known.kind) else {
        return Ok(None);
    };
    if visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    let at_once = kind == BoxKind::Direct;
    if at_once && !scrolls::ready(&catalog, visit, item) {
        return Ok(Some(Vec::new()));
    }
    // An open window gives way to the next box.
    let older = visit.contracts.boxes.take();
    let stack = StackRef::new(instance.unwrap_or(0), item);
    let refusal = if visit.contracts.holds(stack) || on_offer(&catalog, visit, item) {
        Some("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT")
    } else if at_once && !is_free(visit) {
        Some("SMT_BATTLE_CANT_USE_ITEM_THIS_STATUS")
    } else if let Some(refusal) = inventory::use_refusal(visit, catalog.items.wearers(item)) {
        Some(refusal)
    } else {
        match contents(&catalog, visit, item) {
            BoxContents::Known { .. } => None,
            BoxContents::Nothing => Some("SMT_BATTLE_USE_ITEM_DISABLE_CLASS"),
            BoxContents::Unknown => Some("SMT_CANT_USE_ITEM_NOW"),
        }
    };
    let mut frames = Vec::new();
    if let Some(older) = older {
        frames.push(cancelled(visit, CONTRACT, older.id)?);
    }
    if let Some(refusal) = refusal {
        frames.extend(system_message(refusal, &[])?);
    } else if at_once {
        frames.extend(open_at_once(db, catalog, visit, item, instance).await?);
    } else if holds(db, visit.character().Id, item, instance).await? {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        visit.contracts.boxes = Some(BoxWindow { id, item, instance });
        frames.extend(opened(visit, CONTRACT, id)?);
        frames.push(S_GACHA_START {}.encode()?);
    }
    Ok(Some(frames))
}

/// Whether the bag has `item`, as the `instance` if one is named.
pub(super) async fn holds(
    db: Database,
    owner: i32,
    item: u32,
    instance: Option<i64>,
) -> io::Result<bool> {
    with_database(db, move |store| {
        let bag = store.items(owner, Container::Inventory);
        let bag = bag.map_err(io::Error::other)?;
        Ok(bag.iter().any(|held| {
            held.template == item && instance.is_none_or(|instance| instance == held.db_id)
        }))
    })
    .await
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let closed = match code {
        opcode::C_GACHA_TRY => {
            let id = C_GACHA_TRY::decode(packet)?.ContractId;
            let window = visit.contracts.boxes.filter(|window| window.id == id);
            return match window {
                Some(window) => open_in_window(db, catalog, visit, window).await.map(Some),
                None => Ok(Some(Vec::new())),
            };
        }
        opcode::C_GACHA_CANCEL => C_GACHA_CANCEL::decode(packet)?.ContractId,
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            request.Id
        }
        _ => return Ok(None),
    };
    match visit.contracts.boxes {
        Some(window) if window.id == closed => close(visit, closed).map(Some),
        _ => Ok(Some(Vec::new())),
    }
}

fn close(visit: &mut Visit, id: i32) -> io::Result<Vec<Vec<u8>>> {
    visit.contracts.boxes = None;
    Ok(vec![cancelled(visit, CONTRACT, id)?])
}

/// Opens one box: `None` when nobody may open it any more.
async fn open(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &Visit,
    (item, instance): (u32, Option<i64>),
    by_mail: bool,
) -> io::Result<Option<(Haul, OpenedBox)>> {
    let BoxContents::Known { fixed, draws } = contents(catalog, visit, item) else {
        return Ok(None);
    };
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let haul = Haul::new(&fixed, &draws, &mut rng);
    let goods = haul.goods();
    let outcomes = outcomes(&fixed, &draws);
    let known = catalog.item_box(item);
    let keys = known.map_or_else(Vec::new, |known| known.keys.clone());
    let owner = visit.character().Id;
    let opened = with_database(db, move |store| {
        let [sender, title, body] = letter(item);
        let letter = NewParcel {
            sender: &sender,
            title: &title,
            body: &body,
            money: 0,
            item_id: 0,
            item_amount: 0,
        };
        let letter = by_mail.then_some((&letter, MOST_MAILS));
        store
            .open_box(owner, (item, instance), &keys, &goods, &outcomes, letter)
            .map_err(io::Error::other)
    })
    .await?;
    Ok(Some((haul, opened)))
}

async fn open_in_window(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    window: BoxWindow,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 {
        return close(visit, window.id);
    }
    if on_offer(&catalog, visit, window.item) {
        let mut frames = system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[])?;
        frames.extend(close(visit, window.id)?);
        return Ok(frames);
    }
    let used = (window.item, window.instance);
    let (haul, by_mail) = match open(db.clone(), &catalog, visit, used, true).await? {
        Some((haul, OpenedBox::Opened(by_mail))) => (haul, by_mail),
        other => {
            let known = catalog.item_box(window.item);
            let missing = match other {
                Some((_, OpenedBox::Missing)) => Some(window.item),
                Some((_, OpenedBox::NoKey)) => known.and_then(|known| known.keys.first().copied()),
                _ => None,
            };
            let mut frames = match missing {
                Some(item) => {
                    let name = format!("@item:{item}");
                    system_message("SMT_GACHA_NO_MORE_ITEM_SHORT", &[("ItemName", &name)])?
                }
                None if matches!(other, Some((_, OpenedBox::Full))) => {
                    system_message("SMT_CANNOT_CONVERT_EVENT_SEED", &[])?
                }
                None => system_message("SMT_CANT_USE_ITEM_NOW", &[])?,
            };
            frames.extend(close(visit, window.id)?);
            return Ok(frames);
        }
    };
    visit
        .achievement_events
        .push(crate::achievements::Event::ItemUsed(window.item));
    // The client counts the boxes that are left when the result comes, so the bag goes first.
    let mut frames = used_up(db.clone(), catalog, visit, window.item).await?;
    let mut entries = haul.goods().into_iter().zip(&by_mail);
    let entry = |((item, amount), &by_mail): ((u32, u32), &bool)| BoxGoodEntry {
        ItemId: item as i32,
        Amount: amount as i32,
        ByMail: by_mail,
        ..Default::default()
    };
    let fixed: Vec<_> = entries.by_ref().take(haul.fixed.len()).map(entry).collect();
    let drawn = entries.next().map(entry).unwrap_or_default();
    let result = OpenedBoxEntry {
        Fixed: fixed,
        ItemId: drawn.ItemId,
        Amount: drawn.Amount,
        ByMail: drawn.ByMail,
        ..Default::default()
    };
    frames.push(
        S_GACHA_END {
            Results: vec![result],
        }
        .encode()?,
    );
    if by_mail.contains(&true) {
        frames.push(super::mail::counters(db, visit.character().Id).await?);
    }
    Ok(frames)
}

/// Opens a box without a window. It needs room for whatever may come out of it.
async fn open_at_once(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Vec<Vec<u8>>> {
    let haul = match open(db.clone(), &catalog, visit, (item, instance), false).await? {
        Some((haul, OpenedBox::Opened(_))) => haul,
        Some((_, OpenedBox::Full)) => return system_message("SMT_CANNOT_CONVERT_EVENT_SEED", &[]),
        _ => return Ok(Vec::new()),
    };
    let mut frames = Vec::new();
    let motion = catalog.items.link_skill(item);
    if let Some(motion) = motion.and_then(|skill| u32::try_from(skill).ok()) {
        frames.extend(crate::combat::play_item_skill(visit, motion)?);
    }
    frames.extend(scrolls::used(&catalog, visit, item)?);
    frames.extend(used_up(db, catalog, visit, item).await?);
    let name = format!("@item:{item}");
    frames.extend(match haul.goods()[..] {
        [(good, amount)] => system_message(
            "SMT_CONVERT_EVENT_SEED_SUCCESS",
            &[
                ("ItemName", &name),
                ("ItemName1", &format!("@item:{good}")),
                ("ItemCount", &amount.to_string()),
            ],
        )?,
        _ => system_message("SMT_CONVERT_EVENT_SEED_SUCCESS_SET", &[("ItemName", &name)])?,
    });
    Ok(frames)
}

/// The bag after a box was opened, and the quests its use counts for.
pub(super) async fn used_up(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = inventory::initial(db.clone(), catalog.clone(), visit).await?;
    frames.extend(
        crate::quests::credit_objectives(db, catalog, visit, move |_, task| {
            task.condition_item_credits(item)
        })
        .await?,
    );
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draws() -> Vec<BoxDraw> {
        let draw = |chance, goods| BoxDraw { chance, goods };
        vec![
            draw(0.5, vec![(1, 1, 1)]),
            draw(0.3, vec![(2, 2, 2), (3, 1, 1)]),
            draw(0.199, vec![(4, 3, 5)]),
        ]
    }

    #[test]
    fn a_roll_falls_on_a_draw_by_its_chance() {
        let draws = draws();
        let item = |roll| draw(&draws, roll).unwrap().goods[0].0;
        assert_eq!([0.0, 0.49, 0.51, 0.79, 0.81].map(item), [1, 1, 2, 2, 4]);
        // The chances add up to 0.999, and the last roll still gives something.
        assert_eq!(item(0.999_999), 4);
        assert_eq!(draw(&[], 0.5), None);
    }

    #[test]
    fn every_draw_counts_at_its_most() {
        let all = outcomes(&[(9, 1, 2)], &draws());
        let sets = [
            vec![(9, 2), (1, 1)],
            vec![(9, 2), (2, 2), (3, 1)],
            vec![(9, 2), (4, 5)],
        ];
        assert_eq!(all, sets);
        assert_eq!(outcomes(&[(9, 1, 2)], &[]), [vec![(9, 2)]]);
    }

    #[test]
    fn draws_come_as_often_as_they_should() {
        let (draws, mut rng) = (draws(), SplitMix(7));
        let mut counts = [0; 5];
        for _ in 0..20_000 {
            let haul = Haul::new(&[(9, 2, 2)], &draws, &mut rng);
            assert_eq!(haul.fixed, [(9, 2)]);
            let (item, amount) = haul.drawn[0];
            counts[item as usize] += 1;
            // A set comes as a whole, and a range includes both ends.
            match item {
                2 => assert_eq!(haul.drawn, [(2, 2), (3, 1)]),
                4 => assert!((3..=5).contains(&amount)),
                _ => assert_eq!(haul.drawn.len(), 1),
            }
        }
        for (item, share) in [(1, 0.5), (2, 0.3), (4, 0.2)] {
            let seen = f64::from(counts[item]) / 20_000.0;
            assert!((seen - share).abs() < 0.01, "{item}: {seen}");
        }
    }

    #[test]
    fn the_window_takes_every_box_of_its_kind() {
        let window = BoxWindow {
            id: 1,
            item: 5,
            instance: Some(7),
        };
        assert!(window.takes(StackRef::new(7, 5)) && window.takes(StackRef::new(8, 5)));
        assert!(!window.takes(StackRef::new(9, 6)));
    }
}
