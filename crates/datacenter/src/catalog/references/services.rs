// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::cache::{EnchantProfile, EquipmentSet, PassivityPool};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Achievement {
    id: i32,
    quest_id: i32,
    reward_items: Vec<crate::QuestRewardItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Recipe {
    id: i32,
    result_item_id: u32,
    critical_item_id: u32,
    materials: Vec<QuestItemAmount>,
}

pub(super) fn check(
    directory: &Path,
    manifest: &Manifest,
    index: &Index,
    findings: &mut Vec<MissingReference>,
) -> io::Result<()> {
    count("service tables", 33, manifest.service_tables.len())?;
    for (name, file, field) in [
        ("inventory_expansion", "inventory_expansion.json", "Id"),
        ("flight_paths", "flight_paths.json", "Id"),
        ("teleport_destinations", "teleport_destinations.json", "Id"),
        ("guild_rules", "guild_rules.json", "Id"),
    ] {
        service(directory, manifest, name, file)?.ids(field)?;
    }
    let companions = service(directory, manifest, "companions", "companions.json")?;
    let known: crate::Companions = read_json(directory, companions.name)?;
    companions.count(known.templates.len())?;
    let mut keys = Keys::new();
    for template in known.templates {
        let key = id(template.id);
        companions.unique(&mut keys, key)?;
        reference(
            findings,
            (companions.name, key, "Npc"),
            ("npcs.tsv", npc_key(template.npc), &index.npcs),
        );
    }
    let matching = service(
        directory,
        manifest,
        "dungeon_matching",
        "dungeon_matching.json",
    )?;
    let known: crate::DungeonMatching = read_json(directory, matching.name)?;
    matching.count(known.dungeons.len())?;
    let compositions: Keys = known
        .compositions
        .iter()
        .map(|known| id(known.id))
        .collect();
    let mut keys = Keys::new();
    for dungeon in known.dungeons {
        let key = id(dungeon.id);
        matching.unique(&mut keys, key)?;
        reference(
            findings,
            (matching.name, key, "Composition"),
            (matching.name, id(dungeon.composition), &compositions),
        );
    }
    let changes = service(directory, manifest, "option_changes", "option_changes.json")?;
    let known: crate::OptionChanges = read_json(directory, changes.name)?;
    changes.count(known.materials.len() + known.tokens.len())?;
    let mut keys = Keys::new();
    let mut named = |token: u32, field, item: u32| {
        reference(
            findings,
            (changes.name, id(token), field),
            ("item index", id(item), &index.items),
        );
    };
    for &material in &known.materials {
        named(material, "Materials", material);
    }
    for token in &known.tokens {
        changes.unique(&mut keys, id(token.item))?;
        named(token.item, "Tokens", token.item);
        if let Some((item, _)) = token.lock {
            named(token.item, "Lock", item);
        }
        for group in &token.groups {
            for &item in &group.items {
                named(token.item, "Items", item);
            }
            for &(item, _) in &group.results {
                named(token.item, "Results", item);
            }
        }
    }
    let cubes = service(directory, manifest, "cubes", "cubes.json")?;
    let known: crate::Cubes = read_json(directory, cubes.name)?;
    cubes.count(known.cubes.len())?;
    let mut keys = Keys::new();
    for cube in &known.cubes {
        cubes.unique(&mut keys, id(cube.id))?;
    }
    let fused = known.cubes.iter().flat_map(|cube| {
        let results = cube.results.iter().map(|result| result.0);
        let items = results.chain(cube.materials.iter().copied());
        items.chain([cube.id]).map(|item| (cube.id, item))
    });
    let refined = known.refiners.iter().flat_map(|refiner| {
        let materials = refiner.materials.iter().map(|material| material.0);
        let items = materials.chain([refiner.id, refiner.result]);
        items.map(|item| (refiner.id, item))
    });
    for (key, item) in fused.chain(refined) {
        reference(
            findings,
            (cubes.name, id(key), "Items"),
            ("item index", id(item), &index.items),
        );
    }
    let conversions = service(directory, manifest, "conversions", "conversions.json")?;
    let known: Vec<crate::Conversion> = read_json(directory, conversions.name)?;
    conversions.count(known.len())?;
    let mut keys = Keys::new();
    for conversion in &known {
        let key = id(conversion.token);
        conversions.unique(&mut keys, key)?;
        let pairs = conversion.pairs.iter().flat_map(|(&from, &to)| [from, to]);
        for item in pairs.chain([conversion.token]) {
            reference(
                findings,
                (conversions.name, key, "Items"),
                ("item index", id(item), &index.items),
            );
        }
    }
    let boxes = service(directory, manifest, "boxes", "boxes.json")?;
    let known: Vec<crate::ItemBox> = read_json(directory, boxes.name)?;
    boxes.count(known.len())?;
    let mut keys = Keys::new();
    for known in &known {
        boxes.unique(&mut keys, id(known.id))?;
        let fixed = known.fixed.iter().flat_map(|(_, goods)| goods);
        let random = known.random.iter().flat_map(|(_, goods)| goods);
        let items = fixed.map(|good| good.0).chain(random.map(|good| good.0));
        for item in items.chain(known.keys.iter().copied()) {
            reference(
                findings,
                (boxes.name, id(known.id), "Goods"),
                ("item index", id(item), &index.items),
            );
        }
    }
    let coins = service(
        directory,
        manifest,
        "adventure_coins",
        "adventure_coins.json",
    )?;
    let known: crate::AdventureCoins = read_json(directory, coins.name)?;
    coins.count(known.levels.len())?;
    let reputations = service(directory, manifest, "reputations", "reputations.json")?;
    let known: Vec<crate::Reputation> = read_json(directory, reputations.name)?;
    reputations.count(known.len())?;
    let mut keys = Keys::new();
    for reputation in &known {
        reputations.unique(&mut keys, id(reputation.id))?;
    }
    let flights = service(directory, manifest, "npc_flights", "npc_flights.json")?;
    let known: Vec<crate::NpcFlight> = read_json(directory, flights.name)?;
    flights.count(known.len())?;
    let mut keys = Keys::new();
    for flight in &known {
        flights.unique(&mut keys, id(flight.id))?;
    }
    let interactions = service(
        directory,
        manifest,
        "npc_interactions",
        "npc_interactions.json",
    )?;
    let known: Vec<crate::NpcInteraction> = read_json(directory, interactions.name)?;
    interactions.count(known.len())?;
    let mut keys = Keys::new();
    for rule in &known {
        interactions.unique(&mut keys, id(rule.id))?;
    }
    let vanguard = service(directory, manifest, "vanguard", "vanguard.json")?;
    let known: crate::VanguardRules = read_json(directory, vanguard.name)?;
    vanguard.count(known.requests.len())?;
    let mut keys = Keys::new();
    for request in &known.requests {
        let key = id(request.id);
        vanguard.unique(&mut keys, key)?;
        reference(
            findings,
            (vanguard.name, key, "QuestId"),
            ("quests.json", id(request.quest_id), &index.quests),
        );
        for pay in request
            .pay
            .iter()
            .filter(|pay| pay.kind == crate::PayKind::Item)
        {
            reference(
                findings,
                (vanguard.name, key, "Pay"),
                ("item index", id(pay.item_id), &index.items),
            );
        }
    }
    for item in known.weekly_bonuses.iter().flat_map(|bonus| &bonus.items) {
        reference(
            findings,
            (vanguard.name, id(item.item_id), "WeeklyBonuses"),
            ("item index", id(item.item_id), &index.items),
        );
    }
    let crest_points = service(
        directory,
        manifest,
        "crest_max_points",
        "crest_max_points.json",
    )?;
    let costs: BTreeMap<u32, u32> = read_json(directory, crest_points.name)?;
    crest_points.count(costs.len())?;
    let hunting_zones = service(directory, manifest, "hunting_zones", "hunting_zones.json")?;
    let zones: BTreeMap<i32, Vec<u16>> = read_json(directory, hunting_zones.name)?;
    hunting_zones.count(zones.len())?;
    let routes = service(directory, manifest, "pegasus_routes", "pegasus_routes.json")?;
    let mut route_keys = Keys::new();
    for row in routes.json::<Value>()? {
        routes.unique(
            &mut route_keys,
            pair(
                integer(routes.name, &row, "DestinationRegionId")?,
                integer(routes.name, &row, "PathId")?,
            ),
        )?;
    }
    for (name, file) in [
        ("villager_dialogues", "villager_dialogues.json"),
        ("villager_services", "villager_services.json"),
    ] {
        let table = service(directory, manifest, name, file)?;
        let mut keys = Keys::new();
        for npc in table.json::<QuestNpc>()? {
            let key = npc_key(npc);
            table.unique(&mut keys, key)?;
            reference(
                findings,
                (file, key, "TemplateId"),
                ("npcs.tsv", key, &index.npcs),
            );
        }
    }
    let passivities = service(directory, manifest, "passivities", "passivities.json")?;
    let passivity_ids = passivities.ids("Id")?;
    let perks = service(directory, manifest, "guild_perks", "guild_perks.json")?;
    let perk_ids = perks.ids("Id")?;
    for perk in perks.json::<crate::GuildPerk>()? {
        if !perk.active {
            reference(
                findings,
                (perks.name, id(perk.id), "Id"),
                (passivities.name, id(perk.id), &passivity_ids),
            );
        }
        if let Some(previous) = perk.previous {
            reference(
                findings,
                (perks.name, id(perk.id), "Previous"),
                (perks.name, id(previous), &perk_ids),
            );
        }
    }
    let mut granted = |table: &'static str, key, field, passivity: i32| {
        reference(
            findings,
            (table, key, field),
            (passivities.name, id(passivity), &passivity_ids),
        );
    };
    let pools = service(
        directory,
        manifest,
        "passivity_pools",
        "passivity_pools.json",
    )?;
    let pool_ids = pools.ids("Id")?;
    for row in pools.json::<PassivityPool>()? {
        for &passivity in &row.passivities {
            granted(pools.name, id(row.id), "Passivities", passivity);
        }
    }
    let profiles = service(
        directory,
        manifest,
        "enchant_profiles",
        "enchant_profiles.json",
    )?;
    let mut keys = Keys::new();
    for row in profiles.json::<EnchantProfile>()? {
        profiles.unique(&mut keys, id(row.id))?;
        for effect in row.effects {
            if effect.pool == 0 {
                granted(profiles.name, id(row.id), "Effects", effect.passivity_id);
            } else if !pool_ids.contains(&id(effect.pool)) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "an enchant effect names a pool that does not exist",
                ));
            }
        }
    }
    let items: crate::ItemCatalog = read_json(directory, crate::items::ITEM_METADATA_FILE)?;
    for (&crystal, row) in &items.crystals {
        for &passivity in &row.passivities {
            granted(
                crate::items::ITEM_METADATA_FILE,
                id(crystal),
                "Crystals",
                passivity,
            );
        }
    }
    let sets = service(directory, manifest, "equipment_sets", "equipment_sets.json")?;
    let mut keys = Keys::new();
    for row in sets.json::<EquipmentSet>()? {
        sets.unique(&mut keys, id(row.id))?;
        for passivity in row.effects.iter().flat_map(|effect| &effect.passivities) {
            granted(sets.name, id(row.id), "Effects", *passivity);
        }
    }
    let ep = service(directory, manifest, "ep", "ep.json")?;
    let system: crate::EpSystem = read_json(directory, ep.name)?;
    ep.count(system.perks.len())?;
    let mut keys = Keys::new();
    for perk in &system.perks {
        let key = id(perk.id);
        ep.unique(&mut keys, key)?;
        for level in &perk.levels {
            for effect in &level.effects {
                granted(ep.name, key, "Effects", effect.passivity);
            }
            for &(need, _) in &level.needs {
                if system.perk(need).is_none() {
                    let problem = format!("EP perk {} needs unknown perk {need}", perk.id);
                    return Err(io::Error::new(io::ErrorKind::InvalidData, problem));
                }
            }
        }
    }
    let cards = service(directory, manifest, "cards", "cards.json")?;
    let system: crate::CardSystem = read_json(directory, cards.name)?;
    cards.count(system.cards.len())?;
    let mut keys = Keys::new();
    let mut categories = std::collections::BTreeSet::new();
    for card in &system.cards {
        cards.unique(&mut keys, id(card.id))?;
        categories.insert(card.category);
        for &passivity in &card.passivities {
            granted(cards.name, id(card.id), "Passivities", passivity);
        }
    }
    for set in &system.sets {
        let bonuses = set.bonuses.iter().map(|bonus| bonus.1);
        for passivity in set.passivities.iter().copied().chain(bonuses) {
            granted(cards.name, id(set.id), "Sets", passivity);
        }
        if let Some(missing) = set.categories.iter().find(|it| !categories.contains(it)) {
            let problem = format!("card set {} names unknown cards {missing}", set.id);
            return Err(io::Error::new(io::ErrorKind::InvalidData, problem));
        }
    }
    let rewards = system.rewards.iter().map(|reward| (reward.id, reward.item));
    let gifts = rewards.chain([(0, system.mileage.item)]);
    let superior = system.cards.iter().map(|card| (card.id, card.superior));
    let made = system.fusions.iter().flat_map(|fusion| {
        let seasons = fusion.seasons.iter().flat_map(|season| &season.success);
        let goods = fusion.failure.iter().chain(&fusion.success).chain(seasons);
        goods.map(|&item| (fusion.id, item))
    });
    let card_items: Vec<_> = gifts.chain(superior).chain(made).collect();
    let polishings = service(
        directory,
        manifest,
        "skill_polishing",
        "skill_polishing.json",
    )?;
    let mut keys = Keys::new();
    let mut materials = Vec::new();
    for row in polishings.json::<crate::SkillPolishing>()? {
        let key = id(row.id);
        polishings.unique(&mut keys, key)?;
        for effect in &row.effects {
            for passivity in &effect.passivities {
                granted(polishings.name, key, "Effects", *passivity);
            }
            materials.extend(effect.items.iter().map(|item| (key, item.item_id)));
        }
        materials.extend(row.scrolls.iter().map(|scroll| (key, scroll.item_id)));
    }
    for (key, item) in card_items.into_iter().filter(|named| named.1 > 0) {
        reference(
            findings,
            (cards.name, id(key), "Items"),
            ("item index", id(item), &index.items),
        );
    }
    for (key, item) in materials {
        reference(
            findings,
            (polishings.name, key, "Items"),
            ("item index", id(item), &index.items),
        );
    }

    let crests = service(directory, manifest, "crests", "crests.json")?;
    let mut keys = Keys::new();
    for row in crests.json::<Value>()? {
        let key = id(integer(crests.name, &row, "Id")?);
        crests.unique(&mut keys, key)?;
        let target = integer(crests.name, &row, "PassivityId")?;
        if target > 0 {
            reference(
                findings,
                (crests.name, key, "PassivityId"),
                (passivities.name, id(target), &passivity_ids),
            );
        }
    }
    let achievements = service(directory, manifest, "achievements", "achievements.json")?;
    let mut keys = Keys::new();
    for row in achievements.json::<Achievement>()? {
        let key = id(row.id);
        achievements.unique(&mut keys, key)?;
        if row.quest_id > 0 {
            reference(
                findings,
                (achievements.name, key, "QuestId"),
                ("quests.json", id(row.quest_id), &index.quests),
            );
        }
        for item in row.reward_items {
            reference(
                findings,
                (achievements.name, key, "RewardItems"),
                ("item index", id(item.item_id), &index.items),
            );
        }
    }
    let decompositions = service(directory, manifest, "decompositions", "decompositions.json")?;
    let mut keys = Keys::new();
    for row in decompositions.json::<crate::Decomposition>()? {
        let key = id(row.id);
        decompositions.unique(&mut keys, key)?;
        for output in row.fixed {
            reference(
                findings,
                (decompositions.name, key, "Fixed"),
                ("item index", id(output.item_id), &index.items),
            );
        }
    }
    let recipes = service(
        directory,
        manifest,
        "crafting_recipes",
        "crafting_recipes.json",
    )?;
    let mut keys = Keys::new();
    for row in recipes.json::<Recipe>()? {
        let key = id(row.id);
        recipes.unique(&mut keys, key)?;
        reference(
            findings,
            (recipes.name, key, "ResultItemId"),
            ("item index", id(row.result_item_id), &index.items),
        );
        if row.critical_item_id > 0 {
            reference(
                findings,
                (recipes.name, key, "CriticalItemId"),
                ("item index", id(row.critical_item_id), &index.items),
            );
        }
        for item in row.materials {
            reference(
                findings,
                (recipes.name, key, "Materials"),
                ("item index", id(item.item_id), &index.items),
            );
        }
    }
    Ok(())
}
