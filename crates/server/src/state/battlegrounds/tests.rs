// SPDX-License-Identifier: AGPL-3.0-only
use tera_datacenter::{MatchRole, QuestNpc};
use tokio::sync::mpsc;

use super::*;
use crate::party::testing::player;

const ALONE: i32 = 38;
const SITES: i32 = 30;
const SOON: Patience = Some(Duration::ZERO);

struct Scene {
    online: Online,
    parties: Directory,
    now: Instant,
    mail: Vec<(mpsc::Receiver<Vec<u8>>, mpsc::Receiver<WorkEvent>)>,
}

impl Scene {
    /// So many players of level 70 in the world, from number 1 on.
    fn new(players: i32) -> Self {
        let mut scene = Self {
            online: Online::default(),
            parties: Directory::default(),
            now: Instant::now(),
            mail: Vec::new(),
        };
        for id in 1..=players {
            let (player, inbox, work) = player(id);
            scene.online.players.insert(id, player);
            scene.mail.push((inbox, work));
        }
        scene
    }

    fn wait(&mut self, players: impl IntoIterator<Item = i32>) {
        for id in players {
            let unit = Unit {
                members: vec![(id, MatchRole::Damage)],
                battleground: ALONE,
                since: self.now,
            };
            self.online.wait_for_battleground(unit).unwrap();
        }
    }

    /// Lets the party of the first one wait for the battleground of sites, or a lone player.
    fn wait_for_sites(&mut self, members: &[i32]) {
        if members.len() > 1 {
            let players = members.iter().map(|id| self.online.players[id].clone());
            self.parties.team_up(players.collect()).unwrap();
        }
        let unit = Unit {
            members: members.iter().map(|&id| (id, MatchRole::Damage)).collect(),
            battleground: SITES,
            since: self.now,
        };
        self.online.wait_for_battleground(unit).unwrap();
    }

    fn place(&mut self, id: i32, [x, y, z]: [f32; 3]) {
        let player = self.online.players.get_mut(&id).unwrap();
        (player.x, player.y, player.z) = (x, y, z);
    }

    fn party(&self, id: i32) -> Vec<i32> {
        let members = self.parties.members(id).iter();
        let mut members: Vec<i32> = members.map(|member| member.id).collect();
        members.sort_unstable();
        members
    }

    fn the_match(&self) -> &Match {
        self.online.battlegrounds.matches.values().next().unwrap()
    }

    /// Lets so many seconds go by, and everybody read its mail.
    fn pass(&mut self, seconds: u64) {
        for _ in 0..seconds {
            self.now += Duration::from_secs(1);
            let parties = &mut self.parties;
            self.online
                .tick_battlegrounds(parties, SOON, self.now)
                .unwrap();
            for (inbox, work) in &mut self.mail {
                while inbox.try_recv().is_ok() {}
                while work.try_recv().is_ok() {}
            }
        }
    }

    /// Brings a player into its match, as its session does.
    fn enter(&mut self, id: i32) {
        let (field, _) = self.online.battlegrounds.invited(id).unwrap();
        let copy = self.online.battlegrounds.copy_for(id, field.continent);
        let mut player = self.online.players.remove(&id).unwrap();
        player.zone = field.continent;
        player.instance = copy;
        player.side = self.online.battlegrounds.side(id, field.continent);
        self.online.players.insert(id, player);
        let entered = self.online.enter_battleground(id, self.now).unwrap();
        assert!(entered.is_some());
    }

    fn rivals(&self, id: i32) -> Vec<i32> {
        let rivals = self.online.rivals(id);
        rivals.iter().map(|rival| rival.id).collect()
    }

    fn kill(&mut self, id: i32, by: i32) {
        let player = self.online.players.get_mut(&id).unwrap();
        player.hp = 0;
        // At the time of the scene, which runs ahead of the clock.
        player.side.as_mut().unwrap().hurt_by.push((by, self.now));
    }
}

#[test]
fn two_matches_at_once_do_not_touch_each_other() {
    let mut scene = Scene::new(4);
    scene.wait([1, 2]);
    scene.pass(1);
    scene.wait([3, 4]);
    scene.pass(1);
    (1..=4).for_each(|id| scene.enter(id));
    scene.pass(1);
    assert!(scene.rivals(1).is_empty(), "the doors are closed");
    assert!(scene.online.are_rivals(1, 2), "but nobody helps a rival");
    scene.pass(40);
    assert_eq!((scene.rivals(1), scene.rivals(4)), (vec![2], vec![3]));
    assert!(!scene.online.are_rivals(1, 3));

    scene.kill(2, 1);
    scene.pass(1);
    assert!(scene.rivals(1).is_empty(), "this round is over");
    assert_eq!(scene.rivals(3), [4], "the other match goes on");
}

#[test]
fn a_match_under_way_leaves_nothing_behind() {
    let mut scene = Scene::new(2);
    scene.wait([1, 2]);
    scene.pass(1);
    let now = scene.now;
    scene.enter(1);
    scene.enter(2);
    scene.pass(1);
    let copy = scene.online.players[&1].instance.unwrap();
    for id in [1, 2] {
        scene.online.leave_battleground(id, now).unwrap();
        assert!(scene.online.battlegrounds.take_deserter(id).is_some());
        assert!(!scene.online.battlegrounds.plays(id));
    }
    scene.pass(2);
    let battlegrounds = &mut scene.online.battlegrounds;
    let ended = battlegrounds.take_ended(|_| true);
    assert!(ended.is_empty(), "somebody is inside");
    assert_eq!(battlegrounds.take_ended(|_| false), [copy]);
    battlegrounds.take_doors();
    assert!(battlegrounds.is_idle());
}

#[test]
fn a_deserter_loses_as_much_as_a_loser() {
    let mut scene = Scene::new(4);
    scene.wait(1..=4);
    scene.pass(1);
    (1..=4).for_each(|id| scene.enter(id));
    let battlegrounds = &mut scene.online.battlegrounds;
    let teams = battlegrounds.matches.values().next().unwrap();
    let mates: Vec<i32> = teams.team(1).map(|member| member.id).collect();
    let rivals: Vec<i32> = teams.team(2).map(|member| member.id).collect();
    // The rating of one rival is not known.
    battlegrounds.rate(mates[0], 1_000);
    battlegrounds.rate(mates[1], 20);
    battlegrounds.rate(rivals[0], 1_400);
    scene.pass(42);
    let now = scene.now;
    let mut leaves = |id: i32| {
        scene.online.leave_battleground(id, now).unwrap();
        let left = scene.online.battlegrounds.take_deserter(id).unwrap();
        assert_eq!(left.battleground, ALONE);
        assert_eq!(scene.online.battlegrounds.take_deserter(id), None);
        left.rating_change
    };
    assert_eq!(leaves(mates[0]), -6, "a stronger team was to win");
    assert_eq!(leaves(mates[1]), 0);
    assert_eq!(leaves(rivals[0]), -48, "a weaker one was not");
    assert_eq!(leaves(rivals[1]), 0, "nobody knows what it had");
}

#[test]
fn parties_become_part_of_a_team_and_are_parties_again() {
    let mut scene = Scene::new(14);
    scene.wait_for_sites(&[1, 2, 3]);
    scene.wait_for_sites(&[4, 5]);
    (6..=14).for_each(|id| scene.wait_for_sites(&[id]));
    scene.pass(1);
    let team = scene.party(1);
    assert_eq!(team.len(), 7);
    assert_eq!((scene.party(2), scene.party(3)), (team.clone(), team));
    assert_eq!(
        scene.parties.raid_size(1),
        Some(7),
        "more than a party holds"
    );
    assert_eq!(scene.party(4), scene.party(5));
    (1..=14).for_each(|id| scene.enter(id));
    scene.pass(91);
    assert_eq!(scene.rivals(1).len(), 7);

    // Two of three leave together, the third one has had enough before.
    let now = scene.now;
    scene.online.leave_battleground(3, now).unwrap();
    scene.pass(1);
    assert_eq!(scene.parties.raid_size(1), Some(6));
    assert!(scene.party(3).is_empty());
    let hold = scene.online.battlegrounds.matches.values_mut();
    hold.for_each(|it| it.hold.as_mut().unwrap().points[0] = 5_000);
    scene.pass(1);
    assert!(matches!(
        scene.the_match().phase,
        Phase::Over { winner: 1, .. }
    ));
    (1..=14).for_each(|id| scene.online.leave_battleground(id, now).unwrap());
    // One of them loads the map a little longer.
    let late = scene.online.players.remove(&2).unwrap();
    scene.pass(5);
    assert!(scene.party(1).is_empty());
    scene.online.players.insert(2, late);
    scene.pass(1);
    assert_eq!((scene.party(1), scene.party(4)), (vec![1, 2], vec![4, 5]));
    assert!(scene.party(3).is_empty() && scene.party(6).is_empty());
    scene.online.battlegrounds.take_ended(|_| false);
    scene.online.battlegrounds.take_arrivals();
    scene.online.battlegrounds.take_doors();
    assert!(scene.online.battlegrounds.is_idle());
}

#[test]
fn a_kill_at_a_site_counts_for_the_team_and_the_dead_come_back() {
    let mut scene = Scene::new(2);
    scene.wait_for_sites(&[1]);
    scene.wait_for_sites(&[2]);
    scene.pass(1);
    scene.enter(1);
    scene.enter(2);
    scene.pass(91);
    let site = tera_assets::battleground(SITES)
        .unwrap()
        .sites
        .as_ref()
        .unwrap()
        .sites[1]
        .xyz;
    scene.place(1, site);
    scene.pass(12);
    let hold = |scene: &Scene| {
        let hold = scene.the_match().hold.as_ref().unwrap();
        (hold.sites[1].owner, hold.points)
    };
    assert_eq!(hold(&scene), (0, [0, 0]));
    scene.pass(1);
    assert_eq!(hold(&scene), (1, [6, 0]));

    // Two who stand there keep it as it is; the dead count no more.
    scene.place(2, site);
    scene.pass(3);
    assert_eq!(hold(&scene), (1, [24, 0]));
    scene.kill(1, 2);
    scene.pass(1);
    assert_eq!(hold(&scene), (1, [30, 10]));
    let member = |scene: &Scene| {
        let it = &scene.the_match().members[0];
        (it.dead, it.deaths, it.captures, it.gets_up_at.is_some())
    };
    assert_eq!(member(&scene), (true, 1, 1, true));
    scene.pass(3);
    assert_eq!(
        member(&scene),
        (true, 1, 1, false),
        "its session gets it up"
    );
    let player = scene.online.players.get_mut(&1).unwrap();
    (player.hp, player.x) = (100, 0.0);
    scene.pass(1);
    assert_eq!(member(&scene), (false, 1, 1, false));
    // Meanwhile the other one takes the site: 25 seconds from one end to the other.
    scene.pass(22);
    assert_eq!(hold(&scene).0, 2);
}

#[test]
fn a_monster_brings_its_killers_team_points_and_an_effect() {
    let mut scene = Scene::new(4);
    let turtle = QuestNpc {
        hunting_zone_id: 1_200,
        template_id: 6_001,
    };
    let seer = QuestNpc {
        template_id: 6_011,
        ..turtle
    };
    for id in 1..=4 {
        scene.wait_for_sites(&[id]);
    }
    scene.pass(1);
    let came = |scene: &mut Scene| -> Vec<u32> {
        let arrivals = scene.online.battlegrounds.take_arrivals();
        arrivals.iter().map(|it| it.monster.template_id).collect()
    };
    assert_eq!(came(&mut scene), [6_011]);
    (1..=4).for_each(|id| scene.enter(id));
    let site = tera_assets::battleground(SITES)
        .unwrap()
        .sites
        .as_ref()
        .unwrap()
        .sites[0]
        .xyz;
    (1..=4).for_each(|id| scene.place(id, site));
    scene.pass(269);
    assert!(came(&mut scene).is_empty());
    scene.pass(1);
    assert_eq!(came(&mut scene), [6_021]);
    scene.pass(180);
    assert_eq!(came(&mut scene), [6_001]);

    let team = |scene: &Scene, id: i32| {
        let members = scene.the_match().members.iter();
        members
            .filter(|it| it.team == id)
            .map(|it| it.id)
            .collect::<Vec<_>>()
    };
    let (own, other) = (team(&scene, 2), team(&scene, 1));
    let blessed = |scene: &Scene, id: i32| {
        let mut members = scene.the_match().members.iter();
        members.find(|it| it.id == id).unwrap().calls.clone()
    };
    let now = scene.now;
    let fell = |scene: &mut Scene, by: i32, npc| {
        scene
            .online
            .battleground_monster_fell(by, (npc, "It"), now)
            .unwrap();
    };
    // The turtle's effect is for the team, the seer's for the killer alone.
    fell(&mut scene, own[0], turtle);
    assert!(
        own.iter()
            .all(|&id| blessed(&scene, id) == [Call::Bless(2_114)])
    );
    assert!(other.iter().all(|&id| blessed(&scene, id).is_empty()));
    assert_eq!(scene.the_match().hold.as_ref().unwrap().points, [0, 800]);
    fell(&mut scene, other[0], seer);
    assert_eq!(blessed(&scene, other[0]), [Call::Bless(2_110)]);
    assert!(blessed(&scene, other[1]).is_empty());
    // One death counts once, and only the turtle comes back.
    fell(&mut scene, own[0], turtle);
    assert_eq!(scene.the_match().hold.as_ref().unwrap().points, [0, 800]);
    scene.pass(359);
    assert!(came(&mut scene).is_empty());
    scene.pass(1);
    assert_eq!(came(&mut scene), [6_001]);
}

#[test]
fn whoever_holds_a_site_is_not_idle() {
    let mut scene = Scene::new(2);
    scene.wait_for_sites(&[1]);
    scene.wait_for_sites(&[2]);
    scene.pass(1);
    scene.enter(1);
    scene.enter(2);
    let site = tera_assets::battleground(SITES)
        .unwrap()
        .sites
        .as_ref()
        .unwrap()
        .sites[0]
        .xyz;
    scene.place(1, site);
    scene.pass(90 + 130);
    let warned: Vec<bool> = scene
        .the_match()
        .members
        .iter()
        .map(|it| it.warned)
        .collect();
    assert_eq!(warned, [false, true]);
}

#[test]
fn a_hundred_full_matches_are_looked_after_quickly() {
    let mut scene = Scene::new(600);
    scene.wait(1..=600);
    scene.pass(1);
    (1..=600).for_each(|id| scene.enter(id));
    scene.pass(42);
    assert_eq!(scene.online.battlegrounds.matches.len(), 100);
    assert_eq!(scene.rivals(1).len(), 3);
    let start = Instant::now();
    // With the scoreboards, which go out every fifth second.
    scene.pass(5);
    let each = start.elapsed() / 5;
    println!("one second of 100 matches takes {each:?}");
    assert!(each < Duration::from_millis(100), "{each:?}");
}
