// SPDX-License-Identifier: AGPL-3.0-only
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

#[test]
fn a_new_party_leaves_alone_who_plays_in_the_dungeon_of_its_leader() {
    let mut all = Directory::default();
    make_party(&mut all, &[1, 3]);
    let copy = go(&mut all, 1, PARTY).unwrap();
    go(&mut all, 3, PARTY);
    for id in [1, 3] {
        all.note_entry(id, PARTY);
        all.note_paid(id, copy.number);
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
        all.note_paid(1, copy.number);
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
        all.note_paid(id, copy.number);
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
    all.note_paid(1, ours.number);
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
    all.note_paid(2, ours.number);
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

    // Another vote does not hear an answer to this one.
    all.ask_dismiss(id).unwrap();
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

/// What one player has done, as the store and the session know it.
#[derive(Default)]
struct Life {
    /// Where it stands, and whether its map is loaded.
    at: Option<(i32, Option<CopyId>, bool)>,
    offline: bool,
}

/// Players who join, leave, kick, disband, enter, pay, reset, lose the connection and give up
/// quests in any order never break the rule of `copies.rs`.
#[test]
fn the_rule_holds_whatever_happens() {
    for seed in 0..400_u64 {
        play(seed);
    }
}

fn play(seed: u64) {
    /// Two dungeons for parties, one of which is not kept, and one for a single player.
    const PLACES: [i32; 5] = [PARTY, PARTY, 9_047, PRIVATE, FIELD];
    const PLAYERS: i32 = 5;
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut roll = |most: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % most
    };
    let mut all = Directory::default();
    let mut lives: HashMap<i32, Life> = (1..=PLAYERS).map(|id| (id, Life::default())).collect();
    // Who has paid in which copy, as the store knows it, and who has given up the quest of a dungeon
    // it stands in: its right ends with the step out.
    let mut paid: HashSet<(i32, u64)> = HashSet::new();
    let mut done: HashSet<(i32, u64)> = HashSet::new();
    // Who has lost the connection less than five minutes ago.
    let mut lost: HashSet<i32> = HashSet::new();
    let mut over: HashSet<CopyId> = HashSet::new();
    let mut log = Vec::new();
    for _ in 0..120 {
        let (one, other) = (1 + roll(5) as i32, 1 + roll(5) as i32);
        let action = roll(14);
        log.push((action, one, other));
        let offline = lives[&one].offline;
        let party = all.group(one);
        let inside = lives[&one].at.filter(|(zone, ..)| *zone != FIELD);
        match action {
            // Goes somewhere, and mostly arrives.
            0..=4 if !offline => {
                let mut zone = PLACES[roll(5) as usize];
                // The way of the visit: a stranger comes out instead of moving about.
                if let Some((at, Some(copy), _)) = inside
                    && at == zone
                    && all.is_stranger(one, zone, copy)
                {
                    zone = FIELD;
                }
                let fellow = |all: &Directory, id: i32| {
                    let there = lives[&id].at.is_some_and(|(at, ..)| at == zone);
                    id != one && !there && all.group(id).is_some() && all.group(id) == party
                };
                let fellow = (1..=PLAYERS).find(|&id| fellow(&all, id));
                let from = inside.filter(|(at, ..)| *at == zone);
                let copy = go(&mut all, one, zone);
                if let Some((_, before, _)) = from {
                    assert_eq!(copy, before, "stays where it is");
                } else if let (Some(copy), Some(fellow)) = (copy, fellow)
                    && copy.kind == CopyKind::Party
                {
                    let theirs = all.copy_of(fellow, zone).map(|(copy, _)| copy);
                    assert_eq!(theirs, Some(copy), "a party goes together");
                }
                assert!(copy.is_none_or(|copy| !over.contains(&copy)));
                // A move within the dungeon does not undo the arrival.
                let loaded = roll(5) > 0 || from.is_some_and(|(.., loaded)| loaded);
                if loaded {
                    arrive(&mut all, &paid, one, (zone, copy));
                }
                lives.get_mut(&one).unwrap().at = Some((zone, copy, loaded));
            }
            // Fights: whoever may be there pays once in this copy, before anything counts.
            5 | 6 if !offline => {
                if let Some((zone, Some(copy), true)) = inside
                    && !all.is_stranger(one, zone, copy)
                {
                    paid.insert((one, copy.number));
                    all.note_paid(one, copy.number);
                }
            }
            7 if one != other && !offline && !lives[&other].offline => {
                match (party, all.group(other)) {
                    (None, None) => make_party(&mut all, &[one, other]),
                    (Some(id), None) => {
                        all.join_party(id, other);
                        all.groups.get_mut(&id).unwrap().push(player(other).0);
                    }
                    _ => {}
                }
            }
            8 => all.forget(one).unwrap(),
            9 => {
                if let Some(id) = party {
                    let target = all.groups[&id].last().unwrap().id;
                    all.kick(id, target).unwrap();
                }
            }
            10 => {
                if let Some(id) = party {
                    all.dissolve(id).unwrap();
                }
            }
            11 if !offline => {
                let asker = match party.filter(|_| roll(2) == 0) {
                    Some(id) => Asker::Party(id),
                    None => Asker::Player(one),
                };
                let who: Vec<i32> = match asker {
                    Asker::Party(id) => all.groups[&id].iter().map(|one| one.id).collect(),
                    Asker::Player(one) => vec![one],
                };
                let rights = |all: &Directory| {
                    let copies = all.copies.all.iter();
                    let rights = copies
                        .flat_map(|copy| copy.rights.iter().map(move |&one| (one, copy.id.number)));
                    rights
                        .filter(|(one, _)| !who.contains(one))
                        .collect::<BTreeSet<_>>()
                };
                let others = rights(&all);
                all.reset_copies(asker);
                assert_eq!(rights(&all), others, "a reset takes away one's own rights");
            }
            // Loses the connection or logs out, and comes back.
            12 if !offline => {
                let departure = [Departure::Lost, Departure::Meant][roll(2) as usize];
                all.leave_world(one, departure);
                if departure == Departure::Lost {
                    lost.insert(one);
                }
                lives.get_mut(&one).unwrap().offline = true;
            }
            12 => {
                let (zone, before, _) = lives[&one].at.unwrap_or((FIELD, None, true));
                let back = all.returns(one, zone);
                assert!(back.is_none() || back == before);
                let waits = |copy: &CopyId| {
                    let run = (one, copy.number);
                    paid.contains(&run) && !done.contains(&run)
                };
                if let Some(copy) = before.filter(waits) {
                    let exists = all.exists(copy);
                    assert!(exists || !lost.contains(&one), "{seed} {log:?}: too early");
                    assert_eq!(back.is_some(), exists, "{seed} {log:?}: a paid run waits");
                }
                lost.remove(&one);
                let life = lives.get_mut(&one).unwrap();
                life.offline = false;
                life.at = back.map_or(Some((FIELD, None, true)), |_| life.at);
                if back.is_some() {
                    arrive(&mut all, &paid, one, (zone, back));
                }
                all.rejoin(player(one).0).unwrap();
            }
            13 if !offline => {
                let zone = PLACES[roll(4) as usize];
                all.give_up(one, &[zone]);
                if let Some((at, Some(copy), _)) = inside
                    && at == zone
                {
                    done.insert((one, copy.number));
                }
            }
            _ => {}
        }
        if roll(20) == 0 {
            all.end_runs(Instant::now() + hold_time()).unwrap();
            lost.clear();
        }
        over.extend(all.take_ended_copies(|_| false));
        check(&all, &lives, &paid, &over, seed, &log);
    }
}

/// The store knows on arrival whether the run in this copy is paid.
fn arrive(
    all: &mut Directory,
    paid: &HashSet<(i32, u64)>,
    one: i32,
    (zone, copy): (i32, Option<CopyId>),
) {
    all.note_entry(one, zone);
    if let Some(copy) = copy.filter(|copy| paid.contains(&(one, copy.number))) {
        all.note_paid(one, copy.number);
    }
}

/// The five points, and what follows from them.
fn check(
    all: &Directory,
    lives: &HashMap<i32, Life>,
    paid: &HashSet<(i32, u64)>,
    over: &HashSet<CopyId>,
    seed: u64,
    log: &[(u64, i32, i32)],
) {
    let last = &log[log.len().saturating_sub(12)..];
    for (&one, life) in lives {
        let Some((zone, Some(copy), loaded)) = life.at.filter(|_| !life.offline) else {
            continue;
        };
        assert!(
            !over.contains(&copy),
            "{seed} {last:?}: it ended around {one}"
        );
        if loaded && paid.contains(&(one, copy.number)) {
            let out = all.is_stranger(one, zone, copy);
            assert!(!out, "{seed} {last:?}: {one} has paid in {copy:?}");
        }
    }
    let mut parties = HashSet::new();
    for copy in &all.copies.all {
        let wanted = copy.party.is_some() || !copy.rights.is_empty() || !copy.is_empty();
        assert!(wanted, "{seed} {last:?}: {:?} is nobody's", copy.id);
        if let Some(party) = copy.party {
            assert!(all.groups.contains_key(&party), "{seed} {last:?}: no party");
            let first = parties.insert((party, copy.dungeon));
            assert!(first, "{seed} {last:?}: two copies of one dungeon");
        }
    }
    for one in lives.keys() {
        let mut dungeons = HashSet::new();
        let own = all
            .copies
            .all
            .iter()
            .filter(|copy| copy.rights.contains(one));
        // While it stands in one it has not paid, the older one is not yet given up.
        for copy in own.filter(|copy| !copy.holds(*one)) {
            let first = dungeons.insert(copy.dungeon);
            assert!(first, "{seed} {last:?}: {one} has two of {}", copy.dungeon);
        }
    }
}
