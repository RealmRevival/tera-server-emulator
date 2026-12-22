// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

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
    assert_eq!(monster_exp(828, 5000, 300722, 6), None);
    assert_eq!(monster_exp(828, 5000, 300723, 5), None);
    assert_eq!(monster_exp(827, 5019, 300933, 2), Some(149));
    assert_eq!(monster_exp(599, 124, 301600, 1), Some(0));
    let pulse = user_projectile(4, 40110).unwrap();
    assert_eq!(
        (
            pulse.slug_skill_id,
            pulse.speed as i32,
            pulse.range as i32,
            pulse.piercing
        ),
        (40120, 700, 525, true)
    );
    assert!(level_adjust("critical", "weak").pve > 0.0);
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

#[test]
fn world_merchants_sell_their_configured_lists() {
    // Aldrey, Tiarania's general store: lists 1601 and 1602 of menu 59901.
    let aldrey = merchant_items(827, 206);
    assert_eq!(aldrey.len(), 12);
    assert_eq!(
        aldrey[0],
        MerchantItem {
            item_id: 200001,
            buy_price: 5000,
            sell_price: 500
        }
    );
    assert!(
        merchant_items(827, 209).is_empty(),
        "the banker sells nothing"
    );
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
