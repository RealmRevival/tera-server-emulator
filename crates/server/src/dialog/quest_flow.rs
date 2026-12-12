// SPDX-License-Identifier: AGPL-3.0-only
//! Quest acceptance, completion, final rewards and NPC contact objectives.

use super::*;

pub(crate) enum QuestOrigin {
    Npc(QuestNpc),
    PartyMember(i32),
}

/// Accepts and refreshes the quest after an NPC offer or party invitation.
pub(crate) async fn start_quest(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    quest_id: i32,
    origin: QuestOrigin,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if !accept_quest(db.clone(), &catalog, visit, quest_id, origin).await? {
        return Ok(None);
    }
    let mut frames = journal::refresh(db.clone(), catalog.clone(), visit).await?;
    let changes = territory::apply(db.clone(), catalog.clone(), visit, None).await?;
    if changes.journal {
        frames.extend(journal::refresh(db.clone(), catalog.clone(), visit).await?);
    }
    if changes.inventory
        || catalog
            .quest(quest_id)
            .is_some_and(|quest| !quest.starting_items.is_empty())
    {
        frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    }
    frames.extend(refresh_markers(db, catalog, visit).await?);
    Ok(Some(frames))
}

async fn accept_quest(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    quest_id: i32,
    origin: QuestOrigin,
) -> io::Result<bool> {
    let Some(quest) = catalog.quest(quest_id).filter(|quest| match origin {
        QuestOrigin::Npc(npc) => quest.start_npc == Some(npc),
        QuestOrigin::PartyMember(_) => true,
    }) else {
        return Ok(false);
    };
    let Some(task) = quest.first_task() else {
        return Ok(false);
    };
    let Some(target_count) = task.target_count() else {
        return Ok(false);
    };
    if !quest.has_supported_task() {
        return Ok(false);
    }
    let task_id = task.id;
    let prerequisites: Vec<_> = quest.prerequisites().collect();
    let starting_items = quest
        .starting_items
        .iter()
        .map(|item| tera_database::QuestItemChange {
            item: item.item_id,
            amount: item.amount,
            restore_missing: true,
        })
        .collect::<Vec<_>>();
    let owner = visit.character().Id;
    with_database(db, move |db| {
        if let QuestOrigin::PartyMember(sender) = origin
            && !db
                .quest_journal(sender)
                .map_err(io::Error::other)?
                .iter()
                .any(|row| row.id == quest_id && !row.completed)
        {
            return Ok(false);
        }
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        let existing: std::collections::HashMap<_, _> =
            rows.iter().map(|row| (row.id, row)).collect();
        let available = !existing.contains_key(&quest_id)
            && prerequisites
                .iter()
                .all(|id| existing.get(id).is_some_and(|row| row.completed));
        if !available {
            return Ok(false);
        }
        db.accept_quest_with_items(
            owner,
            QuestStart {
                id: quest_id,
                step: task_id,
                target_count,
            },
            &starting_items,
        )
        .map_err(io::Error::other)
    })
    .await
}

pub(super) async fn complete_quest(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    quest_id: i32,
    contact: Option<QuestNpc>,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let Some(quest) = catalog.quest(quest_id) else {
        return Ok(Vec::new());
    };
    let rows = snapshot(db.clone(), owner).await?.rows;
    let Some(expected) = rows.iter().find(|row| row.id == quest_id && !row.completed) else {
        return Ok(Vec::new());
    };
    let expected_step = expected.step;
    let expected_terminal = expected.terminal_task;
    let ending = expected_terminal.unwrap_or(expected_step);
    if quest.turn_in_npc_at(ending) != contact {
        return Ok(Vec::new());
    }
    let reward = final_reward(quest, ending, visit.character().Level);
    let follow_catalog = catalog.clone();
    let delivery = contact
        .and_then(|_| quest.terminal_delivery(ending))
        .map(|task| (task.id, task_item_changes(task)));
    let item_changes = reward_item_changes(&reward, class);
    let gained_exp = reward.exp.max(0);
    let money_reward = reward.money.max(0);
    let previous_level = visit.character().Level;
    // A repeatable quest pays its reward and restarts at its first task.
    let repeat = quest
        .repeat_limit()
        .zip(quest.first_task().and_then(|task| {
            Some(QuestStart {
                id: quest_id,
                step: task.id,
                target_count: task.target_count()?,
            })
        }));
    let (completed, retry_delivery, progression, slots) = with_database(db.clone(), move |db| {
        let current = db
            .progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "character progression missing")
            })?;
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        let Some(row) = rows.iter().find(|row| row.id == quest_id && !row.completed) else {
            return Ok((false, false, current, Vec::new()));
        };
        if row.step != expected_step || row.terminal_task != expected_terminal {
            return Ok((false, false, current, Vec::new()));
        }
        let delivering = row.step != 0;
        let mut items = if delivering {
            let Some((_, required)) = delivery.filter(|(step, _)| *step == row.step) else {
                return Ok((false, false, current, Vec::new()));
            };
            required
        } else {
            Vec::new()
        };
        items.extend(item_changes);
        let follow_ups: Vec<_> = follow_catalog
            .chained_quests(quest_id)
            .filter(|quest| {
                quest.prerequisites().all(|id| {
                    id == quest_id || rows.iter().any(|saved| saved.id == id && saved.completed)
                })
            })
            .filter_map(|quest| {
                let task = quest.first_task()?;
                Some(QuestStart {
                    id: quest.quest_id,
                    step: task.id,
                    target_count: task.target_count()?,
                })
            })
            .collect();
        let progression = calculate_progression(current, gained_exp, money_reward, class);
        let before = (!items.is_empty())
            .then(|| inventory::bag_snapshot(db, owner))
            .transpose()?;
        let completed = if let Some((limit, restart)) = repeat {
            let effects = QuestEffects {
                items,
                progression: Some(progression),
                ..Default::default()
            };
            db.repeat_quest_at_step(owner, quest_id, row.step, &effects, restart, limit)
                .map_err(io::Error::other)?
        } else {
            db.complete_quest_at_step(
                owner,
                quest_id,
                row.step,
                &QuestEffects {
                    items,
                    progression: Some(progression),
                    ..Default::default()
                },
                &follow_ups,
            )
            .map_err(io::Error::other)?
        };
        let slots = if let Some(before) = before {
            inventory::changed_slots(&before, &inventory::bag_snapshot(db, owner)?)
        } else {
            Vec::new()
        };
        Ok((completed, delivering, progression, slots))
    })
    .await?;
    if !completed {
        if retry_delivery {
            return system_chat("Bring the required items and leave room for the quest reward.");
        }
        return Ok(Vec::new());
    }
    // The client shows the money and XP reward popups when the completed quest leaves the
    // journal, from its own quest compensation data.
    let mut frames = vec![
        S_DELETE_QUEST {
            Id: quest_id as u32,
            DbId: quest_id as u32,
            ..Default::default()
        }
        .encode()?,
    ];
    crate::progression::record(
        visit.character().Id,
        "turn-in",
        0,
        quest_id.into(),
        gained_exp,
        progression,
    );
    frames.extend(visit.apply_progression(progression, gained_exp)?);
    for change in reward_item_changes(&reward, class) {
        if change.amount > 0 {
            frames.push(crate::combat::loot::loot_item_popup(
                &visit.character().Name,
                change.item,
                change.amount,
            )?);
        }
    }
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    frames.extend(inventory::changed_slot_frame(slots)?);
    if visit.character().Level > previous_level {
        frames.extend(journal::initial(db.clone(), catalog.clone(), visit).await?);
    } else {
        frames.extend(journal::refresh(db.clone(), catalog.clone(), visit).await?);
    }
    frames.extend(refresh_markers(db.clone(), catalog.clone(), visit).await?);
    frames.extend(system_chat(&format!(
        "Completed Quest #{quest_id}! Earned {} XP, {} copper{}.",
        gained_exp,
        money_reward,
        if item_changes_len(&reward, class) > 0 {
            " and item(s)"
        } else {
            ""
        }
    ))?);
    frames.extend(
        crate::achievements::record(
            db,
            catalog,
            visit,
            &[
                crate::achievements::Event::QuestCompleted,
                crate::achievements::Event::MoneyEarned(money_reward),
            ],
        )
        .await?,
    );
    Ok(frames)
}

/// GM completion: completes `quest_id` whatever its state and pays its final reward. Returns
/// the frames and the experience and copper paid, or `None` when the quest is unknown or the
/// reward does not fit in the inventory. The caller refreshes the journal.
pub(crate) async fn force_complete_quest(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    quest_id: i32,
) -> io::Result<Option<(Vec<Vec<u8>>, i64, i64)>> {
    let Some(quest) = catalog.quest(quest_id) else {
        return Ok(None);
    };
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let ending = quest.task(0).map_or(0, |task| task.id);
    let reward = final_reward(quest, ending, visit.character().Level);
    let items = reward_item_changes(&reward, class);
    let gained_exp = reward.exp.max(0);
    let money = reward.money.max(0);
    let progression = with_database(db.clone(), move |db| {
        let current = db
            .progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "character progression missing")
            })?;
        let progression = calculate_progression(current, gained_exp, money, class);
        let effects = QuestEffects {
            items,
            progression: Some(progression),
            ..Default::default()
        };
        let completed = db
            .gm_complete_quest(owner, quest_id, &effects)
            .map_err(io::Error::other)?;
        Ok(completed.then_some(progression))
    })
    .await?;
    let Some(progression) = progression else {
        return Ok(None);
    };
    let previous_level = visit.character().Level;
    crate::progression::record(
        visit.character().Id,
        "gm-quest",
        0,
        quest_id.into(),
        gained_exp,
        progression,
    );
    let mut frames = visit.apply_progression(progression, gained_exp)?;
    if visit.character().Level > previous_level {
        frames.extend(journal::skills(db.clone(), catalog.clone(), visit).await?);
    }
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(Some((frames, gained_exp, money)))
}

pub(super) fn final_reward(quest: &JournalQuest, ending: i32, level: i32) -> QuestReward {
    quest.final_reward_at(ending).map_or_else(
        || {
            if quest.rewards.is_empty() {
                QuestReward {
                    exp: 350 + i64::from(level) * 150,
                    money: 500 + i64::from(level) * 100,
                    items: Vec::new(),
                }
            } else {
                QuestReward {
                    exp: 0,
                    money: 0,
                    items: Vec::new(),
                }
            }
        },
        |reward| QuestReward {
            exp: reward.exp,
            money: reward.money,
            items: reward
                .items
                .iter()
                .map(|item| tera_datacenter::QuestRewardItem {
                    item_id: item.item_id,
                    amount: item.amount,
                    character_class: item.character_class,
                })
                .collect(),
        },
    )
}

pub(super) fn item_changes_len(reward: &QuestReward, class: i32) -> usize {
    reward
        .items
        .iter()
        .filter(|item| {
            item.character_class
                .is_none_or(|required| required == class)
        })
        .count()
}

pub(super) fn reward_item_changes(reward: &QuestReward, class: i32) -> Vec<QuestItemChange> {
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
                restore_missing: false,
            })
        })
        .collect()
}

/// Which contact objectives a conversation credits.
pub(super) enum ContactCredit {
    /// Every objective at the NPC, except the quests whose story the player opens from the
    /// NPC's menu.
    Contact { deferred: Vec<i32> },
    /// The confirmed conversation of a quest's task, selected in the NPC's menu.
    Story { quest: i32, task: i32 },
    /// A manual branch option: quest, task and the task it leads to.
    Branch { quest: i32, step: i32, next: i32 },
}

pub(super) async fn credit_contact_objectives(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    contact: QuestNpc,
    credit: ContactCredit,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let rules = catalog.clone();
    let result = with_database(db.clone(), move |db| {
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        let mut changed = false;
        let mut inventory = false;
        let mut grants = Vec::new();
        let mut gained_exp = 0i64;
        let mut progression = None;
        for row in rows
            .into_iter()
            .filter(|row| !row.completed && row.step > 0)
            .filter(|row| match &credit {
                ContactCredit::Contact { deferred } => !deferred.contains(&row.id),
                ContactCredit::Story { quest, task } => (row.id, row.step) == (*quest, *task),
                ContactCredit::Branch { .. } => true,
            })
        {
            let Some(quest) = rules.quest(row.id) else {
                continue;
            };
            let Some(task) = quest.task(row.step) else {
                continue;
            };
            let (credits, next_id) = if task.kind() == BRANCH && task.branch_npc() == Some(contact)
            {
                let next = match credit {
                    ContactCredit::Branch { quest, step, next }
                        if !task.branch_auto
                            && (quest, step) == (row.id, row.step)
                            && task.branches.iter().any(|option| option.next_id == next) =>
                    {
                        Some(next)
                    }
                    ContactCredit::Contact { .. } | ContactCredit::Story { .. }
                        if task.branch_auto =>
                    {
                        let roll = getrandom::u32()
                            .map_err(|error| io::Error::other(error.to_string()))?;
                        task.automatic_branch(roll)
                    }
                    _ => None,
                };
                let Some(next) = next.filter(|&id| id > task.id && quest.task(id).is_some()) else {
                    continue;
                };
                (task.contact_credits(contact), Some(next))
            } else if !matches!(credit, ContactCredit::Branch { .. }) {
                let credits = match task.kind() {
                    1 | 4 | 7 => task.contact_credits(contact),
                    HUNT_DELIVER | GATHER_DELIVER => task.delivery_credits(contact, row.progress),
                    _ => continue,
                };
                (credits, task.next_id)
            } else {
                continue;
            };
            if credits.is_empty() {
                continue;
            }
            let next_task = next_id.and_then(|id| (id > task.id).then(|| quest.task(id)).flatten());
            let is_delivery = task.kind() == 7;
            if is_delivery && (next_task.is_none() || task.consumed_items.is_empty()) {
                // A final delivery consumes its items together with the turn-in reward.
                continue;
            }
            let step_reward = next_task.and_then(|_| quest.reward(task.reward_group));
            let mut items = task_item_changes(task);
            if let Some(reward) = step_reward {
                items.extend(reward_item_changes(reward, class));
            }
            let (next_step, next_count) = next_task
                .map(|task| (task.id, task.target_count().unwrap_or(0)))
                .unwrap_or((0, 0));
            let progression_effect = if let Some(reward) = step_reward
                && (reward.exp > 0 || reward.money > 0)
            {
                let current = db
                    .progression(owner)
                    .map_err(io::Error::other)?
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::NotFound, "character progression missing")
                    })?;
                Some(calculate_progression(
                    current,
                    reward.exp,
                    reward.money,
                    class,
                ))
            } else {
                None
            };
            let transition = tera_database::QuestTransition {
                next_step,
                next_target_count: next_count,
                complete: false,
                effects: QuestEffects {
                    items,
                    progression: progression_effect,
                    ..Default::default()
                },
            };
            let saved = if is_delivery {
                db.advance_quest(owner, row.id, task.id, &transition)
            } else {
                db.record_objectives(owner, row.id, task.id, &credits, &transition)
            };
            if let Some(saved) = saved.map_err(io::Error::other)? {
                changed = true;
                let advanced = saved.step != task.id;
                if advanced && !transition.effects.items.is_empty() {
                    inventory = true;
                    grants.extend(
                        task.granted_items
                            .iter()
                            .filter(|item| item.item_id != 0 && item.amount > 0)
                            .map(|item| (item.item_id, item.amount)),
                    );
                }
                if advanced && let Some(reward) = step_reward {
                    gained_exp = gained_exp.saturating_add(reward.exp.max(0));
                    if reward.exp > 0 || reward.money > 0 {
                        progression = db.progression(owner).map_err(io::Error::other)?;
                        if let Some(state) = progression {
                            crate::progression::record(
                                owner,
                                "step",
                                0,
                                row.id.into(),
                                reward.exp,
                                state,
                            );
                        }
                    }
                }
            }
        }
        Ok(ContactProgress {
            grants,
            changed,
            inventory,
            gained_exp,
            progression,
        })
    })
    .await?;
    let mut frames = Vec::new();
    if let Some(progression) = result.progression {
        let previous_level = visit.character().Level;
        frames.extend(visit.apply_progression(progression, result.gained_exp)?);
        if visit.character().Level > previous_level {
            frames.extend(journal::skills(db.clone(), catalog.clone(), visit).await?);
        }
    }
    for (item, amount) in result.grants {
        frames.push(crate::combat::loot::loot_item_popup(
            &visit.character().Name,
            item,
            amount,
        )?);
    }
    if result.inventory {
        frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    }
    if result.changed {
        frames.extend(journal::refresh(db.clone(), catalog.clone(), visit).await?);
        let territory_changes = territory::apply(db.clone(), catalog.clone(), visit, None).await?;
        if territory_changes.journal {
            frames.extend(journal::refresh(db.clone(), catalog.clone(), visit).await?);
        }
        if territory_changes.inventory {
            frames.extend(inventory::initial(db, catalog, visit).await?);
        }
    }
    Ok(frames)
}
