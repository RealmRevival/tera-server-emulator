// SPDX-License-Identifier: AGPL-3.0-only
//! Which continents players can get to, by the journeys this server offers.

use super::*;
use crate::TeleportCondition;
use tera_assets::TravelMenu;

/// A journey: the continent it starts in, or `None` for one from anywhere, and where it ends.
type Way = (Option<i32>, i32);

/// The continents the `ways` lead to, one after another.
fn reached(ways: &HashSet<Way>) -> HashSet<i32> {
    let mut reached = HashSet::new();
    loop {
        let before = reached.len();
        for &(from, to) in ways {
            if from.is_none_or(|from| reached.contains(&from)) {
                reached.insert(to);
            }
        }
        if reached.len() == before {
            return reached;
        }
    }
}

impl RuntimeCatalog {
    /// The continents with an entrance a player can take at any time. Teleports of a GM, and
    /// those a quest makes once, are none.
    pub fn reachable_continents(&self) -> HashSet<i32> {
        reached(&self.ways())
    }

    /// Every journey between continents. **A new kind of entrance belongs in here**: requests
    /// for monsters behind it are handed out as soon as it is.
    fn ways(&self) -> HashSet<Way> {
        let mut ways: HashSet<Way> = HashSet::new();
        // The Village Atlas works anywhere, and a Pegasus flies between the same towns.
        ways.extend(self.villages().iter().map(|town| (None, town.continent)));
        let doors = tera_assets::doors().iter();
        ways.extend(doors.map(|door| (Some(door.zone), door.to_zone)));
        // The NPCs of the client's map, and those that stand in a dungeon from the start.
        let events = self.combat.dungeon_events();
        let standing = events.standing_npcs().filter(|&(continent, npc)| {
            let own = self.combat.hunting_zones(continent);
            own.contains(&npc.hunting_zone_id)
        });
        let mapped = self
            .combat
            .all_spawns()
            .map(|(zone, spawn)| (zone, spawn.npc));
        for (continent, npc) in mapped.chain(standing) {
            // Such a journey is there for a quest and not at any time.
            if !tera_assets::journey_quests(npc.hunting_zone_id, npc.template_id).is_empty() {
                continue;
            }
            match tera_assets::travel_menu(npc.hunting_zone_id, npc.template_id) {
                Some(TravelMenu::Teleport(list)) => {
                    let known = tera_assets::teleport_list(list).iter();
                    let known = known.filter(|entry| entry.place.is_some());
                    let destinations = known
                        .filter_map(|entry| self.teleport_destination(entry.destination))
                        .filter(|destination| destination.is_offered());
                    ways.extend(destinations.map(|to| (Some(continent), to.continent)));
                }
                Some(TravelMenu::Camp(menu)) => {
                    let camps = tera_assets::camp_menu(menu).iter();
                    ways.extend(camps.map(|camp| (Some(continent), camp.continent)));
                }
                // Those of the towns, see above.
                Some(TravelMenu::Pegasus(_)) | None => {}
            }
        }
        // The matching window opens anywhere.
        ways.extend(self.offered_dungeons().map(|dungeon| (None, dungeon.id)));
        ways.retain(|&(_, to)| !is_closed(to));
        ways
    }
}

fn is_closed(continent: i32) -> bool {
    tera_assets::dungeon_rule(continent).is_some_and(|rule| rule.is_closed())
}

impl TeleportDestination {
    /// Destinations of a festival show only while it runs, and none does. Dungeons whose level
    /// nobody reaches do not show either.
    pub fn is_offered(&self) -> bool {
        let festival =
            |condition: &TeleportCondition| matches!(condition, TeleportCondition::Festival(_));
        !self.conditions.iter().any(festival) && !is_closed(self.continent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// An entrance opens nothing where the dungeon admits nobody, where the client lacks its
    /// monsters (9028), or while it is there only for a quest (9036).
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn no_way_leads_where_nobody_can_go() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let mut catalog = RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let reachable = catalog.reachable_continents();
        let rules = tera_assets::dungeon_rules().iter();
        let closed: Vec<_> = rules.filter(|rule| rule.is_closed()).collect();
        assert!(closed.iter().any(|rule| rule.continent_id == 9126));
        for rule in closed {
            assert!(!reachable.contains(&rule.continent_id), "{rule:?}");
        }
        assert!(!reachable.contains(&9028) && !reachable.contains(&9036));
        for open in [9017, 9018, 9065, 9092, 9781, 9087] {
            assert!(reachable.contains(&open), "{open}");
        }
        println!("{} continents", reachable.len());
    }

    #[test]
    fn a_continent_is_reached_through_others_but_not_from_within() {
        let towns = [(None, 7001), (None, 7031)];
        let onward = [(Some(9821), 9822), (Some(7031), 9821)];
        // One way out of a dungeon, and one between two places of it.
        let closed = [(Some(9087), 7001), (Some(9087), 9087), (Some(9087), 9088)];
        let ways = |parts: &[&[Way]]| parts.concat().into_iter().collect();
        assert_eq!(
            reached(&ways(&[&towns, &onward, &closed])),
            HashSet::from([7001, 7031, 9821, 9822])
        );
        // An entrance opens it and what lies behind.
        let entrance = [(Some(7001), 9087)];
        let open = reached(&ways(&[&towns, &closed, &entrance]));
        assert!(open.contains(&9087) && open.contains(&9088));
    }

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn a_teleporter_that_stands_in_a_dungeon_is_a_way() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
        });
        let mut catalog = RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let ways = catalog.ways();
        for way in [(Some(9714), 7005), (Some(9087), 7001)] {
            assert!(ways.contains(&way), "{way:?}");
        }
        // One leads on to 9713, which asks for level 99.
        assert!(!ways.contains(&(Some(9714), 9713)));
        let open = catalog.reachable_continents();
        println!(
            "9714 open: {}, 9713 open: {}",
            open.contains(&9714),
            open.contains(&9713)
        );
    }
}
