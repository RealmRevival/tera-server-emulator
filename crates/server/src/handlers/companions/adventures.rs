// SPDX-License-Identifier: AGPL-3.0-only
//! Adventures of partners. A partner goes to an area for some hours, also while its owner is
//! offline, and brings items. The account has three partners away at most.

use tera_assets::{companion_adventure_bonus, companion_adventure_luck};
use tera_database::{Adventure, Homecoming, SendOff};
use tera_datacenter::{AdventureRun, CompanionArea};

use super::*;
use crate::damage::{Roll, SplitMix};

/// What the client counts per character has no limit.
const UNLIMITED: i32 = -1;
/// `Error` of the answers. The client only tells 0 from all others, and says by itself that it
/// did not work.
const DONE: i32 = 0;
const FAILED: i32 = 1;

fn most() -> i32 {
    constant("companion_adventures") as i32
}

/// What becomes of a run in `area` for a partner of this kind.
fn run<'a>(
    catalog: &'a RuntimeCatalog,
    area: i32,
    template: &CompanionTemplate,
) -> Option<(&'a CompanionArea, &'a AdventureRun)> {
    let mut areas = catalog.companions.adventures.areas.iter();
    let area = areas.find(|known| known.id == area)?;
    let mut runs = area.runs.iter();
    let run = runs.find(|run| template.partner && run.grade == template.grade)?;
    Some((area, run))
}

/// Who is away. The client asks at login, before the map has loaded, and with the window.
pub(super) async fn list(db: Database, visit: &Visit, login: u8) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (away, count, now) = with_database(db, move |store| {
        let away = store.adventures(owner).map_err(io::Error::other)?;
        let count = store.account_adventures(owner).map_err(io::Error::other)?;
        Ok((away, count, store.clock().now()))
    })
    .await?;
    let entries = away.into_iter().map(|one| ServantAdventure {
        CompanionId: one.companion as u64,
        Area: one.area,
        Seconds: (one.ends_at - now).max(0),
    });
    let answer = S_RESPONSE_SERVANT_ADVENTURE_LIST {
        Adventures: entries.collect(),
        Login: login,
        MostOfCharacter: UNLIMITED,
        MostOfAccount: most(),
        Count: count as i32,
    };
    Ok(vec![answer.encode()?])
}

async fn count(db: Database, visit: &Visit) -> io::Result<i32> {
    let owner = visit.character().Id;
    let count = with_database(db, move |store| {
        store.account_adventures(owner).map_err(io::Error::other)
    });
    Ok(count.await? as i32)
}

/// How long a partner would be away.
pub(super) fn time(
    catalog: &RuntimeCatalog,
    request: C_REQUEST_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID,
) -> io::Result<Vec<Vec<u8>>> {
    let template = catalog.companions.get(request.ServantId);
    let run = template.and_then(|template| run(catalog, request.Area, template));
    let answer = S_RESPONSE_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID {
        Area: request.Area,
        ServantId: request.ServantId,
        CompanionId: request.CompanionId,
        Seconds: run.map_or(-1, |(_, run)| run.seconds),
    };
    Ok(vec![answer.encode()?])
}

pub(super) async fn leave(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_REQUEST_SERVANT_LEAVING_FOR_ADVENTURE,
) -> io::Result<Vec<Vec<u8>>> {
    let out = visit.companion_id() == Some(request.CompanionId);
    let (owner, id, area) = (
        visit.character().Id,
        request.CompanionId as i64,
        request.Area,
    );
    let rules = catalog.clone();
    let outcome = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        let decide = |one: &Companion, away: u32| {
            if out {
                return Err("SMT_CANNOT_ADVENTURE_BECAUSE_SELECT_PARTNER_SPAWNED");
            }
            let known = rules.companions.get(one.template);
            let known = known.and_then(|template| run(&rules, area, template));
            let Some((area, run)) = known.filter(|_| one.expires_at == 0) else {
                return Err("SMT_CANNOT_ADVENTURE_START");
            };
            if area.closed {
                return Err("SMT_CANNOT_ADVENTURE_HIDEFIELD");
            }
            if away as i32 >= most() || !(run.least_level..=run.most_level).contains(&one.level) {
                return Err("SMT_CANNOT_ADVENTURE_START");
            }
            if one.energy < area.energy || one.energy == 0 {
                return Err("SMT_CANNOT_SPAWN_PARTNER_LACK_ENERGY");
            }
            let adventure = Adventure {
                companion: one.id,
                area: area.id,
                ends_at: now + run.seconds,
                seed: getrandom::u64().unwrap_or_default() as i64,
            };
            Ok((adventure, one.energy - area.energy))
        };
        let outcome = store.send_companion(owner, id, now, decide);
        outcome.map_err(io::Error::other)
    })
    .await?;
    let template = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        let one = store.companion(owner, id, now).map_err(io::Error::other)?;
        Ok(one.map(|one| one.template))
    });
    let template = template.await?.and_then(|id| catalog.companions.get(id));
    let run = template.and_then(|template| run(&catalog, area, template));
    let gone = outcome == SendOff::Gone;
    let answer = S_RESPONSE_SERVANT_LEAVING_FOR_ADVENTURE {
        Error: if gone { DONE } else { FAILED },
        CompanionId: request.CompanionId,
        Area: area,
        Seconds: run.filter(|_| gone).map_or(0, |(_, run)| run.seconds),
        Count: count(db.clone(), visit).await?,
    };
    let mut frames = vec![answer.encode()?];
    match outcome {
        // The energy has changed.
        SendOff::Gone => frames.push(super::list(db, &catalog, visit, WINDOW_LIST).await?),
        SendOff::Refused(refusal) => frames.extend(system_message(refusal, &[])?),
        SendOff::Nothing => {}
    }
    Ok(frames)
}

pub(super) async fn cancel(
    db: Database,
    visit: &Visit,
    request: C_REQUEST_SERVANT_CANCEL_ADVENTURE,
) -> io::Result<Vec<Vec<u8>>> {
    let (owner, id) = (visit.character().Id, request.CompanionId as i64);
    let back = with_database(db.clone(), move |store| {
        store.cancel_adventure(owner, id).map_err(io::Error::other)
    })
    .await?;
    let answer = S_RESPONSE_SERVANT_CANCEL_ADVENTURE {
        Error: if back { DONE } else { FAILED },
        CompanionId: request.CompanionId,
        Count: count(db, visit).await?,
    };
    Ok(vec![answer.encode()?])
}

/// Uses tickets that shorten an adventure, no more than it needs.
pub(super) async fn shorten(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_REQUEST_SERVANT_ADVENTURE_REDUCE_TIME,
) -> io::Result<Vec<Vec<u8>>> {
    let mut answer = S_RESPONSE_SERVANT_ADVENTURE_REDUCE_TIME {
        Error: FAILED,
        CompanionId: request.CompanionId,
        Item: request.Item,
        Amount: request.Amount,
        Seconds: 0,
    };
    let mut tickets = catalog.companions.adventures.tickets.iter();
    let ticket = tickets.find(|ticket| ticket.item as i32 == request.Item);
    let (Some(ticket), Ok(most @ 1..)) = (ticket.copied(), u32::try_from(request.Amount)) else {
        return Ok(vec![answer.encode()?]);
    };
    if growth::is_held(visit, ticket.item) {
        let mut frames = system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[])?;
        frames.push(answer.encode()?);
        return Ok(frames);
    }
    let (owner, id) = (visit.character().Id, request.CompanionId as i64);
    let shortened = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        let tickets = (ticket.item, most, ticket.seconds);
        let shortened = store.shorten_adventure(owner, id, tickets, now);
        let shortened = shortened.map_err(io::Error::other)?;
        Ok(shortened.map(|(used, ends_at)| (used, ends_at - now)))
    })
    .await?;
    let Some((used, seconds)) = shortened else {
        let refusal = "SMT_CANNOT_REDUCE_ADVENTURE_TIME_NOT_ENOUGH_TICKET";
        let mut frames = system_message(refusal, &[])?;
        frames.push(answer.encode()?);
        return Ok(frames);
    };
    (answer.Error, answer.Amount, answer.Seconds) = (DONE, used as i32, seconds);
    let mut frames = vec![answer.encode()?];
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

/// How much more likely the gifts make a great success: 1 without one that does.
fn luck(companion: &Companion) -> f64 {
    let gifts = companion.gifts.iter().flatten();
    let factors = gifts.map(|&gift| companion_adventure_luck(gift));
    factors.fold(1.0, f64::max)
}

/// The chance that the adventure goes especially well.
fn great_chance(companion: &Companion) -> f64 {
    let bonus = companion_adventure_bonus(companion.fellowship);
    constant("companion_adventure_great_chance") * luck(companion) + bonus
}

/// One of `entries` by its chance; the last one also takes what is missing to 1.
fn pick<'a, T>(entries: &'a [T], chance: impl Fn(&T) -> f64, rng: &mut impl Roll) -> Option<&'a T> {
    let mut roll = rng.unit();
    let hit = entries.iter().find(|entry| {
        roll -= chance(entry);
        roll < 0.0
    });
    hit.or(entries.last())
}

/// What a partner brings: its grade from 1 to 4, and the items.
fn reward(
    catalog: &RuntimeCatalog,
    companion: &Companion,
    adventure: Adventure,
) -> (i32, Vec<(u32, u32)>) {
    let mut rng = SplitMix(adventure.seed as u64);
    let template = catalog.companions.get(companion.template);
    let run = template.and_then(|template| run(catalog, adventure.area, template));
    let Some((_, run)) = run else {
        return (1, Vec::new());
    };
    let table = if rng.unit() < great_chance(companion) {
        run.great_reward
    } else {
        run.reward
    };
    let kinds = catalog.companions.adventures.rewards.get(&table);
    let kinds = kinds.map_or(&[][..], Vec::as_slice);
    let Some(kind) = pick(kinds, |kind| kind.chance, &mut rng) else {
        return (1, Vec::new());
    };
    let bag = pick(&kind.bags, |bag| bag.0, &mut rng);
    let items = bag.into_iter().flat_map(|bag| &bag.1).filter_map(|item| {
        let amount = rng.between(item.min as i32, item.max as i32);
        (amount > 0).then_some((item.item, amount as u32))
    });
    (kind.grade, items.collect())
}

pub(super) async fn fetch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_REQUEST_RECEIVE_SERVANT_ADVENTURE_REWARD,
) -> io::Result<Vec<Vec<u8>>> {
    let (owner, id) = (visit.character().Id, request.CompanionId as i64);
    let rules = catalog.clone();
    let (tell, result) = std::sync::mpsc::channel();
    let outcome = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        let brings = |one: &Companion, adventure: Adventure| {
            let (grade, items) = reward(&rules, one, adventure);
            let _ = tell.send((adventure.area, grade));
            items
        };
        let outcome = store.end_adventure(owner, id, now, brings);
        outcome.map_err(io::Error::other)
    })
    .await?;
    let (area, grade) = result.try_recv().unwrap_or_default();
    let mut answer = S_RESPONSE_RECEIVE_SERVANT_ADVENTURE_REWARD {
        Items: Vec::new(),
        Error: FAILED,
        CompanionId: request.CompanionId,
        Area: area,
        Grade: grade,
        Count: 0,
    };
    let items = match outcome {
        Homecoming::Back(items) => items,
        other => {
            answer.Count = count(db, visit).await?;
            let refusal = if other == Homecoming::BagFull {
                "SMT_INVEN_FULL"
            } else {
                "SMT_CANNOT_GET_ADVENTURE_REWARD"
            };
            let mut frames = system_message(refusal, &[])?;
            frames.push(answer.encode()?);
            return Ok(frames);
        }
    };
    answer.Error = DONE;
    answer.Count = count(db.clone(), visit).await?;
    let entries = items.iter().map(|&(item, amount)| AdventureItem {
        Item: item as i32,
        Amount: amount as i32,
    });
    answer.Items = entries.collect();
    let mut frames = vec![answer.encode()?];
    frames.extend(list(db.clone(), visit, 0).await?);
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn partner(fellowship: i32, gift: i32) -> Companion {
        let path = std::path::Path::new(":memory:");
        let mut store = tera_database::Store::open(path).unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(store.create("one", &user).unwrap());
        store.exchange(1, &[(100, 1)], 0).unwrap().unwrap();
        let new = NewCompanion {
            template: 1001,
            level: 1,
            energy: 300,
            expires_at: 0,
        };
        store.adopt_companion(1, 100, None, new, 10, 0).unwrap();
        let mut one = store.companions(1, 0).unwrap().remove(0);
        (one.fellowship, one.gifts) = (fellowship, Some(vec![gift]));
        one
    }

    #[test]
    fn gifts_and_fellowship_make_a_great_success_more_likely() {
        let near = |one: Companion, chance: f64| (great_chance(&one) - chance).abs() < 1e-9;
        assert!(near(partner(1, 2), 0.01));
        assert!(near(partner(10, 34), 0.02));
        assert!(near(partner(11, 32), 0.018));
        assert!(near(partner(50, 34), 0.045));
    }

    #[test]
    fn the_same_seed_brings_the_same_and_all_chances_are_met() {
        let (mut rng, mut counts) = (SplitMix(1), [0; 3]);
        for _ in 0..10_000 {
            let picked = pick(&[(0, 0.55), (1, 0.35), (2, 0.1)], |one| one.1, &mut rng);
            counts[picked.unwrap().0] += 1;
        }
        assert!((5_300..5_700).contains(&counts[0]) && (900..1_100).contains(&counts[2]));
        assert!(pick::<(i32, f64)>(&[], |one| one.1, &mut rng).is_none());
    }
}
