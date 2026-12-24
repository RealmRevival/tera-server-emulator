// SPDX-License-Identifier: AGPL-3.0-only
//! When a shared dungeon starts over, and who may be in it (all of it emulator choices).
//!
//! There is one copy of a dungeon for everybody, so a finished one must not stay finished. It
//! starts over once nobody was in it for a while. After its clear it also closes when nobody has
//! fought in it for some minutes, at the latest some time after the clear, unless one of the
//! NPCs whose death clears it is alive: whoever is still inside has to leave, and the dungeon
//! starts over. An idle or dead player therefore keeps nobody out.
//!
//! Nobody new is let into a cleared dungeon: there would be nothing to do for the price of the
//! run. Those who were in it may go out and come back.
//!
//! The registry remembers who came in since the dungeon last started over. A player who logs in
//! inside and is not among them would stand in the middle of the new monsters, and begins
//! outside instead.

use tera_datacenter::QuestNpc;

use super::*;

/// How long nobody may be in a shared dungeon before it starts over, long enough to come back
/// after a lost connection.
const EMPTY_DUNGEON: Duration = Duration::from_secs(180);
/// How long nobody may have fought in a cleared dungeon before it closes.
const QUIET_DUNGEON: Duration = Duration::from_secs(300);
/// The longest it stays open after the clear, whatever is fought there.
const CLEARED_DUNGEON: Duration = Duration::from_secs(1_800);
/// How often those who are still inside a closed dungeon are sent out.
const SEND_OUT_AGAIN: Duration = Duration::from_secs(10);

/// What players read when a dungeon is cleared, and when they come back into it.
pub(crate) const CLOSES_SOON: &str =
    "This dungeon is cleared. It closes and starts over five minutes after the last fight.";

/// A cleared dungeon.
pub(super) struct Cleared {
    since: Instant,
    /// The last moment somebody fought.
    fought_at: Instant,
    sent_out_at: Option<Instant>,
}

/// Those in a shared dungeon, and how far it is.
#[derive(Default)]
pub(super) struct Visits {
    /// Who came in since it started over.
    known: HashSet<i32>,
    /// Since when nobody is inside.
    empty_since: Option<Instant>,
    /// Kills of the NPCs that clear it.
    kills: HashMap<QuestNpc, u32>,
    /// The clear happened, and the tick has not noted its time yet.
    just_cleared: bool,
    cleared: Option<Cleared>,
}

/// What a player finds who comes into a dungeon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Admission {
    /// It never starts over by itself, and the store alone knows the player's run.
    Uncounted,
    /// A dungeon the player has not been in since it started over: another run.
    New,
    /// The one it was in before.
    Back,
    /// The one it was in before, which is cleared: its run goes on until the dungeon closes.
    BackToCleared,
    /// Others have cleared it. There is nothing left to do in it, and nobody else is let in.
    Closed,
}

impl NpcRegistry {
    /// Whether `space` starts over by itself: a dungeon with events that everybody shares.
    fn starts_over(&self, space: WorldSpace) -> bool {
        let events = self.catalog.as_ref().map(|it| it.combat.dungeon_events());
        matches!(space, WorldSpace::Shared(_))
            && events.is_some_and(|events| events.has_zone(space.zone_id()))
    }

    /// What the player would find who came into `space` now.
    pub(crate) fn admission(&self, space: WorldSpace, char_id: i32) -> Admission {
        if !self.starts_over(space) {
            return Admission::Uncounted;
        }
        let visits = self.events.visits.get(&space);
        let known = visits.is_some_and(|visits| visits.known.contains(&char_id));
        let cleared = visits.is_some_and(|visits| visits.just_cleared || visits.cleared.is_some());
        match (known, cleared) {
            (false, false) => Admission::New,
            (true, false) => Admission::Back,
            (true, true) => Admission::BackToCleared,
            (false, true) => Admission::Closed,
        }
    }

    /// Whether `space` is a copy the player has been in and that has not started over since: its
    /// script has run as far as the player's quests say.
    pub(crate) fn keeps(&self, space: WorldSpace, char_id: i32) -> bool {
        match space {
            WorldSpace::Shared(_) => matches!(
                self.admission(space, char_id),
                Admission::Back | Admission::BackToCleared | Admission::Uncounted
            ),
            WorldSpace::Solo(..) | WorldSpace::Party(..) => {
                self.initialized_spaces.contains(&space)
            }
        }
    }

    /// How long until a cleared `space` starts over, if nobody fights in it any more.
    pub(crate) fn starts_over_in(&self, space: WorldSpace, now: Instant) -> Option<Duration> {
        let visits = self.events.visits.get(&space)?;
        let empty = visits.empty_since.map(|since| since + EMPTY_DUNGEON);
        let closes = visits.cleared.as_ref().map(|cleared| {
            if cleared.sent_out_at.is_some() {
                now
            } else {
                (cleared.fought_at + QUIET_DUNGEON).min(cleared.since + CLEARED_DUNGEON)
            }
        });
        let over = [empty, closes].into_iter().flatten().min()?;
        Some(over.saturating_duration_since(now))
    }

    /// Lets the player into `space`, unless it is closed.
    pub(crate) fn admit(&mut self, space: WorldSpace, char_id: i32) -> Admission {
        let admission = self.admission(space, char_id);
        if admission == Admission::New {
            let visits = self.events.visits.entry(space).or_default();
            visits.known.insert(char_id);
        }
        admission
    }

    /// Whether the player who logs in inside `space` has been there before it last started over,
    /// so that it does not belong where it stands.
    pub(crate) fn is_stranded(&self, space: WorldSpace, char_id: i32) -> bool {
        let visits = self.events.visits.get(&space);
        self.starts_over(space) && !visits.is_some_and(|visits| visits.known.contains(&char_id))
    }

    /// Counts the death of an NPC towards the clear of its dungeon.
    pub(in crate::game::npcs) fn note_clear(&mut self, space: WorldSpace, npc: QuestNpc) {
        let zone = space.zone_id();
        let Some(clear) = tera_assets::dungeon_clear(zone, npc.hunting_zone_id, npc.template_id)
        else {
            return;
        };
        let starts_over = self.starts_over(space);
        let visits = self.events.visits.entry(space).or_default();
        let kills = visits.kills.entry(npc).or_default();
        *kills += 1;
        let cleared = *kills >= clear.kill_count;
        visits.just_cleared |= starts_over && cleared;
        // It does not come back by itself either, or it would start another fight, and the
        // dungeon would never close. A place that everybody shares and that never starts over
        // would lose it for good.
        let renewed = starts_over || !matches!(space, WorldSpace::Shared(_));
        if cleared && renewed {
            let there = self.npcs.within_mut(space);
            for dead in there.filter(|one| !one.alive && one.template.key == npc) {
                dead.respawn_at = None;
            }
        }
    }

    /// Whether the NPC has died as often as the clear of its dungeon asks. No spawn step brings
    /// it back then: where a party can pass a boss whose death brings the next one, it would
    /// meet that one twice, with a second loot.
    pub(super) fn is_spent(&self, space: WorldSpace, npc: QuestNpc) -> bool {
        let zone = space.zone_id();
        let visits = self.events.visits.get(&space);
        let kills = visits.and_then(|visits| visits.kills.get(&npc));
        kills.is_some_and(|&kills| {
            tera_assets::dungeon_clear(zone, npc.hunting_zone_id, npc.template_id)
                .is_some_and(|clear| kills >= clear.kill_count)
        })
    }

    /// Closes cleared dungeons and starts those over that nobody is in any more: their events,
    /// doors and NPCs are as on the first visit when the next player comes.
    pub(super) fn run_visits(&mut self, online: &Online, now: Instant) {
        let mut over = HashSet::new();
        let shared = self.initialized_spaces.iter().copied();
        let spaces: Vec<WorldSpace> = shared.filter(|space| self.starts_over(*space)).collect();
        for space in spaces {
            let inside: Vec<_> = online.players.within(space).collect();
            let visits = self.events.visits.entry(space).or_default();
            if inside.is_empty() {
                let since = *visits.empty_since.get_or_insert(now);
                let sent_out = visits
                    .cleared
                    .as_ref()
                    .is_some_and(|it| it.sent_out_at.is_some());
                if sent_out || now >= since + EMPTY_DUNGEON {
                    over.insert(space);
                }
                continue;
            }
            visits.empty_since = None;
            if std::mem::take(&mut visits.just_cleared) {
                visits.cleared = Some(Cleared {
                    since: now,
                    fought_at: now,
                    sent_out_at: None,
                });
                if let Ok(frame) = crate::social::system_chat_frame(CLOSES_SOON) {
                    broadcast_space(online, space, &frame);
                }
            }
            let Some(cleared) = &mut visits.cleared else {
                continue;
            };
            let mut there = self.npcs.within(space).filter(|npc| npc.alive);
            if there.clone().any(SpawnedNpc::is_embattled) {
                cleared.fought_at = now;
            }
            let boss_left = there.any(|npc| {
                let key = npc.template.key;
                let zone = space.zone_id();
                tera_assets::dungeon_clear(zone, key.hunting_zone_id, key.template_id).is_some()
            });
            let closes =
                now >= cleared.fought_at + QUIET_DUNGEON || now >= cleared.since + CLEARED_DUNGEON;
            let again = cleared
                .sent_out_at
                .is_none_or(|at| now >= at + SEND_OUT_AGAIN);
            if boss_left || !closes || !again {
                continue;
            }
            cleared.sent_out_at = Some(now);
            for player in inside {
                let closed = WorkEvent::DungeonClosed(player.zone);
                let _ = player.work_mailbox.try_send(closed);
            }
        }
        if !over.is_empty() {
            self.forget_spaces(|space| over.contains(&space));
        }
    }
}

#[cfg(test)]
mod tests;
