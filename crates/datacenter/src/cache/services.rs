// SPDX-License-Identifier: AGPL-3.0-only
//! Shops, storefronts, gathering nodes and achievements.

use super::*;

pub const VILLAGER_SERVICE_BANKER: u16 = 1 << 1;
pub const VILLAGER_SERVICE_BROKER: u16 = 1 << 3;

/// What a letter or note shows (`VillagerDialog` of the item).
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentPage {
    pub text_id: u32,
    /// The label of its own button to close it.
    pub close_button: Option<String>,
}

/// A Pegasus flight path of the client (`PegasusPaths`), thinned out to a step per second.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct FlightPath {
    pub id: i32,
    /// The flight ends in a dungeon.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dungeon: bool,
    /// One stage, or two when the flight changes continents on the way.
    pub stages: Vec<FlightStage>,
}

/// The part of a flight on one continent. Its times start at zero.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct FlightStage {
    /// The field continent at the end of the stage, not the larger one it is a part of.
    pub continent: i32,
    /// Heading at its end.
    pub heading: i16,
    pub steps: Vec<FlightStep>,
}

/// Where a flight is at a time after its start.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct FlightStep {
    pub time_ms: u32,
    pub xyz: [f32; 3],
}

impl FlightStage {
    pub fn duration_ms(&self) -> u32 {
        self.steps.last().map_or(0, |step| step.time_ms)
    }

    /// Position and direction of flight at a time after the start of the stage.
    pub fn at(&self, elapsed_ms: u32) -> Option<([f32; 3], i16)> {
        let next = self
            .steps
            .iter()
            .position(|step| step.time_ms > elapsed_ms)
            .unwrap_or(self.steps.len().saturating_sub(1))
            .max(1);
        let from = self.steps.get(next - 1)?;
        let Some(to) = self.steps.get(next) else {
            return Some((from.xyz, self.heading));
        };
        let span = to.time_ms.saturating_sub(from.time_ms).max(1);
        let share = (elapsed_ms.saturating_sub(from.time_ms) as f32 / span as f32).min(1.0);
        let xyz =
            std::array::from_fn(|axis| from.xyz[axis] + (to.xyz[axis] - from.xyz[axis]) * share);
        let turn = (to.xyz[1] - from.xyz[1]).atan2(to.xyz[0] - from.xyz[0]);
        Some((xyz, (turn * 32_768.0 / std::f32::consts::PI) as i32 as i16))
    }
}

impl FlightPath {
    /// Continent, position and heading of the landing.
    pub fn landing(&self) -> Option<(i32, [f32; 3], i16)> {
        let stage = self.stages.last()?;
        Some((stage.continent, stage.steps.last()?.xyz, stage.heading))
    }
}

/// A destination of an NPC teleport (`TeleportData`). The client has no position for it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct TeleportDestination {
    pub id: i32,
    pub continent: i32,
    /// Text the client resolves itself, such as `@rgn:8000042`.
    pub name: String,
    /// Dungeons take their fare at their own entrance, not here.
    pub dungeon: bool,
    /// Any one of them is enough; without conditions the teleport is free.
    pub conditions: Vec<TeleportCondition>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum TeleportCondition {
    Gold(u32),
    /// One piece of the item.
    Item(u32),
    /// Only while the festival runs.
    Festival(u32),
}

/// A town the Village Atlas leads to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VillageArrival {
    /// `StrSheet_Region` name, which the client sends back as its choice.
    pub region: i32,
    pub continent: i32,
    pub xyz: [f32; 3],
}

impl RuntimeCatalog {
    pub fn teleport_destination(&self, id: i32) -> Option<&TeleportDestination> {
        self.teleport_destinations.get(&id)
    }

    /// The Pegasus that flies the path `path` (`PegasusRiderData`).
    pub fn pegasus(&self, path: i32) -> Option<i32> {
        self.pegasi.get(&path).copied()
    }

    pub fn flight_path(&self, id: i32) -> Option<&FlightPath> {
        self.flight_paths.get(&id)
    }

    /// The towns of the Village Atlas by region: every destination of a Pegasus outside dungeons,
    /// at the landing of the first route that leads there.
    pub fn villages(&self) -> Vec<VillageArrival> {
        let mut villages = BTreeMap::new();
        for route in tera_assets::pegasus_routes() {
            if let Some((continent, xyz, _)) = self
                .flight_path(route.path)
                .filter(|path| !path.dungeon)
                .and_then(FlightPath::landing)
            {
                villages
                    .entry(route.destination_region)
                    .or_insert(VillageArrival {
                        region: route.destination_region,
                        continent,
                        xyz,
                    });
            }
        }
        villages.into_values().collect()
    }

    /// Service bitmask for a world NPC from `villager_services.json` (`0` if none).
    pub fn villager_services(&self, npc: QuestNpc) -> u16 {
        self.villager_services.get(&npc).copied().unwrap_or(0)
    }

    /// Whether the client has a dialogue for `npc`. A catalog without any dialogues does not know
    /// who is silent, so there everybody speaks.
    pub fn speaks(&self, npc: QuestNpc) -> bool {
        self.speakers.is_empty() || self.speakers.contains(&npc)
    }

    /// Zone-zero villager pages are addressed by the document item template.
    /// The letter or note the player reads by using the item.
    pub fn document_page(&self, item: u32) -> Option<&DocumentPage> {
        self.document_texts.get(&item)
    }

    pub fn shop_items(&self) -> &[ShopCatalogItem] {
        &self.shop_items
    }

    pub fn npc_template_count(&self) -> usize {
        self.combat.npc_template_count()
    }

    pub fn gathering_nodes(&self, zone_id: i32) -> &[GatheringNode] {
        self.gathering_nodes
            .get(&zone_id)
            .map_or(&[], Vec::as_slice)
    }

    pub fn storefronts(&self) -> &[Storefront] {
        &self.storefronts
    }

    pub fn storefront(&self, zone_id: i32, position: [f32; 3]) -> Option<&Storefront> {
        self.storefronts
            .iter()
            .filter_map(|storefront| {
                storefront
                    .distance_in_range(zone_id, position)
                    .map(|distance| (distance, storefront))
            })
            .min_by(|(left, _), (right, _)| left.total_cmp(right))
            .map(|(_, storefront)| storefront)
    }

    pub fn achievements(&self, class: i32) -> impl Iterator<Item = &Achievement> {
        self.achievements
            .iter()
            .filter(move |achievement| achievement.eligible(class))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flight_moves_evenly_between_the_steps_of_its_path() {
        let step = |time_ms, x, y| FlightStep {
            time_ms,
            xyz: [x, y, 100.0],
        };
        let stage = FlightStage {
            continent: 7005,
            heading: 77,
            steps: vec![
                step(0, 0.0, 0.0),
                step(1_000, 100.0, 0.0),
                step(1_500, 100.0, 200.0),
            ],
        };
        assert_eq!(stage.duration_ms(), 1_500);
        assert_eq!(stage.at(0), Some(([0.0, 0.0, 100.0], 0)));
        assert_eq!(stage.at(250), Some(([25.0, 0.0, 100.0], 0)));
        // North is a quarter of 65,536.
        assert_eq!(stage.at(1_250), Some(([100.0, 100.0, 100.0], 16_384)));
        assert_eq!(stage.at(9_999).unwrap().0, [100.0, 200.0, 100.0]);
        let empty = FlightStage {
            steps: Vec::new(),
            ..stage
        };
        assert_eq!((empty.duration_ms(), empty.at(0)), (0, None));
    }

    /// Whoever flies to a town finds somebody there who flies it back.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn gf_every_town_a_pegasus_flies_to_has_a_flight_master() {
        let dir = std::env::var_os("TERA_TEST_CATALOG")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let mut catalog = RuntimeCatalog::load(&dir).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let routes = tera_assets::pegasus_routes();
        let mut served = std::collections::BTreeSet::new();
        for (_, spawn) in catalog.combat.all_spawns() {
            let npc = spawn.npc;
            if let Some(tera_assets::TravelMenu::Pegasus(menu)) =
                tera_assets::travel_menu(npc.hunting_zone_id, npc.template_id)
            {
                let own = routes.iter().filter(|route| route.menu == menu);
                served.extend(own.map(|route| route.start_region));
            }
        }
        let towns = catalog.villages();
        let left: Vec<_> = towns
            .iter()
            .filter(|town| routes.iter().any(|route| route.start_region == town.region))
            .filter(|town| !served.contains(&town.region))
            .map(|town| town.region)
            .collect();
        assert!(left.is_empty(), "nobody flies from {left:?}");
    }

    /// Stepstone Isle and Velika are where new characters set out.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn gf_journeys_from_stepstone_and_velika_reach_every_kind_of_destination() {
        use std::collections::BTreeSet;
        use tera_assets::TravelMenu;

        let dir = std::env::var_os("TERA_TEST_CATALOG")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let catalog = RuntimeCatalog::load(&dir).unwrap();
        for route in tera_assets::pegasus_routes() {
            let path = catalog.flight_path(route.path).unwrap();
            assert!(path.landing().is_some() && path.stages.iter().all(|s| s.at(0).is_some()));
            assert!(catalog.pegasus(route.path).is_some());
        }
        assert_eq!(catalog.villages().len(), 27);

        // Zones to look at, and the kinds of journeys the NPCs standing there offer.
        let mut open = vec![5, 7005];
        let mut seen = BTreeSet::new();
        let (mut flights, mut teleports, mut camps) = (0, 0, 0);
        while let Some(zone) = open.pop() {
            if !seen.insert(zone) {
                continue;
            }
            for spawn in catalog.combat.spawns(zone) {
                let npc = spawn.npc;
                match tera_assets::travel_menu(npc.hunting_zone_id, npc.template_id) {
                    Some(TravelMenu::Pegasus(menu)) => {
                        let routes = tera_assets::pegasus_routes().iter();
                        for route in routes.filter(|route| route.menu == menu) {
                            flights += 1;
                            open.push(
                                catalog
                                    .flight_path(route.path)
                                    .unwrap()
                                    .landing()
                                    .unwrap()
                                    .0,
                            );
                        }
                    }
                    Some(TravelMenu::Teleport(list)) => {
                        for entry in tera_assets::teleport_list(list) {
                            let target = catalog.teleport_destination(entry.destination).unwrap();
                            assert!(target.name.starts_with('@') && target.continent > 0);
                            teleports += usize::from(entry.place.is_some());
                            if entry.place.is_some() {
                                open.push(target.continent);
                            }
                        }
                    }
                    Some(TravelMenu::Camp(menu)) => {
                        camps += tera_assets::camp_menu(menu).len();
                        open.extend(tera_assets::camp_menu(menu).iter().map(|c| c.continent));
                    }
                    None => {}
                }
            }
        }
        eprintln!(
            "{} zones: {flights} flights, {teleports} teleports, {camps} camps",
            seen.len()
        );
        assert!(flights > 0 && teleports > 0 && camps > 0);
        for town in [5, 13, 7001, 7003, 7004, 7005, 7011, 7013, 7015, 7022, 8001] {
            assert!(seen.contains(&town), "zone {town} cannot be reached");
        }
    }
}
