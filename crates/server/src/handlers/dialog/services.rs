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

/// What the shop of the world NPC `npc` sells for gold; `None` without goods, whatever its title.
pub(super) fn world_shop(
    catalog: &RuntimeCatalog,
    npc: QuestNpc,
    zone: i32,
    xyz: [f32; 3],
) -> Option<tera_datacenter::Storefront> {
    let goods = tera_assets::merchant_items(npc.hunting_zone_id, npc.template_id);
    let name = catalog.combat.npc(npc).map(|npc| npc.name.clone());
    let name = name.filter(|name| !name.trim().is_empty());
    let name = name.unwrap_or_else(|| "Merchant".to_owned());
    tera_datacenter::Storefront::for_merchant_goods(name, zone, xyz, goods)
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
        buttons.push(button(labels::SHOP, choices.len() as u32, OPTION_BUTTON));
    }
    if matches!(source, ActorSource::WorldNpc { .. }) {
        let flags = catalog.villager_services(contact);
        let (zone, template) = (contact.hunting_zone_id, contact.template_id);
        let other = tera_assets::merchant_shop(zone, template).is_some();
        // By the goods, not by a title: many merchants have none, and some with one sell nothing.
        let goods = !tera_assets::merchant_items(zone, template).is_empty();
        if other && choices.len() < 5 {
            choices.push(Choice::CurrencyShop);
            buttons.push(button(labels::SHOP, choices.len() as u32, OPTION_BUTTON));
        }
        if goods && choices.len() < 5 {
            choices.push(Choice::WorldShop);
            buttons.push(button(labels::SHOP, choices.len() as u32, OPTION_BUTTON));
        }
        if flags & tera_datacenter::VILLAGER_SERVICE_BANKER != 0 && choices.len() < 5 {
            choices.push(Choice::Banker);
            buttons.push(button(labels::BANK, choices.len() as u32, OPTION_BUTTON));
        }
        if flags & tera_datacenter::VILLAGER_SERVICE_BROKER != 0 && choices.len() < 5 {
            choices.push(Choice::Broker);
            buttons.push(button(labels::BROKER, choices.len() as u32, OPTION_BUTTON));
        }
        if let Some((board, name)) = tera_assets::board(zone, template)
            && choices.len() < 5
        {
            choices.push(Choice::Board(board));
            buttons.push(button(name, choices.len() as u32, OPTION_BUTTON));
        }
        healers::push_entries(contact, choices, buttons);
        if tera_assets::teaches_skills(zone, template) && choices.len() < 5 {
            choices.push(Choice::SkillTrainer);
            buttons.push(button(
                labels::LEARN_SKILLS,
                choices.len() as u32,
                OPTION_BUTTON,
            ));
        }
        if tera_assets::founds_guilds(contact.hunting_zone_id, contact.template_id)
            && choices.len() < 5
        {
            choices.push(Choice::FoundGuild);
            buttons.push(button(
                labels::FOUND_GUILD,
                choices.len() as u32,
                OPTION_BUTTON,
            ));
        }
    }
    for service in source_services(catalog, source) {
        let (choice, label) = match service {
            QuestActorService::Banker => (Choice::Banker, labels::BANK),
            QuestActorService::SkillTrainer => (Choice::SkillTrainer, labels::LEARN_SKILLS),
        };
        if choices.len() >= 5 {
            break;
        }
        choices.push(choice);
        buttons.push(button(label, choices.len() as u32, OPTION_BUTTON));
    }
    let quests = tera_assets::journey_quests(contact.hunting_zone_id, contact.template_id);
    let offered = quests.is_empty()
        || rows
            .iter()
            .any(|row| quests.contains(&row.id) && !row.completed);
    if offered {
        push_journey(catalog, contact, choices, buttons);
    }
}

/// Offers the guild bank beside the personal one, to members of a guild that has a bank.
pub(super) fn push_guild_bank(
    visit: &Visit,
    choices: &mut Vec<Choice>,
    buttons: &mut Vec<DialogButtonEntry>,
) {
    let banker = choices
        .iter()
        .any(|choice| matches!(choice, Choice::Banker));
    if banker && visit.has_guild_bank() && choices.len() < 5 {
        choices.push(Choice::GuildBank);
        buttons.push(button(
            labels::GUILD_BANK,
            choices.len() as u32,
            OPTION_BUTTON,
        ));
    }
}

/// Appends the journey of an NPC, within the same limit.
fn push_journey(
    catalog: &RuntimeCatalog,
    contact: QuestNpc,
    choices: &mut Vec<Choice>,
    buttons: &mut Vec<DialogButtonEntry>,
) {
    if choices.len() < 5
        && let Some((choice, label)) = journeys::entry(catalog, contact)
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

/// The goods for gold in the shop that `npc` offers in its menu; `None` when it offers none.
#[cfg(test)]
pub(crate) fn sold_by(catalog: &RuntimeCatalog, npc: QuestNpc) -> Option<Vec<u32>> {
    let (zone, xyz) = (5, [0.0; 3]);
    let source = ActorSource::WorldNpc { zone, xyz };
    let (mut choices, mut buttons) = (Vec::new(), Vec::new());
    push_source_entries(catalog, npc, source, &[], &mut choices, &mut buttons);
    let offers = |choice: &Choice| matches!(choice, Choice::WorldShop);
    let shop = world_shop(catalog, npc, zone, xyz).filter(|_| choices.iter().any(offers))?;
    Some(shop.offers().map(|(item, _)| item).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn npc(hunting_zone_id: u16, template_id: u32) -> QuestNpc {
        QuestNpc {
            hunting_zone_id,
            template_id,
        }
    }

    #[test]
    fn whoever_has_goods_sells_them_without_a_title() {
        let temp = tempfile::tempdir().unwrap();
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        // The craft shops of Velika and Highwatch, of whom the client data gives only the name.
        for (zone, template) in [(63, 1193), (63, 1199), (183, 2007), (183, 2010)] {
            let goods = tera_assets::merchant_items(zone, template).iter();
            let goods: Vec<_> = goods.map(|good| good.item_id).collect();
            assert!(!goods.is_empty());
            assert_eq!(sold_by(&catalog, npc(zone, template)), Some(goods));
        }
        assert_eq!(sold_by(&catalog, npc(183, 1)), None);
        // Who takes points has no second shop with general goods.
        assert_eq!(sold_by(&catalog, npc(183, 2058)), None);
        assert_eq!(sold_by(&catalog, npc(83, 1011)), None);
    }

    /// Whoever stands in the world and offers a journey leads somewhere, and whoever has skills to
    /// teach offers them.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn every_journey_in_the_world_leads_somewhere() {
        use tera_assets::TravelMenu;
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let mut catalog = RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let standing: std::collections::BTreeSet<_> = catalog
            .combat
            .all_spawns()
            .map(|(_, spawn)| (spawn.npc.hunting_zone_id, spawn.npc.template_id))
            .collect();
        let (mut led, mut trainers, mut nowhere, mut silent) = (0, 0, Vec::new(), Vec::new());
        for (zone, template) in standing {
            let source = ActorSource::WorldNpc {
                zone: 5,
                xyz: [0.0; 3],
            };
            let (mut choices, mut buttons) = (Vec::new(), Vec::new());
            let who = npc(zone, template);
            push_source_entries(&catalog, who, source, &[], &mut choices, &mut buttons);
            if tera_assets::teaches_skills(zone, template) {
                let teaches = |choice: &Choice| matches!(choice, Choice::SkillTrainer);
                trainers += 1;
                if !choices.iter().any(teaches) {
                    silent.push((zone, template));
                }
            }
            for choice in choices {
                let Choice::Journey(menu) = choice else {
                    continue;
                };
                let leads = match menu {
                    TravelMenu::Teleport(list) => {
                        tera_assets::teleport_list(list).iter().any(|entry| {
                            let to = catalog.teleport_destination(entry.destination);
                            to.is_some_and(|to| to.is_offered())
                        })
                    }
                    TravelMenu::Camp(menu) => !tera_assets::camp_menu(menu).is_empty(),
                    TravelMenu::Pegasus(menu) => {
                        let mut routes = tera_assets::pegasus_routes().iter();
                        routes.any(|route| route.menu == menu)
                    }
                };
                if leads {
                    led += 1;
                } else {
                    nowhere.push((zone, template));
                }
            }
        }
        println!("{led} journeys, {trainers} trainers; nowhere: {nowhere:?}");
        assert!(silent.is_empty(), "{silent:?}");
        assert!(nowhere.is_empty(), "{nowhere:?}");
    }

    /// Every merchant that stands in the world offers its goods in its menu.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn every_merchant_in_the_world_sells_its_goods() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let mut catalog = RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let standing: std::collections::BTreeSet<_> = catalog
            .combat
            .all_spawns()
            .map(|(_, spawn)| (spawn.npc.hunting_zone_id, spawn.npc.template_id))
            .collect();
        let (mut with, mut wrong) = (0, Vec::new());
        for (zone, template) in standing {
            let goods = tera_assets::merchant_items(zone, template).iter();
            let goods: std::collections::BTreeSet<_> = goods.map(|good| good.item_id).collect();
            let sold = sold_by(&catalog, npc(zone, template));
            let sold = sold.map(|sold| sold.into_iter().collect::<std::collections::BTreeSet<_>>());
            // The gold test counts the goods of the table, so nobody may sell anything else.
            if sold.clone().unwrap_or_default() != goods {
                let beyond = sold.unwrap_or_default();
                let beyond: Vec<_> = beyond.difference(&goods).copied().collect();
                wrong.push((zone, template, beyond));
            } else if sold.is_some() {
                with += 1;
            }
        }
        println!("{with} merchants sell their goods");
        assert!(with > 40);
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn world_npcs_expose_merchant_and_banker_menu_options_from_villager_services() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("villager_services.json"),
            r#"[
                {"HuntingZoneId":599,"TemplateId":158,"Services":1,"Title":"Merchant"},
                {"HuntingZoneId":83,"TemplateId":1011,"Services":1,"Title":"Shard Merchant"},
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
        assert_eq!(buttons[0].Text, labels::SHOP);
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
        assert_eq!(buttons[0].Text, labels::BANK);
        assert!(matches!(choices[0], Choice::Banker));
    }
}
