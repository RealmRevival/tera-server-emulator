// SPDX-License-Identifier: AGPL-3.0-only
//! What the item packets tell about the state of one item. The item list, the tooltip, the bank
//! and the paperdoll take their lists from here, so what is new on items is added in one place.

use tera_database::{Item, SOCKETS};
use tera_protocol::packets::ItemCrystalEntry;

pub(crate) struct ItemDetails<'a>(pub &'a Item);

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

    /// Template of the gear a crystal is bound to.
    pub fn bound_to(&self) -> i32 {
        self.0.state.traits.bound_to as i32
    }
}
