// SPDX-License-Identifier: AGPL-3.0-only
//! What the client's instance matching window knows: its dungeons (`DungeonMatching`,
//! `DungeonConstraint`), the roles of the classes and how many of each a party needs
//! (`MatchRole`).

use super::*;

/// The part a member plays; the numbers are the client's.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum MatchRole {
    Tank = 0,
    Damage = 1,
    Healer = 2,
}

impl MatchRole {
    pub fn from_client(role: i32) -> Option<Self> {
        [Self::Tank, Self::Damage, Self::Healer]
            .into_iter()
            .find(|known| *known as i32 == role)
    }
}

/// Members of each role, in the order of [`MatchRole`].
pub type RoleCounts = [u32; 3];

/// The party a dungeon is matched for (`MatchRole/Role`).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Composition {
    pub id: i32,
    /// Members of a full party.
    pub members: u32,
    /// Least members of each role.
    pub least: RoleCounts,
    /// Most members of each role; a role with neither a least nor a most has no limit.
    pub most: RoleCounts,
    /// The composition for matching without regard to roles (`changeRoleId`), or 0.
    #[serde(default)]
    pub free: i32,
}

impl Composition {
    /// Whether a party with `counts` keeps the limits, or still can once it is full.
    pub fn admits(&self, counts: RoleCounts) -> bool {
        let Some(open) = self.members.checked_sub(counts.iter().sum()) else {
            return false;
        };
        let limits = self.least.iter().zip(self.most);
        let missing: u32 = self
            .least
            .iter()
            .zip(counts)
            .map(|(&least, count)| least.saturating_sub(count))
            .sum();
        missing <= open
            && limits
                .zip(counts)
                .all(|((&least, most), count)| (least == 0 && most == 0) || count <= most)
    }

    /// Whether `counts` make a full party.
    pub fn completed_by(&self, counts: RoleCounts) -> bool {
        self.members == counts.iter().sum::<u32>() && self.admits(counts)
    }
}

/// A dungeon of the instance matching window.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MatchedDungeon {
    /// Its continent.
    pub id: i32,
    pub composition: i32,
    pub min_level: i32,
    pub max_level: i32,
    pub min_item_level: f32,
    /// Adventure coins an entry costs (`requiredActPoint`).
    #[serde(default)]
    pub coins: i32,
}

impl MatchedDungeon {
    /// Whether a character of `level` and `item_level` may go there.
    pub fn fits(&self, level: i32, item_level: f32) -> bool {
        (self.min_level..=self.max_level).contains(&level) && item_level >= self.min_item_level
    }
}

/// A role a class can choose from a level on (`ClassPosition`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ClassRole {
    pub class: i32,
    pub role: MatchRole,
    #[serde(default)]
    pub level: i32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct DungeonMatching {
    /// In the order of the window.
    pub dungeons: Vec<MatchedDungeon>,
    pub compositions: Vec<Composition>,
    pub class_roles: Vec<ClassRole>,
}

impl DungeonMatching {
    pub fn dungeon(&self, id: i32) -> Option<&MatchedDungeon> {
        self.dungeons.iter().find(|dungeon| dungeon.id == id)
    }

    /// The party `dungeon` is matched for, `free` of roles or not.
    pub fn composition(&self, dungeon: &MatchedDungeon, free: bool) -> Option<&Composition> {
        let find = |id: i32| self.compositions.iter().find(|known| known.id == id);
        let usual = find(dungeon.composition)?;
        if free { find(usual.free) } else { Some(usual) }
    }

    pub fn can_play(&self, class: i32, role: MatchRole, level: i32) -> bool {
        self.class_roles
            .iter()
            .any(|row| row.class == class && row.role == role && level >= row.level)
    }
}

impl RuntimeCatalog {
    /// The dungeons the window offers: those somebody can enter and finish. Their beginning is
    /// known, their level can be reached, and an NPC that clears them can be met there.
    pub fn offered_dungeons(&self) -> impl Iterator<Item = &MatchedDungeon> {
        let dungeons = &self.dungeon_matching.dungeons;
        let offered = self.offered_dungeons.get_or_init(|| {
            let known = |id| tera_assets::dungeon_place(id).and_then(|place| place.start);
            let offered = dungeons.iter().enumerate().filter(|(_, dungeon)| {
                dungeon.min_level <= tera_assets::max_level()
                    && known(dungeon.id).is_some()
                    && self.can_be_cleared(dungeon.id)
            });
            offered.map(|(place, _)| place).collect()
        });
        offered.iter().map(|&place| &dungeons[place])
    }

    /// The dungeon `id`, if the window offers it.
    pub fn offered_dungeon(&self, id: i32) -> Option<&MatchedDungeon> {
        self.offered_dungeons().find(|dungeon| dungeon.id == id)
    }

    fn can_be_cleared(&self, dungeon: i32) -> bool {
        let clears = tera_assets::dungeon_clears().iter();
        let clears: Vec<QuestNpc> = clears
            .filter(|clear| clear.continent_id == dungeon)
            .map(|clear| QuestNpc {
                hunting_zone_id: clear.hunting_zone_id,
                template_id: clear.template_id,
            })
            .collect();
        if clears.is_empty() {
            return false;
        }
        let placed = self.combat.spawns(dungeon).iter().map(|spawn| spawn.npc);
        let zones = self.combat.hunting_zones(dungeon);
        let met = self
            .combat
            .dungeon_events()
            .npcs_met(dungeon, zones, placed.collect());
        clears.iter().any(|npc| met.contains(npc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One tank, one healer and one to three for damage.
    fn five() -> Composition {
        Composition {
            id: 17,
            members: 5,
            least: [1, 1, 1],
            most: [1, 3, 1],
            free: 24,
        }
    }

    #[test]
    fn a_party_keeps_the_limits_of_its_roles_or_still_can() {
        let five = five();
        assert!(five.completed_by([1, 3, 1]));
        for incomplete in [[1, 2, 1], [0, 3, 1], [1, 0, 0], [0, 0, 0]] {
            assert!(five.admits(incomplete), "{incomplete:?}");
            assert!(!five.completed_by(incomplete), "{incomplete:?}");
        }
        // Two tanks; too much damage; a full party without a healer; six.
        for refused in [[2, 0, 0], [0, 4, 0], [1, 3, 0].map(|n| n + 1), [1, 4, 1]] {
            assert!(!five.admits(refused), "{refused:?}");
        }
        let duo = Composition { members: 2, ..five };
        assert!(
            !duo.admits([0, 1, 0]),
            "three roles do not fit into two places"
        );
    }

    #[test]
    fn a_role_without_a_least_and_a_most_has_no_limit() {
        let arena = Composition {
            members: 3,
            most: [0, 0, 1],
            ..Default::default()
        };
        assert!(arena.completed_by([3, 0, 0]) && arena.completed_by([0, 2, 1]));
        assert!(!arena.admits([0, 0, 2]));
    }

    #[test]
    fn classes_choose_roles_from_a_level_on() {
        let rules = DungeonMatching {
            class_roles: vec![
                ClassRole {
                    class: 3,
                    role: MatchRole::Damage,
                    level: 0,
                },
                ClassRole {
                    class: 3,
                    role: MatchRole::Tank,
                    level: 65,
                },
            ],
            ..Default::default()
        };
        assert!(rules.can_play(3, MatchRole::Damage, 1));
        assert!(!rules.can_play(3, MatchRole::Tank, 64) && rules.can_play(3, MatchRole::Tank, 65));
        assert!(!rules.can_play(3, MatchRole::Healer, 70));
        assert_eq!(MatchRole::from_client(2), Some(MatchRole::Healer));
        assert_eq!(MatchRole::from_client(3), None);
    }

    #[test]
    fn the_window_offers_what_can_be_entered_and_cleared() {
        let dungeon = |id, min_level| MatchedDungeon {
            id,
            composition: 17,
            min_level,
            max_level: 99,
            min_item_level: 0.0,
            coins: 0,
        };
        let temp = tempfile::tempdir().unwrap();
        // The boss of 9088, somebody else in 9087, and the boss of 9126.
        std::fs::write(
            temp.path().join("spawns.tsv"),
            "header\n9088\t488\t18\t0\t0\t0\n9087\t487\t1\t0\t0\t0\n9126\t126\t5000\t0\t0\t0\n",
        )
        .unwrap();
        let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let known = [(9088, 26), (9087, 20), (9126, 99), (9047, 10), (3105, 70)];
        catalog.dungeon_matching.dungeons = known.map(|(id, level)| dungeon(id, level)).into();
        let offered: Vec<i32> = catalog.offered_dungeons().map(|one| one.id).collect();
        assert_eq!(offered, [9088]);
        assert!(catalog.offered_dungeon(9087).is_none(), "without its boss");
        assert!(catalog.reachable_continents().contains(&9088));
        assert!(!catalog.reachable_continents().contains(&9087));
    }

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn the_client_catalog_has_dungeons_to_offer() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let mut catalog = RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let offered: Vec<i32> = catalog.offered_dungeons().map(|one| one.id).collect();
        println!("{} offered: {offered:?}", offered.len());
        // Nobody knows where they begin, or Serena, who starts the events of 9047, is nowhere.
        for closed in [3047, 3105, 3109, 3209, 9047] {
            assert!(!offered.contains(&closed), "{closed}");
        }
        assert!(offered.len() >= 18);
    }
}
