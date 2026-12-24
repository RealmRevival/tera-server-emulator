// SPDX-License-Identifier: AGPL-3.0-only

//! Guardian Legion missions (`FieldEvent`): scenes of the open world that start by a schedule and
//! give those who take part points. Their events and territories belong to them alone.

use serde::{Deserialize, Serialize};

use super::{DungeonEvent, DungeonEvents, EventNpc, EventTerritory, is_false};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldMission {
    /// The map (continent) and the number of the mission there, as in the client's `Field` sheet.
    pub zone_id: i32,
    pub id: i32,
    /// `FieldEvent@type` of the client: 0 on foot, 1 in flight.
    #[serde(default, skip_serializing_if = "is_none")]
    pub kind: i32,
    pub schedule: MissionSchedule,
    /// Where the button of the map leads.
    pub start: MissionPlace,
    /// The territory in which players take part.
    pub area: u32,
    pub min_level: i32,
    pub max_level: i32,
    /// How many take part at once, and below how many the map still leads there.
    pub members: u32,
    pub teleport_members: u32,
    /// How long it lasts, and how long the scene stays after that.
    pub lasts_s: u32,
    pub stays_s: u32,
    /// Ordinary monsters that leave its area while it runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clears: Vec<EventNpc>,
    /// Those of its scene that nobody can strike (`invincible`): flags, whirlwinds, helpers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub untouchable: Vec<EventNpc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<MissionPoint>,
    /// What the monster whose health is the progress carries, by the number of those who take
    /// part: the first for one, and the last for as many as there are and more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub balance: Vec<u32>,
    /// How much of what steps add to the progress counts, by the number of those who take part:
    /// each row holds from so many on. Without any it is all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pace: Vec<(u32, f64)>,
    /// What those get by mail who have enough points when it ends with the whole progress
    /// (`guardian_clear_rewards.tsv`).
    #[serde(default, skip_serializing_if = "is_no_reward")]
    pub clear_reward: u32,
    /// Where those who die in it get up, with all of their health.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revive: Option<MissionPlace>,
    pub events: Vec<DungeonEvent>,
    pub territories: Vec<EventTerritory>,
}

fn is_none(value: &i32) -> bool {
    *value == 0
}

/// When a mission starts. The missions of a `group` take turns: every `every_s` seconds the next
/// of its `places` has its turn, the first one `first_s` seconds after the server has started.
/// A turn whose place no mission has passes with nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionSchedule {
    pub group: u32,
    pub place: u32,
    pub places: u32,
    pub every_s: u32,
    pub first_s: u32,
}

impl MissionSchedule {
    /// How often the mission has started `uptime_s` seconds after the server has.
    pub fn starts(&self, uptime_s: u64) -> u64 {
        let first = u64::from(self.first_s) + u64::from(self.place) * u64::from(self.every_s);
        let round = u64::from(self.places.max(1)) * u64::from(self.every_s.max(1));
        uptime_s
            .checked_sub(first)
            .map_or(0, |since| since / round + 1)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionPlace {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub heading: i16,
}

/// A way to earn points while it is on: `points` for whoever gets `abnormality` from the scene,
/// `damage` points for each point of health a player takes from its monsters, or what the scene
/// gives in passing, times `interaction`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionPoint {
    pub id: u32,
    #[serde(default, skip_serializing_if = "is_no_abnormality")]
    pub abnormality: u32,
    #[serde(default, skip_serializing_if = "is_no_points")]
    pub points: i64,
    #[serde(default, skip_serializing_if = "is_no_rate")]
    pub damage: f64,
    #[serde(default, skip_serializing_if = "is_no_rate")]
    pub interaction: f64,
}

fn is_no_reward(value: &u32) -> bool {
    *value == 0
}

fn is_no_abnormality(value: &u32) -> bool {
    *value == 0
}

fn is_no_points(value: &i64) -> bool {
    *value == 0
}

fn is_no_rate(value: &f64) -> bool {
    *value == 0.0
}

/// The progress goes up by `by` until `npc` has lost all of its health, beside others whose health
/// counts already; 0 is all that is missing. Without an NPC, none of theirs counts from now on,
/// and other steps bring it up by `by` at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionHealth {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npc: Option<EventNpc>,
    #[serde(default, skip_serializing_if = "is_none")]
    pub by: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionPointToggle {
    pub id: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub on: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GuideChange {
    Add,
    Remove,
    Complete,
}

/// Lines of the client's guide window (`Guide/Task@id` of the mission).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionGuide {
    pub change: GuideChange,
    pub guides: Vec<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcSkillOrder {
    pub npc: EventNpc,
    pub skill: u32,
}

/// The NPCs lose `percent` of all their health, whoever has done it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcHealthLoss {
    pub npc: EventNpc,
    pub percent: f32,
}

/// The NPC at the place `by` of a territory lets go of one like that at `place`, beside itself:
/// `x` ahead, `y` to its right and `z` above. Both are counted from 0 in the order of the
/// territory's `npcs`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionBring {
    pub territory: u32,
    pub by: u16,
    pub place: u16,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default, skip_serializing_if = "super::is_zero")]
    pub delay_ms: u32,
    /// How long it stays; 0 is for good.
    #[serde(default, skip_serializing_if = "super::is_zero")]
    pub lasts_ms: u32,
}

impl FieldMission {
    /// How much of a step's progress counts with so many who take part.
    pub fn pace(&self, members: usize) -> f64 {
        let mut known = self.pace.iter().rev();
        let row = known.find(|(from, _)| members.max(1) >= *from as usize);
        row.map_or(1.0, |(_, rate)| *rate)
    }
}

impl DungeonEvents {
    /// Adds missions; one replaces an earlier one of the same map and number.
    pub fn add_missions(&mut self, missions: Vec<FieldMission>) {
        for mut mission in missions {
            let first = self.events.len();
            self.events.append(&mut mission.events);
            let events = first..self.events.len();
            for territory in mission.territories.drain(..) {
                self.territories.insert(territory.id, territory);
            }
            let same = |other: &FieldMission| (other.zone_id, other.id);
            let known = self
                .missions
                .iter()
                .position(|other| same(other) == same(&mission));
            if let Some(index) = known {
                self.missions[index] = mission;
                self.by_mission[index] = events;
            } else {
                self.missions.push(mission);
                self.by_mission.push(events);
            }
        }
    }

    pub fn has_missions(&self) -> bool {
        !self.missions.is_empty()
    }

    /// The missions by their index, without their events and territories.
    pub fn missions(&self) -> &[FieldMission] {
        &self.missions
    }

    /// The events of a mission with their stable indices.
    pub fn of_mission(&self, mission: usize) -> impl Iterator<Item = (usize, &DungeonEvent)> {
        let events = self.by_mission.get(mission).cloned().unwrap_or_default();
        events.map(|index| (index, &self.events[index]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missions_of_a_group_take_turns_and_empty_places_pass() {
        let third = MissionSchedule {
            group: 1,
            place: 2,
            places: 4,
            every_s: 990,
            first_s: 30,
        };
        assert_eq!(third.starts(0), 0);
        assert_eq!(third.starts(30 + 2 * 990 - 1), 0);
        assert_eq!(third.starts(30 + 2 * 990), 1);
        // The three other places have their turns, whether somebody has them or not.
        assert_eq!(third.starts(30 + 5 * 990), 1);
        assert_eq!(third.starts(30 + 6 * 990), 2);
        assert_eq!(third.starts(30 + 86_400), 22);
    }

    /// What a player earns on average who stands right at every beat. A change of the tables that
    /// makes the training pay more or less shows here; docs/STATUS.md names the income.
    #[test]
    fn a_flawless_training_is_worth_what_the_status_says() {
        use super::super::{DungeonEventAction, DungeonEventTrigger};
        let world = crate::world_tables::embedded().unwrap();
        let missions: Vec<FieldMission> =
            serde_json::from_value(world["fieldMissions"].clone()).unwrap();
        let training = missions
            .iter()
            .find(|it| (it.zone_id, it.id) == (7001, 2))
            .unwrap();
        // One of four small missions, each with a turn of 16.5 minutes: every 66 minutes.
        assert_eq!(training.schedule.starts(30 + 2 * 990 + 3 * 3_960), 4);

        // The drums are the NPCs 1001 to 1004, and the floor answers with 1005 to 1008. The
        // second skill of the floor gives the other, higher abnormality.
        let mut on = [0_i64; 2];
        let mut earned = 0.0;
        // In the order the progress starts them: the steps before the rounds, and the rounds.
        for event in &training.events {
            let mut worth = vec![0.0; event.chances.len().max(1)];
            for task in &event.tasks {
                match &task.action {
                    DungeonEventAction::NpcSkill(order) if order.npc.template_id >= 1005 => {
                        let strong = usize::from(order.skill >= 1113);
                        worth[usize::from(task.choice)] += on[strong] as f64;
                    }
                    DungeonEventAction::MissionPoint(way) if way.on => {
                        let known = training.points.iter().find(|it| it.id == way.id).unwrap();
                        on[usize::from(known.abnormality == 623_006)] = known.points;
                    }
                    _ => {}
                }
            }
            if event.chances.is_empty() {
                earned += worth[0];
            } else {
                assert!(matches!(event.trigger, DungeonEventTrigger::Flag(_)));
                let chances = event.chances.iter();
                earned += chances
                    .zip(worth)
                    .map(|(chance, worth)| f64::from(*chance) * worth)
                    .sum::<f64>();
            }
        }
        assert_eq!(earned.round(), 612_186.0);
    }
}
