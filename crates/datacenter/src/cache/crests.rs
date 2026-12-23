// SPDX-License-Identifier: AGPL-3.0-only
//! Glyphs, "crests" in the client data: who has which, and which fit into the points of a level.

use super::*;

/// A glyph (`CrestData/CrestItem`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub struct Crest {
    pub id: i32,
    /// Zero-based class ID.
    pub character_class: i32,
    /// The level at which the class learns it, or the level its item asks for.
    pub required_level: i32,
    pub cost_points: i32,
    pub passivity_id: i32,
    /// Only an item teaches it; the others come with the level.
    #[serde(default)]
    pub by_item: bool,
    /// A better glyph takes the place of the one it improves, and of its lower grades.
    #[serde(default)]
    pub grade: i32,
    /// The glyph this one improves, or 0.
    #[serde(default)]
    pub parent_id: i32,
}

impl Crest {
    /// The glyph that this one and all its other grades improve. Nobody has two of a family.
    pub fn family(&self) -> i32 {
        if self.parent_id == 0 {
            self.id
        } else {
            self.parent_id
        }
    }
}

/// What decides about the glyphs of a character.
#[derive(Clone, Copy, Debug)]
pub struct CrestOwner<'a> {
    pub character_class: i32,
    pub level: i32,
    /// Those an item has taught it.
    pub learned: &'a [i32],
    /// Points beyond those of its level.
    pub extra_points: i32,
}

impl RuntimeCatalog {
    pub fn crest(&self, id: i32) -> Option<&Crest> {
        self.crests.get(&id)
    }

    /// The glyphs of a class, in ID order.
    pub fn class_crests(&self, character_class: i32) -> Vec<&Crest> {
        let crests = self.crests.values();
        let mut own: Vec<_> = crests
            .filter(|crest| crest.character_class == character_class && self.crest_in_use(crest))
            .collect();
        own.sort_unstable_by_key(|crest| crest.id);
        own
    }

    /// The points `owner` can spend on glyphs.
    pub fn crest_points(&self, owner: &CrestOwner) -> i32 {
        let level = self.crest_points.range(..=owner.level).next_back();
        let points = match level {
            Some((_, &points)) => points,
            None if self.crest_points.is_empty() => 55,
            None => 0,
        };
        points + owner.extra_points
    }

    /// Glyphs that nobody should use any more cost more than any level gives.
    fn crest_in_use(&self, crest: &Crest) -> bool {
        let most = self.crest_points.values().copied().max().unwrap_or(55);
        (1..=most).contains(&crest.cost_points)
    }

    /// Whether `owner` has the glyph `id`, and no better one of its family.
    pub fn knows_crest(&self, owner: &CrestOwner, id: i32) -> bool {
        let usable = |crest: &&Crest| {
            crest.character_class == owner.character_class
                && crest.required_level <= owner.level
                && self.crest_in_use(crest)
        };
        let Some(crest) = self.crest(id).filter(usable) else {
            return false;
        };
        let learned = owner.learned.iter().filter_map(|&id| self.crest(id));
        let better = learned
            .filter(usable)
            .any(|other| other.family() == crest.family() && other.grade > crest.grade);
        (!crest.by_item || owner.learned.contains(&id)) && !better
    }

    /// The glyph `id` if `owner` has it, or the better one that has taken its place.
    pub fn crest_in_place(&self, owner: &CrestOwner, id: i32) -> Option<&Crest> {
        if self.knows_crest(owner, id) {
            return self.crest(id);
        }
        let old = self.crest(id)?;
        let learned = owner.learned.iter().filter_map(|&id| self.crest(id));
        learned
            .filter(|crest| crest.family() == old.family() && crest.grade > old.grade)
            .find(|crest| self.knows_crest(owner, crest.id))
    }

    /// All glyphs of `owner`, in ID order.
    pub fn known_crests(&self, owner: &CrestOwner) -> Vec<&Crest> {
        let mut known = self.class_crests(owner.character_class);
        known.retain(|crest| self.knows_crest(owner, crest.id));
        known
    }

    /// Those of `ids` that `owner` has and that fit into its points, each once, first come first
    /// served. One that a better glyph has replaced stands for that.
    pub fn fitting_crests(&self, owner: &CrestOwner, ids: &[i32]) -> Vec<&Crest> {
        let mut left = self.crest_points(owner);
        let mut fitting: Vec<&Crest> = Vec::new();
        for &id in ids {
            let Some(crest) = self.crest_in_place(owner, id) else {
                continue;
            };
            if crest.cost_points <= left && !fitting.contains(&crest) {
                left -= crest.cost_points;
                fitting.push(crest);
            }
        }
        fitting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> RuntimeCatalog {
        let crest = |id, required_level, cost_points| Crest {
            id,
            required_level,
            cost_points,
            ..Default::default()
        };
        let better = |id, grade| Crest {
            by_item: true,
            grade,
            parent_id: 10,
            ..crest(id, 58, 3)
        };
        let crests = [
            crest(10, 20, 4),
            crest(11, 30, 6),
            crest(12, 1, 1_000),
            better(20, 1),
            better(21, 2),
            Crest {
                character_class: 1,
                ..crest(30, 20, 1)
            },
        ];
        RuntimeCatalog {
            crests: crests.into_iter().map(|crest| (crest.id, crest)).collect(),
            crest_points: BTreeMap::from([(20, 10), (30, 20), (60, 50)]),
            ..Default::default()
        }
    }

    fn owner(level: i32, learned: &[i32]) -> CrestOwner<'_> {
        CrestOwner {
            character_class: 0,
            level,
            learned,
            extra_points: 0,
        }
    }

    fn ids(crests: Vec<&Crest>) -> Vec<i32> {
        crests.iter().map(|crest| crest.id).collect()
    }

    #[test]
    fn levels_and_items_teach_and_a_better_glyph_replaces_its_family() {
        let catalog = catalog();
        let known = |level, learned: &[i32]| ids(catalog.known_crests(&owner(level, learned)));
        assert!(known(19, &[]).is_empty());
        assert_eq!(known(20, &[]), [10]);
        // Not the one that costs a thousand, nor that of another class.
        assert_eq!(known(65, &[12, 30]), [10, 11]);
        assert_eq!(known(65, &[20]), [11, 20]);
        assert_eq!(known(65, &[20, 21]), [11, 21]);
        // Below the level of its item it helps nobody, and the old one is back.
        assert_eq!(known(57, &[21]), [10, 11]);
    }

    #[test]
    fn active_glyphs_have_to_be_known_and_to_fit() {
        let catalog = catalog();
        let fitting =
            |owner: CrestOwner, wanted: &[i32]| ids(catalog.fitting_crests(&owner, wanted));
        assert_eq!(
            fitting(owner(30, &[]), &[11, 10, 10, 30, 20, 99, -1]),
            [11, 10]
        );
        // Ten points at level 20 hold one of them twice over, but not both of level 30.
        assert_eq!(fitting(owner(29, &[]), &[11, 10]), [10]);
        let tight = |extra_points| CrestOwner {
            extra_points,
            ..owner(30, &[])
        };
        assert_eq!(fitting(tight(-11), &[11, 10]), [11]);
        assert_eq!(fitting(tight(-10), &[11, 10]), [11, 10]);
        assert_eq!(catalog.crest_points(&tight(5)), 25);
        // The better one has taken the place of the first, once its level fits.
        assert_eq!(fitting(owner(58, &[20, 21]), &[10, 20]), [21]);
        assert_eq!(fitting(owner(57, &[21]), &[10]), [10]);
        assert_eq!(fitting(owner(58, &[20]), &[21]), [0; 0]);
        assert_eq!(catalog.crest_points(&owner(19, &[])), 0);
    }

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn every_glyph_of_the_client_has_its_way_to_the_player() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let catalog = RuntimeCatalog::load(&path).unwrap();
        let crests: Vec<_> = catalog.crests.values().collect();
        let by_item = crests.iter().filter(|crest| crest.by_item).count();
        assert_eq!((crests.len(), by_item), (1_087, 451));
        let retired = crests.iter().filter(|crest| !catalog.crest_in_use(crest));
        assert_eq!(retired.count(), 19);
        for (level, points) in [(19, 0), (20, 10), (65, 55), (70, 60)] {
            assert_eq!(catalog.crest_points(&owner(level, &[])), points);
        }
        // What the buffs of glyphs do: Thunder Strike charges faster, the cooldown of Healing
        // Immersion ends, and one gives resource.
        assert!((catalog.abnormality_charge_speed(24_130, &[4003]) - 1.3).abs() < 1e-6);
        assert!((catalog.abnormality_charge_speed(24_130, &[4010]) - 1.0).abs() < 1e-6);
        assert_eq!(catalog.abnormality_cooldown_resets(28_133), [7037]);
        assert_eq!(catalog.abnormality_stamina_on_begin(30_090, 1_200), 50);
        assert_eq!(catalog.abnormality_stamina_on_begin(31_050, 1_200), 36);
        // What an item teaches can be learned by its class at level 70 and is there at once.
        assert_eq!(catalog.items.crests.len(), 451);
        for &id in catalog.items.crests.values() {
            let crest = catalog.crest(id).unwrap();
            let learned = [id];
            let owner = CrestOwner {
                character_class: crest.character_class,
                ..owner(70, &learned)
            };
            let usable = catalog.crest_in_use(crest);
            assert_eq!(catalog.knows_crest(&owner, id), usable, "{id}");
        }
    }
}
