// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tera_assets::{
    GiftBag, constant, effects::AbnormalityEffectType, gathering_tool, gift_bags, node_kind,
    node_sets,
};
use tera_database::{ProductionRules, SavedQuest};
use tera_datacenter::{GatheringNode, QuestPosition, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    damage::{Roll, SplitMix},
    handlers::interactions::within_reach,
    inventory,
    npcs::{WorldNpcs, WorldSpace},
    party::DropOwners,
    persistence::{Database, with_database},
    quests,
    social::system_message,
    world::Visit,
};

/// How far away players see nodes that everybody can gather (emulator choice).
const SIGHT: f32 = 3_000.0;
/// How much farther a node may be that they see already, so that it does not flicker.
const LINGER: f32 = 500.0;
/// How often a player looks for nodes that came, went or got near.
const LOOK: Duration = Duration::from_secs(1);
/// How long after its end a gathering that nobody finished still keeps others away.
const GRACE: Duration = Duration::from_secs(2);
/// How long a finished one keeps them away while the store takes the points.
const SETTLING: Duration = Duration::from_secs(60);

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

#[derive(Clone, Copy)]
enum AttemptTarget {
    Configured(usize),
    Quest(usize),
    Shared(SharedNode),
}

/// A node that everybody sees.
#[derive(Clone, Copy)]
struct SharedNode {
    id: u64,
    collection: i32,
    space: WorldSpace,
    xyz: [f32; 3],
}

struct Attempt {
    target: AttemptTarget,
    finishes: Instant,
}

#[derive(Default)]
pub struct Gathering {
    nodes: Vec<Node>,
    quest_nodes: Vec<QuestNode>,
    /// The nodes for everybody on the player's screen.
    shared: HashMap<u64, SharedNode>,
    look_at: Option<Instant>,
    attempt: Option<Attempt>,
}

/// The production points as the client knows them. They stay over a change of the map.
#[derive(Default)]
pub struct Production {
    points: i32,
    /// When they are counted again.
    count_at: Option<Instant>,
}

impl Production {
    pub fn deadline(&self) -> Option<Instant> {
        self.count_at
    }
}

impl Gathering {
    pub async fn load(
        db: Database,
        catalog: &RuntimeCatalog,
        owner: i32,
        zone: i32,
    ) -> io::Result<Self> {
        let looks = !node_sets(zone).is_empty();
        let now = Instant::now();
        let look_at = looks.then_some(now);
        let rules = catalog.gathering_nodes(zone);
        if rules.is_empty() {
            return Ok(Self {
                look_at,
                ..Default::default()
            });
        }
        let (cooldowns, now_ms) = with_database(db, move |db| {
            let cooldowns = db.gathering_cooldowns(owner).map_err(io::Error::other)?;
            Ok((cooldowns, db.clock().now_ms()))
        })
        .await?;
        let cooldowns: HashMap<_, _> = cooldowns.into_iter().collect();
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
            look_at,
            ..Default::default()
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

    /// When the player looks around for the nodes of everybody again.
    pub fn look_at(&self) -> Option<Instant> {
        self.look_at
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

    fn is_out_of_range(&self, location: (i32, [f32; 3])) -> bool {
        self.attempt
            .as_ref()
            .is_some_and(|attempt| match attempt.target {
                AttemptTarget::Configured(slot) => !self.nodes[slot].in_range(location),
                AttemptTarget::Quest(slot) => !self.quest_nodes[slot].in_range(location),
                AttemptTarget::Shared(node) => !node.in_range(location),
            })
    }

    fn cancel(&mut self, user: u64, result: i32) -> io::Result<Vec<Vec<u8>>> {
        self.attempt
            .take()
            .map(|attempt| {
                let visible_id = match attempt.target {
                    AttemptTarget::Configured(slot) => self.nodes[slot].visible_id.unwrap(),
                    AttemptTarget::Quest(slot) => self.quest_nodes[slot].visible_id.unwrap(),
                    AttemptTarget::Shared(node) => node.id,
                };
                finish_packet(user, visible_id, result).map(|frame| vec![frame])
            })
            .unwrap_or_else(|| Ok(Vec::new()))
    }
}

impl SharedNode {
    fn in_range(&self, (zone, xyz): (i32, [f32; 3])) -> bool {
        self.space.zone_id() == zone && in_pick_range(xyz, self.xyz)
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
    // Quests count the nodes of everybody too, so those need no others.
    let own = |&(id, _): &(i32, _)| node_kind(id).is_none();
    for (template_id, positions) in catalog.quest_collections().filter(own) {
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
            return cancel(visit, 1);
        }
    }
    if code != opcode::C_COLLECTION_PICKSTART
        || packet.len() != 12
        || visit.gathering.attempt.is_some()
        || visit.vitals().hp <= 0
    {
        return Ok(Vec::new());
    }
    if is_disturbed(visit) || visit.combat.in_combat() {
        return system_message("SMT_COLLECTION_COOLTIMED_SKILL", &[]);
    }
    let id = C_COLLECTION_PICKSTART::decode(packet)?.GameId;
    let location = visit.location();
    if let Some(&node) = visit.gathering.shared.get(&id) {
        return begin_shared(visit, node);
    }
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
        let duration = own_time(visit, duration, None);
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

fn random() -> SplitMix {
    SplitMix(getrandom::u64().unwrap_or_default())
}

/// Ends the running pick. Nothing was gathered, and it costs nothing.
fn cancel(visit: &mut Visit, result: i32) -> io::Result<Vec<Vec<u8>>> {
    let target = visit
        .gathering
        .attempt
        .as_ref()
        .map(|attempt| attempt.target);
    let user = visit.game_id();
    let frames = visit.gathering.cancel(user, result)?;
    if let Some(AttemptTarget::Shared(node)) = target {
        let player = visit.character().Id;
        visit
            .online()
            .lock()
            .nodes
            .release(node.space, node.id, player);
        for frame in &frames {
            visit.broadcast_space_except(frame);
        }
    }
    Ok(frames)
}

/// Whether the player cannot gather now. A hit that does not stagger is no reason: Unknown, since
/// the client data does not tell.
fn is_disturbed(visit: &Visit) -> bool {
    visit.vitals().hp <= 0
        || visit.combat.active_skill_id().is_some()
        || visit.mount_id != 0
        || visit.airborne()
        || visit.reacting().is_some()
}

/// Ends the pick of a player who died, was staggered, began a skill or got on a mount.
pub fn settle(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if visit.gathering.in_progress() && is_disturbed(visit) {
        return cancel(visit, 0);
    }
    Ok(Vec::new())
}

/// Leaves a node to others at once when its player goes somewhere else or logs out.
pub(crate) fn let_go(visit: &mut Visit) {
    let attempt = visit.gathering.attempt.take();
    if let Some(AttemptTarget::Shared(node)) = attempt.map(|attempt| attempt.target) {
        let player = visit.character().Id;
        visit
            .online()
            .lock()
            .nodes
            .release(node.space, node.id, player);
    }
}

/// Ends the pick when the player leaves the node.
pub fn on_movement(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let location = visit.location();
    if visit.gathering.is_out_of_range(location) {
        return cancel(visit, 0);
    }
    Ok(Vec::new())
}

/// How long the player gathers what takes `duration` with nothing: the tool in use takes seconds
/// off it, and then talents, accessories and scrolls their shares, which add up. Nodes of quests
/// have no `skill` that tools are for.
fn own_time(visit: &Visit, duration: Duration, skill: Option<i32>) -> Duration {
    let catalog = visit.catalog_handle();
    let tools = visit
        .active_abnormalities()
        .into_iter()
        .filter(|&(id, _)| skill.is_some_and(|skill| gathering_tool(id).contains(&skill)));
    // The client data counts in hundredths of a second.
    let saved: f64 = tools
        .filter_map(|(id, _)| {
            catalog.abnormality_effect_value(id, AbnormalityEffectType::GatheringTool)
        })
        .map(|points| f64::from(points) / 100.0)
        .sum();
    let share = catalog.passive_gathering_share(&visit.active_passivity_ids(), skill)
        + (1.0 - visit.boost(AbnormalityEffectType::GatheringTime));
    let left = (duration.as_secs_f64() - saved).max(0.0) * (1.0 - share).max(0.0);
    let least = constant("least_gathering_sec").min(duration.as_secs_f64());
    Duration::from_millis((left.max(least) * 1_000.0).round() as u64)
}

fn begin_shared(visit: &mut Visit, node: SharedNode) -> io::Result<Vec<Vec<u8>>> {
    let Some(kind) = node_kind(node.collection) else {
        return Ok(Vec::new());
    };
    if !node.in_range(visit.location()) {
        return Ok(Vec::new());
    }
    if visit.production.points < kind.points {
        return system_message("SMT_YOU_CANT_COLLECTION_NOT_ENOUGH_FATIGUE", &[]);
    }
    let now = Instant::now();
    let duration = Duration::from_millis(u64::from(kind.gather_ms));
    let duration = own_time(visit, duration, Some(kind.skill));
    let (player, until) = (visit.character().Id, now + duration + GRACE);
    let begun = visit
        .online()
        .lock()
        .nodes
        .begin(node.space, node.id, player, now, until);
    match begun {
        // Somebody was faster; the next look takes it off the screen.
        None => return Ok(Vec::new()),
        Some(false) => return system_message("SMT_COLLECTION_OTHER_PARTY_OCCUPIED", &[]),
        Some(true) => {}
    }
    visit.gathering.attempt = Some(Attempt {
        target: AttemptTarget::Shared(node),
        finishes: now + duration,
    });
    let frame = S_COLLECTION_PICKSTART {
        User: visit.game_id(),
        Collection: node.id,
        Duration: duration.as_millis() as i64,
    }
    .encode()?;
    visit.broadcast_space_except(&frame);
    Ok(vec![frame])
}

pub(crate) fn production_rules(online: bool) -> ProductionRules {
    let every = if online {
        "production_points_growth_online_sec"
    } else {
        "production_points_growth_offline_sec"
    };
    ProductionRules {
        most: constant("production_points_most") as i32,
        first: constant("production_points_first") as i32,
        growth: constant("production_points_growth") as i32,
        every_s: constant(every) as i64,
    }
}

impl Production {
    /// Takes over what is left after points were spent, and tells the client.
    pub(crate) fn changed(&mut self, points: i32) -> io::Result<Vec<u8>> {
        self.points = points;
        points_frame(points)
    }
}

fn points_frame(points: i32) -> io::Result<Vec<u8>> {
    S_FATIGABILITY_POINT {
        Most: production_rules(true).most,
        Points: points,
        ..Default::default()
    }
    .encode()
}

/// Counts what the account's points grew by while the character was away.
pub async fn on_login(db: Database, visit: &mut Visit) -> io::Result<Vec<u8>> {
    let owner = visit.character().Id;
    let points = with_database(db, move |store| {
        store
            .change_production(
                owner,
                production_rules(false),
                production_rules(true).every_s,
            )
            .map_err(io::Error::other)
    })
    .await?;
    visit.production = Production {
        points,
        count_at: Some(Instant::now() + next_count()),
    };
    points_frame(points)
}

/// Counts the time online before a logout.
pub(crate) fn on_logout(store: &mut tera_database::Store, owner: i32) {
    let (online, away) = (production_rules(true), production_rules(false));
    if let Err(error) = store.change_production(owner, online, away.every_s) {
        tracing::error!("Failed to count production points: {error}");
    }
}

/// The points as they are in the store, for the client if they differ from what it knows.
pub async fn count_points(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let points = with_database(db, move |store| {
        store
            .production_points(owner, production_rules(true))
            .map_err(io::Error::other)
    })
    .await?;
    let known = std::mem::replace(
        &mut visit.production,
        Production {
            points,
            count_at: Some(Instant::now() + next_count()),
        },
    );
    if known.points == points {
        return Ok(Vec::new());
    }
    Ok(vec![points_frame(points)?])
}

/// How long the points of somebody online stay the same.
fn next_count() -> Duration {
    Duration::from_secs(production_rules(true).every_s as u64)
}

/// Shows the nodes for everybody that got near and takes away those that are gone or far.
pub fn look(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let now = Instant::now();
    visit.gathering.look_at = Some(now + LOOK);
    let xyz = visit.location().1;
    let (space, me) = (visit.world_space(), visit.character().Id);
    let mut frames = Vec::new();
    let (near, gone) = {
        let mut online = visit.online().lock();
        let near = online
            .nodes
            .near((space, me), xyz, SIGHT + LINGER, now, &mut random());
        let stays = |id: &u64| near.iter().any(|node| node.id == *id);
        let gone: Vec<_> = visit
            .gathering
            .shared
            .keys()
            .filter(|id| !stays(id))
            .map(|&id| (id, !online.nodes.stands(space, id)))
            .collect();
        (near, gone)
    };
    for (id, collected) in gone {
        visit.gathering.shared.remove(&id);
        let gone = S_DESPAWN_COLLECTION {
            GameId: id,
            Collected: collected,
        };
        frames.push(gone.encode()?);
    }
    for node in near {
        let [x, y, z] = node.place.xyz;
        if visit.gathering.shared.contains_key(&node.id) || (x - xyz[0]).hypot(y - xyz[1]) > SIGHT {
            continue;
        }
        frames.push(
            S_SPAWN_COLLECTION {
                GameId: node.id,
                TemplateId: node.collection,
                X: x,
                Y: y,
                Z: z,
                Heading: node.place.heading,
                ..Default::default()
            }
            .encode()?,
        );
        let shared = SharedNode {
            id: node.id,
            collection: node.collection,
            space,
            xyz: node.place.xyz,
        };
        visit.gathering.shared.insert(node.id, shared);
    }
    Ok(frames)
}

/// What a gift gives this time, as item and amount.
fn unwrap(bags: &[GiftBag], rng: &mut impl Roll) -> Vec<(u32, i32)> {
    let mut goods = Vec::new();
    for bag in bags {
        if rng.unit() >= bag.chance {
            continue;
        }
        let mut left = rng.unit();
        let found = bag.items.iter().find(|item| {
            left -= item.chance;
            left < 0.0
        });
        if let Some(found) = found {
            goods.push((found.item, rng.between(found.min, found.max)));
        }
    }
    goods
}

/// The end of a pick from a node for everybody: it takes production points, and the goods lie on
/// the ground as loot of the player.
async fn finish_shared(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    node: SharedNode,
) -> io::Result<Vec<Vec<u8>>> {
    let (user, player) = (visit.game_id(), visit.character().Id);
    let kind = node_kind(node.collection).copied();
    let kind = kind.filter(|_| !is_disturbed(visit) && node.in_range(visit.location()));
    // Nobody else gets the node while the store takes the points.
    let now = Instant::now();
    let kind = kind.filter(|_| {
        let mut online = visit.online().lock();
        let until = now + SETTLING;
        online.nodes.begin(node.space, node.id, player, now, until) == Some(true)
    });
    let left = match kind {
        Some(kind) => {
            with_database(db.clone(), move |store| {
                store
                    .spend_production_points(player, production_rules(true), kind.points)
                    .map_err(io::Error::other)
            })
            .await?
        }
        None => None,
    };
    let mut rng = random();
    let gift = {
        let mut online = visit.online().lock();
        if left.is_none() {
            online.nodes.release(node.space, node.id, player);
        }
        left.and_then(|_| {
            online
                .nodes
                .collect(node.space, node.id, player, now, &mut rng)
        })
    };
    let (Some(kind), Some(left), Some(gift)) = (kind, left, gift) else {
        let end = finish_packet(user, node.id, 0)?;
        visit.broadcast_space_except(&end);
        let mut frames = vec![end];
        // Another character of the account may have spent them meanwhile.
        if kind.is_some() && left.is_none() {
            frames.extend(count_points(db, visit).await?);
            frames.extend(system_message(
                "SMT_YOU_CANT_COLLECTION_NOT_ENOUGH_FATIGUE",
                &[],
            )?);
        }
        return Ok(frames);
    };
    visit.gathering.shared.remove(&node.id);
    let plentiful = rng.unit() < kind.plentiful_chance;
    let gift = if plentiful { kind.plentiful_gift } else { gift };
    let end = S_COLLECTION_PICKEND {
        User: user,
        Collection: node.id,
        Type: 3,
        Critical: plentiful,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&end);
    let mut frames = vec![
        end,
        S_DESPAWN_COLLECTION {
            GameId: node.id,
            Collected: true,
        }
        .encode()?,
        visit.production.changed(left)?,
    ];
    // They are for who gathered them, whatever the party's rule.
    let owners = DropOwners {
        players: vec![player],
        party: None,
    };
    let space = visit.world_space();
    let name = visit.character().Name.clone();
    for (index, goods) in unwrap(gift_bags(gift), &mut rng).into_iter().enumerate() {
        // Side by side, so that they do not lie on one spot.
        let (sin, cos) = (index as f32 * 1.8).sin_cos();
        let [x, y, z] = node.xyz;
        let at = [x + 24.0 * cos, y + 24.0 * sin, z];
        let drop = npcs
            .lock()
            .place_drop(space, at, (&owners, &name), goods, 0)?;
        visit.broadcast_space_except(&drop);
        frames.push(drop);
    }
    let (zone, collection) = (node.space.zone_id() as u16, node.collection);
    // Grade 2: the experience grows up to level 70.
    frames.extend(award_gather_exp(db.clone(), catalog.clone(), visit, zone, collection, 2).await?);
    frames.extend(
        quests::engine::credit_and_publish(
            db,
            catalog,
            visit,
            quests::engine::Scope::default(),
            move |_, task| task.gather_credits(collection),
        )
        .await?,
    );
    Ok(frames)
}

pub async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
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
        AttemptTarget::Shared(node) => {
            frames.extend(finish_shared(db, catalog, npcs, visit, node).await?);
        }
        AttemptTarget::Configured(slot) => {
            let node = &mut visit.gathering.nodes[slot];
            let visible_id = node.visible_id.unwrap();
            if !alive || !node.in_range(location) {
                frames.push(finish_packet(user, visible_id, 0)?);
                return Ok(frames);
            }
            let rule = node.rule;
            let (item, amount) = rule.reward();
            let (granted, slots) = with_database(db.clone(), move |db| {
                let now_ms = db.clock().now_ms();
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
                        1,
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
                frames.extend(inventory::changed_slot_frames(slots)?);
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
                award_gather_exp(db.clone(), catalog.clone(), visit, zone_id, template_id, 1)
                    .await?,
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
    grade: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let who = vec![visit.character().Id];
    let deed = tera_assets::GuildDeed::Gathering;
    crate::handlers::guild::quests::deed(db.clone(), visit.online(), &catalog, who, deed).await?;
    let gained_exp = tera_assets::collection_exp(grade, visit.character().Level);
    let source = ("gather", zone_id, i64::from(collection_id));
    award_exp(db, catalog, visit, source, gained_exp).await
}

/// Gives experience that comes from no fight; `source` names its kind, zone and number.
pub(crate) async fn award_exp(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (kind, zone_id, id): (&str, u16, i64),
    gained_exp: i64,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let previous_level = visit.character().Level;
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
    crate::progression::record(owner, kind, zone_id, id, gained_exp, progression);
    let mut frames = visit.apply_progression(progression, gained_exp)?;
    if visit.character().Level > previous_level {
        frames.extend(quests::journal::skills(db, catalog, visit).await?);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{npcs::NpcRegistry, online::Players, party};
    use parking_lot::Mutex;
    use tera_database::Store;
    use tera_protocol::frame;

    const ANCIENTS: i32 = 7001;
    const VERIDIA_ROOT: i32 = 3;

    struct World {
        db: Database,
        players: Players,
        parties: party::Parties,
        npcs: WorldNpcs,
        catalog: Arc<RuntimeCatalog>,
        temp: tempfile::TempDir,
    }

    impl World {
        fn new(files: &[(&str, &str)]) -> Self {
            let temp = tempfile::tempdir().unwrap();
            for (name, text) in files {
                std::fs::write(temp.path().join(name), text).unwrap();
            }
            let store = Store::open(&temp.path().join("test.db")).unwrap();
            let db: Database = Arc::new(Mutex::new(store));
            for (account, name) in [("first", "Alice"), ("second", "Boris")] {
                let user = C_CREATE_USER {
                    Name: name.into(),
                    ..Default::default()
                };
                assert!(db.lock().create(account, &user).unwrap());
            }
            Self {
                db,
                players: Players::default(),
                parties: party::Parties::default(),
                npcs: Arc::new(Mutex::new(NpcRegistry::default())),
                catalog: Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap()),
                temp,
            }
        }

        /// The character at `xyz` in the Ancient Plains, after its first look around.
        async fn enter(&self, account: &str, id: i32, xyz: [f32; 3]) -> (Visit, Vec<Vec<u8>>) {
            let select = frame(opcode::C_SELECT_USER, &id.to_le_bytes()).unwrap();
            let visit = Visit::select(
                self.db.clone(),
                self.players.clone(),
                self.parties.clone(),
                Arc::default(),
                self.catalog.clone(),
                account.into(),
                &select,
            );
            let mut visit = visit.await.unwrap().unwrap();
            visit.begin_at(ANCIENTS, xyz, 0);
            visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
            let load = Gathering::load(self.db.clone(), &self.catalog, id, ANCIENTS);
            visit.gathering = load.await.unwrap();
            assert!(visit.gathering.look_at().is_some());
            let points = on_login(self.db.clone(), &mut visit).await.unwrap();
            let mut frames = look(&mut visit).unwrap();
            frames.push(points);
            (visit, frames)
        }

        /// The running pick ends now.
        async fn finish(&self, visit: &mut Visit) -> Vec<Vec<u8>> {
            visit.gathering.attempt.as_mut().unwrap().finishes = Instant::now();
            let (db, catalog) = (self.db.clone(), self.catalog.clone());
            tick(db, catalog, &self.npcs, visit).await.unwrap()
        }

        /// Where some Veridia Root stands.
        fn root(&self) -> [f32; 3] {
            let (now, mut rng) = (Instant::now(), SplitMix(2));
            let mut online = self.players.lock();
            let all = online.nodes.near(
                (WorldSpace::Shared(ANCIENTS), 1),
                [0.0; 3],
                1.0e6,
                now,
                &mut rng,
            );
            let root = all.iter().find(|node| node.collection == VERIDIA_ROOT);
            root.unwrap().place.xyz
        }

        fn points(&self, owner: i32) -> i32 {
            let rules = production_rules(true);
            self.db.lock().production_points(owner, rules).unwrap()
        }
    }

    fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
        let ours = frames
            .iter()
            .filter(|frame| u16::from_le_bytes([frame[2], frame[3]]) == P::OPCODE);
        ours.map(|frame| P::decode(frame).unwrap()).collect()
    }

    fn pick(visit: &mut Visit, id: u64) -> Vec<Vec<u8>> {
        let packet = C_COLLECTION_PICKSTART { GameId: id }.encode().unwrap();
        dispatch(visit, opcode::C_COLLECTION_PICKSTART, &packet).unwrap()
    }

    /// A player beside a Veridia Root, which it sees.
    async fn beside(world: &World, account: &str, id: i32) -> (Visit, S_SPAWN_COLLECTION) {
        let [x, y, z] = world.root();
        let (visit, frames) = world.enter(account, id, [x + 40.0, y, z]).await;
        let nodes = all::<S_SPAWN_COLLECTION>(&frames);
        let node = nodes
            .iter()
            .find(|node| [node.X, node.Y, node.Z] == [x, y, z]);
        (visit, node.unwrap().clone())
    }

    #[tokio::test]
    async fn tools_scrolls_and_talents_make_gathering_faster() {
        // A sickle, a pick, a scroll, and a sickle nobody has that leaves no time at all.
        let world = World::new(&[(
            "abnormalities.json",
            r#"[{"Id":70300,"Kind":1,"DurationMs":60000,"TooltipValues":[{"EffectType":364,"Value":200.0}]},
                {"Id":70310,"Kind":2,"DurationMs":60000,"TooltipValues":[{"EffectType":364,"Value":200.0}]},
                {"Id":4660,"Kind":3,"DurationMs":60000,"TooltipValues":[{"EffectType":35,"Value":0.6}]},
                {"Id":70305,"Kind":4,"DurationMs":60000,"TooltipValues":[{"EffectType":364,"Value":1400.0}]}]"#,
        )]);
        let (mut alice, node) = beside(&world, "first", 1).await;
        // The root is a plant, so the pick does nothing for it.
        for (id, wanted) in [
            (70_310, 15_000),
            (70_300, 13_000),
            (4_660, 7_800),
            (70_305, 2_000),
        ] {
            alice.apply_abnormality(id, 60_000).unwrap();
            let begun = all::<S_COLLECTION_PICKSTART>(&pick(&mut alice, node.GameId));
            assert_eq!(begun[0].Duration, wanted, "with {id}");
            cancel(&mut alice, 0).unwrap();
        }
        // Ten seconds are ten, whatever is in the hand, for a node that only a quest needs.
        let all_day = Duration::from_secs(10);
        let faster = own_time(&alice, all_day, None);
        assert_eq!(faster, Duration::from_secs(6));
    }

    #[tokio::test]
    async fn a_node_is_gathered_once_by_one_of_two_players() {
        let world = World::new(&[]);
        let (mut alice, node) = beside(&world, "first", 1).await;
        let at = [node.X, node.Y + 40.0, node.Z];
        let (mut boris, frames) = world.enter("second", 2, at).await;
        // Both see the same nodes, and only those around them.
        let seen = all::<S_SPAWN_COLLECTION>(&frames);
        assert!(seen.contains(&node));
        let far = |node: &S_SPAWN_COLLECTION| (node.X - at[0]).hypot(node.Y - at[1]) > SIGHT;
        assert!(!seen.iter().any(far));

        let begun = all::<S_COLLECTION_PICKSTART>(&pick(&mut alice, node.GameId));
        assert_eq!(
            (begun[0].Collection, begun[0].Duration),
            (node.GameId, 15_000)
        );
        let taken = system_message("SMT_COLLECTION_OTHER_PARTY_OCCUPIED", &[]);
        assert_eq!(pick(&mut boris, node.GameId), taken.unwrap());

        let frames = world.finish(&mut alice).await;
        let end = &all::<S_COLLECTION_PICKEND>(&frames)[0];
        assert_eq!((end.Collection, end.Type), (node.GameId, 3));
        let points = &all::<S_FATIGABILITY_POINT>(&frames)[0];
        assert_eq!((points.Kind, points.Most, points.Points), (1, 4_000, 1_490));
        assert_eq!((world.points(1), world.points(2)), (1_490, 1_500));
        assert_eq!(all::<S_PLAYER_CHANGE_EXP>(&frames).len(), 1);
        // The goods lie beside it, for her.
        let drops = all::<S_SPAWN_DROPITEM>(&frames);
        assert!(!drops.is_empty());
        assert!(drops.iter().all(|drop| drop.Owners[0].PlayerId == 1));

        // It is gone for both, also for a client that asks again.
        assert!(pick(&mut alice, node.GameId).is_empty());
        let frames = look(&mut boris).unwrap();
        let gone = all::<S_DESPAWN_COLLECTION>(&frames);
        assert_eq!((gone[0].GameId, gone[0].Collected), (node.GameId, true));
        assert!(pick(&mut boris, node.GameId).is_empty());
    }

    #[tokio::test]
    async fn a_pick_that_does_not_end_costs_nothing() {
        let world = World::new(&[]);
        let (mut alice, node) = beside(&world, "first", 1).await;
        // From afar there is nothing to gather.
        alice.begin_at(ANCIENTS, [node.X + 900.0, node.Y, node.Z], 0);
        assert!(pick(&mut alice, node.GameId).is_empty());
        let near = [node.X + 40.0, node.Y, node.Z];
        for leaves in [true, false] {
            alice.begin_at(ANCIENTS, near, 0);
            assert_eq!(pick(&mut alice, node.GameId).len(), 1);
            let frames = if leaves {
                alice.begin_at(ANCIENTS, [node.X + 900.0, node.Y, node.Z], 0);
                on_movement(&mut alice).unwrap()
            } else {
                let stop = C_COLLECTION_PICKEND::default().encode().unwrap();
                dispatch(&mut alice, opcode::C_COLLECTION_PICKEND, &stop).unwrap()
            };
            let end = &all::<S_COLLECTION_PICKEND>(&frames)[0];
            assert!(end.Collection == node.GameId && end.Type != 3);
            assert!(!alice.gathering.in_progress());
        }
        assert_eq!(world.points(1), 1_500);
        // Somebody else can have it at once.
        let (mut boris, _) = world.enter("second", 2, near).await;
        assert_eq!(
            all::<S_COLLECTION_PICKSTART>(&pick(&mut boris, node.GameId)).len(),
            1
        );
    }

    #[tokio::test]
    async fn gathering_takes_production_points() {
        let world = World::new(&[]);
        let (mut alice, node) = beside(&world, "first", 1).await;
        // They are spent elsewhere while she gathers.
        pick(&mut alice, node.GameId);
        let spend = |points| {
            let rules = production_rules(true);
            let left = world.db.lock().spend_production_points(1, rules, points);
            left.unwrap()
        };
        assert_eq!(spend(1_495), Some(5));
        let frames = world.finish(&mut alice).await;
        assert_eq!(all::<S_COLLECTION_PICKEND>(&frames)[0].Type, 0);
        assert!(all::<S_SPAWN_DROPITEM>(&frames).is_empty() && world.points(1) == 5);
        // She learns what is left and why nothing came.
        assert_eq!(all::<S_FATIGABILITY_POINT>(&frames)[0].Points, 5);
        let few = system_message("SMT_YOU_CANT_COLLECTION_NOT_ENOUGH_FATIGUE", &[]);
        assert_eq!(frames.last(), few.unwrap().last());
        assert!(
            count_points(world.db.clone(), &mut alice)
                .await
                .unwrap()
                .is_empty()
        );
        // With too few she does not begin.
        drop(alice);
        let at = [node.X + 40.0, node.Y, node.Z];
        let (mut alice, frames) = world.enter("first", 1, at).await;
        assert_eq!(all::<S_FATIGABILITY_POINT>(&frames)[0].Points, 5);
        let few = system_message("SMT_YOU_CANT_COLLECTION_NOT_ENOUGH_FATIGUE", &[]);
        assert_eq!(pick(&mut alice, node.GameId), few.unwrap());
    }

    #[tokio::test]
    async fn nobody_gathers_while_busy() {
        let world = World::new(&[]);
        let (alice, node) = beside(&world, "first", 1).await;
        drop(alice);
        let busy = system_message("SMT_COLLECTION_COOLTIMED_SKILL", &[]).unwrap();
        type Change = fn(&mut Visit);
        let mount: Change = |visit| {
            visit.set_mount(12, 0).unwrap();
        };
        let skill: Change = |visit| {
            crate::combat::play_item_skill(visit, 60_401_100).unwrap();
        };
        let death: Change = |visit| {
            visit.change_vitals(|vitals| vitals.hp = 0).unwrap();
        };
        // Each of them ends a pick, and none begins meanwhile.
        for (change, answer) in [(mount, &busy[..]), (skill, &busy), (death, &[])] {
            let at = [node.X, node.Y, node.Z];
            let (mut alice, _) = world.enter("first", 1, at).await;
            let begun = pick(&mut alice, node.GameId);
            assert_eq!(all::<S_COLLECTION_PICKSTART>(&begun).len(), 1);
            assert!(settle(&mut alice).unwrap().is_empty());
            change(&mut alice);
            let frames = settle(&mut alice).unwrap();
            assert_eq!(all::<S_COLLECTION_PICKEND>(&frames)[0].Type, 0);
            assert!(!alice.gathering.in_progress());
            assert_eq!(pick(&mut alice, node.GameId), answer);
        }
        assert_eq!(world.points(1), 1_500);
    }

    #[tokio::test]
    async fn a_logout_leaves_the_node_and_counts_the_time_online() {
        let world = World::new(&[]);
        let (mut alice, node) = beside(&world, "first", 1).await;
        let at = [node.X, node.Y, node.Z];
        let (mut boris, _) = world.enter("second", 2, at).await;
        assert_eq!(pick(&mut alice, node.GameId).len(), 1);
        // Ten minutes online, wherever she was.
        world
            .db
            .lock()
            .spend_production_points(1, production_rules(true), 0)
            .unwrap();
        let path = world.temp.path().join("test.db");
        let sql = rusqlite::Connection::open(path).unwrap();
        sql.execute(
            "UPDATE account_production SET counted_at=counted_at-600",
            [],
        )
        .unwrap();
        alice.close(crate::party::Departure::Meant).await;
        assert_eq!(
            all::<S_COLLECTION_PICKSTART>(&pick(&mut boris, node.GameId)).len(),
            1
        );
        let points = "SELECT points FROM account_production WHERE account_name='first'";
        let points: i32 = sql.query_row(points, [], |row| row.get(0)).unwrap();
        assert_eq!(points, 1_530);
    }

    #[tokio::test]
    async fn a_party_does_not_share_what_one_gathers() {
        let world = World::new(&[]);
        let (mut alice, node) = beside(&world, "first", 1).await;
        let at = [node.X, node.Y, node.Z];
        let (_boris, _) = world.enter("second", 2, at).await;
        {
            let online = world.players.lock();
            let [leader, member] = [1, 2].map(|id| online.players[&id].clone());
            let mut parties = world.parties.lock();
            parties.gm_make_party(leader, vec![member]).unwrap();
        }
        assert!(alice.drop_owners().party.is_some());
        pick(&mut alice, node.GameId);
        let frames = world.finish(&mut alice).await;
        let drops = all::<S_SPAWN_DROPITEM>(&frames);
        assert!(!drops.is_empty());
        for drop in drops {
            let owners: Vec<_> = drop.Owners.iter().map(|owner| owner.PlayerId).collect();
            assert_eq!(owners, [1]);
        }
    }

    #[tokio::test]
    async fn a_quest_counts_the_nodes_of_everybody() {
        let places = r#"[{"TemplateId":3,"Locations":[{"ZoneId":7001,"X":0,"Y":0,"Z":0}]}]"#;
        let quests = r#"[{"QuestId":4013,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":13,"Objectives":[{"CollectionId":3,"RequiredCount":2}]}]}]"#;
        let world = World::new(&[("quest_collections.json", places), ("quests.json", quests)]);
        let start = tera_database::QuestStart {
            id: 4013,
            step: 1,
            target_count: 2,
        };
        world.db.lock().accept_quest(1, start).unwrap();
        let (mut alice, node) = beside(&world, "first", 1).await;
        let rows = world.db.lock().quest_journal(1).unwrap();
        // The quest brings no nodes of its own for a kind that grows for everybody.
        let own = sync_quest_collections(&world.catalog, &mut alice, &rows).unwrap();
        assert!(own.is_empty());
        pick(&mut alice, node.GameId);
        world.finish(&mut alice).await;
        assert_eq!(world.db.lock().quest_journal(1).unwrap()[0].progress, 1);
    }

    #[test]
    fn gifts_come_as_often_as_they_should() {
        let mut rng = SplitMix(11);
        let (mut roots, mut grass) = (0, 0);
        for _ in 0..20_000 {
            for (item, amount) in unwrap(gift_bags(3), &mut rng) {
                match item {
                    206_802 => {
                        assert!((3..=5).contains(&amount));
                        roots += 1;
                    }
                    206_800 => {
                        assert!((1..=2).contains(&amount));
                        grass += 1;
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(roots, 20_000);
        assert!((4_700..5_300).contains(&grass), "{grass}");
    }
}
