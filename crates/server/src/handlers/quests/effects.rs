// SPDX-License-Identifier: AGPL-3.0-only
use crate::{inventory, persistence::Database, world::Visit};
use std::{io, sync::Arc};
use tera_database::{CharacterProgression, QuestEffects, QuestTransition, Store};
use tera_database::{QuestItemChange, QuestItemMode};
use tera_datacenter::{JournalTask, QuestReward, RuntimeCatalog};

pub(crate) fn task_item_changes(quest: i32, task: &JournalTask) -> Vec<QuestItemChange> {
    let mut changes = Vec::new();
    for (items, sign) in [(&task.consumed_items, -1), (&task.granted_items, 1)] {
        for item in items {
            if item.item_id != 0 && item.amount > 0 {
                // A delivery requires what it asks for. Whatever else a task lists it only cleans
                // up on completion, as far as the player still holds it: the tool and the material
                // of the goods it asks for (706 lists 100 of each), a letter that has been read
                // (#46).
                let mode = if sign > 0 || task.demands(item.item_id) {
                    QuestItemMode::Exact
                } else {
                    QuestItemMode::DiscardOwned
                };
                let present =
                    sign > 0 && tera_assets::is_task_present(quest, task.id, item.item_id);
                changes.push(QuestItemChange {
                    item: item.item_id,
                    amount: sign * item.amount,
                    mode: if present {
                        QuestItemMode::Gift { quest }
                    } else {
                        mode
                    },
                });
            }
        }
    }
    changes
}

pub(crate) fn reward_item_changes(reward: &QuestReward, class: i32) -> Vec<QuestItemChange> {
    reward
        .items
        .iter()
        .filter(|item| {
            item.character_class
                .is_none_or(|required| required == class)
        })
        .filter_map(|item| {
            Some(QuestItemChange {
                item: item.item_id,
                amount: i32::try_from(item.amount).ok()?,
                mode: QuestItemMode::Exact,
            })
        })
        .collect()
}

pub(crate) fn step_transition(
    store: &Store,
    owner: i32,
    class: i32,
    quest: i32,
    task: &JournalTask,
    next: Option<&JournalTask>,
    reward: Option<&QuestReward>,
) -> io::Result<QuestTransition> {
    let mut items = Vec::new();
    for change in task_item_changes(quest, task) {
        let gift = matches!(change.mode, QuestItemMode::Gift { .. });
        let given = gift
            && store
                .has_quest_gift(owner, quest, change.item)
                .map_err(io::Error::other)?;
        if !given {
            items.push(change);
        }
    }
    let mut progression = None;
    if let Some(reward) = reward {
        items.extend(reward_item_changes(reward, class));
        if reward.exp > 0 || reward.money > 0 {
            let current = store
                .progression(owner)
                .map_err(io::Error::other)?
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "character progression missing")
                })?;
            progression = Some(crate::progression::calculate_progression(
                current,
                reward.exp,
                reward.money,
                class,
            ));
        }
    }
    Ok(QuestTransition {
        next_step: next.map_or(0, |t| t.id),
        next_target_count: next.map_or(0, |t| t.target_count().unwrap_or(0)),
        complete: false,
        effects: QuestEffects {
            items,
            progression,
            polishing_exp: reward.map_or(0, |reward| reward.skill_polishing_exp),
            ..Default::default()
        },
    })
}

/// Emit only the effects of steps that actually advanced in the database.
#[derive(Default)]
pub(crate) struct StepAwards {
    inventory: bool,
    grants: Vec<(u32, i32)>,
    payouts: Vec<(i64, i64)>,
    gained_exp: i64,
    polishing: bool,
    progression: Option<CharacterProgression>,
    abnormalities: Vec<u32>,
}

impl StepAwards {
    pub(crate) fn committed(
        &mut self,
        owner: i32,
        quest: i32,
        effects: &QuestEffects,
        reward: Option<&QuestReward>,
        complete_abnormality_id: u32,
    ) {
        if complete_abnormality_id != 0 {
            self.abnormalities.push(complete_abnormality_id);
        }
        self.inventory |= !effects.items.is_empty();
        self.polishing |= effects.polishing_exp > 0;
        self.grants.extend(
            effects
                .items
                .iter()
                .filter(|item| item.amount > 0)
                .filter(|item| {
                    matches!(item.mode, QuestItemMode::Exact | QuestItemMode::Gift { .. })
                })
                .map(|item| (item.item, item.amount)),
        );
        if let (Some(state), Some(reward)) = (effects.progression, reward) {
            self.inventory |= reward.money > 0;
            self.gained_exp = self.gained_exp.saturating_add(reward.exp.max(0));
            self.payouts.push((reward.money, reward.exp));
            self.progression = Some(state);
            crate::progression::record(owner, "step", 0, quest.into(), reward.exp, state);
        }
    }

    #[cfg(test)]
    pub(crate) fn given(&self) -> &[(u32, i32)] {
        &self.grants
    }

    /// Whether the bag changed, leaving the inventory refresh to the caller.
    pub(crate) fn take_inventory(&mut self) -> bool {
        std::mem::take(&mut self.inventory)
    }

    pub(crate) async fn frames(
        self,
        db: Database,
        catalog: Arc<RuntimeCatalog>,
        visit: &mut Visit,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        if let Some(progression) = self.progression {
            let previous_level = visit.character().Level;
            frames.extend(visit.apply_progression(progression, self.gained_exp)?);
            if visit.character().Level > previous_level {
                frames.extend(super::journal::skills(db.clone(), catalog.clone(), visit).await?);
            }
        }
        if self.polishing {
            frames.extend(crate::handlers::polishing::gained(&catalog, visit).await?);
        }
        for (money, exp) in self.payouts {
            frames.extend(reward_messages(money, exp)?);
        }
        for (item, amount) in self.grants {
            frames.push(crate::combat::loot::loot_item_popup(
                &catalog,
                &visit.character().Name,
                item,
                amount,
            )?);
        }
        for id in self.abnormalities {
            if let Some(duration_ms) = catalog.abnormality_duration(id) {
                frames.extend(visit.apply_abnormality(id, duration_ms)?);
            }
        }
        if self.inventory {
            frames.extend(inventory::initial(db, catalog, visit).await?);
        }
        Ok(frames)
    }
}

/// Only emit notifications for a committed payout. GF uses reward types 4 and 5
/// for money and experience. Item grants have their own loot packet.
pub(crate) fn reward_messages(money: i64, exp: i64) -> std::io::Result<Vec<Vec<u8>>> {
    use tera_protocol::{
        packets::{S_SYSTEM_REWARD_MESSAGE, SystemRewardEntry},
        wire::Packet,
    };
    let mut frames = Vec::new();
    if money > 0 {
        frames.extend(crate::social::system_message(
            "SMT_LOOTED_MONEY",
            &[("Money", &money.to_string())],
        )?);
    }
    for (kind, item, amount) in [(4, crate::npcs::GOLD_ITEM_ID, money), (5, 20_000_001, exp)] {
        if amount > 0 {
            frames.push(
                S_SYSTEM_REWARD_MESSAGE {
                    Rewards: vec![SystemRewardEntry {
                        Type: kind,
                        ItemId: item,
                        Amount: amount,
                    }],
                }
                .encode()?,
            );
        }
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_datacenter::RuntimeCatalog;

    #[test]
    fn quest_hud_skips_nonpositive_amounts_and_preserves_large_xp() {
        assert!(reward_messages(0, -1).unwrap().is_empty());
        let amount = i64::from(u32::MAX) + 1;
        let frames = reward_messages(0, amount).unwrap();
        assert_eq!(frames.len(), 1);
        let frame = &frames[0];
        assert_eq!(frame.len(), 28);
        assert_eq!(&frame[4..12], &[1, 0, 8, 0, 8, 0, 0, 0]);
        assert_eq!(&frame[12..16], &5u32.to_le_bytes());
        assert_eq!(&frame[16..20], &20_000_001u32.to_le_bytes());
        assert_eq!(&frame[20..], &amount.to_le_bytes());
    }

    #[test]
    fn orders_consumption_before_grants_and_skips_invalid_entries() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("quests.json"),
            r#"[{"QuestId":1,"IsMission":false,"Tasks":[{"Id":1,"Kind":1,
            "ConsumedItems":[{"ItemId":1,"Amount":2},{"ItemId":0,"Amount":4}],
            "GrantedItems":[{"ItemId":2,"Amount":3},{"ItemId":4,"Amount":0}]}]}]"#,
        )
        .unwrap();
        let catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
        let changes = task_item_changes(1, catalog.quest(1).unwrap().final_task().unwrap());
        assert_eq!(
            changes
                .iter()
                .map(|x| (x.item, x.amount, x.mode))
                .collect::<Vec<_>>(),
            [
                (1, -2, QuestItemMode::DiscardOwned),
                (2, 3, QuestItemMode::Exact)
            ]
        );
        // A delivery demands the goods, not what is left of the tool and the material.
        let task: JournalTask = serde_json::from_str(
            r#"{"Id":7,"Kind":7,"Objectives":[{"ItemId":5026,"RequiredCount":5}],
                "ConsumedItems":[{"ItemId":5026,"Amount":5},{"ItemId":5025,"Amount":100}]}"#,
        )
        .unwrap();
        let modes: Vec<_> = task_item_changes(706, &task)
            .iter()
            .map(|change| (change.item, change.mode))
            .collect();
        assert_eq!(
            modes,
            [
                (5026, QuestItemMode::Exact),
                (5025, QuestItemMode::DiscardOwned)
            ]
        );
        // The bait of the fishing mission comes once per character.
        let task: JournalTask = serde_json::from_str(
            r#"{"Id":4,"Kind":1,"GrantedItems":[{"ItemId":206700,"Amount":1},
                {"ItemId":206000,"Amount":10}]}"#,
        )
        .unwrap();
        let modes = |quest| -> Vec<_> {
            let changes = task_item_changes(quest, &task);
            changes.iter().map(|change| change.mode).collect()
        };
        let present = QuestItemMode::Gift { quest: 61901 };
        assert_eq!(modes(61901), [QuestItemMode::Exact, present]);
        assert_eq!(modes(61904), [QuestItemMode::Exact, QuestItemMode::Exact]);
    }
}
