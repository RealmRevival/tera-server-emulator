// SPDX-License-Identifier: AGPL-3.0-only
//! A player who is staggered or knocked down: its action ends, and nothing new starts until the
//! reaction is over or the player gets up.

use super::*;
use crate::{
    game::reactions::{CUT_BY_REACTION, Reaction},
    online::PlayerAction,
};

/// `S_ACTION_END` types.
const ENDED: u32 = 0;
/// The player moved to get up.
const GOT_UP: u32 = 7;
/// A skill took the place of the reaction: one that gets the player up, or any other.
const STOOD_UP_BY_SKILL: u32 = 5;
const CUT_BY_SKILL: u32 = 6;
/// The skill of an ally ended the reaction.
const ENDED_BY_ALLY: u32 = 8;

impl Visit {
    /// Starts `active` and tells other actors, whose hits may interrupt it.
    pub(super) fn begin_action(&mut self, active: ActiveSkill, gets_up: bool) {
        let action = PlayerAction {
            damage_rate: self.damage_while_casting(skill_template(active.skill_id)),
            skill_id: active.skill_id,
            action_id: active.action_id,
            started: active.started_at,
            speed: active.speed,
            gets_up,
            motion: active.motion.clone(),
        };
        self.combat.active_skill = Some(active);
        self.publish_action(Some(action));
    }

    /// Puts the character at `place`, from where its running skill does not carry it further.
    pub(super) fn set_down_at(&mut self, place: [f32; 3], heading: i16) {
        if let Some(active) = self.combat.active_skill.as_mut() {
            active.motion = Default::default();
            for stage in &mut active.stage_moves {
                stage.dest = Some(place);
            }
        }
        self.publish_motion();
        self.set_action_position(place, heading);
        self.moved_by_server();
    }

    /// Somebody has drawn the character to `place`.
    pub(crate) fn dragged(&mut self, place: [f32; 3]) {
        if self.vitals().hp > 0 {
            self.set_down_at(place, self.heading());
        }
    }

    /// Takes the running action away.
    pub(super) fn take_action(&mut self) -> Option<ActiveSkill> {
        let taken = self.combat.active_skill.take()?;
        self.combat.debts_changed = true;
        self.publish_action(None);
        Some(taken)
    }

    fn publish_action(&self, action: Option<PlayerAction>) {
        if let Some(player) = self.online().lock().players.get_mut(&self.character().Id) {
            player.action = action;
        }
    }

    /// Tells other actors of a change to the way of the running action.
    pub(super) fn publish_motion(&self) {
        let Some(active) = self.combat.active_skill.as_ref() else {
            return;
        };
        if let Some(player) = self.online().lock().players.get_mut(&self.character().Id)
            && let Some(action) = player.action.as_mut()
            && action.action_id == active.action_id
        {
            action.motion = active.motion.clone();
        }
    }

    /// A reaction whose [`WorkEvent::Reacted`](crate::online::WorkEvent::Reacted) found the
    /// mailbox full. The hit sends the event before anyone else can see the reaction, so an
    /// empty mailbox means that it was lost.
    pub(crate) fn missed_reaction(&self) -> bool {
        self.untold_reaction() && !self.has_work()
    }

    /// A reaction whose event is still among the waiting ones. The hit has ended the running
    /// skill, so nothing of that may go on before the session takes the event up.
    pub(super) fn reaction_waits(&self) -> bool {
        self.entered() && self.untold_reaction() && self.has_work()
    }

    fn untold_reaction(&self) -> bool {
        self.reacting()
            .is_some_and(|it| self.combat.reaction_ends != Some(it.ends))
    }

    /// The stagger or knockdown under way.
    pub(crate) fn reacting(&self) -> Option<Reaction> {
        self.online()
            .lock()
            .players
            .get(&self.character().Id)
            .and_then(|player| player.reacting(Instant::now()).copied())
    }

    /// Whether the player may start `skill` now: during a reaction only one that gets it up from
    /// a knockdown, or one that works while reacting.
    pub(super) fn may_start(&self, skill: Option<&tera_datacenter::PlayerSkill>) -> bool {
        let gets_up = skill.is_some_and(|skill| skill.gets_up);
        match self.reacting() {
            Some(reaction) => {
                (gets_up && reaction.knockdown) || skill.is_some_and(|skill| skill.while_reacting)
            }
            None => !gets_up,
        }
    }
}

/// A hit staggered the player or threw it down: what it was doing is over. Does nothing for a
/// reaction the session knows already.
pub fn reacted(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(reaction) = visit.reacting() else {
        return Ok(Vec::new());
    };
    let ends = Some(reaction.ends);
    if visit.combat.reaction_ends == ends {
        return Ok(Vec::new());
    }
    visit.combat.reaction_ends = ends;
    let now = tokio::time::Instant::now();
    visit.combat.last_combat_at = Some(now);
    let mut frames = Vec::new();
    // The hit has ended the action it saw; one that began meanwhile ends here.
    let seen = visit.published_action().is_none();
    if !seen {
        follow(visit, now);
    }
    // The hit found the player on the way of its skill, and reports of the reaction may have
    // moved it since.
    let place = visit.published_place();
    visit.set_action_position(place, reaction.heading);
    // What carries the player from now on is no run.
    visit.moved_by_server();
    if visit.mount_id != 0 {
        frames.extend(visit.set_mount(0, 0)?);
    }
    if let Some(active) = visit.take_action() {
        visit.set_skill_hit_invincibility(None);
        visit.set_block_stance(None);
        visit.combat.cut_hits(active.action_id, now);
        if !seen {
            frames.push(action_end(
                visit,
                (active.skill_id, active.action_id),
                CUT_BY_REACTION,
            )?);
        }
        frames.extend(visit.skill_ended(skill_template(active.skill_id))?);
    }
    frames.extend(visit.end_by_reaction(reaction.kind() as i32)?);
    frames.extend(visit.reaction_started(&reaction)?);
    Ok(frames)
}

/// Ends the reaction under way, or one that has just run out, with `end_type`.
fn end_reaction(visit: &mut Visit, end_type: u32) -> io::Result<Vec<Vec<u8>>> {
    visit.combat.reaction_ends = None;
    // One that ran out stays for the client's last position reports.
    let Some(reaction) = visit.last_reaction(end_type != ENDED) else {
        return Ok(Vec::new());
    };
    if end_type == ENDED
        && visit.vitals().hp > 0
        && let Some(end) = reaction.unreported_end(visit.published_place())
    {
        visit.set_action_position(end, visit.heading());
    }
    visit.moved_by_server();
    let frame = action_end(visit, (reaction.skill_id, reaction.id), end_type)?;
    Ok(vec![frame])
}

/// Ends a reaction that has run out, and catches up on one the session was not told of.
pub(super) fn tick(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if visit.missed_reaction() {
        return reacted(visit);
    }
    let now = tokio::time::Instant::now();
    if visit.combat.reaction_ends.is_none_or(|ends| now < ends) {
        return Ok(Vec::new());
    }
    // A newer reaction may have taken its place.
    if visit.reacting().is_some() {
        return reacted(visit);
    }
    end_reaction(visit, ENDED)
}

/// A skill that may start during a reaction takes its place.
pub(super) fn replaced_by_skill(visit: &mut Visit, gets_up: bool) -> io::Result<Vec<Vec<u8>>> {
    if visit.reacting().is_none() {
        return Ok(Vec::new());
    }
    let end_type = if gets_up {
        STOOD_UP_BY_SKILL
    } else {
        CUT_BY_SKILL
    };
    end_reaction(visit, end_type)
}

/// The skill of an ally ends the reaction, if there is one.
pub(super) fn ended_by_ally(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if visit.reacting().is_none() {
        return Ok(Vec::new());
    }
    end_reaction(visit, ENDED_BY_ALLY)
}

/// The player moves to get up, which works once it has lain on the ground for a moment.
pub(super) fn get_up(visit: &mut Visit) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(reaction) = visit.reacting() else {
        return Ok(None);
    };
    if !reaction.knockdown || Instant::now() < reaction.up_at {
        return Ok(Some(Vec::new()));
    }
    end_reaction(visit, GOT_UP).map(Some)
}

fn action_end(
    visit: &Visit,
    (skill_id, action_id): (u64, u32),
    end_type: u32,
) -> io::Result<Vec<u8>> {
    let (_, [x, y, z]) = visit.location();
    let end = S_ACTION_END {
        GameId: visit.game_id(),
        X: x,
        Y: y,
        Z: z,
        Heading: visit.heading(),
        TemplateId: visit.template_id(),
        SkillId: skill_id,
        Type: end_type,
        ActionId: action_id,
    }
    .encode()?;
    visit.broadcast_space_except(&end);
    Ok(end)
}
