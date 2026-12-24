// SPDX-License-Identifier: AGPL-3.0-only

//! Cubes that fuse items into another one (`PremiumComposeGroup`) and refiners of noctenium
//! (`Synthesizers`).

use super::*;

/// A cube. Each of its slots takes one of the materials, and one of the results comes out.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Cube {
    pub id: u32,
    pub slots: u32,
    pub materials: Vec<u32>,
    /// Item, amount and chance. Empty for cubes whose chances the client does not ship as a
    /// whole: those with several lists of results, or one for each kind of costume.
    pub results: Vec<(u32, u32, f64)>,
}

/// A refiner. One kind of the materials, as many as it says, becomes some of the result.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Refiner {
    pub id: u32,
    pub materials: Vec<(u32, u32)>,
    pub result: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Cubes {
    /// How long the client shows a fusion.
    pub duration_ms: u64,
    pub cubes: Vec<Cube>,
    pub refiners: Vec<Refiner>,
}

impl Cubes {
    pub fn cube(&self, item: u32) -> Option<&Cube> {
        self.cubes.iter().find(|cube| cube.id == item)
    }

    pub fn refiner(&self, item: u32) -> Option<&Refiner> {
        self.refiners.iter().find(|refiner| refiner.id == item)
    }
}

impl Cube {
    /// What can come out of these materials: whoever puts in the same item everywhere does not
    /// get that one back.
    pub fn outcomes(&self, materials: &[u32]) -> Vec<(u32, u32, f64)> {
        let first = materials.first();
        let alike = first.filter(|&one| materials.iter().all(|other| other == one));
        let other = |result: &&(u32, u32, f64)| Some(&result.0) != alike;
        self.results.iter().filter(other).copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_item_everywhere_does_not_come_back() {
        let cube = Cube {
            id: 1,
            slots: 3,
            materials: vec![10, 11],
            results: vec![(10, 1, 0.5), (11, 1, 0.3), (12, 1, 0.2)],
        };
        assert_eq!(cube.outcomes(&[10, 11, 10]), cube.results);
        assert_eq!(cube.outcomes(&[10, 10, 10]), cube.results[1..]);
    }

    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn every_cube_of_the_client_has_whole_chances_or_none() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::load(&path).unwrap();
        let cubes = &catalog.cubes;
        let open = cubes.cubes.iter().filter(|cube| !cube.results.is_empty());
        let mut idle = 0;
        for cube in open.clone() {
            let sum: f64 = cube.results.iter().map(|result| result.2).sum();
            assert!((sum - 1.0).abs() < 0.01 && cube.slots > 0, "{}", cube.id);
            // However alike the materials are, something else can come.
            let mut materials = cube.materials.iter();
            let works = !cube.materials.is_empty()
                && materials.all(|&material| !cube.outcomes(&[material]).is_empty());
            idle += usize::from(!works);
        }
        // Two name no material, and eleven give back only what they take. Nobody can get them.
        assert_eq!(idle, 13);
        assert_eq!((cubes.cubes.len(), open.count()), (402, 378));
        assert_eq!((cubes.duration_ms, cubes.refiners.len()), (5_000, 6));
        for refiner in &cubes.refiners {
            let yields = tera_assets::refiner_yields(refiner.id);
            let sum: f64 = yields.iter().map(|one| one.0).sum();
            assert!((sum - 1.0).abs() < 1e-6, "{}: {sum}", refiner.id);
            assert!(refiner.result > 0 && !refiner.materials.is_empty());
        }
    }
}
