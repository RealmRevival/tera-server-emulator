// SPDX-License-Identifier: AGPL-3.0-only

use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

use tera_datacenter::{QuestNpc, RuntimeCatalog};
use tera_protocol::{packets::*, wire::Packet};
use tokio::sync::mpsc;

use super::super::{NpcRegistry, WorldSpace};
use crate::online::{Player, Players, WorkEvent};
use crate::party::CopyId;

pub(in crate::game::npcs) const ZONE: i32 = 9088;
pub(in crate::game::npcs) const BOSS: QuestNpc = QuestNpc {
    hunting_zone_id: 88,
    template_id: 5000,
};
pub(in crate::game::npcs) const DEVICE: QuestNpc = QuestNpc {
    hunting_zone_id: 88,
    template_id: 6000,
};
const IMMUNITY: u32 = 7_000_085;

/// A catalog with the Argon Predator's scene in miniature: below 80% HP the boss starts event
/// group 9 (message, invincibility, device spawn), walks a short way and roars; the device's
/// death kills the boss.
fn scene_catalog() -> RuntimeCatalog {
    catalog_with(SCENE)
}

/// The boss, its device and the given world content.
pub(in crate::game::npcs) fn catalog_with(world: &str) -> RuntimeCatalog {
    let immunity = format!(
        r#"[{{"Id":{IMMUNITY},"DurationMs":15000,"IsBuff":true,
            "Immunity":10}}]"#
    );
    catalog_of(world, &immunity)
}

/// The same with abnormalities of its own.
pub(in crate::game::npcs) fn catalog_of(world: &str, abnormalities: &str) -> RuntimeCatalog {
    catalog_from(world, &[("abnormalities.json", abnormalities)])
}

/// The same with these files.
pub(in crate::game::npcs) fn catalog_from(world: &str, files: &[(&str, &str)]) -> RuntimeCatalog {
    let directory = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &str| {
        std::fs::write(directory.path().join(name), content).unwrap();
    };
    write("teleports.json", "[]");
    write("work_objects.json", "[]");
    write("quests.json", "[]");
    for (name, content) in files {
        write(name, content);
    }
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":88,"TemplateId":5000,"Skills":[
            {"SkillId":3101,"DurationMs":800,"HitDelayMs":300,"AttackRange":200.0,"TotalAtk":10.0},
            {"SkillId":1204,"DurationMs":700,"HitDelayMs":300,"AttackRange":200.0,"TotalAtk":0.0,"MotionOnly":true}]}]"#,
    );
    write(
        "npcs.tsv",
        "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
         88\t5000\t51\t5\t4000\t1\t0\tPredator\n\
         88\t6000\t52\t10\t6000\t1\t0\tDevice\n\
         444\t2000\t51\t5\t4000\t1\t0\tClear boss\n\
         444\t2001\t51\t5\t4000\t1\t0\tGuard\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n9088\t88\t5000\t0\t0\t0\n",
    );
    let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    catalog.apply_world_content(world).unwrap();
    catalog
}

const SCENE: &str = r#"{
            "npcCombatAi": [{"npc": {"huntingZoneId": 88, "templateId": 5000},
                "attacks": [
                    {"id": 101, "action": {"skill": 3101}, "probability": 1.0, "distanceRate": 1.0,
                        "cooldownMs": 0, "conditions": []},
                    {"id": 212, "action": {"event": 9}, "probability": 0.0, "distanceRate": 0.0,
                        "cooldownMs": 0, "conditions": [], "nexts": [{"attack": 213, "probability": 1.0}]},
                    {"id": 213, "action": {"move": {"x": 40.0, "y": 0.0, "z": 0.0}},
                        "probability": 0.0, "distanceRate": 0.0, "cooldownMs": 0, "conditions": [],
                        "nexts": [{"attack": 215, "probability": 1.0}]},
                    {"id": 215, "action": {"skill": 1204}, "probability": 0.0, "distanceRate": 0.0,
                        "cooldownMs": 0, "conditions": []}
                ],
                "flee": null,
                "triggers": [{"id": 4, "attack": 212, "probability": 1.0, "cooldownMs": 3600000,
                    "conditions": [{"healthBelow": 0.8}]}]}],
            "dungeonEvents": [
                {"zoneId": 9088, "trigger": {"group": 9}, "repeat": true, "tasks": [
                    {"action": {"message": {"text": "@dungeon:9828008", "style": 42}}},
                    {"action": {"abnormality": {"id": 7000085,
                        "npc": {"huntingZoneId": 88, "templateId": 5000}}}, "waitMs": 50},
                    {"action": {"spawn": 8800109}}]},
                {"zoneId": 9088, "trigger": {"npcHp": {"npc": {"huntingZoneId": 88,
                    "templateId": 6000}, "percent": 0.0}}, "repeat": true, "tasks": [
                    {"action": "wait", "waitMs": 50},
                    {"action": {"killNpc": {"huntingZoneId": 88, "templateId": 5000}}}]}
            ],
            "eventTerritories": [{"id": 8800109, "npcs": [{"npc": {"huntingZoneId": 88,
                "templateId": 6000}, "x": 120.0, "y": 0.0, "z": 0.0, "heading": 0}]}]
        }"#;

pub(in crate::game::npcs) fn player(
    registry: &NpcRegistry,
    mailbox: mpsc::Sender<Vec<u8>>,
    work: mpsc::Sender<WorkEvent>,
) -> Player {
    Player {
        id: 1,
        name: String::new(),
        zone: ZONE,
        level: 5,
        x: 60.0,
        y: 0.0,
        z: 0.0,
        class: 0,
        race: 0,
        gender: 0,
        hp: 1_000_000,
        mp: 100,
        max_hp: 1_000_000,
        max_mp: 100,
        mana: Default::default(),
        incoming_stats: Default::default(),
        abnormalities: Default::default(),
        mailbox,
        work_mailbox: work,
        avatar: Arc::new(S_SPAWN_USER::default()),
        heading: 0,
        displayed: Default::default(),
        followers: Vec::new(),
        displayed_followers: Default::default(),
        pending_despawns: Vec::new(),
        visible_npcs: registry.npcs.keys().copied().collect(),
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

/// `player` in the copy that `space` is.
fn inside(space: WorldSpace, player: Player) -> Player {
    Player {
        instance: space.copy(),
        ..player
    }
}

fn find(registry: &NpcRegistry, key: QuestNpc) -> Option<u64> {
    registry
        .npcs
        .values()
        .find(|npc| npc.alive && npc.template.key == key)
        .map(|npc| npc.game_id)
}

/// Ticks until `done` holds or two seconds pass.
fn tick_until(
    registry: &mut NpcRegistry,
    players: &Players,
    mut done: impl FnMut(&NpcRegistry) -> bool,
) {
    let usage = crate::fallbacks::Usage::default();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !done(registry) {
        if Instant::now() >= deadline {
            let state: Vec<String> = registry
                .npcs
                .values()
                .map(|npc| {
                    format!(
                        "{:?} alive={} hp={} aggro={:?} attack={:?} skills={} moving={:?}",
                        npc.template.key.template_id,
                        npc.alive,
                        npc.hp,
                        npc.aggro_target,
                        npc.active_attack
                            .as_ref()
                            .map(|attack| attack.skill_id & 0xFFFF),
                        npc.attack_skills.len(),
                        npc.combat_ai.moving,
                    )
                })
                .collect();
            panic!("the scene stalled: {state:?}");
        }
        registry.tick(players, &usage, None);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_health_trigger_plays_the_scripted_phase_and_the_device_death_kills_the_boss() {
    let catalog = Arc::new(scene_catalog());
    let space = WorldSpace::Copy(ZONE, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let boss = find(&registry, BOSS).unwrap();
    let (mailbox, mut inbox) = mpsc::channel(256);
    let (work, mut work_inbox) = mpsc::channel(64);
    let players = Players::default();
    players
        .lock()
        .players
        .insert(1, inside(space, player(&registry, mailbox, work)));

    // Above 80% the boss only attacks; the hit draws its attention.
    let hit = registry.apply_damage(space, boss, 1, 400).unwrap();
    assert_eq!(hit.applied_damage, 400);
    tick_until(&mut registry, &players, |registry| {
        registry.npcs[&boss].active_attack.is_some()
    });
    assert!(registry.events.is_idle());

    // Below 80% the trigger starts event group 9 at the next attack choice.
    registry.apply_damage(space, boss, 1, 500).unwrap();
    tick_until(&mut registry, &players, |registry| {
        find(registry, DEVICE).is_some()
    });
    let frames: Vec<Vec<u8>> = std::iter::from_fn(|| inbox.try_recv().ok()).collect();
    let message = S_DUNGEON_EVENT_MESSAGE {
        Message: "@dungeon:9828008".into(),
        Type: 42,
        Chat: false,
        Channel: 0,
    }
    .encode()
    .unwrap();
    assert!(frames.contains(&message), "no event message");
    let begin = S_ABNORMALITY_BEGIN {
        Target: boss,
        Source: boss,
        Id: IMMUNITY,
        Duration: 15_000,
        ..Default::default()
    }
    .encode()
    .unwrap();
    assert!(frames.contains(&begin), "no invincibility");
    assert!(
        std::iter::from_fn(|| work_inbox.try_recv().ok())
            .any(|event| matches!(event, WorkEvent::RefreshNpcs)),
        "players were not told about the device"
    );

    // While invincible the boss takes no damage.
    let blocked = registry.apply_damage(space, boss, 1, 500).unwrap();
    assert_eq!(blocked.applied_damage, 0);
    assert_eq!(blocked.hp, 3_100);

    // The linked works walk the boss to the scripted point and play the roar.
    tick_until(&mut registry, &players, |registry| {
        registry.npcs[&boss]
            .active_attack
            .as_ref()
            .is_some_and(|attack| attack.skill_id & 0xFFFF == 1204)
    });
    assert!((registry.npcs[&boss].xyz[0] - 40.0).abs() < 1.0);

    // Destroying the device kills the boss shortly after and credits the player.
    let device = find(&registry, DEVICE).unwrap();
    let destroyed = registry.apply_damage(space, device, 1, 6_000).unwrap();
    assert!(destroyed.killed);
    assert!(
        !registry.npcs.contains_key(&device),
        "event spawns do not respawn"
    );
    tick_until(&mut registry, &players, |registry| {
        !registry.npcs[&boss].alive
    });
    let credited =
        std::iter::from_fn(|| work_inbox.try_recv().ok()).find_map(|event| match event {
            WorkEvent::NpcKilled(kill) => Some((kill.npc_id, kill.template.key == BOSS)),
            _ => None,
        });
    assert_eq!(credited, Some((boss, true)));
}

#[test]
fn quest_progress_territory_npc_state_and_kill_count_triggers_start_their_groups() {
    let catalog = Arc::new(catalog_with(
        r#"{
        "dungeonEvents": [
            {"zoneId": 9088, "trigger": {"questProgress": {"quest": 700, "task": 2}}, "tasks": [
                {"action": {"killCount": {"name": "devices", "start": true,
                    "npcs": [{"huntingZoneId": 88, "templateId": 6000}]}}},
                {"action": {"spawn": 8800109}}]},
            {"zoneId": 9088, "trigger": {"killCount": {"name": "devices", "value": 1}}, "tasks": [
                {"action": {"flag": {"name": "devices", "value": 1}}}]},
            {"zoneId": 9088, "trigger": {"enterTerritory": {"territory": 8800300}}, "tasks": [
                {"action": {"playMovie": 77}}]},
            {"zoneId": 9088, "trigger": {"npcState": {"npc": {"huntingZoneId": 88,
                "templateId": 5000}, "state": "combat"}}, "tasks": [
                {"action": {"flag": {"name": "fight", "value": 1}}},
                {"action": {"turnAi": {"territory": 8800109, "on": false}}}]}
        ],
        "eventTerritories": [
            {"id": 8800109, "npcs": [{"npc": {"huntingZoneId": 88, "templateId": 6000},
                "x": 120.0, "y": 0.0, "z": 0.0, "heading": 0}]},
            {"id": 8800300, "fence": [[400.0, 400.0], [600.0, 400.0], [600.0, 600.0],
                [400.0, 600.0]], "minZ": -100.0, "maxZ": 100.0}
        ]
    }"#,
    ));
    let space = WorldSpace::Copy(ZONE, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let (mailbox, mut inbox) = mpsc::channel(256);
    let (work, _work_inbox) = mpsc::channel(64);
    let players = Players::default();
    players
        .lock()
        .players
        .insert(1, inside(space, player(&registry, mailbox, work)));
    let flag = |registry: &NpcRegistry, name: &str| {
        registry
            .events
            .flags
            .get(&(space.into(), name.to_owned()))
            .copied()
    };

    // Reaching quest 700 task 2 spawns the device and starts counting its deaths.
    registry.quest_progress(space, 1, &[(700, 1)]);
    tick_until(&mut registry, &players, |registry| {
        registry.events.is_idle()
    });
    assert!(find(&registry, DEVICE).is_none(), "task 1 starts nothing");
    registry.quest_progress(space, 1, &[(700, 2)]);
    tick_until(&mut registry, &players, |registry| {
        find(registry, DEVICE).is_some()
    });
    let device = find(&registry, DEVICE).unwrap();
    registry.apply_damage(space, device, 1, 1_000_000).unwrap();
    tick_until(&mut registry, &players, |registry| {
        flag(registry, "devices") == Some(1)
    });

    // Entering the fenced territory plays the movie; standing inside does not repeat it.
    registry.player_moved(space, 1, [500.0, 500.0, 0.0], true);
    tick_until(&mut registry, &players, |registry| {
        registry.events.is_idle()
    });
    let movie = S_PLAY_MOVIE { Movie: 77 }.encode().unwrap();
    let frames: Vec<Vec<u8>> = std::iter::from_fn(|| inbox.try_recv().ok()).collect();
    assert_eq!(frames.iter().filter(|frame| **frame == movie).count(), 1);
    registry.player_moved(space, 1, [510.0, 500.0, 0.0], true);
    registry.player_moved(space, 1, [500.0, 500.0, 500.0], true);
    tick_until(&mut registry, &players, |registry| {
        registry.events.is_idle()
    });
    assert!(
        !std::iter::from_fn(|| inbox.try_recv().ok()).any(|frame| frame == movie),
        "moving inside or above the fence starts nothing"
    );

    // The boss entering combat starts its npcState group.
    let boss = find(&registry, BOSS).unwrap();
    registry.apply_damage(space, boss, 1, 10).unwrap();
    tick_until(&mut registry, &players, |registry| {
        flag(registry, "fight") == Some(1)
    });
}

#[test]
fn a_territory_spawn_tops_up_instead_of_doubling_placed_npcs() {
    // The boss is also a static placement at the origin; only the device is missing (#43).
    let catalog = Arc::new(catalog_with(
        r#"{"eventTerritories": [{"id": 8800200, "npcs": [
            {"npc": {"huntingZoneId": 88, "templateId": 5000}, "x": 10.0, "y": 0.0, "z": 0.0,
                "heading": 0},
            {"npc": {"huntingZoneId": 88, "templateId": 6000}, "x": 300.0, "y": 0.0, "z": 0.0,
                "heading": 0}]}]}"#,
    ));
    let space = WorldSpace::Copy(ZONE, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let placed = find(&registry, BOSS).unwrap();
    let players = Players::default();
    let alive = |registry: &NpcRegistry, key: QuestNpc| {
        registry
            .npcs
            .values()
            .filter(|npc| npc.alive && npc.template.key == key)
            .count()
    };
    for _ in 0..2 {
        registry.spawn_territory(&players.lock(), &catalog, space, 8800200);
        assert_eq!((alive(&registry, BOSS), alive(&registry, DEVICE)), (1, 1));
    }
    // The placed boss now belongs to the territory, so its despawn step removes it.
    assert_eq!(registry.npcs[&placed].event_territory, Some(8800200));
}

#[test]
fn event_only_territory_suppresses_static_spawn_until_event_fires() {
    let catalog = Arc::new(catalog_with(
        r#"{
            "dungeonEvents": [{
                "zoneId": 9088,
                "trigger": {"questProgress": {"quest": 59903, "task": 1}},
                "tasks": [{"action": {"spawn": 8800300}}]
            }],
            "eventTerritories": [{
                "id": 8800300,
                "eventOnly": true,
                "npcs": [{"npc": {"huntingZoneId": 88, "templateId": 5000}, "x": 10.0, "y": 0.0, "z": 0.0, "heading": 0}]
            }]
        }"#,
    ));
    let space = WorldSpace::Copy(ZONE, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    // Static spawn at (0,0,0) is within 100 units of the event-only territory NPC, so it waits.
    assert!(find(&registry, BOSS).is_none());
    let players = Players::default();
    registry.quest_progress(space, 1, &[(59903, 1)]);
    tick_until(&mut registry, &players, |registry| {
        find(registry, BOSS).is_some()
    });
}

#[test]
fn player_counts_gauges_conversations_work_objects_and_wipes_start_groups() {
    let catalog = Arc::new(catalog_with(
        r#"{"dungeonEvents": [
            {"zoneId": 9088, "trigger": {"userCountInDungeon": 1}, "tasks": [
                {"action": {"eventGauge": {"name": "Heat", "action": "start", "ui": true,
                    "text": "@dungeon:1"}}},
                {"action": {"eventGauge": {"name": "Heat", "action": "plus", "value": 3,
                    "ui": true, "text": "@dungeon:1"}}}]},
            {"zoneId": 9088, "trigger": {"eventGauge": {"name": "Heat", "compare": "equal",
                "value": 3}}, "tasks": [{"action": {"message": {"text": "gauge", "style": 42}}}]},
            {"zoneId": 9088, "trigger": {"talkNpc": {"huntingZoneId": 88, "templateId": 5000}},
                "repeat": true, "tasks": [{"action": {"message": {"text": "talk", "style": 42}}}]},
            {"zoneId": 9088, "trigger": {"workObject": 77}, "tasks": [
                {"action": {"message": {"text": "work", "style": 42}}}]},
            {"zoneId": 9088, "trigger": "annihilated", "tasks": [
                {"action": {"message": {"text": "wipe", "style": 42}}}]}
        ]}"#,
    ));
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let boss = find(&registry, BOSS).unwrap();
    let (mailbox, mut inbox) = mpsc::channel(256);
    let (work, _work_inbox) = mpsc::channel(64);
    let players = Players::default();
    players
        .lock()
        .players
        .insert(1, player(&registry, mailbox, work));
    let usage = crate::fallbacks::Usage::default();
    let mut messages = |registry: &mut NpcRegistry| -> Vec<Vec<u8>> {
        registry.tick(&players, &usage, None);
        registry.tick(&players, &usage, None);
        std::iter::from_fn(|| inbox.try_recv().ok()).collect()
    };
    let message = |text: &str| {
        S_DUNGEON_EVENT_MESSAGE {
            Message: text.into(),
            Type: 42,
            Chat: false,
            Channel: 0,
        }
        .encode()
        .unwrap()
    };
    // One player in the space starts the gauge, which reaches 3 and starts its group.
    let frames = messages(&mut registry);
    let shown = S_DUNGEON_EVENT_GAGE {
        Type: 1,
        Value: 0,
        Name: "Heat".into(),
        Message: "@dungeon:1".into(),
    }
    .encode()
    .unwrap();
    assert!(frames.contains(&shown), "the gauge bar was not shown");
    assert!(frames.contains(&message("gauge")));
    assert_eq!(registry.npcs[&boss].combat_ai.gauges.get("Heat"), Some(&3));

    registry.dialog_event(
        &players.lock(),
        boss,
        1,
        (0, 0, 0),
        Default::default(),
        Instant::now(),
    );
    assert!(messages(&mut registry).contains(&message("talk")));

    registry.work_object_used(space, 77);
    assert!(messages(&mut registry).contains(&message("work")));

    players.lock().players.get_mut(&1).unwrap().hp = 0;
    assert!(messages(&mut registry).contains(&message("wipe")));
}

#[test]
fn sound_camera_and_territory_abnormality_steps_reach_the_players() {
    let catalog = Arc::new(catalog_with(
        r#"{"dungeonEvents": [
            {"zoneId": 9088, "trigger": {"userCountInDungeon": 1}, "tasks": [
                {"action": {"sound": {"id": 54003, "kind": 0, "on": true}}},
                {"action": {"cameraSet": {"territory": 5, "on": true}}},
                {"action": {"abnormalityTerritory": {"territory": 5, "on": true}}}]}
        ],
        "eventTerritories": [{"id": 5, "fence": [[0.0, -100.0], [200.0, -100.0],
            [200.0, 100.0], [0.0, 100.0]], "minZ": -100.0, "maxZ": 100.0,
            "abnormality": 7000085, "camera": [10, 20]}]}"#,
    ));
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let (mailbox, mut inbox) = mpsc::channel(256);
    let (work, mut work_inbox) = mpsc::channel(64);
    let players = Players::default();
    players
        .lock()
        .players
        .insert(1, player(&registry, mailbox, work));
    registry.player_moved(space, 1, [60.0, 0.0, 0.0], true);
    let usage = crate::fallbacks::Usage::default();
    registry.tick(&players, &usage, None);
    registry.tick(&players, &usage, None);
    let frames: Vec<Vec<u8>> = std::iter::from_fn(|| inbox.try_recv().ok()).collect();
    let sound = S_PLAY_EVENT_SOUND {
        Id: 54003,
        Type: 0,
        Enabled: true,
    }
    .encode()
    .unwrap();
    let camera = S_DUNGEON_CAMERA_SET {
        Enabled: true,
        Default: 10,
        Max: 20,
    }
    .encode()
    .unwrap();
    assert!(frames.contains(&sound));
    assert!(frames.contains(&camera));
    let events: Vec<WorkEvent> = std::iter::from_fn(|| work_inbox.try_recv().ok()).collect();
    assert!(events.iter().any(
        |event| matches!(event, WorkEvent::TerritoryAbnormality { id, .. } if *id == IMMUNITY)
    ));
    // Leaving the territory takes the abnormality away.
    registry.player_moved(space, 1, [500.0, 0.0, 0.0], true);
    registry.tick(&players, &usage, None);
    let events: Vec<WorkEvent> = std::iter::from_fn(|| work_inbox.try_recv().ok()).collect();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, WorkEvent::EndAbnormality(id) if *id == IMMUNITY))
    );
    // Travelling out of it and back in starts it again.
    let mut enters = |registry: &mut NpcRegistry| {
        registry.player_moved(space, 1, [60.0, 0.0, 0.0], true);
        registry.tick(&players, &usage, None);
        std::iter::from_fn(|| work_inbox.try_recv().ok())
            .any(|event| matches!(event, WorkEvent::TerritoryAbnormality { .. }))
    };
    assert!(enters(&mut registry));
    assert!(!enters(&mut registry));
    registry.player_moved(WorldSpace::Shared(1), 1, [0.0; 3], true);
    assert!(enters(&mut registry));
}

#[test]
fn doors_open_on_dynamic_geo_steps_and_shuttles_travel_between_stops() {
    let catalog = Arc::new(catalog_with(
        r#"{"dungeonEvents": [
            {"zoneId": 9088, "trigger": {"userCountInDungeon": 1}, "tasks": [
                {"action": {"dynamicGeo": 7}}]}
        ],
        "geoDoors": [{"zoneId": 9088, "id": 7}],
        "geoShuttles": [{"zoneId": 9088, "id": 3, "stops": [
            {"x": 0.0, "y": 0.0, "z": 0.0, "stopMs": 0, "moveMs": 10},
            {"x": 0.0, "y": 0.0, "z": 500.0, "stopMs": 0, "moveMs": 10}]}]}"#,
    ));
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let (mailbox, mut inbox) = mpsc::channel(256);
    let (work, _work_inbox) = mpsc::channel(64);
    let players = Players::default();
    players
        .lock()
        .players
        .insert(1, player(&registry, mailbox, work));
    let usage = crate::fallbacks::Usage::default();
    registry.tick(&players, &usage, None);
    let spawns = registry.geo_spawns(space);
    assert_eq!(spawns.len(), 2, "one door and one shuttle");
    let door = S_SPAWN_DOOR::decode(&spawns[0]).unwrap();
    assert_eq!(door.Id, 7);
    registry.tick(&players, &usage, None);
    std::thread::sleep(Duration::from_millis(20));
    registry.tick(&players, &usage, None);
    let frames: Vec<Vec<u8>> = std::iter::from_fn(|| inbox.try_recv().ok()).collect();
    let opened = S_SPAWN_DOOR {
        GameId: door.GameId,
        Id: 7,
        Open: true,
    }
    .encode()
    .unwrap();
    assert!(
        frames.contains(&opened),
        "the dynamicGeo step opens the door"
    );
    assert!(
        frames
            .iter()
            .filter_map(|frame| S_MOVE_SHUTTLE::decode(frame).ok())
            .any(|step| step.ToZ == 500.0),
        "the shuttle leaves its first stop"
    );
}

#[test]
fn called_shuttles_rest_until_a_shuttle_step_and_run_back_on_the_next_call() {
    let catalog = Arc::new(catalog_with(
        r#"{"dungeonEvents": [
            {"zoneId": 9088, "trigger": {"userCountInDungeon": 1}, "tasks": [
                {"action": {"shuttle": 4}}]}
        ],
        "geoShuttles": [
            {"zoneId": 9088, "id": 3, "manual": true, "stops": [
                {"x": 0.0, "y": 0.0, "z": 0.0, "moveMs": 10},
                {"x": 0.0, "y": 0.0, "z": 500.0}]},
            {"zoneId": 9088, "id": 4, "manual": true, "stops": [
                {"x": 0.0, "y": 0.0, "z": 0.0, "moveMs": 10},
                {"x": 0.0, "y": 0.0, "z": 800.0}]}]}"#,
    ));
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let (mailbox, mut inbox) = mpsc::channel(256);
    let (work, _work_inbox) = mpsc::channel(64);
    let players = Players::default();
    players
        .lock()
        .players
        .insert(1, player(&registry, mailbox, work));
    let usage = crate::fallbacks::Usage::default();
    let mut moves = |registry: &mut NpcRegistry| {
        for _ in 0..3 {
            registry.tick(&players, &usage, None);
            std::thread::sleep(Duration::from_millis(15));
        }
        std::iter::from_fn(|| inbox.try_recv().ok())
            .filter_map(|frame| S_MOVE_SHUTTLE::decode(&frame).ok())
            .map(|step| (step.FromZ, step.ToZ))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        moves(&mut registry),
        vec![(0.0, 800.0)],
        "only the called shuttle runs, once"
    );
    assert!(moves(&mut registry).is_empty(), "it rests at the end");
    registry.call_shuttle(space, 4, Instant::now());
    assert_eq!(
        moves(&mut registry),
        vec![(800.0, 0.0)],
        "the next call runs it back"
    );
}

#[test]
fn events_put_abnormalities_on_players_and_take_them_off() {
    let catalog = Arc::new(catalog_with(
        r#"{"dungeonEvents": [
            {"zoneId": 9088, "trigger": {"userCountInDungeon": 1}, "tasks": [
                {"action": {"abnormality": {"id": 7000085}}},
                {"action": {"abnormality": {"id": 7000085, "remove": true}}}]}]}"#,
    ));
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let (mailbox, _inbox) = mpsc::channel(256);
    let (work, mut work_inbox) = mpsc::channel(64);
    let players = Players::default();
    let here = player(&registry, mailbox.clone(), work);
    let (work, mut other_inbox) = mpsc::channel(64);
    let mut elsewhere = player(&registry, mailbox, work);
    (elsewhere.id, elsewhere.zone) = (2, ZONE + 1);
    for (id, player) in [(1, here), (2, elsewhere)] {
        players.lock().players.insert(id, player);
    }
    for _ in 0..3 {
        registry.tick(&players, &crate::fallbacks::Usage::default(), None);
    }
    let mut events = std::iter::from_fn(|| work_inbox.try_recv().ok()).filter(|event| {
        matches!(
            event,
            WorkEvent::Abnormality { .. } | WorkEvent::EndAbnormality(_)
        )
    });
    assert!(matches!(events.next(), Some(WorkEvent::Abnormality { id, .. }) if id == IMMUNITY));
    assert!(matches!(
        events.next(),
        Some(WorkEvent::EndAbnormality(IMMUNITY))
    ));
    assert!(events.next().is_none());
    assert!(other_inbox.try_recv().is_err());
}

/// Nightmare Fulminar (454:1002) turns immune while four runners relay. The last one (109)
/// reaches the end and starts the event after which he drops the immunity himself.
#[test]
fn the_last_runner_ends_the_immunity_of_fulminar() {
    const IMMUNE: u32 = 905_401;
    let directory = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &str| {
        std::fs::write(directory.path().join(name), content).unwrap();
    };
    let gives = |id: u32| {
        format!(
            r#"[{{"DelayMs":0,"Side":"Caster","Area":{{"Radius":60.0,"Angle":360.0}},
                "Abnormalities":[{{"AbnormalityId":{id}}}]}}]"#
        )
    };
    let runners: Vec<String> = (106..=109)
        .map(|id| {
            format!(
                r#"{{"HuntingZoneId":454,"TemplateId":{id},"Skills":[
                    {{"SkillId":3107,"DurationMs":1700,"AttackRange":100.0,"MotionOnly":true}}]}}"#
            )
        })
        .collect();
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":454,"TemplateId":1002,"Skills":[
                {{"SkillId":3109,"DurationMs":300,"AttackRange":100.0,"MotionOnly":true,
                  "Gifts":{}}}]}},{}]"#,
            gives(905_402),
            runners.join(",")
        ),
    );
    write(
        "abnormalities.json",
        r#"[{"Id":905401,"DurationMs":2147483647,"IsBuff":true,"Kind":45401,"Level":1,"Immunity":25},
            {"Id":905402,"DurationMs":200,"IsBuff":true,"Kind":45401,"Level":99}]"#,
    );
    let rows: String = [106, 107, 108, 109, 1002]
        .map(|id| format!("454\t{id}\t302510\t65\t2636237\t1\t0\tNpc\n"))
        .concat();
    write("npcs.tsv", &format!("header\n{rows}"));
    write("hunting_zones.json", r#"{"9054":[454]}"#);
    write(
        "spawns.tsv",
        "header\n9054\t454\t1002\t-84000\t164600\t3423\n",
    );
    let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let catalog = Arc::new(catalog);
    let space = WorldSpace::Shared(9054);
    let usage = crate::fallbacks::Usage::default();
    // At 90%, 60% and 30% of his HP.
    for round in [10, 11, 12] {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(space, &catalog);
        let key = |template_id| QuestNpc {
            hunting_zone_id: 454,
            template_id,
        };
        let boss = find(&registry, key(1002)).unwrap();
        let (mailbox, _inbox) = mpsc::channel(4096);
        let (work, _work_inbox) = mpsc::channel(4096);
        let players = Players::default();
        let mut raider = player(&registry, mailbox, work);
        (raider.zone, raider.damage_guard) = (9054, crate::online::DamageGuard::Immortal);
        (raider.x, raider.y, raider.z) = (-84_050.0, 164_600.0, 3_423.0);
        players.lock().players.insert(1, raider);
        let now = Instant::now();
        let by = super::Applied {
            catalog: &catalog,
            now,
            source: boss,
            caster: None,
            strength: 1.0,
        };
        let npc = registry.npcs.get_mut(&boss).unwrap();
        npc.apply_abnormality(IMMUNE, i32::MAX as u64, by);
        npc.add_aggro(1, 100.0);
        registry.queue_group(space, round);
        let mut ran = false;
        while registry.npcs[&boss]
            .running(Instant::now())
            .any(|id| id == IMMUNE)
        {
            assert!(now.elapsed() < Duration::from_secs(20), "{round}: {ran}");
            ran |= find(&registry, key(109)).is_some();
            // The session shows the player whom the event brings.
            let all = registry.npcs.keys().copied().collect();
            players.lock().players.get_mut(&1).unwrap().visible_npcs = all;
            registry.tick(&players, &usage, None);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ran, "the last runner took part in round {round}");
    }
}

/// As Kalligar's 1304, which starts the event that shields her.
#[test]
fn a_skill_starts_an_event_that_strengthens_its_caster() {
    use crate::npcs::gifts::{Aftermath, DueGift};
    let catalog = Arc::new(scene_catalog());
    let space = WorldSpace::Copy(ZONE, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let boss = find(&registry, BOSS).unwrap();
    let players = Players::default();
    // The same group of another dungeon means nothing here.
    for (zone, held) in [(ZONE + 1, false), (ZONE, true)] {
        let now = Instant::now();
        let gift = tera_datacenter::NpcGift {
            delay_ms: 0,
            interval_ms: 0,
            until_ms: 0,
            targeting_id: 0,
            side: tera_datacenter::OwnSide::Caster,
            party: false,
            area: Default::default(),
            abnormalities: Vec::new(),
            events: vec![(zone, 9)],
        };
        let due = Box::new(DueGift {
            at: now,
            gift,
            condition: None,
            removals: &[],
            reached: Default::default(),
        });
        let npc = registry.npcs.get_mut(&boss).unwrap();
        npc.aftermath.push(Aftermath::Gift {
            due,
            origin: npc.xyz,
            heading: 0,
        });
        let index = registry.snapshot(|_| true);
        registry.settle_aftermath(&players.lock(), &index, now);
        for _ in 0..2 {
            registry.tick(&players, &crate::fallbacks::Usage::default(), None);
        }
        let carried = registry.npcs[&boss].running(now).any(|id| id == IMMUNITY);
        assert_eq!(carried, held);
    }
}

/// As the spectre of Nightmare Desolarus, whose death ends his immunity.
#[test]
fn a_helper_that_leaves_alive_frees_those_its_death_would_free() {
    let scene = r#"{"dungeonEvents": [
            {"zoneId": 9088, "trigger": {"group": 1}, "repeat": true, "tasks": [
                {"action": {"abnormality": {"id": 7000085,
                    "npc": {"huntingZoneId": 88, "templateId": 5000}}}},
                {"action": {"spawn": 8800109}}, {"action": {"spawn": 8800110}}]},
            {"zoneId": 9088, "trigger": {"group": 2}, "repeat": true, "tasks": [
                {"action": {"despawn": 8800109}}]},
            {"zoneId": 9088, "trigger": {"group": 3}, "repeat": true, "tasks": [
                {"action": {"despawn": 8800110}}]},
            {"zoneId": 9088, "trigger": {"npcHp": {"npc": {"huntingZoneId": 88,
                "templateId": 6000}, "percent": 0.0}}, "repeat": true, "tasks": [
                {"action": {"abnormality": {"id": 7000085, "remove": true,
                    "npc": {"huntingZoneId": 88, "templateId": 5000}}}},
                {"action": {"killNpc": {"huntingZoneId": 88, "templateId": 5000}}}]}],
        "eventTerritories": [
            {"id": 8800109, "npcs": [{"npc": {"huntingZoneId": 88, "templateId": 6000},
                "x": 120.0, "y": 0.0, "z": 0.0, "heading": 0}]},
            {"id": 8800110, "npcs": [{"npc": {"huntingZoneId": 88, "templateId": 6000},
                "x": 420.0, "y": 0.0, "z": 0.0, "heading": 0}]}]}"#;
    let catalog = Arc::new(catalog_with(scene));
    let space = WorldSpace::Copy(ZONE, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let boss = find(&registry, BOSS).unwrap();
    let players = Players::default();
    let helpers = |registry: &NpcRegistry| {
        let all = registry.npcs.values();
        all.filter(|npc| npc.template.key == DEVICE).count()
    };
    let immune = |registry: &NpcRegistry| {
        registry.npcs[&boss]
            .running(Instant::now())
            .any(|id| id == IMMUNITY)
    };
    registry.queue_group(space, 1);
    tick_until(&mut registry, &players, |registry| helpers(registry) == 2);
    assert!(immune(&registry));
    registry.queue_group(space, 2);
    tick_until(&mut registry, &players, |registry| helpers(registry) == 1);
    assert!(immune(&registry), "one helper is left");
    registry.queue_group(space, 3);
    tick_until(&mut registry, &players, |registry| helpers(registry) == 0);
    assert!(!immune(&registry));
    assert!(
        registry.npcs[&boss].alive,
        "nothing else of its death happens"
    );
}

/// The mages of 9710 bring Gorgoth and Molek with a skill and are gone then, so nobody can bring
/// them again. When everybody they fight is dead, their own reset has to put them back.
#[test]
fn the_bosses_a_mage_brought_stay_in_their_dungeon() {
    let directory = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &str| {
        std::fs::write(directory.path().join(name), content).unwrap();
    };
    let kinds = [
        (6001, 303_270),
        (1000, 300_770),
        (6002, 303_270),
        (2000, 301_700),
    ];
    let rows: String = kinds
        .map(|(id, shape)| format!("710\t{id}\t{shape}\t68\t1650000000\t1\t0\tNpc\n"))
        .concat();
    write("npcs.tsv", &format!("header\n{rows}"));
    write("hunting_zones.json", r#"{"9710":[710]}"#);
    let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let catalog = Arc::new(catalog);
    let space = WorldSpace::Shared(9710);
    let usage = crate::fallbacks::Usage::default();
    for (mage, stands, skill, boss, waits) in [
        (6001, 71_000_136, 1303, 1000, 71_000_001),
        (6002, 71_000_138, 1303, 2000, 71_000_006),
    ] {
        for (by_its_hit, others) in [(true, false), (true, true), (false, false)] {
            let mut registry = NpcRegistry::default();
            registry.attach_catalog(catalog.clone());
            registry.ensure_space(space, &catalog);
            let players = Players::default();
            let mut now = Instant::now();
            {
                let mut online = players.lock();
                registry.spawn_territory(&online, &catalog, space, stands);
                let key = |template_id| QuestNpc {
                    hunting_zone_id: 710,
                    template_id,
                };
                let caster = find(&registry, key(mage)).unwrap();
                let calls = tera_assets::npc_skill_calls(710, mage, skill);
                for call in calls {
                    registry.answer_call(&online, caster, call, 1, now);
                }
                registry.despawn_territory(&mut online, &catalog, space, stands);
                let id = find(&registry, key(boss)).expect("the skill brings the boss");
                let npc = registry.npcs.get_mut(&id).unwrap();
                assert_eq!(npc.event_territory, Some(waits));
                let at = npc.xyz;
                for (one, away) in [(1, 100.0), (2, 500.0)] {
                    if one == 2 && !others {
                        continue;
                    }
                    let mut hero = crate::npcs::bench_player(one, 9710);
                    (hero.x, hero.y, hero.z) = (at[0] + away, at[1], at[2]);
                    hero.visible_npcs.insert(id);
                    online.players.insert(one, hero);
                }
                npc.add_aggro(1, 100.0);
                npc.set_state(&online, crate::npcs::NpcStatus::Combat, 1);
                npc.summoner.as_mut().unwrap().came_at = None;
            }
            registry.tick(&players, &usage, None);
            let key = QuestNpc {
                hunting_zone_id: 710,
                template_id: boss,
            };
            let id = find(&registry, key).unwrap();
            players.lock().players.get_mut(&1).unwrap().hp = 0;
            if by_its_hit {
                registry.npcs.get_mut(&id).unwrap().drop_aggro(1);
            }
            registry.npcs.get_mut(&id).unwrap().active_attack = None;
            for _ in 0..3 {
                registry.tick(&players, &usage, None);
            }
            // Whoever is still there keeps the boss, even without having drawn any hate.
            let stays = registry.npcs.get(&id).map(|npc| npc.aggro_target);
            assert_eq!(stays, others.then_some(Some(2)), "{boss} {by_its_hit}");
            for _ in 0..40 {
                now += Duration::from_millis(500);
                registry.run_events(&mut players.lock(), now);
            }
            // His reset brings him back, now as somebody whom an event placed.
            let id = find(&registry, key).expect("he is there again");
            let npc = &registry.npcs[&id];
            assert_eq!(npc.event_territory, Some(waits));
            assert_eq!(npc.summoner.is_some(), others, "{boss} {by_its_hit}");
        }
    }
}
