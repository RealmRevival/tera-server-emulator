// SPDX-License-Identifier: AGPL-3.0-only

//! NPC simulation storage benchmark for the ECS decision.
//!
//! Run with `cargo test --release -p tera-server npc_tick_storage -- --ignored --nocapture`.
//!
//! It compares three layouts doing the same steady-state perception work (aggressive NPCs, no
//! player in range, so no state changes and no packets):
//! - `registry`: the production `NpcRegistry::tick` (fat `SpawnedNpc` structs in one map per
//!   space, every NPC scans the players of its space);
//! - `aos`: the same perception checks over the existing `SpawnedNpc` map, which separates the
//!   layout cost from the rest of the production tick;
//! - `soa`: positions, spaces and radii in parallel vectors, the layout an ECS query iterates,
//!   still scanning every online player;
//! - `soa+bucket`: the same vectors with players grouped by world space.

// Parallel-vector loops index every column with the same entity index on purpose.
#![allow(clippy::needless_range_loop)]

use super::{presentation::Viewer, *};
use crate::online::Player;
use std::{hint::black_box, time::Instant as StdInstant};
use tokio::sync::mpsc;

const TICKS: u32 = 40;

/// Player id, zone, position and visible NPCs.
type FlatPlayer<'a> = (i32, i32, [f32; 3], &'a HashSet<u64>);
/// Player id, position and visible NPCs, grouped by zone.
type ZonePlayers<'a> = HashMap<i32, Vec<(i32, [f32; 3], &'a HashSet<u64>)>>;

pub(crate) fn player(id: i32, zone: i32, visible: HashSet<u64>) -> Player {
    let (mailbox, _) = mpsc::channel(1);
    let (work_mailbox, _) = mpsc::channel(1);
    Player {
        id,
        name: String::new(),
        zone,
        level: 1,
        // Far from every spawn so perception never triggers.
        x: 1.0e6,
        y: 1.0e6,
        z: 0.0,
        class: 0,
        race: 0,
        gender: 0,
        hp: 100,
        mp: 100,
        max_hp: 100,
        max_mp: 100,
        mana: Default::default(),
        incoming_stats: Default::default(),
        abnormalities: Default::default(),
        mailbox,
        work_mailbox,
        avatar: Arc::new(S_SPAWN_USER::default()),
        heading: 0,
        displayed: Default::default(),
        followers: Vec::new(),
        displayed_followers: Default::default(),
        pending_despawns: Vec::new(),
        visible_npcs: visible,
        shield: 0,
        great_shield: 0,
        owed_damage: 0,
        barrier: Default::default(),
        abnormality_damage: Default::default(),
        damage_guard: Default::default(),
        flying: false,
        soaring: None,
        unseated: false,
        reaction: None,
        reaction_gauge: Default::default(),
        instance: None,
        action: None,
        skill_hit_invincibility: None,
        block: Default::default(),
        block_toll: Default::default(),
        in_combat: false,
        pve_damaged_at: None,
        rivals_until: None,
        pve_cleared_at: None,
        resurrection: None,
        getting_up: false,
        mission: None,
        recent_skills: Default::default(),
        combo: Default::default(),
        feats: None,
        killer: None,
        duel: None,
        side: None,
    }
}

pub(super) fn build(
    spaces: i32,
    npcs_per_space: usize,
    players_per_space: i32,
) -> (NpcRegistry, Players) {
    let directory = tempfile::tempdir().unwrap();
    let rules = directory.path().join("rules.json");
    let spawns: Vec<String> = (1..=spaces)
        .flat_map(|zone| {
            (0..npcs_per_space).map(move |i| {
                let (x, y) = ((i % 100) as f32 * 50.0, (i / 100) as f32 * 50.0);
                format!(r#"{{"ZoneId":{zone},"X":{x},"Y":{y},"Z":0}}"#)
            })
        })
        .collect();
    std::fs::write(
        &rules,
        format!(
            r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":501}},"MaxHp":1000,"Spawns":[{}]}}]}}"#,
            spawns.join(",")
        ),
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let mut registry = NpcRegistry::default();
    for zone in 1..=spaces {
        registry.ensure_space(WorldSpace::Shared(zone), &catalog);
    }
    for npc in registry.npcs.values_mut() {
        npc.passive = false;
        npc.template.is_villager = false;
        npc.template.behavior.aggressive = true;
        npc.template.behavior.aggro_radius = 300.0;
        npc.template.behavior.alert_radius = 600.0;
    }
    let players = Players::default();
    {
        let mut online = players.lock();
        let mut id = 1;
        for zone in 1..=spaces {
            let visible: HashSet<u64> = registry
                .npcs
                .values()
                .filter(|npc| npc.space == WorldSpace::Shared(zone))
                .map(|npc| npc.game_id)
                .collect();
            for _ in 0..players_per_space {
                online.players.insert(id, player(id, zone, visible.clone()));
                id += 1;
            }
        }
    }
    (registry, players)
}

/// Perception data in parallel vectors, as an ECS archetype stores it.
struct Soa {
    xyz: Vec<[f32; 3]>,
    zone: Vec<i32>,
    aggro_sq: Vec<f32>,
    alert_sq: Vec<f32>,
    target: Vec<Option<i32>>,
}

impl Soa {
    fn from(registry: &NpcRegistry) -> Self {
        let npcs: Vec<&SpawnedNpc> = registry.npcs.values().collect();
        Self {
            xyz: npcs.iter().map(|npc| npc.xyz).collect(),
            zone: npcs.iter().map(|npc| npc.space.zone_id()).collect(),
            aggro_sq: npcs
                .iter()
                .map(|npc| npc.template.behavior.aggro_radius.powi(2))
                .collect(),
            alert_sq: npcs
                .iter()
                .map(|npc| npc.template.behavior.alert_radius.powi(2))
                .collect(),
            target: vec![None; npcs.len()],
        }
    }

    /// Same checks as the registry's perception step: space, life, visibility, nearest in range.
    fn tick(&mut self, players: &[FlatPlayer<'_>], ids: &[u64]) {
        for i in 0..self.xyz.len() {
            let radius = self.aggro_sq[i].max(self.alert_sq[i]);
            let nearest = players
                .iter()
                .filter(|(_, zone, _, visible)| *zone == self.zone[i] && visible.contains(&ids[i]))
                .map(|(id, _, xyz, _)| (*id, dist_sq_3d(self.xyz[i], *xyz)))
                .filter(|(_, d)| *d <= radius)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            self.target[i] = nearest.map(|(id, _)| id);
        }
    }

    fn tick_bucketed(&mut self, by_zone: &ZonePlayers<'_>, ids: &[u64]) {
        for i in 0..self.xyz.len() {
            let radius = self.aggro_sq[i].max(self.alert_sq[i]);
            let nearest = by_zone.get(&self.zone[i]).and_then(|players| {
                players
                    .iter()
                    .filter(|(_, _, visible)| visible.contains(&ids[i]))
                    .map(|(id, xyz, _)| (*id, dist_sq_3d(self.xyz[i], *xyz)))
                    .filter(|(_, d)| *d <= radius)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
            });
            self.target[i] = nearest.map(|(id, _)| id);
        }
    }
}

/// Perception only, over the production storage.
fn aos_tick(registry: &mut NpcRegistry, players: &[FlatPlayer<'_>]) {
    for npc in registry.npcs.values_mut() {
        let behavior = &npc.template.behavior;
        let radius = (behavior.aggro_radius * behavior.aggro_radius)
            .max(behavior.alert_radius * behavior.alert_radius);
        let nearest = players
            .iter()
            .filter(|(_, zone, _, visible)| {
                *zone == npc.space.zone_id() && visible.contains(&npc.game_id)
            })
            .map(|(id, _, xyz, _)| (*id, dist_sq_3d(npc.xyz, *xyz)))
            .filter(|(_, d)| *d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        npc.alert_target = nearest.map(|(id, _)| id);
    }
}

fn per_tick(mut run: impl FnMut()) -> f64 {
    for _ in 0..3 {
        run();
    }
    let start = StdInstant::now();
    for _ in 0..TICKS {
        run();
    }
    start.elapsed().as_secs_f64() * 1e6 / f64::from(TICKS)
}

#[test]
#[ignore = "benchmark; run in release with --ignored --nocapture"]
fn npc_tick_storage() {
    println!(
        "spaces npcs/space players/space | total_npcs | registry_us aos_us soa_us soa+bucket_us"
    );
    for (spaces, npcs_per_space, players_per_space) in [
        (1, 100, 1),
        (1, 1_000, 10),
        (32, 30, 1),
        (32, 300, 1),
        (32, 300, 5),
        (100, 300, 2),
    ] {
        let (mut registry, players) = build(spaces, npcs_per_space, players_per_space);
        let usage = Usage::default();
        let registry_us = per_tick(|| registry.tick(&players, &usage, None));
        if npcs_per_space * spaces as usize >= 9_600 {
            emu_telemetry::reset();
            emu_telemetry::enable(true);
            let profiled_us = per_tick(|| registry.tick(&players, &usage, None));
            emu_telemetry::enable(false);
            println!(
                "profile {spaces}x{npcs_per_space}x{players_per_space}: {profiled_us:.1} us/tick profiled vs {registry_us:.1} unprofiled
{}",
                emu_telemetry::report()
            );
        }

        let ids: Vec<u64> = registry.npcs.keys().copied().collect();
        let mut soa = Soa::from(&registry);
        let online = players.lock();
        let flat: Vec<_> = online
            .players
            .values()
            .map(|p| (p.id, p.zone, [p.x, p.y, p.z], &p.visible_npcs))
            .collect();
        let soa_us = per_tick(|| {
            soa.tick(&flat, &ids);
            black_box(&soa.target);
        });
        let mut aos = std::mem::take(&mut registry.npcs);
        let aos_us = per_tick(|| {
            let mut view = NpcRegistry {
                npcs: std::mem::take(&mut aos),
                ..Default::default()
            };
            aos_tick(&mut view, &flat);
            aos = std::mem::take(&mut view.npcs);
        });
        black_box(&aos);
        let mut by_zone: HashMap<i32, Vec<_>> = HashMap::new();
        for p in online.players.values() {
            by_zone
                .entry(p.zone)
                .or_default()
                .push((p.id, [p.x, p.y, p.z], &p.visible_npcs));
        }
        let bucket_us = per_tick(|| {
            soa.tick_bucketed(&by_zone, &ids);
            black_box(&soa.target);
        });
        println!(
            "{spaces:>6} {npcs_per_space:>10} {players_per_space:>13} | {:>10} | {registry_us:>11.1} {aos_us:>6.1} {soa_us:>6.1} {bucket_us:>13.1}",
            ids.len()
        );
    }
}

/// Opens every map of the shared world with somebody among most of its villagers, and prints what
/// the people there cost: the tick, and the packets of one player who logs in or runs by.
#[test]
#[ignore = "benchmark over a locally generated GF 115.02 catalog; run in release"]
fn every_map_open() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let mut catalog = RuntimeCatalog::load(&path).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let zones: std::collections::BTreeSet<_> =
        catalog.combat.all_spawns().map(|(zone, _)| zone).collect();
    let mut registry = NpcRegistry::default();
    let known = HashMap::new();
    let viewer = Viewer::new(&catalog, &known, super::tests::anyone());
    // What a character without quests sees: whom quests hide is not in view, near or far.
    let shown = |npc: &SpawnedNpc, at| viewer.sees(npc) && !npc.out_of_view(at);
    let mut places = Vec::new();
    for &zone in &zones {
        let space = WorldSpace::Shared(zone);
        registry.ensure_space(space, &catalog);
        let villagers = || {
            let there = registry.npcs.within(space);
            there.filter(|npc| npc.template.is_villager)
        };
        let company = |at| villagers().filter(|npc| shown(npc, at)).count();
        if let Some(npc) = villagers().max_by_key(|npc| company(npc.xyz)) {
            places.push((company(npc.xyz), zone, npc.xyz));
        }
    }
    places.sort_by_key(|place| std::cmp::Reverse((place.0, place.1)));
    let players = Players::default();
    for (id, &(_, zone, at)) in (1..).zip(&places) {
        let there: Vec<_> = registry.npcs.within(WorldSpace::Shared(zone)).collect();
        let seen = |at: [f32; 3]| there.iter().filter(move |npc| shown(npc, at));
        let visible: HashSet<u64> = seen(at).map(|npc| npc.game_id).collect();
        if id <= 12 {
            let packets = seen(at).map(|npc| npc.spawn_packet().encode().unwrap().len());
            let login: usize = packets.sum();
            // A run of 8,000 units straight through the place, looking around every 250.
            let (mut known, mut most) = (HashSet::new(), 0);
            for step in -16..=16 {
                let [x, y, z] = at;
                let before = known.len();
                known.extend(seen([x + 250.0 * step as f32, y, z]).map(|npc| npc.game_id));
                if step > -16 {
                    most = most.max(known.len() - before);
                }
            }
            println!(
                "map {zone}: {} NPCs in view at {at:?}, {login} bytes; a run shows {}, at most {most} at once",
                visible.len(),
                known.len()
            );
        }
        let mut one = player(id, zone, visible);
        [one.x, one.y, one.z] = at;
        players.lock().players.insert(id, one);
    }
    let count = registry.npcs.values().count();
    let (usage, start) = (Usage::default(), Instant::now());
    let mut times: Vec<f64> = (0..200)
        .map(|tick| {
            let now = start + Duration::from_millis(100 * tick);
            let begun = StdInstant::now();
            registry.tick_at(&players, &usage, None, now);
            begun.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "{count} NPCs, {} maps with a player each: tick {:.1} ms at best, {:.1} median, {:.1} p95",
        places.len(),
        times[0],
        times[100],
        times[190]
    );
}
