// SPDX-License-Identifier: AGPL-3.0-only
//! Shops, storefronts, companions, gathering nodes and achievements.

use super::*;

pub const VILLAGER_SERVICE_MERCHANT: u16 = 1 << 0;
pub const VILLAGER_SERVICE_BANKER: u16 = 1 << 1;
pub const VILLAGER_SERVICE_SKILL_TRAINER: u16 = 1 << 6;

/// A Pegasus flight path of the client (`PegasusPaths`), thinned out to a step per second.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct FlightPath {
    pub id: i32,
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

    pub fn flight_path(&self, id: i32) -> Option<&FlightPath> {
        self.flight_paths.get(&id)
    }

    /// The towns of the Village Atlas by region: every destination of a Pegasus, at the landing
    /// of the first route that leads there.
    pub fn villages(&self) -> Vec<VillageArrival> {
        let mut villages = BTreeMap::new();
        for route in tera_assets::pegasus_routes() {
            if let Some((continent, xyz, _)) =
                self.flight_path(route.path).and_then(FlightPath::landing)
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

    /// Zone-zero villager pages are addressed by the document item template.
    pub fn document_text(&self, item: u32) -> Option<u32> {
        self.document_texts.get(&item).copied()
    }

    pub fn shop_items(&self) -> &[ShopCatalogItem] {
        &self.shop_items
    }

    pub fn npc_template_count(&self) -> usize {
        self.combat.npc_template_count()
    }

    pub fn is_companion_item(&self, item: u32) -> bool {
        self.companion_items.contains_key(&item)
    }

    pub fn companion(&self, item: u32) -> Option<ActorTemplate> {
        self.companion_items.get(&item).copied().flatten()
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
