// SPDX-License-Identifier: AGPL-3.0-only
//! NPC dialogue state, quest markers (`S_QUEST_VILLAGER_INFO`), actor range checks, and active
//! conversation tracking (`DialogPartner`) for `C_DIALOG_EVENT` / `S_DIALOG_CLOSE`.

mod conversation;
pub use conversation::dispatch;
mod quest_dialog;
use quest_dialog::{dialog_reward, ends_here, open_offer, open_story, turn_in};
mod healers;
mod journeys;
mod menu;
use menu::{
    COMPLETE_BUTTON, FOUND_GUILD_MENU, ITEM_DIALOG, MENU_DIALOG, OPTION_BUTTON, QuestButton,
    build_choices, button, can_offer, labels, one_line, quest_button,
};
mod services;
#[cfg(test)]
pub(crate) use services::sold_by;
use services::{push_source_entries, source_dialog_text_id};

use crate::quests::effects::task_item_changes;

use std::{collections::HashMap, io, sync::Arc};

use tera_database::{QuestEffects, QuestStart, SavedQuest};
use tera_datacenter::{
    Applicant, DocumentPage, JournalQuest, QuestActorService, QuestNpc, QuestReward,
    RuntimeCatalog, TaskKind,
};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    actors,
    handlers::interactions::reaches_npc,
    inventory, merchant,
    npcs::{WorldNpcs, WorldSpace},
    persistence::{Database, with_database},
    progression::calculate_progression,
    quests::{self, journal},
    social::quest_name,
    territory, work_objects,
    world::Visit,
};

mod quest_flow;
mod world_npcs;

pub(crate) use quest_flow::*;
pub(crate) use world_npcs::*;

const AVAILABLE_QUEST_MARKER: i16 = 21;
const ACTIVE_QUEST_MARKER: i16 = 19;
const TURN_IN_QUEST_MARKER: i16 = 4;
const AVAILABLE_MISSION_MARKER: i16 = 13;
const ACTIVE_MISSION_MARKER: i16 = 11;
const TURN_IN_MISSION_MARKER: i16 = 2;

#[derive(Default)]
pub struct Dialogs {
    actors: Vec<DialogActor>,
    visible_markers: HashMap<u64, i16>,
    active: Option<Dialog>,
    next_id: u32,
    document: Option<u32>,
    /// The NPC of the open conversation: its game ID, whether it is a shared world NPC,
    /// its dialog ID, and its `S_DIALOG.TextId`.
    partner: Option<DialogPartner>,
}

#[derive(Clone, Copy)]
struct DialogPartner {
    actor: u64,
    world: bool,
    dialog_id: u32,
    text_id: u32,
}

#[derive(Clone, Copy)]
enum ActorSource {
    Storefront(usize),
    QuestActor(usize),
    WorldNpc { zone: i32, xyz: [f32; 3] },
}

struct DialogActor {
    game_id: u64,
    npc: QuestNpc,
    source: ActorSource,
}

/// How far from a floating arrow a player still reaches the objective below it (an emulator
/// choice).
const ARROW_RANGE: f32 = 350.0;

#[derive(Clone, Copy)]
enum Choice {
    Shop(usize),
    WorldShop,
    /// A shop that takes something else than gold.
    CurrencyShop,
    Banker,
    GuildBank,
    Broker,
    /// A notice board with this number.
    Board(i32),
    SkillTrainer,
    /// What a healer restores; the next page names the price.
    Heal(tera_assets::Restored),
    /// The price of a healer.
    PayHealer(tera_assets::Restored),
    FoundGuild,
    ViewOffer(i32),
    Accept(i32),
    TurnIn(i32),
    Branch {
        quest: i32,
        step: i32,
        next: i32,
    },
    /// A quest conversation at this NPC: the quest, its task and the task's dialogue.
    Story {
        quest: i32,
        task: i32,
        text: u32,
    },
    /// The confirmation button of a quest conversation: only pressing it counts the talk
    /// objective of `task`, and turns the quest in when that was its last step.
    Confirm {
        quest: i32,
        task: i32,
    },
    /// A teleport list, a camp list or the routes of a Pegasus.
    Journey(tera_assets::TravelMenu),
    /// A destination of a teleport list.
    Destination(tera_assets::TeleportEntry),
}

impl Choice {
    /// The quest a menu entry stands for. Such a button carries the quest
    /// ID as its button ID; the GF client drops quest-icon buttons without it.
    fn quest(&self) -> Option<i32> {
        match *self {
            Self::ViewOffer(quest)
            | Self::Accept(quest)
            | Self::TurnIn(quest)
            | Self::Story { quest, .. } => Some(quest),
            _ => None,
        }
    }

    /// The button ID of an entry whose button does not carry its position.
    fn button_id(&self) -> Option<u32> {
        match self {
            Self::Destination(entry) => u32::try_from(entry.destination).ok(),
            _ => self.quest().and_then(|quest| u32::try_from(quest).ok()),
        }
    }
}

struct Dialog {
    // Shared across pages. Dropping the final page releases the NPC even without a client close.
    conversation: Arc<()>,
    actor: u64,
    npc: QuestNpc,
    source: ActorSource,
    choices: Vec<Choice>,
    id: u32,
    text_id: u32,
}

impl Dialogs {
    /// Actor IDs and open windows belong to the previous topology. Keep the
    /// sequence so an old choice cannot match the next conversation.
    pub(crate) fn leave_space(&mut self) {
        *self = Self {
            next_id: self.next_id,
            ..Default::default()
        };
    }

    pub fn conversation(&self) -> Option<Arc<()>> {
        self.active.as_ref().map(|d| d.conversation.clone())
    }

    /// The NPC a dialog event concerns: `(actor, is_world_npc, text_id)`.
    /// Only `C_DIALOG_EVENT` events matching the active dialog ID
    /// (or the just-closed partner dialog ID) are accepted, and closing clears the dialog state
    /// before reporting `text_id = 0`.
    pub fn dialog_partner(&mut self, dialog_id: i32, closing: bool) -> Option<(u64, bool, i32)> {
        let dialog_id = u32::try_from(dialog_id).ok()?;
        let matched = self
            .active
            .as_ref()
            .filter(|dialog| dialog.id == dialog_id)
            .map(|dialog| DialogPartner {
                actor: dialog.actor,
                world: matches!(dialog.source, ActorSource::WorldNpc { .. }),
                dialog_id: dialog.id,
                text_id: dialog.text_id,
            })
            .or_else(|| {
                self.partner.filter(|partner| {
                    closing && self.active.is_none() && partner.dialog_id == dialog_id
                })
            })?;
        if closing {
            if self
                .active
                .as_ref()
                .is_some_and(|dialog| dialog.id == dialog_id)
            {
                self.active = None;
            }
            self.partner = None;
            Some((matched.actor, matched.world, 0))
        } else {
            self.partner = Some(matched);
            Some((matched.actor, matched.world, matched.text_id as i32))
        }
    }

    pub fn refresh_world_locations(&mut self, npcs: &WorldNpcs, space: WorldSpace) {
        let registry = npcs.lock();
        for actor in &mut self.actors {
            if let ActorSource::WorldNpc { xyz, .. } = &mut actor.source
                && let Some(location) = registry.npc_position(space, actor.game_id)
            {
                *xyz = location;
                if let Some(dialog) = &mut self.active
                    && dialog.actor == actor.game_id
                {
                    dialog.source = actor.source;
                }
            }
        }
    }

    pub fn spawn_actors(
        &mut self,
        catalog: &RuntimeCatalog,
        zone: i32,
        rows: &[SavedQuest],
        who: Applicant,
    ) -> io::Result<Vec<Vec<u8>>> {
        self.actors.clear();
        self.visible_markers.clear();
        let mut pending = Vec::new();
        for (index, storefront) in catalog.storefronts().iter().enumerate() {
            if storefront.zone_id != zone {
                continue;
            }
            if let Some(template) = storefront.npc {
                let mut packet = actors::spawn(template, storefront.position);
                packet.NpcName = storefront.name.clone();
                let npc = QuestNpc {
                    hunting_zone_id: template.hunting_zone_id,
                    template_id: template.template_id,
                };
                self.actors.push(DialogActor {
                    game_id: packet.GameId,
                    npc,
                    source: ActorSource::Storefront(index),
                });
                pending.push((npc, packet));
            }
        }
        for (index, actor) in catalog.quest_actors(zone) {
            let xyz = actor.xyz();
            let mut packet = actors::spawn(actor.template, xyz);
            packet.NpcName = actor.name.clone();
            let npc = QuestNpc {
                hunting_zone_id: actor.template.hunting_zone_id,
                template_id: actor.template.template_id,
            };
            self.actors.push(DialogActor {
                game_id: packet.GameId,
                npc,
                source: ActorSource::QuestActor(index),
            });
            pending.push((npc, packet));
        }
        let markers = compute_markers(catalog, &self.actors, rows, who);
        let mut frames = Vec::new();
        let mut villagers = Vec::new();
        for (npc, mut packet) in pending {
            let marker = markers.get(&npc).copied().unwrap_or(0);
            packet.QuestInfo = marker;
            let game_id = packet.GameId;
            let (x, y, z) = (packet.X, packet.Y, packet.Z);
            frames.push(packet.encode()?);
            if marker != 0 {
                self.visible_markers.insert(game_id, marker);
                frames.push(
                    S_QUEST_VILLAGER_INFO {
                        GameId: game_id,
                        Marker: i32::from(marker),
                        Update: true,
                    }
                    .encode()?,
                );
                villagers.push(WorldQuestVillagerEntry {
                    Template: npc.template_id as i32,
                    HuntingZone: i32::from(npc.hunting_zone_id),
                    X: x,
                    Y: y,
                    Z: z,
                    Zone: zone,
                    ..Default::default()
                });
            }
        }
        if !villagers.is_empty() {
            frames.push(S_WORLD_QUEST_VILLAGER_INFO { Npcs: villagers }.encode()?);
        }
        Ok(frames)
    }

    pub fn reconcile_markers(
        &mut self,
        catalog: &RuntimeCatalog,
        rows: &[SavedQuest],
        who: Applicant,
    ) -> io::Result<Vec<Vec<u8>>> {
        let markers = compute_markers(catalog, &self.actors, rows, who);
        let mut frames = Vec::new();
        let mut any_changed = false;
        let mut world_villagers = Vec::new();
        for actor in &self.actors {
            let marker = markers.get(&actor.npc).copied().unwrap_or(0);
            if marker != 0
                && let ActorSource::WorldNpc { zone, xyz } = actor.source
            {
                world_villagers.push(WorldQuestVillagerEntry {
                    Template: actor.npc.template_id as i32,
                    HuntingZone: i32::from(actor.npc.hunting_zone_id),
                    X: xyz[0],
                    Y: xyz[1],
                    Z: xyz[2],
                    Zone: zone,
                    ..Default::default()
                });
            }
            let previous = self
                .visible_markers
                .get(&actor.game_id)
                .copied()
                .unwrap_or(0);
            if previous == marker {
                continue;
            }
            any_changed = true;
            if marker == 0 {
                self.visible_markers.remove(&actor.game_id);
            } else {
                self.visible_markers.insert(actor.game_id, marker);
            }
            frames.push(
                S_QUEST_VILLAGER_INFO {
                    GameId: actor.game_id,
                    Marker: i32::from(marker),
                    Update: true,
                }
                .encode()?,
            );
        }
        if any_changed
            && self
                .actors
                .iter()
                .any(|a| matches!(a.source, ActorSource::WorldNpc { .. }))
        {
            frames.push(S_CLEAR_WORLD_QUEST_VILLAGER_INFO::default().encode()?);
            if !world_villagers.is_empty() {
                frames.push(
                    S_WORLD_QUEST_VILLAGER_INFO {
                        Npcs: world_villagers,
                    }
                    .encode()?,
                );
            }
        }
        Ok(frames)
    }

    fn source_in_range(
        catalog: &RuntimeCatalog,
        (source, npc): (ActorSource, QuestNpc),
        zone: i32,
        xyz: [f32; 3],
    ) -> bool {
        match source {
            ActorSource::Storefront(index) => catalog
                .storefronts()
                .get(index)
                .is_some_and(|storefront| storefront.in_range(zone, xyz)),
            ActorSource::QuestActor(index) => catalog.quest_actor(index).is_some_and(|actor| {
                if actor.zone_id() != zone {
                    return false;
                }
                let delta = actor
                    .xyz()
                    .into_iter()
                    .zip(xyz)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f32>();
                delta <= actor.radius().powi(2)
            }),
            ActorSource::WorldNpc {
                zone: npc_zone,
                xyz: npc_xyz,
            } => {
                if npc_zone != zone {
                    return false;
                }
                let template = catalog.combat.npc(npc);
                if template.is_some_and(crate::npcs::is_objective_arrow) {
                    return tera_datacenter::distance_squared(npc_xyz, xyz) <= ARROW_RANGE.powi(2);
                }
                reaches_npc(xyz, npc, npc_xyz)
            }
        }
    }

    pub(crate) fn read_document(
        &mut self,
        user: u64,
        item: u32,
        page: &DocumentPage,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = self.close(user)?;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.document = Some(self.next_id);
        let label = page.close_button.as_deref().unwrap_or("Close");
        // Item dialogs have no speaker (`GameId` 0) and use the item dialog type: only then does
        // the client title the window with the name of the item (#29). With empty `Buttons` it
        // draws the button of the page itself, whose id `-3` is not known to close the window. An
        // emulator choice: the server sends a button of its own with the same label.
        frames.push(
            S_DIALOG {
                Buttons: vec![button(label, 1, OPTION_BUTTON)],
                GameId: 0,
                Type: ITEM_DIALOG,
                Key1: item,
                Key2: 0,
                TextId: page.text_id,
                Id: self.next_id,
                AutoClose: true,
                ..Default::default()
            }
            .encode()?,
        );
        Ok(frames)
    }

    fn close(&mut self, _user: u64) -> io::Result<Vec<Vec<u8>>> {
        let closed_id = self
            .active
            .take()
            .map(|dialog| {
                self.partner = Some(DialogPartner {
                    actor: dialog.actor,
                    world: matches!(dialog.source, ActorSource::WorldNpc { .. }),
                    dialog_id: dialog.id,
                    text_id: dialog.text_id,
                });
                dialog.id
            })
            .or_else(|| self.document.take());
        closed_id
            .map(|id| S_DIALOG_CLOSE { Id: id }.encode().map(|frame| vec![frame]))
            .unwrap_or_else(|| Ok(Vec::new()))
    }

    pub fn on_movement(
        &mut self,
        catalog: &RuntimeCatalog,
        user: u64,
        (zone, xyz): (i32, [f32; 3]),
    ) -> io::Result<Vec<Vec<u8>>> {
        if self.active.as_ref().is_some_and(|dialog| {
            !Self::source_in_range(catalog, (dialog.source, dialog.npc), zone, xyz)
        }) {
            return self.close(user);
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod prerequisite_tests {
    use super::*;

    #[test]
    fn quest_offer_requires_every_completed_prerequisite() {
        let quest: JournalQuest = serde_json::from_str(
            r#"{"QuestId":340,"IsMission":false,"RequiredQuestId":337,"RequiredQuestIds":[338],
                "Tasks":[{"Id":1,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":1}],"RequiredCount":1}]}]}"#,
        ).unwrap();
        let mut first = tera_database::SavedQuest {
            id: 337,
            step: 0,
            progress: 1,
            target_count: 1,
            completed: true,
            terminal_task: None,
        };
        let second = tera_database::SavedQuest { id: 338, ..first };
        let who = Applicant {
            level: 1,
            class: 0,
            race: 0,
            item_level: 0.0,
        };
        assert!(!can_offer(&quest, &[(337, &first)].into(), who));
        assert!(can_offer(
            &quest,
            &[(337, &first), (338, &second)].into(),
            who
        ));
        first.completed = false;
        assert!(!can_offer(
            &quest,
            &[(337, &first), (338, &second)].into(),
            who
        ));
    }
}
