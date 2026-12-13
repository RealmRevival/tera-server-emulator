// SPDX-License-Identifier: AGPL-3.0-only
//! Area sections with item rules: territory-only items usable inside, items disabled inside and
//! items sellable inside (`area/item_sections.tsv`).
//!
//! As on the historical server, the server works out which sections contain the player from
//! their fences and sends each section's lists on entering (`Apply*` true) and leaving (false).
//! GF strips the enabled lists from its client area data, so without this packet the client
//! never lets the player use a territory-only item such as Stepstone's Flare Gun.

use std::io;

use tera_protocol::{packets::*, wire::Packet};

use crate::world::Visit;

/// A section the player is inside: its continent and index in that continent's table.
pub type ActiveSection = (i32, usize);

fn entries(ids: &[u32]) -> Vec<SectionItemEntry> {
    ids.iter()
        .map(|&id| SectionItemEntry { ItemId: id as i32 })
        .collect()
}

fn frame(section: &tera_assets::ItemSection, apply: bool) -> io::Result<Vec<u8>> {
    S_ENABLE_DISABLE_SELLABLE_ITEM_LIST {
        Enabled: entries(&section.enabled),
        Disabled: entries(&section.disabled),
        Sellable: entries(&section.sellable),
        ApplyEnabled: apply,
        ApplyDisabled: apply,
        ApplySellable: apply,
    }
    .encode()
}

fn section((continent, index): ActiveSection) -> Option<&'static tera_assets::ItemSection> {
    tera_assets::item_sections(continent).get(index)
}

/// The sections containing the player at `continent`/`xyz`.
fn containing(continent: i32, xyz: [f32; 3]) -> Vec<ActiveSection> {
    tera_assets::item_sections(continent)
        .iter()
        .enumerate()
        .filter(|(_, section)| section.contains(xyz))
        .map(|(index, _)| (continent, index))
        .collect()
}

/// Leaves the sections the player is no longer in and enters the new ones.
pub fn sync(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let (continent, xyz) = visit.location();
    let current = containing(continent, xyz);
    let mut frames = Vec::new();
    for &old in visit
        .item_sections
        .iter()
        .filter(|old| !current.contains(old))
    {
        if let Some(section) = section(old) {
            frames.push(frame(section, false)?);
        }
    }
    for &new in current
        .iter()
        .filter(|new| !visit.item_sections.contains(new))
    {
        if let Some(section) = section(new) {
            frames.push(frame(section, true)?);
        }
    }
    visit.item_sections = current;
    Ok(frames)
}

/// The client reloaded the world and forgot every section's lists.
pub fn reset(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    visit.item_sections.clear();
    sync(visit)
}

/// Whether the player's sections allow using `item`: not disabled here, and a territory-only
/// item only where a section enables it.
pub fn allows(visit: &Visit, item: u32) -> bool {
    let active: Vec<_> = visit
        .item_sections
        .iter()
        .filter_map(|&s| section(s))
        .collect();
    if active
        .iter()
        .any(|section| section.disabled.contains(&item))
    {
        return false;
    }
    !tera_assets::territory_item(item) || active.iter().any(|s| s.enabled.contains(&item))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepstone_shrine_enables_the_flare_gun_only_inside() {
        // Deplen's rescue objective position, inside the World Tree Shrine.
        let inside = containing(5, [33376.0, 11047.0, -1882.0]);
        assert!(
            inside
                .iter()
                .any(|&s| section(s).unwrap().enabled.contains(&81258))
        );
        let elsewhere = containing(5, [18308.0, 3043.0, -4387.0]);
        assert!(
            elsewhere
                .iter()
                .all(|&s| !section(s).unwrap().enabled.contains(&81258))
        );
        assert!(tera_assets::territory_item(81258));
    }

    #[test]
    fn leaving_sends_the_same_lists_without_applying_them() {
        let shrine = tera_assets::item_sections(5)
            .iter()
            .find(|s| s.enabled.contains(&81258))
            .unwrap();
        let enter =
            S_ENABLE_DISABLE_SELLABLE_ITEM_LIST::decode(&frame(shrine, true).unwrap()).unwrap();
        assert_eq!(enter.Enabled, [SectionItemEntry { ItemId: 81258 }]);
        assert!(enter.ApplyEnabled && enter.ApplyDisabled && enter.ApplySellable);
        let leave =
            S_ENABLE_DISABLE_SELLABLE_ITEM_LIST::decode(&frame(shrine, false).unwrap()).unwrap();
        assert_eq!(leave.Enabled, enter.Enabled);
        assert!(!leave.ApplyEnabled && !leave.ApplyDisabled && !leave.ApplySellable);
    }
}
