// SPDX-License-Identifier: AGPL-3.0-only
//! Dungeon entry rules (`services/dungeons.tsv`): a character below the dungeon's level or item
//! level, out of its daily entries or with too few adventure coins is sent out again;
//! otherwise the client hears `S_ENTER_DUNGEON`. Whoever leaves goes back to where it entered
//! through the matching window, otherwise to the dungeon's exit.
//!
//! A run is paid once: its price in coins and an entry of the day, together. In most dungeons
//! that happens when the first fight begins, in some on entry
//! (`services/dungeons_paid_on_entry.tsv`). It belongs to one copy of the dungeon
//! (`party/copies.rs`): as long as that is kept, the player may come and go, also with a relog,
//! and another copy is another run. Killing a dungeon's
//! `ClearCondition` NPC (`services/dungeon_clears.tsv`) clears it for every credited player.
//! Neither that NPC nor what a Vanguard request asks for comes back in the same copy
//! (`npcs/events/clears.rs`), so one payment pays for each of them once. In a party every member
//! has a run of its own.
//!
//! The dungeon window lists the entries left (`S_DUNGEON_COOL_TIME_LIST`), which start over each
//! UTC day, and the profile window the clears (`S_DUNGEON_CLEAR_COUNT_LIST`).

pub(crate) mod bonus;

use std::io;

use tera_assets::effects::AbnormalityEffectType;
use tera_database::{Clock, Place, RunBar, RunStep, RunTerms};
use tera_datacenter::{QuestNpc, RuntimeCatalog};
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    handlers::coins,
    party::CopyKind,
    persistence::{Database, with_database},
    services::safe_village,
    social::system_message,
    world::Visit,
};

/// "You can't enter the dungeon at the moment."
const LEVEL_REFUSED: &str = "SMT_CANT_ENTER_TO_RESTRICTED_DUNGEON";
/// What a player reads for whom a dungeon has no place.
const FULL: &str = "SMT_ENTER_FAILED_REASON_UNIONPARTY_MEMBER_OVER";

/// The day whose entries count, by the clock of the store: days since 1970, in UTC.
pub(crate) fn today(clock: &Clock) -> i64 {
    clock.now().div_euclid(86_400)
}

/// The run a player is on in the dungeon it is in, as far as its session needs to know.
#[derive(Default)]
pub struct DungeonRun {
    /// The dungeon, or 0 outside of any, and which copy of it.
    zone: i32,
    copy: u64,
    /// When the player came to this run.
    since: Option<Instant>,
    paid: bool,
    cleared: bool,
    /// The kill being credited clears the run.
    clears: bool,
    /// The player could not pay and is on its way out: nothing counts for it any more.
    refused: bool,
}

impl DungeonRun {
    fn take(&mut self, step: &RunStep) {
        (self.paid, self.cleared) = (step.run.paid, step.run.cleared);
    }

    /// Whether something has to be paid before anything else counts.
    fn is_due(&self) -> bool {
        self.zone != 0 && !self.paid
    }
}

/// What a run in the dungeon `zone` takes from a player, `free` when an Infinity Coin or the like
/// pays the coins; `None` where runs are not counted.
pub(crate) fn terms(
    catalog: &RuntimeCatalog,
    clock: &Clock,
    (zone, copy): (i32, u64),
    free: bool,
) -> Option<RunTerms> {
    let rule = tera_assets::dungeon_rule(zone);
    let coins = catalog.adventure_coins.price(zone);
    let mut clears = tera_assets::dungeon_clears().iter();
    if rule.is_none() && coins == 0 && !clears.any(|clear| clear.continent_id == zone) {
        return None;
    }
    Some(RunTerms {
        continent: zone,
        copy,
        day: today(clock),
        daily_limit: rule.map_or(0, |rule| rule.daily_limit),
        coins: if free { 0 } else { coins },
        on_entry: tera_assets::pays_on_entry(zone),
    })
}

fn terms_for(catalog: &RuntimeCatalog, visit: &Visit, place: (i32, u64)) -> Option<RunTerms> {
    let free = visit.carries(AbnormalityEffectType::FreeDungeonEntry);
    terms(catalog, &visit.clock, place, free)
}

/// What to tell a player who cannot begin a run.
fn told(bar: RunBar) -> io::Result<Vec<Vec<u8>>> {
    match bar {
        RunBar::NoEntries => system_message("SMT_CANT_ENTER_DUNGEON_COUNT_LIMIT", &[]),
        RunBar::LacksCoins => Ok(vec![S_PLAYER_LACK_OF_ACTPOINT {}.encode()?]),
    }
}

/// What to tell a player whose level or gear is not enough for the dungeon `zone`.
fn too_low(visit: &Visit, zone: i32) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(rule) = tera_assets::dungeon_rule(zone) else {
        return Ok(None);
    };
    let (reason, parameter, least) = if visit.character().Level < rule.min_level {
        (
            "SMT_ENTER_FAILED_REASON_LEVEL_OVER",
            "level",
            rule.min_level,
        )
    } else if visit.item_level() < rule.min_item_level as f32 {
        let reason = "SMT_ENTER_FAILED_REASON_ITEMLEVEL_OVER";
        (reason, "itemLevel", rule.min_item_level)
    } else {
        return Ok(None);
    };
    system_message(reason, &[(parameter, &least.to_string())]).map(Some)
}

/// What to tell the player when it could neither begin a run in the dungeon `zone` nor go on with
/// one, in the copy it would come to.
pub(crate) async fn refusal(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    zone: i32,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if zone == visit.location().0 {
        return Ok(None);
    }
    if let Some(reason) = visit.raid_refusal(zone) {
        return system_message(reason, &[]).map(Some);
    }
    // Whoever has been matched is asked with its party.
    let copy = visit.copy_in(zone);
    let matched = copy.is_some_and(|(copy, _)| copy.kind == CopyKind::Matched);
    if !matched && let Some(told) = too_low(visit, zone)? {
        return Ok(Some(told));
    }
    if visit.finds_full(zone) {
        return system_message(FULL, &[]).map(Some);
    }
    let owner = visit.character().Id;
    let Some(terms) = terms_for(catalog, visit, (zone, visit.run_key(zone))) else {
        return Ok(None);
    };
    let bar = with_database(db, move |store| {
        store.run_bar(owner, &terms).map_err(io::Error::other)
    })
    .await?;
    bar.map(told).transpose()
}

/// Brings a player who has come to another continent, or into the world, onto its run there. A
/// reconnect inside a dungeon goes on with the run, if there is one.
pub async fn on_arrival(
    db: Database,
    catalog: std::sync::Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let zone = visit.location().0;
    let owner = visit.character().Id;
    let before = std::mem::take(&mut visit.dungeon_run).zone;
    // A move within the dungeon is no arrival.
    let arrived = visit.arrived_by_travel && before != zone;
    // A GM who looks after somebody needs no level and pays nothing.
    if visit.is_guest_here() {
        if tera_assets::dungeon_place(zone).is_none() {
            return Ok(Vec::new());
        }
        let arrival = S_ENTER_DUNGEON {
            Id: zone as u32,
            ..Default::default()
        };
        return arrived.then(|| arrival.encode()).into_iter().collect();
    }
    if let Some(frames) = crate::handlers::matching::battlegrounds::arrive(visit)? {
        return Ok(frames);
    }
    let matched = visit.copy_in(zone);
    let matched = matched.filter(|(copy, _)| copy.kind == CopyKind::Matched);
    if matched.is_none() {
        let back = with_database(db.clone(), move |store| {
            let back = store.leave_dungeon(owner, zone, None);
            back.map_err(io::Error::other)
        })
        .await?;
        // Its party has let go of it while the client was loading.
        if let Some((zone, xyz, heading)) = back {
            return visit.teleport_to(zone, xyz, heading);
        }
    }
    // The same for one with no way back stored. Nothing is paid for a dungeon it is put out of.
    if visit.is_stranger_here() {
        return leave(db, visit).await;
    }
    if let Some((_, been)) = matched {
        // "Enter now" has looked at this already, a portal has not.
        let dungeon = catalog.dungeon_matching.dungeon(zone);
        let (level, item_level) = (visit.character().Level, visit.item_level());
        if !been && !dungeon.is_none_or(|dungeon| dungeon.fits(level, item_level)) {
            return refuse(db, visit, system_message(LEVEL_REFUSED, &[])?).await;
        }
    } else if let Some(reason) = visit.raid_refusal(zone).filter(|_| arrived) {
        return refuse(db, visit, system_message(reason, &[])?).await;
    } else if arrived && let Some(told) = too_low(visit, zone)? {
        return refuse(db, visit, told).await;
    }
    if arrived && visit.finds_full(zone) {
        return refuse(db, visit, system_message(FULL, &[])?).await;
    }
    let copy = visit.run_key(zone);
    let frames = enter(db, &catalog, visit, copy).await?;
    if !visit.dungeon_run.refused {
        visit.note_run_entry();
    }
    Ok(frames)
}

/// Before the world loads for a player who logs in: one whose copy of a dungeon has ended since
/// begins outside of it (an emulator choice). The monsters of a new one would stand around it.
pub async fn before_login(db: Database, visit: &mut Visit) -> io::Result<()> {
    if !visit.lacks_copy() {
        return Ok(());
    }
    let (dungeon, owner) = (visit.location().0, visit.character().Id);
    if tera_assets::dungeon_place(dungeon).is_none() || exit_of(dungeon).0 == dungeon {
        return visit.place_here();
    }
    let (zone, xyz, heading) = move_out(db, owner, dungeon).await?;
    visit.begin_at(zone, xyz, heading);
    Ok(())
}

/// Puts the player onto its run in the dungeon it stands in: **the one place that lets anybody
/// into a dungeon**, whatever way it came. `copy` is that of
/// [`crate::party::Directory::run_key`].
pub(crate) async fn enter(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    copy: u64,
) -> io::Result<Vec<Vec<u8>>> {
    let (zone, owner) = (visit.location().0, visit.character().Id);
    let arrival = S_ENTER_DUNGEON {
        Id: zone as u32,
        ..Default::default()
    };
    let Some(terms) = terms_for(catalog, visit, (zone, copy)) else {
        // Nothing to pay and nothing to clear, but a matched party has come there all the same.
        return if copy != 0 && visit.arrived_by_travel {
            Ok(vec![arrival.encode()?])
        } else {
            Ok(Vec::new())
        };
    };
    let entered = with_database(db.clone(), move |store| {
        store.enter_run(owner, &terms).map_err(io::Error::other)
    })
    .await?;
    visit.dungeon_run = DungeonRun {
        zone,
        copy,
        since: Some(Instant::now()),
        ..Default::default()
    };
    let step = match entered {
        Ok(step) => step,
        Err(bar) => return refuse(db, visit, told(bar)?).await,
    };
    visit.dungeon_run.take(&step);
    if step.run.paid {
        visit.note_paid(copy, has_cost(&terms, &step));
    }
    if step.run.cleared {
        visit.note_cleared(copy);
    }
    let mut frames = Vec::new();
    let announced = copy != 0 || tera_assets::dungeon_rule(zone).is_some() || terms.coins > 0;
    if visit.arrived_by_travel && announced {
        frames.push(arrival.encode()?);
    }
    if let Some(held) = step.paid {
        frames.extend(engaged(visit, &terms, held)?);
    }
    Ok(frames)
}

/// Whether the run has just taken coins or an entry of the day.
fn has_cost(terms: &RunTerms, step: &tera_database::RunStep) -> bool {
    step.paid.is_some() && costs(terms)
}

fn costs(terms: &RunTerms) -> bool {
    terms.coins > 0 || terms.daily_limit > 0
}

/// Shows what the run took.
fn engaged(
    visit: &mut Visit,
    terms: &RunTerms,
    held: tera_database::Coins,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if terms.coins > 0 {
        frames.push(coins::changed(visit, held)?);
    }
    if terms.coins > 0 || terms.daily_limit > 0 {
        let name = format!("@dungeon:{}", terms.continent);
        let name = [("DungeonName", name.as_str())];
        frames.extend(system_message(
            "SMT_GRANT_DUNGEON_COOLTIME_AND_COUNT",
            &name,
        )?);
    }
    Ok(frames)
}

/// Pays what the player owes for its run. False when it cannot: then it leaves the dungeon.
async fn pay(
    db: &Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<(Vec<Vec<u8>>, bool)> {
    let (run, owner) = (&visit.dungeon_run, visit.character().Id);
    let Some(terms) = terms_for(catalog, visit, (run.zone, run.copy)) else {
        return Ok((Vec::new(), true));
    };
    let paid = with_database(db.clone(), move |store| {
        store.pay_run(owner, &terms).map_err(io::Error::other)
    })
    .await?;
    Ok(match paid {
        Ok(step) => {
            visit.dungeon_run.take(&step);
            visit.note_paid(terms.copy, has_cost(&terms, &step));
            let frames = match step.paid {
                Some(held) => engaged(visit, &terms, held)?,
                None => Vec::new(),
            };
            (frames, true)
        }
        Err(bar) => (refuse(db.clone(), visit, told(bar)?).await?, false),
    })
}

/// Pays the run once a fight has begun in it. A stance that the player brought along is none.
pub(crate) async fn settle(
    db: &Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let run = &visit.dungeon_run;
    let fights = || run.since.is_some_and(|since| visit.has_fought_since(since));
    if run.refused || !run.is_due() || !visit.entered() || !fights() {
        return Ok(Vec::new());
    }
    // Nobody pays for a dungeon it is about to be led out of.
    if visit.is_stranger_here() {
        return Ok(Vec::new());
    }
    Ok(pay(db, catalog, visit).await?.0)
}

/// Before a kill counts for the player: pays the run it belongs to, if that is still to do, also
/// for a member of the party who did not fight. False when the kill counts for nothing.
pub(crate) async fn before_kill(
    db: &Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    share: &crate::online::KillShare,
    npc: QuestNpc,
) -> io::Result<(Vec<Vec<u8>>, bool)> {
    let run = &visit.dungeon_run;
    if run.refused {
        return Ok((Vec::new(), false));
    }
    if run.zone == 0 || run.zone != visit.location().0 {
        return Ok((Vec::new(), true));
    }
    // It pays only quests, so it begins no run for those who have not fought. They get their
    // credit where a run costs nothing.
    if share.encore && !share.struck && run.is_due() {
        let terms = terms_for(catalog, visit, (run.zone, run.copy));
        return Ok((Vec::new(), !terms.is_some_and(|terms| costs(&terms))));
    }
    let clear = tera_assets::dungeon_clear(run.zone, npc.hunting_zone_id, npc.template_id);
    let (frames, paid) = match run.is_due() {
        true if visit.is_stranger_here() => (Vec::new(), false),
        true => pay(db, catalog, visit).await?,
        false => (Vec::new(), true),
    };
    let run = &mut visit.dungeon_run;
    // The first one has cleared it, whoever was there.
    run.clears = paid && !run.cleared && clear.is_some() && !share.encore;
    Ok((frames, paid))
}

/// Takes the player out of the dungeon, after telling it the reason. What else it has just
/// killed there counts for nothing.
async fn refuse(
    db: Database,
    visit: &mut Visit,
    mut frames: Vec<Vec<u8>>,
) -> io::Result<Vec<Vec<u8>>> {
    visit.dungeon_run.refused = true;
    frames.extend(leave(db, visit).await?);
    Ok(frames)
}

/// Where the way out of `dungeon` leads: its exit, or the safe village when that is not known.
pub(crate) fn exit_of(dungeon: i32) -> Place {
    let exit = tera_assets::dungeon_place(dungeon).and_then(|place| place.exit);
    exit.unwrap_or_else(|| {
        let (zone, xyz) = safe_village();
        (zone, xyz, 0)
    })
}

/// Moves a character out of `dungeon`: back to where it entered through the matching window,
/// otherwise to the exit.
async fn move_out(db: Database, owner: i32, dungeon: i32) -> io::Result<Place> {
    let exit = exit_of(dungeon);
    let place = with_database(db, move |store| {
        let place = store.leave_dungeon(owner, dungeon, Some(exit));
        place.map_err(io::Error::other)
    })
    .await?;
    Ok(place.unwrap_or(exit))
}

/// Takes the player out of the dungeon it is in.
pub async fn leave(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let (owner, dungeon) = (visit.character().Id, visit.location().0);
    let (zone, xyz, heading) = move_out(db, owner, dungeon).await?;
    visit.teleport_to(zone, xyz, heading)
}

/// Does what follows when a player has left a party: nobody stays in the dungeon of a matched
/// party it is not in, the dead until they are alive again, and who left one too early is a
/// dropout for a while.
pub async fn settle_party_leave(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if !visit.entered() || !visit.left_party {
        return Ok(Vec::new());
    }
    let mut frames = visit.label_dropout()?;
    let inside = visit.in_party_dungeon();
    if inside && visit.vitals().hp <= 0 {
        return Ok(frames);
    }
    visit.left_party = false;
    if inside {
        frames.extend(leave(db, visit).await?);
    }
    Ok(frames)
}

/// The dungeon window: daily entries left for every dungeon with a limit.
pub async fn cooldowns(db: Database, visit: &Visit) -> io::Result<Vec<u8>> {
    S_DUNGEON_COOL_TIME_LIST {
        Dungeons: entries_left(db, visit).await?,
        Battlegrounds: Vec::new(),
    }
    .encode()
}

/// Entries `visit`'s character has left today in every known dungeon (-1 without a limit).
pub async fn entries_left(db: Database, visit: &Visit) -> io::Result<Vec<DungeonCooldown>> {
    let owner = visit.character().Id;
    let day = today(&visit.clock);
    let used = with_database(db, move |store| {
        store.dungeon_entries(owner, day).map_err(io::Error::other)
    })
    .await?;
    Ok(tera_assets::dungeon_rules()
        .iter()
        .map(|rule| {
            let spent = used
                .iter()
                .find(|(continent, _)| *continent == rule.continent_id)
                .map_or(0, |(_, entries)| *entries);
            DungeonCooldown {
                Id: rule.continent_id as u32,
                EntriesDay: if rule.daily_limit == 0 {
                    -1
                } else {
                    rule.daily_limit.saturating_sub(spent).min(i16::MAX as u32) as i16
                },
                ..Default::default()
            }
        })
        .collect())
}

/// Clears the run the player is on when [`before_kill`] has found that this kill does: the
/// character's clears of the dungeon go up, once per run.
pub async fn on_kill(
    db: Database,
    catalog: &RuntimeCatalog,
    npcs: &crate::npcs::WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if !std::mem::take(&mut visit.dungeon_run.clears) {
        return Ok(Vec::new());
    }
    visit.dungeon_run.cleared = true;
    visit.cleared_run()?;
    let (owner, zone, copy) = (
        visit.character().Id,
        visit.dungeon_run.zone,
        visit.dungeon_run.copy,
    );
    visit.note_cleared(copy);
    let ace = super::ace::finish(npcs, visit);
    let pay = ace.as_ref().and_then(|ace| ace.pay(catalog));
    let (_, paid) = with_database(db.clone(), move |store| {
        store
            .clear_dungeon(owner, zone, copy, pay)
            .map_err(io::Error::other)
    })
    .await?;
    let mut frames = vec![cleared_message()?];
    if let (Some(ace), Some(paid)) = (ace, &paid) {
        frames.extend(ace.show(catalog, visit, paid)?);
    }
    frames.extend(super::rankings::on_clear(db, npcs, visit, zone).await?);
    Ok(frames)
}

/// What players read when their dungeon is cleared: that it is, and how to reset it. The client
/// has this text for one dungeon, but it names none.
fn cleared_message() -> io::Result<Vec<u8>> {
    S_DUNGEON_EVENT_MESSAGE {
        Message: "@dungeon:3032300".to_owned(),
        Type: 71,
        Chat: false,
        Channel: 0,
    }
    .encode()
}

/// `C_DUNGEON_CLEAR_COUNT_LIST`: the clears of the named online player for every dungeon with
/// a clear condition; `Rookie` marks the ones cleared less than ten times.
pub async fn clear_counts(db: Database, visit: &Visit, name: &str) -> io::Result<Vec<Vec<u8>>> {
    let Some(player) = crate::online::find_player(visit.online(), name.trim()) else {
        return Ok(Vec::new());
    };
    let owner = player.id;
    let clears = with_database(db, move |store| {
        store.dungeon_clears(owner).map_err(io::Error::other)
    })
    .await?;
    let mut continents: Vec<i32> = tera_assets::dungeon_clears()
        .iter()
        .map(|clear| clear.continent_id)
        .collect();
    continents.dedup();
    let dungeons = continents
        .into_iter()
        .map(|continent| {
            let count = clears
                .iter()
                .find(|(id, _)| *id == continent)
                .map_or(0, |(_, count)| *count);
            DungeonClearCount {
                Id: continent,
                Clears: count.min(i32::MAX as u32) as i32,
                Rookie: bonus::is_rookie(count),
            }
        })
        .collect();
    Ok(vec![
        S_DUNGEON_CLEAR_COUNT_LIST {
            Dungeons: dungeons,
            PlayerId: owner as u32,
        }
        .encode()?,
    ])
}
