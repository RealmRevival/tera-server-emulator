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

impl ContinentTerrain {
    /// The ground height at `(x, y)`, or `None` where no tile has terrain (towns built from
    /// meshes, dungeons).
    pub fn ground_z(&self, x: f32, y: f32) -> Option<f32> {
        self.tiles.iter().find_map(|tile| tile.height(x, y))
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

/// Reads the terrain of one map tile package; `None` when it has no terrain.
pub fn read_tile(file: &[u8]) -> io::Result<Option<TerrainTile>> {
    let package = Package::parse(file)?;
    let Some(export) = package
        .exports
        .iter()
        .find(|export| export.class == "Terrain")
    else {
        return Ok(None);
    };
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

/// The tile packages under `maps` (`<area>_XXYY.gmp`), grouped by area name.
pub fn tile_files(maps: &Path) -> io::Result<BTreeMap<String, Vec<PathBuf>>> {
    let mut areas: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let mut pending = vec![maps.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let Some(stem) = path
                .extension()
                .filter(|ext| ext.eq_ignore_ascii_case("gmp"))
                .and_then(|_| path.file_stem())
                .and_then(|stem| stem.to_str())
            else {
                continue;
            };
            if let Some((area, tile)) = stem.rsplit_once('_')
                && tile.len() == 4
                && tile.bytes().all(|b| b.is_ascii_digit())
            {
                areas.entry(area.to_string()).or_default().push(path);
            }
        }
    }
    Ok(areas)
}

/// Every map package under `maps`, assigned to the longest area name it starts with
/// (`<area>.gmp` or `<area>_*.gmp`), so a dungeon's packages stay out of its field.
fn area_packages(maps: &Path, areas: &[String]) -> io::Result<HashMap<String, Vec<PathBuf>>> {
    let mut out: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut pending = vec![maps.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let Some(stem) = path
                .extension()
                .filter(|ext| ext.eq_ignore_ascii_case("gmp"))
                .and_then(|_| path.file_stem())
                .and_then(|stem| stem.to_str())
            else {
                continue;
            };
            let owner = areas
                .iter()
                .filter(|area| {
                    stem == area.as_str()
                        || stem
                            .strip_prefix(area.as_str())
                            .is_some_and(|rest| rest.starts_with('_'))
                })
                .max_by_key(|area| area.len());
            if let Some(owner) = owner {
                out.entry(owner.clone()).or_default().push(path);
            }
        }
    }
    Ok(out)
}

/// Builds each continent's terrain from the tiles of its areas (`Area@areaName` without
/// `_P`) and writes `<output>/terrain/<continent>.bin`, and its static-mesh collision from
/// all of their packages to `<output>/collision/<continent>.bin`. Returns (continents,
/// tiles, placements).
pub fn build(
    continent_areas: &BTreeMap<i32, Vec<String>>,
    maps: &Path,
    output: &Path,
) -> io::Result<(usize, usize, usize)> {
    let bases: Vec<String> = continent_areas
        .values()
        .flatten()
        .map(|area| area.strip_suffix("_P").unwrap_or(area).to_string())
        .collect();
    let packages = area_packages(maps, &bases)?;
    let collision_directory = output.join("collision");
    fs::create_dir_all(&collision_directory)?;
    let mut read_packages: HashMap<
        PathBuf,
        Vec<(String, collision::CollisionMesh, collision::Placement)>,
    > = HashMap::new();
    let mut placements_total = 0;
    for (continent, areas) in continent_areas {
        let mut mesh_ids: HashMap<String, u32> = HashMap::new();
        let mut meshes = Vec::new();
        let mut placements: Vec<collision::Placement> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for area in areas {
            let base = area.strip_suffix("_P").unwrap_or(area);
            for path in packages.get(base).into_iter().flatten() {
                if !read_packages.contains_key(path) {
                    let placed = collision::read_package(&fs::read(path)?).unwrap_or_default();
                    read_packages.insert(path.clone(), placed);
                }
                for (key, mesh, placement) in &read_packages[path] {
                    // Pebbles and flowers block nothing worth modelling.
                    if collision::placed_extent(mesh, placement) < MIN_COLLISION_EXTENT {
                        continue;
                    }
                    let id = *mesh_ids.entry(key.clone()).or_insert_with(|| {
                        meshes.push(mesh.clone());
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
    let files = tile_files(maps)?;
    let directory = output.join("terrain");
    fs::create_dir_all(&directory)?;
    let mut cache: HashMap<PathBuf, Option<TerrainTile>> = HashMap::new();
    let (mut continents, mut total) = (0, 0);
    for (continent, areas) in continent_areas {
        let mut tiles = Vec::new();
        for area in areas {
            let base = area.strip_suffix("_P").unwrap_or(area);
            for path in files.get(base).into_iter().flatten() {
                let tile = match cache.get(path) {
                    Some(tile) => tile.clone(),
                    None => {
                        let tile = read_tile(&fs::read(path)?).map_err(|error| {
                            io::Error::new(error.kind(), format!("{}: {error}", path.display()))
                        })?;
                        cache.insert(path.clone(), tile.clone());
                        tile
                    }
                };
                if let Some(tile) = tile
                    && !tiles
                        .iter()
                        .any(|known: &TerrainTile| known.origin == tile.origin)
                {
                    tiles.push(tile);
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
