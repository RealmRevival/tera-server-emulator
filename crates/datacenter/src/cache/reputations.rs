// SPDX-License-Identifier: AGPL-3.0-only
//! Reputations: how many points of each a character can hold, and what the points buy.

use super::*;

/// A reputation (`ReputationSystem/NpcGuildList`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Reputation {
    pub id: i32,
    /// The heading it stands under in the reputation window.
    pub group: i32,
    /// The grade every character begins with. The server does not raise it.
    pub grade: i32,
    /// A character cannot hold more points.
    pub most_points: i32,
    /// What can be bought with its points, by item. Which shop sells it, the client data does not
    /// say (`services/point_shops.tsv`).
    #[serde(default)]
    pub goods: BTreeMap<u32, ReputationGood>,
}

/// The price of an item in points, and the grade it takes (`ReputationItem/SellItem`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ReputationGood {
    pub price: i32,
    pub grade: i32,
    /// Whether the dressing room shows it (`StyleShopItemList`).
    #[serde(default)]
    pub dressing_room: bool,
}

impl RuntimeCatalog {
    pub fn reputation(&self, id: i32) -> Option<&Reputation> {
        self.reputations.iter().find(|known| known.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoxContents, Opener};
    use std::collections::HashSet;
    use tera_assets::effects::PassivityEffectType;

    /// Merchants for points and for tokens, one of each shop.
    const MERCHANTS: [(u16, u32); 8] = [
        (183, 2058),
        (183, 2059),
        (2000, 60000),
        (2003, 6000),
        (411, 7002),
        (230, 1016),
        (63, 2951),
        (29, 6101),
    ];

    /// What battlegrounds pay.
    const CREDITS: i32 = 901;

    /// What placed monsters drop, what tokens and boxes among that or from quests give, and the
    /// gear for credits of battlegrounds.
    fn within_reach(catalog: &RuntimeCatalog) -> HashSet<u32> {
        let mut found = HashSet::new();
        for (_, spawn) in catalog.combat.all_spawns() {
            if let Some(npc) = catalog.combat.npc(spawn.npc) {
                let own = npc.class_loot.iter().map(|(_, bag)| bag);
                let bags = npc.loot_bags.iter().chain(own);
                let bags = bags.flat_map(|bag| bag.items.iter());
                found.extend(bags.map(|item| item.item_id));
                found.extend(npc.loot.iter().flatten().map(|item| item.item_id));
            }
        }
        for task in catalog.quests.values().flat_map(|quest| &quest.tasks) {
            found.extend(task.granted_items.iter().map(|item| item.item_id));
        }
        let shop = tera_assets::battleground_shop(CREDITS).unwrap();
        found.extend(
            shop.tabs
                .iter()
                .flat_map(|tab| &tab.goods)
                .map(|good| good.0),
        );
        let mut tokens: Vec<u32> = found.iter().copied().collect();
        while let Some(token) = tokens.pop() {
            let known = catalog.item_box(token);
            for class in (0..13).filter(|_| known.is_some()) {
                let opener = Opener {
                    class,
                    race: 0,
                    gender: 0,
                };
                if let BoxContents::Known { fixed, draws } = catalog.box_contents(token, opener) {
                    let drawn = draws.iter().flat_map(|draw| &draw.goods);
                    for &(item, _, _) in fixed.iter().chain(drawn) {
                        if found.insert(item) {
                            tokens.push(item);
                        }
                    }
                }
            }
            let shop = tera_assets::token_shop(token);
            let shop = shop.filter(|_| !catalog.items.is_event_item(token));
            for &(item, _) in shop
                .iter()
                .flat_map(|shop| &shop.tabs)
                .flat_map(|t| &t.goods)
            {
                if !catalog.items.is_event_item(item) && found.insert(item) {
                    tokens.push(item);
                }
            }
        }
        found
    }

    /// What a player can do with `item` on this server, if anything.
    fn use_of(catalog: &RuntimeCatalog, reach: &HashSet<u32>, item: u32) -> Option<&'static str> {
        let items = &catalog.items;
        let level = |item| items.wearers(item).level;
        let gear = |fits: &dyn Fn(u32) -> bool| reach.iter().any(|&item| fits(item));
        if let Some(shop) = tera_assets::token_shop(item) {
            let mut goods = shop.tabs.iter().flat_map(|tab| &tab.goods);
            let all = goods.all(|&(item, _)| use_of(catalog, reach, item).is_some());
            return all.then_some("token");
        }
        if catalog.item_box(item).is_some() {
            // Every class finds something in it, and all of that has a use.
            let all = (0..13).all(|class| {
                let opener = Opener {
                    class,
                    race: 0,
                    gender: 0,
                };
                let BoxContents::Known { fixed, draws } = catalog.box_contents(item, opener) else {
                    return false;
                };
                let drawn = draws.iter().flat_map(|draw| &draw.goods);
                let mut goods = fixed.iter().chain(drawn);
                goods.all(|&(item, _, _)| {
                    let useful = use_of(catalog, reach, item).is_some();
                    if !useful {
                        println!("no use for {item}");
                    }
                    useful
                })
            });
            return all.then_some("box");
        }
        if let Some(crystal) = items.crystal(item) {
            let works = crystal.passivities.iter().any(|id| {
                let effect = catalog.passivities.get(id);
                let effect = effect.and_then(|e| PassivityEffectType::from_id(e.r#type));
                effect.is_some_and(PassivityEffectType::implemented)
            });
            let socket = |gear: u32| {
                let slot = items.slot(gear).unwrap_or(0);
                items.sockets(gear) > 0
                    && crystal.part.slots().contains(&slot)
                    && level(gear) >= level(item)
            };
            return (works && gear(&socket)).then_some("crystal");
        }
        if let Some(crest) = items.crest(item).and_then(|id| catalog.crest(id)) {
            let class = catalog.class_crests(crest.character_class);
            return class.contains(&crest).then_some("glyph");
        }
        if items.slot(item).is_some() {
            return Some("worn");
        }
        if catalog.cards.fragment(item).is_some() {
            return Some("card");
        }
        // What a cube or refiner takes has to be had as well: Vanguard requests pay noctenium.
        let requests = catalog.vanguard().requests.iter();
        let had = |material: &u32| {
            let mut paid = requests.clone().flat_map(|request| &request.pay);
            reach.contains(material) || paid.any(|pay| pay.item_id == *material)
        };
        let cubes = &catalog.cubes;
        let takes = cubes
            .refiner(item)
            .into_iter()
            .flat_map(|one| &one.materials);
        let fuses = cubes.cube(item).filter(|cube| !cube.results.is_empty());
        let fuses = fuses.into_iter().flat_map(|cube| &cube.materials);
        if takes.map(|one| &one.0).chain(fuses).any(had) {
            return Some("cube");
        }
        if items.companion(item).is_some() {
            return Some("companion");
        }
        let crafts = |gear| tera_assets::mythic_craft(gear).is_some_and(|it| it.core_id == item);
        if gear(&crafts) {
            return Some("mythic gear");
        }
        if let Some(token) = catalog.option_changes.token(item) {
            return gear(&|gear| token.group(gear).is_some()).then_some("options");
        }
        let polishes = |class| {
            catalog.class_polishings(class).any(|polishing| {
                let mut paid = polishing.effects.iter().flat_map(|effect| &effect.items);
                let mut scrolls = polishing.scrolls.iter();
                paid.any(|paid| paid.item_id == item) || scrolls.any(|s| s.item_id == item)
            })
        };
        if items.looks().dye(item).is_some() {
            return Some("dye");
        }
        if catalog.taught_by(item).is_some() {
            return Some("design");
        }
        if tera_assets::skill_polishing_item(item).is_some() || (0..13).any(polishes) {
            return Some("skills");
        }
        if items.use_effect(item).is_some() || tera_assets::ep_item(item).is_some() {
            return Some("used");
        }
        let has = |list: &[(u32, u32)]| list.iter().any(|&(material, _)| material == item);
        let upgrades = |gear| {
            let enchant = items.enchant_row(gear).is_some_and(|(row, most)| {
                (0..most)
                    .filter_map(|at| tera_assets::enchant_step(row, at))
                    .any(|step| has(&step.materials))
            });
            let repair = items.repair_row(gear).is_some_and(|row| {
                (0..=15)
                    .filter_map(|at| tera_assets::repair_cost(row, at))
                    .any(|cost| has(&cost.materials))
            });
            enchant || repair
        };
        if gear(&upgrades) {
            return Some("material");
        }
        let mut tasks = catalog.quests.values().flat_map(|quest| &quest.tasks);
        let wanted = tasks.any(|task| task.objectives.iter().any(|o| o.item_id == item));
        wanted.then_some("quest")
    }

    /// Nobody pays for something that does nothing on this server.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn everything_on_sale_has_a_use_that_players_can_reach() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let mut catalog = RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let reach = within_reach(&catalog);
        let (mut uses, mut useless) = (BTreeMap::new(), Vec::new());
        let merchants =
            MERCHANTS.map(|(zone, template)| tera_assets::merchant_shop(zone, template));
        let windows = [
            tera_assets::battleground_shop(CREDITS),
            tera_assets::ace_shop(),
        ];
        for shop in merchants.into_iter().chain(windows) {
            let shop = shop.unwrap();
            for &(item, _) in shop.tabs.iter().flat_map(|tab| &tab.goods) {
                let combined = || {
                    let made = catalog.items.mix(item)?.result.0;
                    use_of(&catalog, &reach, made).map(|_| "combined")
                };
                match use_of(&catalog, &reach, item).or_else(combined) {
                    Some(name) => *uses.entry(name).or_insert(0) += 1,
                    None => useless.push(item),
                }
            }
        }
        let vanguard = catalog.reputation(catalog.vanguard().reputation).unwrap();
        for (&item, _) in vanguard.goods.iter().filter(|(_, good)| good.dressing_room) {
            let worn = use_of(&catalog, &reach, item) == Some("worn");
            if !worn || (0..13).all(|class| !catalog.items.fits_class(item, class)) {
                useless.push(item);
            }
        }
        assert!(useless.is_empty(), "{useless:?}; {uses:?}");
        println!("{uses:?}");
        // The option scrolls of Mahtnan's gear, which nobody can get, would not pass.
        assert_eq!(use_of(&catalog, &reach, 4903), None);
    }

    /// What the merchants sell exists in the client data, with a price that a character can hold.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn the_client_catalog_prices_what_merchants_sell_for_points() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::from_cache(&path).unwrap();
        let paying = [609, 616, 617].map(|id| {
            let known = catalog.reputation(id).unwrap();
            (
                known.group,
                known.grade,
                known.most_points,
                known.goods.len(),
            )
        });
        assert_eq!(
            paying,
            [
                (3, 6, 20_000, 582),
                (13, 5, 100_000, 18),
                (11, 5, 100_000, 19)
            ]
        );
        // The dressing room has costumes for half a year, at three prices.
        let vanguard = catalog.reputation(catalog.vanguard().reputation).unwrap();
        let mut costumes = BTreeMap::new();
        for (&item, good) in &vanguard.goods {
            if good.dressing_room {
                let kind = catalog.items.category(item).unwrap();
                assert!(kind.starts_with("style_"), "{item}: {kind}");
                assert!(!catalog.items.is_event_item(item), "{item}");
                assert_eq!(catalog.items.lifetime(item), Some(180 * 86_400), "{item}");
                assert!(good.grade <= vanguard.grade, "{item}");
                *costumes.entry(good.price).or_insert(0) += 1;
            }
        }
        assert_eq!(costumes.values().sum::<i32>(), 341);
        assert_eq!(
            costumes.into_keys().collect::<Vec<_>>(),
            [1_200, 2_800, 4_200]
        );
        let merchants = [(183, 2058), (183, 2059), (2000, 60000), (2003, 6000)]
            .map(|(zone, template)| tera_assets::merchant_shop(zone, template));
        for shop in merchants
            .into_iter()
            .chain([tera_assets::battleground_shop(CREDITS)])
        {
            let shop = shop.unwrap();
            let tera_assets::Currency::Reputation(id) = shop.currency else {
                panic!("{} takes no points", shop.menu_id);
            };
            let known = catalog.reputation(id).unwrap();
            for &(item, _) in shop.tabs.iter().flat_map(|tab| &tab.goods) {
                let good = known.goods[&item];
                assert!((1..=known.most_points).contains(&good.price), "{item}");
                assert!(good.grade <= known.grade, "{item}");
                assert!(!catalog.items.is_event_item(item), "{item}");
            }
        }
    }
}
