// SPDX-License-Identifier: AGPL-3.0-only
//! Achievement progress: event counters, condition checks, accomplishment and rewards.
//!
//! GF `AchievementList` conditions are either a state `check` or an event `count` of a
//! condition template. Event counters are kept per character and template, so every
//! achievement counting monster kills shares one counter.

use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
};

use tera_datacenter::{AchievementCondition, RuntimeCatalog};
use tera_protocol::{packets::*, wire::Packet};

use crate::{
    inventory,
    persistence::{Database, with_database},
    world::Visit,
};

/// Count templates.
const DEATHS: i32 = 1001;
const QUESTS_COMPLETED: i32 = 1002;
const MONEY_EARNED: i32 = 1003;
const PARTIES_MADE: i32 = 1005;
const PARTIES_JOINED: i32 = 1006;
const MONSTER_KILLS: i32 = 1009;
const BOSS_KILLS: i32 = 1010;
const ITEMS_LOOTED: i32 = 1018;
const ENCHANTS: i32 = 1025;
/// Counted per NPC (hunting zone and template, from `achievement_targets`).
const NPC_KILLS: i32 = 1011;
/// Counted per item acquired by looting or gathering.
const ITEM_ACQUIRED: i32 = 1020;
/// Counted per item used (the item comes from `achievement_targets`).
const ITEM_USED_COUNT: i32 = 1021;
/// Counted per abnormality (`value1`), the target is `max`.
const ABNORMALITY_RECEIVED: i32 = 1074;
/// Counted per item (`value1`), the target is `max`.
const ITEM_USED: i32 = 1075;
/// Check templates.
const JOINED_PARTY: i32 = 1077;
const LEVEL: i32 = 4002;
const MONEY_HELD: i32 = 4003;
const QUEST: i32 = 4012;
const FRIENDS: i32 = 4020;
const ENCHANT_LEVEL: i32 = 4021;
const ACHIEVEMENT: i32 = 4023;
const ITEM_BOUGHT: i32 = 4030;
const ABNORMALITY_SUFFERED: i32 = 4032;
const QUEST_COMPLETED: i32 = 4037;
/// A visited section (from `achievement_targets`).
const SECTION_VISITED: i32 = 4209;
/// The parameter of a condition whose target is unknown: no counter reaches it.
const UNKNOWN_TARGET: i64 = -1;

/// Something the character did that achievements count.
#[derive(Clone, Copy)]
pub enum Event {
    Death,
    Kill {
        boss: bool,
        npc: (u16, u32),
    },
    QuestCompleted,
    /// An item looted from the ground.
    Looted(u32),
    /// An item gathered from a node.
    Gathered(u32),
    MoneyEarned(i64),
    PartyMade,
    PartyJoined,
    /// A successful enchant to this level.
    Enchanted(i64),
    Abnormality(u32),
    ItemUsed(u32),
    ItemBought(u32),
    /// Nothing to count: re-check state conditions (friends, level, money).
    Check,
}

/// How an event changes a counter.
enum Change {
    Add(i32, i64, i64),
    Raise(i32, i64, i64),
}

impl Event {
    fn changes(self) -> Vec<Change> {
        use Change::{Add, Raise};
        match self {
            Self::Death => vec![Add(DEATHS, 0, 1)],
            Self::Kill { boss, npc } => {
                let mut changes = vec![
                    Add(MONSTER_KILLS, 0, 1),
                    Add(NPC_KILLS, npc_key(i64::from(npc.0), i64::from(npc.1)), 1),
                ];
                if boss {
                    changes.push(Add(BOSS_KILLS, 0, 1));
                }
                changes
            }
            Self::QuestCompleted => vec![Add(QUESTS_COMPLETED, 0, 1)],
            Self::Looted(item) => vec![
                Add(ITEMS_LOOTED, 0, 1),
                Add(ITEM_ACQUIRED, i64::from(item), 1),
            ],
            Self::Gathered(item) => vec![Add(ITEM_ACQUIRED, i64::from(item), 1)],
            Self::MoneyEarned(amount) if amount > 0 => vec![Add(MONEY_EARNED, 0, amount)],
            Self::PartyMade => vec![Add(PARTIES_MADE, 0, 1)],
            Self::PartyJoined => vec![Add(PARTIES_JOINED, 0, 1)],
            Self::Enchanted(level) => vec![Add(ENCHANTS, 0, 1), Raise(ENCHANT_LEVEL, 0, level)],
            Self::Abnormality(id) => vec![Add(ABNORMALITY_RECEIVED, i64::from(id), 1)],
            Self::ItemUsed(item) => vec![
                Add(ITEM_USED, i64::from(item), 1),
                Add(ITEM_USED_COUNT, i64::from(item), 1),
            ],
            Self::ItemBought(item) => vec![Add(ITEM_BOUGHT, i64::from(item), 1)],
            Self::MoneyEarned(_) | Self::Check => Vec::new(),
        }
    }
}

/// What the conditions are checked against.
struct State {
    events: HashMap<(i32, i64), i64>,
    level: i32,
    money: i64,
    friends: usize,
    quests: HashSet<i32>,
    accomplished: HashSet<i32>,
    sections: HashSet<i64>,
}

/// The counter key of one NPC.
fn npc_key(zone: i64, template: i64) -> i64 {
    (zone << 32) | template
}

/// The conditions of an achievement, with configured targets populated into `param`:
/// a kill count's NPC, an acquire or use count's item, a visit's section.
fn conditions(
    achievement: &tera_datacenter::Achievement,
) -> impl Iterator<Item = AchievementCondition> + '_ {
    achievement.conditions.iter().map(|&condition| {
        let template = condition.template;
        if !matches!(
            template,
            NPC_KILLS | ITEM_ACQUIRED | ITEM_USED_COUNT | SECTION_VISITED
        ) {
            return condition;
        }
        let param = tera_assets::achievement_target(achievement.id, condition.id, template).map_or(
            UNKNOWN_TARGET,
            |(target, target2)| {
                if template == NPC_KILLS {
                    npc_key(target, target2)
                } else {
                    target
                }
            },
        );
        AchievementCondition { param, ..condition }
    })
}

/// The counter a counted condition reads.
fn counter_key(condition: &AchievementCondition) -> Option<(i32, i64)> {
    if !condition.count {
        return None;
    }
    match condition.template {
        ABNORMALITY_RECEIVED | ITEM_USED => Some((condition.template, condition.param)),
        NPC_KILLS | ITEM_ACQUIRED | ITEM_USED_COUNT if condition.param != UNKNOWN_TARGET => {
            Some((condition.template, condition.param))
        }
        DEATHS | QUESTS_COMPLETED | MONEY_EARNED | PARTIES_MADE | PARTIES_JOINED
        | MONSTER_KILLS | BOSS_KILLS | ITEMS_LOOTED | ENCHANTS => Some((condition.template, 0)),
        _ => None,
    }
}

impl State {
    /// `S_UPDATE_ACHIEVEMENT_PROGRESS` entry: counted conditions carry the count so far,
    /// checks carry 1 once they hold (requirement types 1 and 2).
    fn progress(&self, achievement: &tera_datacenter::Achievement) -> AchievementProgress {
        AchievementProgress {
            Requirements: conditions(achievement)
                .map(|condition| AchievementRequirement {
                    Id: condition.id,
                    Type: if condition.count { 1 } else { 2 },
                    Value: match counter_key(&condition) {
                        Some((template, param)) => {
                            self.event(template, param).min(condition.value.max(1))
                        }
                        None => i64::from(self.satisfies(&condition)),
                    },
                })
                .collect(),
            Id: achievement.id,
        }
    }

    fn event(&self, template: i32, param: i64) -> i64 {
        self.events.get(&(template, param)).copied().unwrap_or(0)
    }

    fn satisfies(&self, condition: &AchievementCondition) -> bool {
        let target = condition.value.max(1);
        let param = condition.param;
        if condition.count {
            return match condition.template {
                DEATHS | QUESTS_COMPLETED | MONEY_EARNED | PARTIES_MADE | PARTIES_JOINED
                | MONSTER_KILLS | BOSS_KILLS | ITEMS_LOOTED | ENCHANTS => {
                    self.event(condition.template, 0) >= target
                }
                ABNORMALITY_RECEIVED | ITEM_USED => self.event(condition.template, param) >= target,
                NPC_KILLS | ITEM_ACQUIRED | ITEM_USED_COUNT => {
                    param != UNKNOWN_TARGET && self.event(condition.template, param) >= target
                }
                _ => false,
            };
        }
        match condition.template {
            LEVEL => i64::from(self.level) >= param.max(1),
            MONEY_HELD => self.money >= target,
            QUEST | QUEST_COMPLETED => {
                i32::try_from(param).is_ok_and(|id| self.quests.contains(&id))
            }
            ACHIEVEMENT => i32::try_from(param).is_ok_and(|id| self.accomplished.contains(&id)),
            FRIENDS => self.friends as i64 >= param.max(1),
            ENCHANT_LEVEL => self.event(ENCHANT_LEVEL, 0) >= param.max(1),
            ITEM_BOUGHT => self.event(ITEM_BOUGHT, param) >= 1,
            ABNORMALITY_SUFFERED => self.event(ABNORMALITY_RECEIVED, param) >= 1,
            JOINED_PARTY => self.event(PARTIES_JOINED, 0) + self.event(PARTIES_MADE, 0) >= target,
            SECTION_VISITED => param != UNKNOWN_TARGET && self.sections.contains(&param),
            _ => false,
        }
    }
}

/// Counts the events, then accomplishes every active achievement whose conditions all hold
/// and pays its rewards. Returns the client updates: a fresh achievement list, a notice per
/// achievement and the inventory when a reward arrived. With no events it only checks states
/// (level, money, quests), which catches up on older progress at world entry.
pub async fn record(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    events: &[Event],
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let changes: Vec<Change> = events.iter().flat_map(|event| event.changes()).collect();
    let touched: HashSet<(i32, i64)> = changes
        .iter()
        .map(|change| match *change {
            Change::Add(template, param, _) | Change::Raise(template, param, _) => {
                (template, param)
            }
        })
        .collect();
    let rules = catalog.clone();
    let (accomplished, rewarded, progress) = with_database(db.clone(), move |store| {
        for change in changes {
            match change {
                Change::Add(template, param, amount) => {
                    store
                        .add_achievement_event(owner, template, param, amount)
                        .map_err(io::Error::other)?;
                }
                Change::Raise(template, param, value) => store
                    .raise_achievement_event(owner, template, param, value)
                    .map_err(io::Error::other)?,
            }
        }
        let progression = store
            .progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "progression missing"))?;
        let mut state = State {
            events: store.achievement_events(owner).map_err(io::Error::other)?,
            friends: store.friend_count(owner).map_err(io::Error::other)?,
            level: progression.level,
            money: progression.money,
            quests: store
                .quest_completion_times(owner)
                .map_err(io::Error::other)?
                .into_iter()
                .map(|(quest, _)| quest)
                .collect(),
            accomplished: store
                .accomplished_achievements(owner)
                .map_err(io::Error::other)?
                .into_iter()
                .map(|(id, _)| id)
                .collect(),
            sections: store
                .visited_sections(owner)
                .map_err(io::Error::other)?
                .into_iter()
                .map(|section| i64::from(section.SectionId))
                .collect(),
        };
        let now = unix_seconds();
        let mut accomplished = Vec::new();
        let mut rewarded = false;
        // Achievements can require other achievements, so repeat until nothing changes.
        loop {
            let before = accomplished.len();
            for achievement in rules.achievements(class) {
                if !achievement.active
                    || achievement.conditions.is_empty()
                    || state.accomplished.contains(&achievement.id)
                    || !if achievement.any_condition {
                        conditions(achievement).any(|condition| state.satisfies(&condition))
                    } else {
                        conditions(achievement).all(|condition| state.satisfies(&condition))
                    }
                {
                    continue;
                }
                let items: Vec<_> = achievement
                    .reward_items
                    .iter()
                    .filter(|item| item.character_class.is_none_or(|only| only == class))
                    .map(|item| (item.item_id, item.amount))
                    .collect();
                // Completion and rewards are stored together; what does not fit is mailed.
                let Some(direct) = store
                    .accomplish_achievement_with_rewards(
                        owner,
                        achievement.id,
                        now,
                        &items,
                        u32::try_from(achievement.money).unwrap_or(0),
                        growth(achievement),
                    )
                    .map_err(io::Error::other)?
                else {
                    continue;
                };
                rewarded |= direct;
                state.accomplished.insert(achievement.id);
                accomplished.push((achievement.id, now));
            }
            if accomplished.len() == before {
                break;
            }
        }
        // Progress for the open achievements whose counters these events moved.
        let progress: Vec<_> = rules
            .achievements(class)
            .filter(|achievement| {
                achievement.active
                    && !state.accomplished.contains(&achievement.id)
                    && conditions(achievement).any(|condition| {
                        counter_key(&condition).is_some_and(|key| touched.contains(&key))
                    })
            })
            .take(MAX_PROGRESS_ENTRIES)
            .map(|achievement| state.progress(achievement))
            .collect();
        Ok((accomplished, rewarded, progress))
    })
    .await?;
    let mut frames = Vec::new();
    if !progress.is_empty() {
        frames.push(
            S_UPDATE_ACHIEVEMENT_PROGRESS {
                Achievements: progress,
            }
            .encode()?,
        );
    }
    if accomplished.is_empty() {
        return Ok(frames);
    }
    // Announce new achievements with `S_ACCOMPLISH_ACHIEVEMENT`
    // (the popup); the list is re-sent as well so the window stays in step.
    frames.push(
        S_ACCOMPLISH_ACHIEVEMENT {
            Achievements: accomplished
                .iter()
                .map(|&(id, time)| AccomplishedAchievement {
                    Id: id,
                    CompletionTime: time.max(0) as u64,
                    New: true,
                })
                .collect(),
            ..Default::default()
        }
        .encode()?,
    );
    frames.push(list(db.clone(), &catalog, visit).await?);
    if rewarded {
        frames.extend(inventory::initial(db.clone(), catalog, visit).await?);
    }
    // What did not fit the bag was mailed.
    frames.extend(crate::handlers::mail::unread(db, owner).await?);
    Ok(frames)
}

fn growth(achievement: &tera_datacenter::Achievement) -> tera_database::BagGrowth {
    tera_database::BagGrowth {
        slots: achievement.extra_slots,
        pocket: achievement.id == tera_assets::constant("pocket_achievement") as i32,
    }
}

/// GM: accomplishes `ids` regardless of their conditions, paying the rewards
/// (`set_achievement_accomplished` and the bulk forms). Returns how many were new and the
/// client updates.
pub async fn gm_accomplish(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    ids: Vec<i32>,
) -> io::Result<(usize, Vec<Vec<u8>>)> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let rules = catalog.clone();
    let (accomplished, rewarded) = with_database(db.clone(), move |store| {
        let now = unix_seconds();
        let mut accomplished = Vec::new();
        let mut rewarded = false;
        for id in ids {
            let Some(achievement) = rules.achievements(class).find(|a| a.id == id) else {
                continue;
            };
            let items: Vec<_> = achievement
                .reward_items
                .iter()
                .filter(|item| item.character_class.is_none_or(|only| only == class))
                .map(|item| (item.item_id, item.amount))
                .collect();
            if let Some(direct) = store
                .accomplish_achievement_with_rewards(
                    owner,
                    id,
                    now,
                    &items,
                    u32::try_from(achievement.money).unwrap_or(0),
                    growth(achievement),
                )
                .map_err(io::Error::other)?
            {
                rewarded |= direct;
                accomplished.push((id, now));
            }
        }
        Ok::<_, io::Error>((accomplished, rewarded))
    })
    .await?;
    let mut frames = Vec::new();
    if !accomplished.is_empty() {
        frames.push(
            S_ACCOMPLISH_ACHIEVEMENT {
                Achievements: accomplished
                    .iter()
                    .take(MAX_PROGRESS_ENTRIES)
                    .map(|&(id, time)| AccomplishedAchievement {
                        Id: id,
                        CompletionTime: time.max(0) as u64,
                        New: true,
                    })
                    .collect(),
                ..Default::default()
            }
            .encode()?,
        );
    }
    frames.push(list(db.clone(), &catalog, visit).await?);
    if rewarded {
        frames.extend(inventory::initial(db.clone(), catalog, visit).await?);
    }
    // What did not fit the bag was mailed.
    frames.extend(crate::handlers::mail::unread(db, owner).await?);
    Ok((accomplished.len(), frames))
}

/// GM: forgets accomplished achievements (all when `ids` is `None`) and re-sends the list.
pub async fn gm_clear(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    ids: Option<Vec<i32>>,
) -> io::Result<(usize, Vec<u8>)> {
    let owner = visit.character().Id;
    let removed = with_database(db.clone(), move |store| {
        store
            .clear_achievements(owner, ids.as_deref())
            .map_err(io::Error::other)
    })
    .await?;
    Ok((removed, list(db, &catalog, visit).await?))
}

/// GM: sets the counter of a condition template (`set_achievement_cond_value`), then checks
/// every achievement.
pub async fn gm_set_counter(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (template, param, value): (i32, i64, i64),
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    with_database(db.clone(), move |store| {
        store
            .set_achievement_event(owner, template, param, value)
            .map_err(io::Error::other)
    })
    .await?;
    record(db, catalog, visit, &[]).await
}

/// Progress entries per packet: an entry with one requirement takes 32 bytes, and a frame
/// holds at most 64 KiB.
const MAX_PROGRESS_ENTRIES: usize = 1500;

/// Progress of every open achievement with a counter already started, for world entry.
pub async fn initial_progress(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Option<Vec<u8>>> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let progress = with_database(db, move |store| {
        let progression = store
            .progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "progression missing"))?;
        let state = State {
            events: store.achievement_events(owner).map_err(io::Error::other)?,
            friends: store.friend_count(owner).map_err(io::Error::other)?,
            level: progression.level,
            money: progression.money,
            quests: store
                .quest_completion_times(owner)
                .map_err(io::Error::other)?
                .into_iter()
                .map(|(quest, _)| quest)
                .collect(),
            accomplished: store
                .accomplished_achievements(owner)
                .map_err(io::Error::other)?
                .into_iter()
                .map(|(id, _)| id)
                .collect(),
            sections: store
                .visited_sections(owner)
                .map_err(io::Error::other)?
                .into_iter()
                .map(|section| i64::from(section.SectionId))
                .collect(),
        };
        Ok(catalog
            .achievements(class)
            .filter(|achievement| {
                achievement.active
                    && !state.accomplished.contains(&achievement.id)
                    && conditions(achievement).any(|condition| {
                        // A started counter, or a met check of a multi-condition achievement
                        // (one of the two achievements another one needs).
                        counter_key(&condition).map_or_else(
                            || achievement.conditions.len() > 1 && state.satisfies(&condition),
                            |(template, param)| state.event(template, param) > 0,
                        )
                    })
            })
            .take(MAX_PROGRESS_ENTRIES)
            .map(|achievement| state.progress(achievement))
            .collect::<Vec<_>>())
    })
    .await?;
    if progress.is_empty() {
        return Ok(None);
    }
    S_UPDATE_ACHIEVEMENT_PROGRESS {
        Achievements: progress,
    }
    .encode()
    .map(Some)
}

/// `C_APPLY_TITLE`: wears the title of an accomplished achievement (0 removes it) and shows
/// it to the player and the players nearby.
pub async fn apply_title(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let title = C_APPLY_TITLE::decode(packet)?.Title;
    let owner = visit.character().Id;
    let earned: HashSet<i32> = with_database(db.clone(), move |store| {
        store
            .accomplished_achievements(owner)
            .map_err(io::Error::other)
    })
    .await?
    .into_iter()
    .map(|(id, _)| id)
    .collect();
    let allowed = title == 0
        || catalog
            .achievements(visit.character().Class)
            .any(|achievement| achievement.title == title && earned.contains(&achievement.id));
    if !allowed {
        return Ok(Vec::new());
    }
    with_database(db, move |store| {
        store.set_title(owner, title).map_err(io::Error::other)
    })
    .await?;
    let frame = S_APPLY_TITLE {
        GameId: visit.game_id(),
        Title: title,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&frame);
    Ok(vec![frame])
}

/// `S_LOAD_ACHIEVEMENT_LIST`: the accomplished achievements, how many the class can earn and
/// the laurel points of the accomplished ones.
pub async fn list(db: Database, catalog: &RuntimeCatalog, visit: &Visit) -> io::Result<Vec<u8>> {
    let owner = visit.character().Id;
    let (done, title) = with_database(db, move |store| {
        Ok((
            store
                .accomplished_achievements(owner)
                .map_err(io::Error::other)?
                .into_iter()
                .collect::<HashMap<i32, i64>>(),
            store.title(owner).map_err(io::Error::other)?,
        ))
    })
    .await?;
    let eligible: Vec<_> = catalog
        .achievements(visit.character().Class)
        .filter(|achievement| achievement.active)
        .collect();
    let completed: Vec<_> = eligible
        .iter()
        .filter_map(|achievement| {
            let time = *done.get(&achievement.id)?;
            Some((achievement.points, achievement.id, time))
        })
        .collect();
    S_LOAD_ACHIEVEMENT_LIST {
        GameId: visit.game_id(),
        Possible: eligible.len() as u32,
        Accomplished: completed.len() as u32,
        LaurelPoints: completed
            .iter()
            .map(|&(points, ..)| points.max(0) as u32)
            .sum(),
        Achievements: completed
            .into_iter()
            .map(|(_, id, time)| AchievementCompletion {
                Id: id as u32,
                CompletionTime: time.max(0) as u64,
            })
            .collect(),
        Title: title.max(0) as u32,
        ..Default::default()
    }
    .encode()
}

pub(crate) fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn achievement(
        id: i32,
        template: i32,
        count: bool,
        value: i64,
    ) -> tera_datacenter::Achievement {
        serde_json::from_value(serde_json::json!({
            "Id": id,
            "Classes": "common",
            "Active": true,
            "Conditions": [{"Id": 0, "Count": count, "Template": template, "Param": value, "Value": value}],
        }))
        .unwrap()
    }

    fn state() -> State {
        State {
            events: HashMap::new(),
            level: 1,
            money: 0,
            friends: 0,
            quests: HashSet::new(),
            accomplished: HashSet::new(),
            sections: HashSet::new(),
        }
    }

    fn met(state: &State, achievement: &tera_datacenter::Achievement) -> bool {
        conditions(achievement).all(|condition| state.satisfies(&condition))
    }

    #[test]
    fn configured_targets_populate_achievement_conditions() {
        // 209: kill NPC 3:300811 once; 50: use item 8007; 523: visit section 21900097.
        let kill = achievement(209, NPC_KILLS, true, 1);
        let used = achievement(50, ITEM_USED_COUNT, true, 100);
        let visit = achievement(523, SECTION_VISITED, false, 1);
        let mut state = state();
        assert!(!met(&state, &kill) && !met(&state, &visit));

        let kill_event = Event::Kill {
            boss: false,
            npc: (3, 300811),
        };
        for change in kill_event.changes() {
            if let Change::Add(template, param, amount) = change {
                *state.events.entry((template, param)).or_default() += amount;
            }
        }
        assert!(met(&state, &kill));
        state.events.insert((ITEM_USED_COUNT, 8007), 99);
        assert!(!met(&state, &used));
        state.events.insert((ITEM_USED_COUNT, 8007), 100);
        assert!(met(&state, &used));
        state.sections.insert(21_900_097);
        assert!(met(&state, &visit));

        // A condition without a configured target row is never met by an unrelated counter.
        let unknown = achievement(999_999_999, NPC_KILLS, true, 1);
        state.events.insert((NPC_KILLS, 0), 5);
        assert!(!met(&state, &unknown));
    }
}
