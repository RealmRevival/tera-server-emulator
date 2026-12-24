// SPDX-License-Identifier: AGPL-3.0-only
//! Quests that begin by themselves (`즉시수주`, and follow-ups nobody hands out): on entering the
//! world, with the turn-in that opens them, and once the player's level or gear meets their
//! conditions.

use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
};

use tera_database::{GivenUp, QuestItemChange, QuestItemMode, QuestStart, SavedQuest, Store};
use tera_datacenter::{Applicant, JournalQuest, RuntimeCatalog};

use crate::{
    dialog, inventory,
    persistence::{Database, with_database},
    quests::journal,
    social::system_message,
    world::Visit,
};

/// The journal row a quest begins with.
pub(crate) fn first_step(quest: &JournalQuest) -> Option<QuestStart> {
    let task = quest.first_task()?;
    Some(QuestStart {
        id: quest.quest_id,
        step: task.id,
        target_count: task.target_count()?,
    })
}

/// What a quest hands out when it begins. Of what its tasks need, the character gets back what it
/// lacks, bound if players could pass it on. Other tradable items are a present: they come once.
pub(crate) fn starting_items(
    catalog: &RuntimeCatalog,
    quest: &JournalQuest,
) -> Vec<QuestItemChange> {
    quest
        .starting_items
        .iter()
        .map(|item| QuestItemChange {
            item: item.item_id,
            amount: item.amount,
            mode: if catalog.is_quest_present(quest, item.item_id) {
                QuestItemMode::Gift {
                    quest: quest.quest_id,
                }
            } else {
                QuestItemMode::RestoreMissing {
                    bound: catalog.items.is_tradable(item.item_id),
                }
            },
        })
        .collect()
}

/// The journal of the client holds this many ordinary quests ("12/30") and counts them as here.
/// Missions, daily and guild quests take no place, so the main story always goes on.
const PLACES: usize = 30;

/// How many ordinary quests the journal still has room for. `completing` counts as completed.
pub(crate) fn places_left(
    catalog: &RuntimeCatalog,
    rows: &[SavedQuest],
    completing: Option<i32>,
) -> usize {
    let running = rows
        .iter()
        .filter(|row| !row.completed && completing != Some(row.id));
    let quests = running.filter_map(|row| catalog.quest(row.id));
    PLACES.saturating_sub(quests.filter(|quest| quest.fills_journal).count())
}

/// Whom quests that begin by themselves come to.
pub(crate) struct Seeker {
    pub who: Applicant,
    pub zone: i32,
    /// The day, which begins with that of the Vanguard requests.
    day: i64,
    /// Quests abandoned since the login.
    abandoned: HashSet<i32>,
    /// All quests that were ever abandoned.
    given_up: HashMap<i32, GivenUp>,
}

impl Seeker {
    pub(crate) fn of(visit: &Visit) -> Self {
        Self {
            who: visit.applicant(),
            zone: visit.location().0,
            day: today(visit),
            abandoned: visit.quest.abandoned.clone(),
            given_up: visit.quest.given_up.clone(),
        }
    }

    /// Whether `quest` was given up and must not force itself back (an emulator choice). Who has a
    /// giver to ask gets it from there. Without one, a mission comes back at the next login, since
    /// the story must not get lost, and any other quest with a new level or on the next day.
    fn is_rid_of(&self, catalog: &RuntimeCatalog, quest: &JournalQuest) -> bool {
        let Some(given_up) = self.given_up.get(&quest.quest_id) else {
            return false;
        };
        if catalog.giver_stands_outside(quest) {
            true
        } else if quest.is_mission {
            self.abandoned.contains(&quest.quest_id)
        } else {
            self.who.level <= given_up.level && self.day <= given_up.day
        }
    }
}

/// The quests that begin by themselves for `seeker` with these journal rows, and whether others
/// have to wait because the journal is full. `completing` counts as completed.
pub(crate) fn due<'a>(
    catalog: &'a RuntimeCatalog,
    seeker: &Seeker,
    rows: &[SavedQuest],
    completing: Option<i32>,
) -> (Vec<&'a JournalQuest>, bool) {
    let known: HashMap<_, _> = rows.iter().map(|row| (row.id, row.completed)).collect();
    let mut quests = catalog.beginning_quests(seeker.who, seeker.zone, |id| {
        if completing == Some(id) {
            Some(true)
        } else {
            known.get(&id).copied()
        }
    });
    // A class that begins elsewhere has the first maps behind it, also where an old save does not
    // say so. A character of an older release that plays them goes on with them.
    let behind = tera_assets::quests_finished_at_creation(seeker.who.class);
    let plays_them = rows.iter().any(|row| behind.contains(&row.id));
    quests.retain(|quest| {
        (plays_them || !behind.contains(&quest.quest_id)) && !seeker.is_rid_of(catalog, quest)
    });
    let mut room = places_left(catalog, rows, completing);
    let wanted = quests.len();
    quests.retain(|quest| {
        let begins = !quest.fills_journal || room > 0;
        room = room.saturating_sub(usize::from(quest.fills_journal));
        begins
    });
    let full = quests.len() < wanted;
    (quests, full)
}

/// The day at which `visit` is.
pub(crate) fn today(visit: &Visit) -> i64 {
    crate::game::ep::day(visit.clock.now())
}

/// Tells a player that its journal is full.
pub(crate) fn journal_full() -> io::Result<Vec<Vec<u8>>> {
    system_message("SMT_QUEST_COUNT_MAX", &[])
}

/// Tells a player once a session that quests wait because its journal is full.
pub(crate) fn others_wait(visit: &mut Visit, full: bool) -> io::Result<Vec<Vec<u8>>> {
    if full && !std::mem::replace(&mut visit.quest.told_of_full_journal, true) {
        journal_full()
    } else {
        Ok(Vec::new())
    }
}

/// Begins what is due. Returns the quests that began, and whether others wait for room in the
/// journal.
pub(crate) fn begin(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    seeker: &Seeker,
) -> io::Result<(Vec<i32>, bool)> {
    let rows = store.quest_journal(owner).map_err(io::Error::other)?;
    let mut begun = Vec::new();
    let (quests, full) = due(catalog, seeker, &rows, None);
    for quest in quests {
        if let Some(start) = first_step(quest)
            && store
                .accept_quest_with_items(owner, start, &starting_items(catalog, quest))
                .map_err(io::Error::other)?
        {
            begun.push(quest.quest_id);
        }
    }
    Ok((begun, full))
}

/// After a change of level or gear: begins what is due and shows what NPCs offer now. The caller
/// refreshes the world.
pub(crate) async fn settle(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if !visit.entered() || !std::mem::take(&mut visit.quest.conditions_changed) {
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let seeker = Seeker::of(visit);
    let rules = catalog.clone();
    let (begun, full) = with_database(db.clone(), move |store| {
        begin(store, &rules, owner, &seeker)
    })
    .await?;
    let items = begun.iter().any(|&id| {
        catalog
            .quest(id)
            .is_some_and(|quest| !quest.starting_items.is_empty())
    });
    let mut frames = others_wait(visit, full)?;
    frames.extend(journal::changed(db.clone(), catalog.clone(), visit, begun, Vec::new()).await?);
    if items {
        frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    }
    frames.extend(dialog::refresh_markers(db, catalog, visit).await?);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quest nobody hands out that was given up comes back on the next day or with a new level.
    #[test]
    fn a_quest_that_was_given_up_leaves_the_player_alone_for_a_day() {
        let directory = tempfile::tempdir().unwrap();
        let quests =
            r#"[{"QuestId":7,"IsMission":false,"StartsItself":true,"Tasks":[{"Id":1,"Kind":1}]}]"#;
        std::fs::write(directory.path().join("quests.json"), quests).unwrap();
        let catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
        let begins = |level, day, given_up: Option<GivenUp>| {
            let seeker = Seeker {
                who: Applicant {
                    level,
                    class: 0,
                    race: 0,
                    item_level: 0.0,
                },
                zone: 5,
                day,
                abandoned: HashSet::new(),
                given_up: given_up.map(|when| (7, when)).into_iter().collect(),
            };
            due(&catalog, &seeker, &[], None).0.len() == 1
        };
        let when = Some(GivenUp { level: 70, day: 9 });
        assert!(begins(70, 9, None));
        assert!(!begins(70, 9, when));
        assert!(begins(70, 10, when) && begins(71, 9, when));
    }
}
