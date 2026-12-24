// SPDX-License-Identifier: AGPL-3.0-only

use tokio::sync::mpsc::{Receiver, channel};

use super::*;
use crate::handlers::peers::tests::player;

const BOSS: u64 = 77;

/// Players 1 to 3, who see each other; the first two are a party.
fn three() -> (Players, Parties, Vec<Receiver<Vec<u8>>>) {
    let players = Players::default();
    let parties = Parties::default();
    let mut inboxes = Vec::new();
    for id in 1..=3 {
        let (mailbox, inbox) = channel(64);
        let mut one = player(id, mailbox);
        one.displayed = (1..=3).filter(|&other| other != id).collect();
        players.lock().players.insert(id, one);
        inboxes.push(inbox);
    }
    join(&players, &parties, 2, 1);
    (players, parties, inboxes)
}

/// The first player invites `id`; it is invitation `number`.
fn join(players: &Players, parties: &Parties, id: i32, number: u32) {
    let one = |id| players.lock().players.get(&id).unwrap().clone();
    let mut parties = parties.lock();
    parties.invite(one(1), one(id)).unwrap();
    parties.respond(id, number, true, true).unwrap();
}

/// The changes of rings each player has heard of: whose, which and what.
fn heard(inboxes: &mut [Receiver<Vec<u8>>]) -> Vec<Vec<(u64, i32, i32)>> {
    let one = |inbox: &mut Receiver<Vec<u8>>| {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .filter_map(|frame| S_USER_EFFECT::decode(&frame).ok())
            .map(|ring| (ring.Player, ring.Kind, ring.Change))
            .collect()
    };
    inboxes.iter_mut().map(one).collect()
}

fn after(player: i32, kind: RingKind, npc: u64) -> Pursuit {
    Pursuit { player, kind, npc }
}

#[test]
fn the_party_sees_a_ring_from_the_first_monster_to_the_last() {
    let (players, parties, mut inboxes) = three();
    let mut rings = Rings::default();
    let mine = game_id(1);
    let hated = after(1, RingKind::Hated, BOSS);
    rings.update(&[hated], &parties, &players);
    let shown = vec![(mine, 2, SHOW)];
    assert_eq!(heard(&mut inboxes), [shown.clone(), shown, vec![]]);

    // Nothing is repeated, and a second monster changes nothing.
    let second = after(1, RingKind::Hated, BOSS + 1);
    rings.update(&[hated, second], &parties, &players);
    rings.update(&[second], &parties, &players);
    assert!(heard(&mut inboxes).iter().all(Vec::is_empty));

    // The other ring is one of its own.
    let picked = after(2, RingKind::Picked, BOSS);
    rings.update(&[second, picked], &parties, &players);
    let other = vec![(game_id(2), 3, SHOW)];
    assert_eq!(heard(&mut inboxes), [other.clone(), other, vec![]]);

    rings.update(&[picked], &parties, &players);
    let gone = vec![(mine, 2, HIDE)];
    assert_eq!(heard(&mut inboxes), [gone.clone(), gone, vec![]]);
    rings.update(&[], &parties, &players);
    assert!(rings.0.is_empty());
}

#[test]
fn who_joins_comes_near_or_leaves_sees_the_present_state() {
    let (players, parties, mut inboxes) = three();
    let mut rings = Rings::default();
    let mine = game_id(1);
    let hated = [after(1, RingKind::Hated, BOSS)];
    let look = |id: i32, sees: bool| {
        let mut online = players.lock();
        let displayed = &mut online.players.get_mut(&id).unwrap().displayed;
        if sees {
            displayed.insert(1);
        } else {
            displayed.remove(&1);
        }
    };
    look(2, false);
    rings.update(&hated, &parties, &players);
    assert_eq!(heard(&mut inboxes), [vec![(mine, 2, SHOW)], vec![], vec![]]);

    look(2, true);
    join(&players, &parties, 3, 2);
    rings.update(&hated, &parties, &players);
    let shown = vec![(mine, 2, SHOW)];
    assert_eq!(heard(&mut inboxes), [vec![], shown.clone(), shown.clone()]);

    // Somebody out of sight has lost the avatar with its ring, and gets both again.
    look(2, false);
    rings.update(&hated, &parties, &players);
    assert!(heard(&mut inboxes).iter().all(Vec::is_empty));
    look(2, true);
    parties.lock().gm_leave(3).unwrap();
    rings.update(&hated, &parties, &players);
    assert_eq!(heard(&mut inboxes), [vec![], shown, vec![(mine, 2, HIDE)]]);
}

#[test]
fn a_full_mailbox_hears_of_a_ring_later() {
    let (players, parties, _inboxes) = three();
    let (mailbox, inbox) = channel(1);
    mailbox.try_send(Vec::new()).unwrap();
    players.lock().players.get_mut(&2).unwrap().mailbox = mailbox;
    let mut inboxes = vec![inbox];
    let mut rings = Rings::default();
    let hated = [after(1, RingKind::Hated, BOSS)];
    rings.update(&hated, &parties, &players);
    assert_eq!(heard(&mut inboxes), [vec![]]);
    rings.update(&hated, &parties, &players);
    assert_eq!(heard(&mut inboxes), [vec![(game_id(1), 2, SHOW)]]);
}
