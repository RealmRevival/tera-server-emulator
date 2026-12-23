// SPDX-License-Identifier: AGPL-3.0-only
//! `C_NPC_CONTACT`, `C_DIALOG`, and `C_COMPLETE_QUEST` dispatch: builds NPC menus, advances
//! quest conversations/branches/turn-ins, and opens shop, bank, or skill trainer windows.

use tera_assets::TravelMenu;

use crate::handlers::{broker, currency_shop};

use super::*;

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let user = visit.game_id();
    if visit.vitals().hp <= 0 || visit.flying() {
        return visit.dialogs.close(user);
    }
    let (zone, xyz) = visit.location();
    let who = visit.applicant();
    if code == opcode::C_COMPLETE_QUEST {
        // The client only asks whether the quest is completed
        // (a repeatable quest that is active again is not); turn-ins go through the
        // NPC conversation.
        let request = C_COMPLETE_QUEST::decode(packet)?;
        let quest_id = i32::try_from(request.QuestId).map_err(|_| tera_protocol::invalid())?;
        let rows = quests::cached_journal(db.clone(), visit).await?;
        let completed = rows.iter().any(|row| row.id == quest_id && row.completed);
        return Ok(vec![
            S_COMPLETE_QUEST {
                Completed: completed,
            }
            .encode()?,
        ]);
    }
    if code == opcode::C_NPC_CONTACT && packet.len() == 12 {
        let actor_id = C_NPC_CONTACT::decode(packet)?.GameId;
        visit.dialogs.document = None;
        visit.dialogs.active = None;
        visit.dialogs.partner = None;
        let Some((source, contact)) = visit
            .dialogs
            .actors
            .iter()
            .find(|actor| actor.game_id == actor_id)
            .map(|actor| (actor.source, actor.npc))
        else {
            return Ok(Vec::new());
        };
        if !Dialogs::source_in_range(&catalog, source, zone, xyz) {
            return Ok(Vec::new());
        }
        // GF can target the floating arrow with F instead of the visual actor below it.
        if let ActorSource::WorldNpc { xyz: marker, .. } = source
            && let Some(npc) = catalog.combat.npc(contact)
            && crate::npcs::is_objective_arrow(npc)
        {
            return work_objects::prepare_arrow(visit, &catalog, npc, marker);
        }
        if let Some(work_frames) = work_objects::prepare_visual_npc(visit, contact)? {
            return Ok(work_frames);
        }
        // Quest conversations wait in the NPC's menu, as in the official flow: the player
        // picks the quest, and only then does its talk objective count.
        let before = quests::cached_journal(db.clone(), visit).await?;
        let stories: Vec<Choice> = before
            .iter()
            .filter(|row| !row.completed)
            .filter_map(|row| {
                let quest = catalog.quest(row.id)?;
                let task = quest.story_dialog(row.terminal_task.unwrap_or(row.step), contact)?;
                Some(Choice::Story {
                    quest: quest.quest_id,
                    task: task.id,
                    text: task.dialog_text_for(contact),
                })
            })
            .take(5)
            .collect();
        let deferred: Vec<i32> = stories
            .iter()
            .filter_map(|choice| match choice {
                Choice::Story { quest, .. } => Some(*quest),
                _ => None,
            })
            .collect();
        let mut frames = credit_contact_objectives(
            db.clone(),
            catalog.clone(),
            visit,
            contact,
            ContactCredit::Contact {
                deferred: deferred.clone(),
            },
        )
        .await?;
        let snapshot = quests::cached_journal(db.clone(), visit).await?;
        frames.extend(visit.dialogs.reconcile_markers(&catalog, &snapshot, who)?);
        let (offers, offer_buttons) = build_choices(&catalog, contact, &snapshot, who);
        let mut choices = Vec::new();
        let mut buttons = Vec::new();
        for story in stories {
            let Choice::Story { quest, .. } = story else {
                continue;
            };
            let title = catalog.quest(quest).map_or_else(
                || format!("Quest {quest}"),
                |journal| safe_title(&journal.title, quest),
            );
            let state = catalog
                .quest(quest)
                .zip(match story {
                    Choice::Story { task, .. } => Some(task),
                    _ => None,
                })
                .and_then(|(journal, task)| journal.task(task))
                .map_or(QuestButton::Active, |task| {
                    if task.reward_group != 0 {
                        QuestButton::TurnIn
                    } else {
                        QuestButton::Active
                    }
                });
            let kind = catalog
                .quest(quest)
                .map_or(OPTION_BUTTON, |journal| quest_button(journal, state));
            choices.push(story);
            buttons.push(button(&title, choices.len() as u32, kind));
        }
        // A quest with a conversation here is turned in, or branches, inside that conversation.
        for (choice, mut entry) in offers.into_iter().zip(offer_buttons) {
            let in_story = match choice {
                Choice::TurnIn(id) | Choice::Branch { quest: id, .. } => deferred.contains(&id),
                _ => false,
            };
            if choices.len() >= 5 || in_story {
                continue;
            }
            choices.push(choice);
            entry.Id = choices.len() as u32;
            entry.Index = entry.Id;
            buttons.push(entry);
        }
        push_source_entries(
            &catalog,
            contact,
            source,
            &snapshot,
            &mut choices,
            &mut buttons,
        );
        let reward_quest = choices.iter().find_map(|choice| match choice {
            Choice::TurnIn(id) => catalog
                .quest(*id)
                .zip(snapshot.iter().find(|row| row.id == *id)),
            _ => None,
        });
        let rewards = reward_quest
            .map(|(quest, row)| {
                dialog_reward(
                    quest,
                    row.terminal_task.unwrap_or(row.step),
                    visit.character().Class,
                )
            })
            .into_iter()
            .collect();
        visit.dialogs.next_id = visit.dialogs.next_id.wrapping_add(1).max(1);
        let dialog_id = visit.dialogs.next_id;
        for (choice, entry) in choices.iter().zip(buttons.iter_mut()) {
            if let Some(quest) = choice.quest() {
                entry.Id = quest as u32;
            }
        }
        let text_id = source_dialog_text_id(&catalog, source);
        visit.dialogs.active = Some(Dialog {
            conversation: Arc::new(()),
            actor: actor_id,
            npc: contact,
            source,
            choices,
            id: dialog_id,
            text_id,
        });
        frames.push(
            S_DIALOG {
                Buttons: buttons,
                QuestRewards: rewards,
                GameId: actor_id,
                Type: MENU_DIALOG,
                Key1: contact.template_id,
                Key2: u32::from(contact.hunting_zone_id),
                TextId: text_id,
                Id: dialog_id,
                ..Default::default()
            }
            .encode()?,
        );
        return Ok(frames);
    }

    if code == opcode::C_DIALOG && packet.len() == 28 {
        let request = C_DIALOG::decode(packet)?;
        if visit.dialogs.document == Some(request.Id) {
            return visit.dialogs.close(user);
        }
        let Some(current) = visit.dialogs.active.as_ref() else {
            return Ok(Vec::new());
        };
        // The client may answer a quest entry or destination with its button ID instead of its
        // position.
        let mut request = request;
        if request.Index as usize > current.choices.len() + 1
            && let Some(position) = current
                .choices
                .iter()
                .position(|choice| choice.button_id() == Some(request.Index))
        {
            request.Index = position as u32 + 1;
        }
        if request.Id != current.id
            || request.Index == 0
            || request.Index as usize > current.choices.len() + 1
            || !visit
                .dialogs
                .actors
                .iter()
                .any(|actor| actor.game_id == current.actor && actor.npc == current.npc)
            || !Dialogs::source_in_range(&catalog, current.source, zone, xyz)
        {
            return Ok(Vec::new());
        }
        let Some(dialog) = visit.dialogs.active.take() else {
            return Ok(Vec::new());
        };
        let closing_partner = DialogPartner {
            actor: dialog.actor,
            world: matches!(dialog.source, ActorSource::WorldNpc { .. }),
            dialog_id: dialog.id,
            text_id: dialog.text_id,
        };
        let mut frames = Vec::new();
        if (request.Index as usize) <= dialog.choices.len() {
            match dialog.choices[request.Index as usize - 1] {
                Choice::Shop(index) => {
                    if let Some(storefront) = catalog.storefronts().get(index) {
                        frames.extend(merchant::open(storefront, visit)?);
                    }
                }
                Choice::WorldShop => {
                    let (shop_zone, shop_xyz) = match dialog.source {
                        ActorSource::WorldNpc { zone, xyz } => (zone, xyz),
                        _ => (zone, xyz),
                    };
                    let name = catalog
                        .combat
                        .npc(dialog.npc)
                        .map(|npc| npc.name.clone())
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or_else(|| "Merchant".to_owned());
                    let goods = tera_assets::merchant_items(
                        dialog.npc.hunting_zone_id,
                        dialog.npc.template_id,
                    );
                    let storefront = tera_datacenter::Storefront::for_merchant_goods(
                        name.clone(),
                        shop_zone,
                        shop_xyz,
                        goods,
                    )
                    .unwrap_or_else(|| {
                        tera_datacenter::Storefront::for_world_merchant(
                            name,
                            shop_zone,
                            shop_xyz,
                            catalog.shop_items(),
                        )
                    });
                    frames.extend(merchant::open(&storefront, visit)?);
                }
                Choice::CurrencyShop => {
                    let npc = dialog.npc;
                    if let ActorSource::WorldNpc { zone, xyz } = dialog.source
                        && let Some(shop) =
                            tera_assets::merchant_shop(npc.hunting_zone_id, npc.template_id)
                    {
                        let place = currency_shop::Place {
                            zone,
                            xyz,
                            range: NPC_RANGE,
                        };
                        frames.extend(
                            currency_shop::at_merchant(db.clone(), &catalog, visit, shop, place)
                                .await?,
                        );
                    }
                }
                Choice::Banker => {
                    frames.extend(
                        inventory::open_warehouse_dialog(db.clone(), catalog.clone(), visit)
                            .await?,
                    );
                }
                Choice::Broker => frames.extend(broker::open(visit)?),
                Choice::SkillTrainer => {
                    frames.extend(journal::skills(db.clone(), catalog.clone(), visit).await?);
                }
                Choice::FoundGuild => {
                    frames.push(
                        S_NPC_MENU_SELECT {
                            Type: FOUND_GUILD_MENU,
                        }
                        .encode()?,
                    );
                }
                Choice::ViewOffer(quest_id) => {
                    if let Some(packet) = open_offer(&catalog, visit, dialog, quest_id)? {
                        return Ok(vec![packet]);
                    }
                }
                Choice::Accept(quest_id) => {
                    if let Some(started) = start_quest(
                        db.clone(),
                        catalog.clone(),
                        visit,
                        quest_id,
                        QuestOrigin::Npc(dialog.npc),
                    )
                    .await?
                    {
                        frames.extend(started);
                    }
                }
                Choice::TurnIn(quest_id) => {
                    if turn_in(db, catalog, visit, &dialog, quest_id, &mut frames).await? {
                        return Ok(frames);
                    }
                }
                Choice::Confirm { quest, task } => {
                    frames.extend(
                        credit_contact_objectives(
                            db.clone(),
                            catalog.clone(),
                            visit,
                            dialog.npc,
                            ContactCredit::Story { quest, task },
                        )
                        .await?,
                    );
                    let snapshot = quests::cached_journal(db.clone(), visit).await?;
                    frames.extend(visit.dialogs.reconcile_markers(&catalog, &snapshot, who)?);
                    let row = snapshot
                        .iter()
                        .find(|row| row.id == quest && !row.completed);
                    let journal = catalog.quest(quest);
                    if journal
                        .zip(row)
                        .is_some_and(|(journal, row)| ends_here(journal, row, dialog.npc))
                    {
                        if turn_in(db, catalog, visit, &dialog, quest, &mut frames).await? {
                            return Ok(frames);
                        }
                    } else if let Some(next) = journal.zip(row).and_then(|(journal, row)| {
                        journal
                            .story_dialog(row.step, dialog.npc)
                            .filter(|next| row.step > 0 && next.id != task)
                    }) {
                        // The next step continues the conversation with the same NPC.
                        let (next, text) = (next.id, next.dialog_text_for(dialog.npc));
                        frames.extend(
                            open_story(db, catalog, visit, dialog, quest, next, text).await?,
                        );
                        return Ok(frames);
                    }
                }
                Choice::Branch { quest, step, next } => {
                    frames.extend(
                        credit_contact_objectives(
                            db.clone(),
                            catalog.clone(),
                            visit,
                            dialog.npc,
                            ContactCredit::Branch { quest, step, next },
                        )
                        .await?,
                    );
                    frames.extend(refresh_markers(db, catalog, visit).await?);
                }
                Choice::Journey(menu) => {
                    frames.push(journeys::selected(menu)?);
                    match menu {
                        TravelMenu::Teleport(list) => {
                            if let Some(page) = journeys::open_list(&catalog, visit, dialog, list)?
                            {
                                frames.push(page);
                                return Ok(frames);
                            }
                        }
                        TravelMenu::Camp(menu) => {
                            frames.extend(crate::handlers::travel::camps::open(visit, menu)?);
                        }
                        TravelMenu::Pegasus(menu) => {
                            let (db, catalog) = (db.clone(), catalog.clone());
                            frames.extend(
                                crate::handlers::travel::pegasus::open(db, catalog, visit, menu)
                                    .await?,
                            );
                        }
                    }
                }
                Choice::Destination(entry) => {
                    visit.dialogs.partner = Some(closing_partner);
                    frames.push(
                        S_DIALOG_CLOSE {
                            Id: closing_partner.dialog_id,
                        }
                        .encode()?,
                    );
                    frames.extend(journeys::depart(db, &catalog, npcs, visit, entry).await?);
                    return Ok(frames);
                }
                Choice::Story { quest, task, text } => {
                    frames.extend(open_story(db, catalog, visit, dialog, quest, task, text).await?);
                    return Ok(frames);
                }
            }
        }
        visit.dialogs.partner = Some(closing_partner);
        frames.push(
            S_DIALOG_CLOSE {
                Id: closing_partner.dialog_id,
            }
            .encode()?,
        );
        return Ok(frames);
    }
    Ok(Vec::new())
}
