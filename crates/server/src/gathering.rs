// SPDX-License-Identifier: AGPL-3.0-only
use crate::quests::effects::task_item_changes;

use std::{
    collections::{HashMap, HashSet},
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tera_database::{QuestEffects, QuestTransition, SavedQuest};
use tera_datacenter::{
    GATHER_DELIVER, GatheringNode, QuestPosition, RuntimeCatalog, distance_squared,
};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    inventory,
    persistence::{Database, with_database},
    quests::{self, journal},
    world::Visit,
};

const RANGE: f32 = 350.0;
const QUEST_GATHER_MS: u64 = 2_000;
const QUEST_RESPAWN_MS: u64 = 15_000;
static NEXT_ID: AtomicU64 = AtomicU64::new(0x0000_D000_0000_0000);

struct Node {
    rule: GatheringNode,
    visible_id: Option<u64>,
    respawn: Instant,
}

struct QuestNode {
    template_id: i32,
    position: QuestPosition,
    visible_id: Option<u64>,
    respawn: Instant,
    /// An active quest task collects this template, so the player may gather it.
    needed: bool,
}

enum AttemptTarget {
    Configured(usize),
    Quest(usize),
}

struct Attempt {
    target: AttemptTarget,
    finishes: Instant,
}

#[derive(Default)]
pub struct Gathering {
    nodes: Vec<Node>,
    quest_nodes: Vec<QuestNode>,
    attempt: Option<Attempt>,
}

fn unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl Gathering {
    pub async fn load(
        db: Database,
        catalog: &RuntimeCatalog,
        owner: i32,
        zone: i32,
    ) -> io::Result<Self> {
        let rules = catalog.gathering_nodes(zone);
        if rules.is_empty() {
            return Ok(Self::default());
        }
        let cooldowns: HashMap<_, _> = with_database(db, move |db| {
            db.gathering_cooldowns(owner).map_err(io::Error::other)
        })
        .await?
        .into_iter()
        .collect();
        let (now_ms, now) = (unix_millis(), Instant::now());
        let nodes = rules
            .iter()
            .map(|&rule| {
                let remaining = cooldowns.get(&rule.id).map_or(0, |&ready| {
                    ready.saturating_sub(now_ms).clamp(0, i64::from(u32::MAX))
                });
                Node {
                    rule,
                    visible_id: None,
                    respawn: now + Duration::from_millis(remaining as u64),
                }
            })
            .collect();
        Ok(Self {
            nodes,
            quest_nodes: Vec::new(),
            attempt: None,
        })
    }

    pub fn spawn_ready(&mut self, now: Instant) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        for node in self
            .nodes
            .iter_mut()
            .filter(|node| node.visible_id.is_none() && node.respawn <= now)
        {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let [x, y, z] = node.rule.xyz();
            frames.push(
                S_SPAWN_COLLECTION {
                    GameId: id,
                    TemplateId: node.rule.template_id,
                    X: x,
                    Y: y,
                    Z: z,
                    ..Default::default()
                }
                .encode()?,
            );
            node.visible_id = Some(id);
        }
        for node in self
            .quest_nodes
            .iter_mut()
            .filter(|node| node.visible_id.is_none() && node.respawn <= now)
        {
            frames.push(node.spawn()?);
        }
        Ok(frames)
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.nodes
            .iter()
            .filter(|node| node.visible_id.is_none())
            .map(|node| node.respawn)
            .chain(
                self.quest_nodes
                    .iter()
                    .filter(|node| node.visible_id.is_none())
                    .map(|node| node.respawn),
            )
            .chain(self.attempt.iter().map(|attempt| attempt.finishes))
            .min()
    }

    pub fn on_movement(
        &mut self,
        user: u64,
        location: (i32, [f32; 3]),
    ) -> io::Result<Vec<Vec<u8>>> {
        let out_of_range = self
            .attempt
            .as_ref()
            .is_some_and(|attempt| match attempt.target {
                AttemptTarget::Configured(slot) => !self.nodes[slot].in_range(location),
                AttemptTarget::Quest(slot) => !self.quest_nodes[slot].in_range(location),
            });
        if out_of_range {
            return self.cancel(user, 0);
        }
        Ok(Vec::new())
    }

    fn cancel(&mut self, user: u64, result: i32) -> io::Result<Vec<Vec<u8>>> {
        self.attempt
            .take()
            .map(|attempt| {
                let visible_id = match attempt.target {
                    AttemptTarget::Configured(slot) => self.nodes[slot].visible_id.unwrap(),
                    AttemptTarget::Quest(slot) => self.quest_nodes[slot].visible_id.unwrap(),
                };
                finish_packet(user, visible_id, result).map(|frame| vec![frame])
            })
            .unwrap_or_else(|| Ok(Vec::new()))
    }
}

impl QuestNode {
    fn spawn(&mut self) -> io::Result<Vec<u8>> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let frame = S_SPAWN_COLLECTION {
            GameId: id,
            TemplateId: self.template_id,
            X: self.position.x,
            Y: self.position.y,
            Z: self.position.z,
            ..Default::default()
        }
        .encode()?;
        self.visible_id = Some(id);
        Ok(frame)
    }

    fn in_range(&self, (zone, xyz): (i32, [f32; 3])) -> bool {
        self.position.zone_id == zone
            && distance_squared([self.position.x, self.position.y, self.position.z], xyz)
                <= RANGE * RANGE
    }
}

/// Places the zone's quest collection nodes and marks the ones an active task of `rows` needs.
pub fn sync_quest_collections(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    rows: &[SavedQuest],
) -> io::Result<Vec<Vec<u8>>> {
    let zone = visit.location().0;
    let mut desired_ids: HashSet<i32> = HashSet::new();
    for row in rows.iter().filter(|row| !row.completed && row.step > 0) {
        if let Some(task) = catalog.quest(row.id).and_then(|q| q.task(row.step))
            && (task.kind() != GATHER_DELIVER || row.progress < task.collect_target())
        {
            desired_ids.extend(task.collection_ids());
        }
    }
    let mut frames = Vec::new();
    // Preserve unharvested actors and existing respawn deadlines.
    let mut kept = Vec::with_capacity(visit.gathering.quest_nodes.len());
    for mut node in visit.gathering.quest_nodes.drain(..) {
        if node.position.zone_id == zone {
            let needed = desired_ids.contains(&node.template_id);
            node.needed = needed;
            kept.push(node);
        } else if let Some(id) = node.visible_id {
            frames.push(
                S_DESPAWN_COLLECTION {
                    GameId: id,
                    Collected: false,
                }
                .encode()?,
            );
        }
    }
    visit.gathering.quest_nodes = kept;
    // Cancel an attempt on a node the player no longer needs.
    if let Some(AttemptTarget::Quest(slot)) = visit.gathering.attempt.as_ref().map(|a| &a.target)
        && !visit.gathering.quest_nodes[*slot].needed
    {
        visit.gathering.attempt = None;
    }
    let now = Instant::now();
    for (template_id, positions) in catalog.quest_collections() {
        for &position in positions.iter().filter(|p| p.zone_id == zone) {
            if visit
                .gathering
                .quest_nodes
                .iter()
                .any(|node| node.template_id == template_id && node.position == position)
            {
                continue;
            }
            let mut node = QuestNode {
                template_id,
                position,
                visible_id: None,
                respawn: now,
                needed: desired_ids.contains(&template_id),
            };
            frames.push(node.spawn()?);
            visit.gathering.quest_nodes.push(node);
        }
    }
    Ok(frames)
}

impl Node {
    fn in_range(&self, (zone, xyz): (i32, [f32; 3])) -> bool {
        self.rule.zone_id() == zone && distance_squared(self.rule.xyz(), xyz) <= RANGE * RANGE
    }
}

fn finish_packet(user: u64, node: u64, result: i32) -> io::Result<Vec<u8>> {
    S_COLLECTION_PICKEND {
        User: user,
        Collection: node,
        Type: result,
        ..Default::default()
    }
    .encode()
}

pub fn dispatch(visit: &mut Visit, code: u16, packet: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let user = visit.game_id();
    if code == opcode::C_COLLECTION_PICKEND && packet.len() == 16 {
        let request = C_COLLECTION_PICKEND::decode(packet)?;
        if matches!(request.Type, 0 | 1) {
            return visit.gathering.cancel(user, 1);
        }
    }
    if code != opcode::C_COLLECTION_PICKSTART
        || packet.len() != 12
        || visit.gathering.attempt.is_some()
        || visit.vitals().hp <= 0
    {
        return Ok(Vec::new());
    }
    let id = C_COLLECTION_PICKSTART::decode(packet)?.GameId;
    let location = visit.location();
    if let Some((slot, node)) = visit
        .gathering
        .nodes
        .iter()
        .enumerate()
        .find(|(_, node)| node.visible_id == Some(id) && node.in_range(location))
    {
        let duration = Duration::from_millis(u64::from(node.rule.prepare_ms));
        visit.gathering.attempt = Some(Attempt {
            target: AttemptTarget::Configured(slot),
            finishes: Instant::now() + duration,
        });
        return Ok(vec![
            S_COLLECTION_PICKSTART {
                User: user,
                Collection: id,
                Duration: duration.as_millis() as i64,
            }
            .encode()?,
        ]);
    }
    if let Some((slot, _)) = visit
        .gathering
        .quest_nodes
        .iter()
        .enumerate()
        .find(|(_, node)| node.needed && node.visible_id == Some(id) && node.in_range(location))
    {
        let duration = Duration::from_millis(QUEST_GATHER_MS);
        visit.gathering.attempt = Some(Attempt {
            target: AttemptTarget::Quest(slot),
            finishes: Instant::now() + duration,
        });
        return Ok(vec![
            S_COLLECTION_PICKSTART {
                User: user,
                Collection: id,
                Duration: duration.as_millis() as i64,
            }
            .encode()?,
        ]);
    }
    Ok(Vec::new())
}

pub async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let now = Instant::now();
    let mut frames = visit.gathering.spawn_ready(now)?;
    if visit
        .gathering
        .attempt
        .as_ref()
        .is_none_or(|attempt| attempt.finishes > now)
    {
        return Ok(frames);
    }
    let owner = visit.character().Id;
    let user = visit.game_id();
    let location = visit.location();
    let alive = visit.vitals().hp > 0;
    let attempt = visit.gathering.attempt.take().unwrap();
    match attempt.target {
        AttemptTarget::Configured(slot) => {
            let node = &mut visit.gathering.nodes[slot];
            let visible_id = node.visible_id.unwrap();
            if !alive || !node.in_range(location) {
                frames.push(finish_packet(user, visible_id, 0)?);
                return Ok(frames);
            }
            let rule = node.rule;
            let (item, amount) = rule.reward();
            let now_ms = unix_millis();
            let (granted, slots) = with_database(db.clone(), move |db| {
                let before = inventory::bag_snapshot(db, owner)?;
                let granted = db
                    .harvest(
                        owner,
                        rule.id,
                        item,
                        amount,
                        now_ms,
                        i64::from(rule.respawn_ms),
                    )
                    .map_err(io::Error::other)?;
                let slots = if granted {
                    inventory::changed_slots(&before, &inventory::bag_snapshot(db, owner)?)
                } else {
                    Vec::new()
                };
                Ok((granted, slots))
            })
            .await?;
            frames.push(finish_packet(
                user,
                visible_id,
                if granted { 3 } else { 2 },
            )?);
            if granted {
                node.visible_id = None;
                node.respawn = now + Duration::from_millis(u64::from(rule.respawn_ms));
                frames.push(
                    S_DESPAWN_COLLECTION {
                        GameId: visible_id,
                        Collected: true,
                    }
                    .encode()?,
                );
                frames.push(crate::combat::loot::loot_item_popup(
                    &visit.character().Name,
                    item,
                    amount as i32,
                )?);
                frames.extend(inventory::initial(db, catalog, visit).await?);
                frames.extend(inventory::changed_slot_frame(slots)?);
            }
        }
        AttemptTarget::Quest(slot) => {
            let node = &mut visit.gathering.quest_nodes[slot];
            let visible_id = node.visible_id.unwrap();
            if !alive || !node.in_range(location) {
                frames.push(finish_packet(user, visible_id, 0)?);
                return Ok(frames);
            }
            let template_id = node.template_id;
            node.visible_id = None;
            node.respawn = now + Duration::from_millis(QUEST_RESPAWN_MS);
            frames.push(finish_packet(user, visible_id, 3)?);
            frames.push(
                S_DESPAWN_COLLECTION {
                    GameId: visible_id,
                    Collected: true,
                }
                .encode()?,
            );
            let cat = catalog.clone();
            let (finished_steps, changed_quests, granted_items, inventory_changed, slots) =
                with_database(db.clone(), move |db| {
                    let rows = db.quest_journal(owner).map_err(io::Error::other)?;
                    let mut finished_steps = Vec::new();
                    let mut changed_quests = Vec::new();
                    let mut granted_items = Vec::new();
                    let mut inventory_changed = false;
                    let mut before = None;
                    for row in rows.into_iter().filter(|r| !r.completed && r.step > 0) {
                        let Some(quest) = cat.quest(row.id) else {
                            continue;
                        };
                        let Some(task) = quest.task(row.step) else {
                            continue;
                        };
                        let credits = task.gather_credits(template_id);
                        if credits.is_empty() {
                            continue;
                        }
                        let (next_step, next_target_count) = if let Some(next_id) = task.next_id {
                            let Some(goal) = quest
                                .task(next_id)
                                .and_then(|next| next.target_count())
                                .filter(|_| next_id > task.id)
                            else {
                                continue;
                            };
                            (next_id, goal)
                        } else {
                            (0, 0)
                        };
                        let items = task_item_changes(task);
                        if !items.is_empty() && before.is_none() {
                            before = Some(inventory::bag_snapshot(db, owner)?);
                        }
                        let transition = QuestTransition {
                            next_step,
                            next_target_count,
                            complete: next_step == 0 && quest.auto_complete,
                            effects: QuestEffects {
                                items,
                                ..Default::default()
                            },
                        };
                        if let Some(updated) = db
                            .record_objectives(owner, row.id, task.id, &credits, &transition)
                            .map_err(io::Error::other)?
                        {
                            changed_quests.push(row.id);
                            // The old collection goal disappears from the next step's snapshot.
                            // Send its final count while the client still knows that goal.
                            if updated.step != row.step
                                && task.tracked_objectives() == 1
                                && let [(0, required)] = credits.as_slice()
                            {
                                finished_steps.push(
                                    S_UPDATE_QUEST {
                                        Id: row.id,
                                        DbId: row.id,
                                        StepCompleted: true,
                                        Goals: vec![QuestGoalEntry { Count: *required }],
                                        CollectionCount: u16::try_from(*required)
                                            .unwrap_or(u16::MAX),
                                        ..Default::default()
                                    }
                                    .encode()?,
                                );
                            }
                            if updated.step != row.step && !transition.effects.items.is_empty() {
                                inventory_changed = true;
                                for change in &transition.effects.items {
                                    if change.amount > 0 {
                                        granted_items.push((change.item, change.amount));
                                    }
                                }
                            }
                        }
                    }
                    let slots = if let Some(before) = before {
                        inventory::changed_slots(&before, &inventory::bag_snapshot(db, owner)?)
                    } else {
                        Vec::new()
                    };
                    Ok((
                        finished_steps,
                        changed_quests,
                        granted_items,
                        inventory_changed,
                        slots,
                    ))
                })
                .await?;
            frames.extend(finished_steps);
            for (item_id, delta) in granted_items {
                frames.push(crate::combat::loot::loot_item_popup(
                    &visit.character().Name,
                    item_id,
                    delta,
                )?);
            }
            if !changed_quests.is_empty() {
                frames.extend(
                    journal::update_quests(db.clone(), catalog.clone(), visit, changed_quests)
                        .await?,
                );
                let rows = quests::load_journal(db.clone(), visit.character().Id).await?;
                frames.extend(visit.dialogs.reconcile_markers(&catalog, &rows)?);
                frames.extend(sync_quest_collections(&catalog, visit, &rows)?);
            }
            if inventory_changed {
                frames.extend(inventory::initial(db, catalog, visit).await?);
                frames.extend(inventory::changed_slot_frame(slots)?);
            }
        }
    }
    Ok(frames)
}
