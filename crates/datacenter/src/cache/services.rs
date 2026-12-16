// SPDX-License-Identifier: AGPL-3.0-only
//! Shops, storefronts, companions, gathering nodes and achievements.

use super::*;

pub const VILLAGER_SERVICE_MERCHANT: u16 = 1 << 0;
pub const VILLAGER_SERVICE_BANKER: u16 = 1 << 1;
pub const VILLAGER_SERVICE_SKILL_TRAINER: u16 = 1 << 6;

impl RuntimeCatalog {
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
