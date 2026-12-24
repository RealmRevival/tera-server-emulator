// SPDX-License-Identifier: AGPL-3.0-only
//! Promotion, evolution, combination and teaching of companions, and items that give experience.
use super::*;
use tera_database::Companion;

const CORE: u32 = 206_912;
const GIFT_VOUCHER: u32 = 206_911;
const CANDY: u32 = 206_915;
const RELIC: u32 = 70_000;
const ROOM: u32 = 206_913;
const SWORD: u32 = 30_000;
const PRICE: i64 = 20_000_000;
const RICH: i64 = 10_000_000_000;

/// The companions of Alice: two partners, two pets, a partner that cannot learn, one that stays
/// for an hour, and a pet of Boris.
const MAIN: u64 = 1;
const MATERIAL: u64 = 2;
const LUNA: u64 = 3;
const TOM: u64 = 4;
const DOPEY: u64 = 5;
const GUEST: u64 = 6;
const FOREIGN: u64 = 7;

fn setup() -> Setup {
    let kind = |id: i32, partner: bool, most: i32| {
        let (npc, energy) = if partner {
            (85_000, 300)
        } else {
            (84_000, 100)
        };
        format!(
            r#"{{"Id":{id},"Partner":{partner},"Npc":{{"HuntingZoneId":1023,"TemplateId":{npc}}},
                "MaxEnergy":{energy},"MaxLevel":{most},"Grade":1,"Name":"N{id}"}}"#
        )
    };
    let partners = (1001..=1018).filter(|id| !(1004..=1006).contains(id));
    let mut kinds: Vec<_> = partners.map(|id| kind(id, true, 10)).collect();
    kinds.push(kind(1020, true, 1));
    kinds.extend((600..=611).chain([80, 84]).map(|id| kind(id, false, 10)));
    let prices: Vec<Vec<i64>> = (0..9)
        .map(|main| {
            (0..10)
                .map(|sub| PRICE + main * 2_000_000 + sub * 1_000_000)
                .collect()
        })
        .collect();
    let ability = |id: i32, category: i32, deletable: bool, becomes: i32| {
        format!(
            r#"{{"Id":{id},"Work":3,"Switch":true,"Kind":1,"Category":{category},
                "Deletable":{deletable},"Transfer":{{"Ability":{becomes},"Price":10000000}}}}"#
        )
    };
    let companions = format!(
        r#"{{"Storage":10,"Templates":[{}],
            "Abilities":[{},{},{},{},{{"Id":21,"Work":2,"Switch":false,"Kind":0,"Category":2}}],
            "Levels":[1633,1936,2333,2865,3604,4669,6290,8931,13676],
            "Growth":{{"MostPlaces":100,"MostFellowship":50,"CombiningPrice":{PRICE},
                "Evolution":{{"Level":10,"Price":{PRICE},"Materials":[{CORE}]}},
                "PromotionPrices":{prices:?},"GiftVoucher":{GIFT_VOUCHER},
                "Experience":{{"{CANDY}":8767,"{RELIC}":500}}}}}}"#,
        kinds.join(","),
        ability(31, 3, false, 32),
        ability(32, 3, true, 32),
        ability(41, 4, false, 42),
        ability(42, 4, true, 42),
    );
    let soon = tera_database::computer_time() + 3_600;
    Setup::new()
        .file(
            "item_metadata.json",
            format!(
                r#"{{"equipment":{{}},"cooldowns":{{}},"categories":{{"{SWORD}":"dual"}},
                    "max_stacks":{{"{CORE}":1000,"{GIFT_VOUCHER}":1000,"{CANDY}":1000,"{ROOM}":1000}}}}"#
            ),
        )
        .file(
            "item_use.json",
            format!(
                r#"[{{"TemplateId":{ROOM},"Category":"service",
                    "CombatItemType":"INC_SERVANTINVEN_SLOT","CompanionPlaces":5}}]"#
            ),
        )
        .file("companions.json", companions)
        .file(
            "npcs.tsv",
            "header\n\
             1023\t84000\t840\t1\t10\t1\t0\tLuna\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t60\t110\t[]\n\
             1023\t85000\t850\t1\t10\t1\t0\tRumi\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t180\t280\t[]\n",
        )
        .bag(
            1,
            &[
                (100, CORE, 0, 200),
                (101, GIFT_VOUCHER, 1, 2),
                (102, CANDY, 2, 5),
                (103, RELIC, 3, 1),
                (104, ROOM, 4, 20),
                (105, SWORD, 5, 1),
            ],
        )
        .sql(&format!(
            "UPDATE characters SET money={RICH};
             INSERT INTO owned_companions(id,character_id,template,energy,level,expires_at) VALUES
             ({MAIN},1,1001,300,1,0),({MATERIAL},1,1007,300,3,0),({LUNA},1,84,100,10,0),
             ({TOM},1,80,100,10,0),({DOPEY},1,1020,300,1,0),({GUEST},1,1008,300,1,{soon}),
             ({FOREIGN},2,84,100,10,0);"
        ))
}

fn known(db: &Database, id: u64) -> Option<Companion> {
    let all = db.lock().companions(1, 0).unwrap();
    all.into_iter().find(|one| one.id == id as i64)
}

fn money(db: &Database) -> i64 {
    db.lock().money(1).unwrap()
}

fn amount(db: &Database, item: u32) -> u32 {
    let held = bag(db, 1).into_iter().filter(|held| held.0 == item);
    held.map(|held| held.1).sum()
}

fn promotion(material: u64, companion: u64) -> C_REQUEST_SERVANT_LEVEL_UP {
    C_REQUEST_SERVANT_LEVEL_UP {
        MaterialId: material,
        CompanionId: companion,
    }
}

async fn call(client: &mut TestClient, kind: i32, companion: u64) {
    let request = C_REQUEST_SPAWN_SERVANT {
        ServantId: kind,
        CompanionId: companion,
    };
    ask(client, request).await;
}

#[tokio::test]
async fn a_partner_is_promoted_with_another_one() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let count = |db: &Database| db.lock().companions(1, 0).unwrap().len();

    // Pets, the same one twice, foreign ones, guests, and one that is at its highest level.
    for (material, main) in [
        (LUNA, MAIN),
        (MATERIAL, LUNA),
        (MAIN, MAIN),
        (FOREIGN, MAIN),
        (GUEST, MAIN),
        (MATERIAL, GUEST),
        (MATERIAL, DOPEY),
    ] {
        let frames = ask(&mut alice, promotion(material, main)).await;
        let answer = all::<S_REQUEST_SERVANT_LEVEL_UP>(&frames).remove(0);
        assert_ne!(answer.Error, 0, "{material} for {main}");
    }
    call(&mut alice, 1007, MATERIAL).await;
    let frames = ask(&mut alice, promotion(MATERIAL, MAIN)).await;
    assert!(says(
        &frames,
        "SMT_CANNOT_PARTNER_LEVELUP_SELECT_PARTNER_SPAWNED"
    ));
    // The one that grows may be out.
    call(&mut alice, 1001, MAIN).await;
    world
        .sql
        .execute("UPDATE characters SET money=1000", [])
        .unwrap();
    let frames = ask(&mut alice, promotion(MATERIAL, MAIN)).await;
    assert!(says(&frames, "SMT_CANNOT_PARTNER_LEVELUP_LOW_MONEY"));
    assert_eq!((count(&db), money(&db)), (6, 1000));

    // Two clicks at once use up one partner, and pay once: level 1 with one of level 3.
    world
        .sql
        .execute("UPDATE characters SET money=?1", [RICH])
        .unwrap();
    alice.send(promotion(MATERIAL, MAIN)).await;
    let frames = ask(&mut alice, promotion(MATERIAL, MAIN)).await;
    let answers = all::<S_REQUEST_SERVANT_LEVEL_UP>(&frames);
    assert_eq!(answers.iter().filter(|answer| answer.Error == 0).count(), 1);
    let done = &answers[0];
    assert_eq!((done.Level, done.OldFellowship), (2, 1));
    assert!(
        (4..=6).contains(&done.Fellowship),
        "3 to 5 more: {}",
        done.Fellowship
    );
    assert_eq!(money(&db), RICH - PRICE - 2_000_000);
    let main = known(&db, MAIN).unwrap();
    assert_eq!((main.level, main.fellowship), (2, done.Fellowship));
    assert_eq!((known(&db, MATERIAL), count(&db)), (None, 5));
    // Whoever comes later sees what it is now.
    ask(&mut alice, C_REQUEST_DESPAWN_SERVANT::default()).await;
    let request = C_REQUEST_SPAWN_SERVANT {
        ServantId: 1001,
        CompanionId: MAIN,
    };
    let out = all::<S_REQUEST_SPAWN_SERVANT>(&ask(&mut alice, request).await).remove(0);
    assert_eq!((out.Level, out.Fellowship), (2, done.Fellowship));
    drop(alice);
    world.end().await;
}

/// Evolution fails about three times out of four; whatever comes, everything adds up.
#[tokio::test]
async fn a_pet_evolves_or_loses_a_level() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let evolve = |id| C_REQUEST_SERVANT_EVOLUTION { CompanionId: id };
    call(&mut alice, 84, LUNA).await;
    let frames = ask(&mut alice, evolve(LUNA)).await;
    assert!(says(&frames, "SMT_CANNOT_PET_EVOLUTION_SPAWNED"));
    ask(&mut alice, C_REQUEST_DESPAWN_SERVANT::default()).await;
    let (mut tries, mut lost) = (0, 0);
    let born = loop {
        tries += 1;
        assert!(tries < 150, "never a partner");
        let frames = ask(&mut alice, evolve(LUNA)).await;
        let news = all::<S_REGISTER_SERVANT_RESULT>(&frames);
        assert_eq!(all::<S_REQUEST_SERVANT_EVOLUTION>(&frames).len(), 1);
        assert_eq!(amount(&db, CORE), 200 - tries);
        assert_eq!(money(&db), RICH - PRICE * i64::from(tries));
        if let Some(news) = news.first() {
            break news.clone();
        }
        lost += 1;
        assert!(says(&frames, "SMT_PET_EVOLUTION_FAIL"));
        assert_eq!(known(&db, LUNA).unwrap().level, 9);
        // At level 9 nothing happens and nothing is paid.
        let frames = ask(&mut alice, evolve(LUNA)).await;
        assert!(all::<S_REGISTER_SERVANT_RESULT>(&frames).is_empty());
        assert_eq!(amount(&db, CORE), 200 - tries);
        world
            .sql
            .execute("UPDATE owned_companions SET level=10 WHERE id=3", [])
            .unwrap();
    };
    assert_eq!(lost, tries - 1);
    assert_eq!((born.Type, born.Origin), (1, 2));
    assert_eq!(known(&db, LUNA), None);
    let partner = known(&db, born.CompanionId).unwrap();
    let gifts = partner.gifts.unwrap();
    assert!(gifts.len() == 1 && tera_assets::companion_gifts(partner.template).contains(&gifts[0]));
    assert_eq!(db.lock().companions(1, 0).unwrap().len(), 6);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn two_pets_become_one_companion() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let combine = |one, other| C_REQUEST_SERVANT_COMPOSE {
        CompanionId: one,
        OtherId: other,
    };
    let frames = ask(&mut alice, combine(LUNA, MAIN)).await;
    assert!(says(&frames, "SMT_CANNOT_PET_MIX_SELECT_PARTNER"));
    for (one, other) in [(LUNA, LUNA), (LUNA, FOREIGN)] {
        assert!(ask(&mut alice, combine(one, other)).await.is_empty());
    }
    assert_eq!(money(&db), RICH);
    // At level 10 with level 10 it is a partner nearly always; both are gone at any rate.
    alice.send(combine(LUNA, TOM)).await;
    let frames = ask(&mut alice, combine(TOM, LUNA)).await;
    let born = all::<S_REGISTER_SERVANT_RESULT>(&frames);
    assert_eq!((born.len(), born[0].Origin), (1, 1));
    assert_eq!((known(&db, LUNA), known(&db, TOM)), (None, None));
    assert!(known(&db, born[0].CompanionId).is_some());
    assert_eq!(db.lock().companions(1, 0).unwrap().len(), 5);
    assert_eq!(money(&db), RICH - PRICE);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn abilities_move_to_a_partner_and_can_be_forgotten() {
    let world = setup()
        // Luna loots, Tom loots gold, and the partner knows nothing yet.
        .sql(
            "INSERT INTO companion_abilities VALUES (1,''),(3,'31,21'),(4,'41,31');
             INSERT INTO companion_switches VALUES (3,31);",
        )
        .host(1)
        .await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let teach = |abilities: &[i32], pupil, source| C_REQUEST_ABILITY_TRANSFER {
        Abilities: abilities.iter().map(|&id| AbilityId { Id: id }).collect(),
        CompanionId: pupil,
        SourceId: source,
    };
    let abilities = |db: &Database, id| known(db, id).unwrap().abilities.unwrap();
    for (request, refusal) in [
        (
            teach(&[21], MAIN, LUNA),
            "SMT_CANNOT_TRANSFER_ABILITY_DISABLE",
        ),
        (teach(&[31], DOPEY, LUNA), "SMT_CANNOT_TRANSFER_ABILITY"),
        (teach(&[31], TOM, LUNA), "SMT_CANNOT_TRANSFER_ABILITY"),
    ] {
        let frames = ask(&mut alice, request).await;
        assert!(says(&frames, refusal), "{refusal}");
        assert!(!all::<S_REQUEST_ABILITY_TRANSFER>(&frames)[0].Success);
    }
    // Not one it has not, nor the same one twice, nor none at all.
    for list in [&[41][..], &[31, 31], &[]] {
        let frames = ask(&mut alice, teach(list, MAIN, LUNA)).await;
        assert!(!all::<S_REQUEST_ABILITY_TRANSFER>(&frames)[0].Success);
    }
    assert_eq!((money(&db), abilities(&db, LUNA)), (RICH, vec![31, 21]));

    let frames = ask(&mut alice, teach(&[31], MAIN, LUNA)).await;
    assert!(all::<S_REQUEST_ABILITY_TRANSFER>(&frames)[0].Success);
    assert!(says(&frames, "SMT_TRANSFER_ABILITY_COMPLETE"));
    assert_eq!(abilities(&db, MAIN), [32]);
    assert_eq!(abilities(&db, LUNA), [21]);
    assert!(known(&db, LUNA).unwrap().switches.is_empty());
    assert_eq!(money(&db), RICH - 10_000_000);
    // It loots already. The other one fits, and one refusal moves neither.
    let frames = ask(&mut alice, teach(&[41, 31], MAIN, TOM)).await;
    assert!(says(&frames, "SMT_CANNOT_TRANSFER_ABILITY_SAME_CATEGORY"));
    assert_eq!(
        (abilities(&db, MAIN), abilities(&db, TOM)),
        (vec![32], vec![41, 31])
    );
    ask(&mut alice, teach(&[41], MAIN, TOM)).await;
    assert_eq!(
        (abilities(&db, MAIN), abilities(&db, TOM)),
        (vec![32, 42], vec![31])
    );

    // What it was taught it can forget; what a companion came with stays.
    let forget = |id, ability| C_DELETE_SERVANT_ABILITY {
        CompanionId: id,
        Ability: ability,
    };
    assert!(ask(&mut alice, forget(TOM, 31)).await.is_empty());
    assert!(ask(&mut alice, forget(LUNA, 32)).await.is_empty());
    let frames = ask(&mut alice, forget(MAIN, 32)).await;
    let list = all::<S_REQUEST_SERVANT_INFO_LIST>(&frames).remove(0);
    let main = list
        .Servants
        .iter()
        .find(|one| one.CompanionId == MAIN)
        .unwrap();
    assert_eq!(
        main.Abilities.iter().map(|one| one.Id).collect::<Vec<_>>(),
        [42]
    );
    call(&mut alice, 1001, MAIN).await;
    let frames = ask(&mut alice, forget(MAIN, 42)).await;
    assert!(says(&frames, "SMT_CANNOT_DELETE_ABILITY_SPAWNED"));
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_voucher_draws_another_gift() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let request = C_REQUEST_SERVANT_INFO_LIST {
        GameId: player_game_id(1),
        Mode: 1,
    };
    let list = all::<S_REQUEST_SERVANT_INFO_LIST>(&ask(&mut alice, request).await).remove(0);
    let gift = |list: &S_REQUEST_SERVANT_INFO_LIST, id| {
        let mut all = list.Servants.iter();
        let one = all.find(|one| one.CompanionId == id).unwrap();
        assert_eq!(one.Gifts.len(), 3);
        (one.Gifts[0].Id, one.Gifts[0].Changeable)
    };
    assert_eq!(gift(&list, LUNA), (0, false));
    let (mut now, changeable) = gift(&list, MAIN);
    assert!(changeable && tera_assets::companion_gifts(1001).contains(&now));
    assert_eq!(known(&db, MAIN).unwrap().gifts, Some(vec![now]), "it stays");
    let change = |id, gift| C_CHANGE_SERVANT_CONDITIONAL_SKILL {
        CompanionId: id,
        Gift: gift,
    };
    // Not one it does not have, and not of a pet.
    assert!(ask(&mut alice, change(MAIN, 999)).await.is_empty());
    assert!(ask(&mut alice, change(LUNA, 0)).await.is_empty());
    for left in [1, 0] {
        let frames = ask(&mut alice, change(MAIN, now)).await;
        let news = all::<S_CHANGE_SERVANT_CONDITIONAL_SKILL>(&frames).remove(0);
        assert!(news.Gift != now && news.CompanionId == MAIN);
        now = news.Gift;
        assert_eq!(known(&db, MAIN).unwrap().gifts, Some(vec![now]));
        assert_eq!(amount(&db, GIFT_VOUCHER), left);
    }
    let frames = ask(&mut alice, change(MAIN, now)).await;
    assert!(says(&frames, "SMT_CANNOT_CONDITIONALSKILL_CHANGE_NO_ITEM"));
    drop(alice);
    world.end().await;
}

fn window(pet: u64) -> C_REQUEST_CONTRACT {
    C_REQUEST_CONTRACT {
        Type: 99,
        Data: pet.to_le_bytes().to_vec(),
        ..Default::default()
    }
}

#[tokio::test]
async fn items_in_the_window_give_a_pet_experience() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    world
        .sql
        .execute("UPDATE owned_companions SET level=1 WHERE id=3", [])
        .unwrap();
    let mut alice = world.alice().await;
    let frames = ask(&mut alice, window(TOM)).await;
    assert!(says(&frames, "SMT_PET_LEVELUP_MAX_LEVEL"));
    let frames = ask(&mut alice, window(MAIN)).await;
    assert!(says(&frames, "SMT_CANNOT_PET_LEVELUP_SELECT_PARTNER"));
    let frames = ask(&mut alice, window(LUNA)).await;
    let id = all::<S_REQUEST_CONTRACT>(&frames)[0].Id;
    let add = |item: u32, slot, amount| C_PET_LEVEL_UP_ITEM_ADD_TO_LIST {
        GameId: player_game_id(1),
        ContractId: id,
        Item: item as i32,
        Amount: amount,
        Slot: slot,
        ..Default::default()
    };
    let update =
        |frames: Vec<Vec<u8>>| all::<S_CONTRACT_PET_LEVEL_UP_ITEM_LIST_UPDATE>(&frames).remove(0);
    let frames = ask(&mut alice, add(SWORD, 5, 1)).await;
    assert!(says(&frames, "SMT_CANNOT_PET_LEVELUP_SELECT_ITEM"));
    // One candy is exactly the first four levels: 1633, 1936, 2333 and 2865.
    let shown = update(ask(&mut alice, add(CANDY, 2, 1)).await);
    assert_eq!(
        (shown.OldLevel, shown.Level, shown.Gained, shown.Exp),
        (1, 5, 8_767, 0)
    );
    let shown = update(ask(&mut alice, add(RELIC, 3, 1)).await);
    assert_eq!((shown.Items.len(), shown.Level, shown.Exp), (2, 5, 500));
    // Never more than there are, and less again.
    let shown = update(ask(&mut alice, add(CANDY, 2, 100)).await);
    assert_eq!(shown.Items[0].Amount, 5);
    let less = C_PET_LEVEL_UP_ITEM_REMOVE_FROM_LIST {
        GameId: player_game_id(1),
        ContractId: id,
        Item: CANDY as i32,
        Amount: 4,
        DbId: 102,
    };
    assert_eq!(update(ask(&mut alice, less).await).Items[0].Amount, 1);
    assert_eq!(
        (amount(&db, CANDY), known(&db, LUNA).unwrap().level),
        (5, 1)
    );

    let agree = |contract| C_REQUEST_PET_CONSUME_EXP_ITEM {
        GameId: player_game_id(1),
        ContractId: contract,
    };
    alice.send(agree(id)).await;
    let frames = ask(&mut alice, agree(id)).await;
    let grew = all::<S_REQUEST_PET_CONSUME_EXP_ITEM>(&frames);
    assert_eq!(grew.len(), 1, "one answer to two clicks");
    assert_eq!(
        (grew[0].Level, grew[0].Gained, grew[0].Exp),
        (5, 9_267, 500)
    );
    assert_eq!(all::<S_CANCEL_CONTRACT>(&frames)[0].Id, id);
    assert_eq!((amount(&db, CANDY), amount(&db, RELIC)), (4, 0));
    let luna = known(&db, LUNA).unwrap();
    assert_eq!((luna.level, luna.exp), (5, 500));

    // What left the bag meanwhile gives nothing, and the rest stays.
    let frames = ask(&mut alice, window(LUNA)).await;
    let id = all::<S_REQUEST_CONTRACT>(&frames)[0].Id;
    let again = C_PET_LEVEL_UP_ITEM_ADD_TO_LIST {
        ContractId: id,
        ..add(CANDY, 2, 4)
    };
    ask(&mut alice, again).await;
    world
        .sql
        .execute("UPDATE inventory_items SET amount=3 WHERE db_id=102", [])
        .unwrap();
    let frames = ask(&mut alice, agree(id)).await;
    assert!(says(&frames, "SMT_PET_LEVELUP_NOT_EXIST_ITEM"));
    assert_eq!(
        (amount(&db, CANDY), known(&db, LUNA).unwrap().exp),
        (3, 500)
    );
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn an_item_makes_room_for_more_companions_up_to_the_limit() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let expand = || C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: ROOM,
        ..Default::default()
    };
    let frames = ask(&mut alice, expand()).await;
    assert_eq!(
        all::<S_INCREASE_SERVANT_STORAGE_COUNT>(&frames)[0].Storage,
        15
    );
    assert_eq!(all::<S_REQUEST_SERVANT_INFO_LIST>(&frames)[0].Storage, 15);
    for _ in 0..17 {
        ask(&mut alice, expand()).await;
    }
    assert_eq!(amount(&db, ROOM), 2);
    let frames = ask(&mut alice, expand()).await;
    assert!(says(&frames, "SMT_CANNOT_INCREASE_SERVANT_STORAGE_SIZE"));
    assert_eq!(amount(&db, ROOM), 2);
    assert_eq!(db.lock().companion_places(1).unwrap(), 90);
    drop(alice);
    world.end().await;
}
