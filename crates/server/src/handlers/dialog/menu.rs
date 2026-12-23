// SPDX-License-Identifier: AGPL-3.0-only
//! NPC dialogue menu builders: quest offer, branch, and turn-in button selection and button
//! type constants matching the GF `115.02` `VillagerHello` / `VillagerDialog` windows.

use super::*;

pub(super) fn build_choices(
    catalog: &RuntimeCatalog,
    contact: QuestNpc,
    rows: &[tera_database::SavedQuest],
    who: Applicant,
) -> (Vec<Choice>, Vec<DialogButtonEntry>) {
    let existing: std::collections::HashMap<_, _> = rows.iter().map(|row| (row.id, row)).collect();
    let mut choices = Vec::new();
    let mut buttons = Vec::new();
    for row in rows.iter().filter(|row| !row.completed && row.step > 0) {
        let Some(quest) = catalog.quest(row.id) else {
            continue;
        };
        let Some(task) = quest.task(row.step) else {
            continue;
        };
        if task.branch_auto || task.branch_npc() != Some(contact) {
            continue;
        }
        for (index, option) in task.branches.iter().enumerate() {
            let label = option
                .label
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                .map_or_else(
                    || format!("{}: Option {}", safe_title(&quest.title, row.id), index + 1),
                    |text| safe_title(text, row.id),
                );
            choices.push(Choice::Branch {
                quest: row.id,
                step: row.step,
                next: option.next_id,
            });
            buttons.push(button(&label, choices.len() as u32, OPTION_BUTTON));
        }
    }
    for row in rows.iter().filter(|row| !row.completed) {
        if catalog.quest(row.id).is_some_and(|quest| {
            quest.turns_in_at(row.terminal_task.unwrap_or(row.step), contact)
                && (row.step == 0 || quest.terminal_delivery(row.step).is_some())
        }) && choices.len() < 5
        {
            choices.push(Choice::TurnIn(row.id));
            let (title, kind) = catalog.quest(row.id).map_or_else(
                || (format!("Quest {}", row.id), OPTION_BUTTON),
                |quest| {
                    (
                        safe_title(&quest.title, row.id),
                        quest_button(quest, QuestButton::TurnIn),
                    )
                },
            );
            buttons.push(button(
                &format!("Complete {title}"),
                choices.len() as u32,
                kind,
            ));
        }
    }
    for quest in catalog.quests_for_npc(contact) {
        if choices.len() >= 5 || !can_offer(quest, &existing, who) {
            continue;
        }
        let title = safe_title(&quest.title, quest.quest_id);
        let label = if quest.offer_text_id > 0 {
            choices.push(Choice::ViewOffer(quest.quest_id));
            title
        } else {
            choices.push(Choice::Accept(quest.quest_id));
            format!("Accept {title}")
        };
        buttons.push(button(
            &label,
            choices.len() as u32,
            quest_button(quest, QuestButton::Available),
        ));
    }
    (choices, buttons)
}

pub(super) fn can_offer(
    quest: &JournalQuest,
    existing: &std::collections::HashMap<i32, &tera_database::SavedQuest>,
    who: Applicant,
) -> bool {
    !existing.contains_key(&quest.quest_id)
        && quest.has_supported_task()
        && !quest.festival
        && quest.accepts(who)
        && quest.prerequisites_met(|id| existing.get(&id).is_some_and(|row| row.completed))
}

pub(super) fn safe_title(title: &str, quest_id: i32) -> String {
    let title = title.trim();
    if title.is_empty() {
        return format!("Quest {quest_id}");
    }
    title
        .chars()
        .map(|character| match character {
            '#' | '\t' | '\r' | '\n' => ' ',
            _ => character,
        })
        .collect()
}

/// Dialog type of the NPC menu. The GF client opens its menu window (the one that lists quest
/// entries) only for type 1; every other type opens the conversation window, which drops
/// quest-icon buttons and leaves only Cancel.
pub(super) const MENU_DIALOG: u32 = 1;
/// `S_DIALOG` type of a page opened from an item (a document) rather than an NPC.
pub(super) const ITEM_DIALOG: u32 = 4;
/// `S_NPC_MENU_SELECT` type that opens the client's window to found a guild.
pub(super) const FOUND_GUILD_MENU: i32 = 5;
/// Button type of a branch option or service entry.
pub(super) const OPTION_BUTTON: u32 = 1;
/// Button type of the task completion button (`완료버튼Text`); the GF client draws
/// it as the bar at the bottom of the conversation with the interaction key.
pub(super) const COMPLETE_BUTTON: u32 = 5;

#[derive(Clone, Copy)]
pub(super) enum QuestButton {
    Available,
    Active,
    TurnIn,
}

/// NPC menu button types of a quest entry: they choose the quest icon. Guild,
/// daily and the other quest types (and the repeatable variants, one higher) are not
/// modelled yet.
pub(super) fn quest_button(quest: &JournalQuest, state: QuestButton) -> u32 {
    match (state, quest.is_mission) {
        (QuestButton::Available, false) => 27,
        (QuestButton::Available, true) => 14,
        (QuestButton::Active, false) => 37,
        (QuestButton::Active, true) => 16,
        (QuestButton::TurnIn, false) => 20,
        (QuestButton::TurnIn, true) => 13,
    }
}

pub(super) fn button(label: &str, index: u32, kind: u32) -> DialogButtonEntry {
    DialogButtonEntry {
        Text: label.into(),
        Id: index,
        Index: index,
        Type: kind,
        ..Default::default()
    }
}
