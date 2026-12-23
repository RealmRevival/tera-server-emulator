// SPDX-License-Identifier: AGPL-3.0-only
//! Journeys in an NPC's menu: teleport lists, which open as a second dialogue page, camps and
//! Pegasus flights.

use tera_assets::{TeleportEntry, TravelMenu};
use tera_database::Fare;
use tera_datacenter::{TeleportCondition, TeleportDestination};

use super::*;
use crate::social::system_message;

/// Dialog type of a teleport list.
const TELEPORT_DIALOG: u32 = 5;
/// Button types of its entries.
const PLACE_BUTTON: u32 = 1;
const DUNGEON_BUTTON: u32 = 2;

/// The destinations of the teleport list `list` that players can choose.
fn destinations(
    catalog: &RuntimeCatalog,
    list: i32,
) -> impl Iterator<Item = (TeleportEntry, &TeleportDestination)> {
    let entries = tera_assets::teleport_list(list).iter();
    let placed = entries.filter(|entry| entry.place.is_some());
    let known = placed.filter_map(|&entry| {
        let destination = catalog.teleport_destination(entry.destination)?;
        Some((entry, destination))
    });
    known.filter(|(_, destination)| destination.is_offered())
}

/// The menu entry for the journey `contact` offers, if any. A list on which nothing can be
/// chosen is none.
pub(super) fn entry(catalog: &RuntimeCatalog, contact: QuestNpc) -> Option<(Choice, &'static str)> {
    let menu = tera_assets::travel_menu(contact.hunting_zone_id, contact.template_id)?;
    let label = match menu {
        TravelMenu::Teleport(list) if destinations(catalog, list).next().is_none() => return None,
        TravelMenu::Teleport(_) => "Teleport",
        TravelMenu::Camp(_) => "Travel to a Camp",
        TravelMenu::Pegasus(_) => "Fly by Pegasus",
    };
    Some((Choice::Journey(menu), label))
}

/// `S_NPC_MENU_SELECT`, which precedes the effect of a chosen entry.
pub(super) fn selected(menu: TravelMenu) -> io::Result<Vec<u8>> {
    S_NPC_MENU_SELECT {
        Type: match menu {
            TravelMenu::Teleport(_) => 19,
            TravelMenu::Camp(_) => 23,
            TravelMenu::Pegasus(_) => 12,
        },
    }
    .encode()
}

/// Turns the menu into the page of the teleport list `list`. `None` when nothing on it can be
/// chosen: destinations of a festival show only while it runs, and none does, and those whose
/// place nobody knows never do.
pub(super) fn open_list(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    dialog: Dialog,
    list: i32,
) -> io::Result<Option<Vec<u8>>> {
    let mut choices = Vec::new();
    let mut buttons = Vec::new();
    for (entry, destination) in destinations(catalog, list) {
        choices.push(Choice::Destination(entry));
        buttons.push(DialogButtonEntry {
            Id: entry.destination as u32,
            ..button(
                &destination.name,
                choices.len() as u32,
                if destination.dungeon {
                    DUNGEON_BUTTON
                } else {
                    PLACE_BUTTON
                },
            )
        });
    }
    if choices.is_empty() {
        return Ok(None);
    }
    visit.dialogs.next_id = visit.dialogs.next_id.wrapping_add(1).max(1);
    let id = visit.dialogs.next_id;
    let page = S_DIALOG {
        Buttons: buttons,
        GameId: dialog.actor,
        Type: TELEPORT_DIALOG,
        Key1: dialog.npc.template_id,
        Key2: u32::from(dialog.npc.hunting_zone_id),
        TextId: dialog.text_id,
        Id: id,
        ..Default::default()
    }
    .encode()?;
    visit.dialogs.active = Some(Dialog {
        id,
        choices,
        ..dialog
    });
    Ok(Some(page))
}

/// Takes the fare of a destination, any one of its conditions, and teleports the player.
/// Dungeons take theirs at the entrance.
pub(super) async fn depart(
    db: Database,
    catalog: &RuntimeCatalog,
    npcs: &crate::npcs::WorldNpcs,
    visit: &mut Visit,
    entry: TeleportEntry,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.active_skill_id().is_some() {
        return system_message("SMT_CANNOT_MAKE_CONTRACT", &[]);
    }
    if visit.combat.in_combat() {
        return system_message("SMT_CANNOT_TELEPORT_DURING_BATTLE", &[]);
    }
    let Some(destination) = catalog.teleport_destination(entry.destination) else {
        return Ok(Vec::new());
    };
    let Some((xyz, heading)) = entry.place else {
        return system_chat("The way to this destination is not known yet.");
    };
    // The way out of a matched party's dungeon leads back to where the player came from.
    if visit.in_party_dungeon() && destination.continent != visit.location().0 {
        return crate::dungeons::leave(db, visit).await;
    }
    // Whoever cannot begin a run need not go there first.
    if let Some(refusal) =
        crate::dungeons::refusal(db.clone(), catalog, npcs, visit, destination.continent).await?
    {
        return Ok(refusal);
    }
    let fares: Vec<Fare> = destination
        .conditions
        .iter()
        .filter(|_| !destination.dungeon)
        .filter_map(|condition| match *condition {
            TeleportCondition::Gold(price) => Some(Fare::Gold(i64::from(price))),
            TeleportCondition::Item(item) => Some(Fare::Item { item, db_id: None }),
            TeleportCondition::Festival(_) => None,
        })
        .collect();
    let missing = fares.last().copied();
    let place = (destination.continent, xyz);
    match crate::teleports::travel_for(db, visit, place, heading, fares).await? {
        Some(frames) => Ok(frames),
        None => match missing {
            Some(Fare::Item { item, .. }) => system_message(
                "SMT_TELEPORT_CANNOT_TELEPORT_NO_HAVE_ITEM",
                &[("ItemName", &format!("@item:{item}"))],
            ),
            _ => system_message("SMT_INVEN_NOT_ENOUGH_MONEY", &[]),
        },
    }
}
