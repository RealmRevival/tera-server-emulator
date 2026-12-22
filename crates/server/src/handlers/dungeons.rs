// SPDX-License-Identifier: AGPL-3.0-only
//! Dungeon entry rules (`services/dungeons.tsv`): a character below the dungeon's level or item
//! level, or out of its daily entries, is sent back to the safe village; otherwise the entry counts and
//! the client hears `S_ENTER_DUNGEON`. The dungeon window lists the entries left
//! (`S_DUNGEON_COOL_TIME_LIST`). Entries start over each UTC day. Killing a dungeon's
//! `ClearCondition` NPC (`services/dungeon_clears.tsv`) clears the run once for every credited
//! player, and the profile window lists the clears (`S_DUNGEON_CLEAR_COUNT_LIST`).

use std::{collections::HashMap, io};

use tera_protocol::{packets::*, wire::Packet};

use crate::{
    persistence::{Database, with_database},
    services::safe_village,
    social::system_chat,
    world::Visit,
};

fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| (elapsed.as_secs() / 86_400) as i64)
}

/// Kills toward the clear of the dungeon a run is in; travelling anywhere starts a new run.
#[derive(Default)]
pub struct DungeonRun {
    kills: HashMap<(u16, u32), u32>,
    cleared: bool,
}

impl DungeonRun {
    /// Counts a kill of `npc` in continent `zone`; true when it clears the run, which
    /// happens once.
    fn credit(&mut self, zone: i32, npc: tera_datacenter::QuestNpc) -> bool {
        let Some(clear) = tera_assets::dungeon_clear(zone, npc.hunting_zone_id, npc.template_id)
        else {
            return false;
        };
        if self.cleared {
            return false;
        }
        let kills = self
            .kills
            .entry((npc.hunting_zone_id, npc.template_id))
            .or_default();
        *kills += 1;
        self.cleared = *kills >= clear.kill_count;
        self.cleared
    }
}

/// Checks and counts an arrival in a dungeon continent; travel only, so a reconnect inside
/// the dungeon is not a new entry.
pub async fn on_arrival(
    db: Database,
    catalog: std::sync::Arc<tera_datacenter::RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    visit.dungeon_run = DungeonRun::default();
    let zone = visit.location().0;
    let Some(rule) = tera_assets::dungeon_rule(zone) else {
        return Ok(Vec::new());
    };
    let level = visit.character().Level;
    if level < rule.min_level {
        return refuse(
            db,
            visit,
            &format!("This dungeon needs level {}.", rule.min_level),
        )
        .await;
    }
    let owner = visit.character().Id;
    if rule.min_item_level > 0 {
        let equipped = with_database(db.clone(), move |store| {
            store
                .items(owner, tera_database::Container::Equipment)
                .map_err(io::Error::other)
        })
        .await?;
        let item_level = crate::stats::item_level(&catalog, &equipped);
        if item_level < rule.min_item_level as f32 {
            return refuse(
                db,
                visit,
                &format!("This dungeon needs item level {}.", rule.min_item_level),
            )
            .await;
        }
    }
    let day = today();
    let entered = with_database(db.clone(), move |store| {
        store
            .record_dungeon_entry(owner, zone, day, rule.daily_limit)
            .map_err(io::Error::other)
    })
    .await?;
    if entered.is_none() {
        return refuse(db, visit, "No entries left for this dungeon today.").await;
    }
    Ok(vec![
        S_ENTER_DUNGEON {
            Id: zone as u32,
            ..Default::default()
        }
        .encode()?,
    ])
}

async fn refuse(db: Database, visit: &mut Visit, reason: &str) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = system_chat(reason)?;
    let (zone, xyz) = safe_village();
    frames.extend(crate::teleports::travel(db, visit, zone, xyz, 0).await?);
    Ok(frames)
}

/// The dungeon window: daily entries left for every dungeon with a limit.
pub async fn cooldowns(db: Database, visit: &Visit) -> io::Result<Vec<u8>> {
    S_DUNGEON_COOL_TIME_LIST {
        Dungeons: entries_left(db, visit).await?,
        Battlegrounds: Vec::new(),
    }
    .encode()
}

/// Entries `visit`'s character has left today in every known dungeon (-1 without a limit).
pub async fn entries_left(db: Database, visit: &Visit) -> io::Result<Vec<DungeonCooldown>> {
    let owner = visit.character().Id;
    let day = today();
    let used = with_database(db, move |store| {
        store.dungeon_entries(owner, day).map_err(io::Error::other)
    })
    .await?;
    Ok(tera_assets::dungeon_rules()
        .iter()
        .map(|rule| {
            let spent = used
                .iter()
                .find(|(continent, _)| *continent == rule.continent_id)
                .map_or(0, |(_, entries)| *entries);
            DungeonCooldown {
                Id: rule.continent_id as u32,
                EntriesDay: if rule.daily_limit == 0 {
                    -1
                } else {
                    rule.daily_limit.saturating_sub(spent).min(i16::MAX as u32) as i16
                },
                ..Default::default()
            }
        })
        .collect())
}

/// Credits a kill toward the clear of the dungeon `visit` is in: once kills of one of its
/// `ClearCondition` NPCs reach the row's count, the run is cleared and the character's clears
/// of that dungeon go up, once per run.
pub async fn on_kill(
    db: Database,
    visit: &mut Visit,
    npc: tera_datacenter::QuestNpc,
) -> io::Result<Vec<Vec<u8>>> {
    let zone = visit.location().0;
    if !visit.dungeon_run.credit(zone, npc) {
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let clears = with_database(db, move |store| {
        store
            .record_dungeon_clear(owner, zone)
            .map_err(io::Error::other)
    })
    .await?;
    system_chat(&format!("Dungeon cleared ({clears} in all)."))
}

/// `C_DUNGEON_CLEAR_COUNT_LIST`: the clears of the named online player for every dungeon with
/// a clear condition; `Rookie` marks the ones never cleared.
pub async fn clear_counts(db: Database, visit: &Visit, name: &str) -> io::Result<Vec<Vec<u8>>> {
    let Some(player) = crate::online::find_player(visit.online(), name.trim()) else {
        return Ok(Vec::new());
    };
    let owner = player.id;
    let clears = with_database(db, move |store| {
        store.dungeon_clears(owner).map_err(io::Error::other)
    })
    .await?;
    let mut continents: Vec<i32> = tera_assets::dungeon_clears()
        .iter()
        .map(|clear| clear.continent_id)
        .collect();
    continents.dedup();
    let dungeons = continents
        .into_iter()
        .map(|continent| {
            let count = clears
                .iter()
                .find(|(id, _)| *id == continent)
                .map_or(0, |(_, count)| *count);
            DungeonClearCount {
                Id: continent,
                Clears: count.min(i32::MAX as u32) as i32,
                Rookie: count == 0,
            }
        })
        .collect();
    Ok(vec![
        S_DUNGEON_CLEAR_COUNT_LIST {
            Dungeons: dungeons,
            PlayerId: owner as u32,
        }
        .encode()?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_condition_kill_clears_the_run_once() {
        let boss = tera_datacenter::QuestNpc {
            hunting_zone_id: 781,
            template_id: 3000,
        };
        let mut run = DungeonRun::default();
        assert!(
            !run.credit(5, boss),
            "outside its dungeon the kill counts nothing"
        );
        assert!(
            !run.credit(
                9781,
                tera_datacenter::QuestNpc {
                    hunting_zone_id: 781,
                    template_id: 1
                }
            ),
            "another NPC does not clear"
        );
        assert!(run.credit(9781, boss));
        assert!(!run.credit(9781, boss), "a run clears once");
        let mut next = DungeonRun::default();
        assert!(next.credit(9781, boss), "a new run clears again");
    }
}
