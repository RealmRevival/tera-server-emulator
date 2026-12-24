// SPDX-License-Identifier: AGPL-3.0-only
//! Dungeon entry rules (`services/dungeons.tsv`): a character below the dungeon's level or item
//! level, out of its daily entries or with too few adventure coins is sent out again;
//! otherwise the client hears `S_ENTER_DUNGEON`. Whoever leaves goes back to where it entered
//! through the matching window, otherwise to the dungeon's exit.
//!
//! A run is paid once: its price in coins and an entry of the day, together. In most dungeons
//! that happens when the first fight begins, in some on entry
//! (`services/dungeons_paid_on_entry.tsv`). A run goes on after a relog and for some minutes
//! outside ([`tera_database::Store::enter_run`]), and three hours at most. Killing a dungeon's
//! `ClearCondition` NPC (`services/dungeon_clears.tsv`) clears it for every credited player.
//! That NPC, and whatever a Vanguard request asks for, counts once in a run: whoever stays and
//! kills it again pays for another run. A matched party has a copy of the dungeon, and each
//! member one run in it, which goes on however often the member goes out and back in.
//!
//! The dungeon window lists the entries left (`S_DUNGEON_COOL_TIME_LIST`), which start over each
//! UTC day, and the profile window the clears (`S_DUNGEON_CLEAR_COUNT_LIST`).

use std::{io, time::Duration};

use tera_assets::effects::AbnormalityEffectType;
use tera_database::{Clock, Place, RunBar, RunKill, RunStep, RunTerms};
use tera_datacenter::{QuestNpc, RuntimeCatalog};
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    handlers::coins,
    npcs::{Admission, CLOSES_SOON, WorldNpcs, WorldSpace},
    persistence::{Database, with_database},
    services::safe_village,
    social::{system_chat, system_message},
    world::Visit,
};

/// "You can't enter the dungeon at the moment."
const LEVEL_REFUSED: &str = "SMT_CANT_ENTER_TO_RESTRICTED_DUNGEON";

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
    /// When the player came to this run, or the time of the last one ended.
    since: Option<Instant>,
    /// When the payment runs out; `None` before the first fight.
    ends: Option<Instant>,
    cleared: bool,
    /// The kill being credited clears the run.
    clears: bool,
    /// The player could not pay and is on its way out: nothing counts for it any more.
    refused: bool,
}

impl DungeonRun {
    fn take(&mut self, step: &RunStep) {
        let left = step.run.ends_in;
        self.ends = left.map(|left| Instant::now() + Duration::from_secs(left.max(0) as u64));
        self.cleared = step.run.cleared;
    }

    /// Whether something has to be paid before anything else counts.
    fn is_due(&self) -> bool {
        self.zone != 0 && self.ends.is_none_or(|ends| Instant::now() >= ends)
    }
}

/// What a run in the dungeon `zone` takes from a player, `free` when an Infinity Coin or the like
/// pays the coins; `None` where runs are not counted. `copy` is 0 for the dungeon that everybody
/// shares.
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
    let seconds = |name| tera_assets::constant(name) as i64;
    Some(RunTerms {
        continent: zone,
        copy,
        day: today(clock),
        daily_limit: rule.map_or(0, |rule| rule.daily_limit),
        coins: if free { 0 } else { coins },
        on_entry: tera_assets::pays_on_entry(zone),
        keep_s: seconds("dungeon_run_keep_sec"),
        most_s: seconds("dungeon_run_most_sec"),
    })
}

fn terms_for(catalog: &RuntimeCatalog, visit: &Visit, place: (i32, u64)) -> Option<RunTerms> {
    let free = visit.carries(AbnormalityEffectType::FreeDungeonEntry);
    terms(catalog, &visit.clock, place, free)
}

/// What to tell a player who cannot begin a run.
fn told(bar: RunBar) -> io::Result<Vec<Vec<u8>>> {
    match bar {
        RunBar::NoEntries => system_chat("No entries left for this dungeon today."),
        RunBar::LacksCoins => Ok(vec![S_PLAYER_LACK_OF_ACTPOINT {}.encode()?]),
    }
}

/// What to tell the player when it could neither begin a run in the dungeon `zone` nor go on with
/// one, in the copy it would come to.
pub(crate) async fn refusal(
    db: Database,
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &Visit,
    zone: i32,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if zone == visit.location().0 {
        return Ok(None);
    }
    if let Some(reason) = visit.raid_refusal(zone) {
        return system_message(reason, &[]).map(Some);
    }
    let owner = visit.character().Id;
    let (copy, again) = match visit.copy_in(zone) {
        Some((copy, again)) => (copy, Some(again)),
        None => {
            let space = WorldSpace::for_player(&visit.online().lock(), zone, owner);
            match goes_on(npcs.lock().admission(space, owner)) {
                Ok(again) => (0, again),
                Err(closed) => return system_chat(closed).map(Some),
            }
        }
    };
    let Some(terms) = terms_for(catalog, visit, (zone, copy)) else {
        return Ok(None);
    };
    let bar = with_database(db, move |store| {
        store
            .run_bar(owner, &terms, again)
            .map_err(io::Error::other)
    })
    .await?;
    bar.map(told).transpose()
}

/// Whether a player who comes into the shared dungeon goes on with its run, as
/// [`tera_database::Store::enter_run`] takes it, or why it is not let in.
fn goes_on(admission: Admission) -> Result<Option<bool>, &'static str> {
    match admission {
        // A run ends with the dungeon it was in: nobody goes on with it once that has started
        // over.
        Admission::New => Ok(Some(false)),
        Admission::Back | Admission::Uncounted => Ok(None),
        Admission::BackToCleared => Ok(Some(true)),
        Admission::Closed => Err(CLOSED),
    }
}

/// Whether the dungeon has started over while the player, who logged in inside, was loading its
/// map. The monsters would stand around it.
fn came_too_late(admission: Admission, travelled: bool) -> bool {
    !travelled && matches!(admission, Admission::New | Admission::Closed)
}

/// Why nobody new is let into a cleared dungeon.
const CLOSED: &str = "Others have just cleared this dungeon.";

/// Brings a player who has come to another continent, or into the world, onto its run there. A
/// reconnect inside a dungeon goes on with the run, if there is one.
pub async fn on_arrival(
    db: Database,
    catalog: std::sync::Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let zone = visit.location().0;
    let owner = visit.character().Id;
    let before = std::mem::take(&mut visit.dungeon_run).zone;
    if before != 0 && before != zone {
        with_database(db.clone(), move |store| {
            store.leave_run(owner).map_err(io::Error::other)
        })
        .await?;
    }
    if let Some(frames) = crate::handlers::matching::battlegrounds::arrive(visit)? {
        return Ok(frames);
    }
    let matched = visit.copy_in(zone);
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
        // The same for one who came through a portal, with no way back stored.
        if visit.in_party_dungeon() {
            return leave(db, visit).await;
        }
    }
    if let Some((copy, again)) = matched {
        // "Enter now" has looked at this already, a portal has not.
        let fits = catalog
            .dungeon_matching
            .dungeon(zone)
            .is_none_or(|dungeon| dungeon.fits(visit.character().Level, visit.item_level()));
        if !again && !fits {
            return refuse(db, visit, system_message(LEVEL_REFUSED, &[])?).await;
        }
        let frames = enter(db, &catalog, visit, copy, Some(again)).await?;
        if !visit.dungeon_run.refused {
            visit.note_run_entry();
        }
        return Ok(frames);
    }
    // A move within the dungeon is no arrival.
    let arrived = visit.arrived_by_travel && before != zone;
    if let Some(reason) = visit.raid_refusal(zone).filter(|_| arrived) {
        return refuse(db, visit, system_message(reason, &[])?).await;
    }
    if let Some(rule) = tera_assets::dungeon_rule(zone).filter(|_| arrived) {
        let level = visit.character().Level;
        if level < rule.min_level {
            let reason = format!("This dungeon needs level {}.", rule.min_level);
            return refuse(db, visit, system_chat(&reason)?).await;
        }
        if visit.item_level() < rule.min_item_level as f32 {
            let reason = format!("This dungeon needs item level {}.", rule.min_item_level);
            return refuse(db, visit, system_chat(&reason)?).await;
        }
    }
    let admission = npcs.lock().admit(visit.world_space(), owner);
    if came_too_late(admission, visit.arrived_by_travel) && exit_of(zone).0 != zone {
        return leave(db, visit).await;
    }
    let again = match goes_on(admission) {
        Ok(again) => again,
        Err(closed) => {
            let over = npcs
                .lock()
                .starts_over_in(visit.world_space(), tokio::time::Instant::now());
            let quest = waiting_quest(db.clone(), &catalog, owner, zone).await?;
            let told = closed_until(closed, over, quest.as_deref());
            return refuse(db, visit, system_chat(&told)?).await;
        }
    };
    let mut frames = enter(db, &catalog, visit, 0, again).await?;
    if arrived && admission == Admission::BackToCleared {
        frames.extend(system_chat(CLOSES_SOON)?);
    }
    Ok(frames)
}

/// The title of a quest of the player that goes on in the dungeon `zone`.
async fn waiting_quest(
    db: Database,
    catalog: &RuntimeCatalog,
    owner: i32,
    zone: i32,
) -> io::Result<Option<String>> {
    let rows = with_database(db, move |store| {
        store.quest_journal(owner).map_err(io::Error::other)
    })
    .await?;
    let mut active = rows.iter().filter(|row| !row.completed);
    let quest = active.find(|row| tera_assets::quest_dungeons(row.id).contains(&zone));
    Ok(quest.and_then(|row| Some(catalog.quest(row.id)?.title.clone())))
}

/// Why nobody is let into a cleared dungeon, when that ends, and what goes on there then.
fn closed_until(closed: &str, over: Option<Duration>, quest: Option<&str>) -> String {
    let minutes = over.map_or(5, |over| over.as_secs().div_ceil(60).max(1));
    let when = match minutes {
        1 => "a minute".to_owned(),
        minutes => format!("{minutes} minutes"),
    };
    let mut told = format!("{closed} It starts over in about {when}, if nobody fights there.");
    if let Some(quest) = quest {
        told += &format!(" Your quest \"{quest}\" goes on there then.");
    }
    told
}

/// Whether everybody has a copy of its own of the dungeon `zone`.
fn is_private(zone: i32) -> bool {
    tera_assets::dungeon_place(zone).is_some_and(|place| place.private)
}

/// Before the world loads for a player who logs in: one who was inside a dungeon that has started
/// over since, as a private one always has, begins outside of it (an emulator choice). The
/// monsters would stand around it.
pub async fn before_login(db: Database, npcs: &WorldNpcs, visit: &mut Visit) -> io::Result<()> {
    let (space, owner) = (visit.world_space(), visit.character().Id);
    let private = matches!(space, crate::npcs::WorldSpace::Solo(..)) && is_private(space.zone_id());
    if !private && !npcs.lock().is_stranded(space, owner) {
        return Ok(());
    }
    let dungeon = visit.location().0;
    if exit_of(dungeon).0 == dungeon {
        return Ok(());
    }
    let (zone, xyz, heading) = move_out(db.clone(), owner, dungeon).await?;
    // Its run there is left as well: it goes on for a while, but not once it is cleared.
    with_database(db, move |store| {
        store.leave_run(owner).map_err(io::Error::other)
    })
    .await?;
    visit.begin_at(zone, xyz, heading);
    Ok(())
}

/// Puts the player onto its run in the dungeon it stands in: **the one place that lets anybody
/// into a dungeon**, whatever way it came. `copy` is 0 for the dungeon that everybody shares. A
/// party with a copy of its own passes its number and in `again` whether the player has been in
/// it before; without `again` the store knows ([`tera_database::Store::enter_run`]).
pub(crate) async fn enter(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    copy: u64,
    again: Option<bool>,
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
        store
            .enter_run(owner, &terms, again)
            .map_err(io::Error::other)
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

/// Pays what the player owes for its run, and counts `kill` in it. False when it cannot pay:
/// then it leaves the dungeon.
async fn pay(
    db: &Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    kill: Option<RunKill>,
) -> io::Result<(Vec<Vec<u8>>, Option<RunStep>)> {
    let (run, owner) = (&visit.dungeon_run, visit.character().Id);
    let Some(terms) = terms_for(catalog, visit, (run.zone, run.copy)) else {
        return Ok((Vec::new(), Some(RunStep::default())));
    };
    let paid = with_database(db.clone(), move |store| {
        store.pay_run(owner, &terms, kill).map_err(io::Error::other)
    })
    .await?;
    Ok(match paid {
        Ok(step) => {
            visit.dungeon_run.take(&step);
            let frames = match step.paid {
                Some(held) => engaged(visit, &terms, held)?,
                None => Vec::new(),
            };
            (frames, Some(step))
        }
        Err(bar) => (refuse(db.clone(), visit, told(bar)?).await?, None),
    })
}

/// Pays the run once a fight has begun in it. A stance that the player brought along is none.
pub(crate) async fn settle(
    db: &Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let run = &visit.dungeon_run;
    let since = run.since.max(run.ends);
    let fights = || since.is_some_and(|since| visit.has_fought_since(since));
    if run.refused || !run.is_due() || !visit.entered() || !fights() {
        return Ok(Vec::new());
    }
    Ok(pay(db, catalog, visit, None).await?.0)
}

/// Before a kill counts for the player: pays the run it belongs to, if that is still to do, also
/// for a member of the party who did not fight. False when the kill counts for nothing.
pub(crate) async fn before_kill(
    db: &Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    npc: QuestNpc,
) -> io::Result<(Vec<Vec<u8>>, bool)> {
    let run = &visit.dungeon_run;
    if run.refused {
        return Ok((Vec::new(), false));
    }
    if run.zone == 0 || run.zone != visit.location().0 {
        return Ok((Vec::new(), true));
    }
    let clear = tera_assets::dungeon_clear(run.zone, npc.hunting_zone_id, npc.template_id);
    let most = clear
        .map(|clear| clear.kill_count)
        .max(catalog.requested_kills(npc));
    if most.is_none() && !run.is_due() {
        return Ok((Vec::new(), true));
    }
    let kill = most.map(|most| RunKill {
        hunting_zone: npc.hunting_zone_id,
        template: npc.template_id,
        most,
    });
    let (frames, step) = pay(db, catalog, visit, kill).await?;
    let Some(step) = step else {
        return Ok((frames, false));
    };
    let run = &mut visit.dungeon_run;
    run.clears = !run.cleared && clear.is_some_and(|clear| step.kills >= clear.kill_count);
    Ok((frames, true))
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
fn exit_of(dungeon: i32) -> Place {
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
pub async fn on_kill(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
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
    let clears = with_database(db, move |store| {
        store
            .record_dungeon_clear(owner, zone, copy)
            .map_err(io::Error::other)
    })
    .await?;
    system_chat(&format!("Dungeon cleared ({clears} in all)."))
}

/// `C_DUNGEON_CLEAR_COUNT_LIST`: the clears of the named online player for every dungeon with
/// a clear condition; `Rookie` marks the ones never cleared.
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
                Rookie: count == 0,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_goes_on_only_in_the_dungeon_it_was_paid_in() {
        let all = [
            (Admission::Uncounted, Ok(None), false),
            (Admission::New, Ok(Some(false)), true),
            (Admission::Back, Ok(None), false),
            (Admission::BackToCleared, Ok(Some(true)), false),
            (Admission::Closed, Err(CLOSED), true),
        ];
        for (admission, run, late) in all {
            assert_eq!(goes_on(admission), run);
            assert_eq!(came_too_late(admission, false), late, "{admission:?}");
            assert!(!came_too_late(admission, true));
        }
    }

    #[test]
    fn who_is_turned_away_learns_when_the_dungeon_and_its_quest_go_on() {
        let told = closed_until(CLOSED, Some(Duration::from_secs(181)), Some("Visions"));
        assert!(told.contains("in about 4 minutes") && told.contains("\"Visions\" goes on"));
        let told = closed_until(CLOSED, Some(Duration::ZERO), None);
        assert!(told.contains("in about a minute") && !told.contains("quest"));
    }
}
