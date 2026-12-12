// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashSet, io, sync::Arc};

use tera_database::{SavedQuest, Store};
use tera_datacenter::{RuntimeCatalog, TaskKind};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    persistence::{Database, with_database},
    social::system_chat,
    world::Visit,
};

fn find_npc_marker(
    catalog: &RuntimeCatalog,
    npc: tera_datacenter::QuestNpc,
    zone: i32,
    origin: [f32; 3],
) -> Option<(i32, [f32; 3])> {
    catalog
        .combat
        .spawns(zone)
        .iter()
        .filter(|spawn| spawn.npc == npc)
        .min_by(|a, b| {
            let da = (a.xyz[0] - origin[0]).powi(2) + (a.xyz[1] - origin[1]).powi(2);
            let db = (b.xyz[0] - origin[0]).powi(2) + (b.xyz[1] - origin[1]).powi(2);
            da.total_cmp(&db)
        })
        .map(|spawn| (spawn.zone_id, spawn.xyz))
}

/// This packet has no task ID. Send it before replacing the current task.
pub(crate) fn finished_step(
    id: i32,
    counts: impl IntoIterator<Item = i32>,
    collection_count: u16,
) -> io::Result<Vec<u8>> {
    S_UPDATE_QUEST {
        Id: id,
        DbId: id,
        StepCompleted: true,
        Goals: counts
            .into_iter()
            .map(|count| QuestGoalEntry { Count: count })
            .collect(),
        CollectionCount: collection_count,
        ..Default::default()
    }
    .encode()
}

/// Who the journal is built for: owner, current location (for nearest NPC markers) and the
/// quests whose tracker the player hid.
struct JournalView<'a> {
    db: &'a Store,
    catalog: &'a RuntimeCatalog,
    owner: i32,
    zone: i32,
    origin: [f32; 3],
    hidden: &'a HashSet<i32>,
}

impl JournalView<'_> {
    /// Builds the tracker entry for one active quest: the current (or terminal) task, its goal
    /// counts and the markers of the NPCs or places still to visit. `None` when the catalog no
    /// longer knows the quest or task.
    fn entry(&self, row: &SavedQuest) -> io::Result<Option<QuestInfoEntry>> {
        let Some(quest) = self.catalog.quest(row.id) else {
            return Ok(None);
        };
        let step = row.terminal_task.unwrap_or(row.step);
        let Some(task) = quest.task(step) else {
            return Ok(None);
        };
        let mut counts = vec![0; task.objectives()];
        match counts.as_mut_slice() {
            [] => {}
            [only] => {
                *only = if task.delivers_work_sample() {
                    1
                } else {
                    row.progress
                }
            }
            multiple => self
                .db
                .quest_objectives(self.owner, row.id, task.id, multiple)
                .map_err(io::Error::other)?,
        }
        let task_position = task.position.map(|p| (p.zone_id, [p.x, p.y, p.z]));
        let nearest = |target| find_npc_marker(self.catalog, target, self.zone, self.origin);
        let targets: Vec<_> = if row.step == 0 {
            quest.turn_in_npc_at(step).into_iter().collect()
        } else {
            task.incomplete_target_npcs(&counts)
                .into_iter()
                .take(8)
                .collect()
        };
        let mut dialogs = Vec::new();
        for target in targets {
            let marker = if row.step != 0 && task.kind() == TaskKind::VisitNpc {
                task_position.or_else(|| nearest(target))
            } else {
                nearest(target).or(task_position)
            };
            if let Some((marker_zone, [x, y, z])) = marker {
                dialogs.push(QuestDialogEntry {
                    X: x,
                    Y: y,
                    Z: z,
                    Zone: marker_zone,
                    HuntingZoneId: i32::from(target.hunting_zone_id),
                    TemplateId: target.template_id as i32,
                });
            }
        }
        if row.step != 0
            && matches!(task.kind(), TaskKind::Gather | TaskKind::ReachArea)
            && let Some(pos) = task.position
        {
            dialogs.push(QuestDialogEntry {
                X: pos.x,
                Y: pos.y,
                Z: pos.z,
                Zone: pos.zone_id,
                ..Default::default()
            });
        }
        // Work object tasks carry no dialog entry: the historical server lists only the
        // task's NPC targets, and the client marks the task's objects from its own quest data.
        // A hunt-and-deliver task tracks its collections; the delivery is not a client goal.
        counts.truncate(task.tracked_objectives());
        Ok(Some(QuestInfoEntry {
            Dialogs: dialogs,
            Id: row.id,
            DbId: row.id,
            Step: task.id,
            Goals: counts
                .into_iter()
                .map(|count| QuestGoalEntry { Count: count })
                .collect(),
            ShowTracker: !self.hidden.contains(&row.id),
            ..Default::default()
        }))
    }

    /// Full journal replacement, followed by `S_UPDATE_QUEST` for each quest in `updates`.
    fn snapshot(&self, rows: Vec<SavedQuest>, updates: &[i32]) -> io::Result<Vec<Vec<u8>>> {
        let mut quests = Vec::new();
        let mut completed = Vec::new();
        let mut update_frames = Vec::new();
        for row in rows {
            if row.completed {
                if self
                    .catalog
                    .quest(row.id)
                    .is_some_and(|quest| quest.is_mission)
                {
                    completed.push(CompletedMissionEntry { QuestId: row.id });
                }
                continue;
            }
            let Some(entry) = self.entry(&row)? else {
                continue;
            };
            if updates.contains(&row.id) {
                update_frames.push(update_frame(&entry, row.step == 0)?);
            }
            quests.push(entry);
        }
        let mut frames = vec![
            S_CLEAR_QUEST_INFO::default().encode()?,
            S_CLEAR_WORLD_QUEST_VILLAGER_INFO::default().encode()?,
            S_COMPLETED_MISSION_INFO {
                Missions: completed,
            }
            .encode()?,
            S_QUEST_INFO { Quests: quests }.encode()?,
        ];
        frames.extend(update_frames);
        Ok(frames)
    }

    /// The completed mission list, resent when a mission completes.
    fn completed_missions(&self, rows: &[SavedQuest]) -> io::Result<Vec<u8>> {
        S_COMPLETED_MISSION_INFO {
            Missions: rows
                .iter()
                .filter(|row| row.completed)
                .filter(|row| self.catalog.quest(row.id).is_some_and(|q| q.is_mission))
                .map(|row| CompletedMissionEntry { QuestId: row.id })
                .collect(),
        }
        .encode()
    }

    /// Outside world entry, like the historical server: `S_QUEST_INFO` with only the quests
    /// whose task changed or that were accepted (`advanced`), then `S_UPDATE_QUEST` for quests
    /// whose counters changed (`counted`).
    fn changed(
        &self,
        rows: Vec<SavedQuest>,
        advanced: &[i32],
        counted: &[i32],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut quests = Vec::new();
        let mut update_frames = Vec::new();
        let mut mission_done = false;
        for row in rows
            .iter()
            .filter(|row| row.completed && advanced.contains(&row.id))
        {
            // A quest that completed on its own leaves the tracker.
            update_frames.push(
                S_DELETE_QUEST {
                    Id: row.id as u32,
                    DbId: row.id as u32,
                    ..Default::default()
                }
                .encode()?,
            );
            mission_done |= self.catalog.quest(row.id).is_some_and(|q| q.is_mission);
        }
        if mission_done {
            update_frames.push(self.completed_missions(&rows)?);
        }
        for row in rows.into_iter().filter(|row| !row.completed) {
            let is_advanced = advanced.contains(&row.id);
            if !is_advanced && !counted.contains(&row.id) {
                continue;
            }
            let Some(entry) = self.entry(&row)? else {
                continue;
            };
            if is_advanced {
                quests.push(entry);
            } else {
                update_frames.push(update_frame(&entry, row.step == 0)?);
            }
        }
        let mut frames = Vec::with_capacity(update_frames.len() + 1);
        if !quests.is_empty() {
            frames.push(S_QUEST_INFO { Quests: quests }.encode()?);
        }
        frames.extend(update_frames);
        Ok(frames)
    }
}

fn update_frame(entry: &QuestInfoEntry, step_completed: bool) -> io::Result<Vec<u8>> {
    S_UPDATE_QUEST {
        Id: entry.Id,
        DbId: entry.DbId,
        Dialogs: entry.Dialogs.clone(),
        Goals: entry.Goals.clone(),
        CollectionCount: 0,
        StepCompleted: step_completed,
    }
    .encode()
}

fn snapshot(
    db: &Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    zone: i32,
    origin: [f32; 3],
    hidden: &HashSet<i32>,
    updates: &[i32],
) -> io::Result<Vec<Vec<u8>>> {
    let rows = db.quest_journal(owner).map_err(io::Error::other)?;
    let view = JournalView {
        db,
        catalog,
        owner,
        zone,
        origin,
        hidden,
    };
    view.snapshot(rows, updates)
}

/// Reports journal changes outside world entry. Like the historical server, which clears and
/// resends the whole journal only on entering the world (`QuestManager::SendAllQuestInfo`), a
/// changed task or an accepted quest resends only that quest (`advanced`) and a counter change
/// only updates it (`counted`). A full replacement makes the client greet every quest again as
/// newly accepted, with its notification sound.
pub async fn changed(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    advanced: Vec<i32>,
    counted: Vec<i32>,
) -> io::Result<Vec<Vec<u8>>> {
    if advanced.is_empty() && counted.is_empty() {
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let (zone, origin) = visit.location();
    let hidden = visit.hidden_tracked_quests.clone();
    with_database(db, move |db| {
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        let view = JournalView {
            db,
            catalog: &catalog,
            owner,
            zone,
            origin,
            hidden: &hidden,
        };
        view.changed(rows, &advanced, &counted)
    })
    .await
}

/// The completed mission list, after a mission is turned in.
pub async fn completed_missions(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<u8>> {
    let owner = visit.character().Id;
    let (zone, origin) = visit.location();
    let hidden = visit.hidden_tracked_quests.clone();
    with_database(db, move |db| {
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        let view = JournalView {
            db,
            catalog: &catalog,
            owner,
            zone,
            origin,
            hidden: &hidden,
        };
        view.completed_missions(&rows)
    })
    .await
}

pub async fn initial(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = skills(db.clone(), catalog.clone(), visit).await?;
    let owner = visit.character().Id;
    let (zone, origin) = visit.location();
    let hidden = visit.hidden_tracked_quests.clone();
    frames.extend(
        with_database(db, move |db| {
            let mut frames = Vec::new();
            let mut opening_movie = 0;
            if let Some(opening) = catalog.opening_quest(zone)
                && let Some(first_task) = catalog
                    .quest(opening.quest_id)
                    .and_then(|quest| quest.first_task())
                    .filter(|task| task.kind() == TaskKind::VisitNpc)
                && let Some(target_count) = first_task.target_count()
                && db
                    .quest_journal(owner)
                    .map_err(io::Error::other)?
                    .is_empty()
                && db
                    .accept_quest(
                        owner,
                        tera_database::QuestStart {
                            id: opening.quest_id,
                            step: first_task.id,
                            target_count,
                        },
                    )
                    .map_err(io::Error::other)?
            {
                opening_movie = opening.movie_id;
            }
            if opening_movie > 0 {
                frames.push(
                    S_PLAY_MOVIE {
                        Movie: opening_movie,
                    }
                    .encode()?,
                );
            }
            frames.extend(snapshot(db, &catalog, owner, zone, origin, &hidden, &[])?);
            frames.push(S_DAILY_QUEST_COMPLETE_COUNT::default().encode()?);
            Ok(frames)
        })
        .await?,
    );
    Ok(frames)
}

pub async fn skills(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let character = visit.character();
    let owner = character.Id;
    let (class, race, gender) = (character.Class, character.Race, character.Gender);
    let skills = catalog.granted_skills(class, character.Level, visit.template_id(), race, gender);
    with_database(db, move |db| {
        let mut present: HashSet<_> = skills.iter().map(|&(id, _)| id).collect();
        let learned = db.learned_skills(owner).map_err(io::Error::other)?;
        let combined: Vec<_> = skills
            .into_iter()
            .chain(
                learned
                    .into_iter()
                    .filter(|&id| present.insert(id))
                    .map(|id| (id, catalog.skill_is_active(class, race, gender, id))),
            )
            .collect();
        let skills = tera_datacenter::current_ranks(combined)
            .into_iter()
            .map(|(id, active)| SkillListEntry {
                Id: id,
                Active: active,
            })
            .collect();
        Ok(vec![S_SKILL_LIST { Skills: skills }.encode()?])
    })
    .await
}

pub(crate) async fn reply_to_quest_share(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    chat: &str,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let mut args = chat.split_whitespace();
    let command = match args.next() {
        Some(command @ ("!questaccept" | "!questdecline")) => command,
        _ => return Ok(None),
    };
    let Some(id) = args
        .next()
        .and_then(|id| id.parse::<u64>().ok())
        .filter(|_| args.next().is_none())
    else {
        return system_chat(&format!("Usage: {command} <offer ID>.")).map(Some);
    };
    let Some((quest_id, sender)) = visit.take_quest_share(id) else {
        return system_chat("That quest offer is no longer available.").map(Some);
    };
    if command == "!questdecline" {
        return system_chat("Quest offer declined.").map(Some);
    }
    if let Some(mut frames) = crate::dialog::start_quest(
        db,
        catalog,
        visit,
        quest_id,
        crate::dialog::QuestOrigin::PartyMember(sender),
    )
    .await?
    {
        frames.extend(system_chat("Quest accepted.")?);
        return Ok(Some(frames));
    }
    system_chat("You cannot accept that quest offer.").map(Some)
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    if code == opcode::C_REQUEST_SHARE_QUEST {
        let Ok(request) = C_REQUEST_SHARE_QUEST::decode(packet) else {
            return Ok(Vec::new());
        };
        let quest_id = request.QuestId;
        let active = with_database(db, move |db| {
            Ok::<_, io::Error>(
                db.quest_journal(owner)
                    .map_err(io::Error::other)?
                    .iter()
                    .any(|quest| quest.id == quest_id && !quest.completed),
            )
        })
        .await?;
        let Some(quest) = catalog
            .quest(quest_id)
            .filter(|quest| active && quest.has_supported_task())
        else {
            return system_chat("You can only share a supported quest in progress.");
        };
        let count = visit.share_quest(quest_id, &quest.title)?;
        return if count == 0 {
            system_chat("No party member in your area can receive the quest offer.")
        } else {
            system_chat(&format!("Quest offer sent to {count} party member(s)."))
        };
    }
    if code == opcode::C_ANS_QUEST_SHARE {
        // Chat replies carry the offer ID. The native reply has no ID.
        return Ok(Vec::new());
    }
    if code == opcode::C_SKILL_LEARN_REQUEST {
        let Ok(request) = C_SKILL_LEARN_REQUEST::decode(packet) else {
            return Ok(Vec::new());
        };
        if request.Id == 0 {
            return Ok(Vec::new());
        }
        let skill_id = u64::from(request.Id);
        let character = visit.character();
        let (class, level, race, gender, template) = (
            character.Class,
            character.Level,
            character.Race,
            character.Gender,
            visit.template_id(),
        );
        let (cost, prev_skill_id) = if catalog.has_class_skills() {
            let Some(entry) = catalog.skill_learn_entry(class, race, gender, skill_id) else {
                return Ok(vec![
                    S_SKILL_LEARN_RESULT {
                        Success: false,
                        ..Default::default()
                    }
                    .encode()?,
                ]);
            };
            if entry.required_level > level {
                return Ok(vec![
                    S_SKILL_LEARN_RESULT {
                        Success: false,
                        ..Default::default()
                    }
                    .encode()?,
                ]);
            }
            (i64::from(entry.cost), entry.prev_skill_id)
        } else {
            (0, 0)
        };
        let granted: HashSet<u64> = if prev_skill_id != 0 {
            catalog
                .granted_skills(class, level, template, race, gender)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        } else {
            HashSet::new()
        };
        let unlocked = with_database(db.clone(), move |db| {
            if prev_skill_id != 0 && !granted.contains(&prev_skill_id) {
                let learned = db.learned_skills(owner).map_err(io::Error::other)?;
                if !learned.contains(&prev_skill_id) {
                    return Ok(false);
                }
            }
            db.learn_skill_with_cost(owner, skill_id, cost)
                .map_err(io::Error::other)
        })
        .await?;
        if !unlocked {
            return Ok(vec![
                S_SKILL_LEARN_RESULT {
                    Success: false,
                    ..Default::default()
                }
                .encode()?,
            ]);
        }
        // A manual purchase announces the rank before refreshing skills, inventory and glyphs.
        let mut frames = vec![
            S_SKILL_LEARN_RESULT {
                Success: true,
                OldSkill: u32::try_from(prev_skill_id).unwrap_or(0),
                NewSkill: request.Id,
                ..Default::default()
            }
            .encode()?,
        ];
        frames.extend(skills(db.clone(), catalog.clone(), visit).await?);
        frames.extend(crate::inventory::initial(db.clone(), catalog.clone(), visit).await?);
        frames.push(crate::services::crest_info(db.clone(), owner).await?);
        // Condition tasks waiting for this skill complete when it is learned.
        let learned = request.Id & 0x0FFF_FFFF;
        frames.extend(
            crate::quests::credit_objectives(db, catalog, visit, move |_, task| {
                task.learned_skill_credits(learned)
            })
            .await?,
        );
        return Ok(frames);
    }
    if code == opcode::C_TOGGLE_TASK_INFO_WINDOW {
        let Ok(request) = C_TOGGLE_TASK_INFO_WINDOW::decode(packet) else {
            return Ok(Vec::new());
        };
        let ids = with_database(db, move |db| {
            let rows = db.quest_journal(owner).map_err(io::Error::other)?;
            let requested: Vec<i32> = rows
                .into_iter()
                .filter(|quest| {
                    !quest.completed && (request.IsGroup || quest.id as u32 == request.Id)
                })
                .map(|quest| quest.id)
                .collect();
            db.set_quest_tracker_visibility(owner, &requested, request.Show)
                .map_err(io::Error::other)
        })
        .await?;
        let mut frames = Vec::new();
        for id in ids {
            if request.Show {
                visit.hidden_tracked_quests.remove(&id);
            } else {
                visit.hidden_tracked_quests.insert(id);
            }
            frames.push(
                S_TOGGLE_TASK_INFO_WINDOW {
                    QuestId: id as u32,
                    DbId: id as u32,
                    Show: request.Show,
                }
                .encode()?,
            );
        }
        return Ok(frames);
    }

    let Ok(request) = C_CANCEL_QUEST::decode(packet) else {
        return Ok(Vec::new());
    };
    let ids: Vec<_> = request
        .Quests
        .into_iter()
        .filter_map(|quest| i32::try_from(quest.QuestId).ok())
        .collect();
    let (zone, origin) = visit.location();
    let hidden = visit.hidden_tracked_quests.clone();
    let (abandoned, frames) = with_database(db, move |db| {
        let abandoned = db.abandon_quests(owner, &ids).map_err(io::Error::other)?;
        let frames = if abandoned.is_empty() {
            Vec::new()
        } else {
            snapshot(db, &catalog, owner, zone, origin, &hidden, &[])?
        };
        Ok((abandoned, frames))
    })
    .await?;
    let mut frames = frames;
    for id in abandoned {
        visit.hidden_tracked_quests.remove(&id);
        frames.push(
            S_DELETE_QUEST {
                Id: id as u32,
                DbId: id as u32,
                Cancelled: true,
                ..Default::default()
            }
            .encode()?,
        );
        frames.extend(system_chat(&format!("Abandoned Quest #{id}."))?);
    }
    Ok(frames)
}
