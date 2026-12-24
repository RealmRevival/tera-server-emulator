// SPDX-License-Identifier: AGPL-3.0-only
//! Nearby world NPCs and their quest markers.

use super::*;

pub async fn sync_world_npcs(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if !has_world_npcs(&catalog, &npcs, visit) {
        return Ok(Vec::new());
    }
    let rows = quests::cached_journal(db, visit).await?;
    sync_world_npcs_with(&catalog, &npcs, visit, &rows)
}

/// Whether the player's zone can show world NPCs at all, so an empty zone skips the journal read.
/// In some dungeons every NPC comes with an event, and the first look starts those events.
pub(super) fn has_world_npcs(catalog: &RuntimeCatalog, npcs: &WorldNpcs, visit: &Visit) -> bool {
    let zone = visit.location().0;
    !catalog.combat.spawns(zone).is_empty()
        || catalog.combat.dungeon_events().has_zone(zone)
        || catalog.encounter_stages(zone).next().is_some()
        || !visit.visible_npcs.is_empty()
        || npcs.lock().has_work_npcs(visit.world_space())
}

/// [`sync_world_npcs`] against a journal the caller already read.
pub fn sync_world_npcs_with(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    rows: &[SavedQuest],
) -> io::Result<Vec<Vec<u8>>> {
    // Keep the source scene intact during the departure script. Work-object markers
    // update independently. The destination load establishes the next visibility set.
    if visit.work_objects.departing() || !has_world_npcs(catalog, npcs, visit) {
        return Ok(Vec::new());
    }
    let (zone, origin) = visit.location();
    let space = visit.world_space();
    let known: HashMap<i32, &SavedQuest> = rows.iter().map(|row| (row.id, row)).collect();
    // The first visitor of a map places its monsters, for which the ground has to be read.
    crate::game::terrain::load(zone);
    let who = visit.applicant();
    let taken = visit.passing.gone(tokio::time::Instant::now());
    let visibility = npcs.lock().spawn_near_but(
        space,
        catalog,
        origin,
        &mut visit.visible_npcs,
        (&known, who),
        taken,
    );
    visit.encounter_deadline = visibility.next_encounter_spawn;
    visit.revoke_hidden_npcs();
    let (newly_visible, despawned) = (visibility.spawned, visibility.despawned);
    let mut frames = Vec::with_capacity(newly_visible.len() + despawned.len());
    for entry in despawned {
        visit
            .dialogs
            .actors
            .retain(|actor| actor.game_id != entry.game_id);
        visit.dialogs.visible_markers.remove(&entry.game_id);
        frames.push(
            S_DESPAWN_NPC {
                GameId: entry.game_id,
                X: entry.xyz[0],
                Y: entry.xyz[1],
                Z: entry.xyz[2],
                Type: entry.reason,
                DespawnScript: entry.despawn_script_id,
            }
            .encode()?,
        );
    }
    if newly_visible.is_empty() {
        return Ok(frames);
    }
    for entry in &newly_visible {
        if (entry.is_villager
            || catalog.quests_for_npc(entry.npc).next().is_some()
            || catalog.is_quest_contact(entry.npc))
            && !visit
                .dialogs
                .actors
                .iter()
                .any(|actor| actor.game_id == entry.game_id)
        {
            visit.dialogs.actors.push(DialogActor {
                game_id: entry.game_id,
                npc: entry.npc,
                source: ActorSource::WorldNpc {
                    zone,
                    xyz: entry.xyz,
                },
            });
        }
    }
    let seen = newly_visible.iter().map(|entry| entry.game_id).collect();
    let markers = compute_markers(catalog, &visit.dialogs.actors, rows, visit.applicant());
    let mut villagers = Vec::new();
    for mut entry in newly_visible {
        let marker = markers.get(&entry.npc).copied().unwrap_or(0);
        entry.packet.QuestInfo = marker;
        let (x, y, z) = (entry.packet.X, entry.packet.Y, entry.packet.Z);
        frames.push(entry.packet.encode()?);
        frames.append(&mut entry.flight);
        for abnormality in entry.abnormalities {
            frames.push(abnormality.encode()?);
        }
        if marker != 0 {
            visit.dialogs.visible_markers.insert(entry.game_id, marker);
            frames.push(
                S_QUEST_VILLAGER_INFO {
                    GameId: entry.game_id,
                    Marker: i32::from(marker),
                    Update: true,
                }
                .encode()?,
            );
            villagers.push(WorldQuestVillagerEntry {
                Template: entry.npc.template_id as i32,
                HuntingZone: i32::from(entry.npc.hunting_zone_id),
                X: x,
                Y: y,
                Z: z,
                Zone: zone,
                ..Default::default()
            });
        }
    }
    frames.extend(visit.weak_side_seen(&seen)?);
    npcs.lock().forget_projectiles(visit.character().Id, &seen);
    if !villagers.is_empty() {
        frames.push(S_WORLD_QUEST_VILLAGER_INFO { Npcs: villagers }.encode()?);
    }
    Ok(frames)
}

pub async fn despawn_hidden_markers(
    db: Database,
    npcs: &WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.visible_npcs.is_empty() {
        return Ok(Vec::new());
    }
    let rows = quests::cached_journal(db, visit).await?;
    let known: HashMap<i32, &SavedQuest> = rows.iter().map(|row| (row.id, row)).collect();
    let despawned =
        npcs.lock()
            .despawn_hidden_markers(visit.world_space(), &mut visit.visible_npcs, &known);
    visit.revoke_hidden_npcs();
    let mut frames = Vec::with_capacity(despawned.len());
    for entry in despawned {
        visit
            .dialogs
            .actors
            .retain(|actor| actor.game_id != entry.game_id);
        visit.dialogs.visible_markers.remove(&entry.game_id);
        frames.push(
            S_DESPAWN_NPC {
                GameId: entry.game_id,
                X: entry.xyz[0],
                Y: entry.xyz[1],
                Z: entry.xyz[2],
                Type: entry.reason,
                DespawnScript: entry.despawn_script_id,
            }
            .encode()?,
        );
    }
    Ok(frames)
}

pub async fn refresh_markers(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let rows = quests::cached_journal(db, visit).await?;
    let who = visit.applicant();
    visit.dialogs.reconcile_markers(&catalog, &rows, who)
}

pub(super) fn compute_markers(
    catalog: &RuntimeCatalog,
    actors: &[DialogActor],
    rows: &[SavedQuest],
    who: Applicant,
) -> HashMap<QuestNpc, i16> {
    let existing: HashMap<_, _> = rows.iter().map(|row| (row.id, row)).collect();
    let mut markers = HashMap::new();
    let mut add = |npc: QuestNpc, marker: i16| {
        markers
            .entry(npc)
            .and_modify(|current: &mut i16| {
                if marker < *current {
                    *current = marker;
                }
            })
            .or_insert(marker);
    };
    for row in rows.iter().filter(|row| !row.completed) {
        let Some(quest) = catalog.quest(row.id) else {
            continue;
        };
        if row.step == 0 {
            if let Some(turn_in) = quest.turn_in_npc_at(row.terminal_task.unwrap_or(0)) {
                add(
                    turn_in,
                    if quest.is_mission {
                        TURN_IN_MISSION_MARKER
                    } else {
                        TURN_IN_QUEST_MARKER
                    },
                );
            }
        } else if let Some(task) = quest.task(row.step) {
            // Show the turn-in marker on a task's NPC whenever that task
            // pays a reward (59901's bark sample delivery to Glennock), not only once the
            // quest waits for its final turn-in.
            let marker = match (quest.is_mission, task.reward_group != 0) {
                (true, true) => TURN_IN_MISSION_MARKER,
                (true, false) => ACTIVE_MISSION_MARKER,
                (false, true) => TURN_IN_QUEST_MARKER,
                (false, false) => ACTIVE_QUEST_MARKER,
            };
            match task.kind() {
                kind if kind.is_contact() || kind == TaskKind::Branch => {
                    for target in task.target_npcs() {
                        add(target, marker);
                    }
                }
                kind if kind.delivers() => {
                    if let Some(npc) = task.delivery_npc()
                        && row.progress >= task.collect_target()
                    {
                        add(npc, marker);
                    }
                }
                _ => {}
            }
        }
    }
    for actor in actors {
        for quest in catalog.quests_for_npc(actor.npc) {
            if can_offer(quest, &existing, who) {
                add(
                    actor.npc,
                    if quest.is_mission {
                        AVAILABLE_MISSION_MARKER
                    } else {
                        AVAILABLE_QUEST_MARKER
                    },
                );
            }
        }
    }
    markers
}
