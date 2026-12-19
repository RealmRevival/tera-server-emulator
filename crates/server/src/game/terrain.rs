// SPDX-License-Identifier: AGPL-3.0-only
//! Ground heights extracted from the client's map tiles (`tera-datacenter terrain`). The
//! server keeps actors it moves on the terrain and rejects reports that fall through it.
//! Without the extracted files every query answers `None` and nothing changes.

use std::sync::OnceLock;

use tera_datacenter::terrain::WorldTerrain;

static TERRAIN: OnceLock<WorldTerrain> = OnceLock::new();

/// How far from the terrain an actor still counts as standing on it. Farther away it is on
/// a bridge, a building or in a cave, where the terrain says nothing (emulator choice).
pub const STICK: f32 = 60.0;

/// Installs the world's terrain once at startup.
pub fn install(terrain: WorldTerrain) {
    if !terrain.is_empty() {
        let _ = TERRAIN.set(terrain);
    }
}

/// The terrain height of `continent` at `(x, y)`.
pub fn ground_z(continent: i32, x: f32, y: f32) -> Option<f32> {
    TERRAIN.get()?.ground_z(continent, x, y)
}

/// `xyz` placed on the terrain when it is close to it.
pub fn settle(continent: i32, xyz: [f32; 3]) -> [f32; 3] {
    match ground_z(continent, xyz[0], xyz[1]) {
        Some(ground) if (xyz[2] - ground).abs() <= STICK => [xyz[0], xyz[1], ground],
        _ => xyz,
    }
}
