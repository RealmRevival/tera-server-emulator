// SPDX-License-Identifier: AGPL-3.0-only
//! Ace dungeons: a player goes alone into one of them with one or two tasks, and gets medals by
//! how well it did them (`services/ace_dungeons.tsv`, `services/ace_tasks.tsv`).
//!
//! The matching window lists them (`C_REQUEST_DUNGEON_WORK_LIST`) and leads in
//! (`C_DUNGEON_WORK_ENTER`), either with the tasks the player picks or with random ones, which pay
//! more. While it is inside, its client shows the hits it takes from large monsters and its
//! longest combo; the time is that of the dungeon's own timer. The clear pays, once per copy and
//! character, in the transaction that books it ([`tera_database::Store::clear_dungeon`]).
//!
//! Tasks last until the player logs out or enters another dungeon. They have to be chosen before
//! the first fight in a copy, or a player could take its hits first and then come back for the
//! last boss (an emulator choice).

use std::{io, sync::Arc};

use parking_lot::Mutex;
use tera_assets::{AceDungeon, AceTaskKind};
use tera_database::{ReputationPaid, ReputationPay};
use tera_datacenter::{NpcSize, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    dungeons,
    handlers::{travel, vanguard::reputation_paid},
    npcs::WorldNpcs,
    persistence::with_database,
    session::ServerContext,
    social::{system_chat, system_message},
    world::Visit,
};

type Frames = io::Result<Vec<Vec<u8>>>;

/// The flag that lets a dungeon start its timer, and the timer.
const TIMER: &str = "dwTimer";

/// What a player has done for its tasks in the copy it is in. The combat of players and of
/// monsters counts it.
#[derive(Debug)]
pub struct Feats {
    dungeon: i32,
    tasks: Vec<i32>,
    hits: i32,
    combo: i32,
}

/// The feats of one player, for its session and for the world.
pub type SharedFeats = Arc<Mutex<Feats>>;

impl Feats {
    fn new(dungeon: i32, tasks: Vec<i32>) -> Self {
        Self {
            dungeon,
            tasks,
            hits: 0,
            combo: 0,
        }
    }

    /// Tells the player how far a task of this kind is, if it has one.
    fn update(&self, kind: AceTaskKind) -> Option<Vec<u8>> {
        let value = match kind {
            AceTaskKind::Hits => self.hits,
            AceTaskKind::Combo => self.combo,
            // The client shows the timer of the dungeon.
            AceTaskKind::Time => return None,
        };
        let mut tasks = self.tasks.iter();
        let task = *tasks.find(|&&task| tera_assets::ace_task_kind(task) == Some(kind))?;
        let update = S_DUNGEON_WORK_UPDATE {
            Dungeon: self.dungeon,
            Task: task,
            Value: value,
        };
        update.encode().ok()
    }

    /// A monster took HP from the player in the dungeon `zone`.
    pub(crate) fn struck_by(&mut self, zone: i32, size: NpcSize) -> Option<Vec<u8>> {
        if zone != self.dungeon || size != NpcSize::Large {
            return None;
        }
        self.hits = self.hits.saturating_add(1);
        self.update(AceTaskKind::Hits)
    }

    /// The combo of the player stands at `hits`.
    pub(crate) fn reaches_combo(&mut self, zone: i32, hits: i32) -> Option<Vec<u8>> {
        if zone != self.dungeon || hits <= self.combo {
            return None;
        }
        self.combo = hits;
        self.update(AceTaskKind::Combo)
    }
}

/// The tasks a player has chosen.
pub struct AceRun {
    dungeon: i32,
    /// The copy they hold for, once the player has come there.
    copy: Option<u64>,
    since: Instant,
    /// What the medals grow by, in percent.
    bonus: i32,
    feats: SharedFeats,
}

/// How a run with tasks ended.
pub(crate) struct AceResult {
    dungeon: i32,
    tasks: Vec<DungeonWorkResult>,
}

impl AceResult {
    fn medals(&self) -> i32 {
        self.tasks.iter().map(|task| task.Medals).sum()
    }

    pub(crate) fn pay(&self, catalog: &RuntimeCatalog) -> Option<ReputationPay> {
        let id = medal_reputation();
        Some(ReputationPay {
            reputation: id,
            points: self.medals(),
            most: catalog.reputation(id)?.most_points,
        })
    }

    /// Shows the grades and the medals the store has paid.
    pub(crate) fn show(
        self,
        catalog: &RuntimeCatalog,
        visit: &Visit,
        paid: &ReputationPaid,
    ) -> Frames {
        let result = S_DUNGEON_WORK_RESULT {
            Medals: self.medals(),
            Dungeon: self.dungeon,
            Tasks: self.tasks,
        };
        let mut frames = vec![result.encode()?];
        frames.extend(reputation_paid(catalog, visit, paid)?);
        frames.push(
            S_DUNGEON_WORK_UPDATE_MEDAL_COUNT {
                Medals: paid.points,
            }
            .encode()?,
        );
        Ok(frames)
    }
}

/// Medals are the points of this reputation.
fn medal_reputation() -> i32 {
    tera_assets::constant("ace_medal_reputation") as i32
}

/// What a task pays that reached `value`: its grade and the medals.
fn reward(task: i32, value: i32, bonus: i32) -> Option<(i32, i32)> {
    let grade = tera_assets::ace_grade(task, value)?;
    Some((grade.grade, grade.medals + grade.medals * bonus / 100))
}

pub async fn dispatch(ctx: &ServerContext, visit: &mut Visit, code: u16, packet: &[u8]) -> Frames {
    match code {
        opcode::C_REQUEST_DUNGEON_WORK_LIST => list(ctx, visit).await,
        opcode::C_DUNGEON_WORK_ENTER => {
            enter(ctx, visit, C_DUNGEON_WORK_ENTER::decode(packet)?).await
        }
        opcode::C_DUNGEON_WORK_LEAVE => leave(ctx, visit).await,
        _ => Ok(Vec::new()),
    }
}

/// The Ace dungeons that have a way in, and the medals of the player.
async fn list(ctx: &ServerContext, visit: &Visit) -> Frames {
    let owner = visit.character().Id;
    let day = dungeons::today(&visit.clock);
    let (used, held) = with_database(ctx.db.clone(), move |store| {
        let used = store.dungeon_entries(owner, day);
        let held = store.reputations(owner);
        used.and_then(|used| Ok((used, held?)))
            .map_err(io::Error::other)
    })
    .await?;
    let open = tera_assets::ace_dungeons().iter();
    let open = open.filter(|ace| entrance(ace.continent_id).is_some());
    let entry = |ace: &AceDungeon| {
        let id = ace.continent_id;
        let used = used.iter().find(|(known, _)| *known == id);
        DungeonWorkEntry {
            Tasks: tera_assets::ace_tasks()
                .map(|task| DungeonWorkOffer {
                    Task: task,
                    ..Default::default()
                })
                .collect(),
            Dungeon: id,
            Entered: used.map_or(0, |(_, used)| *used) as i32,
            Entries: tera_assets::dungeon_rule(id).map_or(0, |rule| rule.daily_limit) as i32,
            Coins: ctx.catalog.adventure_coins.price(id),
        }
    };
    let medals = held.iter().find(|(id, _)| *id == medal_reputation());
    let list = S_DUNGEON_WORK_LIST {
        Dungeons: open.map(entry).collect(),
        Medals: medals.map_or(0, |(_, medals)| *medals),
    };
    Ok(vec![list.encode()?])
}

fn entrance(dungeon: i32) -> Option<([f32; 3], i16)> {
    tera_assets::dungeon_place(dungeon)?.start
}

/// The tasks of a request, or random ones as many as there may be; `None` when nobody can choose
/// them like that.
fn chosen(ace: &AceDungeon, asked: &C_DUNGEON_WORK_ENTER) -> Option<Vec<i32>> {
    let known: Vec<i32> = tera_assets::ace_tasks().collect();
    if asked.Random {
        let mut left = known;
        let mut pick = || {
            let roll = getrandom::u32().unwrap_or_default() as usize;
            (!left.is_empty()).then(|| left.swap_remove(roll % left.len()))
        };
        return (0..ace.max_tasks).map(|_| pick()).collect();
    }
    let mut tasks: Vec<i32> = asked.Tasks.iter().map(|task| task.Task).collect();
    let count = tasks.len();
    tasks.sort_unstable();
    tasks.dedup();
    let valid = tasks.len() == count
        && (ace.min_tasks..=ace.max_tasks).contains(&count)
        && tasks.iter().all(|task| known.contains(task));
    valid.then_some(tasks)
}

/// Takes the player into an Ace dungeon with the tasks it asks for.
async fn enter(ctx: &ServerContext, visit: &mut Visit, asked: C_DUNGEON_WORK_ENTER) -> Frames {
    let (dungeon, me) = (asked.Dungeon, visit.character().Id);
    let Some(ace) = tera_assets::ace_dungeon(dungeon) else {
        return Ok(Vec::new());
    };
    let (Some((xyz, heading)), Some(tasks)) = (entrance(dungeon), chosen(ace, &asked)) else {
        return Ok(Vec::new());
    };
    if visit.character().Level < ace.min_level {
        return system_message("SMT_CANT_ENTER_TO_RESTRICTED_DUNGEON", &[]);
    }
    let dueling = {
        let online = visit.online().lock();
        let player = online.players.get(&me);
        player.is_none_or(|player| player.duel.is_some())
    };
    let elsewhere = visit.world_space().copy().is_some()
        || tera_assets::dungeon_place(visit.location().0).is_some();
    if elsewhere
        || dueling
        || travel::occupied(visit)
        || visit.combat.in_combat()
        || travel::confined(ctx.db.clone(), visit).await?
    {
        return system_message("SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION", &[]);
    }
    if let Some(reason) = dungeons::refusal(ctx.db.clone(), &ctx.catalog, visit, dungeon).await? {
        return Ok(reason);
    }
    let copy = visit.run_key(dungeon);
    let fought = with_database(ctx.db.clone(), move |store| {
        let paid = store.has_paid_in(me, dungeon, copy);
        paid.map_err(io::Error::other)
    })
    .await?;
    let goes_on = visit
        .ace
        .as_ref()
        .is_some_and(|run| run.dungeon == dungeon && run.copy == Some(copy));
    if fought && !goes_on {
        return system_chat(
            "You have already fought in this dungeon. Reset your dungeons to begin it anew with \
             tasks.",
        );
    }
    if !fought {
        visit.ace = Some(AceRun {
            dungeon,
            copy: None,
            since: Instant::now(),
            bonus: if asked.Random { ace.random_bonus } else { 0 },
            feats: Arc::new(Mutex::new(Feats::new(dungeon, tasks))),
        });
    }
    visit.teleport_to(dungeon, xyz, heading)
}

/// The button of the window with the tasks: out of the dungeon.
async fn leave(ctx: &ServerContext, visit: &mut Visit) -> Frames {
    if !visit.entered()
        || visit.vitals().hp <= 0
        || tera_assets::ace_dungeon(visit.location().0).is_none()
    {
        return Ok(Vec::new());
    }
    dungeons::leave(ctx.db.clone(), visit).await
}

/// The player has come to a map: its tasks begin there, go on, or are over.
pub(crate) fn on_arrival(npcs: &WorldNpcs, visit: &mut Visit) -> Frames {
    let zone = visit.location().0;
    let copy = visit.run_key(zone);
    let Some(run) = &mut visit.ace else {
        return Ok(Vec::new());
    };
    if run.dungeon != zone {
        // The way out is no end, another dungeon is.
        if tera_assets::dungeon_place(zone).is_some() {
            visit.ace = None;
        }
        return Ok(Vec::new());
    }
    if *run.copy.get_or_insert(copy) != copy {
        visit.ace = None;
        return Ok(Vec::new());
    }
    let feats = run.feats.clone();
    let mut frames = Vec::new();
    let timed = {
        let feats = feats.lock();
        let tasks = feats.tasks.iter();
        let shown = S_DUNGEON_WORK_ENTER {
            Tasks: tasks.map(|&task| DungeonWorkTask { Task: task }).collect(),
            Dungeon: zone,
        };
        frames.push(shown.encode()?);
        if feats.hits > 0 {
            frames.extend(feats.update(AceTaskKind::Hits));
        }
        if feats.combo > 0 {
            frames.extend(feats.update(AceTaskKind::Combo));
        }
        let mut tasks = feats.tasks.iter();
        tasks.any(|&task| tera_assets::ace_task_kind(task) == Some(AceTaskKind::Time))
    };
    let (me, space) = (visit.character().Id, visit.world_space());
    if let Some(player) = visit.online().lock().players.get_mut(&me) {
        player.feats = Some(feats);
    }
    if timed {
        npcs.lock().set_event_flag(space, TIMER, 1);
    }
    Ok(frames)
}

/// Ends the tasks of a player who has just cleared the dungeon it is in, and grades them.
pub(crate) fn finish(npcs: &WorldNpcs, visit: &mut Visit) -> Option<AceResult> {
    let zone = visit.location().0;
    let run = visit
        .ace
        .take_if(|run| run.dungeon == zone && run.copy.is_some())?;
    let me = visit.character().Id;
    if let Some(player) = visit.online().lock().players.get_mut(&me) {
        player.feats = None;
    }
    let timer = npcs.lock().timer_seconds(visit.world_space(), TIMER);
    // Whoever got past the place that starts the timer has been inside all the same.
    let seconds = timer.unwrap_or_else(|| run.since.elapsed().as_secs() as u32);
    let feats = run.feats.lock();
    let tasks = feats.tasks.iter().filter_map(|&task| {
        let value = match tera_assets::ace_task_kind(task)? {
            AceTaskKind::Hits => feats.hits,
            AceTaskKind::Combo => feats.combo,
            AceTaskKind::Time => i32::try_from(seconds).unwrap_or(i32::MAX),
        };
        let (grade, medals) = reward(task, value, run.bonus)?;
        Some(DungeonWorkResult {
            Task: task,
            Grade: grade,
            Value: value,
            Medals: medals,
        })
    });
    Some(AceResult {
        dungeon: zone,
        tasks: tasks.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grades_go_by_the_bounds_the_client_names() {
        let grade = |task, value| reward(task, value, 0).unwrap();
        for (task, bounds) in [
            (
                1,
                [
                    (0, 5),
                    (4, 5),
                    (5, 4),
                    (29, 4),
                    (30, 3),
                    (80, 2),
                    (199, 2),
                    (200, 1),
                ],
            ),
            (
                2,
                [
                    (0, 5),
                    (179, 5),
                    (180, 4),
                    (209, 4),
                    (210, 3),
                    (270, 2),
                    (329, 2),
                    (330, 1),
                ],
            ),
            (
                3,
                [
                    (0, 1),
                    (19, 1),
                    (20, 2),
                    (49, 2),
                    (50, 3),
                    (100, 4),
                    (149, 4),
                    (150, 5),
                ],
            ),
        ] {
            for (value, expected) in bounds {
                assert_eq!(grade(task, value).0, expected, "task {task} at {value}");
            }
        }
        assert_eq!(grade(1, i32::MAX), (1, 30));
        assert_eq!(reward(4, 0, 0), None);
    }

    #[test]
    fn random_tasks_pay_whole_medals_more() {
        let medals = |value| reward(1, value, 30).unwrap().1;
        assert_eq!([200, 80, 30, 5, 0].map(medals), [39, 104, 130, 136, 143]);
    }

    #[test]
    fn only_large_monsters_in_the_dungeon_count() {
        let mut feats = Feats::new(9031, vec![1]);
        assert!(feats.struck_by(9031, NpcSize::Medium).is_none());
        assert!(feats.struck_by(9032, NpcSize::Large).is_none());
        let told = feats.struck_by(9031, NpcSize::Large).unwrap();
        let told = S_DUNGEON_WORK_UPDATE::decode(&told).unwrap();
        assert_eq!((told.Dungeon, told.Task, told.Value), (9031, 1, 1));
        // Counted, but no task to tell of.
        assert!(feats.reaches_combo(9031, 7).is_none());
        assert_eq!((feats.hits, feats.combo), (1, 7));
        assert!(feats.reaches_combo(9031, 3).is_none());
        assert_eq!(feats.combo, 7);
    }

    #[test]
    fn nobody_chooses_the_same_task_twice_or_too_many() {
        let ace = tera_assets::ace_dungeon(9031).unwrap();
        let ask = |tasks: &[i32], random| {
            let tasks = tasks.iter().map(|&task| DungeonWorkTask { Task: task });
            chosen(
                ace,
                &C_DUNGEON_WORK_ENTER {
                    Tasks: tasks.collect(),
                    Dungeon: 9031,
                    Random: random,
                },
            )
        };
        assert_eq!(ask(&[3, 1], false), Some(vec![1, 3]));
        for wrong in [&[][..], &[1, 1], &[1, 2, 3], &[9]] {
            assert_eq!(ask(wrong, false), None, "{wrong:?}");
        }
        let random = ask(&[], true).unwrap();
        assert!(random.len() == 2 && random[0] != random[1]);
    }
}
