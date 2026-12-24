// SPDX-License-Identifier: AGPL-3.0-only
//! Fishing. The player turns on bait, uses a rod, holds the button and casts. After a while a
//! fish bites, which costs one bait. The player then plays the client's minigame, or waits longer
//! and gets the fish without it.
//!
//! The client only says how far it casts, when it plays and whether it has won. Where the bait
//! lands, when a fish bites and what it is are decided here. A catch is drawn once the bait is
//! gone, so nobody can look at it and try again for nothing.

use std::{io, sync::Arc, time::Duration};

use tera_assets::{
    FishingCatch, FishingRod, constant, effects::PassivityEffectType, fishing_area, fishing_draws,
    fishing_least_games, fishing_rod,
};
use tera_database::{Container, Landed, NewParcel};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, sysmsg, wire::Packet};
use tokio::time::Instant;

use crate::{
    damage::{Roll, SplitMix},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Effects of abnormalities that matter here. That of [`BAIT`] is an item, the others multiply.
const AUTOMATIC_WAIT: u32 = 359;
const BITE_WAIT: u32 = 360;
const MINIGAME_LEVEL: u32 = 361;
const BAIT: u32 = 362;
/// Steps the client can hold the button for.
const MOST_CHARGE: i32 = 3;
/// Slots that have to be free before a cast.
const FREE_SLOTS: usize = 3;
/// How far a player may turn on the spot before it counts as walking away (an emulator choice).
const STANDS_STILL: f32 = 30.0;
/// A minigame may end this much later than its time, for the way to the client and back (an
/// emulator choice).
const GAME_GRACE: Duration = Duration::from_secs(5);
/// Mails of the system that may wait in the mailbox before no more come (an emulator choice).
const MOST_MAILS: u32 = 100;

fn seconds(name: &str) -> Duration {
    Duration::from_secs_f64(constant(name))
}

/// What bites, and what the client shows with it.
#[derive(Clone, Copy)]
struct Bite {
    catch: &'static FishingCatch,
    effect: i32,
}

enum Stage {
    /// The player holds the button.
    Charging,
    /// The bait lies in the water of these rewards.
    Waiting { bites: Instant, reward: u32 },
    /// A fish has bitten and is caught at this time, unless the player plays.
    Bitten { caught: Instant, reward: u32 },
    Playing {
        since: Instant,
        /// The shortest time a game of this level can be won in.
        least: Duration,
        bite: Bite,
    },
}

struct Session {
    /// The rod as item and instance.
    item: u32,
    instance: i64,
    rod: FishingRod,
    /// Where the player stands.
    place: [f32; 3],
    /// The abnormality of the bait on the hook, from the cast on. What bites is drawn with it,
    /// whatever the player turns on meanwhile.
    bait: Option<u32>,
    /// Whether that was the last of it.
    used_up: bool,
    stage: Stage,
}

/// What a visit is fishing.
#[derive(Default)]
pub struct Fishing(Option<Session>);

impl Fishing {
    pub fn in_progress(&self) -> bool {
        self.0.is_some()
    }

    /// When something happens by itself.
    pub fn deadline(&self) -> Option<Instant> {
        match self.0.as_ref()?.stage {
            Stage::Charging => None,
            Stage::Waiting { bites, .. } => Some(bites),
            Stage::Bitten { caught, .. } => Some(caught),
            Stage::Playing { since, .. } => Some(since + seconds("fishing_game_sec") + GAME_GRACE),
        }
    }
}

/// The values the running abnormalities have for `effect`.
fn values(catalog: &RuntimeCatalog, active: &[u32], effect: u32) -> Vec<f64> {
    let all = active
        .iter()
        .flat_map(|&id| catalog.abnormality_tooltip_values(id));
    let of = all.filter(|value| value.effect_type == effect);
    of.map(|value| f64::from(value.value)).collect()
}

fn active(visit: &Visit) -> Vec<u32> {
    let running = visit.active_abnormalities().into_iter();
    running.map(|(id, _)| id).collect()
}

/// The abnormalities that count for a fish: those running now, but of all bait only the one on
/// the hook.
fn counting(catalog: &RuntimeCatalog, visit: &Visit) -> Vec<u32> {
    let mut all = active(visit);
    all.retain(|&id| values(catalog, &[id], BAIT).is_empty());
    let session = visit.fishing.0.as_ref();
    all.extend(session.and_then(|session| session.bait));
    all
}

/// Whether `item` is bait.
pub(crate) fn is_bait(catalog: &RuntimeCatalog, item: u32) -> bool {
    bait_abnormality(catalog, item).is_some()
}

/// The abnormality of the bait that is turned on.
fn bait_on(catalog: &RuntimeCatalog, visit: &Visit) -> Option<u32> {
    let mut running = active(visit).into_iter();
    running.find(|&id| !values(catalog, &[id], BAIT).is_empty())
}

/// The bait that is turned on.
fn bait(catalog: &RuntimeCatalog, visit: &Visit) -> Option<u32> {
    let baits = values(catalog, &active(visit), BAIT);
    baits.first().map(|&item| item as u32)
}

/// The abnormality that the bait `item` turns on, if it is bait.
fn bait_abnormality(catalog: &RuntimeCatalog, item: u32) -> Option<u32> {
    let effect = catalog.items.use_effect(item)?;
    let mut given = effect.abnormalities.iter().copied();
    given.find(|&id| values(catalog, &[id], BAIT) == [f64::from(item)])
}

/// Whether something keeps the player from fishing: it is dead, fights, rides or works at
/// something else.
fn is_hindered(visit: &Visit) -> bool {
    visit.vitals().hp <= 0
        || visit.combat.in_combat()
        || visit.combat.active_skill_id().is_some()
        || visit.reacting().is_some()
        || visit.airborne()
        || visit.mount_id != 0
        || visit.gathering.in_progress()
        || visit.contracts.any_open()
        || visit.contracts.pending_recipe.is_some()
        || is_busy_with_others(visit)
}

/// Whether the player trades or duels.
fn is_busy_with_others(visit: &Visit) -> bool {
    let (me, online) = (visit.character().Id, visit.online().lock());
    let player = online.players.get(&me);
    online.is_trading(me)
        || online.bound_by_group_duel(me)
        || player.is_some_and(|player| player.duel.is_some())
}

/// One of `all` by its weight.
fn weighted<'a, T>(
    all: &[&'a T],
    weight: impl Fn(&T) -> u32,
    rng: &mut impl Roll,
) -> Option<&'a T> {
    let total: u32 = all.iter().map(|one| weight(one)).sum();
    let mut left = rng.unit() * f64::from(total);
    let found = all.iter().find(|one| {
        left -= f64::from(weight(one));
        left < 0.0
    });
    found.or(all.last()).copied()
}

/// Draws what bites on `rod`. The first draw that comes up decides, then one of the grades the
/// rod may catch, or any if the draw has none of them.
fn draw(
    reward: u32,
    rod: FishingRod,
    active: &[u32],
    by_hand: bool,
    rng: &mut impl Roll,
) -> Option<Bite> {
    let bonuses = active
        .iter()
        .flat_map(|&id| tera_assets::fishing_bonuses(id));
    let bonuses: Vec<_> = bonuses.collect();
    let draws = fishing_draws(reward)
        .iter()
        .filter(|draw| by_hand || !draw.by_hand);
    for draw in draws {
        let mine = bonuses.iter().filter(|bonus| bonus.draw == draw.id);
        let chance = mine.fold(draw.chance, |chance, bonus| {
            if bonus.multiplies {
                chance * bonus.value
            } else {
                chance + bonus.value
            }
        });
        if rng.unit() >= chance {
            continue;
        }
        let fits = |grade: &&_| -> bool {
            let grade: &tera_assets::FishingGrade = grade;
            (rod.least..=rod.most).contains(&grade.grade)
        };
        let mut grades: Vec<_> = draw.grades.iter().filter(fits).collect();
        if grades.is_empty() {
            grades = draw.grades.iter().collect();
        }
        let grade = weighted(&grades, |grade| grade.weight, rng)?;
        let catches: Vec<_> = grade.catches.iter().collect();
        return Some(Bite {
            catch: weighted(&catches, |catch| catch.weight, rng)?,
            effect: grade.effect,
        });
    }
    None
}

fn dice() -> SplitMix {
    SplitMix(getrandom::u64().unwrap_or_default())
}

/// Turns bait on or off; `None` when `item` is none. It costs nothing until a fish bites.
pub(crate) async fn use_bait(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(abnormality) = bait_abnormality(&catalog, item) else {
        return Ok(None);
    };
    if visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    let owner = visit.character().Id;
    let held = with_database(db.clone(), move |store| {
        let bag = store.items(owner, Container::Inventory);
        let bag = bag.map_err(io::Error::other)?;
        Ok(bag.iter().any(|held| held.template == item))
    });
    if !held.await? {
        return Ok(Some(Vec::new()));
    }
    let was_on = active(visit).contains(&abnormality);
    let mut frames = end_bait(&catalog, visit)?;
    if was_on {
        return Ok(Some(frames));
    }
    let duration = catalog.abnormality_duration(abnormality);
    frames.extend(visit.apply_abnormality(abnormality, duration.unwrap_or_default())?);
    let credit = crate::quests::credit_objectives(db, catalog, visit, move |_, task| {
        task.condition_item_credits(item)
    });
    frames.extend(credit.await?);
    Ok(Some(frames))
}

fn end_bait(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    visit.end_abnormalities(|id| !values(catalog, &[id], BAIT).is_empty())
}

/// Uses the rod `item`; `None` when it is none.
pub(crate) async fn use_rod(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(rod) = fishing_rod(item) else {
        return Ok(None);
    };
    let charging = |fishing: &Fishing| {
        let stage = fishing.0.as_ref().map(|session| &session.stage);
        matches!(stage, None | Some(Stage::Charging))
    };
    if !charging(&visit.fishing) {
        return Ok(Some(Vec::new()));
    }
    visit.fishing.0 = None;
    if is_hindered(visit) {
        return system_message("SMT_BATTLE_CANT_USE_ITEM_THIS_STATUS", &[]).map(Some);
    }
    let owner = visit.character().Id;
    let bag = with_database(db.clone(), move |store| {
        store
            .items(owner, Container::Inventory)
            .map_err(io::Error::other)
    });
    let mut bag = bag.await?.into_iter().filter(|held| held.template == item);
    let held = bag.find(|held| instance.is_none_or(|id| id == held.db_id));
    let Some(instance) = held.map(|held| held.db_id) else {
        return Ok(Some(Vec::new()));
    };
    if let Some(refusal) = unprepared(db, catalog, visit, (item, instance)).await? {
        return system_message(refusal, &[]).map(Some);
    }
    visit.fishing.0 = Some(Session {
        item,
        instance,
        rod,
        place: visit.location().1,
        bait: None,
        used_up: false,
        stage: Stage::Charging,
    });
    let charge = S_START_FISHING_CHARGE {
        Started: true,
        Rod: item,
    };
    Ok(Some(vec![charge.encode()?]))
}

/// What the player lacks to cast this rod, in the client's words.
async fn unprepared(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    rod: (u32, i64),
) -> io::Result<Option<&'static str>> {
    const NO_BAIT: &str = "SMT_CANNOT_FISHING_NON_BAIT";
    let Some(bait) = bait(catalog, visit).filter(|&bait| crate::item_sections::allows(visit, bait))
    else {
        return Ok(Some(NO_BAIT));
    };
    let owner = visit.character().Id;
    let tackle = with_database(db, move |store| {
        let tackle = store.fishing_tackle(owner, rod, bait, FREE_SLOTS);
        tackle.map_err(io::Error::other)
    })
    .await?;
    Ok(if !tackle.rod {
        Some("SMT_CANT_USE_ITEM_NOW")
    } else if !tackle.bait {
        Some(NO_BAIT)
    } else if !tackle.room {
        Some("SMT_CANNOT_FISHING_FULL_INVEN")
    } else {
        None
    })
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    match code {
        opcode::C_CAST_FISHING_ROD => {
            cast(db, &catalog, visit, C_CAST_FISHING_ROD::decode(packet)?).await
        }
        opcode::C_START_FISHING_MINIGAME => play(&catalog, visit),
        opcode::C_END_FISHING_MINIGAME => {
            let won = C_END_FISHING_MINIGAME::decode(packet)?.Won;
            finish(db, catalog, visit, won).await
        }
        opcode::C_STOP_FISHING => stop(visit),
        _ => Ok(Vec::new()),
    }
}

/// Where the bait lands after the button was held for `charge` steps.
fn landing([x, y, z]: [f32; 3], heading: i16, charge: i32) -> [f32; 3] {
    let away = constant("fishing_cast_step") as f32 * (charge + 1) as f32;
    let angle = f32::from(heading) * (std::f32::consts::PI / 32_768.0);
    [x + angle.cos() * away, y + angle.sin() * away, z]
}

async fn cast(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    request: C_CAST_FISHING_ROD,
) -> io::Result<Vec<Vec<u8>>> {
    let charged = visit.fishing.0.take_if(|session| {
        matches!(session.stage, Stage::Charging)
            && (session.item, session.instance as u64) == (request.Rod, request.DbId)
    });
    let Some(mut session) = charged else {
        return Ok(Vec::new());
    };
    let (zone, place) = visit.location();
    let charge = request.Charge.clamp(0, MOST_CHARGE);
    let mut bait = landing(place, visit.heading(), charge);
    let area = fishing_area(zone, bait);
    let refusal = if is_hindered(visit) || visit.moving() {
        Some("SMT_BATTLE_CANT_USE_ITEM_THIS_STATUS")
    } else if let Some(area) = area {
        bait[2] = area.floor;
        unprepared(db, catalog, visit, (session.item, session.instance)).await?
    } else {
        Some("SMT_CANNOT_FISHING_NON_AREA")
    };
    let answer = S_CAST_FISHING_ROD {
        GameId: visit.game_id(),
        Cast: refusal.is_none(),
        X: bait[0],
        Y: bait[1],
        Z: bait[2],
        Rod: session.item,
    }
    .encode()?;
    let (Some(area), None) = (area, refusal) else {
        let mut frames = vec![answer];
        frames.extend(system_message(refusal.unwrap_or_default(), &[])?);
        return Ok(frames);
    };
    let lasts = catalog.abnormality_duration(session.rod.abnormality);
    let mut frames = visit.apply_abnormality(
        session.rod.abnormality,
        lasts.unwrap_or(u64::from(u32::MAX)),
    )?;
    let spread = constant("fishing_bite_spread_sec");
    let wait = constant("fishing_bite_sec") + (dice().unit() * 2.0 - 1.0) * spread;
    let faster: f64 = values(catalog, &active(visit), BITE_WAIT).iter().product();
    let faster = faster * visit.passive_share(PassivityEffectType::BiteTime);
    session.place = place;
    session.bait = bait_on(catalog, visit);
    session.stage = Stage::Waiting {
        bites: Instant::now() + Duration::from_secs_f64((wait * faster).max(0.0)),
        reward: area.reward,
    };
    visit.fishing.0 = Some(session);
    visit.tell_viewers(&answer);
    frames.push(answer);
    frames.extend(system_message("SMT_FISHING_BITE_WAIT", &[])?);
    Ok(frames)
}

/// The player plays for the fish that has bitten.
fn play(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let running = counting(catalog, visit);
    let user = visit.game_id();
    let Some(session) = &mut visit.fishing.0 else {
        return Ok(Vec::new());
    };
    let Stage::Bitten { reward, .. } = session.stage else {
        return Ok(Vec::new());
    };
    let Some(bite) = draw(reward, session.rod, &running, true, &mut dice()) else {
        return Ok(Vec::new());
    };
    let easier: f64 = values(catalog, &running, MINIGAME_LEVEL).iter().product();
    let games = fishing_least_games();
    let level = (f64::from(bite.catch.minigame_level) * easier) as usize;
    let level = level.min(games.len() - 1);
    session.stage = Stage::Playing {
        since: Instant::now(),
        least: Duration::from_millis(games[level]),
        bite,
    };
    let game = S_START_FISHING_MINIGAME {
        Rod: session.item,
        GameId: user,
        Level: level as i32,
        Script: bite.catch.script,
        Shape: bite.catch.shape,
    }
    .encode()?;
    visit.tell_viewers(&game);
    Ok(vec![game])
}

/// The minigame is over. A win that came too fast cannot be one.
async fn finish(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    won: bool,
) -> io::Result<Vec<Vec<u8>>> {
    let stage = visit.fishing.0.as_ref().map(|session| &session.stage);
    let Some(&Stage::Playing { since, least, bite }) = stage else {
        return Ok(Vec::new());
    };
    if !won {
        fail(visit)
    } else if since.elapsed() < least {
        stop(visit)
    } else {
        land(db, catalog, visit, bite).await
    }
}

/// Lets a fish bite or be caught when its time has come.
pub async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let now = Instant::now();
    if visit.fishing.deadline().is_none_or(|at| at > now) {
        return Ok(Vec::new());
    }
    let running = counting(&catalog, visit);
    let Some(session) = &visit.fishing.0 else {
        return Ok(Vec::new());
    };
    match session.stage {
        Stage::Charging => Ok(Vec::new()),
        Stage::Waiting { reward, .. } => bite(db, catalog, visit, reward).await,
        Stage::Bitten { reward, .. } => {
            match draw(reward, session.rod, &running, false, &mut dice()) {
                Some(bite) => land(db, catalog, visit, bite).await,
                None => fail(visit),
            }
        }
        Stage::Playing { .. } => fail(visit),
    }
}

async fn bite(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    reward: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let bait = bait(&catalog, visit);
    let (Some(session), Some(bait)) = (&visit.fishing.0, bait) else {
        return stop(visit);
    };
    // Other bait than hangs on the hook.
    if session.bait != bait_on(&catalog, visit) {
        return stop(visit);
    }
    let (owner, item, rod) = (
        visit.character().Id,
        session.item,
        (session.item, session.instance),
    );
    let taken = with_database(db.clone(), move |store| {
        store.take_bait(owner, rod, bait).map_err(io::Error::other)
    });
    let Some(more) = taken.await? else {
        return stop(visit);
    };
    let shorter = values(&catalog, &active(visit), AUTOMATIC_WAIT);
    let shorter: f64 = shorter.iter().map(|value| 1.0 - value).sum();
    let share = visit.passive_share(PassivityEffectType::AutomaticFishingTime);
    let wait = seconds("fishing_automatic_sec").mul_f64((1.0 - shorter).max(0.0) * share);
    if let Some(session) = &mut visit.fishing.0 {
        session.used_up = !more;
        session.stage = Stage::Bitten {
            caught: Instant::now() + wait,
            reward,
        };
    }
    let bitten = S_FISHING_BITE {
        Rod: item,
        GameId: visit.game_id(),
        WaitMs: wait.as_millis() as i64,
    }
    .encode()?;
    visit.tell_viewers(&bitten);
    let mut frames = inventory::initial(db, catalog, visit).await?;
    frames.push(bitten);
    Ok(frames)
}

/// The mail for a catch that finds no room in the bag, in the client's own words.
fn letter() -> [String; 3] {
    [
        sysmsg::format("SMT_FIELD_EVENT_CLEAR_REWARD_PARCEL_SENDER", &[]),
        sysmsg::format("SMT_FISHING_RESULT_SUCCESS", &[]),
        sysmsg::format("SMT_CANNOT_FISHING_FULL_INVEN", &[]),
    ]
}

/// The fish is out of the water.
async fn land(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    bite: Bite,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(session) = &visit.fishing.0 else {
        return Ok(Vec::new());
    };
    let (owner, item, rod) = (
        visit.character().Id,
        session.item,
        (session.item, session.instance),
    );
    let mut rng = dice();
    let some = |&(item, least, most): &(u32, u32, u32)| {
        (
            item,
            Roll::between(&mut rng, least as i32, most as i32) as u32,
        )
    };
    let goods: Vec<(u32, u32)> = bite.catch.items.iter().map(some).collect();
    let given = goods.clone();
    let landed = with_database(db.clone(), move |store| {
        let before = inventory::bag_snapshot(store, owner)?;
        let [sender, title, body] = letter();
        let letter = NewParcel {
            sender: &sender,
            title: &title,
            body: &body,
            money: 0,
            item_id: 0,
            item_amount: 0,
        };
        let landed = store.land_catch(owner, rod, &given, (&letter, MOST_MAILS));
        let landed = landed.map_err(io::Error::other)?;
        let after = inventory::bag_snapshot(store, owner)?;
        Ok((landed, inventory::changed_slots(&before, &after)))
    });
    let (by_mail, slots) = match landed.await? {
        (Landed::Landed(by_mail), slots) => (by_mail, slots),
        (Landed::NoRod, _) => return stop(visit),
        // Neither bag nor mailbox take it. The bait is gone, and the player hears why.
        (Landed::Full, _) => {
            let mut frames = system_message("SMT_CANNOT_FISHING_FULL_INVEN", &[])?;
            frames.extend(fail(visit)?);
            return Ok(frames);
        }
    };
    let deed = tera_assets::GuildDeed::Fish;
    crate::handlers::guild::quests::deed(db.clone(), visit.online(), &catalog, vec![owner], deed)
        .await?;
    let caught = S_FISHING_CATCH {
        Rod: item,
        GameId: visit.game_id(),
        Effect: bite.effect,
    }
    .encode()?;
    visit.tell_viewers(&caught);
    let mut frames = vec![caught];
    frames.extend(system_message("SMT_FISHING_RESULT_SUCCESS", &[])?);
    let name = visit.character().Name.clone();
    for &(good, amount) in &goods {
        frames.push(crate::combat::loot::loot_item_popup(
            &catalog,
            &name,
            good,
            amount as i32,
        )?);
    }
    if bite.catch.announced
        && let Some(&(fish, amount)) = goods.first()
    {
        let news = system_message(
            "SMT_FISHING_REWARD",
            &[
                ("UserName", &name),
                ("ItemName", &format!("@item:{fish}")),
                ("ItemCount", &amount.to_string()),
            ],
        )?;
        for frame in &news {
            visit.broadcast_space_except(frame);
        }
        frames.extend(news);
    }
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    frames.extend(inventory::changed_slot_frame(slots)?);
    if by_mail.contains(&true) {
        frames.push(super::mail::counters(db.clone(), owner).await?);
    }
    frames.extend(clear(visit)?);
    let factor = tera_assets::fishing_experience(visit.character().Level);
    let rate = constant("fishing_experience_rate");
    let experience = (bite.catch.experience as f64 * factor * rate) as i64;
    let source = ("fishing", visit.location().0 as u16, i64::from(goods[0].0));
    let earned =
        crate::progression::earn(db.clone(), catalog.clone(), visit, source, experience).await?;
    frames.extend(earned);
    let credit =
        crate::quests::credit_objectives(db, catalog, visit, |_, task| task.fish_credits());
    frames.extend(credit.await?);
    Ok(frames)
}

/// The fish got away.
fn fail(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(session) = &visit.fishing.0 else {
        return Ok(Vec::new());
    };
    let failed = S_FISHING_CATCH_FAIL {
        Rod: session.item,
        GameId: visit.game_id(),
    }
    .encode()?;
    visit.tell_viewers(&failed);
    let mut frames = vec![failed];
    frames.extend(system_message("SMT_FISHING_RESULT_FAIL", &[])?);
    frames.extend(clear(visit)?);
    Ok(frames)
}

/// Fishing ends without a result: the player wants it, or something came between.
pub(crate) fn stop(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if !visit.fishing.in_progress() {
        return Ok(Vec::new());
    }
    let stopped = S_FISHING_STOP {
        GameId: visit.game_id(),
    }
    .encode()?;
    visit.tell_viewers(&stopped);
    let mut frames = vec![stopped];
    frames.extend(system_message("SMT_FISHING_RESULT_CANCLE", &[])?);
    frames.extend(clear(visit)?);
    Ok(frames)
}

/// Puts the rod away, and turns off the bait if that was the last of it.
fn clear(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(session) = visit.fishing.0.take() else {
        return Ok(Vec::new());
    };
    let used_up = session.bait.filter(|_| session.used_up);
    visit.end_abnormalities(|id| id == session.rod.abnormality || Some(id) == used_up)
}

/// Ends fishing once something else has begun or the player has moved. Asked for after everything
/// that happens to a player.
pub(crate) fn settle(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(session) = &visit.fishing.0 else {
        return Ok(Vec::new());
    };
    let moved = crate::npcs::dist_sq_2d(visit.location().1, session.place);
    if moved <= STANDS_STILL * STANDS_STILL && !is_hindered(visit) {
        return Ok(Vec::new());
    }
    stop(visit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SWAMP: u32 = 6_101;

    fn rod(least: u32, most: u32) -> FishingRod {
        FishingRod {
            least,
            most,
            abnormality: 0,
        }
    }

    /// The first items of ten thousand draws, and how often each came.
    fn catches(
        rod: FishingRod,
        active: &[u32],
        by_hand: bool,
    ) -> std::collections::HashMap<u32, u32> {
        let (mut rng, mut counts) = (SplitMix(5), std::collections::HashMap::new());
        for _ in 0..10_000 {
            let bite = draw(SWAMP, rod, active, by_hand, &mut rng).unwrap();
            *counts.entry(bite.catch.items[0].0).or_default() += 1;
        }
        counts
    }

    #[test]
    fn a_rod_catches_its_grades_and_with_luck_one_above() {
        // Grades 0 to 2 of the swamp, a card now and then, and nothing else.
        let old = catches(rod(0, 1), &[], false);
        let fish = [206_401, 206_403, 206_405];
        let cards: u32 = old
            .iter()
            .filter(|(id, _)| **id >= 330_000)
            .map(|(_, n)| n)
            .sum();
        assert!((60..150).contains(&cards), "{cards}");
        let known = |id: &u32| fish.contains(id) || *id >= 330_000;
        assert!(old.keys().all(known), "{old:?}");
        assert!(old[&206_401] > old[&206_403] && old[&206_403] > old[&206_405]);
        // Bait II adds 20% to the 10% of a lucky draw.
        let lucky = catches(rod(0, 1), &[70_272], false);
        let share = f64::from(lucky[&206_405]) / f64::from(old[&206_405]);
        assert!((2.5..3.5).contains(&share), "{share}");
    }

    #[test]
    fn the_big_ones_bite_only_for_those_who_play() {
        const GOLDEN_SHARK: u32 = 206_501;
        assert!(!catches(rod(0, 1), &[], false).contains_key(&GOLDEN_SHARK));
        let played = catches(rod(0, 1), &[], true)[&GOLDEN_SHARK];
        assert!((60..150).contains(&played), "{played}");
        // The golden rod adds 50%.
        let golden = catches(rod(5, 6), &[77_000], true)[&GOLDEN_SHARK];
        assert!((4_800..5_300).contains(&golden), "{golden}");
    }

    #[test]
    fn the_bait_of_a_quest_brings_its_fish_and_only_where_that_lives() {
        const LURE: u32 = 70_289;
        const MUSHFISH: u32 = 206_835;
        assert!(!catches(rod(0, 1), &[], true).contains_key(&MUSHFISH));
        for by_hand in [true, false] {
            let lured = catches(rod(0, 1), &[LURE], by_hand);
            assert_eq!(lured, [(MUSHFISH, 10_000)].into());
        }
        // The bait for another water does nothing here.
        assert!(catches(rod(0, 1), &[70_290], false).len() > 1);
    }

    #[test]
    fn the_bait_lands_where_the_player_looks() {
        let near = |place: [f32; 3], wanted: [f32; 3]| {
            let off = place.iter().zip(wanted).map(|(a, b)| (a - b).abs());
            assert!(off.fold(0.0, f32::max) < 0.1, "{place:?}");
        };
        near(landing([10.0, 20.0, 5.0], 0, 0), [210.0, 20.0, 5.0]);
        near(landing([10.0, 20.0, 5.0], 16_384, 2), [10.0, 620.0, 5.0]);
    }
}
