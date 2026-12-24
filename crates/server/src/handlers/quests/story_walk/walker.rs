// SPDX-License-Identifier: AGPL-3.0-only
//! One character that goes through the world by the server's own handlers.

use super::*;

pub(super) type Place = (i32, [f32; 3]);

/// A way the story sends its player on.
#[derive(Clone, Debug)]
pub(super) struct Way {
    /// The quest and its task.
    pub at: (i32, i32),
    pub what: String,
    pub from: Place,
    pub to: Place,
    /// `to` is any place in here.
    pub area: Option<tera_datacenter::QuestArea>,
    /// The teleport scrolls it carries, how many, and where they lead.
    pub scrolls: Vec<(u32, u32, Place)>,
}

/// Every place an NPC may stand, by template.
pub(super) type Placements = HashMap<QuestNpc, Vec<Place>>;

/// Where a player stands to talk to `npc` at `xyz`: a giant may stand far below.
fn talks_from(npc: QuestNpc, xyz: [f32; 3]) -> [f32; 3] {
    let reach = tera_assets::talk_reach(npc.hunting_zone_id, npc.template_id);
    std::array::from_fn(|axis| xyz[axis] + reach.offset[axis])
}

pub(super) struct Walker {
    pub(super) db: Database,
    pub(super) catalog: Arc<RuntimeCatalog>,
    pub(super) npcs: WorldNpcs,
    pub(super) visit: Visit,
    pub(super) places: Arc<Placements>,
    pub(super) seen: HashMap<u64, (QuestNpc, [f32; 3])>,
    pub(super) nodes: HashMap<u64, (i32, [f32; 3])>,
    pub(super) objects: HashMap<u64, (i32, [f32; 3])>,
    pub(super) dialog: Option<S_DIALOG>,
    pub(super) movies: Vec<u32>,
    pub(super) merge: Option<i32>,
    pub(super) loading: bool,
    pub(super) chat: Vec<String>,
    pub(super) at: (i32, i32),
    pub(super) blocks: Vec<String>,
    pub(super) hunts: Vec<String>,
    pub(super) notes: BTreeSet<String>,
    pub(super) trips: Vec<String>,
    pub(super) ways: Vec<Way>,
    /// Whom or what it goes to.
    pub(super) aim: String,
    /// It looks around in a dungeon instead of going somewhere.
    exploring: bool,
    /// Where it was before that.
    looked_from: Option<Place>,
    pub(super) levels: Vec<String>,
    pub(super) sales: Vec<String>,
    pub(super) slow: Vec<String>,
    /// Items some quest task takes or gives.
    pub(super) needed: BTreeSet<u32>,
    /// Whom some quest task wants alive.
    pub(super) people: std::collections::HashSet<QuestNpc>,
    /// The maps a teleporter, a flight or a door leads to.
    pub(super) open_maps: Arc<BTreeSet<i32>>,
    /// The time of the simulated world, ahead of the real one.
    pub(super) now: tokio::time::Instant,
    /// The skills each actor played.
    pub(super) skills: HashMap<u64, BTreeSet<u32>>,
    /// What lies on the ground, by drop, with its item.
    pub(super) drops: HashMap<u64, u32>,
}

impl Walker {
    pub(super) async fn new(
        catalog: Arc<RuntimeCatalog>,
        (places, open_maps): (Arc<Placements>, Arc<BTreeSet<i32>>),
        directory: &std::path::Path,
        (class, race, gender): (i32, i32, i32),
    ) -> Self {
        let store = Store::open(&directory.join(format!("{class}-{race}-{gender}.db"))).unwrap();
        // As the server does when it starts.
        let items = catalog.clone();
        store
            .limit_stacks(move |item| items.items.max_stack(item))
            .unwrap();
        let db = Arc::new(Mutex::new(store));
        db.lock()
            .create(
                "first",
                &C_CREATE_USER {
                    Name: "Alice".into(),
                    Class: class,
                    Race: race,
                    Gender: gender,
                    ..Default::default()
                },
            )
            .unwrap();
        let players = online::Players::default();
        let parties = party::Parties::default();
        parties.lock().make_private(catalog.encounter_zones());
        let visit = Visit::select(
            db.clone(),
            players,
            parties,
            Arc::default(),
            catalog.clone(),
            "first".into(),
            &frame(opcode::C_SELECT_USER, &1i32.to_le_bytes()).unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
        let needed = (1..1_000_000)
            .filter_map(|id| catalog.quest(id))
            .flat_map(|quest| quest.tasks())
            .flat_map(|task| task.consumed_items.iter().chain(&task.granted_items))
            .map(|item| item.item_id)
            .collect();
        let people = (1..1_000_000)
            .filter_map(|id| catalog.quest(id))
            .flat_map(|quest| quest.tasks())
            .flat_map(|task| match task.kind() {
                kind if kind.is_contact() => task.target_npcs().collect(),
                TaskKind::Branch | TaskKind::Escort | TaskKind::Defend => {
                    task.target_npcs().collect()
                }
                _ => Vec::from_iter(task.delivery_npc()),
            })
            .collect();
        let mut walker = Self {
            db,
            catalog,
            npcs: WorldNpcs::default(),
            visit,
            places,
            seen: HashMap::new(),
            nodes: HashMap::new(),
            objects: HashMap::new(),
            dialog: None,
            movies: Vec::new(),
            merge: None,
            loading: true,
            chat: Vec::new(),
            at: (0, 0),
            blocks: Vec::new(),
            hunts: Vec::new(),
            notes: BTreeSet::new(),
            trips: Vec::new(),
            ways: Vec::new(),
            aim: String::new(),
            exploring: false,
            looked_from: None,
            levels: Vec::new(),
            sales: Vec::new(),
            slow: Vec::new(),
            needed,
            people,
            open_maps,
            now: tokio::time::Instant::now(),
            skills: HashMap::new(),
            drops: HashMap::new(),
        };
        walker.npcs.lock().attach_catalog(walker.catalog.clone());
        walker
            .visit
            .set_damage_guard(online::DamageGuard::Invincible);
        walker.settle().await;
        walker
    }

    /// Loses its connection where it stands and logs in again.
    pub(super) async fn relog(self) -> Self {
        let players = self.visit.online().clone();
        let parties = self.visit.parties().clone();
        drop(self.visit);
        let request = frame(opcode::C_SELECT_USER, &1i32.to_le_bytes()).unwrap();
        let visit = Visit::select(
            self.db.clone(),
            players,
            parties,
            Arc::default(),
            self.catalog.clone(),
            "first".into(),
            &request,
        );
        let mut visit = visit.await.unwrap().unwrap();
        crate::dungeons::before_login(self.db.clone(), &mut visit)
            .await
            .unwrap();
        visit.set_damage_guard(online::DamageGuard::Invincible);
        let mut walker = Self {
            visit,
            loading: true,
            ..self
        };
        walker.settle().await;
        walker
    }

    /// Takes note of what the server showed.
    pub(super) fn read(&mut self, frames: Vec<Vec<u8>>) {
        for bytes in frames {
            match field_u16(&bytes, 2).unwrap() {
                S_SPAWN_NPC::OPCODE => {
                    let npc = S_SPAWN_NPC::decode(&bytes).unwrap();
                    let key = QuestNpc {
                        hunting_zone_id: npc.HuntingZoneId,
                        template_id: npc.TemplateId,
                    };
                    self.seen.insert(npc.GameId, (key, [npc.X, npc.Y, npc.Z]));
                }
                S_DESPAWN_NPC::OPCODE => {
                    self.seen
                        .remove(&S_DESPAWN_NPC::decode(&bytes).unwrap().GameId);
                }
                S_SPAWN_DROPITEM::OPCODE => {
                    let drop = S_SPAWN_DROPITEM::decode(&bytes).unwrap();
                    self.drops.insert(drop.GameId, drop.Item);
                }
                S_SPAWN_COLLECTION::OPCODE => {
                    let node = S_SPAWN_COLLECTION::decode(&bytes).unwrap();
                    self.nodes
                        .insert(node.GameId, (node.TemplateId, [node.X, node.Y, node.Z]));
                }
                S_DESPAWN_COLLECTION::OPCODE => {
                    self.nodes
                        .remove(&S_DESPAWN_COLLECTION::decode(&bytes).unwrap().GameId);
                }
                S_SPAWN_WORKOBJECT::OPCODE => {
                    let work = S_SPAWN_WORKOBJECT::decode(&bytes).unwrap();
                    self.objects
                        .insert(work.GameId, (work.TemplateId, [work.X, work.Y, work.Z]));
                }
                S_DESPAWN_WORKOBJECT::OPCODE => {
                    self.objects
                        .remove(&S_DESPAWN_WORKOBJECT::decode(&bytes).unwrap().GameId);
                }
                S_ACTION_STAGE::OPCODE => {
                    let stage = S_ACTION_STAGE::decode(&bytes).unwrap();
                    self.skills
                        .entry(stage.GameId)
                        .or_default()
                        .insert(stage.SkillId as u32);
                }
                S_DIALOG::OPCODE => self.dialog = S_DIALOG::decode(&bytes).ok(),
                S_PLAY_MOVIE::OPCODE => self
                    .movies
                    .push(S_PLAY_MOVIE::decode(&bytes).unwrap().Movie),
                S_REQUEST_CONTRACT::OPCODE => {
                    self.merge = Some(S_REQUEST_CONTRACT::decode(&bytes).unwrap().Id);
                }
                S_LOAD_TOPO::OPCODE => self.loading = true,
                S_CHAT::OPCODE => self.chat.push(S_CHAT::decode(&bytes).unwrap().Message),
                S_SYSTEM_MESSAGE::OPCODE => self
                    .chat
                    .push(S_SYSTEM_MESSAGE::decode(&bytes).unwrap().Message),
                _ => {}
            }
        }
    }

    /// The end of a map load and what the session sends then.
    pub(super) async fn arrive(&mut self) {
        self.loading = false;
        self.seen.clear();
        self.nodes.clear();
        self.objects.clear();
        self.dialog = None;
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let visit = &mut self.visit;
        quests::returns::on_load(db.clone(), &catalog, &self.npcs, visit)
            .await
            .unwrap();
        visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
        crate::item_sections::reset(visit).unwrap();
        territory::apply(db.clone(), catalog.clone(), visit, None)
            .await
            .unwrap();
        let mut frames = quests::journal::initial(db.clone(), catalog.clone(), visit)
            .await
            .unwrap();
        visit.gathering = gathering::Gathering::load(
            db.clone(),
            &catalog,
            visit.character().Id,
            visit.location().0,
        )
        .await
        .unwrap();
        let rows = quests::cached_journal(db.clone(), visit).await.unwrap();
        frames.extend(gathering::sync_quest_collections(&catalog, visit, &rows).unwrap());
        let (zone, who) = (visit.location().0, visit.applicant());
        frames.extend(
            visit
                .dialogs
                .spawn_actors(&catalog, zone, &rows, who)
                .unwrap(),
        );
        frames.extend(dialog::sync_world_npcs_with(&catalog, &self.npcs, visit, &rows).unwrap());
        frames.extend(quests::escort::sync(&catalog, visit, &rows).unwrap());
        frames.extend(quests::timed::sync(&catalog, visit, &rows).unwrap());
        if visit.arrived_by_travel || visit.first_entry {
            frames.extend(
                crate::dungeons::on_arrival(db.clone(), catalog.clone(), visit)
                    .await
                    .unwrap(),
            );
        }
        if visit.entered() {
            frames.extend(work_objects::sync(db, catalog, visit).await.unwrap());
        }
        self.read(frames);
    }

    /// Lets the server finish what the last request began: map loads, movies, departures.
    pub(super) async fn settle(&mut self) {
        for _ in 0..12 {
            if self.loading {
                self.arrive().await;
                continue;
            }
            if let Some(movie) = self.movies.pop() {
                // The session reports the task of the movie before anybody has seen it.
                let frames = quests::sync_world(
                    self.db.clone(),
                    &self.catalog,
                    &self.npcs,
                    &mut self.visit,
                    true,
                )
                .await
                .unwrap();
                self.read(frames);
                let end = C_END_MOVIE {
                    Movie: movie,
                    ..Default::default()
                }
                .encode()
                .unwrap();
                let frames = work_objects::dispatch(
                    self.db.clone(),
                    self.catalog.clone(),
                    &mut self.visit,
                    opcode::C_END_MOVIE,
                    &end,
                )
                .await
                .unwrap();
                self.read(frames);
                continue;
            }
            if let Some(deadline) = self.visit.work_objects.deadline() {
                tokio::time::sleep_until(deadline).await;
                let frames = work_objects::tick(
                    self.db.clone(),
                    self.catalog.clone(),
                    &self.npcs,
                    &mut self.visit,
                )
                .await
                .unwrap();
                self.read(frames);
                continue;
            }
            let frames =
                quests::starts::settle(self.db.clone(), self.catalog.clone(), &mut self.visit)
                    .await
                    .unwrap();
            self.read(frames);
            let frames = quests::sync_world(
                self.db.clone(),
                &self.catalog,
                &self.npcs,
                &mut self.visit,
                true,
            )
            .await
            .unwrap();
            self.read(frames);
            let frames = work_objects::sync(self.db.clone(), self.catalog.clone(), &mut self.visit)
                .await
                .unwrap();
            self.read(frames);
            if !self.loading && self.movies.is_empty() {
                return;
            }
        }
    }

    pub(super) fn row(&self, quest: i32) -> Option<SavedQuest> {
        let rows = self.db.lock().quest_journal(1).unwrap();
        rows.into_iter().find(|row| row.id == quest)
    }

    pub(super) fn state(&self, quest: i32) -> Option<(bool, i32, i32)> {
        self.row(quest)
            .map(|row| (row.completed, row.step, row.progress))
    }

    pub(super) fn holds(&self, item: u32) -> i64 {
        let items = self.db.lock().items(1, Container::Inventory).unwrap();
        items
            .iter()
            .filter(|held| held.template == item)
            .map(|held| i64::from(held.amount))
            .sum()
    }

    /// Goes to a place. A refused dungeon sends the player elsewhere.
    pub(super) async fn go(&mut self, (zone, xyz): Place) -> Result<(), String> {
        let before = self.visit.location();
        if before.0 == zone && before.1 == xyz {
            return Ok(());
        }
        if !self.exploring {
            let from = self.looked_from.take();
            let bag = self.db.lock().items(1, Container::Inventory).unwrap();
            let scrolls = bag.iter().filter_map(|held| {
                let there = ways::scroll(&self.catalog, held.template, before)?;
                Some((held.template, held.amount, there))
            });
            let scrolls = scrolls.collect();
            self.ways.push(Way {
                at: self.at,
                what: self.aim.clone(),
                from: from.filter(|from| from.0 == before.0).unwrap_or(before),
                to: (zone, xyz),
                area: None,
                scrolls,
            });
        }
        let heading = self.visit.heading();
        if before.0 == zone {
            self.visit.set_action_position(xyz, heading);
            crate::item_sections::sync(&mut self.visit).unwrap();
            self.npcs
                .lock()
                .player_moved(self.visit.world_space(), 1, xyz, true);
            territory::apply(
                self.db.clone(),
                self.catalog.clone(),
                &self.visit,
                Some(before),
            )
            .await
            .unwrap();
        } else {
            if !self.open_maps.contains(&zone) {
                self.block(&format!("nothing leads to map {zone}"));
            }
            self.trips.push(format!(
                "{}/{}: {} -> {zone}",
                self.at.0, self.at.1, before.0
            ));
            let frames = self.visit.teleport_to(zone, xyz, heading).unwrap();
            self.read(frames);
        }
        self.settle().await;
        let now = self.visit.location();
        if now.0 != zone {
            let reason = self.chat.last().cloned().unwrap_or_default();
            return Err(format!("map {zone} sent back to {}: {reason}", now.0));
        }
        Ok(())
    }

    /// Goes into an area.
    pub(super) async fn go_into(
        &mut self,
        area: &tera_datacenter::QuestArea,
    ) -> Result<(), String> {
        let Some(point) = area.point_inside() else {
            return Err(format!("area {} has no inside", area.territory_id));
        };
        let known = self.ways.len();
        let outcome = self.go((area.zone_id, point)).await;
        if let Some(way) = self.ways.get_mut(known) {
            way.area = Some(area.clone());
        }
        outcome
    }

    /// Resets its dungeons, as the button of the client does.
    pub(super) async fn reset_dungeons(&mut self) {
        let frames = self.visit.reset_dungeons().unwrap();
        self.read(frames);
        for copy in self.visit.pass_time(tokio::time::Instant::now()) {
            self.npcs.lock().forget_copy(copy);
        }
        self.simulate_ticks(2).await;
    }

    /// Stays away long enough for the copy of a dungeon to end.
    pub(super) async fn wait_outside(&mut self) {
        self.simulate_ticks(2).await;
        let long = std::time::Duration::from_secs(1_805);
        for copy in self.visit.pass_time(tokio::time::Instant::now() + long) {
            self.npcs.lock().forget_copy(copy);
        }
        self.now += long;
        self.simulate_ticks(2).await;
    }

    pub(super) async fn simulate_ticks(&mut self, ticks: u32) {
        self.simulate_steps(ticks, |_| false).await;
    }

    /// Lets the world run until `done` or for `seconds`, and takes the events it sends.
    pub(super) async fn simulate(&mut self, seconds: u32, done: impl Fn(&Self) -> bool) {
        self.simulate_steps(seconds * 5, done).await;
    }

    pub(super) async fn simulate_steps(&mut self, steps: u32, done: impl Fn(&Self) -> bool) {
        let step = std::time::Duration::from_millis(200);
        let usage = crate::fallbacks::Usage::default();
        for _ in 0..steps {
            if done(self) {
                return;
            }
            self.now += step;
            tokio::time::sleep(step).await;
            self.visit.sync_online_visible_npcs();
            let players = self.visit.online().clone();
            self.npcs.lock().tick_at(&players, &usage, None, self.now);
            let mut busy = false;
            while let Ok(event) = self.visit.work_inbox.try_recv() {
                busy = true;
                self.take_event(event).await;
            }
            let mut frames = Vec::new();
            while let Ok(bytes) = self.visit.inbox.try_recv() {
                frames.push(bytes);
            }
            self.read(frames);
            if busy {
                self.settle().await;
            }
        }
    }

    pub(super) async fn take_event(&mut self, event: online::WorkEvent) {
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let frames = match event {
            online::WorkEvent::QuestTask { quest, task } => {
                quests::credit_objectives(db, catalog, &mut self.visit, move |id, step| {
                    if (id, step.id) == (quest, task) {
                        step.dungeon_event_credits()
                    } else {
                        Vec::new()
                    }
                })
                .await
                .unwrap()
            }
            online::WorkEvent::Abnormality { id, from, .. } => {
                quests::abnormality_from(db, catalog, &mut self.visit, from, id)
                    .await
                    .unwrap()
            }
            online::WorkEvent::Teleport { zone, xyz, heading } => {
                let zone = zone.unwrap_or(self.visit.location().0);
                self.visit.teleport_to(zone, xyz, heading).unwrap()
            }
            _ => Vec::new(),
        };
        self.read(frames);
    }

    /// An actor of this template that is in sight and lives.
    pub(super) fn find(&self, npc: QuestNpc) -> Option<(u64, [f32; 3])> {
        let npcs = self.npcs.lock();
        let space = self.visit.world_space();
        self.seen
            .iter()
            .filter(|(_, (key, _))| *key == npc)
            .filter_map(|(&id, &(_, spawned))| {
                // Quest actors and storefronts are no NPCs of the world.
                let place = npcs.npc_position(space, id);
                place
                    .or((id >> 40 != 0xA0).then_some(spawned))
                    .map(|xyz| (id, xyz))
            })
            .min_by_key(|(id, _)| *id)
    }

    /// Whether a later task of the running quest hunts this template. It would not come back.
    pub(super) fn wanted_later(&self, npc: QuestNpc) -> bool {
        let (quest, step) = self.at;
        self.catalog.quest(quest).is_some_and(|quest| {
            quest
                .tasks()
                .iter()
                .any(|task| task.id > step && task.target_npcs().any(|target| target == npc))
        })
    }

    /// Hits an NPC of the world for a part of its life.
    pub(super) fn strike(&mut self, xyz: [f32; 3], damage: i64) -> usize {
        let space = self.visit.world_space();
        let players = self.visit.online().clone();
        let mut npcs = self.npcs.lock();
        npcs.gm_damage(&players.lock(), space, xyz, 1.0, ((1, None), damage))
    }

    /// Walks a scripted map: enters every watched territory and fights what is hostile, round
    /// after round, until `done`.
    pub(super) async fn explore(
        &mut self,
        spare: Option<QuestNpc>,
        done: impl Fn(&Self) -> bool + Copy,
    ) {
        let here = self.visit.location();
        self.looked_from = self.looked_from.or(Some(here));
        self.exploring = true;
        self.look_around(spare, done).await;
        self.exploring = false;
    }

    async fn look_around(&mut self, spare: Option<QuestNpc>, done: impl Fn(&Self) -> bool + Copy) {
        let catalog = self.catalog.clone();
        let zone = self.visit.location().0;
        let events = catalog.combat.dungeon_events();
        let mut stops: Vec<[f32; 3]> = events
            .watched_territories(zone)
            .filter_map(|territory| {
                let fence = territory.fence.iter().map(|&[x, y]| (x, y)).collect();
                tera_datacenter::QuestArea::new(
                    zone,
                    territory.id as i32,
                    fence,
                    territory.min_z,
                    territory.max_z,
                )
                .point_inside()
            })
            .collect();
        let placed = catalog.combat.spawns(zone).iter().map(|spawn| spawn.xyz);
        let scripted = events
            .in_zone(zone)
            .flat_map(|(_, event)| &event.tasks)
            .filter_map(|task| match task.action {
                DungeonEventAction::Spawn(territory) => events.territory(territory),
                _ => None,
            })
            .flat_map(|territory| territory.npcs.iter().map(|row| [row.x, row.y, row.z]));
        for place in placed.chain(scripted) {
            if stops
                .iter()
                .all(|&stop| crate::npcs::dist_sq_2d(stop, place) > 1_200.0 * 1_200.0)
            {
                stops.push(place);
            }
        }
        // The nearest first, as on foot: who runs ahead may start scenes before their time.
        let here = self.visit.location().1;
        stops.sort_by(|a, b| {
            let far = |stop: &[f32; 3]| crate::npcs::dist_sq_2d(*stop, here);
            far(a).total_cmp(&far(b))
        });
        let mut greeted = BTreeSet::new();
        for _ in 0..20 {
            let known: BTreeSet<u64> = self.seen.keys().copied().collect();
            let news = |walker: &Self| walker.seen.keys().any(|id| !known.contains(id));
            let mut fought = 0;
            self.simulate(8, done).await;
            // Whoever is there already need not be searched, nor their foes be fought.
            let space = self.visit.world_space();
            let here = spare.and_then(|npc| self.npcs.lock().whereabouts(space, npc));
            if let Some(xyz) = here {
                let _ = self.go((zone, xyz)).await;
                self.simulate(1, done).await;
            }
            for &stop in &stops {
                if done(self) || self.visit.location().0 != zone {
                    return;
                }
                let _ = self.go((zone, stop)).await;
                self.simulate(1, done).await;
                let foes: Vec<_> = self
                    .seen
                    .iter()
                    .filter(|(_, (key, _))| {
                        Some(*key) != spare
                            && !self.people.contains(key)
                            && !self.wanted_later(*key)
                    })
                    .filter(|(_, (key, _))| {
                        catalog.combat.npc(*key).is_some_and(|npc| !npc.is_villager)
                    })
                    .map(|(&id, &(key, _))| (id, key))
                    .collect();
                let villagers: Vec<_> = self
                    .seen
                    .iter()
                    .filter(|(id, _)| !greeted.contains(*id))
                    .filter(|(_, (key, _))| {
                        catalog.combat.npc(*key).is_some_and(|npc| npc.is_villager)
                    })
                    .map(|(&id, &(_, xyz))| (id, xyz))
                    .collect();
                for (id, xyz) in villagers {
                    greeted.insert(id);
                    let _ = self.go((zone, xyz)).await;
                    self.contact(id).await;
                }
                for (id, key) in foes {
                    let place = self.npcs.lock().npc_position(self.visit.world_space(), id);
                    let Some(xyz) = place else {
                        self.seen.remove(&id);
                        continue;
                    };
                    let life = catalog.combat.npc(key).map_or(1, |npc| npc.max_hp);
                    // Scripts wait for shares of its life. It walks about in the fight, and one
                    // that has turned home cannot be hit and is whole again.
                    let space = self.visit.world_space();
                    let mut blows = 0;
                    for _ in 0..150 {
                        let Some(at) = self.npcs.lock().npc_position(space, id) else {
                            break;
                        };
                        let hit = self.strike(at, life / 10 + 1);
                        fought += hit;
                        blows = if hit == 0 { 0 } else { blows + 1 };
                        if blows > 11 {
                            break;
                        }
                        self.simulate_ticks(1).await;
                    }
                    if self.npcs.lock().npc_position(space, id).is_none() {
                        self.seen.remove(&id);
                        self.award(id, xyz, key).await;
                    }
                }
                self.simulate(1, done).await;
            }
            if fought == 0 && !news(self) {
                // The longest waits of the scripts between two scenes.
                self.simulate(30, done).await;
                if done(self) || !news(self) {
                    return;
                }
            }
        }
    }

    pub(super) fn places_of(&self, npc: QuestNpc) -> Vec<Place> {
        let here = self.visit.location().0;
        let mut places = self.places.get(&npc).cloned().unwrap_or_default();
        places.sort_by_key(|place| place.0 != here);
        places
    }

    /// Goes to a living, visible NPC of this template and names its actor.
    pub(super) async fn approach(&mut self, npc: QuestNpc) -> Result<u64, String> {
        let name = format!("{}:{}", npc.hunting_zone_id, npc.template_id);
        self.aim.clone_from(&name);
        let places = self.places_of(npc);
        if places.is_empty() {
            return Err(format!("{name} is not placed"));
        }
        let mut refused = None;
        let mut maps = BTreeSet::new();
        for place in places.into_iter().take(12) {
            maps.insert(place.0);
            if let Err(reason) = self.go(place).await {
                refused = Some(reason);
                continue;
            }
            if let Some((id, xyz)) = self.find(npc) {
                self.go((place.0, talks_from(npc, xyz))).await?;
                return Ok(id);
            }
        }
        // In a scripted map somebody may still come.
        let catalog = self.catalog.clone();
        let events = catalog.combat.dungeon_events();
        let scripted = maps.iter().copied().find(|&map| events.has_zone(map));
        if let Some(map) = scripted
            && self.visit.location().0 == map
        {
            self.explore(Some(npc), |walker| walker.find(npc).is_some())
                .await;
            // Some of them walk about.
            let space = self.visit.world_space();
            let strayed = self.npcs.lock().whereabouts(space, npc);
            if let Some(xyz) = strayed.filter(|_| self.find(npc).is_none()) {
                self.go((space.zone_id(), xyz)).await?;
                self.simulate(1, |_| false).await;
            }
            if let Some((id, xyz)) = self.find(npc) {
                let map = self.visit.location().0;
                self.go((map, talks_from(npc, xyz))).await?;
                self.notes.insert(format!(
                    "{}/{}: {name} comes by an event of map {map}",
                    self.at.0, self.at.1
                ));
                return Ok(id);
            }
        }
        let phase = self.catalog.combat.npc(npc).map_or_else(
            || "no template".to_owned(),
            |npc| {
                format!(
                    "appears {}/{}, hides {}/{}",
                    npc.appear_quest_id,
                    npc.appear_quest_task_id,
                    npc.hide_quest_id,
                    npc.hide_quest_task_id
                )
            },
        );
        let alive = scripted.map_or_else(String::new, |map| {
            let space = self.visit.world_space();
            let npcs = self.npcs.lock();
            let mut living: Vec<_> = events
                .in_zone(map)
                .flat_map(|(_, event)| &event.tasks)
                .filter_map(|task| match task.action {
                    DungeonEventAction::Spawn(territory) => events.territory(territory),
                    _ => None,
                })
                .flat_map(|territory| &territory.npcs)
                .filter(|row| npcs.living(space, row.npc.key()) == Some(true))
                .map(|row| row.npc.template_id)
                .collect();
            living.sort_unstable();
            living.dedup();
            format!(", scripted ones alive: {living:?}")
        });
        Err(refused.unwrap_or_else(|| format!("{name} is hidden in {maps:?} ({phase}{alive})")))
    }

    /// Opens the conversation with an actor, as the client reports it.
    pub(super) async fn contact(&mut self, actor: u64) {
        self.dialog = None;
        // The session does so with every step of the player.
        let space = self.visit.world_space();
        self.visit
            .dialogs
            .refresh_world_locations(&self.npcs, space);
        let request = C_NPC_CONTACT { GameId: actor }.encode().unwrap();
        self.say(opcode::C_NPC_CONTACT, &request).await;
    }

    pub(super) async fn say(&mut self, code: u16, request: &[u8]) {
        let frames = dialog::dispatch(
            self.db.clone(),
            self.catalog.clone(),
            &mut self.visit,
            code,
            request,
        )
        .await
        .unwrap();
        self.read(frames);
        let Some(id) = self.dialog.as_ref().map(|page| page.Id as i32) else {
            return;
        };
        let conversation = self.visit.dialogs.conversation();
        if let Some((npc, true, text)) = self.visit.dialogs.dialog_partner(id, false) {
            let players = self.visit.online().clone();
            let mut npcs = self.npcs.lock();
            npcs.dialog_event(
                &players.lock(),
                npc,
                1,
                (0, text, 0),
                conversation
                    .as_ref()
                    .map(Arc::downgrade)
                    .unwrap_or_default(),
                self.now,
            );
        }
    }

    /// Talks to an NPC about a quest until the journal changes.
    pub(super) async fn talk(&mut self, npc: QuestNpc, quest: i32) -> Result<(), String> {
        let actor = self.approach(npc).await?;
        let name = format!("{}:{}", npc.hunting_zone_id, npc.template_id);
        let before = self.state(quest);
        self.dialog = None;
        let mut request = (
            opcode::C_NPC_CONTACT,
            C_NPC_CONTACT { GameId: actor }.encode().unwrap(),
        );
        let space = self.visit.world_space();
        self.visit
            .dialogs
            .refresh_world_locations(&self.npcs, space);
        for _ in 0..8 {
            self.say(request.0, &request.1).await;
            if self.state(quest) != before {
                self.settle().await;
                return Ok(());
            }
            let Some(page) = self.dialog.take() else {
                // An arrow or a stand-in starts the work of its object.
                self.settle().await;
                return if self.state(quest) == before {
                    let (space, at) = (self.visit.world_space(), self.visit.location().1);
                    let stands = self.npcs.lock().npc_position(space, actor);
                    Err(format!(
                        "{name} says nothing about it (stands at {stands:?}, player at {at:?}, \
                         hp {}, flying {})",
                        self.visit.vitals().hp,
                        self.visit.flying()
                    ))
                } else {
                    Ok(())
                };
            };
            let index = if page.Type == 1 {
                let entry = page
                    .Buttons
                    .iter()
                    .position(|button| button.Id == quest as u32);
                match entry {
                    Some(entry) => entry as u32 + 1,
                    None => {
                        let menu: Vec<_> = page.Buttons.iter().map(|b| b.Text.clone()).collect();
                        return Err(format!("the menu of {name} lacks it: {menu:?}"));
                    }
                }
            } else {
                1
            };
            request = (
                opcode::C_DIALOG,
                C_DIALOG {
                    Id: page.Id,
                    Index: index,
                    ..Default::default()
                }
                .encode()
                .unwrap(),
            );
        }
        let reason = self.chat.last().cloned().unwrap_or_default();
        Err(format!("{name} talks in circles ({reason})"))
    }

    /// What the death of a monster gives the player, who has struck it.
    pub(super) async fn award(&mut self, id: u64, xyz: [f32; 3], npc: QuestNpc) {
        let template = self.catalog.combat.npc(npc).unwrap().clone();
        let mut tally = crate::npcs::Tally::default();
        tally.strike(1, None, 1);
        let kill = crate::npcs::Kill {
            npc_id: id,
            space: self.visit.world_space(),
            xyz,
            max_hp: 1,
            template,
            tally,
            encore: false,
            handed_on: false,
        };
        let taker = self.visit.taker(&kill);
        assert!(matches!(taker, crate::world::Taker::Here(_)));
        let frames = crate::combat::loot::on_monster_killed(
            self.db.clone(),
            self.catalog.clone(),
            self.npcs.clone(),
            &mut self.visit,
            taker,
            kill,
        )
        .await
        .unwrap();
        self.read(frames);
    }

    pub(super) async fn kill(&mut self, npc: QuestNpc) -> Result<(), String> {
        let id = self.approach(npc).await?;
        let xyz = self.visit.location().1;
        let zone = self.visit.location().0;
        if self.catalog.combat.dungeon_events().has_zone(zone) {
            // Its death may start events. A boss can be out of reach for a while.
            for _ in 0..20 {
                self.strike(xyz, i64::MAX / 4);
                if self.find(npc).is_none_or(|(living, _)| living != id) {
                    break;
                }
                self.simulate(3, |_| false).await;
            }
            if self.find(npc).is_some_and(|(living, _)| living == id) {
                return Err(format!(
                    "{}:{} cannot be killed",
                    npc.hunting_zone_id, npc.template_id
                ));
            }
            self.seen.remove(&id);
        } else {
            // In the open one blow does it, and it stands up at once instead of after its time.
            let space = self.visit.world_space();
            let blow = self
                .npcs
                .lock()
                .apply_damage(space, id, 1, i64::MAX / 4)
                .filter(|blow| blow.killed && blow.tally.hitters.contains(&1));
            if blow.is_none() {
                return Err(format!(
                    "{}:{} cannot be killed",
                    npc.hunting_zone_id, npc.template_id
                ));
            }
            self.npcs.lock().stand_up(id);
        }
        self.award(id, xyz, npc).await;
        Ok(())
    }
}
