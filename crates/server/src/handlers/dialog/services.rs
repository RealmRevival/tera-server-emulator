// SPDX-License-Identifier: AGPL-3.0-only
//! Service menu entries (merchant shop, personal warehouse banker, and tactics skill trainer)
//! for storefronts, quest actors, and world NPCs from `villager_services.json`.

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
    contact: QuestNpc,
    source: ActorSource,
    rows: &[SavedQuest],
    choices: &mut Vec<Choice>,
    buttons: &mut Vec<DialogButtonEntry>,
) {
    if let ActorSource::Storefront(index) = source
        && choices.len() < 5
    {
        choices.push(Choice::Shop(index));
        buttons.push(button("Open Shop", choices.len() as u32, OPTION_BUTTON));
    }
    if matches!(source, ActorSource::WorldNpc { .. }) {
        let flags = catalog.villager_services(contact);
        let (zone, template) = (contact.hunting_zone_id, contact.template_id);
        let other = tera_assets::merchant_shop(zone, template).is_some();
        // Without goods of its own a merchant sells general ones, but not next to its real shop.
        let gold = !other || !tera_assets::merchant_items(zone, template).is_empty();
        if other && choices.len() < 5 {
            choices.push(Choice::CurrencyShop);
            buttons.push(button("Open Shop", choices.len() as u32, OPTION_BUTTON));
        }
        if flags & tera_datacenter::VILLAGER_SERVICE_MERCHANT != 0 && gold && choices.len() < 5 {
            choices.push(Choice::WorldShop);
            buttons.push(button("Open Shop", choices.len() as u32, OPTION_BUTTON));
        }
        if flags & tera_datacenter::VILLAGER_SERVICE_BANKER != 0 && choices.len() < 5 {
            choices.push(Choice::Banker);
            buttons.push(button("Open Bank", choices.len() as u32, OPTION_BUTTON));
        }
        if flags & tera_datacenter::VILLAGER_SERVICE_BROKER != 0 && choices.len() < 5 {
            choices.push(Choice::Broker);
            buttons.push(button("Trade Broker", choices.len() as u32, OPTION_BUTTON));
        }
        if flags & tera_datacenter::VILLAGER_SERVICE_SKILL_TRAINER != 0 && choices.len() < 5 {
            choices.push(Choice::SkillTrainer);
            buttons.push(button(
                "Tactics & Skills",
                choices.len() as u32,
                OPTION_BUTTON,
            ));
        }
        if tera_assets::founds_guilds(contact.hunting_zone_id, contact.template_id)
            && choices.len() < 5
        {
            choices.push(Choice::FoundGuild);
            buttons.push(button("Create Guild", choices.len() as u32, OPTION_BUTTON));
        }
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
    let offered = tera_assets::journey_quest(contact.hunting_zone_id, contact.template_id)
        .is_none_or(|quest| rows.iter().any(|row| row.id == quest && !row.completed));
    if offered {
        push_journey(contact, choices, buttons);
    }
}

/// Appends the journey of an NPC, within the same limit.
fn push_journey(
    contact: QuestNpc,
    choices: &mut Vec<Choice>,
    buttons: &mut Vec<DialogButtonEntry>,
) {
    if choices.len() < 5
        && let Some((choice, label)) = journeys::entry(contact)
    {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_npcs_expose_merchant_and_banker_menu_options_from_villager_services() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("villager_services.json"),
            r#"[
                {"HuntingZoneId":599,"TemplateId":158,"Services":1,"Title":"Merchant"},
                {"HuntingZoneId":599,"TemplateId":159,"Services":2,"Title":"Banker"}
            ]"#,
        )
        .unwrap();
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let source = ActorSource::WorldNpc {
            zone: 5,
            xyz: [0.0; 3],
        };
        let mut choices = Vec::new();
        let mut buttons = Vec::new();
        push_source_entries(
            &catalog,
            QuestNpc {
                hunting_zone_id: 599,
                template_id: 158,
            },
            source,
            &[],
            &mut choices,
            &mut buttons,
        );
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].Text, "Open Shop");
        assert!(matches!(choices[0], Choice::WorldShop));

        choices.clear();
        buttons.clear();
        push_source_entries(
            &catalog,
            QuestNpc {
                hunting_zone_id: 599,
                template_id: 159,
            },
            source,
            &[],
            &mut choices,
            &mut buttons,
        );
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].Text, "Open Bank");
        assert!(matches!(choices[0], Choice::Banker));
    }
}
