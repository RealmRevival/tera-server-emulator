// SPDX-License-Identifier: AGPL-3.0-only
//! Ground height from the client's map tiles. Each `Art_Data/Maps/<area>/<area>_XXYY.gmp` is
//! an Unreal package whose `Terrain` actor holds a 241×241 height grid; its `Location` is
//! already in the continent's server coordinates. `tera-datacenter terrain` writes one file
//! per continent (`<output>/terrain/<continent>.bin`); the server samples it for ground
//! heights.

pub mod client;
pub mod collision;
pub mod geometry;
pub mod ground;
mod lzo;
mod package;
pub mod paths;
pub mod route;

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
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
    /// Quads cut out of the terrain (cave entrances), by their lower corner vertex. Empty
    /// where there are none, as in most tiles.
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
        write_whole(path, &self.encode())
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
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
            let hole = |cell| tile.holes.get(cell).copied().unwrap_or(false);
            out.extend((0..tile.heights.len()).map(|cell| u8::from(hole(cell))));
        }
        out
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
            let mut holes = Vec::new();
            for cell in 0..cells {
                if r.u8()? != 0 {
                    holes.resize(cells, false);
                    holes[cell] = true;
                }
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

/// Writes a file under another name and renames it, so an interrupted run never leaves half of
/// one under its real name.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(temporary, path)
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
            match ContinentTerrain::read(&path) {
                Ok(terrain) => drop(continents.insert(id, terrain)),
                Err(error) => eprintln!("Cannot read {}: {error}", path.display()),
            }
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
        // Contents that make no sense stream nothing in; reading the area reports them.
        let levels = package::streamed_levels(&read_package_file(path)?).unwrap_or_default();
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

/// How a long build runs: over how many threads, whom it tells how far it is, and what ends it.
pub struct Control<'a> {
    pub jobs: usize,
    /// Set from outside, it ends the build with [`cancelled`].
    pub cancel: &'a AtomicBool,
    /// Called first on every worker thread, for example to lower its priority.
    pub on_thread: &'a (dyn Fn() + Sync),
}

impl Control<'_> {
    fn check(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        Ok(())
    }

    /// Runs `work` for every index below `count` over the threads and counts the finished ones
    /// in `on_done`. A cancelled run leaves out the rest and fails.
    fn each(
        &self,
        count: usize,
        work: impl Fn(usize) + Sync,
        on_done: &(dyn Fn(usize) + Sync),
    ) -> io::Result<()> {
        let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..self.jobs.clamp(1, count.max(1)) {
                scope.spawn(|| {
                    (self.on_thread)();
                    while !self.cancel.load(Ordering::Relaxed) {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            break;
                        }
                        work(index);
                        on_done(done.fetch_add(1, Ordering::Relaxed) + 1);
                    }
                });
            }
        });
        self.check()
    }
}

/// What a cancelled build fails with ([`io::ErrorKind::Interrupted`]).
pub fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

/// One continent's geometry as the client's packages give it.
pub struct ContinentGeometry {
    pub terrain: ContinentTerrain,
    pub collision: Option<collision::ContinentCollision>,
    /// Packages whose contents make no sense; they count as empty.
    pub skipped: Vec<PathBuf>,
}

/// The bytes of a package. One that cannot be read must not pass for an empty one: the maps
/// would have holes.
fn read_package_file(path: &Path) -> io::Result<Vec<u8>> {
    geometry::patiently(|| fs::read(path)).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("cannot read {}: {error}", path.display()),
        )
    })
}

/// Reads the terrain and static-mesh collision of one continent from its packages, listed for
/// each of its areas. Fails when one cannot be read.
pub fn read_continent(
    areas: &[(String, Vec<PathBuf>)],
    zones: &AreaZones,
    control: &Control<'_>,
    on_package: &(dyn Fn(usize) + Sync),
) -> io::Result<ContinentGeometry> {
    let unique: Vec<&PathBuf> = areas
        .iter()
        .flat_map(|(_, paths)| paths)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let read = std::sync::Mutex::new((HashMap::new(), Vec::new()));
    let failed = std::sync::Mutex::new(None);
    control.each(
        unique.len(),
        |index| {
            let path = unique[index];
            if failed.lock().unwrap().is_some() {
                return;
            }
            let file = match read_package_file(path) {
                Ok(file) => file,
                Err(error) => return *failed.lock().unwrap() = Some(error),
            };
            let parse = || -> io::Result<Contents> {
                Ok((
                    read_tiles(&file)?,
                    collision::read_package(&file, bodiless(path))?,
                ))
            };
            let contents = parse();
            let mut read = read.lock().unwrap();
            let contents: Contents = contents.unwrap_or_else(|_| {
                read.1.push(path.clone());
                Default::default()
            });
            read.0.insert(path, contents);
        },
        on_package,
    )?;
    if let Some(error) = failed.into_inner().unwrap() {
        return Err(error);
    }
    let (contents, mut skipped) = read.into_inner().unwrap();
    skipped.sort_unstable();
    let mut mesh_ids: HashMap<String, u32> = HashMap::new();
    let mut meshes = Vec::new();
    let mut placements: Vec<collision::Placement> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut tiles = Vec::new();
    for (area, path) in areas
        .iter()
        .flat_map(|(area, paths)| paths.iter().map(move |path| (area, path)))
    {
        for tile in &contents[path].0 {
            if !tiles.contains(tile) {
                tiles.push(tile.clone());
            }
        }
        for (key, mesh, placement) in &contents[path].1 {
            let Some((key, mesh)) =
                collision::clip(key, mesh, placement, |min, max| zones.owns(area, min, max))
            else {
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
                        .chain(&placement.translation)
                        .map(|value| value.to_bits()),
                )
                .collect();
            if seen.insert(identity) {
                placements.push(placement);
            }
        }
    }
    drop(contents);
    Ok(ContinentGeometry {
        terrain: ContinentTerrain { tiles },
        collision: (!placements.is_empty())
            .then(|| collision::ContinentCollision::new(meshes, placements)),
        skipped,
    })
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
            holes: Vec::new(),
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
        holed.tiles[0].holes = vec![false; 9];
        holed.tiles[0].holes[4] = true; // the quad from the centre vertex up and right
        assert_eq!(holed.ground_z(1_100.0, 2_100.0), None);
        assert_eq!(holed.ground_z(1_000.0, 2_000.0), Some(100.0));
        let path = tempfile::tempdir().unwrap().keep().join("5.bin");
        terrain.write(&path).unwrap();
        assert_eq!(ContinentTerrain::read(&path).unwrap(), terrain);
        holed.write(&path).unwrap();
        assert_eq!(ContinentTerrain::read(&path).unwrap(), holed);
    }
}
