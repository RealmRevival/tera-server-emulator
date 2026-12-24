// SPDX-License-Identifier: AGPL-3.0-only
//! What events leave standing in a dungeon: the goals on the map with the trail that leads there,
//! named scenes of the map (fans, floors, fog), its background, and the poses and bodies of
//! NPCs. Each is told once. Players who come later get what is there then, and an NPC that
//! appears later its pose.

use std::collections::{BTreeMap, BTreeSet};

use tera_datacenter::{EventGoal, EventNpcBody, EventNpcPose, EventScene};

use super::*;

/// Poses and bodies of one kind of NPC.
#[derive(Clone, Default)]
struct Figure {
    pose: Option<(String, String)>,
    body: Option<u32>,
    /// Who has been told, by player and NPC.
    told: HashSet<(i32, u64)>,
}

#[derive(Default)]
pub(super) struct Scenery {
    goals: BTreeMap<u32, EventGoal>,
    scenes: BTreeSet<String>,
    /// Scenes of this dungeon add up instead of replacing each other.
    overlap: bool,
    background: Option<u32>,
    /// By the scripts they belong to and by kind.
    figures: HashMap<(Layer, EventNpc), Figure>,
    /// Who knows all but the figures.
    told: HashSet<i32>,
}

fn goal_frame(space: WorldSpace, goal: &EventGoal) -> Option<Vec<u8>> {
    S_DUNGEON_GUIDE_ON {
        Id: goal.id,
        HuntingZoneId: i32::from(goal.text.hunting_zone_id),
        TemplateId: goal.text.template_id as i32,
        ZoneId: space.zone_id(),
        X: goal.x,
        Y: goal.y,
        Z: goal.z,
    }
    .encode()
    .ok()
}

fn scene_frame<'a>(names: impl Iterator<Item = &'a String>, overlap: bool) -> Option<Vec<u8>> {
    let scenes = names.map(|name| DungeonConsoleEvent { Name: name.clone() });
    S_DUNGEON_CONSOLE_EVENT {
        Events: scenes.collect(),
        Overlap: overlap,
    }
    .encode()
    .ok()
}

impl Scenery {
    pub(super) fn forget_figures(&mut self, gone: impl Fn(Layer) -> bool) {
        self.figures.retain(|(layer, _), _| !gone(*layer));
    }

    /// Everything but the figures, for somebody who has just come.
    fn frames(&self, space: WorldSpace) -> Vec<Vec<u8>> {
        let goals = self.goals.values().map(|goal| goal_frame(space, goal));
        let scenes = (!self.scenes.is_empty())
            .then(|| scene_frame(self.scenes.iter(), self.overlap))
            .flatten();
        let background = self
            .background
            .map(|group| S_DUNGEON_VISIBLE_BG { Group: group });
        let background = background.and_then(|frame| frame.encode().ok());
        goals.flatten().chain(scenes).chain(background).collect()
    }
}

impl NpcRegistry {
    fn scenery(&mut self, space: WorldSpace) -> &mut Scenery {
        self.events.scenery.entry(space).or_default()
    }

    /// Tells those who know the state so far; the others get all of it with the next tick.
    fn tell_scenery(&mut self, online: &Online, space: WorldSpace, frame: Option<Vec<u8>>) {
        let Some(frame) = frame else {
            return;
        };
        self.scenery(space).told.retain(|id| {
            let player = online.players.get(id);
            player.is_none_or(|player| player.mailbox.try_send(frame.clone()).is_ok())
        });
    }

    pub(super) fn set_goal(&mut self, online: &Online, space: WorldSpace, goal: &EventGoal) {
        self.scenery(space).goals.insert(goal.id, *goal);
        self.tell_scenery(online, space, goal_frame(space, goal));
    }

    pub(super) fn end_goal(&mut self, online: &Online, space: WorldSpace, id: u32) {
        if self.scenery(space).goals.remove(&id).is_some() {
            let frame = S_DUNGEON_GUIDE_OFF { Id: id }.encode().ok();
            self.tell_scenery(online, space, frame);
        }
    }

    /// Switching a scene off only lets it play again: the client has no way back.
    pub(super) fn set_scene(&mut self, online: &Online, space: WorldSpace, scene: &EventScene) {
        let scenery = self.scenery(space);
        scenery.overlap = scene.overlap;
        if !scene.on {
            scenery.scenes.remove(&scene.name);
        } else if scenery.scenes.insert(scene.name.clone()) {
            let frame = scene_frame(std::iter::once(&scene.name), scene.overlap);
            self.tell_scenery(online, space, frame);
        }
    }

    pub(super) fn set_background(&mut self, online: &Online, space: WorldSpace, group: u32) {
        self.scenery(space).background = Some(group);
        let frame = S_DUNGEON_VISIBLE_BG { Group: group }.encode().ok();
        self.tell_scenery(online, space, frame);
    }

    pub(super) fn set_pose(&mut self, layer: Layer, pose: &EventNpcPose) {
        let figure = self
            .scenery(layer.space)
            .figures
            .entry((layer, pose.npc))
            .or_default();
        figure.pose = Some((pose.idle.clone(), pose.run.clone()));
        figure.told.clear();
    }

    pub(super) fn set_body(&mut self, layer: Layer, body: &EventNpcBody) {
        let figure = self
            .scenery(layer.space)
            .figures
            .entry((layer, body.npc))
            .or_default();
        figure.body = Some(body.cylinder);
        figure.told.clear();
    }

    /// Tells whoever has come, and shows the figures to those who see the NPCs. Who has gone
    /// loses the goals, which the client would keep.
    pub(super) fn show_scenery(&mut self, online: &Online) {
        let mut all = std::mem::take(&mut self.events.scenery);
        for (&space, scenery) in &mut all {
            let gone = |id: &i32| {
                let player = online.players.get(id);
                !player.is_some_and(|player| space.contains_player(player))
            };
            for id in scenery.told.extract_if(|id| gone(id)) {
                for &goal in scenery.goals.keys() {
                    if let Some(player) = online.players.get(&id)
                        && let Ok(frame) = (S_DUNGEON_GUIDE_OFF { Id: goal }).encode()
                    {
                        let _ = player.mailbox.try_send(frame);
                    }
                }
            }
            for player in online.players.within(space) {
                if scenery.told.contains(&player.id) {
                    continue;
                }
                let mut frames = scenery.frames(space).into_iter();
                if frames.all(|frame| player.mailbox.try_send(frame).is_ok()) {
                    scenery.told.insert(player.id);
                }
            }
            for (&(layer, kind), figure) in &mut scenery.figures {
                self.show_figure(online, layer, kind, figure);
            }
        }
        self.events.scenery = all;
    }

    fn show_figure(&self, online: &Online, layer: Layer, kind: EventNpc, figure: &mut Figure) {
        let npcs = self
            .npcs
            .within(layer.space)
            .filter(|npc| npc.matches(layer, kind));
        let npcs: Vec<u64> = npcs.map(|npc| npc.game_id).collect();
        figure.told.retain(|(player, npc)| {
            let player = online.players.get(player);
            player.is_some_and(|player| player.visible_npcs.contains(npc))
        });
        let zone = i32::from(kind.hunting_zone_id);
        let template = kind.template_id as i32;
        let pose = figure.pose.as_ref().and_then(|(idle, run)| {
            let pose = DungeonNpcAnimation {
                Idle: idle.clone(),
                Run: run.clone(),
                HuntingZoneId: zone,
                TemplateId: template,
            };
            let frame = S_DUNGEON_CHANGE_NPC_ANIM { Npcs: vec![pose] };
            frame.encode().ok()
        });
        let body = figure.body.and_then(|cylinder| {
            let body = DungeonNpcCylinder {
                HuntingZoneId: zone,
                TemplateId: template,
                Cylinder: cylinder as i32,
            };
            let frame = S_DUNGEON_CHANGE_NPC_CYLINDER { Npcs: vec![body] };
            frame.encode().ok()
        });
        for npc in npcs {
            for player in online.players.within(layer.space) {
                if player.visible_npcs.contains(&npc) && figure.told.insert((player.id, npc)) {
                    for frame in pose.iter().chain(&body) {
                        let _ = player.mailbox.try_send(frame.clone());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
