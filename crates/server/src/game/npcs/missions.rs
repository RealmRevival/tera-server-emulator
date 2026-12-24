// SPDX-License-Identifier: AGPL-3.0-only

//! Guardian Legion missions in the open world: when they start, who takes part, their progress
//! and the points they give. Their events run like those of dungeons ([`super::events`]), but
//! only while the mission does, and only those who take part see their messages.
//!
//! - Whoever stands in the area and has the level takes part, up to the limit of the mission; when
//!   somebody leaves, one of those who wait there follows. Others see the scene and nothing else of it: it neither strikes them
//!   nor gives them points.
//! - Ordinary monsters the mission names leave its area and come back afterwards. Nothing else of
//!   the area is touched: no villagers, no monsters quests or events have brought, no plants.

use std::{
    collections::{BTreeSet, HashMap},
    time::Duration,
};

use tera_datacenter::{
    DungeonEventAction, DungeonEventTrigger, FieldMission, GuideChange, MissionGuide,
    MissionHealth, MissionPlace, QuestNpc, RuntimeCatalog,
};
use tera_protocol::{packets::*, sysmsg, wire::Packet};
use tokio::time::Instant;

use super::{NpcRegistry, SpawnedNpc, WorldSpace, events::Layer};
use crate::online::{MissionSeat, Online, Player, WorkEvent};

/// The whole progress of a mission.
const WHOLE: i32 = 100_000;
/// The least change of the progress players hear of, but for the last one.
const STEP: i32 = WHOLE / 100;
/// Time between two looks at who stands in the area.
const LOOK: Duration = Duration::from_millis(500);
/// From so many seconds before the end on, the map calls a mission nearly over.
const SOON_S: u64 = 30;
/// How long the reward of a mission waits for a player whose connection is lost.
const REWARD_WAITS: Duration = Duration::from_secs(3_600);
/// Time between two savings of the points of a player.
const SETTLE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Missions {
    /// When the server began to count.
    since: Option<Instant>,
    /// How many turns each mission has had, by its index.
    turns: Vec<u64>,
    running: Vec<Running>,
    looked_at: Option<Instant>,
    /// What scenes are about to let go of in the air.
    pub(super) drops: Vec<super::air::Dropped>,
    /// The rewards for missions that have ended well, until their players hear of them.
    owed: Vec<ClearReward>,
}

/// What `player` gets by mail for its `points` in a mission.
struct ClearReward {
    player: i32,
    reward: u32,
    points: i64,
    since: Instant,
}

struct Running {
    mission: usize,
    space: WorldSpace,
    started: Instant,
    /// Who takes part, first come first.
    members: Vec<i32>,
    progress: i32,
    /// How far steps bring the progress for now.
    limit: i32,
    /// Where the map leads to it, and where the dead get up. Both move on with the scene.
    start: Vec<MissionPlace>,
    revive: Vec<MissionPlace>,
    guides: BTreeSet<i32>,
    /// The ways to earn points that are on.
    points: BTreeSet<u32>,
    /// How much what players take in passing counts now.
    passing: f64,
    /// The progress without the monsters below, and those whose lost health adds to it.
    base: i32,
    watched: Vec<Watched>,
    /// The progress players have heard of.
    told: i32,
    /// The health each player has taken from the monsters since the last tick, as it counts for
    /// points.
    damage: HashMap<i32, f64>,
    /// The points each player has earned in it, whether it is still there or not.
    earned: HashMap<i32, i64>,
    /// How many take part, as its events have heard.
    counted: usize,
    /// Its time is up; the scene stays a little longer.
    over: bool,
    /// The ordinary monsters that have left.
    aside: Vec<SpawnedNpc>,
}

/// The progress goes up by `by` while the monster loses its health.
#[derive(Clone, Copy)]
struct Watched {
    npc: QuestNpc,
    by: i32,
    /// The share it has lost.
    lost: f64,
}

/// A mission as the map shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OngoingMission {
    pub zone: i32,
    pub id: i32,
    pub seconds: i32,
    pub percent: i32,
    /// The text of the client's field sheet for its state.
    pub state: &'static str,
}

/// Why the map does not lead to a mission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissionRefusal {
    Gone,
    TakesPart,
    Full,
    Level,
}

impl Missions {
    fn of(&mut self, mission: usize) -> Option<&mut Running> {
        self.running.iter_mut().find(|it| it.mission == mission)
    }

    /// How much what players take in passing counts in `mission`; `None` once it is over.
    pub(super) fn passing_rate(&self, mission: usize) -> Option<f64> {
        let mut running = self.running.iter();
        let running = running.find(|it| it.mission == mission && !it.over)?;
        Some(running.passing)
    }

    /// A player has taken `damage` health from a monster of `mission`, which has the share `left`
    /// now. Of the damage `rate` counts for points.
    pub(super) fn struck(
        &mut self,
        (mission, npc): (usize, QuestNpc),
        (player, damage, rate): (i32, i64, f64),
        left: f64,
    ) {
        if let Some(running) = self.of(mission).filter(|it| !it.over) {
            *running.damage.entry(player).or_default() += damage as f64 * rate;
            let mut watched = running.watched.iter_mut();
            if let Some(watched) = watched.find(|it| it.npc == npc) {
                watched.lost = 1.0 - left;
            }
        }
    }
}

/// The players a step of an event is for: those who take part in its `mission`, or everybody in
/// the space of a dungeon.
pub(super) fn audience(
    online: &Online,
    space: WorldSpace,
    mission: Option<usize>,
) -> impl Iterator<Item = &Player> {
    let players = online.players.within(space);
    players.filter(move |player| mission.is_none_or(|it| player.takes_part_in(it)))
}

fn send(online: &Online, members: &[i32], frame: std::io::Result<Vec<u8>>) {
    let Ok(frame) = frame else {
        return;
    };
    for player in members.iter().filter_map(|id| online.players.get(id)) {
        let _ = player.mailbox.try_send(frame.clone());
    }
}

fn notice(name: &str) -> std::io::Result<Vec<u8>> {
    S_SYSTEM_MESSAGE {
        Message: sysmsg::format(name, &[]),
    }
    .encode()
}

fn guides(guides: impl IntoIterator<Item = i32>) -> Vec<MissionGuideEntry> {
    let entries = guides.into_iter();
    entries.map(|id| MissionGuideEntry { Guide: id }).collect()
}

impl Running {
    fn seconds_left(&self, rules: &FieldMission, now: Instant) -> u64 {
        let passed = now.saturating_duration_since(self.started).as_secs();
        u64::from(rules.lasts_s).saturating_sub(passed)
    }

    fn progress_frame(&self) -> std::io::Result<Vec<u8>> {
        S_FIELD_EVENT_PROGRESS_INFO {
            Done: self.progress / (WHOLE / 1_000),
            ..Default::default()
        }
        .encode()
    }

    /// Lets a player take part and shows it where the mission stands.
    fn admit(&mut self, player: &mut Player, rules: &FieldMission, now: Instant) {
        self.members.push(player.id);
        let place = (rules.zone_id, rules.id);
        player.mission = Some(MissionSeat {
            revive: self.revive.clone(),
            ..MissionSeat::new(self.mission, place)
        });
        let enter = S_FIELD_EVENT_ON_ENTER {
            Guides: guides(self.guides.iter().copied()),
            Kind: rules.kind,
            Map: rules.zone_id,
            Mission: rules.id,
        };
        let timer = S_FIELD_EVENT_PROGRESS_TIMER {
            Seconds: self.seconds_left(rules, now) as i32,
            ..Default::default()
        };
        let frames = [
            enter.encode(),
            self.progress_frame(),
            timer.encode(),
            notice("SMT_FIELD_EVENT_ENTER"),
        ];
        for frame in frames.into_iter().flatten() {
            let _ = player.mailbox.try_send(frame);
        }
    }
}

/// Ends the part of a player in its mission. The points it still has to get go to its session.
fn dismiss(player: &mut Player, message: Option<&str>) {
    if player.mission.is_none() {
        return;
    }
    player.settle_mission_points();
    player.mission = None;
    let leave = S_FIELD_EVENT_ON_LEAVE {}.encode();
    let frames = [Some(leave), message.map(notice)];
    for frame in frames.into_iter().flatten().flatten() {
        let _ = player.mailbox.try_send(frame);
    }
}

impl NpcRegistry {
    /// Starts the missions whose turn it is, and moves those that run on.
    pub(super) fn run_missions(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        now: Instant,
    ) {
        let events = catalog.combat.dungeon_events();
        if !events.has_missions() {
            return;
        }
        let since = *self.missions.since.get_or_insert(now);
        let uptime = now.saturating_duration_since(since).as_secs();
        self.missions.turns.resize(events.missions().len(), 0);
        for (index, mission) in events.missions().iter().enumerate() {
            let turns = mission.schedule.starts(uptime);
            if turns > std::mem::replace(&mut self.missions.turns[index], turns) {
                self.start_mission(online, catalog, index, now);
            }
        }
        if self.missions.running.is_empty() {
            self.hand_out_rewards(online, now);
            return;
        }
        let layers = self.missions.running.iter();
        let layers = layers.map(|it| Layer::of_mission(it.space, it.mission));
        for layer in layers.collect::<Vec<_>>() {
            self.move_through_the_air(online, catalog, layer, now);
        }
        self.pay_members(online, catalog, now);
        self.follow_health(online, catalog);
        let looks = self.missions.looked_at.is_none_or(|at| now >= at + LOOK);
        if looks {
            self.missions.looked_at = Some(now);
            self.look_for_members(online, catalog, now);
            self.count_members(catalog);
            self.hand_out_rewards(online, now);
            self.balance_monsters(online, catalog, now);
        }
        self.pass_mission_time(online, catalog, now);
    }

    fn start_mission(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        mission: usize,
        now: Instant,
    ) {
        let events = catalog.combat.dungeon_events();
        let Some(rules) = events.missions().get(mission) else {
            return;
        };
        if self.missions.of(mission).is_some() {
            return;
        }
        let space = WorldSpace::Shared(rules.zone_id);
        self.ensure_space(space, catalog);
        let aside = self.clear_area(online, catalog, rules, space);
        self.missions.running.push(Running {
            mission,
            space,
            started: now,
            members: Vec::new(),
            progress: 0,
            limit: WHOLE,
            start: vec![rules.start],
            revive: rules.revive.into_iter().collect(),
            guides: BTreeSet::new(),
            points: BTreeSet::new(),
            passing: 0.0,
            base: 0,
            watched: Vec::new(),
            told: 0,
            damage: HashMap::new(),
            earned: HashMap::new(),
            counted: 0,
            over: false,
            aside,
        });
        let layer = Layer::of_mission(space, mission);
        let begins = |(_, event): &(usize, &tera_datacenter::DungeonEvent)| {
            event.trigger == DungeonEventTrigger::Initialize
        };
        for (index, _) in events.of_mission(mission).filter(begins) {
            self.events.queue_once(layer, index);
        }
        tracing::info!(zone = rules.zone_id, mission = rules.id, "Mission starts");
    }

    /// Takes the ordinary monsters the mission names out of its area.
    fn clear_area(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        rules: &FieldMission,
        space: WorldSpace,
    ) -> Vec<SpawnedNpc> {
        let Some(area) = catalog.combat.dungeon_events().territory(rules.area) else {
            return Vec::new();
        };
        let leaves = |npc: &&SpawnedNpc| {
            npc.is_ordinary()
                && rules.clears.iter().any(|it| it.key() == npc.template.key)
                && area.contains(npc.spawn_xyz)
        };
        let gone: Vec<u64> = self
            .npcs
            .within(space)
            .filter(leaves)
            .map(|npc| npc.game_id)
            .collect();
        gone.into_iter()
            .filter_map(|id| {
                let npc = self.npcs.remove(&id)?;
                let frame = S_DESPAWN_NPC {
                    GameId: id,
                    X: npc.xyz[0],
                    Y: npc.xyz[1],
                    Z: npc.xyz[2],
                    Type: 2,
                    DespawnScript: npc.template.despawn_script_id,
                };
                let frame = frame.encode().ok()?;
                for player in online.players.values_mut() {
                    if space.contains_player(player) && player.visible_npcs.remove(&id) {
                        let _ = player.mailbox.try_send(frame.clone());
                    }
                }
                Some(npc)
            })
            .collect()
    }

    /// Gives those who take part the points for what the scene has done to them.
    fn pay_members(&mut self, online: &mut Online, catalog: &RuntimeCatalog, now: Instant) {
        let missions = catalog.combat.dungeon_events().missions();
        for running in &mut self.missions.running {
            let rules = &missions[running.mission];
            let damage = std::mem::take(&mut running.damage);
            let on = |id: u32| running.points.contains(&id);
            let ways = rules.points.iter().filter(|way| on(way.id));
            let rate: f64 = ways.map(|way| way.damage).sum();
            for id in &running.members {
                let Some(player) = online.players.get_mut(id) else {
                    continue;
                };
                let Some(seat) = &mut player.mission else {
                    continue;
                };
                let before = seat.points;
                for mark in seat.marks.drain(..) {
                    let ways = rules.points.iter();
                    let ways = ways.filter(|way| way.abnormality == mark && on(way.id));
                    seat.points += ways.map(|way| way.points).sum::<i64>();
                }
                if let Some(damage) = damage.get(id) {
                    let class = tera_assets::guardian_class_rate(player.class);
                    seat.part += damage * rate * class;
                    seat.points += seat.part as i64;
                    seat.part = seat.part.fract();
                }
                if seat.points > before {
                    *running.earned.entry(*id).or_default() += seat.points - before;
                }
                // Whoever strikes all the time has its points saved once a second.
                let rests = seat.settled.is_some_and(|at| now < at + SETTLE);
                if seat.points > 0 && !rests {
                    seat.settled = Some(now);
                    player.settle_mission_points();
                }
            }
        }
    }

    /// Lets the progress follow the health of the monsters it is about.
    fn follow_health(&mut self, online: &Online, catalog: &RuntimeCatalog) {
        let changed = self.missions.running.iter().filter_map(|running| {
            let watched = running.watched.iter();
            let gained = watched.map(|it| f64::from(it.by) * it.lost.clamp(0.0, 1.0));
            let progress = running.base + gained.sum::<f64>().round() as i32;
            let changed = !running.watched.is_empty() && progress != running.progress;
            changed.then_some((running.mission, progress))
        });
        for (mission, progress) in changed.collect::<Vec<_>>() {
            self.set_progress(online, catalog, mission, progress);
        }
    }

    /// Gives the monsters of a mission what fits the number of those who take part: with more of
    /// them each strikes for less, and as much more of it counts for points.
    fn balance_monsters(&mut self, online: &Online, catalog: &RuntimeCatalog, now: Instant) {
        let missions = catalog.combat.dungeon_events().missions();
        for running in &mut self.missions.running {
            let balance = &missions[running.mission].balance;
            let place = running.members.len().clamp(1, balance.len().max(1)) - 1;
            for npc in self.npcs.within_mut(running.space) {
                let other = npc.mission != Some(running.mission);
                if other || !npc.alive || !npc.can_be_attacked() || npc.untouchable {
                    continue;
                }
                let mut watched = running.watched.iter_mut();
                if let Some(watched) = watched.find(|it| it.npc == npc.template.key) {
                    // It may have healed, when nobody was left to fight.
                    watched.lost = 1.0 - npc.health_share();
                }
                let Some(&wanted) = balance.get(place) else {
                    continue;
                };
                if npc.running(now).any(|id| id == wanted) {
                    continue;
                }
                let by = super::events::Applied {
                    catalog,
                    now,
                    source: npc.game_id,
                    caster: None,
                    strength: 1.0,
                };
                let lasts = catalog.abnormality_duration(wanted).unwrap_or(0);
                for frame in npc.apply_abnormality(wanted, lasts, by) {
                    npc.broadcast(online, &frame);
                }
            }
        }
    }

    fn look_for_members(&mut self, online: &mut Online, catalog: &RuntimeCatalog, now: Instant) {
        let events = catalog.combat.dungeon_events();
        for running in &mut self.missions.running {
            let rules = &events.missions()[running.mission];
            let Some(area) = events.territory(rules.area) else {
                continue;
            };
            let space = running.space;
            let belongs = |player: &Player| {
                space.contains_player(player)
                    && (rules.min_level..=rules.max_level).contains(&player.level)
                    && area.contains([player.x, player.y, player.z])
            };
            let mission = running.mission;
            running.members.retain(|id| {
                let Some(player) = online.players.get_mut(id) else {
                    return false;
                };
                // Whoever comes back to the map begins anew, for the client has forgotten it.
                let stays = player.takes_part_in(mission) && belongs(player);
                if !stays {
                    let here = space.contains_player(player);
                    dismiss(player, here.then_some("SMT_FIELD_EVENT_LEAVE"));
                }
                stays
            });
            if running.over {
                continue;
            }
            let room = (rules.members as usize).saturating_sub(running.members.len());
            let there = online.players.within(space);
            let newcomers: Vec<i32> = there
                .filter(|player| player.mission.is_none() && belongs(player))
                .map(|player| player.id)
                .take(room)
                .collect();
            for id in newcomers {
                if let Some(player) = online.players.get_mut(&id) {
                    running.admit(player, rules, now);
                }
            }
        }
    }

    /// Fires what waits for a number of players, for every number on the way to the present one:
    /// the scenes count on nobody being left out.
    fn count_members(&mut self, catalog: &RuntimeCatalog) {
        let events = catalog.combat.dungeon_events();
        let mut due = Vec::new();
        for running in &mut self.missions.running {
            let now = running.members.len();
            while running.counted != now {
                running.counted = if running.counted < now {
                    running.counted + 1
                } else {
                    running.counted - 1
                };
                let count = running.counted as u32;
                for (index, event) in events.of_mission(running.mission) {
                    if let DungeonEventTrigger::MissionMembers { min, max } = event.trigger
                        && (min..=max).contains(&count)
                    {
                        due.push((running.space, running.mission, index));
                    }
                }
            }
        }
        for (space, mission, index) in due {
            let layer = Layer::of_mission(space, mission);
            self.in_layer(layer, |world| world.queue(space, vec![index]));
        }
    }

    /// Points a player has earned with what it took in passing.
    pub fn earn_in_passing(&mut self, online: &mut Online, player: i32, points: i64) {
        let player = online.players.get_mut(&player);
        let Some(player) = player.filter(|_| points > 0) else {
            return;
        };
        let Some(seat) = &mut player.mission else {
            return;
        };
        seat.points += points;
        if let Some(running) = self.missions.of(seat.mission) {
            *running.earned.entry(player.id).or_default() += points;
        }
    }

    /// Tells players of the rewards for missions that have ended. Whoever has lost its
    /// connection hears of it once it is back.
    fn hand_out_rewards(&mut self, online: &Online, now: Instant) {
        self.missions.owed.retain(|owed| {
            let told = online.players.get(&owed.player).is_some_and(|player| {
                let event = WorkEvent::MissionClear {
                    reward: owed.reward,
                    points: owed.points,
                };
                player.work_mailbox.try_send(event).is_ok()
            });
            !told && now < owed.since + REWARD_WAITS
        });
    }

    /// Fires what the time and the number of players start, and ends missions.
    fn pass_mission_time(&mut self, online: &mut Online, catalog: &RuntimeCatalog, now: Instant) {
        let events = catalog.combat.dungeon_events();
        let mut ended = Vec::new();
        let mut due = Vec::new();
        let mut owed = Vec::new();
        for running in &mut self.missions.running {
            let rules = &events.missions()[running.mission];
            let left = running.seconds_left(rules, now);
            for (index, event) in events.of_mission(running.mission) {
                let starts = match event.trigger {
                    DungeonEventTrigger::MissionTimer(seconds) => left <= u64::from(seconds),
                    DungeonEventTrigger::EnterTerritory { territory, npc, .. } => {
                        let area = events.territory(territory);
                        let inside = |xyz| area.is_some_and(|area| area.contains(xyz));
                        match npc {
                            Some(wanted) => {
                                let mut npcs = self.npcs.within(running.space);
                                npcs.any(|npc| {
                                    npc.alive && npc.template.key == wanted.key() && inside(npc.xyz)
                                })
                            }
                            None => running.members.iter().any(|id| {
                                let player = online.players.get(id);
                                player.is_some_and(|player| {
                                    player.hp > 0 && inside([player.x, player.y, player.z])
                                })
                            }),
                        }
                    }
                    DungeonEventTrigger::UserCountInTerritory { territory, min, .. } => {
                        let area = events.territory(territory);
                        let inside = running.members.iter().filter(|id| {
                            let player = online.players.get(id);
                            player.zip(area).is_some_and(|(player, area)| {
                                area.contains([player.x, player.y, player.z])
                            })
                        });
                        inside.count() >= min as usize
                    }
                    _ => false,
                };
                if starts {
                    due.push((Layer::of_mission(running.space, running.mission), index));
                }
            }
            if left == 0 && !running.over {
                running.over = true;
                if running.progress < WHOLE {
                    let frame = notice("SMT_FIELD_EVENT_FAIL_OVERTIME");
                    send(online, &running.members, frame);
                } else if rules.clear_reward != 0 {
                    let earned = running.earned.iter();
                    owed.extend(earned.map(|(&player, &points)| ClearReward {
                        player,
                        reward: rules.clear_reward,
                        points,
                        since: now,
                    }));
                }
                for (index, event) in events.of_mission(running.mission) {
                    if event.trigger == DungeonEventTrigger::MissionEnd {
                        due.push((Layer::of_mission(running.space, running.mission), index));
                    }
                }
            }
            let stays = Duration::from_secs(u64::from(rules.lasts_s + rules.stays_s));
            if now >= running.started + stays {
                ended.push(running.mission);
            }
        }
        self.missions.owed.append(&mut owed);
        for (layer, index) in due {
            self.events.queue_once(layer, index);
        }
        for mission in ended {
            self.end_mission(online, catalog, mission, now);
        }
    }

    fn end_mission(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        mission: usize,
        now: Instant,
    ) {
        let running = &mut self.missions.running;
        let Some(at) = running.iter().position(|it| it.mission == mission) else {
            return;
        };
        let running = running.remove(at);
        for id in &running.members {
            if let Some(player) = online.players.get_mut(id) {
                dismiss(player, None);
            }
        }
        // Nothing its scene has kept outlives it.
        let layer = Layer::of_mission(running.space, mission);
        self.events.forget_layers(|other| other == layer);
        self.forget_drops(layer);
        let events = catalog.combat.dungeon_events();
        let tasks = events
            .of_mission(mission)
            .flat_map(|(_, event)| &event.tasks);
        let brought: BTreeSet<u32> = tasks
            .filter_map(|task| match task.action {
                DungeonEventAction::Spawn(territory) => Some(territory),
                _ => None,
            })
            .collect();
        for territory in brought {
            self.in_layer(layer, |world| {
                world.despawn_territory(online, catalog, running.space, territory);
            });
        }
        // They come back like any monster that was killed. One that was dead before comes no
        // sooner than it would have.
        for mut npc in running.aside {
            if npc.alive {
                npc.alive = false;
                npc.respawn_at = Some(now);
            }
            self.npcs.insert(npc.game_id, npc);
        }
        super::events::notify_space(online, running.space, || WorkEvent::RefreshNpcs);
    }

    /// Marks what a step has brought as the mission's. Those that do not fight and use a
    /// skill when a step tells them to do nothing else by themselves.
    pub(super) fn claim_for_mission(
        &mut self,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory: u32,
        mission: usize,
    ) {
        let events = catalog.combat.dungeon_events();
        let ordered = |npc: &SpawnedNpc| {
            let tasks = events
                .of_mission(mission)
                .flat_map(|(_, event)| &event.tasks);
            tasks.into_iter().any(|task| match &task.action {
                DungeonEventAction::NpcSkill(order) => order.npc.key() == npc.template.key,
                _ => false,
            })
        };
        for npc in self.npcs.within_mut(space) {
            if npc.mission == Some(mission) && npc.event_territory == Some(territory) {
                let fights = npc.template.behavior.combat_ai.is_some();
                npc.on_orders = (npc.template.is_villager || !fights) && ordered(npc);
                npc.ai_off |= npc.on_orders;
                let mut spared = events.missions()[mission].untouchable.iter();
                npc.untouchable |= spared.any(|it| it.key() == npc.template.key);
            }
        }
    }

    pub(super) fn change_guides(&mut self, online: &Online, mission: usize, step: &MissionGuide) {
        let Some(running) = self.missions.of(mission) else {
            return;
        };
        for &guide in &step.guides {
            match step.change {
                GuideChange::Add => running.guides.insert(guide),
                GuideChange::Remove => running.guides.remove(&guide),
                GuideChange::Complete => true,
            };
        }
        let frame = S_FIELD_EVENT_GUIDE {
            Guides: guides(step.guides.iter().copied()),
            Change: match step.change {
                GuideChange::Add => 1,
                GuideChange::Remove => 2,
                GuideChange::Complete => 3,
            },
        };
        send(online, &running.members, frame.encode());
    }

    pub(super) fn turn_mission_points(
        &mut self,
        catalog: &RuntimeCatalog,
        mission: usize,
        id: u32,
        on: bool,
    ) {
        let rules = &catalog.combat.dungeon_events().missions()[mission];
        if let Some(running) = self.missions.of(mission) {
            if on {
                running.points.insert(id);
            } else {
                running.points.remove(&id);
            }
            let ways = rules.points.iter();
            let ways = ways.filter(|way| running.points.contains(&way.id));
            running.passing = ways.map(|way| way.interaction).sum();
        }
    }

    pub(super) fn advance_mission(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        mission: usize,
        by: i32,
    ) {
        let rules = &catalog.combat.dungeon_events().missions()[mission];
        if let Some(running) = self.missions.of(mission) {
            let by = (f64::from(by) * rules.pace(running.members.len())) as i32;
            let progress = running.progress.saturating_add(by).min(running.limit);
            running.base += progress - running.progress;
            self.set_progress(online, catalog, mission, progress);
        }
    }

    /// Brings the progress to where a step wants it, whatever it was.
    pub(super) fn set_mission_progress(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        mission: usize,
        progress: i32,
    ) {
        if let Some(running) = self.missions.of(mission) {
            running.base += progress - running.progress;
            self.set_progress(online, catalog, mission, progress);
        }
    }

    /// Notes what the watched NPC `kind` has lost by a step of the scene.
    pub(super) fn note_health(&mut self, mission: usize, kind: QuestNpc) {
        let Some(running) = self.missions.of(mission) else {
            return;
        };
        let its = |npc: &&SpawnedNpc| npc.mission == Some(mission) && npc.template.key == kind;
        let npc = self.npcs.within(running.space).find(its);
        let mut watched = running.watched.iter_mut();
        if let Some((npc, watched)) = npc.zip(watched.find(|it| it.npc == kind)) {
            watched.lost = 1.0 - npc.health_share();
        }
    }

    /// Lets the health of one more NPC count for the progress from here on, or no longer that of
    /// any.
    pub(super) fn watch_health(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        mission: usize,
        step: &MissionHealth,
    ) {
        // What they have lost counts before anything changes.
        self.follow_health(online, catalog);
        let Some(running) = self.missions.of(mission) else {
            return;
        };
        let Some(npc) = step.npc else {
            running.watched.clear();
            running.base = running.progress;
            running.limit = match step.by {
                0 => WHOLE,
                by => (running.progress + by).min(WHOLE),
            };
            return;
        };
        running.limit = WHOLE;
        running.watched.retain(|it| it.npc != npc.key());
        let others: i32 = running.watched.iter().map(|it| it.by).sum();
        let missing = (WHOLE - running.base - others).max(0);
        running.watched.push(Watched {
            npc: npc.key(),
            by: if step.by > 0 {
                step.by.min(missing)
            } else {
                missing
            },
            lost: 0.0,
        });
    }

    pub(super) fn move_mission_start(&mut self, mission: usize, places: Vec<MissionPlace>) {
        if let Some(running) = self.missions.of(mission) {
            running.start = places;
        }
    }

    pub(super) fn move_mission_revive(
        &mut self,
        online: &mut Online,
        mission: usize,
        places: &[MissionPlace],
    ) {
        let Some(running) = self.missions.of(mission) else {
            return;
        };
        running.revive = places.to_vec();
        for id in &running.members {
            let player = online.players.get_mut(id);
            if let Some(seat) = player.and_then(|player| player.mission.as_mut()) {
                seat.revive = places.to_vec();
            }
        }
    }

    fn set_progress(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        mission: usize,
        progress: i32,
    ) {
        let Some(running) = self.missions.of(mission) else {
            return;
        };
        let before = running.progress;
        running.progress = progress.clamp(0, WHOLE);
        if running.progress == before {
            return;
        }
        let done = running.progress == WHOLE;
        if done || (running.progress - running.told).abs() >= STEP {
            running.told = running.progress;
            send(online, &running.members, running.progress_frame());
        }
        if done {
            let frame = notice("SMT_FIELD_EVENT_COMPLETE");
            send(online, &running.members, frame);
        }
        let layer = Layer::of_mission(running.space, mission);
        let percent = running.progress / (WHOLE / 100);
        for (index, event) in catalog.combat.dungeon_events().of_mission(mission) {
            if let DungeonEventTrigger::MissionProgress(from) = event.trigger
                && percent >= from as i32
            {
                self.events.queue_once(layer, index);
            }
        }
    }

    /// The missions the map shows.
    pub fn ongoing_missions(&self, catalog: &RuntimeCatalog) -> Vec<OngoingMission> {
        let missions = catalog.combat.dungeon_events().missions();
        let now = Instant::now();
        let running = self.missions.running.iter().map(|running| {
            let rules = &missions[running.mission];
            let left = running.seconds_left(rules, now);
            OngoingMission {
                zone: rules.zone_id,
                id: rules.id,
                seconds: left as i32,
                percent: running.progress / (WHOLE / 100),
                state: match left {
                    0 => "@field:102",
                    1..=SOON_S => "@field:101",
                    _ => "@field:100",
                },
            }
        });
        running.collect()
    }

    /// Where the map leads a player who wants to take part in a mission.
    pub fn way_to_mission(
        &mut self,
        catalog: &RuntimeCatalog,
        (zone, id): (i32, i32),
        (char_id, level): (i32, i32),
    ) -> Result<MissionPlace, MissionRefusal> {
        let missions = catalog.combat.dungeon_events().missions();
        let found = self.missions.running.iter().find(|running| {
            let rules = &missions[running.mission];
            (rules.zone_id, rules.id) == (zone, id) && !running.over
        });
        let running = found.ok_or(MissionRefusal::Gone)?;
        let rules = &missions[running.mission];
        if running.members.contains(&char_id) {
            Err(MissionRefusal::TakesPart)
        } else if !(rules.min_level..=rules.max_level).contains(&level) {
            Err(MissionRefusal::Level)
        } else if running.members.len() >= rules.teleport_members as usize {
            Err(MissionRefusal::Full)
        } else {
            let places = running.start.clone();
            let roll = self.unit_roll() * places.len() as f32;
            let place = places.get(roll as usize).or(places.first());
            place.copied().ok_or(MissionRefusal::Gone)
        }
    }

    /// Starts a mission out of its turn, or ends it. Whether there is such a mission.
    pub fn gm_mission(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        (zone, id): (i32, i32),
        start: bool,
    ) -> bool {
        let missions = catalog.combat.dungeon_events().missions();
        let wanted = |it: &FieldMission| (it.zone_id, it.id) == (zone, id);
        let Some(mission) = missions.iter().position(wanted) else {
            return false;
        };
        let now = Instant::now();
        self.end_mission(online, catalog, mission, now);
        if start {
            self.start_mission(online, catalog, mission, now);
        }
        true
    }
}

impl SpawnedNpc {
    /// Whether it leaves `player` alone, for the player takes no part in its mission and has not
    /// struck it either.
    pub(super) fn spares(&self, player: &Player) -> bool {
        self.mission.is_some_and(|mission| {
            !player.takes_part_in(mission)
                && (self.on_orders || !self.tally.hitters.contains(&player.id))
        })
    }

    fn health_share(&self) -> f64 {
        self.hp.max(0) as f64 / self.max_hp.max(1) as f64
    }

    /// A monster that stands in the world by itself: nothing and nobody has brought it.
    fn is_ordinary(&self) -> bool {
        !self.template.is_villager
            && !self.passive
            && self.event_territory.is_none()
            && self.encounter.is_none()
            && self.work_origin.is_none()
            && self.summoner.is_none()
            && self.player_owner.is_none()
    }
}

#[cfg(test)]
pub(super) mod tests;
