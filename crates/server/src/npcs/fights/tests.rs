// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use tera_datacenter::{QuestNpc, RuntimeCatalog};
use tera_protocol::{
    packets::{S_DIALOG_EVENT, S_NPC_STATUS, S_SOCIAL_CANCEL, S_SPAWN_USER},
    wire::Packet,
};
use tokio::sync::mpsc;

use super::super::{NpcRegistry, WorldSpace};
use crate::online::{Player, Players};

const ZONE: i32 = 9099;
const GUARD: QuestNpc = QuestNpc {
    hunting_zone_id: 99,
    template_id: 165,
};
const RAIDER: QuestNpc = QuestNpc {
    hunting_zone_id: 99,
    template_id: 5022,
};

/// A guard (villager placed aggressive, view radius 300, a stab with a hit area and no
/// `totalAtk`) stands 150 units from a raider that is not aggressive.
fn guard_catalog() -> RuntimeCatalog {
    let directory = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &str| {
        std::fs::write(directory.path().join(name), content).unwrap();
    };
    write("teleports.json", "[]");
    write("work_objects.json", "[]");
    write("quests.json", "[]");
    write(
        "abnormalities.json",
        r#"[{"Id":70000,"DurationMs":5000,"TooltipValues":[{"EffectType":211,"Value":5}]},
            {"Id":70001,"DurationMs":100,"ThenApply":[70002]},
            {"Id":70002,"DurationMs":5000},
            {"Id":70003,"DurationMs":100,"EndsWith":[70002]},
            {"Id":70004,"DurationMs":100,"HpOnEnd":{"Method":3,"Value":0.5}},
            {"Id":70005,"DurationMs":100,"HpOnEnd":{"Method":2,"Value":-10000000}}]"#,
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":99,"TemplateId":165,"Skills":[
            {"SkillId":1101,"DurationMs":700,"HitDelayMs":300,"AttackRange":200.0,"TotalAtk":0.0,
             "MotionOnly":true,"Impacts":[{"DelayMs":300,"Areas":[{"Radius":250.0}]}]}]},
           {"HuntingZoneId":99,"TemplateId":5022,"Skills":[
            {"SkillId":1101,"DurationMs":700,"HitDelayMs":300,"AttackRange":200.0,"TotalAtk":10.0,
             "Impacts":[{"DelayMs":300,"Areas":[{"Radius":250.0}]}]}]}]"#,
    );
    write(
        "npcs.tsv",
        "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
         99\t165\t61\t20\t4000\t1\t1\tGuard\n\
         99\t5022\t62\t5\t3000\t1\t0\tRaider\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         9099\t99\t165\t0\t0\t0\n\
         9099\t99\t5022\t150\t0\t0\n",
    );
    let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
    catalog
        .apply_world_content(
            r#"{
            "npcPerceptions": [{"npc": {"huntingZoneId": 99, "templateId": 165}, "shapeId": 61,
                "perception": {"aggressive": true, "alertAngle": 360, "alertRadius": 300,
                    "leashRange": 2000, "viewAngle": 360, "viewRadius": 300}}],
            "npcCombatAi": [{"npc": {"huntingZoneId": 99, "templateId": 165},
                "attacks": [{"id": 101, "action": {"skill": 1101}, "probability": 1.0,
                    "distanceRate": 1.0, "cooldownMs": 0, "conditions": []}],
                "flee": null}]
        }"#,
        )
        .unwrap();
    catalog
}

/// A player in the zone who sees every NPC, so the zone ticks.
fn watcher(registry: &NpcRegistry) -> (Players, mpsc::Receiver<Vec<u8>>) {
    let (mailbox, inbox) = mpsc::channel(4096);
    let (work_mailbox, _work_inbox) = mpsc::channel(64);
    let players = Players::default();
    players.lock().players.insert(
        1,
        Player {
            id: 1,
            name: String::new(),
            zone: ZONE,
            level: 5,
            x: 3_000.0,
            y: 0.0,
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
            companion: None,
            displayed_companions: Default::default(),
            pending_despawns: Vec::new(),
            visible_npcs: registry.npcs.keys().copied().collect(),
            shields: Default::default(),
            damage_guard: Default::default(),
            reaction: None,
            skill_hit_invincibility: None,
            block: Default::default(),
        },
    );
    (players, inbox)
}

fn find(registry: &NpcRegistry, key: QuestNpc) -> u64 {
    registry
        .npcs
        .values()
        .find(|npc| npc.template.key == key)
        .unwrap()
        .game_id
}

#[test]
fn a_guard_attacks_a_nearby_monster_which_fights_back_without_killing_it() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let (guard, raider) = (find(&registry, GUARD), find(&registry, RAIDER));
    let (players, mut inbox) = watcher(&registry);
    let usage = crate::fallbacks::Usage::default();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        registry.tick(&players, &usage, None);
        let (guard_npc, raider_npc) = (&registry.npcs[&guard], &registry.npcs[&raider]);
        if raider_npc.hp < raider_npc.max_hp && guard_npc.hp < guard_npc.max_hp {
            assert_eq!(guard_npc.npc_target, Some(raider));
            assert_eq!(raider_npc.npc_target, Some(guard));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no fight: guard hp {} target {:?}, raider hp {} target {:?}",
            guard_npc.hp,
            guard_npc.npc_target,
            raider_npc.hp,
            raider_npc.npc_target
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // Like the historical `SetNpcState`, each NPC enters combat once and stays there while
    // it fights: no peace in between, which the client drew as idle between attacks.
    let mut states: std::collections::HashMap<u64, Vec<i32>> = Default::default();
    while let Ok(frame) = inbox.try_recv() {
        if u16::from_le_bytes([frame[2], frame[3]]) == S_NPC_STATUS::OPCODE {
            let status = S_NPC_STATUS::decode(&frame).unwrap();
            states.entry(status.GameId).or_default().push(status.Status);
        }
    }
    assert_eq!(states.get(&guard).map(Vec::as_slice), Some(&[2][..]));
    assert_eq!(states.get(&raider).map(Vec::as_slice), Some(&[2][..]));

    // A guard never falls: its HP stops at 1.
    let hit = super::PendingNpcHit {
        attacker: raider,
        target: guard,
        skill_id: 1101,
        damage: 1_000_000,
        power: 0.0,
        stats: crate::damage::Attacker::npc(99, 5022, 5, 0.0),
        from: [150.0, 0.0, 0.0],
    };
    registry.npc_hits.push(hit);
    let online = players.lock();
    registry.apply_npc_hits(&online, Instant::now());
    assert!(registry.npcs[&guard].alive);
    assert_eq!(registry.npcs[&guard].hp, 1);
}

#[test]
fn a_stunned_guard_makes_no_move_until_the_stun_ends() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let (guard, raider) = (find(&registry, GUARD), find(&registry, RAIDER));
    let (players, _inbox) = watcher(&registry);
    let usage = crate::fallbacks::Usage::default();
    let stun_ends = Instant::now() + Duration::from_millis(400);
    registry
        .npcs
        .get_mut(&guard)
        .unwrap()
        .abnormalities
        .push((70000, stun_ends));
    while Instant::now() < stun_ends {
        registry.tick(&players, &usage, None);
        assert_eq!(
            registry.npcs[&guard].npc_target, None,
            "stunned guard acted"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    while registry.npcs[&raider].hp == registry.npcs[&raider].max_hp {
        assert!(
            Instant::now() < deadline,
            "guard never attacked after the stun"
        );
        registry.tick(&players, &usage, None);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_expiring_abnormality_applies_its_follow_up_and_ends_linked_ones() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let guard = find(&registry, GUARD);
    let (players, _inbox) = watcher(&registry);
    let usage = crate::fallbacks::Usage::default();
    let held = |registry: &NpcRegistry| -> Vec<u32> {
        let mut ids: Vec<_> = registry.npcs[&guard]
            .abnormalities
            .iter()
            .map(|&(id, _)| id)
            .collect();
        ids.sort_unstable();
        ids
    };
    let soon = Instant::now() + Duration::from_millis(20);
    registry
        .npcs
        .get_mut(&guard)
        .unwrap()
        .abnormalities
        .push((70001, soon));
    std::thread::sleep(Duration::from_millis(30));
    registry.tick(&players, &usage, None);
    assert_eq!(held(&registry), [70002]);
    let soon = Instant::now() + Duration::from_millis(20);
    registry
        .npcs
        .get_mut(&guard)
        .unwrap()
        .abnormalities
        .push((70003, soon));
    std::thread::sleep(Duration::from_millis(30));
    registry.tick(&players, &usage, None);
    assert!(held(&registry).is_empty());
}

#[test]
fn a_finishing_abnormality_changes_hp_and_can_destroy_its_holder() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let raider = find(&registry, RAIDER);
    let (players, _inbox) = watcher(&registry);
    let usage = crate::fallbacks::Usage::default();
    let finish = |registry: &mut NpcRegistry, id| {
        let soon = Instant::now() + Duration::from_millis(20);
        registry
            .npcs
            .get_mut(&raider)
            .unwrap()
            .abnormalities
            .push((id, soon));
        std::thread::sleep(Duration::from_millis(30));
        registry.tick(&players, &usage, None);
    };
    finish(&mut registry, 70004);
    assert_eq!(registry.npcs[&raider].hp, 1500);
    assert!(registry.npcs[&raider].alive);
    finish(&mut registry, 70005);
    assert!(!registry.npcs[&raider].alive);
}

#[test]
#[ignore = "requires a locally generated GF 115.02 catalog"]
fn stepstone_runtime_catalog() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data");
    let mut catalog = RuntimeCatalog::from_cache(&path).unwrap();
    catalog.load_embedded_world_content().unwrap();
    assert_eq!(catalog.document_text(81257), Some(1));
    assert_eq!(catalog.attack_speed_for(201550, &[2018]), 20);
    assert_eq!(catalog.attack_speed_for(201550, &[2001]), 0);
    let mut registry = NpcRegistry::default();
    for zone in [5, 9827, 9828] {
        for spawn in catalog.combat.spawns(zone) {
            registry.insert_spawn(WorldSpace::Shared(zone), &catalog, spawn, None);
        }
    }
    let actor = |hunting_zone_id, template_id| {
        let key = QuestNpc {
            hunting_zone_id,
            template_id,
        };
        registry
            .npcs
            .values()
            .find(|npc| npc.template.key == key)
            .unwrap_or_else(|| panic!("missing placement {hunting_zone_id}:{template_id}"))
    };
    assert!(actor(599, 151).presentation.fixed_pose);
    assert!(actor(827, 239).template.behavior.balloon.is_some());
    assert!(
        !actor(828, 5000)
            .template
            .behavior
            .combat_ai
            .as_ref()
            .unwrap()
            .triggers
            .is_empty()
    );
    let index = registry.snapshot(|_| true);
    for (zone, id) in [(599, 165), (828, 102)] {
        let npc = actor(zone, id);
        assert!(npc.is_ally_fighter(), "{zone}:{id} cannot fight");
        assert!(
            registry
                .npcs
                .values()
                .any(|other| other.template.key == npc.template.key
                    && other.find_npc_target(&index).is_some()),
            "no hostile in range of {zone}:{id}"
        );
    }
}

#[test]
fn a_guard_ignores_monsters_beyond_its_leash_and_returning_ones() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let (guard, raider) = (find(&registry, GUARD), find(&registry, RAIDER));
    let mut index = registry.snapshot(|_| true);
    assert_eq!(registry.npcs[&guard].find_npc_target(&index), Some(raider));
    // Returning home, the raider is out of reach of new fights.
    index.get_mut(&raider).unwrap().returning = true;
    assert_eq!(registry.npcs[&guard].find_npc_target(&index), None);
    // In view of the guard but beyond the leash around its spawn: chasing it would only
    // drag the guard past its leash and back again.
    index.get_mut(&raider).unwrap().returning = false;
    let guard_npc = registry.npcs.get_mut(&guard).unwrap();
    guard_npc.xyz = [2_200.0, 0.0, 0.0];
    index.get_mut(&raider).unwrap().xyz = [2_350.0, 0.0, 0.0];
    assert_eq!(registry.npcs[&guard].find_npc_target(&index), None);
}

#[test]
fn a_conversation_holds_the_npc_and_its_end_cancels_the_talking_pose() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let guard = find(&registry, GUARD);
    let (mailbox, mut inbox) = mpsc::channel(64);
    let (work_mailbox, _work_inbox) = mpsc::channel(8);
    let players = Players::default();
    players.lock().players.insert(
        1,
        Player {
            id: 1,
            name: String::new(),
            zone: ZONE,
            level: 5,
            x: 50.0,
            y: 0.0,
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
            companion: None,
            displayed_companions: Default::default(),
            pending_despawns: Vec::new(),
            visible_npcs: registry.npcs.keys().copied().collect(),
            shields: Default::default(),
            damage_guard: Default::default(),
            reaction: None,
            skill_hit_invincibility: None,
            block: Default::default(),
        },
    );
    let mut online = players.lock();
    let now = Instant::now();
    registry.dialog_event(&online, guard, 1, (0, 0), now);
    let npc = registry.npcs.get_mut(&guard).unwrap();
    assert!(npc.in_conversation(&online, now));
    let opened = S_DIALOG_EVENT::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!(
        (opened.Npc, opened.User, opened.Type),
        (guard, crate::online::game_id(1), 0)
    );
    // A partner who goes silent is forgotten, so the NPC cannot stay frozen.
    assert!(!npc.in_conversation(&online, now + Duration::from_secs(121)));
    let timed_out = S_SOCIAL_CANCEL::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!(timed_out.Target, guard);
    registry.dialog_event(&online, guard, 1, (0, 0), now);
    assert_eq!(
        S_DIALOG_EVENT::decode(&inbox.try_recv().unwrap())
            .unwrap()
            .Type,
        0
    );
    registry.dialog_event(&online, guard, 1, (2, 0), now);
    assert!(
        !registry
            .npcs
            .get_mut(&guard)
            .unwrap()
            .in_conversation(&online, now)
    );
    let closed = inbox.try_recv().unwrap();
    assert_eq!(S_DIALOG_EVENT::decode(&closed).unwrap().Type, 2);
    let cancel = S_SOCIAL_CANCEL::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!(cancel.Target, guard);

    // Travel and re-entry can both finish between simulation ticks.
    registry.dialog_event(&online, guard, 1, (0, 0), now);
    inbox.try_recv().unwrap();
    let (fresh, _events) = mpsc::channel(8);
    // A queued job can still own the old sender. Its identity must no longer match.
    let _old_sender =
        std::mem::replace(&mut online.players.get_mut(&1).unwrap().work_mailbox, fresh);
    assert!(
        !registry
            .npcs
            .get_mut(&guard)
            .unwrap()
            .in_conversation(&online, now)
    );
    assert_eq!(
        S_SOCIAL_CANCEL::decode(&inbox.try_recv().unwrap())
            .unwrap()
            .Target,
        guard
    );
}

#[test]
fn guard_stops_wandering_to_assist_the_player() {
    let mut catalog = guard_catalog();
    catalog
        .apply_world_content(
            r#"{"npcRandomMoves":[{"npc":{"huntingZoneId":99,"templateId":165},"radius":500.0,
        "checkIntervalMs":5000,"moveProbability":1.0,"socialProbability":0.0,
        "minDistance":100.0,"maxDistance":200.0}]}"#,
        )
        .unwrap();
    check_patrol_assist(catalog, ZONE, GUARD, RAIDER);
}

#[test]
#[ignore = "requires a locally generated GF 115.02 catalog"]
fn valkyon_patrol_engages_an_argon_soldier() {
    let path = std::env::var_os("TERA_TEST_CATALOG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
        });
    let mut catalog = RuntimeCatalog::from_cache(&path).unwrap();
    catalog.load_embedded_world_content().unwrap();
    check_patrol_assist(
        catalog,
        5,
        QuestNpc {
            hunting_zone_id: 599,
            template_id: 165,
        },
        QuestNpc {
            hunting_zone_id: 599,
            template_id: 5022,
        },
    );
}

fn check_patrol_assist(
    catalog: RuntimeCatalog,
    zone: i32,
    guard_key: QuestNpc,
    enemy_key: QuestNpc,
) {
    use tera_protocol::packets::{S_EACH_SKILL_RESULT, S_NPC_LOCATION};
    let catalog = Arc::new(catalog);
    let space = WorldSpace::Shared(zone);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let index = registry.snapshot(|_| true);
    let (guard, enemy) = registry
        .npcs
        .values()
        .filter(|npc| npc.template.key == guard_key)
        .filter_map(|npc| Some((npc.game_id, npc.find_npc_target(&index)?)))
        .filter(|&(_, id)| registry.npcs[&id].template.key == enemy_key)
        .min_by_key(|&(id, _)| id)
        .expect("no guard beside the requested enemy");
    registry.npcs.retain(|&id, _| id == guard || id == enemy);
    let (players, mut inbox) = watcher(&registry);
    let destination = registry.npcs[&enemy].xyz;
    let npc = registry.npcs.get_mut(&guard).unwrap();
    let [x, y, z] = npc.xyz;
    {
        let mut online = players.lock();
        let player = online.players.get_mut(&1).unwrap();
        player.zone = zone;
        [player.x, player.y, player.z] = [x, y, z];
        player.hp = 10000;
        player.max_hp = player.hp;
        // Start a real walk without waiting for a random idle roll.
        npc.wander_target = Some(destination);
        npc.idle(&online, Instant::now());
    }
    let position = npc.xyz;
    assert_ne!(position, [x, y, z]);
    registry.apply_damage(space, enemy, 1, 1).unwrap();
    assert_eq!(registry.npcs[&enemy].aggro_target, Some(1));
    let hp = registry.npcs[&enemy].hp;
    let usage = crate::fallbacks::Usage::default();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut walked = false;
    let mut stopped = false;
    loop {
        registry.tick(&players, &usage, None);
        while let Ok(frame) = inbox.try_recv() {
            match u16::from_le_bytes([frame[2], frame[3]]) {
                S_NPC_LOCATION::OPCODE => {
                    let loc = S_NPC_LOCATION::decode(&frame).unwrap();
                    if loc.GameId == guard {
                        if loc.MoveType == 0 && [loc.DestX, loc.DestY, loc.DestZ] == destination {
                            walked = true;
                        }
                        if loc.MoveType == 7 && [loc.DestX, loc.DestY, loc.DestZ] == position {
                            stopped = walked;
                        }
                    }
                }
                S_NPC_STATUS::OPCODE => {
                    let status = S_NPC_STATUS::decode(&frame).unwrap();
                    if status.GameId == guard && status.Status == 2 {
                        assert!(stopped, "guard entered combat without stopping its walk");
                    }
                }
                S_EACH_SKILL_RESULT::OPCODE => {
                    let hit = S_EACH_SKILL_RESULT::decode(&frame).unwrap();
                    if hit.Source == guard && hit.Target == enemy && hit.Value > 0 {
                        assert!(registry.npcs[&enemy].hp < hp);
                        if registry.npcs[&enemy].alive {
                            assert_eq!(registry.npcs[&enemy].aggro_target, Some(1));
                        }
                        assert!(stopped, "guard hit the enemy without stopping its walk");
                        assert!(registry.npcs[&guard].wander_target.is_none());
                        return;
                    }
                }
                _ => {}
            }
        }
        assert!(Instant::now() < deadline, "guard did not hit the enemy");
        std::thread::sleep(Duration::from_millis(50));
    }
}
