// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tera_database::SavedQuest;
use tera_datacenter::{GatheringNode, QuestPosition, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    handlers::interactions::within_reach,
    inventory,
    persistence::{Database, with_database},
    quests,
    world::Visit,
};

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

    /// Whether the player is picking a node.
    pub fn in_progress(&self) -> bool {
        self.attempt.is_some()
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

/// Whether a player at `xyz` stands close enough to a node to gather it.
fn in_pick_range(xyz: [f32; 3], node: [f32; 3]) -> bool {
    let distance = tera_assets::constant("interact_collect_distance") as f32;
    within_reach(xyz, node, distance)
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
            && in_pick_range(xyz, [self.position.x, self.position.y, self.position.z])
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
            && (task.kind() != tera_datacenter::TaskKind::GatherDeliver
                || row.progress < task.collect_target())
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
        self.rule.zone_id() == zone && in_pick_range(xyz, self.rule.xyz())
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
    if let Some((slot, node)) = visit
        .gathering
        .quest_nodes
        .iter()
        .enumerate()
        .find(|(_, node)| node.needed && node.visible_id == Some(id) && node.in_range(location))
    {
        let duration = Duration::from_millis(u64::from(
            tera_assets::collection_timing(node.template_id).gather_ms,
        ));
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
                frames.extend(
                    award_gather_exp(
                        db.clone(),
                        catalog.clone(),
                        visit,
                        rule.zone_id() as u16,
                        rule.id,
                    )
                    .await?,
                );
                frames.push(crate::combat::loot::loot_item_popup(
                    &catalog,
                    &visit.character().Name,
                    item,
                    amount as i32,
                )?);
                frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
                frames.extend(inventory::changed_slot_frame(slots)?);
                frames.extend(
                    crate::achievements::record(
                        db,
                        catalog,
                        visit,
                        &[crate::achievements::Event::Gathered(item)],
                    )
                    .await?,
                );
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
            let zone_id = node.position.zone_id as u16;
            node.visible_id = None;
            node.respawn = now
                + Duration::from_millis(u64::from(
                    tera_assets::collection_timing(template_id).respawn_ms,
                ));
            frames.push(finish_packet(user, visible_id, 3)?);
            frames.push(
                S_DESPAWN_COLLECTION {
                    GameId: visible_id,
                    Collected: true,
                }
                .encode()?,
            );
            frames.extend(
                award_gather_exp(db.clone(), catalog.clone(), visit, zone_id, template_id).await?,
            );
            frames.extend(
                quests::engine::credit_and_publish(
                    db,
                    catalog,
                    visit,
                    quests::engine::Scope::default(),
                    move |_, task| task.gather_credits(template_id),
                )
                .await?,
            );
        }
    }
    Ok(frames)
}

async fn award_gather_exp(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    zone_id: u16,
    collection_id: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let previous_level = visit.character().Level;
    let gained_exp = tera_assets::collection_exp(1, previous_level);
    if gained_exp <= 0 {
        return Ok(Vec::new());
    }
    let progression = with_database(db.clone(), move |store| {
        let Some(current) = store.progression(owner).map_err(io::Error::other)? else {
            return Ok(None);
        };
        let next = crate::progression::calculate_progression(current, gained_exp, 0, class);
        store
            .save_progression(owner, next)
            .map_err(io::Error::other)?;
        Ok(Some(next))
    })
    .await?;
    let Some(progression) = progression else {
        return Ok(Vec::new());
    };
    crate::progression::record(
        owner,
        "gather",
        zone_id,
        collection_id.into(),
        gained_exp,
        progression,
    );
    let mut frames = visit.apply_progression(progression, gained_exp)?;
    if visit.character().Level > previous_level {
        frames.extend(quests::journal::skills(db, catalog, visit).await?);
    }
    Ok(frames)
}
