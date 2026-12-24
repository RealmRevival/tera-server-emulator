// SPDX-License-Identifier: AGPL-3.0-only

use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

use tera_datacenter::{QuestNpc, RuntimeCatalog};
use tera_protocol::{
    packets::{
        S_ACTION_STAGE, S_DIALOG_EVENT, S_EACH_SKILL_RESULT, S_NPC_LOCATION, S_NPC_STATUS,
        S_SOCIAL_CANCEL, S_SPAWN_USER,
    },
    wire::Packet,
};
use tokio::sync::mpsc;

use super::super::{NpcRegistry, WorldSpace};
use crate::online::{Player, Players};
use crate::party::CopyId;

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
            {"Id":70001,"DurationMs":100,"FollowUps":[{"AbnormalityId":70002}]},
            {"Id":70002,"DurationMs":5000},
            {"Id":70003,"DurationMs":100,"Companions":[{"AbnormalityId":70002,"EndsWithOwner":true}]},
            {"Id":2060,"DurationMs":5000,"Shield":400,
             "Companions":[{"AbnormalityId":70002,"EndsWithOwner":true}]},
            {"Id":70006,"DurationMs":5000,"Immunity":64},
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

    // Each NPC enters combat once and stays there while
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
        fixed: Default::default(),
        own_side: false,
        breaks_immunity: false,
        place: crate::game::target_count::Crowd::ALONE,
        categories: Vec::new(),
        stats: crate::damage::Attacker::npc(99, 5022, 5, 0.0, false),
        type_factors: Default::default(),
        from: [150.0, 0.0, 0.0],
    };
    registry.npc_hits.push(hit);
    let online = players.lock();
    registry.apply_npc_hits(&online, Instant::now());
    assert!(registry.npcs[&guard].alive);
    assert_eq!(registry.npcs[&guard].hp, 1);
}

/// The raider chases a player who flies low, and lets go of one it cannot strike.
#[test]
fn a_monster_lets_go_of_a_flier_only_beyond_its_reach() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    for (up, held) in [(20.0, true), (3_000.0, false)] {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(space, &catalog);
        let raider = find(&registry, RAIDER);
        let (players, _inbox) = watcher(&registry);
        registry.apply_damage(space, raider, 1, 1).unwrap();
        {
            let mut online = players.lock();
            let player = online.players.get_mut(&1).unwrap();
            let [x, y, z] = registry.npcs[&raider].xyz;
            (player.x, player.y, player.z) = (x, y, z + up);
            player.soaring = Some(Vec::new());
            assert!(player.targetable() && player.off_ground());
            assert_eq!(registry.npcs[&raider].can_reach(player), held);
        }
        let usage = crate::fallbacks::Usage::default();
        for _ in 0..20 {
            registry.tick(&players, &usage, None);
            std::thread::sleep(Duration::from_millis(5));
        }
        let target = registry.npcs[&raider].aggro_target;
        assert_eq!(target.is_some(), held, "{up} above");
    }
}

/// The client crashes on an attack its data does not have.
#[test]
fn a_monster_without_attack_skills_takes_hits_but_never_attacks() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let raider = find(&registry, RAIDER);
    registry
        .npcs
        .get_mut(&raider)
        .unwrap()
        .attack_skills
        .clear();
    let (players, mut inbox) = watcher(&registry);
    let usage = crate::fallbacks::Usage::default();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(2_000) {
        registry.tick(&players, &usage, None);
        std::thread::sleep(Duration::from_millis(10));
    }
    let npc = &registry.npcs[&raider];
    assert!(npc.hp < npc.max_hp && npc.npc_target.is_some());
    while let Ok(frame) = inbox.try_recv() {
        if u16::from_le_bytes([frame[2], frame[3]]) == S_ACTION_STAGE::OPCODE {
            assert_ne!(S_ACTION_STAGE::decode(&frame).unwrap().GameId, raider);
        }
    }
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
        // The stun may have ended since the loop looked, and then the guard may act.
        let acted = registry.npcs[&guard].npc_target.is_some();
        assert!(!acted || Instant::now() >= stun_ends, "stunned guard acted");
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

fn stepstone_catalog() -> RuntimeCatalog {
    let path = std::env::var_os("TERA_TEST_CATALOG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
        });
    let mut catalog = RuntimeCatalog::from_cache(&path).unwrap();
    catalog.load_embedded_world_content().unwrap();
    catalog
}

#[test]
#[ignore = "requires a local GF catalog"]
fn emun_damages_a_player_engaged_enemy_in_shadetree() {
    let catalog = Arc::new(stepstone_catalog());
    let space = WorldSpace::Copy(9828, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    let quest = tera_database::SavedQuest {
        id: 59906,
        step: 3,
        progress: 0,
        target_count: 1,
        completed: false,
        terminal_task: None,
    };
    // The events of the map bring everybody who fights there.
    registry.quest_progress(space, 1, &[(quest.id, quest.step)]);
    registry.ensure_space(space, &catalog);
    for _ in 0..80 {
        registry.run_events(&mut Players::default().lock(), Instant::now());
    }
    let origin = [18453.52, 8866.715, -3399.898];
    let mut visible = std::collections::HashSet::new();
    // The events of the map bring the party with task 3.
    registry.quest_progress(space, 1, &[(quest.id, quest.step)]);
    registry.ensure_space(space, &catalog);
    for _ in 0..80 {
        let players = Players::default();
        registry.run_events(&mut players.lock(), Instant::now());
    }
    registry.spawn_near(
        space,
        &catalog,
        origin,
        &mut visible,
        &std::collections::HashMap::from([(quest.id, &quest)]),
        super::super::tests::anyone(),
    );
    let emun = find(
        &registry,
        QuestNpc {
            hunting_zone_id: 828,
            template_id: 102,
        },
    );
    assert!(visible.contains(&emun));
    // The sentry beside Emun is the player's target, independent of the ally AI.
    let sentry = QuestNpc {
        hunting_zone_id: 828,
        template_id: 5006,
    };
    let distance = |npc: &super::super::SpawnedNpc| super::super::dist_sq_2d(origin, npc.xyz);
    let enemy = registry
        .npcs
        .values()
        .filter(|npc| npc.template.key == sentry)
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .unwrap()
        .game_id;
    assert!(visible.contains(&enemy));
    assert_assist(registry, space, origin, visible, emun, enemy);
}

#[test]
fn guard_assists_without_taking_aggro_from_the_player() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let guard = find(&registry, GUARD);
    let enemy = find(&registry, RAIDER);
    let visible = registry.npcs.keys().copied().collect();
    assert_assist(registry, space, [50.0, 0.0, 0.0], visible, guard, enemy);
}

fn assert_assist(
    mut registry: NpcRegistry,
    space: WorldSpace,
    origin: [f32; 3],
    visible: std::collections::HashSet<u64>,
    ally: u64,
    enemy: u64,
) {
    registry.enable_impact_deadlines();
    let (players, mut inbox) = watcher(&registry);
    {
        let mut online = players.lock();
        let mut player = online.players.remove(&1).unwrap();
        player.zone = space.zone_id();
        player.instance = space.copy();
        player.visible_npcs = visible;
        [player.x, player.y, player.z] = origin;
        // Without armour among eight monsters: it must outlive the ally's first hit.
        player.hp = 100_000_000;
        player.max_hp = player.hp;
        online.players.insert(1, player);
    }
    registry.apply_damage(space, enemy, 1, 1).unwrap();
    let hp = registry.npcs[&enemy].hp;
    let usage = crate::fallbacks::Usage::default();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        registry.dispatch_impacts(&players, None);
        registry.tick(&players, &usage, None);
        while let Ok(frame) = inbox.try_recv() {
            if u16::from_le_bytes([frame[2], frame[3]]) == S_EACH_SKILL_RESULT::OPCODE {
                let hit = S_EACH_SKILL_RESULT::decode(&frame).unwrap();
                if hit.Source == ally && hit.Target == enemy && hit.Value > 0 {
                    assert!(registry.npcs[&enemy].hp < hp);
                    assert_eq!(registry.npcs[&enemy].aggro_target, Some(1));
                    return;
                }
            }
        }
        let npc = &registry.npcs[&ally];
        assert!(
            Instant::now() < deadline,
            "Ally failed to hit {enemy}, target {:?}, attacks {}, pos {:?}",
            npc.npc_target,
            npc.attacks_started,
            npc.xyz
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "requires a local GF catalog"]
fn stepstone_runtime_catalog() {
    let catalog = stepstone_catalog();
    let letter = catalog.document_page(81257).unwrap();
    assert_eq!(letter.text_id, 1);
    assert!(letter.close_button.is_some());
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
    // On its round far from its spawn it fights whoever is there, since a fight counts from where
    // it begins. In view but beyond the leash, a raider would only drag it out and back again.
    index.get_mut(&raider).unwrap().returning = false;
    let guard_npc = registry.npcs.get_mut(&guard).unwrap();
    guard_npc.xyz = [2_200.0, 0.0, 0.0];
    guard_npc.template.behavior.leash_range = 300.0;
    guard_npc.template.behavior.aggro_radius = 500.0;
    index.get_mut(&raider).unwrap().xyz = [2_350.0, 0.0, 0.0];
    assert_eq!(registry.npcs[&guard].find_npc_target(&index), Some(raider));
    index.get_mut(&raider).unwrap().xyz = [2_600.0, 0.0, 0.0];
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
        },
    );
    let mut online = players.lock();
    let now = Instant::now();
    let conversation = Arc::new(());
    // An actively walking NPC broadcasts MoveType = 7 (STOP) before S_DIALOG_EVENT.
    registry.npcs.get_mut(&guard).unwrap().moving_speed = Some(60);
    registry.dialog_event(
        &online,
        guard,
        1,
        (0, 59902001, 0),
        Arc::downgrade(&conversation),
        now,
    );
    let npc = registry.npcs.get_mut(&guard).unwrap();
    assert!(npc.in_conversation(&online, now));
    let stop = S_NPC_LOCATION::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!((stop.GameId, stop.MoveType, stop.Speed), (guard, 7, 60));
    let opened = S_DIALOG_EVENT::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!(
        (
            opened.Npc,
            opened.User,
            opened.Type,
            opened.TextId,
            opened.Page
        ),
        (guard, crate::online::game_id(1), 0, 59902001, 0)
    );
    // A partner who goes silent is forgotten, so the NPC cannot stay frozen.
    assert!(!npc.in_conversation(&online, now + Duration::from_secs(121)));
    let timed_out = S_SOCIAL_CANCEL::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!(timed_out.Target, guard);
    registry.dialog_event(
        &online,
        guard,
        1,
        (0, 59902001, 1),
        Arc::downgrade(&conversation),
        now,
    );
    let reopened = S_DIALOG_EVENT::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!(
        (reopened.Type, reopened.TextId, reopened.Page),
        (0, 59902001, 1)
    );
    registry.dialog_event(
        &online,
        guard,
        1,
        (2, 0, 0),
        Arc::downgrade(&conversation),
        now,
    );
    assert!(
        !registry
            .npcs
            .get_mut(&guard)
            .unwrap()
            .in_conversation(&online, now)
    );
    // S_SOCIAL_CANCEL precedes S_DIALOG_EVENT(type=2).
    let cancel = S_SOCIAL_CANCEL::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!(cancel.Target, guard);
    let closed = S_DIALOG_EVENT::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!((closed.Type, closed.TextId, closed.Page), (2, 0, 0));

    // A duplicate close must not stop the next walk or cancel the pose twice.
    registry.npcs.get_mut(&guard).unwrap().moving_speed = Some(60);
    registry.dialog_event(&online, guard, 1, (2, 0, 0), Default::default(), now);
    assert_eq!(registry.npcs[&guard].moving_speed, Some(60));
    assert!(inbox.try_recv().is_err());
    registry.npcs.get_mut(&guard).unwrap().moving_speed = None;

    // Travel and re-entry can both finish between simulation ticks.
    registry.dialog_event(
        &online,
        guard,
        1,
        (0, 59902001, 0),
        Arc::downgrade(&conversation),
        now,
    );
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
fn wandering_ally_stops_before_engaging_enemy() {
    let catalog = Arc::new(guard_catalog());
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(WorldSpace::Shared(ZONE), &catalog);
    let (guard, raider) = (find(&registry, GUARD), find(&registry, RAIDER));
    let (players, mut inbox) = watcher(&registry);
    let usage = crate::fallbacks::Usage::default();
    let npc = registry.npcs.get_mut(&guard).unwrap();
    npc.wander_target = Some([0.0, 200.0, 0.0]);
    npc.moving_speed = Some(60);

    registry.tick(&players, &usage, None);

    let guard_state = &registry.npcs[&guard];
    assert_eq!(guard_state.npc_target, Some(raider));
    assert!(guard_state.wander_target.is_none());
    let stop = S_NPC_LOCATION::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!((stop.GameId, stop.MoveType, stop.Speed), (guard, 7, 60));
    let status = S_NPC_STATUS::decode(&inbox.try_recv().unwrap()).unwrap();
    assert_eq!(
        (status.GameId, status.Status, status.Target),
        (guard, 2, raider)
    );
}

#[test]
fn monster_aoe_ignores_non_fighter_villagers_like_teleportals() {
    let directory = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &str| {
        std::fs::write(directory.path().join(name), content).unwrap();
    };
    write("teleports.json", "[]");
    write("work_objects.json", "[]");
    write("quests.json", "[]");
    write("abnormalities.json", "[]");
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":99,"TemplateId":165,"Skills":[
            {"SkillId":1101,"DurationMs":700,"HitDelayMs":300,"AttackRange":200.0,"TotalAtk":0.0,
             "MotionOnly":true,"Impacts":[{"DelayMs":300,"Areas":[{"Radius":250.0}]}]}]},
           {"HuntingZoneId":99,"TemplateId":5022,"Skills":[
            {"SkillId":1101,"DurationMs":700,"HitDelayMs":300,"AttackRange":200.0,"TotalAtk":10.0,
             "Impacts":[{"DelayMs":300,"Areas":[{"Radius":300.0,"Angle":360.0,"MaxTargets":10}]}]}]}]"#,
    );
    write(
        "npcs.tsv",
        "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
         99\t165\t61\t20\t4000\t1\t1\tGuard\n\
         99\t1000\t600920\t65\t10000\t1\t1\tTeleportal\n\
         99\t5022\t62\t5\t3000\t1\t0\tRaider\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         9099\t99\t165\t0\t0\t0\n\
         9099\t99\t1000\t160\t0\t0\n\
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
    let catalog = Arc::new(catalog);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(WorldSpace::Shared(ZONE), &catalog);
    let (guard, teleportal) = (
        find(&registry, GUARD),
        find(
            &registry,
            QuestNpc {
                hunting_zone_id: 99,
                template_id: 1000,
            },
        ),
    );
    let (players, _inbox) = watcher(&registry);
    let usage = crate::fallbacks::Usage::default();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        registry.tick(&players, &usage, None);
        if registry.npcs[&guard].hp < registry.npcs[&guard].max_hp {
            break;
        }
        assert!(Instant::now() < deadline, "raider AoE never hit guard");
        std::thread::sleep(Duration::from_millis(10));
    }
    let portal = &registry.npcs[&teleportal];
    assert_eq!(portal.hp, portal.max_hp);
    assert!(portal.npc_target.is_none());
    assert!(portal.active_attack.is_none());
}

#[test]
fn a_player_summon_follows_its_owner_fights_the_owner_target_and_expires() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let raider = find(&registry, RAIDER);
    let (players, _inbox) = watcher(&registry);
    let now = Instant::now();
    let spec = tera_assets::PlayerSummon {
        delay_ms: 0,
        hunting_zone_id: GUARD.hunting_zone_id,
        template_id: GUARD.template_id,
        distance: 25.0,
        hp_ratio: 1.0,
        atk_ratio: 1.0,
        def_ratio: 1.0,
        aggro_rate: 0.0,
        lifetime_ms: 1_000,
        owner_abnormality_id: 0,
        bonus_hp_rate: 0.5,
    };
    let request = |anchor| super::super::SummonRequest {
        owner: 1,
        owner_max_hp: 100,
        sacrificed_hp: 20,
        owner_attack: 30,
        owner_defence: 40,
        anchor,
        heading: 0,
        spec,
        bonus: Default::default(),
    };
    let (own_hp, own_attack, own_defence) = {
        let guard = &registry.npcs[&find(&registry, GUARD)];
        (guard.max_hp, guard.template.attack, guard.template.defence)
    };
    let summon = {
        let mut online = players.lock();
        registry
            .spawn_player_summon(
                &mut online,
                &catalog,
                space,
                request([3_000.0, 0.0, 0.0]),
                now,
            )
            .unwrap()
    };
    assert_eq!(registry.npcs[&summon].xyz, [3_025.0, 0.0, 0.0]);
    // Its owner's sacrifice, health, weapon and armour add to the template's values.
    let npc = &registry.npcs[&summon];
    assert_eq!((npc.max_hp, npc.hp), (own_hp + 70, own_hp + 70));
    assert_eq!(npc.template.attack, own_attack + 30.0);
    assert_eq!(npc.template.defence, own_defence + 40.0);

    // Its home follows the owner, and it goes after what the owner strikes.
    registry.note_owner_target(1, raider);
    registry.update_player_summons(&mut players.lock(), now);
    let npc = &registry.npcs[&summon];
    assert_eq!(npc.spawn_xyz, [3_000.0, 0.0, 0.0]);
    assert_eq!(npc.npc_target, Some(raider));

    // A recast replaces it; once its life time ends it leaves.
    let replacement = registry
        .spawn_player_summon(
            &mut players.lock(),
            &catalog,
            space,
            request([3_000.0, 0.0, 0.0]),
            now,
        )
        .unwrap();
    assert!(!registry.npcs.contains_key(&summon));
    registry.update_player_summons(&mut players.lock(), now + Duration::from_millis(1_100));
    assert!(!registry.npcs.contains_key(&replacement));

    // Glyphs: 25% more damage and defence, and a quarter longer.
    let bonus = tera_datacenter::SummonBonus {
        damage: 1.25,
        defence: 1.25,
        duration: 1.25,
        ..Default::default()
    };
    let glyphed = super::super::SummonRequest {
        bonus,
        ..request([3_000.0, 0.0, 0.0])
    };
    let summon = registry
        .spawn_player_summon(&mut players.lock(), &catalog, space, glyphed, now)
        .unwrap();
    let npc = &registry.npcs[&summon];
    let rate = tera_assets::constant("attack_stat_rate");
    let damage = |attack: f32| 1.0 + f64::from(attack) * rate;
    let grown = damage(npc.template.attack) / damage(own_attack + 30.0);
    assert!((grown - 1.25).abs() < 1e-4, "{grown}");
    assert_eq!(npc.template.defence, (own_defence + 40.0) * 1.25);
    for (after, stays) in [(1_200, true), (1_300, false)] {
        registry.update_player_summons(&mut players.lock(), now + Duration::from_millis(after));
        assert_eq!(registry.npcs.contains_key(&summon), stays);
    }
}

#[test]
fn summon_commands_and_decoys_steer_player_summons() {
    use tera_datacenter::SummonCommand;
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let raider = find(&registry, RAIDER);
    let (players, _inbox) = watcher(&registry);
    let now = Instant::now();
    let spec = tera_assets::PlayerSummon {
        delay_ms: 0,
        hunting_zone_id: GUARD.hunting_zone_id,
        template_id: GUARD.template_id,
        distance: 0.0,
        hp_ratio: 1.0,
        atk_ratio: 1.0,
        def_ratio: 1.0,
        aggro_rate: 2.0,
        lifetime_ms: 60_000,
        owner_abnormality_id: 0,
        bonus_hp_rate: 0.5,
    };
    let summon = registry
        .spawn_player_summon(
            &mut players.lock(),
            &catalog,
            space,
            super::super::SummonRequest {
                owner: 1,
                owner_max_hp: 100,
                sacrificed_hp: 0,
                owner_attack: 0,
                owner_defence: 0,
                anchor: [100.0, 0.0, 0.0],
                heading: 0,
                spec,
                bonus: Default::default(),
            },
            now,
        )
        .unwrap();

    // Command: Attack picks the nearest monster around the caster.
    registry.command_player_summons(1, SummonCommand::Attack, (0, [100.0, 0.0, 0.0], 600.0));
    registry.update_player_summons(&mut players.lock(), now);
    assert_eq!(registry.npcs[&summon].npc_target, Some(raider));

    // Command: Stand by drops the fight and holds the summon where it is.
    registry.command_player_summons(1, SummonCommand::StandBy, (0, [100.0, 0.0, 0.0], 600.0));
    registry.update_player_summons(&mut players.lock(), now);
    let npc = &registry.npcs[&summon];
    assert_eq!((npc.npc_target, npc.spawn_xyz), (None, npc.xyz));

    // Command: Follow sends it back to its owner.
    registry.command_player_summons(1, SummonCommand::Follow, (0, [100.0, 0.0, 0.0], 600.0));
    registry.update_player_summons(&mut players.lock(), now);
    assert_eq!(registry.npcs[&summon].spawn_xyz, [3_000.0, 0.0, 0.0]);

    // A monster fighting the owner near the decoy turns to it, and back once it is gone.
    registry.npcs.get_mut(&raider).unwrap().aggro_target = Some(1);
    registry.update_player_summons(&mut players.lock(), now);
    assert_eq!(registry.npcs[&raider].decoy, Some(summon));
    let usage = crate::fallbacks::Usage::default();
    registry.tick(&players, &usage, None);
    assert_eq!(registry.npcs[&raider].npc_target, Some(summon));
    registry.npcs.get_mut(&summon).unwrap().alive = false;
    registry.tick(&players, &usage, None);
    assert_eq!(registry.npcs[&raider].decoy, None);
}

#[test]
fn an_npc_shield_absorbs_hits_and_ends_with_its_companion_when_used_up() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    let raider = find(&registry, RAIDER);
    let (players, _inbox) = watcher(&registry);
    let usage = crate::fallbacks::Usage::default();
    let begun = registry.put_abnormality(space, raider, 2060);
    assert_eq!(begun.len(), 2, "the shield and its companion begin");
    for (applied, held) in [(0, 2), (200, 0)] {
        let hit = registry.apply_damage(space, raider, 1, 300).unwrap();
        assert_eq!(hit.applied_damage, applied);
        assert!(hit.landed);
        registry.tick(&players, &usage, None);
        assert_eq!(registry.npcs[&raider].abnormalities.len(), held);
    }
    // An immunity to the damage of hits spares the HP, not the shield.
    let hp = registry.npcs[&raider].hp;
    registry.put_abnormality(space, raider, 2060);
    registry.put_abnormality(space, raider, 70006);
    let hit = registry.apply_damage(space, raider, 1, 300).unwrap();
    assert_eq!((hit.applied_damage, hit.landed), (0, true));
    let raider = &registry.npcs[&raider];
    assert_eq!((raider.shield.pool, raider.hp), (100, hp));
}

#[test]
fn a_monster_gives_up_a_player_on_a_pegasus() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let target = |flying: bool| {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(space, &catalog);
        let raider = find(&registry, RAIDER);
        registry.npcs.retain(|&id, _| id == raider);
        let (players, _inbox) = watcher(&registry);
        if let Some(player) = players.lock().players.get_mut(&1) {
            (player.x, player.flying) = (200.0, flying);
        }
        registry.apply_damage(space, raider, 1, 1).unwrap();
        assert_eq!(registry.npcs[&raider].aggro_target, Some(1));
        registry.tick(&players, &crate::fallbacks::Usage::default(), None);
        registry.npcs[&raider].aggro_target
    };
    assert_eq!(target(false), Some(1));
    assert_eq!(target(true), None);
}

#[test]
fn a_kill_by_reflection_counts_for_the_player_who_reflected() {
    let catalog = Arc::new(guard_catalog());
    let space = WorldSpace::Shared(ZONE);
    let (reflecting, elsewhere) = (2, 3);
    for (by, credited) in [(reflecting, reflecting), (elsewhere, 1)] {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(space, &catalog);
        let raider = find(&registry, RAIDER);
        let (players, _inbox) = watcher(&registry);
        let mut online = players.lock();
        let mut kills = std::collections::HashMap::new();
        for id in [1, reflecting, elsewhere] {
            let mut player = online.players[&1].clone();
            let (work_mailbox, inbox) = mpsc::channel(8);
            (player.id, player.work_mailbox) = (id, work_mailbox);
            if id == elsewhere {
                player.zone = ZONE + 1;
            }
            online.players.insert(id, player);
            kills.insert(id, inbox);
        }
        // The raider is after the first player and strikes another one along with it.
        let npc = registry.npcs.get_mut(&raider).unwrap();
        npc.aggro_target = Some(1);
        npc.last_player_attacker = Some(1);
        npc.hp = 10;
        for (damage, left) in [(4, 6), (50, 0)] {
            registry.recoils.push(super::Recoil {
                npc: raider,
                player: by,
                damage,
            });
            registry.apply_npc_hits(&online, Instant::now());
            assert_eq!(registry.npcs[&raider].hp, left);
        }
        assert!(!registry.npcs[&raider].alive);
        for (id, inbox) in &mut kills {
            let killed = matches!(
                inbox.try_recv(),
                Ok(crate::online::WorkEvent::NpcKilled(kill)) if kill.npc_id == raider
            );
            assert_eq!(killed, *id == credited, "player {id}");
        }
    }
}

/// A guard does not notice a monster that is back for a quest, and the blow of the monster at a
/// player spares the guard beside them. Without that the guard could die for the dungeon.
#[test]
fn a_monster_that_is_back_and_the_guards_leave_each_other_alone() {
    for (back, deadlines) in [(false, false), (false, true), (true, false), (true, true)] {
        let catalog = Arc::new(guard_catalog());
        let mut registry = NpcRegistry::default();
        if deadlines {
            registry.enable_impact_deadlines();
        }
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(WorldSpace::Shared(ZONE), &catalog);
        let (guard, raider) = (find(&registry, GUARD), find(&registry, RAIDER));
        let npc = registry.npcs.get_mut(&raider).unwrap();
        (npc.back, npc.encore) = (back, back.then_some(RAIDER));
        let index = registry.snapshot(|_| true);
        let seen = registry.npcs[&guard].find_npc_target(&index);
        assert_eq!(seen, (!back).then_some(raider));
        let (players, _inbox) = watcher(&registry);
        let mut hero = players.lock().players.remove(&1).unwrap();
        (hero.x, hero.y) = (150.0, 50.0);
        players.lock().players.insert(1, hero);
        let space = WorldSpace::Shared(ZONE);
        registry.apply_damage(space, raider, 1, 1).unwrap();
        let wounded = registry.npcs[&raider].hp;
        let usage = crate::fallbacks::Usage::default();
        let deadline = Instant::now() + Duration::from_secs(4);
        let landed = |registry: &NpcRegistry| {
            let attack = registry.npcs[&raider].active_attack.as_ref();
            attack.is_some_and(|attack| attack.impacts.is_empty())
        };
        while !landed(&registry) {
            assert!(Instant::now() < deadline, "the monster never struck");
            std::thread::sleep(Duration::from_millis(10));
            if deadlines {
                registry.dispatch_impacts(&players, None);
            }
            registry.tick(&players, &usage, None);
        }
        let (guard, raider) = (&registry.npcs[&guard], &registry.npcs[&raider]);
        assert_eq!(guard.hp == guard.max_hp, back, "{deadlines}");
        if back {
            assert!(guard.npc_target.is_none() && raider.npc_target.is_none());
            assert_eq!(raider.hp, wounded);
        }
    }
}

/// What a summon takes is its player's, what a guard takes is lost to all players.
#[test]
fn blows_of_guards_and_summons_are_told_apart() {
    let catalog = Arc::new(guard_catalog());
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(WorldSpace::Shared(ZONE), &catalog);
    let (guard, raider) = (find(&registry, GUARD), find(&registry, RAIDER));
    let (players, _inbox) = watcher(&registry);
    let online = players.lock();
    let strike = |registry: &mut NpcRegistry| {
        let before = registry.npcs[&raider].hp;
        registry.npc_hits.push(super::PendingNpcHit {
            attacker: guard,
            target: raider,
            skill_id: 1101,
            damage: 5,
            power: 0.0,
            fixed: Default::default(),
            own_side: false,
            breaks_immunity: false,
            place: crate::game::target_count::Crowd::ALONE,
            categories: Vec::new(),
            stats: crate::damage::Attacker::npc(99, 5022, 5, 0.0, false),
            type_factors: Default::default(),
            from: [150.0, 0.0, 0.0],
        });
        registry.apply_npc_hits(&online, Instant::now());
        before - registry.npcs[&raider].hp
    };
    let by_guard = strike(&mut registry);
    assert!(by_guard > 0);
    assert!(registry.npcs[&raider].tally.strikes().is_empty());
    let owner = crate::npcs::player_summons::PlayerOwner {
        char_id: 2,
        expires_at: Instant::now() + Duration::from_secs(60),
        target: None,
        draws_aggro: false,
        standing: false,
    };
    registry.npcs.get_mut(&guard).unwrap().player_owner = Some(owner);
    let by_summon = strike(&mut registry);
    let npc = &registry.npcs[&raider];
    assert_eq!(npc.tally.hitters, std::collections::HashSet::from([2]));
    let strike = &npc.tally.strikes()[0];
    assert_eq!((strike.player, strike.dealt), (2, by_summon));
    let loot = npc.tally.reward(by_summon, npc.max_hp).loot;
    assert_eq!(loot, by_summon as f64 / (by_guard + by_summon) as f64);
}
