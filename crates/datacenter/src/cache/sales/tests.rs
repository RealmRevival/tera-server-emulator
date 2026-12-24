// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn merchants_pay_the_price_of_the_client_unless_it_makes_money_from_nothing() {
    let quest = |tasks: &str, start: u32| {
        format!(
            r#"{{"QuestId":{start},"IsMission":false,"StartingItems":[{{"ItemId":{start},"Amount":1}}],"Tasks":[{tasks}]}}"#
        )
    };
    let items = serde_json::from_str(
        r#"{"equipment":{},"categories":{},"cooldowns":{},"untradable":[13],"sell_prices":
            {"1":180,"2":0,"3":70,"4":70,"5":70,"10":100,"11":100,"12":100,"13":100,"14":100,"15":100}}"#,
    )
    .unwrap();
    let store = r#"[{"TemplateId":3,"Name":"Free","Price":900}]"#;
    // 11 is a present, 12 is needed by its quest, 13 cannot be passed on, 14 comes from a task
    // that also looks at 15.
    let quests = [
        quest(
            r#"{"Id":1,"Kind":2,"Objectives":[{}],"ConsumedItems":[{"ItemId":15,"Amount":1}],
            "GrantedItems":[{"ItemId":14,"Amount":1},{"ItemId":15,"Amount":1}]}"#,
            11,
        ),
        quest(r#"{"Id":1,"Kind":2,"Objectives":[{"ItemId":12}]}"#, 12),
        quest(r#"{"Id":1,"Kind":2,"Objectives":[{}]}"#, 13),
    ];
    let shop = r#"{"Name":"Shop","ZoneId":5,"Position":[0,0,0],"Radius":9,"Offers":[
        {"ItemId":4,"BuyPrice":60},{"ItemId":5,"BuyPrice":80},{"ItemId":6,"BuyPrice":80}]}"#;
    let quests: Vec<JournalQuest> = quests
        .iter()
        .map(|quest| serde_json::from_str(quest).unwrap())
        .collect();
    let catalog = RuntimeCatalog {
        items,
        shop_items: serde_json::from_str(store).unwrap(),
        quests: quests
            .into_iter()
            .map(|quest| (quest.quest_id, quest))
            .collect(),
        storefronts: vec![serde_json::from_str(shop).unwrap()],
        ..Default::default()
    };
    let pays = |item| catalog.merchant_pays(item, None);
    assert_eq!(
        [pays(1), pays(2), pays(10)],
        [Some(180), Some(0), Some(100)]
    );
    // Never more than a merchant asks; nothing the client does not let players sell.
    assert_eq!(
        [pays(4), pays(5), pays(6), pays(7)],
        [Some(60), Some(70), None, None]
    );
    // The native store gives 3 away.
    assert_eq!(pays(3), None);
    assert_eq!(
        [pays(11), pays(12), pays(13), pays(14), pays(15)],
        [Some(100), None, None, None, Some(100)]
    );
    // A merchant of the local rules has prices of its own, within the same limits.
    let own = |item| catalog.merchant_pays(item, Some(65));
    assert_eq!([own(1), own(7), own(4)], [Some(65), Some(65), Some(60)]);
    assert_eq!([own(3), own(14)], [None, None]);
}

/// Turns items into others, for `price` in copper. Amounts are averages.
#[derive(Clone, Debug)]
struct Exchange {
    by: String,
    price: f64,
    takes: Vec<(u32, f64)>,
    gives: Vec<(u32, f64)>,
}

/// Exchanges that begin with one `item`. More than one material belongs into [`recipes`].
fn exchanges_of(catalog: &RuntimeCatalog, item: u32) -> Vec<Exchange> {
    let mut found = Vec::new();
    let mut add = |by: &str, price: f64, takes: Vec<(u32, f64)>, gives: Vec<(u32, f64)>| {
        let by = format!("{by} {item}");
        found.push(Exchange {
            by,
            price,
            takes,
            gives,
        });
    };
    if let Some(known) = catalog.item_box(item) {
        let average = |&(good, least, most): &GoodRange| (good, f64::from(least + most) / 2.0);
        let mut seen = Vec::new();
        for (class, race, gender) in openers() {
            let opener = Opener {
                class,
                race,
                gender,
            };
            let BoxContents::Known { fixed, draws } = catalog.box_contents(item, opener) else {
                continue;
            };
            let mut gives: Vec<_> = fixed.iter().map(average).collect();
            for draw in &draws {
                let goods = draw.goods.iter().map(average);
                gives.extend(goods.map(|(good, amount)| (good, amount * draw.chance)));
            }
            if seen.contains(&gives) {
                continue;
            }
            seen.push(gives.clone());
            if known.keys.is_empty() {
                add("open", 0.0, vec![(item, 1.0)], gives);
            } else {
                for &key in &known.keys {
                    add("unlock", 0.0, vec![(item, 1.0), (key, 1.0)], gives.clone());
                }
            }
        }
    }
    for (good, price) in tera_assets::token_offers(item) {
        add(
            "trade in",
            0.0,
            vec![(item, f64::from(price))],
            vec![(good, 1.0)],
        );
    }
    if let Some(craft) = tera_assets::mythic_craft(item) {
        let materials = craft.materials.iter();
        let mut takes: Vec<_> = materials.map(|&(id, n)| (id, f64::from(n))).collect();
        takes.extend([(item, 1.0), (craft.core_id, 1.0)]);
        let gives = vec![(craft.result_id, 1.0)];
        add("mythic craft", craft.price as f64, takes, gives);
    }
    // Enchanted as far as it goes; what the way there costs on average, without the levels that
    // failures take away.
    let (mut price, mut takes) = (0.0, vec![(item, 1.0)]);
    let row = catalog.items.enchant_row(item);
    for enchant in 0..=row.map_or(0, |(_, most)| most) {
        if let Some(rule) = catalog.decomposition(item) {
            let fixed = rule.fixed_at(enchant);
            let fixed = fixed.map(|output| (output.item_id, f64::from(output.amount)));
            let random = tera_assets::dismantle_random_outputs(rule.id, enchant).iter();
            let random = random.map(|output| {
                let amount = f64::from(output.min + output.max) / 2.0;
                (output.item_id, output.probability * amount)
            });
            let gives: Vec<_> = fixed.chain(random).collect();
            if !gives.is_empty() {
                add(
                    &format!("dismantle +{enchant}"),
                    price,
                    takes.clone(),
                    gives,
                );
            }
        }
        if let Some(evolution) = tera_assets::evolution(item, enchant) {
            let mut takes = takes.clone();
            takes.extend(
                evolution
                    .materials
                    .iter()
                    .map(|&(id, n)| (id, f64::from(n))),
            );
            let gives = vec![(evolution.result_id, 1.0)];
            add(
                &format!("evolve +{enchant}"),
                price + evolution.price as f64,
                takes,
                gives,
            );
        }
        let step = row.and_then(|(row, _)| tera_assets::enchant_step(row, enchant));
        let Some(step) = step.filter(|step| step.chance > 0.0) else {
            break;
        };
        let tries = 1.0 / f64::from(step.chance.min(1.0));
        price += step.price as f64 * tries;
        takes.extend(
            step.materials
                .iter()
                .map(|&(id, n)| (id, f64::from(n) * tries)),
        );
    }
    found
}

/// Every class, race and gender index.
fn openers() -> impl Iterator<Item = (i32, i32, i32)> {
    (0..13 * 6 * 2).map(|n| (n % 13, n / 13 % 6, n / 78))
}

/// Combining outside of quests, and at the steps of quests, with the average yield.
fn combinations(catalog: &RuntimeCatalog) -> Vec<Exchange> {
    let average = |(item, amount): (u32, u32), chance: f64| (item, f64::from(amount) * chance);
    let all = |takes: Vec<(u32, u32)>| takes.into_iter().map(|one| average(one, 1.0)).collect();
    let mixes = catalog.items.mixes.iter();
    let mixes = mixes.filter(|(start, _)| !catalog.is_used_by_quests(**start));
    let outside = mixes.map(|(&start, mix)| {
        let mut gives = vec![average(mix.result, mix.chance)];
        gives.extend(mix.failure.map(|left| average(left, 1.0 - mix.chance)));
        Exchange {
            by: format!("combine with {start}"),
            price: 0.0,
            takes: all(mix.takes(start)),
            gives,
        }
    });
    let tasks = catalog.quests.values().flat_map(|quest| {
        let id = quest.quest_id;
        quest.tasks.iter().map(move |task| (id, task))
    });
    let at_steps = tasks.flat_map(|(quest, task)| {
        task.crafts.iter().map(move |craft| {
            let materials = craft.materials.iter();
            let materials = materials.map(|one| (one.item_id, one.amount as u32));
            let mut takes: Vec<_> = materials.collect();
            if catalog
                .items
                .mix(craft.tool)
                .is_none_or(|mix| mix.uses_start)
            {
                takes.push((craft.tool, 1));
            }
            let result = (craft.result.item_id, craft.result.amount as u32);
            Exchange {
                by: format!("combine with {} at a step of {quest}", craft.tool),
                price: 0.0,
                takes: all(takes),
                gives: vec![average(result, 1.0)],
            }
        })
    });
    outside.chain(at_steps).collect()
}

/// The work on `recipe` with an additive or without, criticals by their `chance`.
fn work(recipe: &Recipe, additive: Option<u32>, chance: f64) -> Exchange {
    let chance = chance.min(1.0);
    let materials = recipe.materials.iter();
    let materials = materials.map(|one| (one.item_id, f64::from(one.amount)));
    let mut gives = vec![(
        recipe.result_item_id,
        (1.0 - chance) * f64::from(recipe.result_count),
    )];
    let critical = chance * f64::from(recipe.critical_count);
    if recipe.critical_item_id == recipe.result_item_id {
        gives[0].1 += critical;
    } else if recipe.critical_item_id > 0 {
        gives.push((recipe.critical_item_id, critical));
    }
    Exchange {
        by: format!("craft {} with {additive:?}", recipe.id),
        price: 0.0,
        takes: materials.chain(additive.map(|item| (item, 1.0))).collect(),
        gives,
    }
}

/// Exchanges of several materials that players can repeat: combining, and every recipe, of all
/// grades, without an additive and with each, with the average yield, criticals included.
fn recipes(catalog: &RuntimeCatalog) -> Vec<Exchange> {
    let mut found = Vec::new();
    for recipe in catalog.recipes() {
        let known = tera_assets::craft_result(recipe.id).critical_chance;
        let additives = tera_assets::additives(recipe.profession).filter(|_| known > 0.0);
        found.push(work(recipe, None, known));
        found.extend(additives.map(|(item, more)| work(recipe, Some(item), known + more)));
    }
    found.extend(combinations(catalog));
    found.extend(fusions(catalog));
    found
}

/// Cubes with each of their materials alone, and refiners, with the average yield.
fn fusions(catalog: &RuntimeCatalog) -> Vec<Exchange> {
    let mut found = Vec::new();
    for cube in &catalog.cubes.cubes {
        for &material in &cube.materials {
            let results = cube.outcomes(&[material]);
            let all: f64 = results.iter().map(|result| result.2).sum();
            let gives = results.iter();
            let gives = gives.map(|one| (one.0, f64::from(one.1) * one.2 / all));
            found.push(Exchange {
                by: format!("fuse {material} with {}", cube.id),
                price: 0.0,
                takes: vec![(material, f64::from(cube.slots)), (cube.id, 1.0)],
                gives: gives.collect(),
            });
        }
    }
    for refiner in &catalog.cubes.refiners {
        let yields = tera_assets::refiner_yields(refiner.id).iter();
        let average = yields
            .map(|one| one.0 * f64::from(one.1 + one.2) / 2.0)
            .sum();
        for &(material, amount) in &refiner.materials {
            found.push(Exchange {
                by: format!("refine {material} with {}", refiner.id),
                price: 0.0,
                takes: vec![(material, f64::from(amount)), (refiner.id, 1.0)],
                gives: vec![(refiner.result, average)],
            });
        }
    }
    found
}

/// What one `item` takes that no merchant may sell: the gold for the goods of merchants in it, or
/// what merchants pay for a found one, which can be nothing. And whether it takes any such goods.
fn outlay(
    catalog: &RuntimeCatalog,
    costs: &HashMap<u32, f64>,
    item: u32,
    steps: u32,
) -> (f64, bool) {
    if let Some(&cost) = costs.get(&item) {
        return (cost, true);
    }
    let found = catalog.merchant_pays(item, None).unwrap_or(0) as f64;
    let mut recipes = catalog
        .recipes()
        .filter(|recipe| recipe.result_item_id == item);
    if let Some(recipe) = recipes.next().filter(|_| steps > 0 && found == 0.0) {
        let known = tera_assets::craft_result(recipe.id).critical_chance;
        let work = work(recipe, None, known);
        let made = work.gives[0].1;
        let parts = work.takes.iter().map(|&(item, amount)| {
            let (cost, bought) = outlay(catalog, costs, item, steps - 1);
            (cost * amount / made, bought)
        });
        return parts.fold((0.0, false), |all, one| (all.0 + one.0, all.1 || one.1));
    }
    (found, false)
}

/// Tells what work brings beyond the [`outlay`] for its materials. Only production points and the
/// finding of the materials limit this gold, so it is for people to judge.
fn report_gains(catalog: &RuntimeCatalog, costs: &HashMap<u32, f64>, pays: impl Fn(u32) -> f64) {
    let mut gains = Vec::new();
    for recipe in catalog.recipes() {
        let known = tera_assets::craft_result(recipe.id).critical_chance;
        let work = work(recipe, None, known);
        let (mut takes, mut bought) = (0.0, false);
        for &(item, amount) in &work.takes {
            let one = outlay(catalog, costs, item, 3);
            takes += one.0 * amount / 10_000.0;
            bought |= one.1;
        }
        let brings = work.gives.iter().map(|&(item, amount)| amount * pays(item));
        let brings = brings.sum::<f64>() / 10_000.0;
        let each = (brings - takes) / f64::from(recipe.production_points.max(1));
        if each > 0.0 {
            gains.push((bought, each, recipe, takes, brings));
        }
        for way in exchanges_of(catalog, recipe.result_item_id) {
            for &(item, back) in way.gives.iter().filter(|_| way.by.starts_with("dismantle")) {
                let taken = work.takes.iter().find(|taken| taken.0 == item);
                if let Some(&(_, taken)) = taken.filter(|taken| back >= taken.1) {
                    println!(
                        "{}: {} gives {back:.1} of {item} back, the work takes {taken}",
                        recipe.id, way.by
                    );
                }
            }
        }
    }
    gains.sort_by(|a, b| (a.0, b.1).partial_cmp(&(b.0, a.1)).unwrap());
    for (bought, each, recipe, takes, brings) in gains {
        println!(
            "{} (grade {}) {}: {brings:.2} gold for {takes:.2}, {each:.2} a production point",
            recipe.id,
            recipe.grade,
            if bought {
                "with goods of merchants"
            } else {
                "from found materials only"
            },
        );
    }
}

/// Everything that brings more gold than it costs. `costs` begins with what items cost that can
/// be had as often as wanted; whoever gets a `bound` item for nothing can use it, but not sell it.
fn machines(
    pays: impl Fn(u32) -> f64,
    exchanges_of: impl Fn(u32) -> Vec<Exchange>,
    mut exchanges: Vec<Exchange>,
    mut costs: HashMap<u32, f64>,
    bound: &HashSet<u32>,
) -> Vec<String> {
    let cost = |costs: &HashMap<u32, f64>, &(item, amount): &(u32, f64)| {
        let free = bound.contains(&item).then_some(0.0);
        Some(amount * free.or_else(|| costs.get(&item).copied())?)
    };
    let total = |costs: &HashMap<u32, f64>, exchange: &Exchange| {
        let takes = exchange.takes.iter().map(|taken| cost(costs, taken));
        Some(exchange.price + takes.sum::<Option<f64>>()?)
    };
    let mut expanded = HashSet::new();
    // What an item costs at least, over any number of exchanges.
    for round in 0.. {
        assert!(round < 60, "some exchange multiplies its own materials");
        let known: Vec<_> = costs.keys().chain(bound).copied().collect();
        let mut changed = false;
        for item in known {
            if expanded.insert(item) {
                exchanges.extend(exchanges_of(item));
                changed = true;
            }
        }
        for exchange in &exchanges {
            let Some(total) = total(&costs, exchange) else {
                continue;
            };
            for &(good, amount) in exchange.gives.iter().filter(|(_, amount)| *amount > 0.0) {
                let each = total / amount;
                if costs.get(&good).is_none_or(|&known| each < known - 1e-6) {
                    costs.insert(good, each);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut found: Vec<_> = costs
        .iter()
        .filter(|&(&item, &cost)| pays(item) > cost + 1e-6)
        .map(|(&item, cost)| format!("{item} costs {cost} and sells for {}", pays(item)))
        .collect();
    // Goods of one exchange that only together bring more than it costs.
    for exchange in &exchanges {
        let brings: f64 = exchange
            .gives
            .iter()
            .map(|&(good, amount)| amount * pays(good))
            .sum();
        if let Some(total) = total(&costs, exchange).filter(|total| brings > total + 1e-6) {
            found.push(format!("{} costs {total} and brings {brings}", exchange.by));
        }
    }
    found.sort();
    found
}

#[test]
fn a_recipe_that_pays_on_average_is_found() {
    // A jewel for 11 of 100 copper that sells for 1,000, and five of them on a critical.
    let found = |critical: f64, bound: &[u32]| {
        let recipe = Exchange {
            by: "craft".into(),
            price: 100.0,
            takes: vec![(1, 10.0)],
            gives: vec![(2, 1.0 + 4.0 * critical)],
        };
        let pays = |item| if item == 2 { 1_000.0 } else { 0.0 };
        let bound = bound.iter().copied().collect();
        machines(
            pays,
            |_| Vec::new(),
            vec![recipe],
            [(1, 100.0)].into(),
            &bound,
        )
    };
    assert_eq!(found(0.02, &[]), Vec::<String>::new());
    assert!(!found(0.03, &[]).is_empty());
    // Something every character begins with costs nothing, and does not count when sold itself.
    assert!(!found(0.0, &[1]).is_empty());
    assert_eq!(found(0.0, &[2]), Vec::<String>::new());
}

#[test]
#[ignore = "requires a local GF catalog"]
fn nothing_free_or_cheaper_turns_into_gold_in_the_client_catalog() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let catalog = RuntimeCatalog::from_cache(&path).unwrap();
    assert!(catalog.items.sell_prices.len() > 27_000);
    // A Diamond at the price of the client, and what the fishing missions give once.
    assert_eq!(catalog.merchant_pays(369, None), Some(100_000_000));
    assert_eq!(catalog.merchant_pays(206000, None), Some(1_000));
    assert_eq!(catalog.merchant_pays(204052, None), Some(1_000));

    let limits = catalog.find_sale_limits();
    let asks = limits.asks.iter().map(|(&item, &ask)| (item, ask as f64));
    let costs = asks
        .chain(limits.refused.iter().map(|&item| (item, 0.0)))
        .collect();
    // The improved feedstock of the dark shards, from twenty others.
    let feedstock = catalog.items.mix(98713).unwrap();
    assert_eq!(feedstock.materials, [(98675, 20)]);
    assert_eq!((feedstock.result, feedstock.chance), ((98677, 1), 1.0));
    assert_eq!(
        catalog
            .items
            .mixes
            .values()
            .filter(|mix| mix.chance < 1.0)
            .count(),
        13
    );
    // The texts of the client: "Combine 10", "Collect 5", "100 shards", "combine 15", "combine 6".
    for (start, all) in [
        (9369, 10),
        (21302, 5),
        (207596, 100),
        (155011, 15),
        (94101, 6),
    ] {
        assert_eq!(
            catalog.items.mix(start).unwrap().takes(start),
            [(start, all)]
        );
    }
    // Recipes for dishes stay.
    assert!(!catalog.items.mix(71405).unwrap().uses_start);
    // The recipe that a quest gives is for its step, the one that merchants sell is not.
    assert!(catalog.is_used_by_quests(80277) && !catalog.is_used_by_quests(71405));
    let kit: HashSet<u32> = (0..13)
        .flat_map(tera_assets::starting_kit)
        .map(|own| own.item)
        .collect();
    let pays = |item| catalog.merchant_pays(item, None).unwrap_or(0) as f64;
    let ways = |item| {
        let mut ways = exchanges_of(&catalog, item);
        // The bound copies of a starting kit cannot be dismantled either.
        ways.retain(|way| !kit.contains(&item) || !way.by.starts_with("dismantle"));
        ways
    };
    let mut recipes = recipes(&catalog);
    assert!(recipes.len() > 218);
    let costs: HashMap<u32, f64> = costs;
    let found = machines(pays, ways, recipes.clone(), costs.clone(), &kit);
    assert!(found.is_empty(), "{}: {found:#?}", found.len());

    report_gains(&catalog, &costs, pays);
    // Work with goods of merchants does not pay either for who found the other materials and
    // could sell them. Recipes of found things alone may.
    recipes.retain(|recipe| {
        recipe
            .takes
            .iter()
            .any(|(item, _)| costs.contains_key(item))
    });
    let mut worth = costs;
    for &(item, _) in recipes.iter().flat_map(|recipe| &recipe.takes) {
        if pays(item) > 0.0 {
            worth.entry(item).or_insert(pays(item));
        }
    }
    let found = machines(pays, |_| Vec::new(), recipes, worth, &kit);
    assert!(found.is_empty(), "{}: {found:#?}", found.len());
}

/// The song for mythical gear, its boxes, the gear, its pollen and what combining makes of pollen,
/// seals and glyphs: even with materials for no more than merchants pay for them, nothing on the
/// way sells for more than it costs.
#[test]
#[ignore = "requires a local GF catalog"]
fn crafting_mythical_gear_makes_no_money() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let catalog = RuntimeCatalog::load(&path).unwrap();
    let pays = |item| catalog.merchant_pays(item, None).unwrap_or(0) as f64;
    let mut costs: HashMap<u32, f64> = (9_456..=9_463).map(|item| (item, pays(item))).collect();
    let goods = tera_assets::merchant_items(183, 2_007);
    let kit = goods.iter().find(|good| good.item_id == 90_186).unwrap();
    costs.insert(kit.item_id, kit.buy_price as f64);
    // Two songs, a glyph from seals, an emblem from glyphs and a crystal from pollen.
    let mut made = recipes(&catalog);
    made.retain(|made| {
        made.gives
            .iter()
            .any(|gives| (9_456..=9_466).contains(&gives.0))
    });
    let mut takes: Vec<_> = made.iter().map(|made| made.takes.clone()).collect();
    takes.sort_by_key(|takes| takes[0].0);
    let songs = [(9_460, 7.0, 20.0), (9_462, 1.0, 8.0)];
    let [luminous, crystal] = songs.map(|(item, n, kits)| vec![(item, n), (90_186, kits)]);
    let [glyph, emblem, melted] = [(9_457, 8.0), (9_458, 6.0), (9_461, 3.0)].map(|one| vec![one]);
    assert_eq!(takes, [glyph, emblem, luminous, melted, crystal]);
    let ways = |item| exchanges_of(&catalog, item);
    // The walk really reaches the end of the chain.
    assert_eq!(tera_assets::token_offers(9_466).count(), 4);
    for (chest, _) in tera_assets::token_offers(9_466) {
        assert!(!ways(chest).is_empty(), "{chest} opens");
        for gear in ways(chest).iter().flat_map(|open| &open.gives) {
            let apart = ways(gear.0);
            let mut gives = apart.iter().flat_map(|way| &way.gives);
            assert!(gives.any(|&(good, _)| good == 9_461), "{gear:?}");
        }
    }
    let found = machines(pays, ways, made, costs, &HashSet::new());
    assert!(found.is_empty(), "{found:#?}");
}

/// What merchants pay for `item` at most, over what it opens to, is traded in for, dismantles to
/// and becomes. Exchanges that take anything else count as if that were free.
fn worth(catalog: &RuntimeCatalog, item: u32, seen: &mut Vec<u32>) -> f64 {
    let mut best = catalog.merchant_pays(item, None).unwrap_or(0) as f64;
    if seen.contains(&item) || seen.len() > 5 {
        return best;
    }
    seen.push(item);
    for exchange in exchanges_of(catalog, item) {
        let taken: f64 = exchange.takes[0].1;
        let gives = exchange.gives.iter();
        let brings: f64 = gives
            .map(|&(good, amount)| amount * worth(catalog, good, seen))
            .sum();
        best = best.max((brings - exchange.price) / taken);
    }
    seen.pop();
    best
}

/// Whether a player can do anything with `item`: open it, wear it, use it, sell it, take it apart
/// or give it away as a material.
fn is_of_use(catalog: &RuntimeCatalog, item: u32) -> bool {
    if catalog.item_box(item).is_some() {
        return openers().any(|(class, race, gender)| {
            let opener = Opener {
                class,
                race,
                gender,
            };
            match catalog.box_contents(item, opener) {
                BoxContents::Known { fixed, draws } => {
                    let drawn = draws.iter().flat_map(|draw| &draw.goods);
                    let mut goods = fixed.iter().chain(drawn);
                    goods.all(|good| good.0 != item && is_of_use(catalog, good.0))
                }
                _ => false,
            }
        });
    }
    let materials = (1_000..20_000)
        .flat_map(|row| (0..15).filter_map(move |enchant| tera_assets::enchant_step(row, enchant)));
    catalog.items.slot(item).is_some()
        || catalog
            .merchant_pays(item, None)
            .is_some_and(|pays| pays > 0)
        || catalog.decomposition(item).is_some()
        || tera_assets::skill_polishing_item(item).is_some()
        || tera_assets::token_offers(item).next().is_some()
        || materials
            .flat_map(|step| &step.materials)
            .any(|&(material, _)| material == item)
}

#[test]
#[ignore = "requires a local GF catalog"]
fn nothing_that_bosses_drop_is_dead_weight() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let catalog = RuntimeCatalog::load(&path).unwrap();
    for loot in tera_assets::dungeon_loot() {
        assert!(is_of_use(&catalog, loot.item_id), "{loot:?}");
        // Every class, race and gender can open a chest.
        let known = |(class, race, gender)| {
            let opener = Opener {
                class,
                race,
                gender,
            };
            matches!(
                catalog.box_contents(loot.item_id, opener),
                BoxContents::Known { .. }
            )
        };
        assert!(catalog.item_box(loot.item_id).is_none() || openers().all(known));
    }
}

#[test]
#[ignore = "requires a local GF catalog"]
fn one_player_makes_no_money_with_what_bosses_drop() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let catalog = RuntimeCatalog::load(&path).unwrap();
    const COINS_OF_A_DAY: f64 = 1_440.0;
    for dungeon in [9809, 9794, 3027, 9068, 3036, 9920, 3047, 3109, 3209] {
        let coins = catalog.adventure_coins.price(dungeon);
        assert!(coins >= 200, "{dungeon} costs {coins}");
        let loot = tera_assets::dungeon_loot().iter().filter(|loot| {
            tera_assets::dungeon_clear(dungeon, loot.hunting_zone_id, loot.template_id).is_some()
        });
        let run: f64 = loot
            .map(|loot| {
                let amount = f64::from(loot.min_amount + loot.max_amount) / 2.0;
                let each = worth(&catalog, loot.item_id, &mut Vec::new());
                f64::from(loot.drops) * loot.chance * amount * each
            })
            .sum();
        let evening = run * COINS_OF_A_DAY / f64::from(coins) / 10_000.0;
        println!("{dungeon}: {coins} coins, {evening:.1} gold an evening from its new loot");
        assert!(evening < 100.0, "{dungeon}: {evening}");
    }
}

/// Fragments sell for next to nothing, so whatever a fusion gives is worth less than its price.
#[test]
#[ignore = "requires a local GF catalog"]
fn cards_make_no_money() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let catalog = RuntimeCatalog::load(&path).unwrap();
    let pays = |item: u32| catalog.merchant_pays(item, None).unwrap_or(0);
    let system = &catalog.cards;
    let bar = system.mileage;
    let tokens: i64 = tera_assets::token_offers(bar.item)
        .map(|(item, price)| i64::from(bar.amount) / i64::from(price) * pays(item))
        .max()
        .unwrap();
    assert_eq!(pays(bar.item), 0);
    for fusion in &system.fusions {
        let odds = tera_assets::card_odds(fusion.id).expect("every fusion has odds");
        let seasons = fusion.seasons.iter();
        let seasonal = seasons.flat_map(|season| season.success.iter().chain(&season.favoured));
        let goods = fusion.failure.iter().chain(&fusion.success).chain(seasonal);
        let same = system.cards.iter().map(|card| &card.superior);
        let best = goods.chain(same).map(|&item| pays(item)).max().unwrap();
        let most = best * i64::from(odds.amount.max(odds.jackpot_amount));
        // A failure is worth its share of the bar as well.
        let points = i64::from(fusion.mileage) * i64::from(fusion.kinds * fusion.each);
        let most = most + tokens * points / i64::from(bar.full);
        println!(
            "{}: costs {}, gives at most {most}",
            fusion.id, fusion.money
        );
        assert!(most * 10 < fusion.money, "{}: {most}", fusion.id);
        assert!((0.0..=1.0).contains(&odds.chance));
        assert!(fusion.kinds * fusion.each > odds.amount.max(odds.jackpot_amount) / 2);
    }
    // What the mileage points buy are fragments that can be registered.
    for (item, _) in tera_assets::token_offers(bar.item) {
        assert!(
            system.fragment(item).is_some_and(|card| card.level < 2),
            "{item}"
        );
    }
    // The rewards of the book come once for each account.
    let once: i64 = system
        .rewards
        .iter()
        .map(|reward| pays(reward.item) * i64::from(reward.amount))
        .sum();
    println!("the whole book sells for {} gold, once", once / 10_000);
    assert!(once < 2_500_000);
}

/// A converted piece sells for at most a little more than the one it was, and always for less
/// than the token costs. Second sets and merged lines change no price at all.
#[test]
#[ignore = "reads the runtime catalog of the client"]
fn converted_gear_makes_no_money() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let catalog = RuntimeCatalog::load(&path).unwrap();
    let pays = |item: u32| catalog.merchant_pays(item, None).unwrap_or(0);
    let mut gains = Vec::new();
    for conversion in &catalog.conversions {
        for (&from, &to) in &conversion.pairs {
            let gain = pays(to) - pays(from);
            if gain > 0 {
                gains.push((conversion.token, from, to, gain));
            }
        }
    }
    println!("{gains:?}");
    assert!(gains.len() < 5 && gains.iter().all(|gain| gain.3 < 50_000));
}

/// The credits of battlegrounds are for gear and materials, not for gold.
#[test]
#[ignore = "reads the runtime catalog of the client"]
fn the_credits_of_a_victory_bring_next_to_no_gold() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let catalog = RuntimeCatalog::from_cache(&path).unwrap();
    for field in tera_assets::battlegrounds() {
        let shop = tera_assets::battleground_shop(field.reputation).unwrap();
        let prices = &catalog.reputation(field.reputation).unwrap().goods;
        let gold = |item: u32| {
            let won = f64::from(field.win.points) / f64::from(prices[&item].price);
            won * worth(&catalog, item, &mut Vec::new()) / 10_000.0
        };
        let goods = shop.tabs.iter().flat_map(|tab| &tab.goods);
        let mut brings: Vec<_> = goods.map(|&(item, _)| (gold(item), item)).collect();
        brings.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!("{}: {:?}", field.id, &brings[..5]);
        // A match for sites pays ten times as much as one of rounds.
        assert!(brings[0].0 < 50.0, "{}: {:?}", field.id, brings[0]);
    }
}

/// All entries of a day into the Ace dungeons, each with two random tasks done as well as
/// possible, bring no more gold than an evening in other dungeons may.
#[test]
#[ignore = "reads the runtime catalog of the client"]
fn the_medals_of_a_day_bring_little_gold() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| "../../data/game_data".into());
    let catalog = RuntimeCatalog::load(&path).unwrap();
    let mut medals = 0;
    for ace in tera_assets::ace_dungeons() {
        if tera_assets::dungeon_place(ace.continent_id).is_none() {
            continue;
        }
        let entries = tera_assets::dungeon_rule(ace.continent_id)
            .unwrap()
            .daily_limit;
        assert!(entries > 0, "{} has no limit", ace.continent_id);
        let mut best: Vec<i32> = tera_assets::ace_tasks()
            .filter_map(|task| {
                (0..1_000)
                    .filter_map(|value| tera_assets::ace_grade(task, value))
                    .map(|grade| grade.medals)
                    .max()
            })
            .collect();
        best.sort_unstable_by(|a, b| b.cmp(a));
        let run: i32 = best
            .iter()
            .take(ace.max_tasks)
            .map(|all| all + all * ace.random_bonus / 100)
            .sum();
        medals += run * entries as i32;
    }
    assert_eq!(medals, 3 * 2 * 286);
    let shop = tera_assets::ace_shop().unwrap();
    let tera_assets::Currency::Reputation(id) = shop.currency else {
        panic!("medals are points");
    };
    let prices = &catalog.reputation(id).unwrap().goods;
    let mut brings = Vec::new();
    for &(item, _) in shop.tabs.iter().flat_map(|tab| &tab.goods) {
        let price = prices[&item].price;
        assert!(price > 0, "{item}");
        let gold = worth(&catalog, item, &mut Vec::new()) / 10_000.0;
        brings.push((f64::from(medals) / f64::from(price) * gold, item, gold));
    }
    assert_eq!(brings.len(), prices.len());
    brings.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("{medals} medals a day: {:?}", &brings[..8]);
    assert!(brings[0].0 < 100.0, "{:?}", brings[0]);
}
