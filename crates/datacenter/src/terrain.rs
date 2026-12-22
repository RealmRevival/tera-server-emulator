// SPDX-License-Identifier: AGPL-3.0-only
//! Ground height from the client's map tiles. Each `Art_Data/Maps/<area>/<area>_XXYY.gmp` is
//! an Unreal package whose `Terrain` actor holds a 241×241 height grid; its `Location` is
//! already in the continent's server coordinates. `tera-datacenter terrain` writes one file
//! per continent (`<output>/terrain/<continent>.bin`); the server samples it for ground
//! heights.

pub mod collision;
pub mod ground;
mod lzo;
mod package;
pub mod paths;

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
};

use package::{Package, Reader};

const MAGIC: &[u8; 4] = b"TRN2";
/// `InfoData` flag of a vertex whose quad is a hole (`TID_Visibility_Off`).
const HOLE: u8 = 0x01;
/// UE3 stores terrain heights around 32768, scaled by 1/128 of `DrawScale3D.Z × DrawScale`.
const HEIGHT_ZERO: f32 = 32_768.0;
const HEIGHT_UNIT: f32 = 1.0 / 128.0;
/// `ATerrain`'s default `DrawScale3D`.
const DEFAULT_SCALE_3D: [f32; 3] = [256.0, 256.0, 256.0];
/// Placed meshes smaller than this across are left out of the collision (emulator choice).
const MIN_COLLISION_EXTENT: f32 = 50.0;

/// One map tile's terrain: its corner, vertex spacing and height grid.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainTile {
    pub origin: [f32; 3],
    /// Vertices per side.
    pub size: u16,
    /// Distance between vertices.
    pub spacing: f32,
    /// World units per height unit.
    pub z_scale: f32,
    pub heights: Vec<u16>,
    /// Quads cut out of the terrain (cave entrances), by their lower corner vertex.
    pub holes: Vec<bool>,
}

impl TerrainTile {
    fn extent(&self) -> f32 {
        self.spacing * f32::from(self.size.saturating_sub(1))
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        let (dx, dy) = (x - self.origin[0], y - self.origin[1]);
        (0.0..self.extent()).contains(&dx) && (0.0..self.extent()).contains(&dy)
    }

    /// The ground height at `(x, y)`, interpolated between the four nearest vertices.
    pub fn height(&self, x: f32, y: f32) -> Option<f32> {
        if !self.contains(x, y) {
            return None;
        }
        let fx = (x - self.origin[0]) / self.spacing;
        let fy = (y - self.origin[1]) / self.spacing;
        let (ix, iy) = (fx as usize, fy as usize);
        let (ax, ay) = (fx - ix as f32, fy - iy as f32);
        let side = usize::from(self.size);
        if self.holes.get(iy * side + ix).copied().unwrap_or(false) {
            return None;
        }
        let at = |cx: usize, cy: usize| {
            f32::from(self.heights[cy.min(side - 1) * side + cx.min(side - 1)])
        };
        let raw = at(ix, iy) * (1.0 - ax) * (1.0 - ay)
            + at(ix + 1, iy) * ax * (1.0 - ay)
            + at(ix, iy + 1) * (1.0 - ax) * ay
            + at(ix + 1, iy + 1) * ax * ay;
        Some(self.origin[2] + (raw - HEIGHT_ZERO) * self.z_scale)
    }
}

/// The terrain tiles of one continent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContinentTerrain {
    tiles: Vec<TerrainTile>,
}

impl From<Vec<TerrainTile>> for ContinentTerrain {
    fn from(tiles: Vec<TerrainTile>) -> Self {
        Self { tiles }
    }
}

impl ContinentTerrain {
    /// The ground heights at `(x, y)`: none where no tile has terrain (towns built from
    /// meshes, dungeons), several where terrains overlap.
    pub fn heights(&self, x: f32, y: f32) -> impl Iterator<Item = f32> + '_ {
        self.tiles.iter().filter_map(move |tile| tile.height(x, y))
    }

    /// The highest ground at `(x, y)`.
    pub fn ground_z(&self, x: f32, y: f32) -> Option<f32> {
        self.heights(x, y).reduce(f32::max)
    }

    /// Whether a tile covers `(x, y)`, holes included.
    pub fn covers(&self, x: f32, y: f32) -> bool {
        self.tiles.iter().any(|tile| tile.contains(x, y))
    }

    pub fn tiles(&self) -> &[TerrainTile] {
        &self.tiles
    }

    /// Each tile's lowest and highest corner.
    pub fn tile_bounds(&self) -> impl Iterator<Item = ([f32; 2], [f32; 2])> + '_ {
        self.tiles.iter().map(|tile| {
            let (extent, [x, y, _]) = (tile.extent(), tile.origin);
            ([x, y], [x + extent, y + extent])
        })
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.tiles.len() as u32).to_le_bytes());
        for tile in &self.tiles {
            for value in tile.origin {
                out.extend_from_slice(&value.to_le_bytes());
            }
            out.extend_from_slice(&tile.size.to_le_bytes());
            out.extend_from_slice(&tile.spacing.to_le_bytes());
            out.extend_from_slice(&tile.z_scale.to_le_bytes());
            for height in &tile.heights {
                out.extend_from_slice(&height.to_le_bytes());
            }
            out.extend(tile.holes.iter().map(|&hole| u8::from(hole)));
        }
        fs::write(path, out)
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let data = fs::read(path)?;
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "corrupt terrain file");
        if data.get(..4) != Some(MAGIC) {
            return Err(bad());
        }
        let mut r = Reader::new(&data, 4);
        let count = r.u32()? as usize;
        if count > data.len() / 16 {
            return Err(bad());
        }
        let mut tiles = Vec::with_capacity(count);
        for _ in 0..count {
            let origin = [r.f32()?, r.f32()?, r.f32()?];
            let size = r.u16()?;
            let spacing = r.f32()?;
            let z_scale = r.f32()?;
            let cells = usize::from(size) * usize::from(size);
            let mut heights = Vec::with_capacity(cells);
            for _ in 0..cells {
                heights.push(r.u16()?);
            }
            let mut holes = Vec::with_capacity(cells);
            for _ in 0..cells {
                holes.push(r.u8()? != 0);
            }
            if size < 2 || spacing <= 0.0 {
                return Err(bad());
            }
            tiles.push(TerrainTile {
                origin,
                size,
                spacing,
                z_scale,
                heights,
                holes,
            });
        }
        Ok(Self { tiles })
    }
}

/// Every continent's terrain, loaded from `<catalog>/terrain/` when it exists.
#[derive(Clone, Debug, Default)]
pub struct WorldTerrain {
    continents: HashMap<i32, ContinentTerrain>,
}

impl WorldTerrain {
    pub fn load(catalog: &Path) -> io::Result<Self> {
        let directory = catalog.join("terrain");
        let mut continents = HashMap::new();
        let Ok(entries) = fs::read_dir(&directory) else {
            return Ok(Self::default());
        };
        for entry in entries {
            let path = entry?.path();
            let Some(id) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.parse().ok())
            else {
                continue;
            };
            continents.insert(id, ContinentTerrain::read(&path)?);
        }
        Ok(Self { continents })
    }

    pub fn insert(&mut self, continent: i32, terrain: ContinentTerrain) {
        self.continents.insert(continent, terrain);
    }

    pub fn ground_z(&self, continent: i32, x: f32, y: f32) -> Option<f32> {
        self.continents.get(&continent)?.ground_z(x, y)
    }

    pub fn continent(&self, continent: i32) -> Option<&ContinentTerrain> {
        self.continents.get(&continent)
    }

    /// Whether `continent` has a terrain tile over `(x, y)`.
    pub fn covers(&self, continent: i32, x: f32, y: f32) -> bool {
        self.continents
            .get(&continent)
            .is_some_and(|terrain| terrain.covers(x, y))
    }

    pub fn is_empty(&self) -> bool {
        self.continents.is_empty()
    }

    pub fn continents(&self) -> usize {
        self.continents.len()
    }
}

/// Reads the terrains of one map package: none in most, one per map tile, more in some
/// dungeons.
pub fn read_tiles(file: &[u8]) -> io::Result<Vec<TerrainTile>> {
    let package = Package::parse(file)?;
    package
        .exports
        .iter()
        .filter(|export| export.class == "Terrain")
        .filter_map(|export| read_tile(&package, export).transpose())
        .collect()
}

fn read_tile(package: &Package, export: &package::Export) -> io::Result<Option<TerrainTile>> {
    let (properties, native) = package.properties(export)?;
    let float = |bytes: &[u8], at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
    };
    let mut origin = [0.0; 3];
    let mut scale = 1.0;
    let mut scale_3d = DEFAULT_SCALE_3D;
    let mut vertices = 0;
    for property in &properties {
        match (property.name, property.kind) {
            ("Location", "StructProperty") => {
                for (axis, value) in origin.iter_mut().enumerate() {
                    *value = float(property.value, axis * 4).unwrap_or_default();
                }
            }
            ("DrawScale", "FloatProperty") => scale = float(property.value, 0).unwrap_or(1.0),
            ("DrawScale3D", "StructProperty") => {
                for (axis, value) in scale_3d.iter_mut().enumerate() {
                    *value = float(property.value, axis * 4).unwrap_or(*value);
                }
            }
            ("NumVerticesX", "IntProperty") => {
                vertices = property
                    .value
                    .get(..4)
                    .map_or(0, |b| i32::from_le_bytes(b.try_into().unwrap()));
            }
            _ => {}
        }
    }
    let mut r = Reader::new(&package.data, native);
    let count = r.i32()?;
    let side = u16::try_from(vertices).unwrap_or(0);
    if side < 2 || count != i32::from(side) * i32::from(side) {
        return Ok(None);
    }
    let mut heights = Vec::with_capacity(count as usize);
    for _ in 0..count {
        heights.push(r.u16()?);
    }
    // `InfoData`: one flag byte per vertex.
    let flags = r.i32()?;
    let mut holes = vec![false; count as usize];
    if flags == count {
        for hole in &mut holes {
            *hole = r.u8()? & HOLE != 0;
        }
    }
    Ok(Some(TerrainTile {
        origin,
        size: side,
        spacing: scale_3d[0] * scale,
        z_scale: scale_3d[2] * scale * HEIGHT_UNIT,
        heights,
        holes,
    }))
}

/// The map packages under `maps` by lower-case name.
fn map_packages(maps: &Path) -> io::Result<HashMap<String, PathBuf>> {
    let mut out = HashMap::new();
    let mut pending = vec![maps.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("gmp"))
                && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
            {
                out.insert(stem.to_ascii_lowercase(), path);
            }
        }
    }
    Ok(out)
}

/// The packages an area is played in: its own (`<area>_P`), those it streams in, and the
/// tiles of its zones (`<area>_<x><y>`). Sounds and the far-view stand-ins for all of them
/// (super-low copies, voids and swapped black boxes) are left out.
fn area_packages(
    packages: &HashMap<String, PathBuf>,
    zones: &AreaZones,
    area: &str,
) -> io::Result<Vec<PathBuf>> {
    let own = area.to_ascii_lowercase();
    let base = own.strip_suffix("_p").unwrap_or(&own);
    let mut names = std::collections::BTreeSet::from([own.clone(), base.to_string()]);
    if let Some(path) = packages.get(&own) {
        let levels = package::streamed_levels(&fs::read(path)?)?;
        for (class, name) in &levels {
            // The black boxes around a dungeon are solid; those a script swaps are not there
            // while the area shows.
            let swapped = levels.iter().any(|(class, other)| {
                other.eq_ignore_ascii_case(name) && class.ends_with("Kismet")
            });
            let name = name.to_ascii_lowercase();
            let stand_in = ["SuperLow", "Sound", "VOID"]
                .iter()
                .any(|kind| class.ends_with(kind))
                || name.ends_with("_bb") && swapped;
            if !stand_in {
                names.insert(name);
            }
        }
    }
    names.extend(zones.tiles(area).map(|tile| format!("{base}_{tile}")));
    Ok(names
        .iter()
        .filter_map(|name| packages.get(name))
        .cloned()
        .collect())
}

/// Side of a zone, the square map tile areas are made of.
const ZONE: f32 = 15_360.0;

/// The zones each area owns, by area name (`AreaList`). Areas also hold far scenery beyond
/// their zones, which other areas model for real.
#[derive(Clone, Debug, Default)]
pub struct AreaZones(HashMap<String, AreaZone>);

#[derive(Clone, Debug, Default)]
struct AreaZone {
    /// In zones from the world origin.
    squares: std::collections::HashSet<(i32, i32)>,
    /// As tile packages name them.
    tiles: std::collections::BTreeSet<String>,
}

impl AreaZones {
    /// Adds the zone `(x, y)` of an area on a continent whose world origin is zone `origin`.
    pub fn insert(&mut self, area: &str, (x, y): (i32, i32), origin: (i32, i32)) {
        let zones = self.0.entry(area.to_string()).or_default();
        zones.squares.insert((x - origin.0, y - origin.1));
        zones.tiles.insert(format!("{x}{y}"));
    }

    /// Whether what `area` places there counts; areas without listed zones keep all.
    /// The corners bound a box: `min` and `max` the same for a point.
    fn owns(&self, area: &str, min: [f32; 2], max: [f32; 2]) -> bool {
        let zone = |value: f32| (value / ZONE).floor() as i32;
        self.0.get(area).is_none_or(|zones| {
            zones.squares.iter().any(|&(x, y)| {
                (zone(min[0])..=zone(max[0])).contains(&x)
                    && (zone(min[1])..=zone(max[1])).contains(&y)
            })
        })
    }

    fn tiles(&self, area: &str) -> impl Iterator<Item = &String> {
        self.0.get(area).into_iter().flat_map(|zones| &zones.tiles)
    }
}

/// What one map package holds: its terrain tiles and its placed meshes with their keys.
type Contents = (
    Vec<TerrainTile>,
    Vec<(String, collision::CollisionMesh, collision::Placement)>,
);

/// Maps whose floors have no simplified bodies, by the start of their package names.
const BODILESS_MAPS: [&str; 1] = ["Orca_Temple"];

fn bodiless(package: &Path) -> bool {
    package
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| BODILESS_MAPS.iter().any(|map| stem.starts_with(map)))
}

/// Reads packages on all cores. One that cannot be read counts as empty, with a warning.
fn read_contents(paths: Vec<PathBuf>) -> HashMap<PathBuf, Contents> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(HashMap::new());
    let jobs = std::thread::available_parallelism().map_or(4, |cores| cores.get().min(8));
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                while let Some(path) =
                    paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let read = fs::read(path)
                        .and_then(|file| {
                            Ok((
                                read_tiles(&file)?,
                                collision::read_package(&file, bodiless(path))?,
                            ))
                        })
                        .unwrap_or_else(|error| {
                            eprintln!("Skipping {}: {error}", path.display());
                            Default::default()
                        });
                    out.lock().unwrap().insert(path.clone(), read);
                }
            });
        }
    });
    out.into_inner().unwrap()
}

/// Builds each continent's terrain and static-mesh collision from the packages of its areas
/// and writes `<output>/terrain/<continent>.bin` and `<output>/collision/<continent>.bin`.
/// Returns (continents, tiles, placements).
pub fn build(
    continent_areas: &BTreeMap<i32, Vec<String>>,
    zones: &AreaZones,
    maps: &Path,
    output: &Path,
) -> io::Result<(usize, usize, usize)> {
    let packages = map_packages(maps)?;
    let mut area_paths: HashMap<&str, Vec<PathBuf>> = HashMap::new();
    for area in continent_areas.values().flatten() {
        if !area_paths.contains_key(area.as_str()) {
            area_paths.insert(area, area_packages(&packages, zones, area)?);
        }
    }
    let unique: std::collections::BTreeSet<PathBuf> =
        area_paths.values().flatten().cloned().collect();
    let contents = read_contents(unique.into_iter().collect());
    let collision_directory = output.join("collision");
    fs::create_dir_all(&collision_directory)?;
    let mut placements_total = 0;
    for (continent, areas) in continent_areas {
        let mut mesh_ids: HashMap<String, u32> = HashMap::new();
        let mut meshes = Vec::new();
        let mut placements: Vec<collision::Placement> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for area in areas {
            for path in &area_paths[area.as_str()] {
                for (key, mesh, placement) in &contents[path].1 {
                    let Some((key, mesh)) = collision::clip(key, mesh, placement, |min, max| {
                        zones.owns(area, min, max)
                    }) else {
                        continue;
                    };
                    // Pebbles and flowers block nothing worth modelling.
                    if collision::placed_extent(&mesh, placement) < MIN_COLLISION_EXTENT {
                        continue;
                    }
                    let id = *mesh_ids.entry(key.into_owned()).or_insert_with(|| {
                        meshes.push(mesh.into_owned());
                        meshes.len() as u32 - 1
                    });
                    let placement = collision::Placement {
                        mesh: id,
                        ..*placement
                    };
                    let identity: Vec<u32> = std::iter::once(id)
                        .chain(
                            placement
                                .matrix
                                .iter()
                                .flatten()
                                .map(|value| value.to_bits()),
                        )
                        .chain(placement.translation.iter().map(|value| value.to_bits()))
                        .collect();
                    if seen.insert(identity) {
                        placements.push(placement);
                    }
                }
            }
        }
        if !placements.is_empty() {
            placements_total += placements.len();
            collision::ContinentCollision::new(meshes, placements)
                .write(&collision_directory.join(format!("{continent}.bin")))?;
        }
    }
    let directory = output.join("terrain");
    fs::create_dir_all(&directory)?;
    let (mut continents, mut total) = (0, 0);
    for (continent, areas) in continent_areas {
        let mut tiles = Vec::new();
        for area in areas {
            for path in &area_paths[area.as_str()] {
                for tile in &contents[path].0 {
                    if !tiles.contains(tile) {
                        tiles.push(tile.clone());
                    }
                }
            }
        }
        if tiles.is_empty() {
            continue;
        }
        total += tiles.len();
        continents += 1;
        ContinentTerrain { tiles }.write(&directory.join(format!("{continent}.bin")))?;
    }
    Ok((continents, total, placements_total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_tile(origin: [f32; 3], raw: u16) -> TerrainTile {
        TerrainTile {
            origin,
            size: 3,
            spacing: 64.0,
            z_scale: 0.5,
            heights: vec![raw; 9],
            holes: vec![false; 9],
        }
    }

    #[test]
    fn areas_own_their_zones_and_tiles() {
        let mut zones = AreaZones::default();
        zones.insert("AEN_B_P", (48, 62), (43, 58));
        let owns = |x: f32, y: f32| zones.owns("AEN_B_P", [x, y], [x, y]);
        assert!(owns(80_000.0, 65_000.0) && !owns(70_000.0, 65_000.0));
        // A box counts when any part of it reaches in, and areas without zones own all.
        assert!(zones.owns("AEN_B_P", [0.0, 0.0], [100_000.0, 100_000.0]));
        assert!(zones.owns("Elsewhere_P", [0.0; 2], [0.0; 2]));
        assert_eq!(zones.tiles("AEN_B_P").collect::<Vec<_>>(), ["4862"]);
    }

    #[test]
    fn heights_interpolate_and_round_trip() {
        let mut tile = flat_tile([1_000.0, 2_000.0, 100.0], 32_768);
        tile.heights[4] = 32_768 + 200; // the centre vertex is 100 units higher
        let terrain = ContinentTerrain { tiles: vec![tile] };
        assert_eq!(terrain.ground_z(1_000.0, 2_000.0), Some(100.0));
        assert_eq!(terrain.ground_z(1_064.0, 2_064.0), Some(200.0));
        assert_eq!(terrain.ground_z(1_032.0, 2_064.0), Some(150.0));
        assert_eq!(terrain.ground_z(900.0, 2_000.0), None);
        let mut holed = terrain.clone();
        holed.tiles[0].holes[4] = true; // the quad from the centre vertex up and right
        assert_eq!(holed.ground_z(1_100.0, 2_100.0), None);
        assert_eq!(holed.ground_z(1_000.0, 2_000.0), Some(100.0));
        let path = tempfile::tempdir().unwrap().keep().join("5.bin");
        terrain.write(&path).unwrap();
        assert_eq!(ContinentTerrain::read(&path).unwrap(), terrain);
    }
}
