// SPDX-License-Identifier: AGPL-3.0-only
//! What boxes hold (`Gacha`, `ItemConversion`). A box gives all of its fixed goods for the
//! character who opens it and one draw. The client data ships the goods, but no chances
//! (`services/box_chances.tsv`), and of some boxes not even all goods (`services/box_goods.tsv`).

use super::*;

/// Whom goods are for: one bit per class, race and gender index, 0 for all of them.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(from = "[u32; 3]", into = "[u32; 3]")]
pub struct Recipients {
    pub classes: u32,
    pub races: u32,
    pub genders: u32,
}

impl From<[u32; 3]> for Recipients {
    fn from([classes, races, genders]: [u32; 3]) -> Self {
        Self {
            classes,
            races,
            genders,
        }
    }
}

impl From<Recipients> for [u32; 3] {
    fn from(whom: Recipients) -> Self {
        [whom.classes, whom.races, whom.genders]
    }
}

/// Class, race and gender index of a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opener {
    pub class: i32,
    pub race: i32,
    pub gender: i32,
}

impl Recipients {
    pub fn is_everybody(self) -> bool {
        self == Self::default()
    }

    fn include(self, opener: Opener) -> bool {
        let has = |set: u32, index: i32| {
            let bit = u32::try_from(index).ok();
            set == 0 || bit.and_then(|bit| set.checked_shr(bit)).unwrap_or(0) & 1 == 1
        };
        has(self.classes, opener.class)
            && has(self.races, opener.race)
            && has(self.genders, opener.gender)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum BoxKind {
    /// The client opens it in its box window.
    Window,
    /// A window box that also takes a key.
    Locked,
    /// It opens as soon as it is used.
    Direct,
    /// The player chooses from goods the client data does not ship.
    Choice,
}

/// An item with the least and the most of it.
pub type GoodRange = (u32, u32, u32);

/// A box with everything the client data says about it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ItemBox {
    pub id: u32,
    pub kind: BoxKind,
    /// Goods everybody of a kind gets, as item and amount; amount 0 where none is shipped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixed: Vec<(Recipients, Vec<(u32, u32)>)>,
    /// Goods of which one comes, as item, least and most.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub random: Vec<(Recipients, Vec<GoodRange>)>,
    /// How many goods each set holds of which one comes, where the goods are not shipped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<usize>,
    /// Items that open it, any of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<u32>,
}

/// One outcome of a draw: its chance and all it gives, as item, least and most.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxDraw {
    pub chance: f64,
    pub goods: Vec<GoodRange>,
}

/// What a character finds in a box.
#[derive(Clone, Debug, PartialEq)]
pub enum BoxContents {
    /// Goods, amounts or chances are not known.
    Unknown,
    /// Nothing is meant for this character.
    Nothing,
    Known {
        /// Item, least and most.
        fixed: Vec<GoodRange>,
        /// Their chances add up to 1; empty for a box without a draw.
        draws: Vec<BoxDraw>,
    },
}

impl RuntimeCatalog {
    pub fn item_box(&self, item: u32) -> Option<&ItemBox> {
        self.boxes.get(&item)
    }

    /// Whether somebody may find an item in the box `item` that `wanted` picks.
    pub fn box_may_give(&self, item: u32, wanted: impl Fn(u32) -> bool) -> bool {
        self.item_box(item).is_some_and(|known| {
            let fixed = known.fixed.iter().flat_map(|(_, goods)| goods);
            let random = known.random.iter().flat_map(|(_, goods)| goods);
            let gathered = tera_assets::box_goods(item).iter().map(|good| good.item);
            let shipped = fixed.map(|good| good.0).chain(random.map(|good| good.0));
            shipped.chain(gathered).any(wanted)
        })
    }

    /// What `opener` finds in the box `item`.
    pub fn box_contents(&self, item: u32, opener: Opener) -> BoxContents {
        let Some(known) = self.item_box(item) else {
            return BoxContents::Unknown;
        };
        if known.kind == BoxKind::Locked && known.keys.is_empty() {
            return BoxContents::Unknown;
        }
        let goods = tera_assets::box_goods(item);
        let fixed: Option<Vec<_>> = known
            .fixed
            .iter()
            .filter(|(whom, _)| whom.include(opener))
            .flat_map(|(_, items)| items)
            .map(|&(item, amount)| match amount {
                // One of a kind comes once; how many of another one is not shipped.
                0 if self.items.max_stack(item) <= 1 => Some((item, 1, 1)),
                0 => goods
                    .iter()
                    .find(|good| good.draw == 0 && good.item == item)
                    .map(|good| (item, good.min, good.max)),
                amount => Some((item, amount, amount)),
            })
            .collect();
        let draws = match known.random.iter().find(|(whom, _)| whom.include(opener)) {
            Some((whom, random)) => drawn(item, *whom, random),
            None if known.kind == BoxKind::Direct => gathered(known, goods),
            None if known.kind == BoxKind::Choice => None,
            None => Some(Vec::new()),
        };
        match (fixed, draws) {
            (Some(fixed), Some(draws)) if fixed.is_empty() && draws.is_empty() => {
                BoxContents::Nothing
            }
            (Some(fixed), Some(draws)) => BoxContents::Known { fixed, draws },
            _ => BoxContents::Unknown,
        }
    }
}

/// The draws of a list the client data ships. A single good needs no chance.
fn drawn(item: u32, whom: Recipients, goods: &[GoodRange]) -> Option<Vec<BoxDraw>> {
    let chances = if goods.len() == 1 {
        &[1.0][..]
    } else {
        tera_assets::box_chances(item, whom.into())?
    };
    (chances.len() == goods.len()).then(|| {
        let pairs = chances.iter().zip(goods);
        pairs
            .map(|(&chance, &good)| BoxDraw {
                chance,
                goods: vec![good],
            })
            .collect()
    })
}

/// The draws of a box whose drawn goods the client data does not ship. Where it tells how many
/// sets there are and how large, the known goods must agree.
fn gathered(known: &ItemBox, goods: &[tera_assets::BoxGood]) -> Option<Vec<BoxDraw>> {
    let mut draws: BTreeMap<u32, BoxDraw> = BTreeMap::new();
    for good in goods.iter().filter(|good| good.draw > 0) {
        let draw = draws.entry(good.draw).or_insert(BoxDraw {
            chance: good.chance,
            goods: Vec::new(),
        });
        draw.goods.push((good.item, good.min, good.max));
    }
    if draws.is_empty() {
        // Without a draw it has to have fixed goods, for somebody else at least.
        return (known.sets.is_empty() && !known.fixed.is_empty()).then(Vec::new);
    }
    let sorted = |mut sizes: Vec<usize>| {
        sizes.sort_unstable();
        sizes
    };
    let sizes = sorted(draws.values().map(|draw| draw.goods.len()).collect());
    (known.sets.is_empty() || sorted(known.sets.clone()) == sizes)
        .then(|| draws.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const WARRIOR: Opener = Opener {
        class: 0,
        race: 0,
        gender: 0,
    };
    const PRIEST: Opener = Opener {
        class: 6,
        race: 4,
        gender: 1,
    };

    fn catalog(boxes: Vec<ItemBox>) -> RuntimeCatalog {
        RuntimeCatalog {
            boxes: boxes.into_iter().map(|known| (known.id, known)).collect(),
            ..Default::default()
        }
    }

    fn empty(id: u32, kind: BoxKind) -> ItemBox {
        ItemBox {
            id,
            kind,
            fixed: Vec::new(),
            random: Vec::new(),
            sets: Vec::new(),
            keys: Vec::new(),
        }
    }

    fn class(index: u32) -> Recipients {
        [1 << index, 0, 0].into()
    }

    #[test]
    fn goods_are_for_those_they_name() {
        let everybody = Recipients::default();
        let elin = Recipients::from([0, 1 << 4, 1 << 1]);
        let catalog = catalog(vec![ItemBox {
            fixed: vec![
                (everybody, vec![(5, 2)]),
                (class(0), vec![(6, 1)]),
                (elin, vec![(7, 1)]),
            ],
            random: vec![(class(6), vec![(8, 3, 4)])],
            ..empty(1, BoxKind::Window)
        }]);
        assert_eq!(
            catalog.box_contents(1, WARRIOR),
            BoxContents::Known {
                fixed: vec![(5, 2, 2), (6, 1, 1)],
                draws: vec![],
            }
        );
        let draw = BoxDraw {
            chance: 1.0,
            goods: vec![(8, 3, 4)],
        };
        assert_eq!(
            catalog.box_contents(1, PRIEST),
            BoxContents::Known {
                fixed: vec![(5, 2, 2), (7, 1, 1)],
                draws: vec![draw],
            }
        );
    }

    #[test]
    fn what_is_not_known_stays_shut() {
        let everybody = Recipients::default();
        // Nobody knows the chances of a box with this number, nor what a choice offers.
        let two = vec![(8, 1, 1), (9, 1, 1)];
        let catalog = catalog(vec![
            ItemBox {
                fixed: vec![(everybody, vec![(5, 2)])],
                random: vec![(everybody, two)],
                ..empty(1, BoxKind::Window)
            },
            ItemBox {
                fixed: vec![(class(0), vec![(5, 1)])],
                ..empty(2, BoxKind::Window)
            },
            empty(3, BoxKind::Choice),
            empty(4, BoxKind::Direct),
            ItemBox {
                sets: vec![2, 1],
                ..empty(5, BoxKind::Direct)
            },
            ItemBox {
                fixed: vec![(everybody, vec![(5, 1)])],
                ..empty(6, BoxKind::Locked)
            },
        ]);
        let unknown = |item| catalog.box_contents(item, PRIEST) == BoxContents::Unknown;
        assert!(unknown(1) && unknown(3) && unknown(4) && unknown(5) && unknown(99));
        assert!(unknown(6), "nobody knows what opens it");
        assert_eq!(catalog.box_contents(2, PRIEST), BoxContents::Nothing);
    }

    #[test]
    fn a_box_may_give_what_anybody_finds_in_it() {
        let catalog = catalog(vec![
            ItemBox {
                fixed: vec![(class(0), vec![(5, 1)])],
                random: vec![(class(6), vec![(8, 1, 1), (9, 1, 1)])],
                ..empty(1, BoxKind::Window)
            },
            empty(203_981, BoxKind::Direct),
        ]);
        let gives = |item, good| catalog.box_may_give(item, |found| found == good);
        assert!(gives(1, 5) && gives(1, 9) && gives(203_981, 88_997));
        assert!(!gives(1, 7) && !gives(203_981, 5) && !gives(2, 5));
    }

    #[test]
    fn known_chances_must_fit_the_goods() {
        // Halloween Trick Box: nine goods for everybody.
        let chances = tera_assets::box_chances(557, [0; 3]).unwrap();
        assert_eq!(chances.len(), 9);
        let goods: Vec<_> = (0..9).map(|item| (item + 1, 1, 1)).collect();
        let draws = drawn(557, Recipients::default(), &goods).unwrap();
        assert_eq!(draws[4].chance, 0.6444);
        assert_eq!(drawn(557, Recipients::default(), &goods[..8]), None);
        assert_eq!(drawn(557, class(3), &goods), None);
    }

    #[test]
    fn goods_the_client_lacks_must_fit_its_sets() {
        // Naga Guard's Belongings: two sets of two and one of one.
        let known = |sets| ItemBox {
            sets,
            ..empty(203_981, BoxKind::Direct)
        };
        let goods = tera_assets::box_goods(203_981);
        let draws = gathered(&known(vec![2, 2, 1]), goods).unwrap();
        let chances: Vec<_> = draws.iter().map(|draw| draw.chance).collect();
        assert_eq!(chances, [0.3, 0.3, 0.4]);
        assert_eq!(draws[0].goods.len(), 2);
        assert_eq!(gathered(&known(vec![2, 2]), goods), None);
    }

    /// Run it with `--ignored` and `TERA_TEST_CATALOG` after changing the tables of presents.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn presents_can_be_used_and_not_sold_and_gifts_hold_something() {
        let dir = std::env::var_os("TERA_TEST_CATALOG").expect("TERA_TEST_CATALOG");
        let catalog = RuntimeCatalog::from_cache(Path::new(&dir)).unwrap();
        for present in tera_assets::login_rewards() {
            let item = present.item;
            assert!(
                catalog.items.use_effect(item).is_some(),
                "{item} has no use"
            );
            assert_eq!(catalog.items.sell_price(item), None, "{item} is worth gold");
            assert!((1..=catalog.items.max_stack(item)).contains(&present.amount));
        }
        for level in 1..=tera_assets::max_level() {
            let (gift, _) = tera_assets::return_gift(level).expect("a gift for every level");
            assert_eq!(catalog.items.sell_price(gift), None);
            for class in 0..13 {
                let opener = Opener {
                    class,
                    race: 0,
                    gender: 1,
                };
                let holds = matches!(
                    catalog.box_contents(gift, opener),
                    BoxContents::Known { .. }
                );
                // Classes that begin later have no box for lower levels.
                assert!(holds || level < 60, "{gift} is empty for class {class}");
            }
        }
    }

    /// Run it with `--ignored` and `TERA_TEST_CATALOG` after changing the tables or the client.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn quest_boxes_hold_something_for_every_class() {
        let dir = std::env::var_os("TERA_TEST_CATALOG").expect("TERA_TEST_CATALOG");
        let catalog = RuntimeCatalog::from_cache(Path::new(&dir)).unwrap();
        // Races and genders as the client creates the classes.
        let opener = |class| Opener {
            class,
            race: match class {
                9 | 12 => 3,
                8 | 11 => 4,
                _ => 0,
            },
            gender: i32::from(matches!(class, 8 | 9 | 11 | 12)),
        };
        let (mut unknown, mut nothing) = (BTreeSet::new(), BTreeSet::new());
        let mut open = 0;
        for quest in catalog.quests.values().filter(|quest| !quest.unavailable) {
            let rewards = quest.rewards.iter().flatten();
            for good in rewards.flat_map(|reward| &reward.items) {
                if catalog.item_box(good.item_id).is_none() {
                    continue;
                }
                for class in 0..13 {
                    if good.character_class.is_some_and(|only| only != class) {
                        continue;
                    }
                    match catalog.box_contents(good.item_id, opener(class)) {
                        BoxContents::Known { fixed, draws } => {
                            open += 1;
                            let sum: f64 = draws.iter().map(|draw| draw.chance).sum();
                            assert!(draws.is_empty() || (sum - 1.0).abs() < 0.002);
                            assert!(!(fixed.is_empty() && draws.is_empty()));
                        }
                        BoxContents::Unknown => {
                            unknown.insert(good.item_id);
                        }
                        BoxContents::Nothing => {
                            nothing.insert((good.item_id, class));
                        }
                    }
                }
            }
        }
        println!("open {open}, unknown {unknown:?}");
        // Jumpstart gear below the level of a new Reaper; nobody gives these quests.
        let jumpstart: BTreeSet<_> = (206_526..=206_531).map(|item| (item, 8)).collect();
        assert_eq!(nothing, jumpstart);
        assert_eq!(unknown.len(), 21);
        // Weapon, armour, gloves, boots and accessories of level 65.
        for item in [4926, 4929, 4932, 4935, 9485, 207_636, 207_749] {
            for class in 0..13 {
                let BoxContents::Known { fixed, .. } = catalog.box_contents(item, opener(class))
                else {
                    panic!("{item} is shut for class {class}");
                };
                for &(gear, ..) in &fixed {
                    let classes = catalog.items.wearers(gear).classes;
                    assert!(classes == 0 || classes >> class & 1 == 1, "{item}: {gear}");
                }
            }
        }
    }
}
