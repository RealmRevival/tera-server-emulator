// SPDX-License-Identifier: AGPL-3.0-only
//! Vanguard requests ("event matching" in packet names): the window, handing requests out, their
//! progress in the tracker, the report with its pay, and the weekly bonus.
//!
//! A request the character holds is a quest of its journal, so whatever credits quests credits it
//! too, also for party members. The client keeps requests apart from quests: they are never in
//! `S_QUEST_INFO`, and their progress goes out as `S_EVENT_QUEST_SUMMARY`.

mod reputation;

use std::{io, sync::Arc, time::Duration};

use tera_assets::effects::AbnormalityEffectType;
use tera_database::{
    NewParcel, PaidItems, QuestEffects, QuestItemMode, QuestStart, ReputationPay, RequestReport,
    RequestState, SavedQuest, Store,
};
use tera_datacenter::{
    JournalQuest, PayKind, RequestKind, RequestLetter, RuntimeCatalog, VanguardRequest, WeeklyBonus,
};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

pub(crate) use reputation::{gm_set_points, paid as reputation_paid, points};

use crate::{
    game::vanguard::{self as rules, Held},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// The longest time in seconds between two looks at which requests fit.
const LOOK_S: i64 = 60;
/// The sessions look within so many milliseconds after a day begins, each at a time of its own,
/// so that not all of them ask the database at once.
const RESET_SPREAD_MS: u64 = 30_000;

/// Kinds of `S_EVENT_QUEST_SUMMARY`.
const STATE: i32 = 0;
const TOGGLE: i32 = 1;
const PROGRESS: i32 = 2;

/// When a session looks at the requests of its character again.
pub(crate) struct Requests {
    look_at: Instant,
}

impl Default for Requests {
    fn default() -> Self {
        Self {
            look_at: Instant::now() + Duration::from_secs(LOOK_S as u64),
        }
    }
}

impl Requests {
    pub(crate) fn deadline(&self) -> Instant {
        self.look_at
    }
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    match code {
        opcode::C_AVAILABLE_EVENT_MATCHING_LIST => {
            let show = C_AVAILABLE_EVENT_MATCHING_LIST::decode(packet)?.Show;
            let mut frames = refresh(db.clone(), &catalog, visit).await?;
            frames.push(list(db, catalog, visit, show).await?);
            Ok(frames)
        }
        opcode::C_COMPLETE_DAILY_EVENT => {
            let id = C_COMPLETE_DAILY_EVENT::decode(packet)?.Request;
            report(db, catalog, visit, id).await
        }
        opcode::C_COMPLETE_EXTRA_EVENT => {
            // There is no bonus of the day.
            if C_COMPLETE_EXTRA_EVENT::decode(packet)?.Daily {
                return Ok(Vec::new());
            }
            collect_bonus(db, catalog, visit).await
        }
        opcode::C_SELECT_EVENT_MATCHING => {
            let id = C_SELECT_EVENT_MATCHING::decode(packet)?.Request;
            select(db, &catalog, visit, id).await
        }
        opcode::C_CHECK_EVENT_MATCHING_LIST_CHECKBOX => {
            let id = C_CHECK_EVENT_MATCHING_LIST_CHECKBOX::decode(packet)?.Request;
            toggle_tracker(db, catalog, visit, id).await
        }
        opcode::C_REQUEST_EVENT_MATCHING_TELEPORT => {
            let request = C_REQUEST_EVENT_MATCHING_TELEPORT::decode(packet)?;
            teleport(db, &catalog, visit, request).await
        }
        opcode::C_EVENT_MATCHING_DUNGEON_DETAIL_INFO => {
            let asked = C_EVENT_MATCHING_DUNGEON_DETAIL_INFO::decode(packet)?;
            let owner = visit.character().Id;
            let clears = with_database(db, move |db| {
                db.dungeon_clears(owner).map_err(io::Error::other)
            })
            .await?;
            let cleared = clears.iter().find(|(id, _)| *id == asked.Dungeon);
            let count = cleared.map_or(0, |&(_, count)| count);
            let rookie = crate::dungeons::bonus::is_rookie(count);
            let bonus = tera_assets::dungeon_bonus(asked.Dungeon).filter(|_| rookie);
            let helps = bonus.map_or(&[][..], |bonus| &bonus.rookie);
            let revives = |&&id: &&u32| catalog.abnormality_rebirth(id).is_some();
            let page = S_EVENT_MATCHING_DUNGEON_DETAIL_INFO {
                Request: asked.Request,
                Dungeon: asked.Dungeon,
                Clears: i32::try_from(count).unwrap_or(i32::MAX),
                Resurrections: helps.iter().filter(revives).count() as i32,
                Skilled: !rookie,
            };
            Ok(vec![page.encode()?])
        }
        opcode::C_EVENT_MATCHING_BATTLEFIELD_DETAIL_INFO => {
            let id = C_EVENT_MATCHING_BATTLEFIELD_DETAIL_INFO::decode(packet)?.Request;
            let quest = catalog.vanguard().request(id).map(|it| it.quest_id);
            let quest = quest.and_then(|quest| catalog.quest(quest));
            let wanted =
                quest.and_then(|quest| quest.tasks().iter().find_map(|it| it.battleground()));
            let players = wanted.map_or(0, |wanted| {
                visit.online().lock().battlegrounds.waiting(wanted)
            });
            let page = S_EVENT_MATCHING_BATTLEFIELD_DETAIL_INFO {
                Request: id,
                Players: players as i32,
            };
            Ok(vec![page.encode()?])
        }
        opcode::C_NPCGUILD_LIST => {
            let name = C_NPCGUILD_LIST::decode(packet)?.Name;
            reputation::list(db, &catalog, visit, &name).await
        }
        opcode::C_REQUEST_REPUTATION_STORE_TELEPORT => to_merchants(db, visit).await,
        _ => Ok(Vec::new()),
    }
}

/// How far a held request is.
struct Progress {
    /// Its current quest task.
    task: i32,
    done: i32,
    wanted: i32,
    ready: bool,
}

fn progress(quest: &JournalQuest, row: &SavedQuest) -> Option<Progress> {
    // A request ends with its report, and is ready once it is there.
    let (report, work) = quest.tasks().split_last()?;
    let ready = row.step == report.id;
    // The window goes on showing the finished work.
    let task = if ready {
        work.last()?
    } else {
        quest.task(row.step)?
    };
    let wanted = task.target_count().unwrap_or(0);
    Some(Progress {
        task: row.step,
        done: if ready {
            wanted
        } else {
            row.progress.min(wanted)
        },
        wanted,
        ready,
    })
}

/// The held requests of a journal.
fn held_rows<'a>(
    catalog: &'a RuntimeCatalog,
    rows: &'a [SavedQuest],
) -> impl Iterator<Item = (&'a VanguardRequest, Progress)> {
    rows.iter().filter(|row| !row.completed).filter_map(|row| {
        let request = catalog.quest_request(row.id)?;
        Some((request, progress(catalog.quest(row.id)?, row)?))
    })
}

fn summary(request: &VanguardRequest, progress: &Progress, kind: i32) -> io::Result<Vec<u8>> {
    S_EVENT_QUEST_SUMMARY {
        Counts: vec![RequestCountEntry {
            Count: progress.done,
        }],
        Request: request.id,
        Task: progress.task,
        FullPay: request.full_pay,
        Ready: progress.ready,
        Kind: kind,
    }
    .encode()
}

/// Shows progress on the request in `row`, if it is one, and puts it into the tracker. `advanced`
/// when its task changed: then it is ready to be reported.
pub(crate) fn progressed(
    store: &Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    row: &SavedQuest,
    advanced: bool,
) -> io::Result<Vec<Vec<u8>>> {
    let rows = std::slice::from_ref(row);
    let Some((request, progress)) = held_rows(catalog, rows).next() else {
        return Ok(Vec::new());
    };
    store
        .track_request(owner, row.id, true)
        .map_err(io::Error::other)?;
    let mut frames = vec![summary(request, &progress, PROGRESS)?];
    if advanced && progress.ready {
        let ready = S_COMPLETE_EVENT_MATCHING_QUEST {
            Request: request.id,
        };
        frames.push(ready.encode()?);
    }
    Ok(frames)
}

fn quest_start(quest: &JournalQuest) -> Option<QuestStart> {
    let task = quest.first_task()?;
    Some(QuestStart {
        id: quest.quest_id,
        step: task.id,
        target_count: task.target_count()?,
    })
}

/// Hands out and takes back requests in the store, for a character of this level and item level.
/// Returns the changes and whether a new day has begun.
fn settle(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    standing: (i32, f32),
) -> io::Result<(rules::Changes, bool)> {
    let vanguard = catalog.vanguard();
    let period = rules::period(store.clock().now(), vanguard.reset_weekday);
    let state = store
        .request_state(owner, period)
        .map_err(io::Error::other)?;
    let rows = store.quest_journal(owner).map_err(io::Error::other)?;
    let held: Vec<Held<'_>> = held_rows(catalog, &rows)
        .map(|(request, progress)| Held {
            request,
            started: progress.done > 0,
            ready: progress.ready,
        })
        .collect();
    let open = catalog.open_requests();
    let changes = rules::settle(vanguard, open, &state, standing, &held, roll);
    if state.new_day || state.ahead || changes != rules::Changes::default() {
        let added: Vec<QuestStart> = changes
            .added
            .iter()
            .filter_map(|&quest| quest_start(catalog.quest(quest)?))
            .collect();
        store
            .assign_requests(owner, period, &changes.dropped, &added)
            .map_err(io::Error::other)?;
    }
    Ok((changes, state.new_day))
}

/// One of `count` equal choices.
fn roll(count: usize) -> usize {
    getrandom::u32().map_or(0, |roll| roll as usize % count)
}

/// The time until the next look, with `to_day` seconds left of the day. Only the look at the new
/// day waits for the `spread` milliseconds.
fn until_look(to_day: i64, spread: usize) -> Duration {
    if to_day > LOOK_S {
        return Duration::from_secs(LOOK_S as u64);
    }
    Duration::from_secs(to_day.max(1) as u64) + Duration::from_millis(spread as u64)
}

/// Brings the requests of the character up to date, tells the client, and sets the next look.
pub(crate) async fn refresh(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let vanguard = catalog.vanguard();
    let (to_day, _) = rules::seconds_left(visit.clock.now(), vanguard.reset_weekday);
    visit.requests.look_at = Instant::now() + until_look(to_day, roll(RESET_SPREAD_MS as usize));
    if vanguard.requests.is_empty() || visit.character().Level < vanguard.from_level {
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let standing = (visit.character().Level, visit.item_level());
    let known = catalog.clone();
    let (changes, new_day, rows) = with_database(db.clone(), move |store| {
        let (changes, new_day) = settle(store, &known, owner, standing)?;
        let rows = store.quest_journal(owner).map_err(io::Error::other)?;
        Ok((changes, new_day, rows))
    })
    .await?;
    let mut frames = Vec::new();
    for &quest in &changes.dropped {
        frames.push(S_REMOVE_EVENT_MATCHING_QUEST { Quest: quest }.encode()?);
    }
    let added: Vec<_> = held_rows(catalog, &rows)
        .filter(|(request, _)| changes.added.contains(&request.quest_id))
        .collect();
    if !added.is_empty() {
        let ids = added.iter().map(|(request, _)| RequestIdEntry {
            Request: request.id,
        });
        let new = S_ADD_NEW_EVENT_MATCHING_QUEST {
            Requests: ids.collect(),
        };
        frames.push(new.encode()?);
        for (request, progress) in &added {
            frames.push(summary(request, progress, STATE)?);
        }
    }
    if new_day {
        frames.push(bonus_info(db, catalog, visit).await?);
    }
    Ok(frames)
}

/// The requests of a character that enters a map, with the tracker entries it had.
pub(crate) async fn enter(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if catalog.vanguard().requests.is_empty() {
        return Ok(Vec::new());
    }
    let mut frames = refresh(db.clone(), catalog, visit).await?;
    let (state, rows) = standings(db, catalog, visit).await?;
    for (request, progress) in held_rows(catalog, &rows) {
        if state.tracked.contains(&request.quest_id) {
            frames.push(summary(request, &progress, PROGRESS)?);
        }
    }
    Ok(frames)
}

/// What the character reported, and its journal.
async fn standings(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
) -> io::Result<(RequestState, Vec<SavedQuest>)> {
    let owner = visit.character().Id;
    let period = rules::period(visit.clock.now(), catalog.vanguard().reset_weekday);
    with_database(db, move |store| {
        let state = store.request_state(owner, period);
        let state = state.map_err(io::Error::other)?;
        Ok((state, store.quest_journal(owner).map_err(io::Error::other)?))
    })
    .await
}

/// Pay as the window lists it, without what a character of `level` does not get.
fn listed_pay(request: &VanguardRequest, level: i32) -> Vec<RequestPayEntry> {
    let has_ep = level >= super::ep::from_level();
    let given = |pay: &&tera_datacenter::RequestPay| has_ep || pay.kind != PayKind::ElitePointExp;
    let entries = request.pay.iter().filter(given);
    entries
        .map(|pay| RequestPayEntry {
            Item: pay.item_id,
            Amount: pay.amount,
        })
        .collect()
}

fn bonus_items(bonus: Option<&WeeklyBonus>) -> Vec<RequestPayEntry> {
    let items = bonus.into_iter().flat_map(|bonus| &bonus.items);
    items
        .map(|item| RequestPayEntry {
            Item: item.item_id,
            Amount: item.amount.into(),
        })
        .collect()
}

async fn list(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    show: bool,
) -> io::Result<Vec<u8>> {
    let (owner, level) = (visit.character().Id, visit.character().Level);
    let vanguard = catalog.vanguard();
    let (state, rows) = standings(db.clone(), &catalog, visit).await?;
    let points = with_database(db, move |store| {
        store.reputations(owner).map_err(io::Error::other)
    })
    .await?;
    let shown = points.iter().find(|(id, _)| *id == vanguard.reputation);
    let limits = vanguard.limits(level);
    let bonus = vanguard.weekly_bonus(level);
    let week_goal = bonus.map_or(0, |bonus| bonus.goal);
    let (to_day, to_week) = rules::seconds_left(visit.clock.now(), vanguard.reset_weekday);
    let requests = held_rows(&catalog, &rows).map(|(request, progress)| RequestEntry {
        Goals: vec![RequestGoal {
            Count: progress.done,
            Required: progress.wanted,
        }],
        Pay: listed_pay(request, level),
        Request: request.id,
        QuestDbId: request.quest_id,
        Ready: progress.ready,
        ..Default::default()
    });
    S_AVAILABLE_EVENT_MATCHING_LIST {
        Requests: requests.collect(),
        WeeklyBonus: bonus_items(bonus),
        Today: state.today(),
        TodayDungeons: state.dungeons,
        TodayBattlegrounds: state.battlegrounds,
        TodayFields: state.fields,
        Week: state.week.min(week_goal),
        WeekGoal: week_goal,
        LimitReached: state.today() >= limits.total,
        WeeklyBonusEnabled: bonus.is_some(),
        SecondsToDay: to_day as i32,
        SecondsToWeek: to_week as i32,
        Points: shown.map_or(0, |&(_, points)| points),
        WeeklyBonusOpen: !state.bonus_paid,
        Show: show,
        Limit: limits.total,
        LimitBattlegrounds: limits.battlegrounds,
        LimitDungeons: limits.dungeons,
        LimitFields: limits.fields,
        Level: level,
        ..Default::default()
    }
    .encode()
}

/// How far the weekly bonus is.
async fn bonus_info(db: Database, catalog: &RuntimeCatalog, visit: &Visit) -> io::Result<Vec<u8>> {
    let level = visit.character().Level;
    let vanguard = catalog.vanguard();
    let (state, _) = standings(db, catalog, visit).await?;
    let bonus = vanguard.weekly_bonus(level);
    let goal = bonus.map_or(0, |bonus| bonus.goal);
    S_UPDATE_EVENT_MATCHING_BONUS_INFO {
        Items: bonus_items(bonus.filter(|_| !state.bonus_paid)),
        Open: !state.bonus_paid,
        LimitReached: state.today() >= vanguard.limits(level).total,
        Reports: state.week.min(goal),
        Goal: goal,
        ..Default::default()
    }
    .encode()
}

fn letter(texts: &RequestLetter) -> NewParcel<'_> {
    NewParcel {
        sender: &texts.sender,
        title: &texts.title,
        body: &texts.body,
        money: 0,
        item_id: 0,
        item_amount: 0,
    }
}

fn sum(request: &VanguardRequest, kind: PayKind) -> i64 {
    let pay = request.pay.iter().filter(|pay| pay.kind == kind);
    pay.map(|pay| pay.amount).sum()
}

/// What a report paid: items and points, the new level and purse, and whether it was the last
/// one of the day with full pay.
struct Paid {
    given: tera_database::RequestPaid,
    progression: tera_database::CharacterProgression,
    /// The experience for enhancement points, and what the character has of it now.
    ep: Option<(tera_database::EpState, crate::game::ep::Gain)>,
    last: bool,
}

/// What the player's abnormalities make of the pay. Its gold and experience have no boost: those
/// are for monsters and for quests.
#[derive(Clone, Copy)]
struct Boosts {
    reputation: f64,
    ep: f64,
    polishing: f64,
}

/// Pays the request `id` of `owner` and counts it. `None` when it is not ready.
fn pay(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    (owner, class): (i32, i32),
    id: i32,
    boosts: Boosts,
) -> io::Result<Option<Paid>> {
    let vanguard = catalog.vanguard();
    let Some(request) = vanguard.request(id) else {
        return Ok(None);
    };
    let quest = catalog.quest(request.quest_id);
    let Some(report) = quest.and_then(|quest| quest.tasks().last()) else {
        return Ok(None);
    };
    let period = rules::period(store.clock().now(), vanguard.reset_weekday);
    let state = store
        .request_state(owner, period)
        .map_err(io::Error::other)?;
    let Some(current) = store.progression(owner).map_err(io::Error::other)? else {
        return Ok(None);
    };
    let counts =
        request.full_pay && rules::pays_in_full(vanguard, &state, current.level, request.kind);
    let mut items = Vec::new();
    let mut reputation = Vec::new();
    for pay in &request.pay {
        match pay.kind {
            PayKind::Item => items.push((pay.item_id, pay.amount as u32)),
            PayKind::Reputation => {
                let known = catalog.reputation(pay.reputation);
                reputation.extend(known.map(|known| ReputationPay {
                    reputation: pay.reputation,
                    points: (pay.amount as f64 * boosts.reputation + 1e-3) as i32,
                    most: known.most_points,
                }));
            }
            _ => {}
        }
    }
    let progression = crate::progression::calculate_progression(
        current,
        sum(request, PayKind::Exp),
        sum(request, PayKind::Money),
        class,
    );
    let ep = ep_pay(store, catalog, owner, current.level, request, boosts.ep)?;
    // What was gathered is handed over. Whoever has thrown some of it away would never get rid
    // of the request, and none of it can be sold, so the report takes what is left.
    let mut handed_over = crate::quests::effects::task_item_changes(request.quest_id, report);
    for item in &mut handed_over {
        item.mode = QuestItemMode::DiscardOwned;
    }
    let effects = QuestEffects {
        items: handed_over,
        progression: Some(progression),
        ep: ep.as_ref().map(|(state, _)| state.clone()),
        polishing_exp: (sum(request, PayKind::SkillPolishingExp) as f64 * boosts.polishing + 1e-3)
            as i64,
        ..Default::default()
    };
    let given = store
        .report_request(
            owner,
            period,
            &RequestReport {
                quest: request.quest_id,
                step: report.id,
                count: counts.then(|| rules::count(request.kind)),
                effects,
                items: &items,
                reputation: &reputation,
                letter: letter(&vanguard.pay_letter),
            },
        )
        .map_err(io::Error::other)?;
    Ok(given.map(|given| Paid {
        given,
        progression,
        ep,
        last: counts && state.today() + 1 >= vanguard.limits(current.level).total,
    }))
}

/// What the experience for enhancement points of `request` makes of those `owner` has.
fn ep_pay(
    store: &Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    level: i32,
    request: &VanguardRequest,
    boost: f64,
) -> io::Result<Option<(tera_database::EpState, crate::game::ep::Gain)>> {
    let exp = sum(request, PayKind::ElitePointExp);
    if exp <= 0 || level < super::ep::from_level() {
        return Ok(None);
    }
    let mut state = store.ep(owner).map_err(io::Error::other)?;
    let today = crate::game::ep::day(store.clock().now());
    let offer = crate::game::ep::Offer::Limited(exp).boosted(boost);
    let gain = crate::game::ep::gain(catalog.ep(), &mut state, today, offer);
    Ok(gain.map(|gain| (state, gain)))
}

/// Reports a request that is ready: pays it, counts it, and hands out what follows it.
async fn report(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    id: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let who = (visit.character().Id, visit.character().Class);
    let previous_level = visit.character().Level;
    let known = catalog.clone();
    let boosts = Boosts {
        reputation: visit.boost(AbnormalityEffectType::Reputation),
        ep: visit.boost(AbnormalityEffectType::EpExp),
        polishing: visit.boost(AbnormalityEffectType::PolishingExp),
    };
    let paid = with_database(db.clone(), move |store| pay(store, &known, who, id, boosts)).await?;
    let (Some(paid), Some(request)) = (paid, catalog.vanguard().request(id)) else {
        return Ok(Vec::new());
    };
    let (exp, money) = (sum(request, PayKind::Exp), sum(request, PayKind::Money));
    crate::progression::record(who.0, "request", 0, id.into(), exp, paid.progression);

    let removed = S_REMOVE_EVENT_MATCHING_QUEST {
        Quest: request.quest_id,
    };
    let mut frames = vec![removed.encode()?];
    frames.extend(visit.apply_progression(paid.progression, exp)?);
    frames.extend(crate::quests::effects::reward_messages(money, exp)?);
    if sum(request, PayKind::SkillPolishingExp) > 0 {
        frames.extend(crate::handlers::polishing::gained(&catalog, visit).await?);
    }
    if let Some((state, gain)) = paid.ep {
        visit.set_ep(state);
        frames.extend(super::ep::shown(&catalog, visit, gain)?);
    }
    for gained in &paid.given.reputation {
        frames.extend(reputation::paid(&catalog, visit, gained)?);
    }
    let title = catalog.quest(request.quest_id).map(|quest| &quest.title);
    frames.extend(item_messages(
        &paid.given.items,
        "SMT_RECEIVE_DAILY_PLAY_GUIDE_COMPENSATION",
        title.map(String::as_str),
    )?);
    if visit.character().Level > previous_level {
        let skills = crate::quests::journal::skills(db.clone(), catalog.clone(), visit);
        frames.extend(skills.await?);
    }
    frames.extend(received(db.clone(), catalog.clone(), visit, &paid.given.items).await?);
    if paid.last {
        frames.extend(system_message("SMT_PLAY_GUIDE_TODAY_COMPLETE", &[])?);
    }
    frames.extend(refresh(db.clone(), &catalog, visit).await?);
    frames.push(bonus_info(db.clone(), &catalog, visit).await?);
    let events = [
        crate::achievements::Event::QuestCompleted,
        crate::achievements::Event::MoneyEarned(money),
    ];
    frames.extend(crate::achievements::record(db, catalog, visit, &events).await?);
    Ok(frames)
}

async fn collect_bonus(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let (owner, level) = (visit.character().Id, visit.character().Level);
    let known = catalog.clone();
    let paid = with_database(db.clone(), move |store| {
        let vanguard = known.vanguard();
        let Some(bonus) = vanguard.weekly_bonus(level) else {
            return Ok(None);
        };
        let period = rules::period(store.clock().now(), vanguard.reset_weekday);
        let items = bonus.items.iter();
        let items: Vec<(u32, u32)> = items
            .map(|item| (item.item_id, item.amount as u32))
            .collect();
        let letter = letter(&vanguard.bonus_letter);
        store
            .pay_weekly_bonus(owner, period, bonus.goal, &items, &letter)
            .map_err(io::Error::other)
    })
    .await?;
    let Some(paid) = paid else {
        return Ok(Vec::new());
    };
    let mut frames = item_messages(&paid, "SMT_RECEIVE_DAILY_PLAY_GUIDE_EXTRA_REWARD", None)?;
    frames.extend(received(db.clone(), catalog.clone(), visit, &paid).await?);
    frames.push(bonus_info(db, &catalog, visit).await?);
    Ok(frames)
}

/// Says which items came into the bag and which by mail: the first one and how many more.
fn item_messages(
    paid: &PaidItems,
    message: &str,
    request: Option<&str>,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    for (items, place) in [(&paid.bag, "_TO_INVENTORY"), (&paid.mailed, "")] {
        let Some(&(item, amount)) = items.first() else {
            continue;
        };
        let (name, amount) = (format!("@item:{item}"), amount.to_string());
        let more = (items.len() - 1).to_string();
        let (plural, count) = if items.len() > 1 {
            ("_PLURAL", ("itemNumber", more.as_str()))
        } else {
            ("", ("itemAmount", amount.as_str()))
        };
        let mut params = vec![("itemName", name.as_str()), count];
        params.extend(request.map(|title| ("EventName", title)));
        let message = format!("{message}{plural}{place}");
        frames.extend(system_message(&message, &params)?);
    }
    Ok(frames)
}

/// The bag, and the mailbox when something had to go there.
pub(super) async fn received(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    paid: &PaidItems,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = inventory::initial(db.clone(), catalog, visit).await?;
    if !paid.mailed.is_empty() {
        frames.push(crate::handlers::mail::counters(db, visit.character().Id).await?);
    }
    Ok(frames)
}

/// The request `id`, if the character holds it.
async fn held<'a>(
    db: Database,
    catalog: &'a RuntimeCatalog,
    visit: &Visit,
    id: i32,
) -> io::Result<Option<&'a VanguardRequest>> {
    let Some(request) = catalog.vanguard().request(id) else {
        return Ok(None);
    };
    let rows = crate::quests::load_journal(db, visit.character().Id).await?;
    let mut rows = rows.iter();
    let holds = rows.any(|row| row.id == request.quest_id && !row.completed);
    Ok(holds.then_some(request))
}

async fn track(db: Database, visit: &Visit, quest: i32, show: bool) -> io::Result<()> {
    let owner = visit.character().Id;
    with_database(db, move |store| {
        store
            .track_request(owner, quest, show)
            .map_err(io::Error::other)
    })
    .await
}

/// Puts a request into the tracker. The client does the same itself.
async fn select(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    id: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(request) = held(db.clone(), catalog, visit, id).await? else {
        return Ok(Vec::new());
    };
    track(db, visit, request.quest_id, true).await?;
    if request.kind == RequestKind::Dungeon {
        return system_message("SMT_DUNGEONMATCHING_SERVERDOWN", &[]);
    }
    Ok(Vec::new())
}

async fn toggle_tracker(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    id: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let (state, rows) = standings(db.clone(), &catalog, visit).await?;
    let found = held_rows(&catalog, &rows).find(|(request, _)| request.id == id);
    let Some((request, progress)) = found else {
        return Ok(Vec::new());
    };
    let show = !state.tracked.contains(&request.quest_id);
    track(db, visit, request.quest_id, show).await?;
    // The client takes an entry off by itself.
    if show {
        Ok(vec![summary(request, &progress, TOGGLE)?])
    } else {
        Ok(Vec::new())
    }
}

/// Brings the player to a place of a held request, for free but not in a fight or during a cast.
async fn teleport(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    wanted: C_REQUEST_EVENT_MATCHING_TELEPORT,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(request) = held(db.clone(), catalog, visit, wanted.Request).await? else {
        return Ok(Vec::new());
    };
    let mut places = request.places.iter();
    let Some(place) = places.find(|place| place.id == wanted.Place) else {
        return Ok(Vec::new());
    };
    leave_for(db, visit, place.zone_id, [place.x, place.y, place.z]).await
}

/// Takes the player to the merchants for points, by the button of the window.
async fn to_merchants(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let place = tera_assets::reputation_merchants_place();
    if visit.character().Level < place.min_level {
        // The client offers it only from this level on.
        return Ok(Vec::new());
    }
    leave_for(db, visit, place.zone_id, place.xyz).await
}

async fn leave_for(
    db: Database,
    visit: &mut Visit,
    zone: i32,
    xyz: [f32; 3],
) -> io::Result<Vec<Vec<u8>>> {
    if crate::handlers::travel::occupied(visit) || visit.combat.in_combat() {
        return system_message("SMT_TELEPORT_CANNOT_TELEPORT_IN_COMBAT_OR_PEGASUS", &[]);
    }
    let heading = visit.heading();
    crate::teleports::travel(db, visit, zone, xyz, heading).await
}

/// Starts the day of the character over, for GM commands.
pub(crate) async fn gm_new_day(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    with_database(db.clone(), move |store| {
        store.reset_requests(owner).map_err(io::Error::other)
    })
    .await?;
    refresh(db, catalog, visit).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_look_at_a_new_day_is_spread() {
        let spread = RESET_SPREAD_MS as usize - 1;
        assert_eq!(until_look(61, spread), Duration::from_secs(60));
        assert_eq!(until_look(60, 0), Duration::from_secs(60));
        // Never before the day begins, and soon after it.
        assert_eq!(until_look(5, 0), Duration::from_secs(5));
        assert_eq!(until_look(5, spread), Duration::from_millis(34_999));
        assert_eq!(until_look(0, 0), Duration::from_secs(1));
    }
}
