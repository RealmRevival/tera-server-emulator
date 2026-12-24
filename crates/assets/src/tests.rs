// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use std::collections::HashMap;

#[test]
fn tables_parse_and_cover_every_class_and_level() {
    assert_eq!(combat::classes::classes().len(), 13);
    assert_eq!(class_stats(0).power, 58.0);
    assert_eq!(class_stats(99), class_stats(0));
    for class in 0..13 {
        for level in 1..=max_level() {
            assert!(
                class_vitals(class, level).is_some(),
                "class {class} level {level}"
            );
        }
    }
    assert_eq!(exp_to_next(1), Some(840));
    assert_eq!(exp_to_next(2), Some(1846));
    assert_eq!(cumulative_exp(3, 0), 2686);
    assert_eq!(cumulative_exp(5, 0), 8300);
    assert_eq!(cumulative_exp(7, 0), 18600);
    assert_eq!(exp_to_next(max_level()), None);
    let l1 = exp_to_next(1).unwrap();
    let l2 = exp_to_next(2).unwrap();
    assert_eq!(cumulative_exp(1, 120), 120);
    assert_eq!(cumulative_exp(2, 60), l1 + 60);
    assert_eq!(cumulative_exp(3, 15), l1 + l2 + 15);
    assert_eq!(constant("type_attack_const"), 100_000.0);
    assert_eq!(npc_critical(0, 0).critical_resist, 180.0);
    // Nightmare Undying Warlord; a siege gate only resists; Varkas has no such stats.
    let warlord = npc_type_stats(3203, 1000);
    assert_eq!(
        (warlord.physical_attack, warlord.magical_attack),
        (1_200_000.0, 0.0)
    );
    assert_eq!(
        (warlord.physical_defence, warlord.magical_defence),
        (90_000.0, 90_000.0)
    );
    assert_eq!(warlord.critical_power, 1.0);
    // Ventarun of RK-9 Kennel (Hard).
    assert_eq!(npc_type_stats(3034, 1000).critical_power, 1.2);
    assert_eq!(npc_type_stats(116, 3000).physical_attack, 0.0);
    assert_eq!(npc_type_stats(827, 5019), NpcTypeStats::default());
    assert_eq!(npc_speeds(0, 0), (60, 110));
    let leap = skill_air_reaction(10813, 60100, 0).expect("Valkyrie Leaping Slash knockup");
    assert!(leap.can_start);
    assert_eq!(leap.first_duration_ms, 822);
    let slam = skill_air_reaction(10813, 60100, 1).expect("Valkyrie Leaping Slash slam");
    assert!(!slam.can_start);
    assert_eq!(npc_air_reaction_id(599, 5000), Some(3_002_201));
    assert_eq!(npc_speeds(599, 118), (60, 110));
    assert_eq!(npc_speeds(827, 5019), (45, 108));
    assert_eq!(npc_speeds(828, 5000), (0, 190));
    assert_eq!(npc_anger(0, 0).time_ms, 16_633);
    // Lancer (template 10102) Challenging Shout: flat aggro and a 5 s forced top.
    let shout = skill_aggro(10102, 40100).expect("Challenging Shout");
    assert_eq!(shout.top_aggro_ms, 5_000);
    assert!(shout.aggro > 10_000.0);
    let predator = npc_anger(828, 5000);
    assert_eq!(
        (predator.time_ms, predator.move_speed_up_rate),
        (8_906, 2.0)
    );
    assert_eq!(constant("aggro_new_target_bonus"), 100.0);
    assert_eq!(monster_exp(828, 5000, 300722, 5), Some(820));
    // GF raised it from level 71 to 73; what is recorded for it still counts.
    assert_eq!(monster_exp(920, 3000, 303440, 71), Some(391_248_000));
    assert_eq!(monster_exp(920, 3000, 303440, 73), Some(391_248_000));
    assert_eq!(monster_exp(828, 5000, 300723, 5), None);
    assert_eq!(monster_exp(827, 5019, 300933, 2), Some(149));
    assert_eq!(monster_exp(599, 124, 301600, 1), Some(0));
    // A monster above the player or a little below gives everything.
    for monster in [70, 20, 17] {
        let gap = level_gap(20, monster);
        assert_eq!((gap.exp, gap.gold, gap.items), (1.0, 1.0, 1.0));
    }
    let gap = level_gap(20, 14);
    assert_eq!((gap.exp, gap.gold, gap.items), (0.7, 0.7, 0.9));
    let gap = level_gap(70, 1);
    assert!(gap.exp < 0.000_01 && gap.gold < 0.000_01 && gap.items == 0.5);
    assert_eq!(level_gap(200, 1), gap);
    assert_eq!(
        (party_level_gap(20, 17), party_level_gap(20, 20)),
        (1.0, 1.0)
    );
    assert_eq!(party_level_gap(30, 22), 0.4);
    let reach = |zone, npc| {
        let reach = talk_reach(zone, npc);
        (reach.distance, reach.height, reach.offset)
    };
    assert_eq!(reach(63, 1001), (180.0, 150.0, [0.0; 3]));
    assert_eq!(reach(230, 1023), (160.0, 320.0, [0.0; 3]));
    assert_eq!(reach(783, 1504), (500.0, 150.0, [0.0; 3]));
    assert_eq!(reach(237, 1102), (180.0, 150.0, [633.0, -478.0, 1241.0]));
    assert!(party_level_gap(70, 1) < 0.001);
    assert_eq!([1, 2, 5, 6].map(party_exp_bonus), [0.0, 0.2, 1.0, 0.0]);
    assert_eq!(second_hit_delay_ms(10_111, 240_101), 500);
    assert_eq!(second_hit_delay_ms(10_101, 210_100), 0);
    // Detonate goes off at the first it meets.
    assert!(projectile_flight(10_810, 420_120).unwrap().bursts);
    // Boomerang Pulse comes back, Arcane Pulse does not, and Iceberg flies in one go.
    assert!(projectile_flight(10_108, 420_120).unwrap().returns);
    assert_eq!(projectile_flight(10_105, 40_120), None);
    let iceberg = projectile_flight(10_105, 360_420).unwrap();
    assert!(!iceberg.returns);
    assert_eq!(iceberg.course, Some([1_190.0, 400.0, 60.0]));
    assert!(level_adjust("critical", "weak").pve > 0.0);
}

#[test]
fn a_skill_that_a_button_turns_into_has_the_rows_of_the_button() {
    // Backstab, Leaping Strike, Thunderbolt.
    assert_eq!(
        skill_edge_gain(10_101, 220_201, 0),
        skill_edge_gain(10_101, 220_200, 0)
    );
    assert!(skill_edge_gain(10_101, 220_201, 0) > 0);
    let window = |skill| skill_hit_window(10_101, skill, 1_022).map(|window| window.end_ms);
    assert_eq!(
        (window(220_201), window(220_202)),
        (Some(1_000), Some(1_000))
    );
    assert_eq!(on_hit_gains(10_104, 110_810, 0)[0].mp, 23.0);
    assert!(
        skill_area_reactions(10_104, 110_820, (0, 0))
            .unwrap()
            .basic_motion
            > 0
    );
    assert_eq!(
        skill_reaction_guard(10_106, 290_901),
        skill_reaction_guard(10_106, 290_900)
    );
    assert_eq!(skill_reaction_guard(10_106, 290_901).no_reaction, 0..2_500);
    // A button has rows of its own, not those of another.
    let table = || crate::table::rows(crate::tables::SKILL_BUTTON_ROWS);
    let pairs = |column| table().map(move |row| (row.get(0), row.get(column)));
    let skills: std::collections::HashSet<(u32, u32)> = pairs(1).collect();
    assert_eq!(skills.len(), table().count());
    assert!(pairs(2).all(|button| !skills.contains(&button)));
    // Such a skill has no row of its own anywhere, which nothing would read. The column of the
    // class counts from zero or, with templates in it, from one.
    use crate::tables::*;
    for table in [
        SKILL_ABNORMALITY_LANDING,
        SKILL_AGGRO,
        SKILL_AIR_REACTIONS,
        SKILL_AREA_REACTIONS,
        SKILL_BLOCKABLE_ALL_AROUND,
        SKILL_CLEANSES,
        SKILL_CRITICAL_RATES,
        SKILL_DAMAGE_TAKEN,
        SKILL_EDGE_EXPLOSIONS,
        SKILL_EDGE_GAIN,
        SKILL_HIT_INVINCIBILITY,
        SKILL_ON_HIT_GAINS,
        SKILL_REACTION_GUARDS,
        SKILL_TARGET_CONDITIONS,
        SKILL_CAPTURES,
        SKILL_DISPELS,
        SKILL_AGGRO_RESETS,
        SKILL_HOOKS,
        SKILL_PARTY_SUMMONS,
        SKILL_RUNEMARK_RETURNS,
        SKILL_AIMING,
        SKILL_LEAPS,
        TARGETING_CRITICAL_RATES,
    ] {
        let mut header = table.text.lines().next().unwrap().split('\t');
        let owner = header.clone().next().unwrap();
        let column = header
            .position(|name| matches!(name, "skill_id" | "skill_ids"))
            .unwrap();
        let path = table.path;
        for row in crate::table::rows(table) {
            let class = match row.get::<u32>(0) {
                class if owner == "class_id" => class,
                template => template % 100 - 1,
            };
            for skill in row.text(column).split(',') {
                let skill = skill.parse().unwrap();
                assert!(!skills.contains(&(class, skill)), "{path} {skill}");
            }
        }
    }
}

#[test]
fn some_skills_halve_the_damage_their_caster_takes() {
    let window = |template, skill| {
        let taken = skill_damage_taken(template, skill)?;
        assert_eq!(taken.share, 0.5);
        Some(taken.window.clone())
    };
    // Shield Counter of the Lancer and Axe Counter of the Berserker, for any race and gender.
    assert_eq!(window(10_102, 80_100), Some(None));
    assert_eq!(window(11_004, 300_100), Some(None));
    // The Brawler only at the beginning.
    assert_eq!(window(10_211, 50_100), Some(Some(0..3_500)));
    assert_eq!(window(10_101, 10_100), None);
    assert_eq!(window(10_101, 80_100), None);
}

#[test]
fn abnormality_rules_the_client_data_lacks() {
    // Assault Stance: "+10% damage to monsters".
    assert_eq!(abnormality_target(100_150), Some("any"));
    assert_eq!(abnormality_target(1_350), Some("player"));
    assert_eq!(abnormality_target(100_800), None);
    assert_eq!(abnormality_range(920, 162), Some([1.04, 1.12]));
    assert_eq!(abnormality_range(2_094, 105), Some([0.6, 1.0]));
    assert_eq!(abnormality_range(2_094, 162), None);
    // "Reduces healing effects by 10%", which bounds of zero would forbid altogether.
    assert_eq!(abnormality_range(75_000_021, 105), None);
    // Debilitate cuts both resistances by a share of the caster's physical one.
    assert_eq!(abnormality_stat_link(200_302, 1003), Some((1003, -0.2)));
    assert_eq!(abnormality_stat_link(200_302, 1004), Some((1003, -0.2)));
    assert_eq!(abnormality_stat_link(200_302, 4), None);
    // Some attacks of Kylos keep their pace whatever slows it.
    assert!(npc_skill_keeps_pace(982, 3000, 1114));
    assert!(!npc_skill_keeps_pace(982, 3000, 1101));
    // Bahaar and the Argon Predator keep their wounds, an ordinary monster does not.
    assert!(npc_keeps_wounds(444, 2000) && npc_keeps_wounds(828, 5000));
    assert!(!npc_keeps_wounds(2, 1));
    assert!(npc_returns_to_spawn(3010, 1000) && !npc_returns_to_spawn(2, 1));
    assert_eq!(npc_hp_recovery(19, 7000), Some((0.0015, 1)));
    assert_eq!(npc_hp_recovery(828, 5000), None);
    // An attack its AI does not use on a target beside it.
    assert_eq!(npc_nearest_reach(3, 10, 1108), 250.0);
    assert_eq!(npc_nearest_reach(3, 10, 1101), 0.0);
    // Hammered cuts them by a share of the physical attack.
    assert_eq!(abnormality_stat_link(10_153_142, 1004), Some((1001, -0.1)));
    // Periodic damage does not read links yet.
    assert_eq!(abnormality_stat_link(100_510, 51), None);
    assert_eq!(
        locked_skill_categories(),
        [143, 2023, 5036, 5039, 5436, 13009, 90019]
    );
}

#[test]
fn skills_take_off_debuffs_or_what_they_switch() {
    let circle = cleanse(10_107, 100_100, 1).unwrap();
    assert!(circle.kinds.is_empty() && circle.level == Some(30) && !circle.reactions);
    let arise = cleanse(10_207, 60_200, 1).unwrap();
    assert!(arise.level.is_none() && arise.reactions);
    // Aura of the Merciless: on and off.
    for skill in [130_100, 130_150] {
        assert_eq!(cleanse(10_108, skill, 0).unwrap().kinds, [32]);
    }
    assert_eq!(cleanse(10_108, 130_100, 1), None);
    assert_eq!(cleanse(10_101, 100_100, 1), None, "another class");
    let raised = |template, skill| resurrection(template, skill).map(|it| (it.hp, it.mp));
    assert_eq!(raised(10_107, 120_100), Some((0.5, 0.5)));
    assert_eq!(raised(10_108, 100_100), Some((0.2, 0.2)));
    assert_eq!(raised(COMMON_TEMPLATE, 60_410_101), Some((1.0, 1.0)));
    assert_eq!(raised(10_107, 60_410_101), None);
}

#[test]
fn some_passivities_rest_after_they_worked() {
    // "The cooldown of the effect is 60 seconds."
    assert_eq!(passivity_cooldown(5_012_237), 60_000);
    assert_eq!(passivity_cooldown(14_070), 100);
    assert_eq!(passivity_cooldown(40_090), 0);
    // Blade Master: Measured Slice shortens the cooldown of Punishing Blow.
    assert_eq!(passivity_cooldown_target(13_050), Some(3_026));
    assert_eq!(passivity_cooldown_target(13_052), None);
}

#[test]
fn equipment_item_level_follows_level_table_and_enchant_steps() {
    // Brawler starter gear: the weapon starts at 5, the armour at 1.
    assert_eq!(equipment_item_level(82005, 0), Some(5.0));
    assert_eq!(equipment_item_level(15001, 0), Some(1.0));
    assert_eq!(equipment_item_level(u32::MAX, 0), None);
    // Enchant steps 11 and up add more than the ordinary step.
    let plus_12 = equipment_item_level(89157, 12).unwrap();
    assert!((plus_12 - (448.0 + 10.0 * 0.9 + 2.0 * 1.1)).abs() < 1e-3);
}

/// The texts of the items name the dungeons that give them.
#[test]
fn bosses_drop_what_the_texts_name_their_dungeon_for() {
    let sources: [(u32, &[i32]); 12] = [
        (9_456, &[9809, 9794, 3027]),
        (9_457, &[3027]),
        (9_458, &[9068, 3036, 3109]),
        (9_459, &[9920, 3047, 3209]),
        (90_187, &[9809, 9794]),
        (90_188, &[3027, 9068, 3036, 9920, 3047, 3109, 3209]),
        (98_666, &[9809, 9794, 3027]),
        // The boss of 9794 drops 20 to 40 of them by its ordinary loot.
        (98_668, &[9809, 3027]),
        // Crates of legendary Frost Flower, by the official notes.
        (9_485, &[3047, 3109, 3209]),
        (9_486, &[3047, 3109, 3209]),
        (9_487, &[3047, 3109, 3209]),
        (9_488, &[3047, 3109, 3209]),
    ];
    let clears = |loot: &DungeonLoot, dungeon| {
        dungeon_clear(dungeon, loot.hunting_zone_id, loot.template_id).is_some()
    };
    for (item, dungeons) in sources {
        for &dungeon in dungeons {
            let drops = |loot: &&DungeonLoot| loot.item_id == item && clears(loot, dungeon);
            assert_eq!(dungeon_loot().iter().filter(drops).count(), 1, "{item}");
        }
    }
    for loot in dungeon_loot() {
        let known = sources.iter().find(|(item, _)| *item == loot.item_id);
        let dungeons = known.map_or(&[9809, 9794, 3027][..], |(_, dungeons)| *dungeons);
        let from = dungeons.iter().filter(|&&dungeon| clears(loot, dungeon));
        assert_eq!(from.count(), 1, "{loot:?}");
        assert!(loot.drops > 0 && loot.chance > 0.0 && loot.chance <= 1.0);
        assert!(loot.min_amount > 0 && loot.min_amount <= loot.max_amount);
    }
    // The Development Merchant of Highwatch asks for what the client says.
    let lotus = merchant_items(183, 2005);
    let lotus = lotus.iter().find(|it| it.item_id == 9_463).unwrap();
    assert_eq!(lotus.buy_price, 9_345_795);
}

/// Each request of a festival is held back together with the one that takes its place after the
/// day's limit. Whether the client has them needs its data: `cache/vanguard.rs` in the datacenter
/// crate looks.
#[test]
fn festivals_hold_back_both_requests_of_a_kind() {
    let requests = festival_requests();
    assert_eq!(requests.len(), 8);
    for (id, festival) in requests {
        let twin = if *id < 90_000 {
            id + 90_000
        } else {
            id - 90_000
        };
        assert_eq!(requests.get(&twin), Some(festival), "{id}");
        assert!(!festival.is_empty());
    }
}

/// Mythical Frost Flower is crafted: the smith of Highwatch sells what it takes, at the prices of
/// the client, and each song buys one of four boxes.
#[test]
fn songs_buy_the_boxes_of_mythical_gear() {
    let goods = merchant_items(183, 2007);
    let price = |item| goods.iter().find(|it| it.item_id == item);
    let price = |item| price(item).map(|it| it.buy_price);
    for design in [9_464, 9_465] {
        assert_eq!(price(design), Some(300_000_000));
    }
    assert_eq!(price(90_186), Some(4_672_898));
    for (song, boxes) in [(9_466, 9_468..=9_471), (9_467, 9_472..=9_475)] {
        let offers: Vec<_> = token_offers(song).collect();
        assert_eq!(offers, boxes.map(|item| (item, 1)).collect::<Vec<_>>());
    }
}

/// The client ships how many kinds of material a step of Frost Flower takes, and the texts of
/// the materials name their steps.
#[test]
fn every_step_of_frost_flower_takes_the_materials_its_texts_name() {
    const VITALITY: u32 = 9_456;
    const LUMINOUS: u32 = 9_460;
    const MAGNIFICENT: u32 = 9_461;
    const LOTUS: u32 = 9_463;
    for row in 1_137..=1_140 {
        for enchant in 0..12 {
            let step = enchant_step(row, enchant).unwrap();
            let pollen = if enchant < 9 { LUMINOUS } else { MAGNIFICENT };
            let mut wanted = vec![VITALITY, pollen, LOTUS];
            // Stamina Seal, Victory Glyph, Prestige Emblem.
            wanted.extend((enchant >= 3).then(|| 9_456 + enchant / 3));
            let mut taken: Vec<u32> = step.materials.iter().map(|it| it.0).collect();
            wanted.sort_unstable();
            taken.sort_unstable();
            assert_eq!(taken, wanted, "row {row}, +{enchant}");
            assert_eq!((step.level_loss, step.damage), (0.0, 0.0));
        }
        assert!(enchant_step(row, 12).is_none());
    }
}

#[test]
fn world_merchants_sell_their_configured_lists() {
    // Aldrey, Tiarania's general store: lists 1601 and 1602 of menu 59901.
    let aldrey = merchant_items(827, 206);
    assert_eq!(aldrey.len(), 12);
    assert_eq!(
        aldrey[0],
        MerchantItem {
            item_id: 200001,
            buy_price: 5000
        }
    );
    assert!(
        merchant_items(827, 209).is_empty(),
        "the banker sells nothing"
    );
}

#[test]
fn whoever_has_skills_to_teach_is_a_trainer() {
    // Two trainers of Velika: only the first has a title in the client data.
    assert!(teaches_skills(63, 1016) && teaches_skills(63, 1093));
    // Titles that only sound like a trainer.
    assert!(!teaches_skills(231, 1026) && !teaches_skills(490, 1003));
}

#[test]
fn tokens_open_the_shop_that_takes_them() {
    let (mut shops, mut rows) = (0, 0);
    for shop in (0..1_000_000).filter_map(token_shop) {
        shops += 1;
        let mut prices = HashMap::new();
        for &(item, price) in shop.tabs.iter().flat_map(|tab| &tab.goods) {
            rows += 1;
            assert!(item > 0 && price > 0, "{:?}: {item}", shop.currency);
            // Requests name only the item, so it has one price in every tab.
            assert_eq!(*prices.entry(item).or_insert(price), price);
        }
    }
    assert_eq!((shops, rows), (257, 5_375));
    // Costumes from the free store are dismantled into these; what they bought sells for gold.
    assert_eq!(token_shop(202452), None);

    // The tokens of the story quests: XX to LXII and one per class for glyphs.
    let glyphs = [55644, 56052, 56058, 59019];
    let quest: Vec<_> = (98309..=98318).chain(97000..=97008).chain(glyphs).collect();
    let goods = quest.iter().map(|&token| {
        let tabs = &token_shop(token).unwrap().tabs;
        (
            tabs.len(),
            tabs.iter().map(|tab| tab.goods.len()).sum::<usize>(),
        )
    });
    let totals = goods.fold((0, 0), |sum, row| (sum.0 + row.0, sum.1 + row.1));
    assert_eq!((quest.len(), totals), (23, (46, 563)));

    let xx = token_shop(98309).unwrap();
    assert_eq!((xx.menu_id, xx.tabs[0].name_id), (983090, 983091));
    assert_eq!((xx.price(19740), xx.price(98309)), (Some(5), None));
    assert_eq!(token_shop(259), None, "its lists are empty in the source");
    assert_eq!(
        token_shop(566),
        None,
        "the client has no name for its goods"
    );

    // These have no shop of their own, but NPCs take the first three.
    let taken = [89897, 89907, 80602, 259].map(merchant_takes_token);
    assert_eq!(taken, [true, true, true, false]);
    let both = |&token: &u32| merchant_takes_token(token) && token_shop(token).is_some();
    assert_eq!((0..1_000_000).find(both), None);
}

#[test]
fn the_matching_window_has_the_shop_for_ace_medals() {
    let shop = ace_shop().unwrap();
    assert_eq!(
        (shop.currency, shop.menu_id),
        (Currency::Reputation(610), 610)
    );
    let tabs = shop.tabs.iter().map(|tab| (tab.name_id, tab.goods.len()));
    assert_eq!(
        tabs.collect::<Vec<_>>(),
        [(61_002, 7), (61_003, 13), (61_005, 4)]
    );
}

#[test]
fn merchants_take_points() {
    // Both quartermasters of Highwatch have the same shop, the crystal merchants another one.
    let shop = merchant_shop(183, 2058).unwrap();
    assert_eq!(merchant_shop(183, 2056), Some(shop));
    assert_eq!(
        (shop.currency, shop.menu_id),
        (Currency::Reputation(609), 609)
    );
    assert_eq!(merchant_shop(183, 2059).unwrap().menu_id, 6090);
    // The client data has the prices.
    assert_eq!((shop.price(97000), shop.price(98423)), (Some(0), Some(0)));
    assert_eq!(merchant_shop(183, 2045), None);
    // Every item stands once in its shop, whether it is held back or not.
    let mut seen = std::collections::HashSet::new();
    let (mut sold, mut held) = (0, 0);
    for row in crate::table::rows(tables::POINT_SHOPS) {
        assert!(seen.insert((row.get::<i32>(1), row.get::<u32>(3))));
        assert!(["yes", "no"].contains(&row.text(4)));
        if row.text(5).is_empty() {
            sold += 1;
        } else {
            held += 1;
        }
    }
    assert_eq!((sold, held), (200, 22));
    let place = reputation_merchants_place();
    assert_eq!((place.min_level, place.zone_id), (65, 7031));
}

#[test]
fn the_battleground_window_has_the_shop_for_its_credits() {
    let shop = battleground_shop(901).unwrap();
    assert_eq!(
        (shop.currency, shop.menu_id),
        (Currency::Reputation(901), 141)
    );
    let tabs: Vec<_> = shop.tabs.iter().map(|tab| tab.name_id).collect();
    assert_eq!(tabs, [1411, 1412, 1413, 1414]);
    // Shops of merchants open at their merchants alone.
    assert_eq!(battleground_shop(609), None);
}

#[test]
fn merchants_take_tokens() {
    // Fovarth takes Black Core Nodules for ore; what only upgrades Kaia's gear is held back.
    let fovarth = merchant_shop(411, 7002).unwrap();
    assert_eq!(
        (fovarth.currency, fovarth.menu_id),
        (Currency::Token(98778), 6115)
    );
    assert_eq!(
        (fovarth.price(98681), fovarth.price(98777)),
        (Some(12), None)
    );
    assert_eq!(token_merchant(98778), Some((411, 7002)));
    // Rods, bait and designs for Angler Tokens.
    let anglers = merchant_shop(183, 2061).unwrap();
    assert_eq!(anglers.tabs.len(), 4);
    assert_eq!(
        [206701, 204100, 204102].map(|item| anglers.price(item)),
        [Some(10), Some(10), Some(2_000)]
    );
    assert_eq!(token_merchant(204051), Some((61, 9904)));
    let mut seen = std::collections::HashSet::new();
    for row in crate::table::rows(tables::MERCHANT_TOKEN_SHOPS) {
        assert!(seen.insert((row.get::<i32>(1), row.get::<u32>(3))));
        assert!(row.get::<i32>(4) > 0);
        assert!(token_shop(row.get(0)).is_none(), "it opens its own shop");
    }
    assert_eq!(seen.len(), 24);
}

#[test]
fn class_resources_follow_level_and_class() {
    let warrior = class_resource(0, 1).unwrap();
    assert_eq!((warrior.max, warrior.initial()), (1500, 1500));
    assert_eq!(warrior.change_per_tick(false), 150);
    assert_eq!(warrior.change_per_tick(true), 0);
    let brawler = class_resource(10, 11).unwrap();
    assert_eq!(brawler.change_per_tick(true), -300);
    assert_eq!(
        (brawler.interval_ms(), brawler.full_abnormality),
        (1000, 10_153_053)
    );
    assert!(brawler.ticks_at(1) && !brawler.ticks_at(0));
    assert!(warrior.ticks_at(0) && !warrior.ticks_at(1500));
    assert!(class_resource(4, 65).is_none(), "sorcerer has no pool");
    assert!(class_resource(9, 9).is_none(), "gunner unlocks at level 10");
    let gunner = class_resource(9, 20).unwrap();
    assert_eq!((gunner.max, gunner.initial()), (1220, 0));
    assert_eq!(class_resource(9, 65).unwrap().max, 1500);
}

#[test]
fn recovery_items_belong_to_one_task() {
    assert_eq!(quest_recovery_items(605, 4), [(5062, 1)]);
    assert_eq!(quest_recovery_items(605, 3), []);
    assert_eq!(quest_recovery_items(50533, 6), [(88744, 1), (88754, 1)]);
}

#[test]
fn every_ranked_dungeon_ends_with_the_boss_whose_death_clears_it() {
    let boards = leaderboards();
    assert_eq!(boards.len(), 17);
    let ranked: Vec<_> = boards
        .iter()
        .filter(|board| !board.bosses.is_empty())
        .collect();
    assert_eq!(ranked.len(), 10);
    for board in ranked {
        assert_eq!(board.kind, "dungeon");
        let clears = |&(zone, template): &(u16, u32)| dungeon_clear(board.content, zone, template);
        let last = board.bosses.last().and_then(clears).expect("a clear");
        assert_eq!(last.kill_count, 1);
        let before = &board.bosses[..board.bosses.len() - 1];
        assert!(
            before.iter().all(|boss| clears(boss).is_none()),
            "{board:?}"
        );
    }
}

/// Tokens come from deeds only and limit the funds of a week. What a whole guild makes of them
/// stays below what one player gets for the Vanguard requests of one day at level 70.
#[test]
fn a_week_of_guild_quests_brings_less_gold_than_a_day_of_vanguard_requests() {
    const VANGUARD_DAY: f64 = 30_000.0;
    let limits = ["small", "medium", "large"].map(|size| {
        let limit = constant(&format!("guild_weekly_tokens_{size}"));
        (size, limit)
    });
    let quests = guild_quests().iter();
    let best = quests
        .map(|quest| quest.funds as f64 / f64::from(quest.tokens as i32))
        .fold(0.0, f64::max);
    let gold = constant("guild_fund_copper") / 10_000.0;
    let kept = 1.0 - constant("guild_incentive_fee_percent") / 100.0;
    for (size, tokens) in limits {
        let week = tokens * best * gold * kept;
        assert!((1_000.0..VANGUARD_DAY).contains(&week), "{size}: {week}");
    }
    for size in 0..=4 {
        let percent = guild_incentive_percent(size);
        assert!(*percent.start() > 0 && percent.end() > percent.start());
        assert!(*percent.end() <= 60);
    }
}

#[test]
fn registered_tables_have_unique_paths_headers_and_consistent_width() {
    let mut paths = std::collections::BTreeSet::new();
    for table in tables::ALL {
        let path = table.path;
        assert!(paths.insert(path.to_ascii_lowercase()), "{path}");
        let mut lines = table.text.lines();
        let mut columns = std::collections::BTreeSet::new();
        for column in lines.next().unwrap().split('\t') {
            assert!(
                !column.is_empty() && columns.insert(column),
                "{path}: {column}"
            );
        }
        for (index, line) in lines.enumerate() {
            assert_eq!(
                line.split('\t').count(),
                columns.len(),
                "{path}:{}",
                index + 2
            );
        }
    }
}

#[test]
fn attacks_blockable_from_every_side() {
    assert!(npc_blockable_all_around(9, 5006, 1106));
    assert!(npc_blockable_all_around(9, 5006, 2150));
    assert!(!npc_blockable_all_around(9, 5006, 1101));
    assert!(!npc_blockable_all_around(9, 502, 1106));
    // Gunner (class 9) shots of every race; Warriors have none.
    let shot = table::rows(tables::SKILL_BLOCKABLE_ALL_AROUND)
        .find(|row| row.get::<i32>(0) == 9)
        .unwrap()
        .get(1);
    assert!(blockable_all_around(11010, shot) && blockable_all_around(10410, shot));
    assert!(!blockable_all_around(10101, shot));
}

#[test]
fn random_dismantling_outputs_form_whole_groups() {
    let mut groups = std::collections::BTreeSet::new();
    for line in tables::DISMANTLE_RANDOM.text.lines().skip(1) {
        let mut cells = line
            .trim()
            .split('\t')
            .map(|cell| cell.parse::<f64>().unwrap());
        groups.insert((cells.next().unwrap() as u32, cells.next().unwrap() as u32));
    }
    assert_eq!(groups.len(), 107);
    for (row, enchant) in groups {
        let outputs = dismantle_random_outputs(row, enchant);
        let total: f64 = outputs.iter().map(|output| output.probability).sum();
        assert!((total - 1.0).abs() < 1e-9, "{row} +{enchant}: {total}");
        assert!(outputs.iter().all(|o| 0 < o.min && o.min <= o.max));
    }
    let costume = dismantle_random_outputs(6, 0);
    assert_eq!(
        costume,
        [RandomOutput {
            item_id: 202452,
            probability: 1.0,
            min: 600,
            max: 800
        }]
    );
    assert!(dismantle_random_outputs(6, 1).is_empty());
}

#[test]
fn blocks_cost_stamina_by_class_and_shield_wall_is_the_lancers() {
    assert_eq!(block_cost_rate(1, true), 0.1);
    assert_eq!(block_cost_rate(0, true), 0.35);
    assert_eq!(block_cost_rate(3, true), 0.0, "Berserkers have no stamina");
    for class in 0..13 {
        assert_eq!(block_cost_rate(class, false), 0.0);
    }
    assert_eq!(shield_wall(10102, 290_100), Some(201_811));
    assert_eq!(shield_wall(10102, 20_200), None);
    assert_eq!(shield_wall(10101, 290_100), None);
}

#[test]
fn gameplay_registry_covers_every_tsv() {
    use std::{
        collections::BTreeSet,
        fs,
        path::{Path, PathBuf},
    };
    fn collect(dir: &Path, files: &mut BTreeSet<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                collect(&path, files);
            } else if path.extension().is_some_and(|ext| ext == "tsv") {
                files.insert(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/game");
    let mut files = BTreeSet::new();
    collect(&root, &mut files);
    assert_eq!(
        files,
        tables::ALL.iter().map(|t| root.join(t.path)).collect()
    );
}

#[test]
fn the_dead_return_to_the_point_of_their_section() {
    let village = RevivePoint {
        continent: 5,
        xyz: [16260.0, 1253.0, -4410.0],
        region: 599_002,
    };
    // Stepstone Isle returns to its village, also from its instance on another continent.
    assert_eq!(revive_point(5, village.xyz), Some(village));
    assert_eq!(revive_point(9827, [0.0; 3]), Some(village));
    // Two deaths whose own section names only a part of the point: the rest comes from the
    // section around it. The second lies in a subsection with a priority of its own.
    let at =
        |continent, xyz| revive_point(continent, xyz).map(|point| (point.continent, point.xyz));
    assert_eq!(
        at(7003, [-27_678.0, -42_927.0, -624.0]),
        Some((7003, [-33_156.9, -20_328.9, 333.1]))
    );
    assert_eq!(
        at(2000, [94_424.0, -105_116.0, 13_420.0]),
        Some((2000, [93_020.0, -105_168.0, 13_381.0]))
    );
    // Outside every section the area of the map block counts, then any area of the continent.
    assert!(at(7012, [0.0, 0.0, 1.0e6]).is_some());
    // A battleground names no point at all, and unknown continents have no sections.
    assert_eq!(revive_point(102, [2_000.0, -110_000.0, 2_540.0]), None);
    assert_eq!(revive_point(999_999, [0.0; 3]), None);
}

#[test]
fn revive_sections_keep_their_own_fences_and_heights() {
    let mut points = Vec::new();
    for row in crate::table::rows(tables::REVIVE_POINTS).filter(|row| row.get::<i32>(2) != 0) {
        let fence = row.text(11).split(',').count();
        let (low, high): (f32, f32) = (row.get(4), row.get(5));
        assert!(fence >= 3 && low < high, "line {}", row.line);
        points.push((row.get::<i32>(0), high, fence));
    }
    // The bridge of Stepstone Isle.
    assert!(points.contains(&(5, 557.0, 4)));
    assert_eq!(points.iter().map(|&(_, _, fence)| fence).max(), Some(91));
}

#[test]
fn abnormality_rules_and_effect_parameters() {
    // Traverse Cut stacks to 13 and ends with a login.
    let traverse = abnormality_rule(101_300);
    assert_eq!((traverse.max_stacks, traverse.start_stacks), (13, 1));
    assert!(traverse.cancelled_by(CancelCondition::LoggedIn, &[]));
    assert!(!traverse.cancelled_by(CancelCondition::Teleported, &[]));
    // Glyph of Keenness waits for the end of a skill of its category.
    let keenness = abnormality_rule(23_160);
    assert!(keenness.cancelled_by(CancelCondition::SkillEnded, &[1, 3003]));
    assert!(!keenness.cancelled_by(CancelCondition::SkillEnded, &[1]));
    assert_eq!(
        abnormality_rule(u32::MAX),
        &AbnormalityRule::default(),
        "unlisted"
    );
    // Time Gyre ends at 2% of the holder's HP or with a knockdown, one abnormality at 49,800 HP.
    let gyre = abnormality_rule(501_300);
    assert!(gyre.counts_damage() && gyre.cancelled_by(CancelCondition::Reaction, &[KNOCKDOWN]));
    assert!(!gyre.ended_by_damage(19, 1_000) && gyre.ended_by_damage(20, 1_000));
    assert!(!traverse.counts_damage());
    // Thulsa's Shade counts as one of the newer bosses.
    assert_eq!(
        npc_reaction_stats(3054, 3006),
        npc_reaction_stats(3041, 1000)
    );
    let variation =
        |id, effect, value| abnormality_effect_rule(id, effect, value).map(|rule| rule.variation);
    assert_eq!(variation(10_155_130, 223, 10_155_131.0), Some(1.0));
    assert_eq!(variation(801_900, 264, 801_901.0), Some(0.0));
    assert_eq!(variation(100_100, 264, 100_150.0), Some(1.0));
    assert_eq!(variation(100_201, 264, 100_302.0), None, "new in GF");
    let venom = abnormality_effect_rule(45_000_027, 51, f64::from(-0.016_f32)).unwrap();
    assert_eq!(venom.limits, [-100_000.0, 0.0]);
    assert_eq!(abnormality_stack_trigger(101_700, 101_750), Some(14));
}

#[test]
fn safe_haven_scrolls_lead_out_of_dungeons_where_the_dead_stay_inside() {
    let village = RevivePoint {
        continent: 5,
        xyz: [16260.0, 1253.0, -4410.0],
        region: 599_002,
    };
    assert_eq!(scroll_point(5, village.xyz), Some(village));
    let inside = [76_339.0, 583.0, 310.0];
    assert_eq!(revive_point(9887, inside).unwrap().continent, 9887);
    let town = scroll_point(9887, inside).unwrap();
    assert_eq!((town.continent, town.xyz[0]), (7001, 95_412.7));
    assert_eq!(scroll_point(999_999, [0.0; 3]), None);
    // Every section with a point of its own is one of the revive table.
    let known: std::collections::HashSet<i32> = crate::table::rows(tables::REVIVE_POINTS)
        .map(|row| row.get(1))
        .collect();
    for row in crate::table::rows(tables::SCROLL_POINTS) {
        assert!(known.contains(&row.get(1)), "line {}", row.line);
    }
}

#[test]
fn timed_travel_items_are_kept_and_scrolls_are_not() {
    // Village Atlas (15 Days) and the Velika Teleport Scroll.
    assert!(is_reusable_travel_item(5250));
    assert!(!is_reusable_travel_item(143));
}

#[test]
fn every_travel_menu_leads_somewhere() {
    for row in crate::table::rows(tables::TRAVEL_MENUS) {
        let menu = travel_menu(row.get(0), row.get(1)).unwrap();
        let entries = match menu {
            TravelMenu::Teleport(list) => teleport_list(list).len(),
            TravelMenu::Camp(menu) => camp_menu(menu).len(),
            TravelMenu::Pegasus(menu) => {
                let routes = pegasus_routes().iter().filter(|route| route.menu == menu);
                routes.count()
            }
        };
        assert!(entries > 0, "line {}", row.line);
    }
    // Directions are degrees in the table and 1/65,536 of a turn in the game.
    let (xyz, heading) = teleport_list(8307003)[0].place.unwrap();
    assert_eq!((xyz, heading), ([21_441.0, 4_811.0, 6_190.0], i16::MIN));
}

#[test]
fn enchant_steps_keep_chances_costs_and_the_gaps_without_a_source() {
    // Oath gear is raised by experience and failures more than by its chance.
    let oath = enchant_step(404, 0).unwrap();
    assert_eq!((oath.chance, oath.failure_bonus), (0.05, 200));
    let scout = enchant_step(1117, 13).unwrap();
    assert_eq!(
        (scout.chance, scout.level_loss, scout.damage),
        (0.25, 0.15, 0.3)
    );
    assert_eq!((scout.failure_bonus, scout.price), (100, 20_000_000));
    assert_eq!(scout.materials, [(89769, 18), (89770, 2)]);
    assert!(scout.hide_chance);
    assert_eq!(enchant_step(1117, 15), None, "the highest level");
    // Kaia's Fury needs one material from +10 on, and the known cost has two.
    assert!(enchant_step(1103, 9).is_some());
    for (row, enchant) in [
        (1103, 10),
        (1106, 10),
        (1109, 14),
        (1112, 12),
        (1125, 0),
        (11207, 0),
    ] {
        assert_eq!(enchant_step(row, enchant), None, "{row} +{enchant}");
    }
    assert_eq!(
        repair_cost(1103, 0),
        Some(&RepairCost {
            price: 42_500_000,
            materials: vec![(98681, 16)]
        })
    );
    assert_eq!(repair_cost(1125, 3), None);
}

#[test]
fn critical_rates_come_from_the_targeting_or_its_skill() {
    for (template, skill, targeting, rate) in [
        // Blade Waltz and the finisher of Aerial Scythe have a rate of their own.
        (10101, 400_100, 1, 2.0),
        (10101, 410_131, 0, 10.0),
        (11101, 410_131, 0, 10.0),
        (10101, 10_100, 0, 1.0),
        // A Lancer's Shield Counter: only its second targeting has one.
        (10102, 20_200, 0, 1.0),
        (10102, 20_200, 1, 100.0),
        // A Brawler's hit replaces the rate of its skill, it does not multiply it.
        (10111, 60_101, 0, 5.0),
        (10111, 60_101, 1, 100.0),
    ] {
        assert_eq!(
            targeting_critical_rate(template, skill, targeting),
            rate,
            "{template}:{skill}:{targeting}"
        );
    }
}

#[test]
fn edge_comes_from_the_listed_targetings_and_goes_with_scythe() {
    // Rain of Blows gives two Edge with its seventh hit alone.
    assert_eq!(skill_edge_gain(10101, 40_400, 6), 2);
    assert_eq!(skill_edge_gain(10101, 40_400, 0), 0);
    assert_eq!(skill_edge_gain(10102, 40_400, 6), 0);
    // Both strikes of 370100 give one; its first targeting is for the caster alone.
    assert_eq!(
        [0, 1, 2, 3, 4].map(|place| skill_edge_gain(10101, 370_100, place)),
        [0, 1, 0, 1, 0]
    );
    let mp = |template, skill, place| -> f64 {
        let gains = on_hit_gains(template, skill, place);
        gains.iter().map(|gain| gain.mp).sum()
    };
    assert_eq!(
        [0, 1, 3, 4].map(|at| mp(10101, 370_100, at)),
        [0.0, 10.0, 10.0, 10.0]
    );
    assert_eq!([0, 1].map(|at| mp(10103, 270_100, at)), [0.0, 30.0]);
    let scythe = edge_explosion(11101, 300_930, 0).unwrap();
    assert_eq!((scythe.power, scythe.critical), ([1.1, 12.5], [1.0, 2.0]));
    assert_eq!(edge_explosion(10101, 410_131, 0), Some(scythe));
    // The first part of Aerial Scythe leaves the Edge to its finisher.
    assert_eq!(edge_explosion(10101, 410_100, 0), None);
}

#[test]
fn counters_strike_back_with_a_skill_of_their_own() {
    assert_eq!(counter_hit(11009, 150_100), Some(150_180));
    assert_eq!(counter_hit(11009, 150_330), Some(150_380));
    assert_eq!(counter_hit(10813, 140_100), None);
}

#[test]
fn the_trade_broker_has_its_fees_and_limits() {
    let rules = trade_broker();
    assert_eq!((rules.register_fee_percent, rules.buy_fee_percent), (5, 15));
    assert_eq!((rules.running_offers, rules.waiting_sales), (10, 50));
    assert_eq!(rules.highest_price, 99_900_000_000);
    assert_eq!((rules.average_days, rules.history_days), (3, 30));
}

#[test]
fn some_skills_grow_stronger_as_somebody_loses_hp() {
    let haymaker = |target| power_by_hp(10_111, 60_101, 0.0, target);
    // Each step includes its lower end.
    assert_eq!([1.0, 0.95, 0.94, 0.9].map(haymaker), [1.0, 1.0, 1.04, 1.04]);
    assert_eq!(
        [0.5, 0.49, 0.05, 0.04, 0.0].map(haymaker),
        [1.36, 1.42, 1.74, 1.78, 1.78]
    );
    let fury = |own| power_by_hp(10_103, 160_100, own, 0.0);
    assert_eq!(
        [1.0, 0.9, 0.89, 0.65, 0.09].map(fury),
        [0.3, 0.3, 0.6, 1.0, 2.0]
    );
    // Rising Fury and Vampiric Blow.
    assert_eq!(power_by_hp(10_101, 190_100, 0.05, 1.0), 2.0);
    assert_eq!(power_by_hp(10_104, 150_100, 0.05, 1.0), 1.36);
    assert_eq!(power_by_hp(10_101, 10_100, 0.05, 0.05), 1.0);
}

/// The client texts of 17216 and 18211 send the player to these NPCs for the way into the
/// dungeons of the quests.
#[test]
fn quest_teleporters_know_their_dungeons() {
    for (zone, template, destination) in [(84, 10_038, 5_030_011), (183, 1_100, 1_831_100)] {
        let Some(TravelMenu::Teleport(list)) = travel_menu(zone, template) else {
            panic!("{zone}:{template} leads nowhere");
        };
        let [entry] = teleport_list(list) else {
            panic!("list {list} has one destination");
        };
        assert_eq!(entry.destination, destination);
        assert!(entry.place.is_some());
    }
}

#[test]
fn skills_call_the_members_of_their_table() {
    let [call] = npc_skill_calls(10, 9802, 1301) else {
        panic!("one call");
    };
    assert_eq!(call.at_ms, 2_500);
    let members: Vec<_> = call
        .members
        .iter()
        .map(|it| (it.template_id, it.offset[0]))
        .collect();
    assert_eq!(members, [(9822, 0.0), (9814, 200.0)]);
    let first = call.members[0];
    assert_eq!(first.facing, CallFacing::Toward(CallPlace::Target));
    assert!(first.stays && first.hates_one && !first.leaves_with_caller && !first.flies);
    assert!(npc_skill_calls(10, 9802, 1).is_empty());
    let [mage] = npc_skill_calls(710, 6001, 1303) else {
        panic!("one call");
    };
    assert!(mage.members.is_empty());
    assert_eq!(
        (mage.at_ms, &mage.territories[..]),
        (3_357, &[71_000_001][..])
    );
}

#[test]
fn devices_and_starting_items_are_read_from_their_tables() {
    assert_eq!(npc_repeated_skill(420, 4000), Some((1301, 1000)));
    assert_eq!(npc_repeated_skill(420, 1), None);
    assert_eq!(quest_starting_items(1505), [(602_039, 1)]);
    assert!(quest_starting_items(59_901).is_empty());
}

#[test]
fn only_reapers_begin_elsewhere_and_stay_until_their_story_lets_them_go() {
    let begin = creation(8).unwrap();
    assert_eq!((begin.level, begin.zone), (50, 7087));
    assert!((0..13).all(|class| class == 8 || creation(class).is_none()));
    let behind = quests_finished_at_creation(8);
    assert!(behind.contains(&59_901) && behind.contains(&5205));
    assert!(quests_finished_at_creation(0).is_empty());
    assert_eq!(class_confinement(8, 7087), Some((8708, 3)));
    assert_eq!(class_confinement(0, 7087), None);
    assert_eq!(class_confinement(8, 5), None);
}

#[test]
fn few_monsters_of_dungeons_come_back() {
    assert_eq!(dungeon_respawn(9051, 451, 900), Some((10_000, 5_000)));
    assert_eq!(dungeon_respawn(9087, 487, 3006), None);
    // One death is enough to clear a dungeon, so whoever does that needs no count.
    assert!(dungeon_clears().iter().all(|clear| clear.kill_count == 1));
}

#[test]
fn dungeons_know_their_exit_and_the_quests_they_send_back() {
    let shrine = dungeon_place(9829).unwrap();
    assert_eq!((shrine.private, shrine.exit.unwrap().0), (true, 5));
    // Five may enter the Bastion of Lok, one the Secret Base of the story.
    assert!(!dungeon_place(9087).unwrap().private && dungeon_place(3001).unwrap().private);
    let all = crate::services::dungeon_places().values();
    let private = all.clone().filter(|place| place.private);
    assert_eq!(private.clone().count(), 59);
    let kept = |minutes| {
        all.clone()
            .filter(|place| place.keep_min == minutes)
            .count()
    };
    let counts = [Some(0), Some(1), Some(10), Some(30), None].map(kept);
    assert_eq!(counts, [46, 4, 1, 176, 1]);
    assert_eq!(dungeon_place(3031).unwrap().keep_min, None);
    for dungeon in private.map(|place| place.continent_id) {
        let exit = dungeon_place(dungeon).unwrap().exit.unwrap();
        assert_ne!(exit.0, dungeon, "leads outside");
    }
    assert_eq!(quest_dungeons(59_910), [9829]);
    assert!(quest_dungeons(59_911).is_empty());
    // The talk before the boss brings him; after his death the way goes on from the device.
    let back = [9, 10, 11, 13, 15].map(|task| return_task(59_910, task));
    assert_eq!(back, [Some(7), Some(7), Some(11), Some(11), None]);
}

#[test]
fn every_gathering_node_has_places_and_a_gift() {
    let (mut nodes, mut places) = (0, 0);
    let mut kinds = std::collections::BTreeSet::new();
    let continents: std::collections::BTreeSet<i32> = crate::table::rows(tables::GATHERING_NODES)
        .map(|row| row.get(0))
        .collect();
    for set in continents
        .iter()
        .flat_map(|&continent| node_sets(continent))
    {
        assert!((1..=set.places.len()).contains(&set.alive));
        assert!(set.spread_s < set.respawn_s);
        kinds.insert(set.collection);
        nodes += set.alive;
        places += set.places.len();
        let kind = node_kind(set.collection).unwrap();
        assert!(kind.points > 0 && kind.gather_ms == 15_000);
        for gift in [set.gift, kind.plentiful_gift] {
            let bags = gift_bags(gift);
            assert!(bags.iter().any(|bag| bag.chance == 1.0), "gift {gift}");
            for bag in bags {
                let sum: f64 = bag.items.iter().map(|item| item.chance).sum();
                assert!((sum - 1.0).abs() < 0.02, "gift {gift}: {sum}");
                assert!(
                    bag.items
                        .iter()
                        .all(|item| 0 < item.min && item.min <= item.max)
                );
            }
        }
    }
    assert_eq!((continents.len(), kinds.len()), (29, 20));
    assert_eq!((nodes, places), (7_909, 33_530));
    assert_eq!(node_kind(402), None, "only quests need it");
}

#[test]
fn every_proficiency_test_can_be_passed() {
    let tests = proficiency_tests();
    for profession in professions() {
        let grades = tests.iter().filter(|test| test.profession == profession.id);
        assert_eq!(grades.map(|test| test.grade).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(profession.most_proficiency, [500, 800, 800]);
    }
    for test in tests {
        let most: i32 = test.parts.iter().map(|part| part.most).sum();
        assert_eq!(most, test.needed, "every part has to be done");
        for part in &test.parts {
            assert!(part.points > 0 && !part.recipes.is_empty());
        }
    }
}

#[test]
fn single_items_differ_from_their_kind_in_combining() {
    // A quest needs the cooking recipes to stay; fragments go although their kind stays.
    for stays in [5000, 71401, 71403, 71412, 216856] {
        assert_eq!(combining_uses_start(stays), Some(false), "{stays}");
    }
    for goes in [207613, 207615, 207617, 207619] {
        assert_eq!(combining_uses_start(goes), Some(true), "{goes}");
    }
    assert_eq!(combining_uses_start(98713), None);
    let rows = crate::table::rows(crate::tables::COMBINING_STARTS);
    let items: std::collections::HashSet<u32> = rows.map(|row| row.get(0)).collect();
    assert_eq!(items.len(), 33);
    assert!(
        items
            .iter()
            .all(|&item| combining_uses_start(item).is_some())
    );
}

/// Players who arrive somewhere must not land inside a person this server placed there.
#[test]
fn nobody_is_placed_where_players_arrive() {
    use crate::table::rows;
    const NEAR: f32 = 30.0;
    // People of scenes whose fences leave no room farther away.
    const NO_ROOM: [(u16, u32); 5] = [
        (599, 212),
        (830, 4000108),
        (830, 4000109),
        (2003, 1502),
        (2003, 1503),
    ];
    const PLACEMENTS: crate::tables::Table = crate::tables::Table {
        path: "npc/placements.tsv",
        text: include_str!("../../../assets/world/npc/placements.tsv"),
    };
    // Table, columns of the continent and of the position.
    let tables = [
        (crate::tables::REVIVE_POINTS, Some(6), 7),
        (crate::tables::SCROLL_POINTS, Some(2), 3),
        (crate::tables::FALL_TELEPORTS, Some(2), 3),
        (crate::tables::CAMPS, Some(1), 2),
        (crate::tables::BATTLEGROUNDS, Some(2), 23),
        (crate::tables::BATTLEGROUNDS, Some(2), 28),
        (crate::tables::DOORS, Some(9), 10),
        (crate::tables::DUNGEON_PLACES, Some(0), 1),
        (crate::tables::DUNGEON_PLACES, Some(5), 6),
        // Only the client knows the continent of these.
        (crate::tables::TELEPORT_LISTS, None, 2),
    ];
    let mut points: Vec<(&str, Option<i32>, [f32; 3])> = Vec::new();
    for (table, continent, x) in tables {
        let known = rows(table).filter(|row| row.text(x) != "-");
        points.extend(known.map(|row| {
            let xyz = [row.get(x), row.get(x + 1), row.get(x + 2)];
            (row.name, continent.map(|column| row.get(column)), xyz)
        }));
    }
    assert!(points.len() > 1_000, "{}", points.len());
    let mut close = Vec::new();
    for row in rows(PLACEMENTS) {
        let (continent, zone, template): (i32, u16, u32) = (row.get(0), row.get(2), row.get(3));
        let at: [f32; 3] = [row.get(4), row.get(5), row.get(6)];
        // Whoever sends players on their way belongs to the place where they arrive.
        if services::travel_menu(zone, template).is_some() || NO_ROOM.contains(&(zone, template)) {
            continue;
        }
        let found = points.iter().find(|(_, there, point)| {
            there.is_none_or(|there| there == continent)
                && (at[2] - point[2]).abs() < 150.0
                && (at[0] - point[0]).hypot(at[1] - point[1]) < NEAR
        });
        if let Some((table, _, point)) = found {
            close.push(format!("{continent}: {zone}:{template} {table} {point:?}"));
        }
    }
    assert!(close.is_empty(), "{close:#?}");
}

#[test]
fn every_block_of_the_brawler_can_be_perfect_and_counter_stops_no_player() {
    let perfect = |template, skill| {
        let block = crate::perfect_block(template, skill);
        block.map(|block| (block.window_ms, block.abnormality))
    };
    const BRAWLER: u32 = 10_111;
    for skill in [10_100, 20_101, 20_110, 40_100, 180_130] {
        assert_eq!(perfect(BRAWLER, skill), Some((500, 10_153_507)), "{skill}");
    }
    // Stand Fast I never is, II is for half a second and Onslaught always.
    let lancer = [20_100, 20_200, 30_100].map(|skill| perfect(10_102, skill));
    assert_eq!(lancer, [None, Some((500, 0)), Some((0, 0))]);
    assert_eq!(perfect(10_101, 320_100), Some((500, 100_294)));

    let monsters_only = |skill| crate::blocks_monsters_only(BRAWLER, skill);
    assert!(monsters_only(20_101) && monsters_only(21_204));
    assert!(!monsters_only(20_110) && !monsters_only(20_112) && !monsters_only(40_100));
    assert!(!crate::blocks_monsters_only(10_102, 20_101));

    assert_eq!(crate::strike_back_allowance(3026, 1000), 400.0);
    assert_eq!(crate::strike_back_allowance(3026, 2), 0.0);
}

#[test]
fn every_rank_of_both_mote_skills_makes_its_own_item() {
    const MYSTIC: u32 = 10_108;
    let item = |skill| crate::mote(MYSTIC, skill).map(|mote| mote.item_id);
    assert_eq!([180_110, 181_110].map(item), [Some(8_008), Some(8_018)]);
    assert_eq!([220_110, 220_210].map(item), [Some(8_023); 2]);
    assert_eq!(item(180_100), None, "the charge itself makes none");
    assert_eq!(crate::mote(10_107, 180_110), None, "another class");
    // Taking Arun's Vitae removes debuffs up to level 30, Arun's Tears none.
    let cleanses = |skill| crate::cleanse(crate::COMMON_TEMPLATE, skill, -1);
    assert_eq!(cleanses(61_181_100).unwrap().level, Some(30));
    assert_eq!(cleanses(61_190_100), None);
}

#[test]
fn some_strikes_ask_for_a_debuff_and_the_chain_pulls() {
    let kinds = |template, skill, targeting| {
        let asked = skill_target_condition(template, skill, targeting)?;
        Some((&asked.kinds[..], &asked.not_kinds[..], asked.struck))
    };
    // Binding Sword draws only whom it has bound, not everybody around.
    assert_eq!(
        kinds(10_101, 340_100, 2),
        Some((&[23_001][..], &[][..], true))
    );
    assert_eq!(kinds(10_101, 340_100, 1), None);
    // Dark Herald spares whoever it has pulled a moment ago.
    assert_eq!(
        kinds(11_013, 210_120, 0),
        Some((&[][..], &[1_925][..], false))
    );
    // Chained Leash pulls when its chain is taut.
    let chain = capture(10_902, 240_121).unwrap();
    assert_eq!((chain.pull_ms, chain.ahead), (700, 40.0));
    assert_eq!(capture(10_101, 240_121), None);
}

#[test]
fn a_retry_costs_whole_gold_that_may_grow() {
    let price = |dungeon, used| dungeon_retry(dungeon).unwrap().price(used);
    assert_eq!([price(9087, 0), price(9087, 98)], [30_000, 30_000]);
    assert_eq!([price(9982, 0), price(3028, 0)], [2_500_000, 0]);
    // Half as much again with each use, cut to whole gold.
    let growing = [0, 1, 2, 3].map(|used| price(9681, used) / 10_000);
    assert_eq!(growing, [500, 750, 1_125, 1_687]);
    assert_eq!(dungeon_retry(9830), None);
    // Every class gets something, and ends with the invincibility.
    for row in crate::table::rows(tables::DUNGEON_RETRY_PLACES) {
        let dungeon: i32 = row.get(0);
        let retry = dungeon_retry(dungeon).expect("a known retry");
        assert!(dungeon_place(dungeon).is_some(), "{dungeon}");
        for class in 0..13 {
            let gifts = retry.gifts(class);
            assert!(gifts.len() > 1 && gifts.last() == Some(&60_950_514));
        }
    }
}
