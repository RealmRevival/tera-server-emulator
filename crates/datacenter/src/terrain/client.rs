// SPDX-License-Identifier: AGPL-3.0-only
//! Which map packages of the client make up each continent, from the `Area` and `AreaList`
//! sheets of its DataCenter.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::{AreaZones, area_packages, map_packages};
use crate::{Document, GF_IV, GF_KEY, Value, unpack};

/// Where the map packages of a client lie: `S1Game/S1Data/<DataCenter>` stands next to
/// `S1Game/CookedPC/Art_Data/Maps`.
pub fn maps_beside(datacenter: &Path) -> PathBuf {
    datacenter
        .parent()
        .and_then(Path::parent)
        .map(|game| game.join("CookedPC").join("Art_Data").join("Maps"))
        .unwrap_or_default()
}

/// Identifies the map packages under `maps` by their names and sizes. The languages of a client
/// share them, so another DataCenter of the same client changes nothing.
pub fn fingerprint(maps: &Path) -> io::Result<String> {
    fingerprint_of(&packages_in(maps)?)
}

pub(super) fn fingerprint_of(packages: &HashMap<String, PathBuf>) -> io::Result<String> {
    let mut packages: Vec<_> = packages.iter().collect();
    packages.sort_unstable();
    let mut digest = Sha256::new();
    for (name, path) in packages {
        digest.update(format!("{name}\t{}\n", fs::metadata(path)?.len()));
    }
    Ok(format!("{:x}", digest.finalize()))
}

/// The map packages under `maps` by lower-case name; an error when there are none.
pub fn packages_in(maps: &Path) -> io::Result<HashMap<String, PathBuf>> {
    let missing = |detail: &dyn std::fmt::Display| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "the client's map packages are missing in {}{detail}",
                maps.display()
            ),
        )
    };
    let packages = map_packages(maps).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => missing(&""),
        _ => missing(&format_args!(": {error}")),
    })?;
    if packages.is_empty() {
        return Err(missing(&""));
    }
    Ok(packages)
}

/// The maps of one client.
pub struct ClientMaps {
    areas: BTreeMap<i32, Vec<String>>,
    zones: AreaZones,
    packages: HashMap<String, PathBuf>,
}

impl ClientMaps {
    /// Reads the areas from `datacenter`; `packages` are those of [`packages_in`].
    pub fn open(datacenter: &Path, packages: HashMap<String, PathBuf>) -> io::Result<Self> {
        let document = Document::parse(unpack(fs::read(datacenter)?, &GF_KEY, &GF_IV)?)?;
        Ok(Self {
            areas: continent_areas(&document)?,
            zones: area_zones(&document)?,
            packages,
        })
    }

    pub fn continents(&self) -> impl Iterator<Item = i32> + '_ {
        self.areas.keys().copied()
    }

    pub fn zones(&self) -> &AreaZones {
        &self.zones
    }

    /// The packages of each area of a continent.
    pub fn areas(&self, continent: i32) -> io::Result<Vec<(String, Vec<PathBuf>)>> {
        self.areas
            .get(&continent)
            .into_iter()
            .flatten()
            .map(|area| {
                let packages = area_packages(&self.packages, &self.zones, area)?;
                Ok((area.clone(), packages))
            })
            .collect()
    }
}

/// The areas of each continent (`Area`).
fn continent_areas(document: &Document) -> io::Result<BTreeMap<i32, Vec<String>>> {
    let mut areas: BTreeMap<i32, Vec<String>> = BTreeMap::new();
    for sheet in document.children(document.root()?)? {
        if document.name(sheet)? != "Area" {
            continue;
        }
        if let (Some(Value::Integer(continent)), Some(Value::Text(area))) = (
            attribute(document, sheet, "continentId")?,
            attribute(document, sheet, "areaName")?,
        ) {
            areas.entry(continent as i32).or_default().push(area);
        }
    }
    Ok(areas)
}

/// The zones of every area in `AreaList`, counted from their continent's origin zone.
fn area_zones(document: &Document) -> io::Result<AreaZones> {
    let number = |element, key: &str| -> io::Result<i32> {
        Ok(match attribute(document, element, key)? {
            Some(Value::Integer(value)) => value as i32,
            _ => 0,
        })
    };
    let mut zones = AreaZones::default();
    for sheet in document.children(document.root()?)? {
        if document.name(sheet)? != "AreaList" {
            continue;
        }
        for continent in document.children(sheet)? {
            let origin = (
                number(continent, "originZoneX")?,
                number(continent, "originZoneY")?,
            );
            for area in document.children(continent)? {
                let Some(Value::Text(name)) = attribute(document, area, "name")? else {
                    continue;
                };
                for list in document.children(area)? {
                    if document.name(list)? != "Zones" {
                        continue;
                    }
                    for zone in document.children(list)? {
                        let (x, y) = (number(zone, "x")?, number(zone, "y")?);
                        zones.insert(&name, (x, y), origin);
                    }
                }
            }
        }
    }
    Ok(zones)
}

fn attribute(
    document: &Document,
    element: crate::Element<'_>,
    key: &str,
) -> io::Result<Option<Value>> {
    Ok(document
        .attributes(element)?
        .into_iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value))
}
