// SPDX-License-Identifier: AGPL-3.0-only
use tera_datacenter::MatchRole;
use tokio::sync::mpsc;

use super::*;
use crate::party::testing::player;

const ALONE: i32 = 38;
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
        self.online.note_rival_hit(id, by);
        self.online.players.get_mut(&id).unwrap().hp = 0;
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
