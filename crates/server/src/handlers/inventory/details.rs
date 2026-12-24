// SPDX-License-Identifier: AGPL-3.0-only
//! What the item packets tell about the state of one item. The item list, the tooltip, the bank
//! and the paperdoll take their lists from here, so what is new on items is added in one place.

use tera_assets::ETCHING_EFFECTS;
use tera_database::{Item, SOCKETS};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::packets::{ItemCrystalEntry, ItemPassivityEntry, ItemPassivitySetEntry};

use crate::enchanting::item_level;

pub(crate) struct ItemDetails<'a>(pub &'a Item);

/// An item of a kind as somebody would get it now, `dropped` by a monster or in another way: with
/// its whole time ahead, and unidentified when its options are still to be chosen.
pub(crate) fn new_item(catalog: &RuntimeCatalog, template: u32, dropped: bool, now: i64) -> Item {
    let mut item = Item::sample(template);
    let grade = catalog.unidentified_grade(template, dropped);
    item.state.traits.unidentified = grade.unwrap_or(0);
    let lifetime = catalog.items.lifetime(template);
    item.ends_at = lifetime.map(|seconds| now + seconds);
    item
}

impl ItemDetails<'_> {
    pub fn crystals(&self) -> Vec<ItemCrystalEntry> {
        let entry = |crystal: &tera_database::Crystal| ItemCrystalEntry { Id: crystal.item };
        self.0.state.crystals.iter().map(entry).collect()
    }

    /// The crystal of each socket, 0 in an empty one.
    pub fn sockets(&self) -> [i32; SOCKETS] {
        let mut sockets = [0; SOCKETS];
        for crystal in &self.0.state.crystals {
            if let Some(socket) = sockets.get_mut(crystal.socket as usize) {
                *socket = crystal.item as i32;
            }
        }
        sockets
    }

    /// Both option sets of an item that drew some: the options, then the enchant effects, also
    /// those above its enchant level. The client works out by itself which of them work.
    pub fn option_sets(&self, catalog: &RuntimeCatalog) -> Vec<ItemPassivitySetEntry> {
        let item = self.0;
        if item.state.options.iter().all(Vec::is_empty) {
            return Vec::new();
        }
        let level = |enchant| item_level(catalog, item.template, enchant);
        let most = catalog.items.enchant_row(item.template);
        let most = most.map_or(item.enchant, |(_, limit)| limit.max(item.enchant));
        let (now, least, most) = (level(item.enchant), level(0), level(most));
        let entry = |(index, lines): (u32, &Vec<i32>)| ItemPassivitySetEntry {
            Passivities: catalog
                .option_lines(item.template, lines)
                .filter(|&(_, id)| id > 0)
                .map(|(_, id)| ItemPassivityEntry { Id: id as u32 })
                .collect(),
            Index: index,
            ItemLevel: now,
            MinItemLevel: least,
            MaxItemLevel: most,
            ..Default::default()
        };
        (0..).zip(&item.state.options).map(entry).collect()
    }

    /// The effects of the etching and the seconds until each ends. The client ignores
    /// them for lasting effects, which get 0 as do the places that are left.
    pub fn etching(&self, now: i64) -> [(i32, i64); ETCHING_EFFECTS] {
        let mut effects = [(0, 0); ETCHING_EFFECTS];
        if let Some(etching) = self.0.state.etching {
            let left = etching.ends_at.map_or(0, |end| (end - now).max(1));
            let known = tera_assets::etching_passivities(etching.item);
            for (place, &effect) in effects.iter_mut().zip(known) {
                *place = (effect, left);
            }
        }
        effects
    }

    /// The lines it took from other gear.
    pub fn merged(&self) -> Vec<ItemPassivityEntry> {
        let lines = self.0.state.merged.iter().filter(|line| **line > 0);
        lines
            .map(|&line| ItemPassivityEntry { Id: line as u32 })
            .collect()
    }

    /// Index of the option set that works.
    pub fn active_set(&self) -> i32 {
        self.0.state.traits.active_set as i32
    }

    /// Option sets opened beside the first.
    pub fn extra_sets(&self) -> i32 {
        self.0.state.traits.extra_sets as i32
    }

    /// When the item ends, in Unix seconds; 0 for good.
    pub fn ends_at(&self) -> i64 {
        self.0.ends_at.unwrap_or(0)
    }

    /// The colour of a dyed item, the seconds it stays (-1 for good, as without one), and when it
    /// came and goes, 0 for never.
    pub fn dye(&self, now: i64) -> (u32, i32, i64, i64) {
        let Some(dye) = self.0.state.dye else {
            return (0, -1, 0, 0);
        };
        let left = dye.ends_at.map_or(-1, |end| (end - now).max(1) as i32);
        (dye.colour, left, dye.began, dye.ends_at.unwrap_or(0))
    }

    /// Seconds until the item ends; -2 for good, by which the client knows the difference.
    pub fn seconds_left(&self, now: i64) -> i64 {
        self.0.ends_at.map_or(-2, |end| (end - now).max(0))
    }

    /// Grade of an item whose options are still to be chosen; 0 for all others.
    pub fn unidentified(&self) -> i32 {
        self.0.state.traits.unidentified as i32
    }

    /// Template of the gear a crystal is bound to.
    pub fn bound_to(&self) -> i32 {
        self.0.state.traits.bound_to as i32
    }
}
