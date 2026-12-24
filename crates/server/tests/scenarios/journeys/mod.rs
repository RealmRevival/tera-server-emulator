// SPDX-License-Identifier: AGPL-3.0-only

//! Whole ways of a player through many systems. A [`Hero`] plays them as the client does: it
//! knows what the server has told it, strikes with what its class has learned, takes the blows
//! that come back and dies of them.
//!
//! Console commands shorten what other tests cover: the level a story quest would have brought,
//! the way to another map and the materials of a recipe.
use super::*;
use tera_database::Container;
use tera_datacenter::QuestNpc;

mod hero;
use hero::{Hero, distance};

const VELIKA: i32 = 7005;
/// Bastion of Lok, for three of level 20 to 25.
const LOK: i32 = 9087;
/// Its bosses, one bringing the next, and where they stand. The last one clears it.
const BOSSES: [(u32, [f32; 3]); 3] = [
    (1005, [70_451.0, 3_192.0, -251.0]),
    (1006, [70_436.0, 3_579.0, -298.0]),
    (3006, [65_666.0, 10_350.0, -40.0]),
];

fn real_catalog() -> Arc<RuntimeCatalog> {
    let path = std::env::var_os("TERA_TEST_CATALOG").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"),
        PathBuf::from,
    );
    let mut catalog = RuntimeCatalog::load(&path).unwrap();
    catalog.load_embedded_world_content().unwrap();
    Arc::new(catalog)
}

/// What a character owns: level, experience, money, and its bag and gear.
type Owned = (i32, i64, i64, Vec<(u32, u32, u32, u32)>);

fn owned(db: &Database, id: i32) -> Owned {
    let store = db.lock();
    let mut items = Vec::new();
    for container in [Container::Inventory, Container::Equipment] {
        let held = store.items(id, container).unwrap();
        items.extend(held.iter().map(|it| {
            let place = it.position;
            (place.container as u32, place.slot, it.template, it.amount)
        }));
    }
    items.sort_unstable();
    let progress = store.progression(id).unwrap().unwrap();
    (
        progress.level,
        tera_assets::cumulative_exp(progress.level, progress.exp),
        store.money(id).unwrap(),
        items,
    )
}

/// Leaves and logs in again; nothing may be lost.
async fn relog(hero: Hero, address: std::net::SocketAddr, db: &Database, account: &str) -> Hero {
    let (id, class, catalog) = (hero.id, hero.class, hero.catalog.clone());
    let (zone, at) = (hero.zone, hero.at);
    let before = owned(db, id);
    drop(hero);
    let hero = Hero::back(address, &catalog, account, (id, class)).await;
    assert_eq!(owned(db, id), before, "class {class}");
    assert_eq!((hero.level, hero.zone), (before.0, zone), "class {class}");
    let moved = distance(hero.at, at);
    assert!(moved < 100.0, "class {class} woke up {moved} away");
    hero
}

/// The nearest place where a monster of about the hero's level stands.
fn prey(hero: &Hero) -> [f32; 3] {
    let combat = &hero.catalog.combat;
    let suits = |npc: QuestNpc| {
        let npc = combat.npc(npc).unwrap();
        !npc.is_villager && npc.attack > 0.0 && (npc.level - hero.level).abs() < 5
    };
    let places = combat.standing_spawns(hero.zone);
    let places = places
        .filter(|spawn| suits(spawn.npc))
        .map(|spawn| spawn.xyz);
    let nearer =
        |a: &[f32; 3], b: &[f32; 3]| distance(*a, hero.at).total_cmp(&distance(*b, hero.at));
    places.min_by(nearer).expect("a monster to fight")
}

/// From the lobby through the first fights to the city and back.
async fn first_day(
    address: std::net::SocketAddr,
    db: &Database,
    catalog: &Arc<RuntimeCatalog>,
    class: i32,
) {
    let account = format!("account{class}");
    let name = format!("Hero{}", (b'a' + class as u8) as char);
    let mut hero = Hero::create(address, catalog, (&account, &name), class).await;
    if hero.level == 1 {
        hero.order("perfect_level 8").await;
        hero.arm(db).await;
        // Close to the camp on the other side of the island.
        let [x, y, z] = prey(&hero);
        hero.travel(hero.zone, [x - 600.0, y, z]).await;
    }

    // Three honest fights. Whoever falls gets up and tries again.
    let exp = owned(db, hero.id).1;
    for _ in 0..3 {
        while !hero.hunt(prey(&hero)).await {
            assert!(hero.deaths < 6, "class {class} lost too often");
        }
    }
    let gained = owned(db, hero.id).1 - exp;
    assert!(hero.struck >= 3, "class {class}: {hero:?}");
    assert!(gained > 0 || hero.level >= 48, "class {class}: {hero:?}");
    hero = relog(hero, address, db, &account).await;

    // In the city: a merchant, and work with the hands.
    let (merchant, at) = catalog
        .combat
        .standing_spawns(VELIKA)
        .map(|spawn| (spawn.npc, spawn.xyz))
        .find(|(npc, _)| {
            let goods = tera_assets::merchant_items(npc.hunting_zone_id, npc.template_id);
            goods.iter().any(|it| it.item_id == POTION)
        })
        .unwrap();
    hero.travel(VELIKA, at).await;
    hero.order("setmoney 100000").await;
    let potions = |id| {
        let held = bag(db, id).into_iter().filter(|it| it.0 == POTION);
        held.map(|it| it.1).sum::<u32>()
    };
    let before = potions(hero.id);
    hero.trade(merchant, POTION, 3).await;
    assert_eq!(potions(hero.id), before + 3, "class {class}");
    let (_, _, money, _) = owned(db, hero.id);
    assert!(money < 100_000, "class {class} paid nothing");
    hero.craft().await;
    relog(hero, address, db, &account).await;
}

/// A potion every general merchant sells.
const POTION: u32 = 6550;

/// A world of one monster, one merchant and one recipe: what a hero needs for its first day.
#[tokio::test]
async fn a_hero_lives_through_a_day_in_a_small_world() {
    let setup = Setup::new()
        .file(
            "class_skills.json",
            r#"{"0":[{"SkillId":10100,"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1,
                "AutoLearn":true,"Cost":0,"PrevSkillId":0}]}"#,
        )
        .file(
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"TotalAtk":20.0,"AttackRange":150.0,
                "AttackAngle":360.0,"DamageMultiplier":1.0,"StageDurationsMs":[700]}]"#,
        )
        .file(
            "npcs.tsv",
            "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\t\
             appear_quest_id\tappear_quest_task_id\thide_quest_id\thide_quest_task_id\texp\t\
             hide_at_task_start\tattack\n\
             599\t5022\t1\t8\t300\t1\t0\tSoldier\t0\t0\t0\t0\t90\t0\t20\n\
             63\t1103\t1\t40\t5000\t1\t1\tMukhem\t0\t0\t0\t0\t0\t0\t0\n",
        )
        .file(
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
             5\t599\t5022\t17000\t1253\t-4410\n5\t599\t5022\t17200\t1253\t-4410\n\
             7005\t63\t1103\t1000\t1000\t0\n",
        )
        .file(
            "villager_services.json",
            r#"[{"HuntingZoneId":63,"TemplateId":1103,"Services":1,"Title":"Merchant"}]"#,
        )
        .file(
            "shop_items.json",
            r#"[{"TemplateId":6550,"Name":"Potion","Price":10}]"#,
        )
        .file(
            "item_metadata.json",
            r#"{"equipment":{},"categories":{},"cooldowns":{},
                "max_stacks":{"6550":100,"206034":100,"206025":100}}"#,
        )
        .file(
            "crafting_recipes.json",
            r#"[{"Id":204117,"CategoryId":5004,"ResultItemId":206025,"ResultCount":1,
                "CriticalItemId":206025,"CriticalCount":2,"RequiredSkillId":24,
                "RequiredProficiency":0,"Grade":0,"MostProficiency":500,"ProficiencyGain":2,
                "ProductionPoints":5,"DesignItemId":204117,
                "Materials":[{"ItemId":206034,"Amount":2}]}]"#,
        );
    let world = setup.host(3).await;
    first_day(world.address, &world.db, &world.catalog, 0).await;
    world.end().await;
}

#[tokio::test]
#[ignore = "requires a local GF catalog"]
async fn every_class_lives_through_its_first_day() {
    let catalog = real_catalog();
    let temp = tempfile::tempdir().unwrap();
    let db: Database = Arc::new(Mutex::new(
        Store::open(&temp.path().join("test.db")).unwrap(),
    ));
    let (address, server) = host_test_world(db.clone(), catalog.clone(), None, 13 * 3).await;
    for class in 0..13 {
        first_day(address, &db, &catalog, class).await;
    }
    server.await.unwrap();
}

/// Lancer, Sorcerer and Priest go through the matching window into the Bastion
/// of Lok, in the gear the story gives up to their level.
#[tokio::test]
#[ignore = "requires a local GF catalog"]
async fn a_party_clears_a_dungeon() {
    const CLASSES: [(i32, i32); 3] = [(1, 0), (4, 1), (6, 2)];
    let catalog = real_catalog();
    let temp = tempfile::tempdir().unwrap();
    let db: Database = Arc::new(Mutex::new(
        Store::open(&temp.path().join("test.db")).unwrap(),
    ));
    let (address, server) = host_test_world(db.clone(), catalog.clone(), None, 3).await;
    let mut party = Vec::new();
    for (class, _) in CLASSES {
        let account = format!("account{class}");
        let name = format!("Hero{}", (b'a' + class as u8) as char);
        let mut hero = Hero::create(address, &catalog, (&account, &name), class).await;
        hero.order("perfect_level 25").await;
        hero.arm(&db).await;
        party.push(hero);
    }
    let [a, b, c] = &mut party[..] else {
        unreachable!()
    };
    for guest in [&mut *b, c] {
        let name = guest.client.name.clone();
        let leader = a.client.name.clone();
        form_party_of(&mut a.client, &leader, &mut guest.client, &name).await;
    }
    let members = [&*a, b, c].map(|it| it.id as u32);
    let members = members.into_iter().zip(CLASSES);
    let wish = C_MATCH_ADD {
        Contents: vec![MatchRequest {
            Id: LOK,
            ..Default::default()
        }],
        Members: members
            .map(|(player, (_, role))| MatchRequestMember {
                PlayerId: player,
                Role: role,
            })
            .collect(),
        ..Default::default()
    };
    a.client.send(wish).await;
    for hero in [&mut *a, b, c] {
        let question = hero.until(opcode::S_FIN_INTER_PARTY_MATCH).await;
        let question = S_FIN_INTER_PARTY_MATCH::decode(&question).unwrap();
        assert_eq!(question.Id, LOK);
        let enter = C_ENTER_DUNGEON {
            Id: LOK,
            ..Default::default()
        };
        hero.client.send(enter).await;
        hero.arrive().await;
        assert_eq!(hero.zone, LOK);
    }
    // The guards on the way, then all who come in the hall.
    let combat = &catalog.combat;
    let mut way: Vec<_> = combat.spawns(LOK).iter().collect();
    let start = a.at;
    way.sort_by(|a, b| distance(a.xyz, start).total_cmp(&distance(b.xyz, start)));
    let guards = [0, 1, 2, 3].map(|it| way[it].xyz);
    for place in guards {
        tokio::join!(a.hunt(place), b.hunt(place), c.hunt(place));
    }
    for (boss, place) in BOSSES {
        for hero in [&mut *a, b, c] {
            hero.skip_way(place).await;
        }
        let boss = QuestNpc {
            hunting_zone_id: 487,
            template_id: boss,
        };
        for turn in 0.. {
            assert!(
                turn < 150,
                "{} stands: {a:?} {b:?} {c:?}, at {:?} in sight of {:?}",
                boss.template_id,
                a.at,
                a.npcs.values().map(|it| (it, it.at)).collect::<Vec<_>>()
            );
            if [&*a, b, c].iter().any(|it| it.slain.contains(&boss)) {
                break;
            }
            let Some(target) = a.weakest() else {
                // Chasing a guard may have led them away.
                a.wait(2_000).await;
                a.skip_way(place).await;
                continue;
            };
            tokio::join!(
                a.join(target, place),
                b.join(target, place),
                c.join(target, place)
            );
        }
    }
    for hero in [&mut *a, b, c] {
        hero.wait(1_000).await;
        assert_eq!(db.lock().dungeon_clears(hero.id).unwrap(), [(LOK, 1)]);
        assert!(hero.struck > 0 && hero.suffered > 0, "{hero:?}");
    }
    assert!(c.healed > 0, "the Priest healed nobody");
    drop(party);
    server.await.unwrap();
}
