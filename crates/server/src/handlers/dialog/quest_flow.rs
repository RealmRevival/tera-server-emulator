// SPDX-License-Identifier: AGPL-3.0-only
//! Quest acceptance, completion, final rewards and NPC contact objectives.

use super::*;
use crate::quests::starts;
use crate::quests::{
    effects::reward_item_changes,
    engine::{self, Finish, Scope},
};
use tera_assets::effects::AbnormalityEffectType;
use tera_database::{QuestItemChange, QuestItemMode};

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
    match accept_quest(db.clone(), &catalog, visit, quest_id, origin).await? {
        Accepted::Taken => {}
        Accepted::NotOffered => return Ok(None),
        Accepted::Full => return starts::journal_full().map(Some),
    }
    let changes = territory::apply(db.clone(), catalog.clone(), visit, None).await?;
    let mut advanced = vec![quest_id];
    advanced.extend(changes.advanced.iter().copied());
    let mut frames = journal::changed(
        db.clone(),
        catalog.clone(),
        visit,
        advanced,
        changes.counted.clone(),
    )
    .await?;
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

/// What became of a quest that a player asked for.
enum Accepted {
    Taken,
    NotOffered,
    /// The journal has no place left.
    Full,
}

async fn accept_quest(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &Visit,
    quest_id: i32,
    origin: QuestOrigin,
) -> io::Result<Accepted> {
    let Some(quest) = catalog.quest(quest_id).filter(|quest| match origin {
        QuestOrigin::Npc(npc) => quest.start_npc == Some(npc),
        QuestOrigin::PartyMember(_) => true,
    }) else {
        return Ok(Accepted::NotOffered);
    };
    let Some(start) = starts::first_step(quest) else {
        return Ok(Accepted::NotOffered);
    };
    let who = visit.applicant();
    let starting_items = starts::starting_items(catalog, quest);
    let owner = visit.character().Id;
    let catalog = catalog.clone();
    with_database(db, move |db| {
        if let QuestOrigin::PartyMember(sender) = origin
            && !db
                .quest_journal(sender)
                .map_err(io::Error::other)?
                .iter()
                .any(|row| row.id == quest_id && !row.completed)
        {
            return Ok(Accepted::NotOffered);
        }
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        let existing: std::collections::HashMap<_, _> =
            rows.iter().map(|row| (row.id, row)).collect();
        let available = catalog
            .quest(quest_id)
            .is_some_and(|quest| can_offer(quest, &existing, who));
        if !available {
            return Ok(Accepted::NotOffered);
        }
        let quest = catalog.quest(quest_id);
        if quest.is_some_and(|quest| quest.fills_journal)
            && starts::places_left(&catalog, &rows, None) == 0
        {
            return Ok(Accepted::Full);
        }
        let taken = db
            .accept_quest_with_items(owner, start, &starting_items)
            .map_err(io::Error::other)?;
        Ok(if taken {
            Accepted::Taken
        } else {
            Accepted::NotOffered
        })
    })
    .await
}

/// What became of a turn-in. Everything but [`TurnIn::Paid`] changed nothing.
enum TurnIn {
    Paid,
    /// The items to deliver are missing, or the reward does not fit the bag.
    Undelivered,
    /// The reward does not fit the bag.
    BagFull,
    /// The journal moved on since the dialog opened.
    Changed,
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
    let rows = quests::load_journal(db.clone(), owner).await?;
    let Some(expected) = rows.iter().find(|row| row.id == quest_id && !row.completed) else {
        return Ok(Vec::new());
    };
    let expected_step = expected.step;
    let expected_terminal = expected.terminal_task;
    let ending = expected_terminal.unwrap_or(expected_step);
    if !contact.map_or_else(
        || quest.turn_in_npc_at(ending).is_none(),
        |npc| quest.turns_in_at(ending, npc),
    ) {
        return Ok(Vec::new());
    }
    let reward = final_reward(quest, ending);
    let follow_catalog = catalog.clone();
    let delivery = contact
        .and_then(|_| quest.terminal_delivery(ending))
        .map(|task| (task.id, task_item_changes(quest_id, task)));
    let item_changes = reward_item_changes(reward, class);
    let gained_exp = reward.exp.max(0);
    let money_reward = visit.boosted(reward.money.max(0), AbnormalityEffectType::QuestGold);
    let polishing_exp = visit.boosted(
        reward.skill_polishing_exp,
        AbnormalityEffectType::PolishingExp,
    );
    let previous_level = visit.character().Level;
    let mut seeker = starts::Seeker::of(visit);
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
    let (outcome, progression, slots, accepted, full) = with_database(db.clone(), move |db| {
        let current = db
            .progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "character progression missing")
            })?;
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        let changed = (TurnIn::Changed, current, Vec::new(), Vec::new(), false);
        let Some(row) = rows.iter().find(|row| row.id == quest_id && !row.completed) else {
            return Ok(changed);
        };
        if row.step != expected_step || row.terminal_task != expected_terminal {
            return Ok(changed);
        }
        let delivering = row.step != 0;
        let mut items = if delivering {
            let Some((_, required)) = delivery.filter(|(step, _)| *step == row.step) else {
                return Ok(changed);
            };
            required
        } else {
            Vec::new()
        };
        items.extend(item_changes);
        let progression = calculate_progression(current, gained_exp, money_reward, class);
        // The level this turn-in leads to counts.
        seeker.who.level = progression.level;
        let mut follow_ups = Vec::new();
        let (due, full) = starts::due(&follow_catalog, &seeker, &rows, Some(quest_id));
        for quest in due {
            if let Some(start) = starts::first_step(quest).filter(|_| repeat.is_none()) {
                follow_ups.push(start);
                items.extend(starts::starting_items(&follow_catalog, quest));
            }
        }
        let refused = if delivering {
            TurnIn::Undelivered
        } else if items.iter().any(|change| change.amount > 0) {
            TurnIn::BagFull
        } else {
            TurnIn::Changed
        };
        let before = (!items.is_empty())
            .then(|| inventory::bag_snapshot(db, owner))
            .transpose()?;
        // Quests the turn-in starts: the follow-ups, or the next round of a repeatable quest.
        let accepted: Vec<i32> = if repeat.is_some() {
            vec![quest_id]
        } else {
            follow_ups.iter().map(|start| start.id).collect()
        };
        let completed = if let Some((limit, restart)) = repeat {
            let effects = QuestEffects {
                items,
                progression: Some(progression),
                polishing_exp,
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
                    polishing_exp,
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
        let outcome = if completed { TurnIn::Paid } else { refused };
        Ok((
            outcome,
            progression,
            slots,
            accepted,
            full && repeat.is_none(),
        ))
    })
    .await?;
    match outcome {
        TurnIn::Paid => {}
        TurnIn::Undelivered => {
            return crate::social::quest_message("SMT_FAILED_QUEST_COMPENSATION", quest_id);
        }
        TurnIn::BagFull => return crate::social::system_message("SMT_INVEN_FULL", &[]),
        TurnIn::Changed => return Ok(Vec::new()),
    }
    // Journal removal carries compensation modifiers. The HUD needs the actual awards separately.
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
    frames.extend(crate::quests::effects::reward_messages(
        money_reward,
        gained_exp,
    )?);
    if polishing_exp > 0 {
        frames.extend(crate::handlers::polishing::gained(&catalog, visit).await?);
    }
    for change in reward_item_changes(reward, class) {
        if change.amount > 0 {
            frames.push(crate::combat::loot::loot_item_popup(
                &catalog,
                &visit.character().Name,
                change.item,
                change.amount,
            )?);
        }
    }
    frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    frames.extend(inventory::changed_slot_frames(slots)?);
    if visit.character().Level > previous_level {
        frames.extend(journal::skills(db.clone(), catalog.clone(), visit).await?);
    }
    if catalog
        .quest(quest_id)
        .is_some_and(|quest| quest.is_mission)
    {
        frames.push(journal::completed_missions(db.clone(), catalog.clone(), visit).await?);
    }
    frames.extend(starts::others_wait(visit, full)?);
    frames
        .extend(journal::changed(db.clone(), catalog.clone(), visit, accepted, Vec::new()).await?);
    frames.extend(refresh_markers(db.clone(), catalog.clone(), visit).await?);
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

/// Completes `quest_id` whatever its state, takes back the quest items an active one left in the
/// bag and pays its final reward (GM completion and "Skip this for now"). Returns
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
    let reward = final_reward(quest, ending);
    let items = reward_item_changes(reward, class);
    let leftovers: Vec<_> = quest
        .tasks()
        .iter()
        .flat_map(|task| &task.consumed_items)
        .filter(|item| item.item_id != 0 && item.amount > 0)
        .map(|item| QuestItemChange {
            item: item.item_id,
            amount: -item.amount,
            mode: QuestItemMode::DiscardOwned,
        })
        .collect();
    let gained_exp = reward.exp.max(0);
    let money = reward.money.max(0);
    let polishing_exp = reward.skill_polishing_exp;
    let progression = with_database(db.clone(), move |db| {
        let current = db
            .progression(owner)
            .map_err(io::Error::other)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "character progression missing")
            })?;
        let progression = calculate_progression(current, gained_exp, money, class);
        let active = db
            .quest_journal(owner)
            .map_err(io::Error::other)?
            .iter()
            .any(|row| row.id == quest_id && !row.completed);
        let mut changes = if active { leftovers } else { Vec::new() };
        changes.extend(items);
        let items = changes;
        let effects = QuestEffects {
            items,
            progression: Some(progression),
            polishing_exp,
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
    frames.extend(crate::quests::effects::reward_messages(money, gained_exp)?);
    if polishing_exp > 0 {
        frames.extend(crate::handlers::polishing::gained(&catalog, visit).await?);
    }
    if visit.character().Level > previous_level {
        frames.extend(journal::skills(db.clone(), catalog.clone(), visit).await?);
    }
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(Some((frames, gained_exp, money)))
}

/// A missing compensation group must never generate a level-based payout.
pub(super) fn final_reward(quest: &JournalQuest, ending: i32) -> &QuestReward {
    static EMPTY: QuestReward = QuestReward {
        exp: 0,
        money: 0,
        skill_polishing_exp: 0,
        items: Vec::new(),
    };
    quest.final_reward_at(ending).unwrap_or(&EMPTY)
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
    let (progress, delivering) = with_database(db.clone(), move |db| {
        let lookup = rules.clone();
        let mut delivering = Vec::new();
        let progress = engine::run(db, &rules, owner, class, Scope::default(), |row, task| {
            let quest_id = row.id;
            let in_scope = match &credit {
                ContactCredit::Contact { deferred } => !deferred.contains(&quest_id),
                ContactCredit::Story { quest, task: step } => {
                    (quest_id, task.id) == (*quest, *step)
                }
                ContactCredit::Branch { .. } => true,
            };
            let Some(quest) = lookup.quest(quest_id).filter(|_| in_scope) else {
                return Ok(None);
            };
            if task.kind() == TaskKind::Branch && task.branch_npc() == Some(contact) {
                let next = match credit {
                    ContactCredit::Branch { quest, step, next }
                        if !task.branch_auto
                            && (quest, step) == (quest_id, task.id)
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
                let Some(next) =
                    next.filter(|&id| quest.leads_to(task.id, id) && quest.task(id).is_some())
                else {
                    return Ok(None);
                };
                let credits = task.contact_credits(contact);
                return Ok((!credits.is_empty()).then(|| Finish {
                    credits,
                    branch: Some(next),
                    ..Default::default()
                }));
            }
            if matches!(credit, ContactCredit::Branch { .. }) {
                return Ok(None);
            }
            let credits = match task.kind() {
                kind if kind.is_contact() => task.contact_credits(contact),
                kind if kind.delivers() => task.delivery_credits(contact, row.progress),
                _ => return Ok(None),
            };
            if credits.is_empty() {
                return Ok(None);
            }
            if task.kind() == TaskKind::DeliverItem {
                // A final delivery consumes its items together with the turn-in reward.
                if engine::following(quest, task, task.next_id).is_none()
                    || task.consumed_items.is_empty()
                {
                    return Ok(None);
                }
                // A delivery finishes at once; its credits only select the contact.
                delivering.push(quest_id);
                return Ok(Some(Finish::default()));
            }
            Ok(Some(Finish {
                credits,
                ..Default::default()
            }))
        })?;
        Ok((progress, delivering))
    })
    .await?;
    // Whoever brings too little, or has no room for what it gets, hears so.
    let refused: Vec<_> = delivering
        .into_iter()
        .filter(|quest| !progress.advanced.contains(quest))
        .collect();
    let mut frames = engine::publish(db, catalog, visit, progress).await?;
    for quest in refused {
        frames.extend(crate::social::quest_message(
            "SMT_FAILED_QUEST_COMPENSATION",
            quest,
        )?);
    }
    Ok(frames)
}
