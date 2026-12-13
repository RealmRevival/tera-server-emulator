// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub(super) fn source_dialog_text_id(catalog: &RuntimeCatalog, source: ActorSource) -> u32 {
    match source {
        ActorSource::Storefront(index) => catalog
            .storefronts()
            .get(index)
            .map_or(0, |storefront| storefront.dialogue_text_id()),
        ActorSource::QuestActor(index) => catalog
            .quest_actor(index)
            .map_or(0, |actor| actor.dialogue_text_id()),
        ActorSource::WorldNpc { .. } => 1,
    }
}

/// Appends the source's shop and service entries after its quest entries, within the menu's
/// five-button limit.
pub(super) fn push_source_entries(
    catalog: &RuntimeCatalog,
    source: ActorSource,
    choices: &mut Vec<Choice>,
    buttons: &mut Vec<DialogButtonEntry>,
) {
    if let ActorSource::Storefront(index) = source
        && choices.len() < 5
    {
        choices.push(Choice::Shop(index));
        buttons.push(button("Open Shop", choices.len() as u32, OPTION_BUTTON));
    }
    for service in source_services(catalog, source) {
        let (choice, label) = match service {
            QuestActorService::Banker => (Choice::Banker, "Open Bank"),
            QuestActorService::SkillTrainer => (Choice::SkillTrainer, "Tactics & Skills"),
        };
        if choices.len() >= 5 {
            break;
        }
        choices.push(choice);
        buttons.push(button(label, choices.len() as u32, OPTION_BUTTON));
    }
}

fn source_services(catalog: &RuntimeCatalog, source: ActorSource) -> Vec<QuestActorService> {
    match source {
        ActorSource::Storefront(_) | ActorSource::WorldNpc { .. } => Vec::new(),
        ActorSource::QuestActor(index) => catalog
            .quest_actor(index)
            .map_or_else(Vec::new, |actor| actor.services().to_vec()),
    }
}
