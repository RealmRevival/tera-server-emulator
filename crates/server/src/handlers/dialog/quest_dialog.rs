// SPDX-License-Identifier: AGPL-3.0-only
//! Quest offer, story conversation, and turn-in dialogue pages (`S_DIALOG` types 2 and 3) with
//! class-filtered reward previews.

use super::*;

/// Shows a quest's offer text and rewards with the single Accept bar (button type 5, the
/// interaction key), as GF does; closing the window declines.
pub(super) fn open_offer(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    dialog: Dialog,
    quest_id: i32,
) -> io::Result<Option<Vec<u8>>> {
    let Some(quest) = catalog.quest(quest_id) else {
        return Ok(None);
    };
    visit.dialogs.next_id = visit.dialogs.next_id.wrapping_add(1).max(1);
    let id = visit.dialogs.next_id;
    let packet = S_DIALOG {
        Buttons: vec![button("Accept", 1, COMPLETE_BUTTON)],
        QuestRewards: vec![dialog_reward(quest, 0, visit.character().Class)],
        GameId: dialog.actor,
        Type: 2,
        Key1: quest_id as u32,
        TextId: quest.offer_text_id,
        Id: id,
        ..Default::default()
    }
    .encode()?;
    visit.dialogs.active = Some(Dialog {
        id,
        text_id: quest.offer_text_id,
        choices: vec![Choice::Accept(quest_id)],
        ..dialog
    });
    Ok(Some(packet))
}

/// Whether the quest is ready to be turned in to `npc` now.
pub(super) fn ends_here(quest: &JournalQuest, row: &SavedQuest, npc: QuestNpc) -> bool {
    quest.turns_in_at(row.terminal_task.unwrap_or(row.step), npc)
        && (row.step == 0 || quest.terminal_delivery(row.step).is_some())
}

/// Whether confirming the talk objective of the current step finishes the quest at `npc`.
fn talk_ends_here(quest: &JournalQuest, row: &SavedQuest, npc: QuestNpc) -> bool {
    row.step > 0
        && quest.task(row.step).is_some_and(|task| {
            matches!(
                task.kind(),
                TaskKind::VisitNpc | TaskKind::DeliverWorkSample
            ) && task.next_id.is_none()
                && task.branches.is_empty()
                && !task.contact_credits(npc).is_empty()
                // Only the last of several visits ends the quest.
                && row.progress + 1 >= row.target_count
        })
        && quest.turns_in_at(row.step, npc)
}

/// Turns the quest in and reopens the NPC menu when the NPC still has quests or services, so
/// the player chooses the next quest from the list instead of jumping straight into its offer
/// dialog. Returns whether the menu was reopened (the caller closes the dialog otherwise).
pub(super) async fn turn_in(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    dialog: &Dialog,
    quest_id: i32,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<bool> {
    frames.extend(
        complete_quest(
            db.clone(),
            catalog.clone(),
            visit,
            quest_id,
            Some(dialog.npc),
        )
        .await?,
    );
    let snapshot = quests::cached_journal(db, visit).await?;
    let (mut choices, mut buttons) =
        build_choices(&catalog, dialog.npc, &snapshot, visit.applicant());
    push_source_entries(
        &catalog,
        dialog.npc,
        dialog.source,
        &snapshot,
        &mut choices,
        &mut buttons,
    );
    services::push_guild_bank(visit, &mut choices, &mut buttons);
    if buttons.is_empty() {
        return Ok(false);
    }
    visit.dialogs.next_id = visit.dialogs.next_id.wrapping_add(1).max(1);
    let id = visit.dialogs.next_id;
    for (choice, entry) in choices.iter().zip(buttons.iter_mut()) {
        if let Some(quest) = choice.quest() {
            entry.Id = quest as u32;
        }
    }
    let (npc, actor, source) = (dialog.npc, dialog.actor, dialog.source);
    let text_id = source_dialog_text_id(&catalog, source);
    visit.dialogs.active = Some(Dialog {
        conversation: dialog.conversation.clone(),
        actor,
        npc,
        source,
        choices,
        id,
        text_id,
    });
    frames.push(
        S_DIALOG {
            Buttons: buttons,
            GameId: actor,
            Type: MENU_DIALOG,
            Key1: npc.template_id,
            Key2: u32::from(npc.hunting_zone_id),
            TextId: text_id,
            Id: id,
            ..Default::default()
        }
        .encode()?,
    );
    Ok(true)
}

/// Plays the quest conversation picked in the NPC's menu. Its talk objective counts only when
/// the player presses the confirmation button; closing the window leaves it pending. A quest
/// that ends here shows its rewards and turns in on that button.
pub(super) async fn open_story(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    dialog: Dialog,
    quest_id: i32,
    task_id: i32,
    text_id: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    let snapshot = quests::cached_journal(db, visit).await?;
    let row = snapshot
        .iter()
        .find(|row| row.id == quest_id && !row.completed);
    // The talk of the current step is still pending until the player confirms it.
    let pending = row.is_some_and(|row| row.step > 0 && row.step == task_id);
    let turn_in = catalog.quest(quest_id).zip(row).filter(|(quest, row)| {
        ends_here(quest, row, dialog.npc) || (pending && talk_ends_here(quest, row, dialog.npc))
    });
    let confirm = Choice::Confirm {
        quest: quest_id,
        task: task_id,
    };
    // The task's own completion label (`완료버튼Text`, such as "Right. Okay.") closes the
    // conversation.
    let label = catalog
        .quest(quest_id)
        .and_then(|quest| quest.task(task_id))
        .and_then(|task| task.complete_button.as_deref())
        .map(|text| safe_title(text, quest_id));
    let (choices, buttons, rewards) = match turn_in {
        Some((quest, row)) => (
            vec![if pending {
                confirm
            } else {
                Choice::TurnIn(quest_id)
            }],
            vec![button(
                &label
                    .clone()
                    .unwrap_or_else(|| format!("Complete {}", safe_title(&quest.title, quest_id))),
                1,
                COMPLETE_BUTTON,
            )],
            vec![dialog_reward(
                quest,
                row.terminal_task.unwrap_or(row.step),
                visit.character().Class,
            )],
        ),
        // A manual branch task offers its options inside the conversation.
        None => {
            let (offers, labels) =
                build_choices(&catalog, dialog.npc, &snapshot, visit.applicant());
            let mut choices = Vec::new();
            let mut buttons = Vec::new();
            for (choice, mut entry) in offers.into_iter().zip(labels) {
                if matches!(choice, Choice::Branch { quest, .. } if quest == quest_id) {
                    choices.push(choice);
                    entry.Id = choices.len() as u32;
                    entry.Index = entry.Id;
                    buttons.push(entry);
                }
            }
            if choices.is_empty() {
                let close = label.unwrap_or_else(|| "Continue".to_owned());
                buttons.push(button(&close, 1, COMPLETE_BUTTON));
                if pending {
                    choices.push(confirm);
                }
            }
            let rewards = catalog
                .quest(quest_id)
                .filter(|quest| {
                    pending
                        && quest.task(task_id).is_some_and(|task| {
                            task.next_id.is_some() && quest.reward(task.reward_group).is_some()
                        })
                })
                .map(|quest| dialog_reward(quest, task_id, visit.character().Class))
                .into_iter()
                .collect();
            (choices, buttons, rewards)
        }
    };
    visit.dialogs.next_id = visit.dialogs.next_id.wrapping_add(1).max(1);
    let id = visit.dialogs.next_id;
    let packet = S_DIALOG {
        Buttons: buttons,
        QuestRewards: rewards,
        GameId: dialog.actor,
        Type: 3,
        Key1: quest_id as u32,
        QuestTaskId: task_id as u32,
        TextId: text_id,
        Id: id,
        ..Default::default()
    };
    visit.dialogs.active = Some(Dialog {
        id,
        text_id,
        choices,
        ..dialog
    });
    frames.push(packet.encode()?);
    Ok(frames)
}

pub(super) fn dialog_reward(quest: &JournalQuest, ending: i32, class: i32) -> DialogRewardEntry {
    let reward = final_reward(quest, ending);
    DialogRewardEntry {
        Items: reward
            .items
            .iter()
            .filter(|item| {
                item.character_class
                    .is_none_or(|required| required == class)
            })
            .map(|item| DialogRewardItem {
                Id: item.item_id,
                Amount: item.amount,
            })
            .collect(),
        Exp: reward.exp.max(0) as u64,
        Money: reward.money.max(0) as u64,
        ..Default::default()
    }
}

#[test]
fn missing_compensation_does_not_create_money_or_exp() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("quests.json"),r#"[{"QuestId":4016,"IsMission":true,
        "Tasks":[{"Id":1,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}]}]"#).unwrap();
    let catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    let quest = catalog.quest(4016).unwrap();
    for step in [0, 1] {
        let reward = dialog_reward(quest, step, 0);
        assert_eq!((reward.Money, reward.Exp), (0, 0));
        assert!(reward.Items.is_empty());
    }
}
