// SPDX-License-Identifier: AGPL-3.0-only

use tera_datacenter::QuestNpc;
use tera_protocol::{
    packets::{S_CONTENTS_TIMER, S_CREATURE_CHANGE_HP},
    wire::Packet,
};
use tokio::sync::mpsc;

use super::super::tests::{BOSS, DEVICE, ZONE, catalog_with, player};
use super::*;
use crate::{
    online::{Player, Players},
    party::CopyId,
};

pub(in crate::game::npcs::events) const SPACE: WorldSpace = WorldSpace::Shared(ZONE);
const FENCE: &str =
    r#""fence": [[0, 0], [1000, 0], [1000, 1000], [0, 1000]], "minZ": -100, "maxZ": 100"#;

pub(in crate::game::npcs::events) struct Scene {
    pub registry: NpcRegistry,
    pub players: Players,
    pub now: Instant,
    pub inbox: (mpsc::Receiver<Vec<u8>>, mpsc::Receiver<WorkEvent>),
}

/// One NPC of a territory; template 5000 or 6000.
pub(in crate::game::npcs::events) fn npc(template: u32, x: i32, more: &str) -> String {
    format!(
        r#"{{"npc": {{"huntingZoneId": 88, "templateId": {template}}}, "x": {x}.0, "y": 0.0,
             "z": 0.0{more}}}"#
    )
}

pub(in crate::game::npcs::events) fn territory(id: u32, more: &str, npcs: &[String]) -> String {
    format!(
        r#"{{"id": {id}, "eventOnly": true{more}, "npcs": [{}]}}"#,
        npcs.join(",")
    )
}

pub(in crate::game::npcs::events) fn event(trigger: &str, tasks: &str) -> String {
    format!(r#"{{"zoneId": {ZONE}, "repeat": true, "trigger": {trigger}, "tasks": [{tasks}]}}"#)
}

pub(in crate::game::npcs::events) fn flag(name: &str) -> String {
    format!(r#"{{"action": {{"flag": {{"name": "{name}", "value": 1}}}}}}"#)
}

impl Scene {
    pub fn new(events: &[String], territories: &[String]) -> Self {
        Self::with(events, territories, "")
    }

    /// [`Self::new`] with more sections of world content.
    pub fn with(events: &[String], territories: &[String], more: &str) -> Self {
        let world = format!(
            r#"{{"dungeonEvents": [{}], "eventTerritories": [{}]{more}}}"#,
            events.join(","),
            territories.join(",")
        );
        let catalog = Arc::new(catalog_with(&world));
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(SPACE, &catalog);
        // The placed boss of the fixture is not part of these scenes.
        registry.npcs.retain(|_, npc| npc.event_territory.is_some());
        let (mailbox, inbox) = mpsc::channel(256);
        let (work, work_inbox) = mpsc::channel(256);
        let players = Players::default();
        let hero = player(&registry, mailbox, work);
        players.lock().players.insert(1, hero);
        Self {
            registry,
            players,
            now: Instant::now(),
            inbox: (inbox, work_inbox),
        }
    }

    pub fn spawn(&mut self, territory: u32) {
        let catalog = self.registry.catalog.clone().unwrap();
        let online = self.players.lock();
        self.registry
            .spawn_territory(&online, &catalog, SPACE, territory);
    }

    /// Lets `ms` pass and runs what is due.
    pub fn pass(&mut self, ms: u64) {
        self.now += Duration::from_millis(ms);
        self.registry.run_events(&mut self.players.lock(), self.now);
    }

    pub fn living(&self, territory: u32) -> Vec<u64> {
        let npcs = self.registry.npcs.values();
        let mut ids: Vec<u64> = npcs
            .filter(|npc| npc.alive && npc.event_territory == Some(territory))
            .map(|npc| npc.game_id)
            .collect();
        ids.sort_unstable();
        ids
    }

    pub fn kill(&mut self, id: u64) {
        let online = self.players.lock();
        self.registry.kill_npc(&online, id, None, self.now);
    }

    /// A summon of `boss`, in territory 1 like its summoner.
    fn summon(&mut self, boss: u64, leaves_with_owner: bool) -> u64 {
        let catalog = self.registry.catalog.clone().unwrap();
        let spawn = NpcSpawn {
            zone_id: ZONE,
            npc: DEVICE,
            xyz: [0.0; 3],
            heading: 0,
            passive: false,
            patrol_points: Vec::new(),
        };
        let npc = self.registry.insert_spawn(SPACE, &catalog, &spawn, None);
        let npc = npc.unwrap();
        npc.event_territory = Some(1);
        npc.summoner = Some(crate::game::npcs::summons::Summoner {
            id: boss,
            leaves_with_owner,
            ..Default::default()
        });
        npc.game_id
    }

    pub fn flag(&self, name: &str) -> bool {
        let flags = &self.registry.events.flags;
        flags.get(&(SPACE.into(), name.to_owned())) == Some(&1)
    }

    pub fn clear_flag(&mut self, name: &str) {
        self.registry.set_event_flag(SPACE, name, 0);
    }
}

#[test]
fn a_spawn_step_brings_every_party_whole_and_only_the_last_death_clears_it() {
    let party = |id| format!(r#", "party": {id}"#);
    let members = [
        npc(5000, 100, &party(1)),
        npc(6000, 200, &party(1)),
        npc(6000, 300, &party(2)),
        npc(6000, 400, r#", "count": 2"#),
    ];
    let mut scene = Scene::new(
        &[event(r#"{"eliminate": 1}"#, &flag("cleared"))],
        &[territory(1, "", &members)],
    );
    scene.spawn(1);
    assert_eq!(scene.living(1).len(), 5);
    let killed = scene.living(1)[0];
    scene.kill(killed);
    // Another step brings back only the missing one.
    scene.spawn(1);
    assert_eq!(scene.living(1).len(), 5);
    let ids = scene.living(1);
    for (index, id) in ids.iter().enumerate() {
        assert!(!scene.flag("cleared"), "{index} of {} dead", ids.len());
        scene.kill(*id);
        scene.pass(10);
    }
    assert!(scene.flag("cleared"));
}

#[test]
fn a_territory_that_draws_holds_one_npc_or_none() {
    let chance = |x, value| npc(6000, x, &format!(r#", "chance": {value}"#));
    let sure = [chance(100, 0.4), chance(200, 0.6), chance(300, 0.0)];
    let mut scene = Scene::new(
        &[],
        &[
            territory(1, "", &sure),
            territory(2, "", &[chance(100, 0.0)]),
        ],
    );
    let mut places = std::collections::BTreeSet::new();
    for _ in 0..60 {
        scene.spawn(1);
        // Another spawn step finds it taken.
        scene.spawn(1);
        let [id] = scene.living(1)[..] else {
            panic!("one of three");
        };
        places.insert(scene.registry.npcs[&id].xyz[0] as i32);
        scene.registry.npcs.clear();
    }
    assert_eq!(places.into_iter().collect::<Vec<_>>(), [100, 200]);
    scene.spawn(2);
    assert!(scene.living(2).is_empty());
}

#[test]
fn removed_npcs_clear_nothing() {
    let mut scene = Scene::new(
        &[event(r#"{"eliminate": 1}"#, &flag("cleared"))],
        &[territory(1, "", &[npc(6000, 100, "")])],
    );
    scene.spawn(1);
    let catalog = scene.registry.catalog.clone().unwrap();
    scene
        .registry
        .despawn_territory(&mut scene.players.lock(), &catalog, SPACE, 1);
    scene.pass(10);
    assert!(scene.living(1).is_empty() && !scene.flag("cleared"));
}

#[test]
fn a_group_waits_for_all_its_territories_and_a_repeated_one_starts_each_time() {
    let mut scene = Scene::new(
        &[
            event(r#"{"eliminateAll": [1, 2]}"#, &flag("both")),
            event(r#"{"eliminateRepeatedly": 1}"#, &flag("first")),
        ],
        &[
            territory(1, "", &[npc(6000, 100, "")]),
            territory(2, "", &[npc(6000, 200, "")]),
        ],
    );
    scene.spawn(1);
    scene.spawn(2);
    let id = scene.living(1)[0];
    scene.kill(id);
    scene.pass(10);
    assert!(scene.flag("first") && !scene.flag("both"));
    // The first comes back, so its death counts no more.
    scene.clear_flag("first");
    scene.spawn(1);
    let id = scene.living(2)[0];
    scene.kill(id);
    scene.pass(10);
    assert!(!scene.flag("both"));
    let id = scene.living(1)[0];
    scene.kill(id);
    scene.pass(10);
    assert!(scene.flag("first") && scene.flag("both"));
}

#[test]
fn a_step_waits_until_its_territories_are_cleared() {
    let tasks = format!(
        r#"{{"action": {{"spawn": 1}}}}, {{"action": {{"spawn": 2}}, "waitCleared": [1, 2, 3]}},
           {}"#,
        flag("done")
    );
    let mut scene = Scene::new(
        &[event(r#"{"flag": "go"}"#, &tasks)],
        &[
            territory(1, "", &[npc(6000, 100, "")]),
            territory(2, "", &[npc(6000, 200, "")]),
        ],
    );
    scene.registry.set_event_flag(SPACE, "go", 1);
    scene.pass(10);
    for territory in [1, 2] {
        assert!(!scene.flag("done"));
        let id = scene.living(territory)[0];
        scene.kill(id);
        scene.pass(10);
    }
    // Nothing stands in territory 3, which does not hold the step up.
    assert!(scene.flag("done"));
}

/// An event that waits for the wave it spawned, and one that takes the wave away.
fn waiting_scene() -> Scene {
    let wave = format!(
        r#"{{"action": {{"spawn": 1}}, "waitCleared": [1]}}, {}"#,
        flag("done")
    );
    let mut scene = Scene::new(
        &[
            event(r#"{"flag": "go"}"#, &wave),
            event(r#"{"flag": "reset"}"#, r#"{"action": {"despawn": 1}}"#),
        ],
        &[territory(1, "", &[npc(5000, 100, "")])],
    );
    scene.registry.set_event_flag(SPACE, "go", 1);
    scene.pass(10);
    scene
}

#[test]
fn an_event_whose_wave_is_taken_away_ends_and_can_start_again() {
    let mut scene = waiting_scene();
    let first = scene.living(1);

    scene.registry.set_event_flag(SPACE, "reset", 1);
    scene.pass(10);
    assert!(scene.living(1).is_empty() && !scene.flag("done"));
    scene.registry.set_event_flag(SPACE, "go", 1);
    scene.pass(10);
    let second = scene.living(1);
    assert!(second.len() == 1 && second != first && !scene.flag("done"));
    scene.kill(second[0]);
    scene.pass(10);
    assert!(scene.flag("done"));
}

#[test]
fn an_event_goes_on_when_only_the_summons_of_its_dead_wave_are_taken_away() {
    let mut scene = waiting_scene();
    let boss = scene.living(1)[0];
    let summon = scene.summon(boss, false);
    scene.kill(boss);
    scene.pass(10);
    assert!(!scene.flag("done") && scene.living(1) == [summon]);
    scene.registry.set_event_flag(SPACE, "reset", 1);
    scene.pass(10);
    scene.pass(10);
    assert!(scene.flag("done"));
}

#[test]
fn several_flags_all_have_to_be_set() {
    let mut scene = Scene::new(&[event(r#"{"flag": "a, b,c"}"#, &flag("all"))], &[]);
    for name in ["c", "a"] {
        scene.registry.set_event_flag(SPACE, name, 1);
        scene.pass(10);
        assert!(!scene.flag("all"));
    }
    scene.registry.set_event_flag(SPACE, "d", 1);
    scene.registry.set_event_flag(SPACE, "b", 1);
    scene.pass(10);
    assert!(scene.flag("all"));
}

#[test]
fn one_alternative_of_an_event_runs() {
    let tasks = format!(
        r#"{}, {{"choice": 1, "action": {{"flag": {{"name": "second", "value": 1}}}}}}"#,
        flag("first")
    );
    let mut scene = Scene::new(
        &[format!(
            r#"{{"zoneId": {ZONE}, "repeat": true, "trigger": {{"flag": "go"}},
                 "chances": [0.5, 0.5], "tasks": [{tasks}]}}"#
        )],
        &[],
    );
    let mut seen = [0, 0];
    for _ in 0..60 {
        scene.clear_flag("first");
        scene.clear_flag("second");
        scene.registry.set_event_flag(SPACE, "go", 1);
        scene.pass(10);
        let ran = [scene.flag("first"), scene.flag("second")];
        assert_ne!(ran[0], ran[1], "exactly one");
        seen[usize::from(ran[1])] += 1;
    }
    assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
}

#[test]
fn npcs_come_back_alone_and_parties_together() {
    let alone = r#", "respawn": {"afterMs": 1000}"#;
    let together = r#", "party": 1, "respawn": {"afterMs": 3000, "party": true}"#;
    let mut scene = Scene::new(
        &[],
        &[
            territory(1, "", &[npc(6000, 100, alone), npc(6000, 200, "")]),
            territory(2, "", &[npc(5000, 300, together), npc(6000, 400, together)]),
        ],
    );
    scene.spawn(1);
    scene.spawn(2);
    for id in scene.living(1) {
        scene.kill(id);
    }
    let [first, last] = scene.living(2)[..] else {
        panic!("a party of two");
    };
    scene.kill(first);
    scene.pass(1_000);
    assert_eq!(
        scene.living(1).len(),
        1,
        "the one without a time stays away"
    );
    scene.pass(5_000);
    assert_eq!(scene.living(2), [last], "a member lives");
    scene.kill(last);
    scene.pass(2_900);
    assert!(scene.living(2).is_empty());
    scene.pass(200);
    assert_eq!(scene.living(2).len(), 2);
    // A despawn step ends the wait.
    for id in scene.living(2) {
        scene.kill(id);
    }
    let catalog = scene.registry.catalog.clone().unwrap();
    scene
        .registry
        .despawn_territory(&mut scene.players.lock(), &catalog, SPACE, 2);
    scene.pass(10_000);
    assert!(scene.living(2).is_empty());
}

#[test]
fn a_matched_party_meets_those_with_a_time_again_like_everybody() {
    let alone = r#", "respawn": {"afterMs": 1000}"#;
    let together = r#", "party": 1, "respawn": {"afterMs": 1000, "party": true}"#;
    let members = [
        npc(6000, 100, alone),
        npc(5000, 300, together),
        npc(6000, 400, together),
    ];
    let mut scene = Scene::new(&[], &[territory(1, "", &members)]);
    let catalog = scene.registry.catalog.clone().unwrap();
    for (space, back) in [(WorldSpace::Copy(ZONE, CopyId::matched(7)), 3), (SPACE, 3)] {
        scene.registry.npcs.clear();
        scene.registry.fill_territory(&catalog, space, 1);
        let ids = scene.living(1);
        scene.kill(ids[0]);
        let party = scene.registry.npcs[&ids[2]].event_party.unwrap();
        scene.kill(ids[1]);
        scene.registry.revive_party(party, scene.now);
        scene.kill(ids[2]);
        scene.pass(5_000);
        assert_eq!(scene.living(1).len(), back);
    }
}

#[test]
fn a_party_that_went_home_gets_its_dead_back_in_peace() {
    let together = r#", "party": 1, "respawn": {"afterMs": 3000, "party": true}"#;
    let members = [npc(5000, 300, together), npc(6000, 400, together)];
    let mut scene = Scene::new(&[], &[territory(1, "", &members)]);
    scene.spawn(1);
    let [first, last] = scene.living(1)[..] else {
        panic!("a party of two");
    };
    scene.kill(first);
    let party = scene.registry.npcs[&last].event_party.unwrap();
    // It fights again in time.
    scene.registry.revive_party(party, scene.now);
    scene.registry.npcs.get_mut(&last).unwrap().state = NpcStatus::Combat;
    scene.pass(3_100);
    assert_eq!(scene.living(1), [last]);
    scene.registry.npcs.get_mut(&last).unwrap().state = NpcStatus::Peace;
    scene.registry.revive_party(party, scene.now);
    scene.pass(3_100);
    assert_eq!(scene.living(1).len(), 2);
}

/// Two members of one party and one of another, all fighting the player.
fn three_in_combat() -> (Scene, Vec<u64>) {
    let member = |x, party| npc(6000, x, &format!(r#", "party": {party}"#));
    let members = [member(100, 1), member(200, 1), member(300, 2)];
    let mut scene = Scene::new(&[], &[territory(1, "", &members)]);
    scene.spawn(1);
    let ids = scene.living(1);
    for id in &ids {
        let visible = &mut scene.players.lock();
        let hero = visible.players.get_mut(&1).unwrap();
        hero.visible_npcs.insert(*id);
        let npc = scene.registry.npcs.get_mut(id).unwrap();
        npc.aggro_target = Some(1);
        npc.threat.insert(1, 10.0);
        npc.state = NpcStatus::Combat;
        npc.xyz[1] = 50.0;
    }
    (scene, ids)
}

/// Which of them walk home after one tick.
fn homebound(scene: &mut Scene, ids: &[u64]) -> Vec<bool> {
    let usage = crate::fallbacks::Usage::default();
    scene.registry.tick(&scene.players, &usage, None);
    let home = |id: &u64| scene.registry.npcs[id].returning;
    ids.iter().map(home).collect()
}

#[test]
fn a_party_that_dies_after_it_went_home_takes_its_whole_time() {
    let together = r#", "party": 1, "respawn": {"afterMs": 3000, "party": true}"#;
    let members = [npc(5000, 300, together), npc(6000, 400, together)];
    let mut scene = Scene::new(&[], &[territory(1, "", &members)]);
    scene.spawn(1);
    let [first, last] = scene.living(1)[..] else {
        panic!("a party of two");
    };
    scene.kill(first);
    let party = scene.registry.npcs[&last].event_party.unwrap();
    scene.registry.revive_party(party, scene.now);
    scene.pass(2_500);
    // The last one dies shortly before the first would be back in peace.
    scene.kill(last);
    scene.pass(1_000);
    assert!(scene.living(1).is_empty());
    scene.pass(2_100);
    assert_eq!(scene.living(1).len(), 2);
}

#[test]
fn a_member_past_its_leash_takes_its_party_home() {
    let (mut scene, ids) = three_in_combat();
    scene.registry.npcs.get_mut(&ids[0]).unwrap().xyz[0] = 90_000.0;
    assert_eq!(homebound(&mut scene, &ids), [true, true, false]);
}

/// A boss who finds no way three times, at its own place or away from it.
#[test]
fn a_boss_that_gives_up_for_want_of_a_way_is_reset() {
    let reset = r#"{"npcReset": {"huntingZoneId": 88, "templateId": 5000}}"#;
    let steps = format!(
        r#"{{"action": {{"despawn": 1}}}}, {{"action": {{"spawn": 1}}}}, {}"#,
        flag("reset")
    );
    for away in [0.0, 60.0] {
        let boss = npc(5000, 0, "");
        let mut scene = Scene::new(&[event(reset, &steps)], &[territory(1, "", &[boss])]);
        scene.spawn(1);
        let id = scene.living(1)[0];
        let mut players = scene.players.lock();
        let hero = players.players.get_mut(&1).unwrap();
        hero.visible_npcs.insert(id);
        (hero.x, hero.y) = (2_000.0, 0.0);
        drop(players);
        let npc = scene.registry.npcs.get_mut(&id).unwrap();
        npc.aggro_target = Some(1);
        npc.threat.insert(1, 10.0);
        npc.state = NpcStatus::Combat;
        npc.xyz[0] += away;
        npc.hp /= 2;
        npc.path_failures = 2;
        while scene.inbox.0.try_recv().is_ok() {}
        crate::game::terrain::WALLED_IN.set(true);
        let usage = crate::fallbacks::Usage::default();
        scene.registry.tick(&scene.players, &usage, None);
        crate::game::terrain::WALLED_IN.set(false);
        assert!(scene.flag("reset"), "{away} away from its place");
        let anew = scene.living(1);
        assert!(anew.len() == 1 && anew[0] != id);
        let npc = &scene.registry.npcs[&anew[0]];
        assert_eq!((npc.hp, npc.state), (npc.max_hp, NpcStatus::Peace));
        let told = std::iter::from_fn(|| scene.inbox.0.try_recv().ok())
            .filter_map(|frame| S_NPC_TARGET_USER::decode(&frame).ok())
            .any(|told| (told.Target, told.Status) == (id, 0));
        assert!(told, "the player hears that he is after it no more");
    }
}

#[test]
fn a_member_that_finds_no_way_takes_its_party_home() {
    let (mut scene, ids) = three_in_combat();
    for id in &ids {
        // Out of reach of every skill.
        scene.registry.npcs.get_mut(id).unwrap().xyz[0] += 1_000.0;
    }
    scene.registry.npcs.get_mut(&ids[0]).unwrap().path_failures = 2;
    crate::game::terrain::WALLED_IN.set(true);
    let home = homebound(&mut scene, &ids);
    crate::game::terrain::WALLED_IN.set(false);
    assert_eq!(home, [true, true, false]);
}

/// A monster 300 units from home that has lost most of its HP, and what 60% of them start,
/// which can happen again (`half`) or not (`once`).
fn wounded(key: QuestNpc) -> (Scene, u64) {
    let hp = r#"{"npcHp": {"npc": {"huntingZoneId": 88, "templateId": 5000}, "percent": 60.0}}"#;
    let once = event(hp, &flag("once")).replace(r#""repeat": true"#, r#""repeat": false"#);
    let slow = format!(r#"{{"action": "wait", "waitMs": 5000}}, {}"#, flag("late"));
    let events = [event(hp, &flag("half")), once, event(hp, &slow)];
    let mut scene = Scene::new(&events, &[territory(1, "", &[npc(5000, 0, "")])]);
    scene.spawn(1);
    let id = scene.living(1)[0];
    let see = |hero: &mut Player| hero.visible_npcs.insert(id);
    see(scene.players.lock().players.get_mut(&1).unwrap());
    let npc = scene.registry.npcs.get_mut(&id).unwrap();
    npc.template.key = key;
    // Its fight has led it there.
    npc.leave_peace();
    npc.state = NpcStatus::Combat;
    npc.xyz[0] += 300.0;
    (scene, id)
}

fn hit(scene: &mut Scene, id: u64) -> bool {
    let hit = scene.registry.apply_damage(SPACE, id, 1, 3_000).is_some();
    scene.pass(1);
    hit
}

const WOLF: QuestNpc = QuestNpc {
    hunting_zone_id: 88,
    template_id: 5000,
};

#[test]
fn a_monster_is_whole_again_and_untouchable_on_its_way_home() {
    let (mut scene, id) = wounded(WOLF);
    assert!(hit(&mut scene, id));
    assert!(scene.flag("half") && scene.flag("once"));
    scene.clear_flag("half");
    scene.clear_flag("once");
    while scene.inbox.0.try_recv().is_ok() {}
    // The last player is gone, by the monster's own hand or another.
    let players = scene.players.clone();
    players.lock().players.get_mut(&1).unwrap().hp = 0;
    scene.registry.npcs.get_mut(&id).unwrap().clear_aggro();
    scene.registry.tick(&players, &Default::default(), None);
    let npc = &scene.registry.npcs[&id];
    assert!(npc.returning && npc.hp == npc.max_hp);
    let told = std::iter::from_fn(|| scene.inbox.0.try_recv().ok());
    let change = told
        .filter_map(|frame| S_CREATURE_CHANGE_HP::decode(&frame).ok())
        .find(|it| it.Target == id);
    assert_eq!(change.map(|it| (it.CurHp, it.Diff)), Some((4_000, 3_000)));
    // Nobody can harm or stop it now.
    assert!(!hit(&mut scene, id));
    scene.registry.npcs.get_mut(&id).unwrap().add_aggro(1, 0.0);
    scene.registry.npcs.get_mut(&id).unwrap().clear_aggro();
    for _ in 0..100 {
        scene.registry.tick(&players, &Default::default(), None);
    }
    let npc = &scene.registry.npcs[&id];
    assert!(!npc.returning && npc.xyz == npc.spawn_xyz);
    // What its HP set off happens again in the next fight, if it may, and what was still going
    // on from the last one is over.
    assert!(hit(&mut scene, id));
    assert!(scene.flag("half") && !scene.flag("once") && !scene.flag("late"));
}

#[test]
fn what_its_wounds_set_off_may_end_with_the_monster() {
    let hp = r#"{"npcHp": {"npc": {"huntingZoneId": 88, "templateId": 5000}, "percent": 60.0}}"#;
    let slow = |name| {
        let wait = r#"{"action": "wait", "waitMs": 5000}"#;
        event(hp, &format!("{}, {wait}, {}", flag("begun"), flag(name)))
    };
    let with_it = slow("with it").replace(
        r#""repeat": true"#,
        r#""repeat": true, "endsOnDeath": true"#,
    );
    let events = [with_it, slow("after it")];
    let mut scene = Scene::new(&events, &[territory(1, "", &[npc(5000, 0, "")])]);
    scene.spawn(1);
    let id = scene.living(1)[0];
    assert!(hit(&mut scene, id) && scene.flag("begun"));
    hit(&mut scene, id);
    assert!(scene.living(1).is_empty());
    scene.pass(6_000);
    assert!(scene.flag("after it") && !scene.flag("with it"));
}

#[test]
fn what_a_reset_set_off_may_end_with_the_next_fight() {
    let reset = r#"{"npcReset": {"huntingZoneId": 88, "templateId": 5000}}"#;
    let slow = |name| {
        let wait = r#"{"action": "wait", "waitMs": 5000}"#;
        event(reset, &format!("{wait}, {}", flag(name)))
    };
    let peaceful = slow("peaceful").replace(
        r#""repeat": true"#,
        r#""repeat": true, "endsInCombat": true"#,
    );
    let events = [peaceful, slow("anyway")];
    let mut scene = Scene::new(&events, &[territory(1, "", &[npc(5000, 0, "")])]);
    scene.spawn(1);
    let id = scene.living(1)[0];
    scene.registry.queue_npc_reset(SPACE, WOLF);
    scene.pass(1);
    scene.pass(6_000);
    assert!(scene.flag("peaceful") && scene.flag("anyway"));
    scene.clear_flag("peaceful");
    scene.clear_flag("anyway");
    scene.registry.queue_npc_reset(SPACE, WOLF);
    scene.pass(1);
    assert!(hit(&mut scene, id));
    scene.pass(6_000);
    assert!(scene.flag("anyway") && !scene.flag("peaceful"));
}

/// Lets the wounded monster forget its enemy, who dies.
fn win(scene: &mut Scene, id: u64) {
    let players = scene.players.clone();
    players.lock().players.get_mut(&1).unwrap().hp = 0;
    scene.registry.npcs.get_mut(&id).unwrap().clear_aggro();
    scene.registry.tick(&players, &Default::default(), None);
}

/// The hero stands again beside the monster, which is back home.
fn try_again(scene: &mut Scene, id: u64) {
    let hero = |player: &mut Player| player.hp = player.max_hp;
    hero(scene.players.lock().players.get_mut(&1).unwrap());
    let npc = scene.registry.npcs.get_mut(&id).unwrap();
    npc.returning = false;
    npc.state = NpcStatus::Peace;
}

#[test]
fn a_bystander_does_not_keep_a_monster_from_going_home() {
    let (mut scene, id) = wounded(WOLF);
    // One that watches who comes near, but attacks nobody by itself.
    let npc = scene.registry.npcs.get_mut(&id).unwrap();
    npc.template.behavior.alert_radius = 500.0;
    npc.template.behavior.aggressive = false;
    npc.engage_after = None;
    let players = scene.players.clone();
    let mut bystander = {
        let (mailbox, _) = mpsc::channel(256);
        let (work, _) = mpsc::channel(256);
        player(&scene.registry, mailbox, work)
    };
    (bystander.id, bystander.x) = (2, 350.0);
    bystander.visible_npcs.insert(id);
    players.lock().players.insert(2, bystander);
    assert!(hit(&mut scene, id));
    win(&mut scene, id);
    let npc = &scene.registry.npcs[&id];
    assert_eq!((npc.state, npc.alert_target), (NpcStatus::Return, None));
    assert!(npc.hp == npc.max_hp && !npc.in_fight);
}

#[test]
fn a_throw_does_not_carry_a_monster_past_its_leash() {
    let thrown = QuestNpc {
        hunting_zone_id: 2,
        template_id: 1,
    };
    let (mut scene, id) = wounded(thrown);
    scene.registry.npcs.get_mut(&id).unwrap().xyz[0] = 950.0;
    scene
        .registry
        .npcs
        .get_mut(&id)
        .unwrap()
        .template
        .behavior
        .leash_range = 1_000.0;
    let rule = tera_assets::SkillAirReaction {
        can_start: true,
        first_duration_ms: 500,
        duration_ms: 500,
        distance: 300,
    };
    let from = [900.0, 0.0, 0.0];
    let air = scene.registry.apply_air_reaction(SPACE, id, from, rule);
    assert!(air.is_some());
    let landing = scene.registry.npcs[&id].air_reaction.unwrap().dest_xyz;
    assert!((990.0..=1_000.0).contains(&landing[0]), "{landing:?}");
}

#[test]
fn a_reset_cleans_up_after_every_try() {
    let reset = r#"{"npcReset": {"huntingZoneId": 88, "templateId": 5000}}"#;
    let once = event(reset, &flag("clean")).replace(r#""repeat": true"#, r#""repeat": false"#);
    let mut scene = Scene::new(&[once], &[territory(1, "", &[npc(5000, 0, "")])]);
    scene.spawn(1);
    let id = scene.living(1)[0];
    let see = |hero: &mut Player| hero.visible_npcs.insert(id);
    see(scene.players.lock().players.get_mut(&1).unwrap());
    for _ in 0..2 {
        assert!(hit(&mut scene, id));
        win(&mut scene, id);
        assert!(scene.flag("clean"));
        scene.clear_flag("clean");
        try_again(&mut scene, id);
    }
}

#[test]
fn a_healed_boss_begins_with_its_first_pattern_and_its_own_ai() {
    let bahaar = QuestNpc {
        hunting_zone_id: 444,
        template_id: 2000,
    };
    for (key, healed) in [(WOLF, true), (bahaar, false)] {
        let (mut scene, id) = wounded(key);
        assert!(hit(&mut scene, id));
        let npc = scene.registry.npcs.get_mut(&id).unwrap();
        npc.combat_ai.change_pattern_list(3);
        npc.decoy = Some(77);
        npc.leave_combat(&scene.players.lock());
        assert_eq!(npc.combat_ai.has_pattern_list(), !healed);
        assert!(npc.decoy.is_none());
    }
    // An event had given it another AI, one that does not fight.
    let (mut scene, id) = wounded(WOLF);
    assert!(hit(&mut scene, id));
    let npc = scene.registry.npcs.get_mut(&id).unwrap();
    let other = tera_datacenter::NpcCombatAi::default();
    npc.take_ai(Some(&Arc::new(other)));
    npc.ai_switched = true;
    npc.leave_combat(&scene.players.lock());
    assert!(npc.ai_off);
    scene.registry.queue_npc_reset(SPACE, WOLF);
    let npc = &scene.registry.npcs[&id];
    assert!(!npc.ai_off && !npc.ai_switched);
}

#[test]
fn what_the_last_blow_set_off_does_not_begin_after_a_reset() {
    let (mut scene, id) = wounded(WOLF);
    scene.registry.apply_damage(SPACE, id, 1, 3_000).unwrap();
    scene.registry.npcs.get_mut(&id).unwrap().clear_aggro();
    scene.registry.queue_npc_reset(SPACE, WOLF);
    scene.pass(1);
    assert!(!scene.flag("half") && !scene.flag("once"));
}

#[test]
fn some_bosses_keep_their_wounds() {
    let bahaar = QuestNpc {
        hunting_zone_id: 444,
        template_id: 2000,
    };
    let (mut scene, id) = wounded(bahaar);
    assert!(hit(&mut scene, id));
    let players = scene.players.clone();
    let npc = scene.registry.npcs.get_mut(&id).unwrap();
    npc.leave_combat(&players.lock());
    assert!(npc.returning && npc.hp == 1_000);
}

#[test]
fn some_monsters_recover_by_themselves() {
    // 0.15% a second.
    let karascha = QuestNpc {
        hunting_zone_id: 19,
        template_id: 7000,
    };
    let (mut scene, id) = wounded(karascha);
    let online = scene.players.clone();
    let npc = scene.registry.npcs.get_mut(&id).unwrap();
    npc.hp = 1_000;
    let now = Instant::now();
    npc.recovers_at = Some(now);
    assert!(!npc.recover(&online.lock(), now) && npc.hp == 1_006);
    assert!(!npc.recover(&online.lock(), now) && npc.hp == 1_006);
    let later = now + Duration::from_secs(1);
    assert!(!npc.recover(&online.lock(), later) && npc.hp == 1_012);
    // Until it is whole its space does not rest.
    assert!(npc.is_recovering());
    npc.hp = npc.max_hp;
    assert!(!npc.is_recovering());
    // 0.001% of its few HP are less than one: it never becomes whole, and nobody waits for it.
    npc.template.key = QuestNpc {
        hunting_zone_id: 489,
        template_id: 5002,
    };
    npc.hp = 1_000;
    assert!(!npc.is_recovering());
}

#[test]
fn a_member_without_anybody_left_to_hate_goes_home_alone() {
    let (mut scene, ids) = three_in_combat();
    // The first hates only somebody who is gone.
    let npc = scene.registry.npcs.get_mut(&ids[0]).unwrap();
    npc.aggro_target = Some(2);
    npc.threat.clear();
    npc.threat.insert(2, 10.0);
    assert_eq!(homebound(&mut scene, &ids), [true, false, false]);
    let other = &scene.registry.npcs[&ids[1]];
    assert_eq!(other.state, NpcStatus::Combat);
    assert_eq!(other.aggro_target, Some(1));
}

#[test]
fn random_places_lie_inside_the_fence_and_spots_are_taken_once() {
    let random = r#", "random": true, "count": 8"#;
    let spots = r#", "spots": [[10, 10, 5], [20, 20, 5], [30, 30, 5]]"#;
    let fenced = format!(", {FENCE}, \"spacing\": 50");
    let mut scene = Scene::new(
        &[],
        &[
            // One has a place far outside, as some without a place of their own do.
            territory(
                1,
                &fenced,
                &[
                    npc(6000, 100, random),
                    npc(5000, -9000, r#", "random": true"#),
                ],
            ),
            territory(
                2,
                spots,
                &[npc(6000, 100, r#", "random": true, "count": 3"#)],
            ),
        ],
    );
    scene.spawn(1);
    scene.spawn(2);
    assert_eq!(scene.living(1).len(), 9);
    let place = |id: &u64| scene.registry.npcs[id].spawn_xyz;
    for [x, y, z] in scene.living(1).iter().map(place) {
        assert!((0.0..=1000.0).contains(&x) && (0.0..=1000.0).contains(&y));
        assert_eq!(z, 0.0);
    }
    let mut taken: Vec<i32> = scene
        .living(2)
        .iter()
        .map(|id| place(id)[0] as i32)
        .collect();
    taken.sort_unstable();
    assert_eq!(taken, [10, 20, 30]);
}

#[test]
fn without_terrain_a_random_place_is_as_high_as_the_nearest_authored_one() {
    let at = |x: i32, z: i32| npc(6000, x, "").replace("\"z\": 0.0", &format!("\"z\": {z}.0"));
    let fenced = |from: i32| {
        format!(
            r#", "fence": [[{from}, -50], [{0}, -50], [{0}, 50], [{from}, 50]], "minZ": 0, "maxZ": 1000"#,
            from + 100
        )
    };
    let homeless = [npc(5000, -9000, r#", "random": true"#)];
    let scene = Scene::new(
        &[],
        &[
            territory(1, &fenced(0), &homeless),
            territory(2, &fenced(300), &homeless),
            // One place lies in the first fence, two beside the second, the nearer one below
            // its bounds.
            territory(3, "", &[at(90, 200), at(500, 700), at(420, -300)]),
        ],
    );
    let catalog = scene.registry.catalog.clone().unwrap();
    let start = |id| {
        let territory = catalog.combat.dungeon_events().territory(id).unwrap();
        starting_point(ZONE, &catalog, territory)
    };
    assert_eq!(start(1), [90.0, 0.0, 200.0]);
    assert_eq!(start(2), [350.0, 0.0, 700.0]);
}

#[test]
fn monsters_spread_over_a_floor_just_below_their_territory() {
    let zone = crate::game::terrain::walled_continent();
    let fenced = r#", "fence": [[-300, -300], [300, -300], [300, 300], [-300, 300]],
        "minZ": 1.5, "maxZ": 50, "spacing": 60"#;
    let group = npc(6000, -9000, r#", "random": true, "count": 6"#);
    let scene = Scene::new(&[], &[territory(1, fenced, &[group])]);
    let mut registry = scene.registry;
    let catalog = registry.catalog.clone().unwrap();
    registry.fill_territory(&catalog, WorldSpace::Shared(zone), 1);
    let places: Vec<_> = registry.npcs.values().map(|npc| npc.spawn_xyz).collect();
    assert_eq!(places.len(), 6);
    for (index, a) in places.iter().enumerate() {
        assert_eq!(a[2], 0.0, "on the floor");
        for b in &places[..index] {
            assert!(dist_sq_2d(*a, *b) >= 3_600.0, "{a:?} and {b:?}");
        }
    }
}

#[test]
fn a_formation_moves_as_a_whole() {
    let member = |x| npc(6000, x, r#", "party": 1, "formation": true"#);
    let fenced = format!(", {FENCE}");
    let mut scene = Scene::new(&[], &[territory(1, &fenced, &[member(0), member(70)])]);
    let gap = |scene: &Scene| {
        let mut at: Vec<[f32; 3]> = scene
            .living(1)
            .iter()
            .map(|id| scene.registry.npcs[id].spawn_xyz)
            .collect();
        at.sort_by(|a, b| a[0].total_cmp(&b[0]));
        [at[1][0] - at[0][0], at[1][1] - at[0][1]]
    };
    scene.spawn(1);
    let near = |[x, y]: [f32; 2]| (x - 70.0).abs() < 0.1 && y.abs() < 0.1;
    assert!(near(gap(&scene)));
    // While one lives, the other comes back to the same formation.
    let id = scene.living(1)[0];
    scene.kill(id);
    scene.spawn(1);
    assert!(near(gap(&scene)));
}

#[test]
fn the_client_map_adds_nobody_to_a_territory_that_fills_itself() {
    // The boss of the client's map stands at height 0, right below the first territory, and
    // beside the fence of the second.
    for (territory, bosses) in [
        (
            r#""fence": [[-90, -90], [90, -90], [90, 90], [-90, 90]], "minZ": 0.8127"#,
            1,
        ),
        (
            r#""fence": [[200, -90], [300, -90], [300, 90], [200, 90]], "minZ": 0.0"#,
            1,
        ),
        // The third lies too far away, so the map shows one of its own.
        (
            r#""fence": [[400, -90], [500, -90], [500, 90], [400, 90]], "minZ": 0.0"#,
            2,
        ),
    ] {
        let catalog = catalog_with(&format!(
            r#"{{"eventTerritories": [{{"id": 1, "placedIn": [{ZONE}], "maxZ": 90.0, {territory},
                "npcs": [{}]}}]}}"#,
            npc(5000, 0, r#", "random": true"#).replace(r#""x": 0.0"#, r#""x": 1000.0"#)
        ));
        let mut registry = NpcRegistry::default();
        registry.ensure_space(SPACE, &catalog);
        assert_eq!(registry.npcs.len(), bosses, "{territory}");
    }
}

#[test]
fn a_space_opens_with_its_placed_territories_and_initialize_groups() {
    let placed = format!(
        r#"{{"id": 1, "placedIn": [{ZONE}], "npcs": [{}]}}"#,
        npc(6000, 100, "")
    );
    let waits = event(
        r#"{"npcHp": {"npc": {"huntingZoneId": 88, "templateId": 6000}, "percent": 0.0}}"#,
        &flag("dead"),
    );
    let mut scene = Scene::new(&[event(r#""initialize""#, &flag("open")), waits], &[placed]);
    scene.pass(10);
    assert!(scene.flag("open"));
    let [id] = scene.living(1)[..] else {
        panic!("one device from the start");
    };
    assert!(scene.registry.npcs[&id].template.key == DEVICE);
    scene.kill(id);
    scene.pass(10);
    assert!(scene.flag("dead"));
}

/// A skill fills a territory: who comes joins the fight, takes no place in the party of the caller
/// and leaves with the end of its own fight.
#[test]
fn a_skill_brings_a_territory() {
    let mut scene = Scene::new(
        &[event(r#"{"eliminate": 2}"#, &flag("beaten"))],
        &[
            territory(1, "", &[npc(5000, 0, "")]),
            territory(2, "", &[npc(6000, 100, ""), npc(6000, 200, "")]),
        ],
    );
    scene.spawn(1);
    let boss = scene.living(1)[0];
    let fighter = scene.registry.npcs.get_mut(&boss).unwrap();
    fighter.threat.insert(1, 300.0);
    fighter.aggro_target = Some(1);
    fighter.state = NpcStatus::Combat;
    let call = tera_assets::SkillCall {
        at_ms: 0,
        members: Vec::new(),
        territories: vec![2],
    };
    let answer = |scene: &mut Scene| {
        let online = scene.players.lock();
        let now = scene.now;
        scene.registry.answer_call(&online, boss, &call, 1, now);
    };
    answer(&mut scene);
    let come = scene.living(2);
    assert_eq!(come.len(), 2);
    for id in &come {
        let npc = &scene.registry.npcs[id];
        assert!(npc.aggro_target == Some(1) && npc.state == NpcStatus::Combat);
        assert!(!npc.is_companion() && npc.threat[&1] >= 300.0);
    }
    // It is full, so nobody comes twice.
    answer(&mut scene);
    assert_eq!(scene.living(2), come);
    let end = |scene: &mut Scene| {
        let now = scene.now;
        let mut online = scene.players.lock();
        scene.registry.update_summons(&mut online, now);
    };
    end(&mut scene);
    scene.registry.npcs.get_mut(&come[0]).unwrap().state = NpcStatus::Peace;
    end(&mut scene);
    assert_eq!(scene.living(2), come[1..]);
    // The caller can bring them again, so they are not beaten; without it they are.
    for caller_falls in [false, true] {
        answer(&mut scene);
        end(&mut scene);
        if caller_falls {
            scene.kill(boss);
        }
        for id in scene.living(2) {
            scene.registry.npcs.get_mut(&id).unwrap().state = NpcStatus::Peace;
        }
        end(&mut scene);
        assert!(scene.living(2).is_empty());
        scene.pass(10);
        assert_eq!(scene.flag("beaten"), caller_falls);
    }
}

/// A door or a barrel stays where it is and strikes nobody, and its end still counts.
#[test]
fn a_thing_takes_hits_without_moving_and_its_end_counts() {
    let placed = format!(
        r#"{{"id": 1, "placedIn": [{ZONE}], "npcs": [{}]}}"#,
        npc(6000, 260, "")
    );
    let waits = event(
        r#"{"npcHp": {"npc": {"huntingZoneId": 88, "templateId": 6000}, "percent": 0.0}}"#,
        &flag("broken"),
    );
    // As a monster it comes for the player; as a thing it does not.
    for thing in [false, true] {
        let mut scene = Scene::new(std::slice::from_ref(&waits), std::slice::from_ref(&placed));
        let [id] = scene.living(1)[..] else {
            panic!("one device from the start");
        };
        scene.registry.npcs.get_mut(&id).unwrap().template.obstacle = thing;
        let start = scene.registry.npcs[&id].xyz;
        let hit = |scene: &mut Scene, damage| {
            let hit = scene.registry.apply_damage(SPACE, id, 1, damage);
            hit.expect("it can be hit").killed
        };
        assert!(!hit(&mut scene, 10));
        let usage = crate::fallbacks::Usage::default();
        for _ in 0..5 {
            scene.registry.tick(&scene.players, &usage, None);
        }
        let npc = &scene.registry.npcs[&id];
        assert_eq!(npc.xyz == start, thing);
        assert!(!thing || npc.active_attack.is_none());
        assert!(hit(&mut scene, i64::MAX));
        scene.pass(10);
        assert!(scene.flag("broken"));
    }
}

/// It notices nobody, and hitting it keeps neither the player in a fight nor a cleared dungeon open.
#[test]
fn a_thing_holds_nobody_in_a_fight() {
    for thing in [false, true] {
        let mut scene = Scene::new(&[], &[territory(1, "", &[npc(6000, 120, "")])]);
        scene.spawn(1);
        let [id] = scene.living(1)[..] else {
            panic!("one device");
        };
        let device = scene.registry.npcs.get_mut(&id).unwrap();
        device.template.obstacle = thing;
        device.template.behavior.aggressive = true;
        device.template.behavior.aggro_radius = 500.0;
        device.template.behavior.alert_radius = 500.0;
        let heading = device.heading;
        let usage = crate::fallbacks::Usage::default();
        let online = &mut scene.players;
        let player = online.lock().players.get(&1).unwrap().visible_npcs.len();
        assert_eq!(player, 0);
        online.lock().players.get_mut(&1).unwrap().visible_npcs = [id].into();
        for _ in 0..3 {
            scene.registry.tick(&scene.players, &usage, None);
        }
        let device = &scene.registry.npcs[&id];
        assert_eq!(device.heading == heading, thing);
        assert_eq!(device.state == NpcStatus::Peace, thing);
        scene.registry.apply_damage(SPACE, id, 1, 10).unwrap();
        // The fight itself goes on: events wait for it.
        assert!(scene.registry.npcs[&id].state == NpcStatus::Combat);
        assert_eq!(scene.registry.has_aggro_on(1), !thing);
        assert_eq!(scene.registry.is_embattled(SPACE), !thing);
    }
}

#[test]
fn summons_belong_to_the_territory_unless_they_leave_with_their_summoner() {
    let mut scene = Scene::new(
        &[event(r#"{"eliminate": 1}"#, &flag("cleared"))],
        &[territory(1, "", &[npc(5000, 100, r#", "party": 1"#)])],
    );
    scene.spawn(1);
    let boss = scene.living(1)[0];
    assert!(scene.registry.npcs[&boss].template.key == BOSS);
    let (stays, _leaves) = (scene.summon(boss, false), scene.summon(boss, true));
    scene.kill(boss);
    scene.pass(10);
    assert!(!scene.flag("cleared"));
    scene.kill(stays);
    scene.pass(10);
    assert!(scene.flag("cleared"));
}

fn timer_step(more: &str) -> String {
    format!(r#"{{"action": {{"timer": {{"name": "bomb", {more}}}}}}}"#)
}

/// A scene with a timer of three seconds that `go` starts, `halt` stops and `on` resumes.
fn timed_scene(more: &str) -> Scene {
    let at = |second| format!(r#"{{"timer": {{"name": "bomb", "value": {second}}}}}"#);
    let start = format!(r#""action": "start", "forward": false, "value": 3{more}"#);
    Scene::new(
        &[
            event(r#"{"flag": "go"}"#, &timer_step(&start)),
            event(r#"{"flag": "halt"}"#, &timer_step(r#""action": "stop""#)),
            event(r#"{"flag": "on"}"#, &timer_step(r#""action": "start""#)),
            event(&at(1), &flag("nearly")),
            event(&at(0), &flag("over")),
            event(r#"{"timer": {"value": 1}}"#, &flag("another timer")),
        ],
        &[],
    )
}

fn shown(scene: &mut Scene) -> Vec<(bool, i32, i32, i32)> {
    let frames = std::iter::from_fn(|| scene.inbox.0.try_recv().ok());
    frames
        .filter_map(|frame| S_CONTENTS_TIMER::decode(&frame).ok())
        .map(|timer| (timer.Shown, timer.Total, timer.Seconds, timer.Direction))
        .collect()
}

#[test]
fn a_timer_starts_its_groups_and_rests_while_it_is_stopped() {
    let mut scene = timed_scene("");
    scene.registry.set_event_flag(SPACE, "go", 1);
    scene.pass(0);
    scene.pass(1_000);
    assert!(!scene.flag("nearly"));
    scene.registry.set_event_flag(SPACE, "halt", 1);
    scene.pass(0);
    scene.pass(60_000);
    assert!(!scene.flag("nearly"));
    let step = |action, value| tera_datacenter::EventTimer {
        name: "bomb".into(),
        action,
        forward: None,
        value: Some(value),
        hidden: false,
    };
    // Two seconds are left: it is set to five, three are taken off, and below zero says nothing.
    use tera_datacenter::EventTimerAction::{Add, Change};
    for step in [step(Change, 5), step(Add, -3), step(Change, -1)] {
        let online = scene.players.lock();
        scene.registry.set_timer(&online, SPACE, &step, scene.now);
    }
    scene.registry.set_event_flag(SPACE, "on", 1);
    scene.pass(0);
    scene.pass(1_000);
    assert!(scene.flag("nearly") && !scene.flag("over"));
    scene.pass(1_000);
    assert!(scene.flag("over") && !scene.flag("another timer"));
    // Once over it stays over until it starts again.
    scene.clear_flag("over");
    scene.pass(10_000);
    assert!(!scene.flag("over"));
}

#[test]
fn players_see_the_timer_unless_it_is_hidden() {
    let mut scene = timed_scene("");
    scene.registry.set_event_flag(SPACE, "go", 1);
    scene.pass(0);
    assert_eq!(shown(&mut scene), [(true, 3, 3, 2)]);
    // Someone who comes later is told once, with the seconds that are left.
    let (mailbox, mut late) = mpsc::channel(16);
    let (work, _work) = mpsc::channel(16);
    let mut guest = player(&scene.registry, mailbox, work);
    guest.id = 2;
    scene.players.lock().players.insert(2, guest);
    scene.pass(1_000);
    scene.pass(100);
    let frame = late.try_recv().unwrap();
    let timer = S_CONTENTS_TIMER::decode(&frame).unwrap();
    assert_eq!((timer.Seconds, timer.Direction), (2, 2));
    assert!(late.try_recv().is_err());
    scene.registry.set_event_flag(SPACE, "halt", 1);
    scene.pass(0);
    assert_eq!(shown(&mut scene), [(true, 3, 2, 3)]);

    let mut scene = timed_scene(r#", "hidden": true"#);
    scene.registry.set_event_flag(SPACE, "go", 1);
    scene.pass(0);
    scene.pass(1_000);
    assert!(shown(&mut scene).is_empty());
    scene.pass(2_000);
    assert!(scene.flag("over"));
}

#[test]
fn an_event_switches_the_ai_of_a_monster_and_back() {
    let to = |ai: u32| {
        format!(
            r#"{{"action": {{"npcAi": {{"npc": {{"huntingZoneId": 88, "templateId": 5000}},
                 "ai": {ai}}}}}}}"#
        )
    };
    let ai = |number: &str, attacks: &str| {
        format!(
            r#"{{"npc": {{"huntingZoneId": 88, "templateId": 5000{number}}}, "flee": null,
                 "attacks": [{attacks}]}}"#
        )
    };
    let work = |id: u32| {
        format!(
            r#"{{"id": {id}, "action": {{"skill": 1301}}, "probability": 1.0,
                 "distanceRate": 1.0, "cooldownMs": 0, "conditions": []}}"#
        )
    };
    let ais = [
        ai("", &work(1)),
        ai(r#", "ai": 9"#, &work(300)),
        ai(r#", "ai": 107"#, ""),
    ];
    let mut scene = Scene::with(
        &[
            event(r#"{"flag": "angry"}"#, &to(9)),
            event(r#"{"flag": "calm"}"#, &to(107)),
            event(r#"{"flag": "own"}"#, &to(0)),
            event(r#"{"flag": "unknown"}"#, &to(5)),
        ],
        &[territory(1, "", &[npc(5000, 100, "")])],
        &format!(r#", "npcCombatAi": [{}]"#, ais.join(",")),
    );
    scene.spawn(1);
    let id = scene.living(1)[0];
    for (flag, works, off) in [
        ("angry", vec![300], false),
        ("calm", vec![], true),
        ("unknown", vec![], true),
        ("own", vec![1], false),
    ] {
        scene.registry.set_event_flag(SPACE, flag, 1);
        scene.pass(10);
        let boss = &scene.registry.npcs[&id];
        let ai = boss.template.behavior.combat_ai.as_ref().unwrap();
        let ids: Vec<u32> = ai.attacks.iter().map(|attack| attack.id).collect();
        assert_eq!((ids, boss.ai_off), (works, off), "{flag}");
    }
}

/// A device repeats its skill and fights nobody, so nothing else would end its fight.
#[test]
fn a_called_device_leaves_once_nobody_is_near() {
    let mut scene = Scene::new(&[], &[territory(1, "", &[npc(5000, 0, "")])]);
    scene.spawn(1);
    let boss = scene.living(1)[0];
    let device = companion(&mut scene, boss, false);
    let npc = scene.registry.npcs.get_mut(&device).unwrap();
    npc.repeated_skill = Some((1101, std::time::Duration::from_millis(500)));
    let usage = crate::fallbacks::Usage::default();
    for (alive, stays) in [(true, true), (false, false)] {
        let hero = |online: &mut crate::online::Online| {
            let hero = online.players.get_mut(&1).unwrap();
            hero.hp = i32::from(alive).into();
        };
        hero(&mut scene.players.lock());
        scene.registry.tick(&scene.players, &usage, None);
        assert_eq!(scene.registry.npcs.contains_key(&device), stays);
    }
}

/// `boss` has called somebody who fights beside it, in its party.
fn companion(scene: &mut Scene, boss: u64, leaves_with_owner: bool) -> u64 {
    let id = scene.summon(boss, leaves_with_owner);
    let party = scene.registry.npcs[&boss].event_party;
    let npc = scene.registry.npcs.get_mut(&id).unwrap();
    npc.event_party = party;
    npc.state = NpcStatus::Combat;
    let by = npc.summoner.as_mut().unwrap();
    (by.first, by.leaves_on_reset, by.fought) = (boss, true, true);
    id
}

#[test]
fn a_companion_that_leaves_after_its_boss_died_clears_the_territory() {
    let mut scene = Scene::new(
        &[event(r#"{"eliminate": 1}"#, &flag("cleared"))],
        &[territory(1, "", &[npc(5000, 100, r#", "party": 1"#)])],
    );
    scene.spawn(1);
    let boss = scene.living(1)[0];
    let cub = companion(&mut scene, boss, false);
    scene.kill(boss);
    scene.pass(10);
    assert!(!scene.flag("cleared"), "the companion holds it");
    scene.registry.npcs.get_mut(&cub).unwrap().state = NpcStatus::Peace;
    let now = scene.now;
    scene
        .registry
        .update_summons(&mut scene.players.lock(), now);
    assert!(scene.living(1).is_empty(), "it left");
    scene.pass(10);
    assert!(scene.flag("cleared"));
}

#[test]
fn a_companion_that_leaves_with_its_boss_clears_nothing_again() {
    let mut scene = Scene::new(
        &[event(
            r#"{"eliminateRepeatedly": 1}"#,
            r#"{"action": {"spawn": 2}}"#,
        )],
        &[
            territory(1, "", &[npc(5000, 100, "")]),
            territory(2, "", &[npc(6000, 200, "")]),
        ],
    );
    scene.spawn(1);
    let boss = scene.living(1)[0];
    companion(&mut scene, boss, true);
    scene.kill(boss);
    scene.pass(10);
    let wave = scene.living(2);
    assert_eq!(wave.len(), 1, "it does not hold the territory");
    scene.kill(wave[0]);
    let now = scene.now;
    scene
        .registry
        .update_summons(&mut scene.players.lock(), now);
    scene.pass(10);
    assert!(scene.living(1).is_empty() && scene.living(2).is_empty());
}

#[test]
fn a_party_comes_back_although_a_companion_outlived_it() {
    let together = r#", "party": 1, "respawn": {"afterMs": 3000, "party": true}"#;
    for with_owner in [true, false] {
        let mut scene = Scene::new(&[], &[territory(1, "", &[npc(5000, 300, together)])]);
        scene.spawn(1);
        let boss = scene.living(1)[0];
        let cub = companion(&mut scene, boss, with_owner);
        scene.kill(boss);
        let now = scene.now;
        if with_owner {
            scene
                .registry
                .update_summons(&mut scene.players.lock(), now);
        } else {
            scene.kill(cub);
        }
        assert!(scene.living(1).is_empty());
        scene.pass(3_100);
        assert_eq!(scene.living(1).len(), 1, "{with_owner}");
    }
}

#[test]
fn a_companion_past_its_leash_goes_alone() {
    let (mut scene, ids) = three_in_combat();
    let cub = companion(&mut scene, ids[0], false);
    let hero = |online: &mut crate::online::Online| {
        let hero = online.players.get_mut(&1).unwrap();
        hero.visible_npcs.insert(cub);
    };
    hero(&mut scene.players.lock());
    let npc = scene.registry.npcs.get_mut(&cub).unwrap();
    npc.aggro_target = Some(1);
    npc.threat.insert(1, 10.0);
    npc.xyz[0] = 90_000.0;
    assert_eq!(homebound(&mut scene, &ids), [false; 3]);
    assert!(!scene.registry.npcs.contains_key(&cub), "its fight is over");
}

/// An object that breaks still casts its last skill. Its wave is beaten at once, and it comes back
/// after its time like any other.
#[test]
fn a_dead_object_casts_its_last_skill() {
    let back = r#", "respawn": {"afterMs": 3000}"#;
    let mut scene = Scene::new(
        &[event(r#"{"eliminate": 1}"#, &flag("beaten"))],
        &[territory(1, "", &[npc(5000, 100, back)])],
    );
    scene.spawn(1);
    let barrel = scene.living(1)[0];
    let object = scene.registry.npcs.get_mut(&barrel).unwrap();
    let skill = object
        .attack_skills
        .first()
        .expect("it has a skill")
        .skill_id;
    object.death_skill = Some(skill);
    scene.kill(barrel);
    scene.pass(10);
    assert!(scene.flag("beaten") && scene.living(1).is_empty());
    let usage = crate::fallbacks::Usage::default();
    scene.registry.tick(&scene.players, &usage, None);
    let attack = scene.registry.npcs[&barrel].active_attack.as_ref();
    let raw = attack.expect("it casts").skill_id & 0xFFFF;
    assert_eq!(raw, u64::from(skill));
    let object = scene.registry.npcs.get_mut(&barrel).unwrap();
    let attack = object.active_attack.as_mut().unwrap();
    attack.impacts.clear();
    attack.ends_at = tokio::time::Instant::now();
    scene.registry.tick(&scene.players, &usage, None);
    assert!(!scene.registry.npcs.contains_key(&barrel), "it is gone");
    scene.pass(60_000);
    assert_eq!(scene.living(1).len(), 1);
}

/// A territory that is filled again leaves an object its last skill, and the new one stands there
/// beside it.
#[test]
fn a_dying_object_keeps_its_last_skill_when_its_territory_is_filled_again() {
    let mut scene = Scene::new(&[], &[territory(1, "", &[npc(5000, 100, "")])]);
    scene.spawn(1);
    let barrel = scene.living(1)[0];
    let object = scene.registry.npcs.get_mut(&barrel).unwrap();
    object.death_skill = Some(object.attack_skills[0].skill_id);
    scene.kill(barrel);
    scene.spawn(1);
    let there = scene.living(1);
    assert!(there.len() == 1 && there[0] != barrel);
    let usage = crate::fallbacks::Usage::default();
    scene.registry.tick(&scene.players, &usage, None);
    let object = scene.registry.npcs.get_mut(&barrel).unwrap();
    let attack = object.active_attack.as_mut().expect("it casts");
    attack.impacts.clear();
    attack.ends_at = tokio::time::Instant::now();
    scene.registry.tick(&scene.players, &usage, None);
    assert!(!scene.registry.npcs.contains_key(&barrel));
    assert_eq!(scene.living(1), there);
}

/// A work of the AI fills territories too, and its data may say that who comes outlasts its own
/// fight but not that of the caller.
#[test]
fn a_work_brings_territories_that_leave_as_their_data_says() {
    let ai = r#", "npcCombatAi": [{"npc": {"huntingZoneId": 88, "templateId": 5000}, "flee": null,
        "attacks": [{"id": 1, "action": {"spawn": 4}, "probability": 1.0, "distanceRate": 1.0,
            "cooldownMs": 60000, "conditions": []}],
        "spawns": [{"id": 4, "territories": [{"id": 2}, {"id": 3, "despawnWithOwner": true,
            "staysOnReset": true, "despawnOnOwnerReset": true}]}]}]"#;
    for (ends, left) in [
        ("own", [0, 1]),
        ("caller's", [1, 0]),
        ("caller dies", [1, 0]),
    ] {
        let mut scene = Scene::with(
            &[],
            &[
                territory(1, "", &[npc(5000, 0, "")]),
                territory(2, "", &[npc(6000, 100, "")]),
                territory(3, "", &[npc(6000, 200, "")]),
            ],
            ai,
        );
        scene.spawn(1);
        let boss = scene.living(1)[0];
        let fighter = scene.registry.npcs.get_mut(&boss).unwrap();
        fighter.threat.insert(1, 300.0);
        fighter.aggro_target = Some(1);
        fighter.state = NpcStatus::Combat;
        let update = |scene: &mut Scene, called: bool| {
            let now = scene.now;
            let mut online = scene.players.lock();
            if called {
                scene.registry.queue_summons(&online, boss, 4, now);
            }
            scene.registry.update_summons(&mut online, now);
        };
        update(&mut scene, true);
        assert_eq!([2, 3].map(|id| scene.living(id).len()), [1, 1]);
        match ends {
            "own" => {
                for id in [scene.living(2)[0], scene.living(3)[0]] {
                    scene.registry.npcs.get_mut(&id).unwrap().state = NpcStatus::Peace;
                }
            }
            "caller's" => {
                scene.registry.npcs.get_mut(&boss).unwrap().state = NpcStatus::Peace;
            }
            _ => scene.kill(boss),
        }
        update(&mut scene, false);
        assert_eq!([2, 3].map(|id| scene.living(id).len()), left, "{ends}");
    }
}
