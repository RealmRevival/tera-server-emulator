// SPDX-License-Identifier: AGPL-3.0-only
//! Items and skills that end while their owner plays. What ended before is gone when the
//! character is selected ([`end_before_entry`]). An item is not taken away in the middle of a
//! fight, but right after it.

use std::{collections::HashSet, io, sync::Arc, time::Duration};

use tera_database::{Store, TimedItem};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use super::refresh_after_upgrade;
use crate::{
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// How long before its end the client is told that a worn item will disappear.
const NOTICE_S: i64 = 600;
/// The longest time between two looks: a new item may end soon.
const LOOK: i64 = 10;

/// When a session looks at ends again, and what it told the player.
pub(crate) struct Lifetimes {
    look_at: Instant,
    /// Items that ended before the character entered the world.
    ended: Vec<u32>,
    warned: HashSet<i64>,
    /// The client knows of a skill that ends.
    skills: bool,
}

impl Lifetimes {
    pub(crate) fn new(ended: Vec<u32>) -> Self {
        Self {
            look_at: Instant::now(),
            ended,
            warned: HashSet::new(),
            skills: false,
        }
    }

    pub(crate) fn deadline(&self) -> Instant {
        self.look_at
    }

    /// The item has more time now, so its next end is announced again.
    pub(crate) fn extended(&mut self, item: i64) {
        self.warned.remove(&item);
    }

    /// The worn items that end soon and were not announced yet. The costume slots are left out.
    fn soon(&mut self, items: &[TimedItem], now: i64) -> Vec<u32> {
        let mut soon = Vec::new();
        for item in items {
            if item.ends_at - now <= NOTICE_S
                && item.worn.is_some_and(|slot| !(14..=18).contains(&slot))
                && self.warned.insert(item.db_id)
            {
                soon.push(item.template);
            }
        }
        soon
    }
}

/// Takes away what has ended while the character was not in the world. Returns the items, and
/// whether one of them was worn.
pub(crate) fn end_before_entry(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
) -> io::Result<(Vec<u32>, bool)> {
    let ended = store
        .end_items(owner, |crystal| catalog.items.crystal_binds(crystal))
        .map_err(io::Error::other)?;
    store.end_skills(owner).map_err(io::Error::other)?;
    store.end_etchings(owner).map_err(io::Error::other)?;
    store.end_dyes(owner).map_err(io::Error::other)?;
    let worn = ended.items.iter().any(|item| item.worn.is_some());
    let kinds = ended.items.iter().map(|item| item.template).collect();
    Ok((kinds, worn))
}

/// Takes away what has ended, tells the player, and sets the next look.
pub(crate) async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.in_combat() {
        visit.lifetimes.look_at = Instant::now() + Duration::from_secs(1);
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let known = catalog.clone();
    let (now, ended, items, forgotten, skills, etchings, dyes) =
        with_database(db.clone(), move |store| {
            let look = |store: &mut Store| {
                Ok((
                    store.clock().now(),
                    store.end_items(owner, |crystal| known.items.crystal_binds(crystal))?,
                    store.timed_items(owner)?,
                    store.end_skills(owner)?,
                    store.skill_ends(owner)?,
                    store.end_etchings(owner)?,
                    store.end_dyes(owner)?,
                ))
            };
            look(store).map_err(|error: tera_database::StoreError| io::Error::other(error))
        })
        .await?;
    let next = items
        .iter()
        .map(|item| item.ends_at)
        .chain(skills.iter().map(|&(_, ends_at)| ends_at))
        .min()
        .map_or(LOOK, |end| (end - now).clamp(1, LOOK));
    visit.lifetimes.look_at = Instant::now() + Duration::from_secs(next as u64);

    let mut frames = Vec::new();
    if !ended.items.is_empty() || etchings.is_some() || !dyes.is_empty() {
        let worn = ended.items.iter().any(|item| item.worn.is_some())
            || etchings == Some(true)
            || dyes.iter().any(|&(_, worn)| worn);
        frames.extend(refresh_after_upgrade(db.clone(), catalog.clone(), visit, worn).await?);
    }
    if ended.mailed {
        frames.push(crate::handlers::mail::counters(db.clone(), owner).await?);
    }
    if !forgotten.is_empty() {
        for skill in &forgotten {
            let skill = u32::try_from(*skill).unwrap_or_default();
            // Another book may have taught the same mount for good.
            if visit.rides(skill) {
                frames.extend(visit.set_mount(0, skill)?);
            }
        }
        frames.extend(crate::quests::skills::skills(db, catalog, visit).await?);
    }
    for (kind, _) in dyes {
        let name = format!("@item:{kind}");
        frames.extend(system_message(
            "SMT_CHANGE_COLOR_END_LIFETIME",
            &[("ItemName", &name)],
        )?);
    }
    let earlier = std::mem::take(&mut visit.lifetimes.ended);
    let kinds = ended.items.iter().map(|item| item.template);
    for kind in earlier.into_iter().chain(kinds) {
        let name = format!("@item:{kind}");
        frames.extend(system_message(
            "SMT_PERIOD_ITEM_EXPIRE",
            &[("ItemName", &name)],
        )?);
    }
    for kind in visit.lifetimes.soon(&items, now) {
        let name = format!("@item:{kind}");
        frames.extend(system_message(
            "SMT_WARNING_DELETE_PERIOD_ITEM",
            &[("item", &name)],
        )?);
    }
    Ok(frames)
}

/// Tells the client which skills end and when. It keeps the last list it got, so an empty one
/// follows only a list with skills.
pub(crate) async fn skill_periods(db: Database, visit: &mut Visit) -> io::Result<Option<Vec<u8>>> {
    let owner = visit.character().Id;
    let ends = with_database(db, move |store| {
        store.skill_ends(owner).map_err(io::Error::other)
    })
    .await?;
    let known = std::mem::replace(&mut visit.lifetimes.skills, !ends.is_empty());
    if ends.is_empty() && !known {
        return Ok(None);
    }
    let entry = |(skill, ends_at): (u64, i64)| SkillPeriodEntry {
        Id: skill as u32,
        EndsAt: ends_at,
        ..Default::default()
    };
    S_SKILL_PERIOD {
        Skills: ends.into_iter().map(entry).collect(),
    }
    .encode()
    .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worn_gear_is_announced_once_ten_minutes_before_its_end() {
        let item = |db_id, worn, ends_at| TimedItem {
            db_id,
            template: db_id as u32 * 10,
            worn,
            ends_at,
        };
        let items = [
            item(1, Some(1), 1_600),
            item(2, Some(1), 1_601),
            item(3, None, 1_100),
            item(4, Some(17), 1_100),
            item(5, Some(11), 1_100),
        ];
        let mut lifetimes = Lifetimes::new(Vec::new());
        assert_eq!(lifetimes.soon(&items, 1_000), [10, 50]);
        assert_eq!(lifetimes.soon(&items, 1_001), [20]);
        assert!(lifetimes.soon(&items, 1_002).is_empty());
        // With time added it is announced again before its new end.
        lifetimes.extended(1);
        let longer = [item(1, Some(1), 2_600), item(2, Some(1), 1_601)];
        assert!(lifetimes.soon(&longer, 1_003).is_empty());
        assert_eq!(lifetimes.soon(&longer, 2_000), [10]);
    }
}
