// SPDX-License-Identifier: AGPL-3.0-only
use std::collections::BTreeMap;

use tera_protocol::{packets::*, wire::Packet};

use tokio::sync::mpsc;

use super::super::testing::player;
use super::*;

/// A dungeon for parties that is kept for half an hour.
const PARTY: i32 = 9_087;
/// Two made for one player: kept for half an hour, and not at all.
const PRIVATE: i32 = 3_001;
const STORY: i32 = 2_100;
const FIELD: i32 = 7_001;
const HALF_AN_HOUR: Duration = Duration::from_secs(1_800);

/// The packets of one kind that wait in `inbox`; the others are gone.
fn frames<P: Packet>(inbox: &mut mpsc::Receiver<Vec<u8>>) -> Vec<P> {
    std::iter::from_fn(|| inbox.try_recv().ok())
        .filter(|frame| tera_protocol::field_u16(frame, 2).unwrap() == P::OPCODE)
        .map(|frame| P::decode(&frame).unwrap())
        .collect()
}

fn go(all: &mut Directory, player: i32, zone: i32) -> Option<CopyId> {
    all.moved(player, zone).unwrap()
}

/// Everything that has ended by `now`.
fn ended(all: &mut Directory, now: Instant) -> Vec<CopyId> {
    all.end_runs(now).unwrap();
    all.take_ended_copies(|_| false)
}

#[test]
fn everybody_without_a_party_has_a_copy_of_its_own() {
    let mut all = Directory::default();
    assert_eq!(go(&mut all, 1, FIELD), None);
    assert_eq!(go(&mut all, 1, 3031), None, "everybody meets there");
    let first = go(&mut all, 1, PARTY).unwrap();
    let second = go(&mut all, 2, PARTY).unwrap();
    assert_ne!(first, second);
    assert_eq!(first.kind, CopyKind::Party);
    // A move within the dungeon stays in the copy, and so does a way out and in again.
    assert_eq!(go(&mut all, 1, PARTY), Some(first));
    assert_eq!(all.copy_of(1, PARTY), Some((first, false)));
    all.note_entry(1, PARTY);
    go(&mut all, 1, FIELD);
    assert_eq!(all.copy_of(1, PARTY), Some((first, true)));
    assert_eq!(all.run_key(1, PARTY), first.number);
    go(&mut all, 1, PARTY);
    all.leave_world(1, Departure::Meant);
    assert_eq!(
        all.returns(1, PARTY),
        Some(first),
        "a login finds it as well"
    );
    let alone = go(&mut all, 1, PRIVATE).unwrap();
    assert_eq!(alone.kind, CopyKind::Private);
    assert_eq!(all.run_key(1, PRIVATE), alone.number);
    // Nothing is made by asking.
    assert_eq!(all.copy_of(3, PARTY), None);
    assert_eq!(all.returns(3, PARTY), None);
    assert_eq!((all.run_key(3, PARTY), all.run_key(3, FIELD)), (0, 0));
}

#[test]
fn a_copy_ends_after_the_time_of_its_dungeon() {
    let mut all = Directory::default();
    let dungeon = go(&mut all, 1, PARTY).unwrap();
    let much_later = Instant::now() + 9 * HALF_AN_HOUR;
    assert!(ended(&mut all, much_later).is_empty(), "somebody is inside");
    // A story dungeon ends with the last step out of it, not a moment later.
    let story = go(&mut all, 1, STORY).unwrap();
    let left = Instant::now();
    go(&mut all, 1, FIELD);
    assert_eq!(all.take_ended_copies(|copy| copy == story), []);
    assert_eq!(all.take_ended_copies(|_| false), [story]);
    assert_ne!(go(&mut all, 1, STORY), Some(story));
    assert!(ended(&mut all, left + HALF_AN_HOUR - Duration::from_secs(5)).is_empty());
    assert_eq!(ended(&mut all, Instant::now() + HALF_AN_HOUR), [dungeon]);
    // A lost connection counts like a step outside.
    let again = go(&mut all, 1, PARTY).unwrap();
    assert_ne!(again, dungeon);
    all.take_ended_copies(|_| false);
    all.disconnect(1);
    assert_eq!(ended(&mut all, Instant::now() + HALF_AN_HOUR), [again]);
}

#[test]
fn a_lost_connection_leaves_a_moment_to_come_back() {
    let mut all = Directory::default();
    let second = Duration::from_secs(1);
    let story = go(&mut all, 1, STORY).unwrap();
    all.note_entry(1, STORY);
    let lost = Instant::now();
    all.disconnect(1);
    assert_eq!(ended(&mut all, lost + hold_time() - second), []);
    assert_eq!(all.returns(1, STORY), Some(story));
    assert_eq!(all.copy_of(1, STORY), Some((story, true)));
    // It breaks again while the map loads, and stays away this time.
    all.stays_away(1, Departure::Lost);
    assert_eq!(ended(&mut all, lost + hold_time() - second), []);
    assert_eq!(ended(&mut all, Instant::now() + hold_time()), [story]);
    // Whoever logs out means it.
    let story = go(&mut all, 1, STORY).unwrap();
    all.leave_world(1, Departure::Meant);
    assert_eq!(all.take_ended_copies(|_| false), [story]);
    assert_eq!(all.returns(1, STORY), None);
}

#[test]
fn a_lost_connection_counts_as_inside_while_others_are_there() {
    let second = Duration::from_secs(1);
    // The dungeon of a party that ends with the last step out of it.
    const SHORT: i32 = 9_047;
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2]);
    let copy = go(&mut all, 1, SHORT).unwrap();
    go(&mut all, 2, SHORT);
    for id in [1, 2] {
        all.note_entry(id, SHORT);
    }
    let lost = Instant::now();
    all.disconnect(1);
    go(&mut all, 2, FIELD);
    assert_eq!(ended(&mut all, lost + hold_time() - second), []);
    // Boris leads now, and nobody would ask her.
    let party = Asker::Party(all.group(2).unwrap());
    assert_eq!(all.can_reset(party), Reset::Occupied);
    assert_eq!(all.returns(1, SHORT), Some(copy));
    all.disconnect(1);
    // One second more than she has.
    assert_eq!(ended(&mut all, Instant::now() + hold_time()), [copy]);

    let kept = go(&mut all, 1, PARTY).unwrap();
    all.disconnect(1);
    assert_eq!(all.can_reset(party), Reset::Occupied);
    assert_eq!(ended(&mut all, Instant::now() + hold_time()), []);
    assert_eq!(all.reset_copies(party), Reset::Done);
    assert_eq!(all.take_ended_copies(|_| false), [kept]);
}

#[test]
fn a_login_stands_only_in_the_copy_that_was_left() {
    for kicked in [false, true] {
        let mut all = Directory::default();
        let old = go(&mut all, 1, PARTY).unwrap();
        all.note_entry(1, PARTY);
        go(&mut all, 1, FIELD);
        // Boris brings another, and she logs out in it.
        let his = go(&mut all, 2, PARTY).unwrap();
        make_party(&mut all, &[2, 1, 3]);
        assert_eq!(go(&mut all, 1, PARTY), Some(his));
        all.note_entry(1, PARTY);
        all.leave_world(1, Departure::Meant);
        let id = all.group(1).unwrap();
        if kicked {
            // She has not paid, and what she had before is over.
            all.kick(id, 1).unwrap();
            assert_eq!(all.returns(1, PARTY), None);
            assert!(![Some(his), Some(old)].contains(&go(&mut all, 1, PARTY)));
        } else {
            all.dissolve(id).unwrap();
            assert_eq!(all.returns(1, PARTY), Some(his));
        }
    }
}

#[test]
fn a_run_stays_that_of_its_copy_whatever_the_party_does() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2, 3]);
    go(&mut all, 2, PARTY);
    all.note_entry(2, PARTY);
    let paid = all.run_key(2, PARTY);
    // He leaves the party, a quest of his goes back, and he joins again.
    let boris = player(2).0;
    all.forget(2).unwrap();
    go(&mut all, 2, FIELD);
    all.forget_visits(2, &[PARTY]);
    let id = all.group(1).unwrap();
    all.join_party(id, 2);
    all.groups.get_mut(&id).unwrap().push(boris);
    assert_eq!(all.run_key(2, PARTY), paid);
    go(&mut all, 2, PARTY);
    assert_eq!(all.run_key(2, PARTY), paid);
}

/// Parties of `members`, and the world with everybody in the copy it stands in.
fn world(places: &[(i32, i32, Option<CopyId>)]) -> Online {
    let mut online = Online::default();
    for &(id, zone, copy) in places {
        let (mut one, ..) = player(id);
        (one.zone, one.instance) = (zone, copy);
        online.players.insert(id, one);
    }
    online
}

fn make_party(all: &mut Directory, members: &[i32]) {
    let mut members = members.iter().map(|&id| player(id).0);
    let leader = members.next().unwrap();
    let others = members.collect();
    all.gm_make_party(leader, others).unwrap();
}

#[test]
fn a_new_party_plays_the_dungeon_somebody_stands_in_or_its_leader_had() {
    // Boris stands in one, and Alice has an older one.
    let mut all = Directory::default();
    let old = go(&mut all, 1, PARTY).unwrap();
    all.note_entry(1, PARTY);
    go(&mut all, 1, FIELD);
    let played = go(&mut all, 2, PARTY).unwrap();
    make_party(&mut all, &[1, 2]);
    assert_eq!(go(&mut all, 1, PARTY), Some(played));
    // Until she has arrived the other is still hers.
    assert_eq!(all.take_ended_copies(|_| false), []);
    all.note_entry(1, PARTY);
    assert_eq!(all.take_ended_copies(|_| false), [old]);

    // Nobody stands in one: that of the leader counts, not that of the friend.
    let mut all = Directory::default();
    let [hers, his] = [1, 2].map(|id| go(&mut all, id, PARTY).unwrap());
    let story = go(&mut all, 2, PRIVATE).unwrap();
    let _ = [1, 2].map(|id| go(&mut all, id, FIELD));
    make_party(&mut all, &[1, 2]);
    assert_eq!(all.copy_of(2, PARTY).map(|(copy, _)| copy), Some(hers));
    // Without the party each has its own again.
    all.forget(2).unwrap();
    assert_eq!(all.copy_of(2, PARTY).map(|(copy, _)| copy), Some(his));
    // A dungeon for one player has nothing to do with any party.
    make_party(&mut all, &[1, 2]);
    assert_eq!(go(&mut all, 2, PRIVATE), Some(story));
    assert_ne!(go(&mut all, 1, PRIVATE), Some(story));
}

/// Alice has paid a run and stands outside. Boris leads the party she comes into, or she joins his.
#[test]
fn a_paid_run_comes_along_into_a_party_without_one() {
    for (joins, cleared) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut all = Directory::default();
        let hers = go(&mut all, 1, PARTY).unwrap();
        all.note_entry(1, PARTY);
        all.note_paid(1, hers.number, true);
        if cleared {
            all.note_cleared(1, hers.number);
        }
        go(&mut all, 1, FIELD);
        if joins {
            make_party(&mut all, &[2, 3]);
            let id = all.group(2).unwrap();
            all.join_party(id, 1);
            all.groups.get_mut(&id).unwrap().push(player(1).0);
        } else {
            make_party(&mut all, &[2, 1]);
        }
        // Whoever comes first, both play there. What is cleared is no reason to go back.
        let his = go(&mut all, 2, PARTY).unwrap();
        assert_eq!(his == hers, !cleared, "joins: {joins}");
        assert_eq!(go(&mut all, 1, PARTY), Some(his));
    }
}

/// Alice has paid beside Clara, who plays on alone, so her new party leaves that one alone. She may
/// go back herself.
#[test]
fn who_has_paid_beside_somebody_goes_back_alone() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 3]);
    let ours = go(&mut all, 1, PARTY).unwrap();
    go(&mut all, 3, PARTY);
    for id in [1, 3] {
        all.note_entry(id, PARTY);
        all.note_paid(id, ours.number, true);
    }
    all.forget(1).unwrap();
    go(&mut all, 1, FIELD);
    make_party(&mut all, &[2, 1]);
    assert_eq!(all.copy_of(2, PARTY), None);
    assert_eq!(go(&mut all, 1, PARTY), Some(ours));
}

#[test]
fn a_matched_run_takes_nobody_the_other_dungeon_it_has_paid() {
    let mut all = Directory::default();
    let other = go(&mut all, 1, PARTY + 1).unwrap();
    all.note_entry(1, PARTY + 1);
    all.note_paid(1, other.number, true);
    go(&mut all, 1, FIELD);
    let content = super::super::Content {
        dungeon: PARTY,
        free_roles: false,
    };
    let (alice, _inbox, _work) = player(1);
    let alone = vec![(alice, tera_datacenter::MatchRole::Damage)];
    assert!(all.start_run(alone, content, 3).unwrap());
    assert_eq!(go(&mut all, 1, PARTY + 1), Some(other));
}

/// Five have paid in a dungeon for five and stay when their party ends. Alice stands there with
/// them and forms another one.
#[test]
fn a_full_copy_takes_in_only_who_has_paid_there() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2, 3, 4, 5]);
    let copy = go(&mut all, 1, PARTY).unwrap();
    for id in 1..=5 {
        assert_eq!(go(&mut all, id, PARTY), Some(copy));
        assert!(!all.is_full_for(id, PARTY));
        all.note_entry(id, PARTY);
        all.note_paid(id, copy.number, true);
    }
    all.dissolve(all.group(1).unwrap()).unwrap();
    make_party(&mut all, &[1, 6, 7]);
    assert_eq!(all.copy_of(6, PARTY), Some((copy, false)));
    assert!(all.is_full_for(6, PARTY));
    // She makes room for Fay, and has a place all the same, which Gil has not.
    go(&mut all, 1, FIELD);
    assert!(!all.is_full_for(6, PARTY));
    assert_eq!(go(&mut all, 6, PARTY), Some(copy));
    all.note_entry(6, PARTY);
    assert!(!all.is_full_for(1, PARTY));
    assert!(all.is_full_for(7, PARTY));
}

#[test]
fn a_gm_visits_a_match_until_it_is_over() {
    const RING: i32 = 115;
    let mut all = Directory::default();
    let copy = all.open_match();
    assert!(all.visit_copy(1, RING, copy));
    assert_eq!(go(&mut all, 1, RING), Some(copy));
    all.end_match(copy);
    assert!(!all.visit_copy(1, RING, copy));
    assert!(!all.is_guest(1, RING));
}

#[test]
fn a_new_party_leaves_alone_who_plays_in_the_dungeon_of_its_leader() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 3]);
    let copy = go(&mut all, 1, PARTY).unwrap();
    go(&mut all, 3, PARTY);
    for id in [1, 3] {
        all.note_entry(id, PARTY);
        all.note_paid(id, copy.number, true);
    }
    all.forget(1).unwrap();
    go(&mut all, 1, FIELD);
    make_party(&mut all, &[1, 2]);
    // Clara may lose the connection, she still counts.
    all.disconnect(3);
    assert_ne!(go(&mut all, 2, PARTY), Some(copy));
    assert!(!all.is_stranger(3, PARTY, copy));
}

#[test]
fn whoever_was_there_keeps_a_right_when_the_party_ends() {
    // Boris plays alone and accepts an invitation. Clara comes along, Dora stays outside.
    for ends in [true, false] {
        let mut all = Directory::default();
        let copy = go(&mut all, 2, PARTY).unwrap();
        make_party(&mut all, &[1, 2, 3, 4]);
        for id in [1, 3] {
            assert_eq!(go(&mut all, id, PARTY), Some(copy));
            all.note_entry(id, PARTY);
        }
        all.note_paid(1, copy.number, true);
        let id = all.group(1).unwrap();
        if ends {
            all.dissolve(id).unwrap();
        } else {
            let _ = [1, 2, 3].map(|id| all.forget(id).unwrap());
        }
        // He has made it, Alice has paid. A place in the party alone is worth nothing without it.
        let out = [1, 2, 3].map(|id| all.is_stranger(id, PARTY, copy));
        assert_eq!(out, [false, false, !ends]);
        for id in [1, 2] {
            go(&mut all, id, FIELD);
            assert_eq!(go(&mut all, id, PARTY), Some(copy));
        }
        assert_ne!(go(&mut all, 4, PARTY), Some(copy));
        // Whoever wants a new one gives up its own right, and nobody else's.
        assert_eq!(all.can_reset(Asker::Player(1)), Reset::Occupied);
        go(&mut all, 1, FIELD);
        assert_eq!(all.reset_copies(Asker::Player(1)), Reset::Done);
        assert_ne!(go(&mut all, 1, PARTY), Some(copy));
        assert!(!all.is_stranger(2, PARTY, copy));
        assert_eq!(all.take_ended_copies(|_| false), []);
    }
}

#[test]
fn who_is_kicked_goes_on_with_the_run_it_has_paid() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2]);
    let copy = go(&mut all, 1, PARTY).unwrap();
    go(&mut all, 2, PARTY);
    for id in [1, 2] {
        all.note_entry(id, PARTY);
        all.note_paid(id, copy.number, true);
    }
    let id = all.group(1).unwrap();
    all.kick(id, 2).unwrap();
    assert!(![1, 2].iter().any(|&id| all.is_stranger(id, PARTY, copy)));
    // He does not keep her from a new one by staying.
    go(&mut all, 1, FIELD);
    assert_eq!(all.reset_copies(Asker::Player(1)), Reset::Done);
    assert_ne!(go(&mut all, 1, PARTY), Some(copy));
    assert!(!all.is_stranger(2, PARTY, copy));
    go(&mut all, 2, FIELD);
    assert_eq!(all.reset_copies(Asker::Player(2)), Reset::Done);
    assert_eq!(all.take_ended_copies(|_| false), [copy]);
}

#[test]
fn who_joins_from_inside_a_dungeon_brings_it_unless_the_party_has_it() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2]);
    let id = all.group(1).unwrap();
    let join = |all: &mut Directory, one: i32| {
        all.join_party(id, one);
        all.groups.get_mut(&id).unwrap().push(player(one).0);
    };
    // Clara plays one. Another, which she has left, is no concern of the party.
    go(&mut all, 3, PARTY + 1);
    let hers = go(&mut all, 3, PARTY).unwrap();
    join(&mut all, 3);
    assert_eq!(all.copy_of(1, PARTY), Some((hers, false)));
    assert_eq!(all.copy_of(1, PARTY + 1), None);
    // The party has one now. Dora may play hers to its end and comes over from outside.
    let other = go(&mut all, 4, PARTY).unwrap();
    join(&mut all, 4);
    assert!(!all.is_stranger(4, PARTY, other));
    assert_eq!(go(&mut all, 4, PARTY), Some(other));
    go(&mut all, 4, FIELD);
    assert_eq!(go(&mut all, 4, PARTY), Some(hers));
}

#[test]
fn who_has_no_right_goes_out_after_a_moment() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2, 3]);
    let ours = go(&mut all, 1, PARTY).unwrap();
    go(&mut all, 2, PARTY);
    all.note_paid(1, ours.number, true);
    let online = world(&[(1, PARTY, Some(ours)), (2, PARTY, Some(ours))]);
    let now = Instant::now();
    assert!(all.strangers(&online, now).is_empty());
    // Neither has paid but Alice.
    all.forget(1).unwrap();
    all.forget(2).unwrap();
    assert!(all.strangers(&online, now).is_empty(), "he is only told");
    let early = now + Duration::from_secs(3);
    assert!(all.strangers(&online, early).is_empty());
    assert_eq!(all.strangers(&online, now + LOST), [2]);
    assert!(all.strangers(&online, now + LOST).is_empty());
    assert_eq!(all.strangers(&online, now + LOST + SEND_OUT_AGAIN), [2]);
}

#[test]
fn who_stays_behind_without_a_right_hinders_nobody() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2, 3]);
    let ours = go(&mut all, 1, PARTY).unwrap();
    go(&mut all, 2, PARTY);
    assert!(!all.is_stranger(2, PARTY, ours));
    all.forget(2).unwrap();
    assert!(all.is_stranger(2, PARTY, ours) && !all.is_stranger(1, PARTY, ours));
    let party = Asker::Party(all.group(1).unwrap());
    assert_eq!(all.can_reset(party), Reset::Occupied);
    go(&mut all, 1, FIELD);
    assert_eq!(all.reset_copies(party), Reset::Done);
    // It ends with his step out.
    assert_eq!(all.take_ended_copies(|_| false), []);
    go(&mut all, 2, FIELD);
    assert_eq!(all.take_ended_copies(|_| false), [ours]);
    // The same for the dungeon of a matched party.
    assert!(all.is_stranger(1, PARTY, CopyId::matched(99)));
}

#[test]
fn a_login_finds_only_a_copy_the_player_has_been_in() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2]);
    let ours = go(&mut all, 1, PARTY).unwrap();
    all.note_entry(1, PARTY);
    // Boris has lost the connection before his client had loaded the map.
    go(&mut all, 2, PARTY);
    for id in [1, 2] {
        all.disconnect(id);
    }
    assert_eq!(all.returns(2, PARTY), None);
    assert_eq!(all.returns(1, PARTY), Some(ours));
}

#[test]
fn a_quest_that_goes_back_leaves_no_played_scene_behind() {
    let mut all = Directory::default();
    let own = go(&mut all, 1, PRIVATE).unwrap();
    all.note_entry(1, PRIVATE);
    make_party(&mut all, &[1, 2]);
    let ours = go(&mut all, 1, PARTY).unwrap();
    all.note_entry(1, PARTY);
    go(&mut all, 1, FIELD);
    all.forget_visits(1, &[STORY]);
    assert_eq!(all.copy_of(1, PRIVATE), Some((own, true)));
    all.forget_visits(1, &[PRIVATE, PARTY]);
    assert_eq!(all.take_ended_copies(|_| false), [own]);
    // The others play on in theirs.
    assert_eq!(all.copy_of(1, PARTY), Some((ours, false)));
    // What a quest does ends no right of somebody else.
    all.note_paid(2, ours.number, true);
    all.forget(1).unwrap();
    assert!(!all.is_stranger(2, PARTY, ours));
}

#[test]
fn a_quest_given_up_and_taken_again_finds_its_scene_unplayed() {
    let mut all = Directory::default();
    let visit = |all: &mut Directory| {
        let copy = go(all, 1, PRIVATE).unwrap();
        all.note_entry(1, PRIVATE);
        copy
    };
    let first = visit(&mut all);
    go(&mut all, 1, FIELD);
    all.give_up(1, &[PRIVATE]);
    assert_eq!(all.take_ended_copies(|_| false), [first]);
    // Given up inside, it ends with the step out.
    let second = visit(&mut all);
    all.give_up(1, &[PRIVATE]);
    assert_eq!(all.take_ended_copies(|_| false), []);
    assert!(!all.is_stranger(1, PRIVATE, second));
    go(&mut all, 1, FIELD);
    assert_eq!(all.take_ended_copies(|_| false), [second]);
}

#[test]
fn a_matched_run_replaces_the_dungeon_its_party_had() {
    let mut all = Directory::default();
    let (alice, _a, _) = player(1);
    let [old, other] = [PARTY, PARTY + 1].map(|zone| go(&mut all, 1, zone).unwrap());
    go(&mut all, 1, FIELD);
    let content = super::super::Content {
        dungeon: PARTY,
        free_roles: false,
    };
    let alone = vec![(alice, tera_datacenter::MatchRole::Damage)];
    assert!(all.start_run(alone, content, 3).unwrap());
    let run = go(&mut all, 1, PARTY).unwrap();
    assert_eq!(all.take_ended_copies(|_| false), []);
    all.note_entry(1, PARTY);
    assert_eq!(all.take_ended_copies(|_| false), [old]);
    assert_eq!(
        (run.kind, go(&mut all, 1, FIELD)),
        (CopyKind::Matched, None)
    );
    let id = all.group(1).unwrap();
    all.dissolve(id).unwrap();
    assert_eq!(all.copy_of(1, PARTY + 1), Some((other, false)));
}

#[test]
fn a_gm_visits_the_copy_of_somebody_else() {
    let mut all = Directory::default();
    let theirs = go(&mut all, 1, PARTY).unwrap();
    assert!(all.visit_copy(2, PARTY, theirs));
    assert_eq!(go(&mut all, 2, PARTY), Some(theirs));
    assert!(!all.is_stranger(2, PARTY, theirs));
    // It moves about there and is not sent out.
    assert_eq!(go(&mut all, 2, PARTY), Some(theirs));
    let online = world(&[(2, PARTY, Some(theirs))]);
    let now = Instant::now();
    assert!(all.strangers(&online, now).is_empty());
    assert!(all.strangers(&online, now + LOST).is_empty());
    // A guest keeps nobody from a new one, and may look at the old to its end.
    go(&mut all, 1, FIELD);
    assert_eq!(all.reset_copies(Asker::Player(1)), Reset::Done);
    assert!(!all.is_stranger(2, PARTY, theirs));
    assert_ne!(go(&mut all, 1, PARTY), Some(theirs));
    assert_eq!(all.take_ended_copies(|_| false), []);
    // Afterwards the GM has a dungeon of its own like everybody.
    go(&mut all, 2, FIELD);
    let own = go(&mut all, 2, PARTY).unwrap();
    assert_ne!(own, theirs);
    // Nobody visits what has ended, or stays noted for a visit that came to nothing.
    all.take_ended_copies(|_| false);
    assert!(!all.visit_copy(2, PARTY, theirs));
    let theirs = go(&mut all, 1, PARTY).unwrap();
    assert!(all.visit_copy(2, PARTY, theirs));
    all.cancel_visit(2);
    assert_eq!(go(&mut all, 2, PARTY), Some(own));
}

#[test]
fn a_player_alone_resets_its_dungeons_at_once() {
    let mut all = Directory::default();
    let alice = Asker::Player(1);
    assert_eq!(all.reset_copies(alice), Reset::Nothing);
    let copies = [PARTY, PRIVATE].map(|zone| go(&mut all, 1, zone).unwrap());
    let other = go(&mut all, 2, PARTY).unwrap();
    assert_eq!(all.reset_copies(alice), Reset::Occupied);
    go(&mut all, 1, FIELD);
    assert_eq!(all.reset_copies(alice), Reset::Done);
    assert_eq!(all.take_ended_copies(|_| false), copies);
    assert_eq!(all.copy_of(2, PARTY), Some((other, false)));
}

fn vote(all: &mut Directory, player: i32, agrees: bool) {
    let motion = super::super::votes::Motion::Reset;
    all.answer_ballot(player, motion, agrees).unwrap();
}

/// The leader waits so long before asking again.
async fn a_moment() {
    tokio::time::advance(Duration::from_secs(11)).await;
}

#[tokio::test(start_paused = true)]
async fn a_party_resets_its_dungeons_when_all_agree() {
    let mut all = Directory::default();
    let (alice, mut to_alice, _a) = player(1);
    let (boris, mut to_boris, _b) = player(2);
    let (clara, _to_clara, _c) = player(3);
    all.gm_make_party(alice, vec![boris, clara]).unwrap();
    let id = all.group(1).unwrap();
    let copy = go(&mut all, 2, PARTY).unwrap();
    assert_eq!(all.ask_reset(1).unwrap().len(), 1, "one is inside");
    go(&mut all, 2, FIELD);
    let asked = |inbox: &mut _| {
        let asked: Vec<S_VOTE_RESET_ALL_DUNGEON> = frames(inbox);
        asked.iter().map(|asked| asked.Leader).collect::<Vec<_>>()
    };
    // Only the leader may ask, but whoever has a dungeon for one player begins that anew.
    assert!(all.ask_reset(2).unwrap().is_empty());
    let own = go(&mut all, 2, PRIVATE).unwrap();
    go(&mut all, 2, FIELD);
    assert_eq!(all.ask_reset(2).unwrap().len(), 1);
    assert_eq!(all.take_ended_copies(|_| false), [own]);
    assert!(asked(&mut to_boris).is_empty());
    let ask = |all: &mut Directory| {
        assert!(all.ask_reset(1).unwrap().is_empty());
        assert!(all.is_voting(id));
    };
    ask(&mut all);
    assert_eq!(
        (asked(&mut to_alice), asked(&mut to_boris)),
        (vec![true], vec![false])
    );
    // The party has one vote at a time, whatever it is about.
    all.ask_dismiss(id).unwrap();
    all.ask_kick(id, 2, 3).unwrap();
    assert!(all.ask_reset(1).unwrap().is_empty());
    assert!(asked(&mut to_boris).is_empty());
    let closed = |inbox: &mut _| {
        let closed: Vec<S_CANCEL_VOTE_RESET_ALL_DUNGEON> = frames(inbox);
        closed.len()
    };
    // A no ends it, and so does somebody who does not answer.
    vote(&mut all, 2, false);
    assert_eq!(closed(&mut to_alice), 1);
    a_moment().await;
    ask(&mut all);
    vote(&mut all, 2, true);
    tokio::time::advance(Duration::from_secs(32)).await;
    all.expire_ballots(Instant::now()).unwrap();
    assert_eq!(closed(&mut to_boris), 2);
    assert_eq!(all.copy_of(1, PARTY), Some((copy, false)));
    // So does another leader.
    ask(&mut all);
    for _ in 0..3 {
        all.set_leader(id, 2).unwrap();
    }
    assert_eq!((closed(&mut to_alice), closed(&mut to_boris)), (2, 1));
    assert_eq!(all.members(1)[0].id, 1);

    // Another vote does not hear an answer to this one, and this one waits for its end.
    a_moment().await;
    all.ask_dismiss(id).unwrap();
    assert!(all.ask_reset(1).unwrap().is_empty());
    assert!(asked(&mut to_boris).is_empty());
    vote(&mut all, 2, true);
    vote(&mut all, 3, true);
    assert_eq!(all.members(1).len(), 3);
    all.answer_ballot(1, super::super::votes::Motion::Dismiss, false)
        .unwrap();

    a_moment().await;
    ask(&mut all);
    vote(&mut all, 2, true);
    // Nobody votes twice.
    vote(&mut all, 2, true);
    assert!(all.copy_of(1, PARTY).is_some());
    vote(&mut all, 3, true);
    assert_eq!(all.copy_of(1, PARTY), None);
    assert_eq!(all.take_ended_copies(|_| false), [copy]);
    let done: Vec<S_COMPLETE_VOTE> = frames(&mut to_boris);
    assert_eq!(done.len(), 1);
}

/// Whoever goes in while the others still think keeps the dungeon as it is.
#[tokio::test(start_paused = true)]
async fn a_vote_resets_nothing_in_which_somebody_stands_by_then() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2, 3]);
    let copy = go(&mut all, 1, PARTY).unwrap();
    go(&mut all, 1, FIELD);
    all.ask_reset(1).unwrap();
    vote(&mut all, 2, true);
    go(&mut all, 2, PARTY);
    vote(&mut all, 3, true);
    assert!(!all.is_voting(all.group(1).unwrap()));
    assert_eq!(all.copy_of(1, PARTY), Some((copy, false)));
    go(&mut all, 2, FIELD);
    // Nor does it wait for a member who leaves or loses the connection.
    a_moment().await;
    all.ask_reset(1).unwrap();
    all.disconnect(3);
    all.leave(2).unwrap();
    assert_eq!(all.copy_of(1, PARTY), None);
}

/// A raid is one party for its dungeon, also when it begins with one player.
#[test]
fn a_raid_has_one_copy_of_a_dungeon() {
    let mut all = Directory::default();
    let copy = go(&mut all, 1, PARTY).unwrap();
    all.note_entry(1, PARTY);
    go(&mut all, 1, FIELD);
    let (alice, _to_alice, _a) = player(1);
    all.form_raid(&alice, false).unwrap();
    assert_eq!(all.copy_of(1, PARTY), Some((copy, true)));
    // One alone asks nobody.
    assert!(all.ask_reset(1).unwrap().is_empty());
    assert_eq!(all.copy_of(1, PARTY), None);
    let copy = go(&mut all, 1, PARTY).unwrap();
    assert_ne!(all.take_ended_copies(|_| false), [copy]);
    // A party that becomes a raid keeps its dungeon.
    make_party(&mut all, &[5, 6]);
    let theirs = go(&mut all, 6, PARTY).unwrap();
    let (leader, _to_leader, _l) = player(5);
    all.form_raid(&leader, false).unwrap();
    assert_eq!(go(&mut all, 5, PARTY), Some(theirs));
}

/// The leader of a whole party answers whether it joins that of `sender`.
fn merge(all: &mut Directory, sender: i32, leader: i32) {
    let ((from, _f, _a), (to, mut inbox, _b)) = (player(sender), player(leader));
    let party = all.group(leader).unwrap();
    all.groups.get_mut(&party).unwrap()[0] = to.clone();
    all.invite_party(from, to).unwrap();
    let asked: Vec<S_MERGE_PARTY_TO_RAID> = frames(&mut inbox);
    let packet = C_MERGE_PARTY_TO_RAID {
        Id: asked[0].Id,
        Accept: true,
    };
    let packet = packet.encode().unwrap();
    all.manage(C_MERGE_PARTY_TO_RAID::OPCODE, leader, &packet)
        .unwrap();
    assert_eq!(all.group(leader), all.group(sender));
}

/// A whole party that joins another one brings the dungeon a member stands in, unless the other
/// has one. Nobody is put out of the dungeon it is in.
#[test]
fn a_party_that_joins_another_brings_its_dungeon() {
    for has_one in [false, true] {
        for alone in [false, true] {
            let mut all = Directory::default();
            if !alone {
                make_party(&mut all, &[1, 2]);
            }
            let ours = has_one.then(|| go(&mut all, 1, PARTY).unwrap());
            make_party(&mut all, &[3, 4]);
            let theirs = go(&mut all, 4, PARTY).unwrap();
            all.note_entry(4, PARTY);
            merge(&mut all, 1, 3);
            assert!(!all.is_stranger(4, PARTY, theirs), "{has_one} {alone}");
            let own = ours.unwrap_or(theirs);
            assert_eq!(go(&mut all, 3, PARTY), Some(own), "{has_one} {alone}");
        }
    }
}

#[test]
fn the_packets_of_the_vote_are_as_the_client_reads_them() {
    assert_eq!(
        S_VOTE_RESET_ALL_DUNGEON { Leader: true }
            .encode()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(
        S_CANCEL_VOTE_RESET_ALL_DUNGEON {}.encode().unwrap().len(),
        4
    );
}

#[test]
fn a_run_that_is_paid_after_the_quest_was_given_up_stays() {
    let mut all = Directory::default();
    let copy = go(&mut all, 1, PARTY).unwrap();
    all.note_entry(1, PARTY);
    all.give_up(1, &[PARTY]);
    all.note_paid(1, copy.number, true);
    go(&mut all, 1, FIELD);
    assert_eq!(go(&mut all, 1, PARTY), Some(copy));
    // Nor does a quest that goes back take it away, but its scenes have been played.
    go(&mut all, 1, FIELD);
    all.forget_visits(1, &[PARTY]);
    assert_eq!(all.copy_of(1, PARTY), Some((copy, false)));
}

#[test]
fn a_new_party_takes_the_dungeon_its_leader_has_paid_though_the_old_one_has_it_too() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2, 3]);
    let copy = go(&mut all, 1, PARTY).unwrap();
    for id in [1, 2] {
        go(&mut all, id, PARTY);
        all.note_entry(id, PARTY);
    }
    all.note_paid(1, copy.number, true);
    let old = all.group(1).unwrap();
    all.kick(old, 1).unwrap();
    let _ = [1, 2].map(|id| go(&mut all, id, FIELD));
    make_party(&mut all, &[1, 4]);
    let own = |all: &Directory, id| all.copy_of(id, PARTY).map(|(copy, _)| copy);
    assert_eq!([1, 2, 3, 4].map(|id| own(&all, id)), [Some(copy); 4]);
    // A reset gives up the claim of one party, and leaves the other its dungeon.
    assert_eq!(all.reset_copies(Asker::Party(old)), Reset::Done);
    assert_eq!([2, 4].map(|id| own(&all, id)), [None, Some(copy)]);
}

#[test]
fn a_matched_run_nobody_enters_costs_the_party_nothing() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2]);
    let copy = go(&mut all, 1, PARTY).unwrap();
    all.note_entry(1, PARTY);
    all.note_paid(1, copy.number, true);
    go(&mut all, 1, FIELD);
    let content = super::super::Content {
        dungeon: PARTY,
        free_roles: false,
    };
    let (kept, members): (Vec<_>, Vec<_>) = [1, 2]
        .map(|id| {
            let (one, frames, work) = player(id);
            ((frames, work), (one, tera_datacenter::MatchRole::Damage))
        })
        .into_iter()
        .unzip();
    assert!(all.start_run(members, content, 5).unwrap());
    drop(kept);
    // It ends by itself, and Boris, who has no right of his own, finds the old one.
    all.end_runs(Instant::now() + Duration::from_secs(301))
        .unwrap();
    assert_eq!(go(&mut all, 2, PARTY), Some(copy));
}

/// Whoever has paid in a dungeon takes it into a new party. Whichever party comes first plays on in
/// it, and the other one does not meet it there.
#[test]
fn two_parties_do_not_meet_in_one_copy() {
    for first in [1, 2] {
        let mut all = Directory::default();
        make_party(&mut all, &[1, 2, 3]);
        let ours = go(&mut all, 1, PARTY).unwrap();
        all.note_paid(1, ours.number, true);
        for one in [2, 3] {
            assert_eq!(go(&mut all, one, PARTY), Some(ours));
        }
        for one in [1, 2, 3] {
            all.note_entry(one, PARTY);
            go(&mut all, one, FIELD);
        }
        all.forget(1).unwrap();
        make_party(&mut all, &[1, 4]);
        let (early, late) = if first == 1 {
            ([1, 4], [2, 3])
        } else {
            ([2, 3], [1, 4])
        };
        assert_eq!(early.map(|one| go(&mut all, one, PARTY)), [Some(ours); 2]);
        // But whoever has paid there gets back in.
        let theirs = late.map(|one| go(&mut all, one, PARTY));
        assert_ne!(theirs[1], Some(ours));
        assert_eq!(theirs[0], if first == 1 { theirs[1] } else { Some(ours) });
    }
}

/// A run that was paid before the quest was given up does not keep its copy for the next try; only
/// what is bought afterwards does.
#[test]
fn a_login_into_a_paid_run_does_not_take_a_quest_back() {
    for bought in [false, true] {
        let mut all = Directory::default();
        let old = go(&mut all, 1, PARTY).unwrap();
        all.note_entry(1, PARTY);
        all.note_paid(1, old.number, true);
        all.give_up(1, &[PARTY]);
        all.note_paid(1, old.number, bought);
        go(&mut all, 1, FIELD);
        assert_eq!(go(&mut all, 1, PARTY) == Some(old), bought);
    }
}

/// Alice has paid with her old party and takes the dungeon into a new one. She steps out, and the
/// others come first.
#[test]
fn a_paid_run_is_not_lost_to_the_old_party() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2, 3]);
    let ours = go(&mut all, 1, PARTY).unwrap();
    all.note_entry(1, PARTY);
    all.note_paid(1, ours.number, true);
    all.forget(1).unwrap();
    make_party(&mut all, &[1, 4]);
    go(&mut all, 1, FIELD);
    assert_eq!(go(&mut all, 2, PARTY), Some(ours));
    assert_eq!(all.run_key(1, PARTY), ours.number);
    // The other member gets a new one, and still she goes back to what she has paid.
    assert_ne!(go(&mut all, 4, PARTY), Some(ours));
    assert_eq!(all.run_key(1, PARTY), ours.number);
    assert_eq!(go(&mut all, 1, PARTY), Some(ours));
    assert_ne!(all.run_key(4, PARTY), ours.number);
}

/// A member who comes from outside gets a new dungeon, but those who stand in the old one stay.
#[test]
fn who_stands_in_a_copy_is_not_put_out_by_a_member_outside() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 2, 3]);
    let ours = go(&mut all, 1, PARTY).unwrap();
    all.note_entry(1, PARTY);
    all.note_paid(1, ours.number, true);
    all.forget(1).unwrap();
    make_party(&mut all, &[1, 4, 5, 6]);
    assert_eq!(go(&mut all, 4, PARTY), Some(ours));
    all.note_entry(4, PARTY);
    // Still on the way in.
    assert_eq!(go(&mut all, 6, PARTY), Some(ours));
    let old = all.group(2).unwrap();
    all.forget(1).unwrap();
    all.join_party(old, 1);
    all.groups.get_mut(&old).unwrap().push(player(1).0);
    assert_ne!(go(&mut all, 5, PARTY), Some(ours));
    for one in [1, 4, 6] {
        assert!(!all.is_stranger(one, PARTY, ours), "{one}");
    }
}

/// The five points written down a second time, as plainly as possible and without any of the code
/// they are to check.
#[derive(Default)]
struct Model {
    /// By number, the oldest first.
    copies: BTreeMap<u64, Told>,
    /// The members of the parties, the leader first.
    parties: BTreeMap<u64, Vec<i32>>,
    /// The matched run of a party: its copy, who has arrived in it and who is inside.
    runs: BTreeMap<u64, (u64, BTreeSet<i32>, BTreeSet<i32>)>,
    /// Who is not in the world.
    offline: BTreeSet<i32>,
    /// Where everybody stands: the dungeon, the copy, and whether it has arrived there.
    at: BTreeMap<i32, (i32, u64)>,
    /// What the store knows: whose run in which copy is paid, and which of these are cleared.
    paid: BTreeSet<(i32, u64)>,
    cleared: BTreeSet<(i32, u64)>,
}

#[derive(Default)]
struct Told {
    dungeon: i32,
    claims: BTreeSet<u64>,
    /// Parties that found others in it and got a new one.
    lost_to_others: BTreeSet<u64>,
    rights: BTreeSet<i32>,
    paid: BTreeSet<i32>,
    cleared: BTreeSet<i32>,
    given_up: BTreeSet<i32>,
    arrived: BTreeSet<i32>,
    inside: BTreeSet<i32>,
    held: BTreeSet<i32>,
}

impl Told {
    /// The party has it no longer: whoever of the members knows it from inside may stay.
    fn stays_open_to(&mut self, members: &[i32]) {
        for &one in members {
            if self.arrived.contains(&one) || self.holds(one) {
                self.rights.insert(one);
            }
        }
    }

    fn holds(&self, one: i32) -> bool {
        self.inside.contains(&one) || self.held.contains(&one)
    }

    /// Whether `one` has paid here for something it can still do.
    fn owes(&self, one: i32) -> bool {
        self.paid.contains(&one) && !self.cleared.contains(&one)
    }

    fn only_holds(&self, members: &[i32]) -> bool {
        let mut there = self.inside.iter().chain(&self.held);
        there.all(|one| members.contains(one))
    }

    fn done_with(&mut self, one: i32) {
        for set in [
            &mut self.rights,
            &mut self.paid,
            &mut self.cleared,
            &mut self.given_up,
            &mut self.arrived,
        ] {
            set.remove(&one);
        }
    }
}

impl Model {
    fn party(&self, one: i32) -> Option<u64> {
        let mut parties = self.parties.iter();
        parties.find_map(|(&id, members)| members.contains(&one).then_some(id))
    }

    fn may(&self, one: i32, copy: u64) -> bool {
        let party = self.party(one);
        match self.copies.get(&copy) {
            Some(copy) => {
                copy.rights.contains(&one) || party.is_some_and(|id| copy.claims.contains(&id))
            }
            None => party.is_some_and(|id| self.runs.get(&id).is_some_and(|run| run.0 == copy)),
        }
    }

    /// Whether somebody of another party that has the copy stands in it.
    fn others_play(&self, id: u64, copy: &Told) -> bool {
        let there = copy.inside.union(&copy.held);
        let parties = there.filter_map(|&one| self.party(one));
        parties
            .filter(|&other| other != id)
            .any(|other| copy.claims.contains(&other))
    }

    /// The copy of `dungeon` that `one` comes into, `None` for a new one.
    fn comes_into(&self, one: i32, dungeon: i32) -> Option<u64> {
        let here = |one: i32| {
            let copies = self
                .copies
                .iter()
                .filter(|(_, copy)| copy.dungeon == dungeon);
            copies
                .filter(move |(_, copy)| copy.holds(one))
                .map(|(&number, _)| number)
        };
        if let Some(stays) = here(one).find(|&copy| self.may(one, copy)) {
            return Some(stays);
        }
        let of = |wanted: &dyn Fn(&Told) -> bool| {
            let mut copies = self.copies.iter();
            let found = copies.find(|(_, copy)| copy.dungeon == dungeon && wanted(copy));
            found.map(|(&number, _)| number)
        };
        let Some(id) = self.party(one).filter(|_| dungeon != PRIVATE) else {
            return of(&|copy| copy.rights.contains(&one));
        };
        if dungeon == PARTY
            && let Some(run) = self.runs.get(&id)
        {
            return Some(run.0);
        }
        // Whoever has paid in a dungeon of its party gets back into it, whoever else is there.
        let bought = of(&|copy| {
            copy.paid.contains(&one)
                && (copy.claims.contains(&id) || copy.lost_to_others.contains(&id))
        });
        if bought.is_some() {
            return bought;
        }
        of(&|copy| copy.claims.contains(&id) && !self.others_play(id, copy)).or_else(|| {
            let own = |&one: &i32| {
                here(one).find(|copy| {
                    let copy = &self.copies[copy];
                    copy.rights.contains(&one) && !self.others_play(id, copy)
                })
            };
            let brought = self.parties[&id].iter().find_map(own);
            // The party has none: what it has paid with others is still good.
            brought.or_else(|| of(&|copy| copy.owes(one)))
        })
    }

    /// The copies of `dungeon` in which `one` has a paid run left, if its party has no dungeon of
    /// this kind and none of the members stands in one.
    fn owed(&self, one: i32, dungeon: i32) -> Vec<u64> {
        let all = || {
            self.copies
                .iter()
                .filter(|(_, copy)| copy.dungeon == dungeon)
        };
        let Some(id) = self.party(one).filter(|id| !self.runs.contains_key(id)) else {
            return Vec::new();
        };
        let members = &self.parties[&id];
        let has = |copy: &Told| {
            copy.claims.contains(&id) || members.iter().any(|&member| copy.holds(member))
        };
        if all().any(|(_, copy)| has(copy)) {
            return Vec::new();
        }
        let owed = all().filter(|(_, copy)| copy.owes(one));
        owed.map(|(&number, _)| number).collect()
    }

    /// `one` is not where it was any more.
    fn steps_out(&mut self, one: i32, lost: bool) {
        for copy in self.copies.values_mut() {
            copy.held.remove(&one);
            if copy.inside.remove(&one) {
                if lost {
                    copy.held.insert(one);
                } else if copy.given_up.contains(&one) {
                    copy.done_with(one);
                }
            }
        }
        for run in self.runs.values_mut() {
            run.2.remove(&one);
        }
    }

    /// `enters` it from outside, or else is back after a login.
    fn goes(&mut self, one: i32, dungeon: i32, copy: Option<u64>, enters: bool) {
        let stays = self.at.get(&one).is_some_and(|&(_, at)| Some(at) == copy);
        if !stays {
            self.steps_out(one, false);
            self.at.remove(&one);
        }
        let Some(number) = copy else {
            return;
        };
        let party = self.party(one).filter(|_| dungeon != PRIVATE);
        let run = party.and_then(|id| self.runs.get_mut(&id));
        if let Some(run) = run.filter(|run| run.0 == number) {
            run.2.insert(one);
        } else {
            let known = self.copies.contains_key(&number);
            if !known && let Some(id) = party {
                let same = self
                    .copies
                    .values_mut()
                    .filter(|copy| copy.dungeon == dungeon);
                let members = self.parties[&id].clone();
                for copy in same {
                    if copy.claims.remove(&id) {
                        copy.lost_to_others.insert(id);
                        copy.stays_open_to(&members);
                    }
                }
            }
            let copy = self.copies.entry(number).or_default();
            copy.dungeon = dungeon;
            if enters && !stays {
                copy.claims
                    .extend(party.filter(|id| !copy.lost_to_others.contains(id)));
            }
            if !known && party.is_none() {
                copy.rights.insert(one);
            }
            copy.inside.insert(one);
        }
        self.at.insert(one, (dungeon, number));
    }

    fn arrives(&mut self, one: i32) {
        let Some(&(dungeon, number)) = self.at.get(&one) else {
            return;
        };
        if let Some(id) = self.party(one)
            && let Some(run) = self.runs.get_mut(&id)
            && run.0 == number
        {
            let first = run.1.is_empty();
            run.1.insert(one);
            if first {
                self.lets_go(id, Some(dungeon));
            }
        }
        for (&other, copy) in &mut self.copies {
            if copy.dungeon == dungeon && other == number {
                copy.arrived.insert(one);
            } else if copy.dungeon == dungeon {
                copy.done_with(one);
            }
        }
        if self.paid.contains(&(one, number))
            && let Some(copy) = self.copies.get_mut(&number)
        {
            copy.rights.insert(one);
            copy.paid.insert(one);
            if self.cleared.contains(&(one, number)) {
                copy.cleared.insert(one);
            }
        }
    }

    fn clears(&mut self, one: i32, number: u64) {
        self.cleared.insert((one, number));
        if let Some(copy) = self.copies.get_mut(&number) {
            copy.cleared.insert(one);
        }
    }

    fn pays(&mut self, one: i32, number: u64) {
        self.paid.insert((one, number));
        if let Some(copy) = self.copies.get_mut(&number) {
            copy.rights.insert(one);
            copy.paid.insert(one);
            copy.given_up.remove(&one);
        }
    }

    /// Party `id` has its copies no longer, and its members keep what they have been in.
    fn lets_go(&mut self, id: u64, dungeon: Option<i32>) {
        let members = self.parties[&id].clone();
        for copy in self.copies.values_mut() {
            if dungeon.is_none_or(|dungeon| dungeon == copy.dungeon) && copy.claims.remove(&id) {
                copy.stays_open_to(&members);
            }
        }
    }

    fn forms(&mut self, id: u64, members: &[i32]) {
        for dungeon in [PARTY, SHORT] {
            let copies = || {
                let copies = self.copies.iter();
                copies.filter(move |(_, copy)| copy.dungeon == dungeon)
            };
            let stands = members.iter().find_map(|one| {
                copies().find(|(_, copy)| {
                    copy.rights.contains(one) && copy.holds(*one) && !self.others_play(id, copy)
                })
            });
            let taken = stands.or_else(|| {
                let own = copies().find(|(_, copy)| copy.rights.contains(&members[0]));
                own.filter(|(_, copy)| copy.only_holds(members))
            });
            let taken = taken.or_else(|| {
                members.iter().find_map(|&one| {
                    copies().find(|(_, copy)| copy.owes(one) && copy.only_holds(members))
                })
            });
            if let Some(number) = taken.map(|(&number, _)| number) {
                self.copies.get_mut(&number).unwrap().claims.insert(id);
            }
        }
        self.parties.insert(id, members.to_vec());
    }

    fn joins(&mut self, id: u64, one: i32) {
        for dungeon in [PARTY, SHORT] {
            let mut copies = self.copies.values_mut();
            let has = |copy: &Told| copy.dungeon == dungeon && copy.claims.contains(&id);
            if !copies.any(|copy| has(copy)) {
                let everybody = [&self.parties[&id][..], &[one]].concat();
                let copies = || {
                    let copies = self.copies.iter();
                    copies.filter(move |(_, copy)| copy.dungeon == dungeon)
                };
                let stands = copies().find(|(_, copy)| {
                    let brings = copy.rights.contains(&one) && copy.holds(one);
                    brings && !self.others_play(id, copy)
                });
                let own = stands.or_else(|| {
                    copies().find(|(_, copy)| copy.owes(one) && copy.only_holds(&everybody))
                });
                if let Some(number) = own.map(|(&number, _)| number) {
                    self.copies.get_mut(&number).unwrap().claims.insert(id);
                }
            }
        }
        self.parties.get_mut(&id).unwrap().push(one);
    }

    fn leaves(&mut self, one: i32) {
        let Some(id) = self.party(one) else {
            return;
        };
        self.parties
            .get_mut(&id)
            .unwrap()
            .retain(|&member| member != one);
        if let Some(run) = self.runs.get_mut(&id) {
            run.2.remove(&one);
        }
        let left = self.parties[&id].len();
        if left == 0 || left == 1 && !self.runs.contains_key(&id) {
            self.disbands(id);
        } else {
            self.leads_on(id);
        }
    }

    fn disbands(&mut self, id: u64) {
        self.lets_go(id, None);
        self.runs.remove(&id);
        self.parties.remove(&id);
    }

    /// The first member who is there leads.
    fn leads_on(&mut self, id: u64) {
        let members = self.parties.get_mut(&id).unwrap();
        if let Some(at) = members.iter().position(|one| !self.offline.contains(one)) {
            let leader = members.remove(at);
            members.insert(0, leader);
        }
    }

    fn resets(&mut self, asker: Asker) -> Reset {
        let (who, own): (Vec<i32>, Vec<u64>) = match asker {
            Asker::Player(one) => {
                let party = self.party(one);
                let own = self.copies.iter().filter(|(_, copy)| {
                    let shared = party.is_some_and(|id| copy.claims.contains(&id));
                    copy.rights.contains(&one) && !shared
                });
                (vec![one], own.map(|(&number, _)| number).collect())
            }
            Asker::Party(id) => {
                let own = self
                    .copies
                    .iter()
                    .filter(|(_, copy)| copy.claims.contains(&id));
                let own = own.map(|(&number, _)| number).collect();
                (self.parties[&id].clone(), own)
            }
        };
        if own.is_empty() {
            return Reset::Nothing;
        }
        if own
            .iter()
            .any(|copy| who.iter().any(|&one| self.copies[copy].holds(one)))
        {
            return Reset::Occupied;
        }
        for number in own {
            let copy = self.copies.get_mut(&number).unwrap();
            if let Asker::Party(id) = asker {
                copy.claims.remove(&id);
            }
            for one in who.iter().filter(|one| !self.offline.contains(one)) {
                copy.done_with(*one);
            }
        }
        Reset::Done
    }

    fn gives_up(&mut self, one: i32, dungeon: i32) {
        for copy in self
            .copies
            .values_mut()
            .filter(|copy| copy.dungeon == dungeon)
        {
            if copy.holds(one) {
                copy.given_up.insert(one);
            } else {
                copy.done_with(one);
            }
        }
    }

    fn quest_goes_back(&mut self, one: i32, dungeon: i32) {
        for copy in self
            .copies
            .values_mut()
            .filter(|copy| copy.dungeon == dungeon)
        {
            if !copy.holds(one) {
                copy.arrived.remove(&one);
                if !copy.paid.contains(&one) {
                    copy.done_with(one);
                }
            }
        }
    }

    /// Five minutes go by, or `long` more than the half hour a dungeon is kept.
    fn waits(&mut self, long: bool) {
        for copy in self.copies.values_mut() {
            for one in std::mem::take(&mut copy.held) {
                if copy.given_up.contains(&one) {
                    copy.done_with(one);
                }
            }
        }
        let gone: Vec<u64> = self
            .runs
            .iter()
            .filter(|(_, run)| run.2.is_empty())
            .map(|(&id, _)| id)
            .collect();
        let alone = |id: &u64, model: &Self| {
            let members = &model.parties[id];
            members.iter().all(|one| model.offline.contains(one))
        };
        let deserted: Vec<u64> = self
            .parties
            .keys()
            .copied()
            .filter(|id| alone(id, self))
            .collect();
        self.ends(long);
        for id in deserted {
            self.disbands(id);
        }
        for id in gone {
            if self.runs.remove(&id).is_some() && self.parties[&id].len() == 1 {
                self.disbands(id);
            }
        }
    }

    fn ends(&mut self, long: bool) {
        self.copies.retain(|_, copy| {
            let empty = copy.inside.is_empty() && copy.held.is_empty();
            let wanted = !copy.claims.is_empty() || !copy.rights.is_empty();
            !empty || wanted && !long && copy.dungeon != SHORT
        });
    }
}

/// A dungeon for parties that ends with the last step out of it.
const SHORT: i32 = 9_047;

/// Players who join, leave, kick, disband, enter, pay, reset, lose the connection, run a matched
/// dungeon and give up quests in any order come into the copies that the model tells, and into no
/// others.
#[test]
fn the_rule_holds_whatever_happens() {
    for seed in 0..5_000_u64 {
        play(seed);
    }
}

fn play(seed: u64) {
    const PLAYERS: u64 = 5;
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut roll = |most: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) % most
    };
    let mut all = Directory::default();
    let mut model = Model::default();
    let mut log = Vec::new();
    // Who has bought a run in which copy, and with which party.
    let mut bought: BTreeMap<(i32, i32), (u64, u64)> = BTreeMap::new();
    for _ in 0..80 {
        let standing: Vec<_> = model
            .at
            .iter()
            .filter(|(one, (_, copy))| !model.offline.contains(one) && model.may(**one, *copy))
            .map(|(&one, &at)| (one, at, model.party(one)))
            .collect();
        let (one, other) = (1 + roll(PLAYERS) as i32, 1 + roll(PLAYERS) as i32);
        let action = roll(22);
        log.push((action, one, other));
        let last =
            |log: &[(u64, i32, i32)]| format!("{seed}: {:?}", &log[log.len().saturating_sub(14)..]);
        let there = !model.offline.contains(&one);
        let party = model.party(one);
        match action {
            0..=5 if there => {
                let mut zone = [PARTY, PARTY, SHORT, PRIVATE, FIELD][roll(5) as usize];
                // The way of the visit: a stranger comes out instead of moving about.
                if let Some(&(at, copy)) = model.at.get(&one)
                    && at == zone
                    && !model.may(one, copy)
                {
                    zone = FIELD;
                }
                let told = (zone != FIELD).then(|| model.comes_into(one, zone));
                let owed = model.owed(one, zone);
                let copy = go(&mut all, one, zone);
                match told {
                    None => assert_eq!(copy, None),
                    Some(Some(number)) => {
                        assert_eq!(copy.unwrap().number, number, "{}", last(&log));
                    }
                    Some(None) => {
                        let copy = copy.unwrap();
                        assert_eq!(copy.number, all.copies.last, "{}: a new one", last(&log));
                    }
                }
                let stays =
                    |copy: &CopyId| model.at.get(&one).is_some_and(|at| at.1 == copy.number);
                if let (Some(id), Some(copy)) = (party, copy.filter(|copy| !stays(copy)))
                    && let Some(told) = model.copies.get(&copy.number)
                {
                    let paid = told.paid.contains(&one);
                    let alone = !model.others_play(id, told);
                    assert!(paid || alone, "{}: strangers", last(&log));
                }
                // Said without the rule: what somebody has bought with its party is there for it.
                if let (Some(id), Some(&(number, with))) = (party, bought.get(&(one, zone)))
                    && with == id
                    && !model.runs.contains_key(&id)
                {
                    let same = copy.map(|copy| copy.number);
                    assert_eq!(same, Some(number), "{}: pays twice", last(&log));
                }
                // Nor does anybody pay again for having changed the party.
                if !owed.is_empty() {
                    let same = copy.is_some_and(|copy| owed.contains(&copy.number));
                    assert!(same, "{}: pays again", last(&log));
                }
                model.goes(one, zone, copy.map(|copy| copy.number), true);
                if roll(6) > 0 {
                    if zone != FIELD {
                        all.note_entry(one, zone);
                    }
                    model.arrives(one);
                    let paid = copy.filter(|copy| model.paid.contains(&(one, copy.number)));
                    if let Some(copy) = paid {
                        all.note_paid(one, copy.number, false);
                        if model.cleared.contains(&(one, copy.number)) {
                            all.note_cleared(one, copy.number);
                        }
                    }
                }
            }
            6 | 7 if there => {
                if let Some(&(_, copy)) = model.at.get(&one)
                    && model.may(one, copy)
                {
                    all.note_paid(one, copy, true);
                    model.pays(one, copy);
                }
            }
            21 if there => {
                if let Some(&(_, copy)) = model.at.get(&one)
                    && model.may(one, copy)
                    && model.paid.contains(&(one, copy))
                {
                    all.note_cleared(one, copy);
                    model.clears(one, copy);
                }
            }
            8 | 9 if one != other && there && !model.offline.contains(&other) => {
                match (party, model.party(other)) {
                    (None, None) => {
                        make_party(&mut all, &[one, other]);
                        model.forms(all.group(one).unwrap(), &[one, other]);
                    }
                    (Some(id), None) if !model.runs.contains_key(&id) => {
                        all.join_party(id, other);
                        all.groups.get_mut(&id).unwrap().push(player(other).0);
                        model.joins(id, other);
                    }
                    _ => {}
                }
            }
            10 => {
                all.forget(one).unwrap();
                model.leaves(one);
            }
            11 => {
                if let Some(id) = party {
                    let target = *model.parties[&id].last().unwrap();
                    all.kick(id, target).unwrap();
                    model.leaves(target);
                }
            }
            12 => {
                if let Some(id) = party {
                    all.dissolve(id).unwrap();
                    model.disbands(id);
                }
            }
            13 if there => {
                let asker = match party.filter(|_| roll(2) == 0) {
                    Some(id) => Asker::Party(id),
                    None => Asker::Player(one),
                };
                let done = model.resets(asker);
                assert_eq!(all.reset_copies(asker), done, "{}", last(&log));
                if done == Reset::Done
                    && let Asker::Party(id) = asker
                {
                    bought.retain(|_, (_, with)| *with != id);
                }
            }
            // Leaves the world, and comes back.
            14 if there => {
                let lost = roll(3) > 0;
                let departure = if lost {
                    Departure::Lost
                } else {
                    Departure::Meant
                };
                all.leave_world(one, departure);
                model.steps_out(one, lost);
                model.offline.insert(one);
                if let Some(id) = party {
                    model.leads_on(id);
                }
            }
            14 | 15 if !there => {
                let left = model.at.remove(&one);
                let (zone, number) = left.unwrap_or((FIELD, 0));
                let arrived = match model.copies.get(&number) {
                    Some(copy) => copy.arrived.contains(&one),
                    None => party
                        .and_then(|id| model.runs.get(&id))
                        .is_some_and(|run| run.0 == number && run.1.contains(&one)),
                };
                let back = left.filter(|_| arrived && model.may(one, number));
                let copy = all.returns(one, zone);
                let told = back.map(|(_, number)| number);
                assert_eq!(copy.map(|copy| copy.number), told, "{}: back", last(&log));
                model.steps_out(one, false);
                model.offline.remove(&one);
                all.rejoin(player(one).0).unwrap();
                if let Some(id) = party {
                    model.leads_on(id);
                }
                if let Some((zone, number)) = back {
                    model.goes(one, zone, Some(number), false);
                    all.note_entry(one, zone);
                    model.arrives(one);
                    if model.paid.contains(&(one, number)) {
                        all.note_paid(one, number, false);
                        if model.cleared.contains(&(one, number)) {
                            all.note_cleared(one, number);
                        }
                    }
                }
            }
            // One alone begins a raid, never from inside a dungeon.
            19 if there && party.is_none() && !model.at.contains_key(&one) => {
                let (leader, _inbox, _work) = player(one);
                all.form_raid(&leader, false).unwrap();
                model.forms(all.group(one).unwrap(), &[one]);
            }
            // A whole party joins that of `one`, or `one` alone.
            20 if there => {
                let theirs = model.party(other).filter(|id| Some(*id) != party);
                let bound = |id: &u64| model.runs.contains_key(id) || all.raids.contains_key(id);
                let leads = party
                    .is_none_or(|id| model.parties[&id][0] == one && !model.runs.contains_key(&id));
                let Some(joining) = theirs.filter(|id| leads && !bound(id)) else {
                    continue;
                };
                let members = model.parties[&joining].clone();
                if model.offline.contains(&members[0]) {
                    continue;
                }
                merge(&mut all, one, members[0]);
                model.disbands(joining);
                match party {
                    Some(id) => members.iter().for_each(|&member| model.joins(id, member)),
                    None => {
                        let everybody = [&[one][..], &members].concat();
                        model.forms(all.group(one).unwrap(), &everybody);
                    }
                }
            }
            15 | 16 if there => {
                let dungeon = [PARTY, SHORT, PRIVATE][roll(3) as usize];
                if roll(2) == 0 {
                    all.give_up(one, &[dungeon]);
                    model.gives_up(one, dungeon);
                } else {
                    all.forget_visits(one, &[dungeon]);
                    model.quest_goes_back(one, dungeon);
                }
            }
            17 => {
                // The window looks for no raids.
                if let Some(id) = party
                    && !model.runs.contains_key(&id)
                    && !all.raids.contains_key(&id)
                    && model.parties[&id]
                        .iter()
                        .all(|one| !model.offline.contains(one))
                {
                    let members = model.parties[&id].iter();
                    let members =
                        members.map(|&id| (player(id), tera_datacenter::MatchRole::Damage));
                    let (kept, members): (Vec<_>, Vec<_>) = members
                        .map(|((one, frames, work), role)| ((frames, work), (one, role)))
                        .unzip();
                    let content = super::super::Content {
                        dungeon: PARTY,
                        free_roles: false,
                    };
                    assert!(all.start_run(members, content, 5).unwrap());
                    drop(kept);
                    model
                        .runs
                        .insert(id, (all.copies.last, BTreeSet::new(), BTreeSet::new()));
                }
            }
            18 if roll(3) == 0 => {
                let long = roll(2) == 0;
                let time = if long { HALF_AN_HOUR } else { hold_time() };
                all.end_runs(Instant::now() + time + Duration::from_secs(1))
                    .unwrap();
                model.waits(long);
            }
            _ => {}
        }
        model.ends(false);
        all.end_copies(Instant::now());
        all.take_ended_copies(|_| false);
        let known: Vec<u64> = all.copies.all.iter().map(|copy| copy.id.number).collect();
        let told: Vec<u64> = model.copies.keys().copied().collect();
        assert_eq!(known, told, "{}: the copies there are", last(&log));
        // Said without the rule: nobody is sent out because of what somebody else has done.
        for (other, (zone, number), with) in standing {
            let same = model.at.get(&other) == Some(&(zone, number)) && model.party(other) == with;
            if other != one && same && model.copies.contains_key(&number) {
                let copy = CopyId::new(number, all.copies.kind(zone).unwrap());
                let out = all.is_stranger(other, zone, copy);
                assert!(!out, "{}: {other} is sent out", last(&log));
            }
        }
        bought.retain(|(one, _), (number, _)| {
            let copy = model.copies.get(number);
            copy.is_some_and(|copy| copy.paid.contains(one))
        });
        for (&number, copy) in &model.copies {
            for &one in &copy.paid {
                if let Some(id) = model.party(one).filter(|id| copy.claims.contains(id)) {
                    bought.insert((one, copy.dungeon), (number, id));
                }
            }
        }
        for (&one, &(zone, number)) in &model.at {
            let kind = if model.copies.contains_key(&number) {
                all.copies.kind(zone).unwrap()
            } else {
                CopyKind::Matched
            };
            let out = all.is_stranger(one, zone, CopyId::new(number, kind));
            assert_eq!(
                out,
                !model.may(one, number),
                "{}: {one} in {number}",
                last(&log)
            );
        }
    }
}
