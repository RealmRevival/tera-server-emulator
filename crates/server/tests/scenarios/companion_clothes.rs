// SPDX-License-Identifier: AGPL-3.0-only
//! Clothes of partners.
use super::*;
use tera_database::Container;

/// Two pieces for the partner, one for another kind of partner, and a pet's collar.
const DRESS: u32 = 209_907;
const GOWN: u32 = 209_908;
const ARMOUR: u32 = 209_925;
const SWORD: u32 = 30_000;
/// The companions of Alice: a partner, a pet and a partner that stays for five minutes.
const PARTNER: u64 = 1;
const PET: u64 = 2;
const GUEST: u64 = 3;
const STAY: i64 = 300;

/// Alice holds the clothes in the bag slots 0 to 3; the gown and the armour are bound.
fn setup() -> Setup {
    let cloth = |id: u32, style: i32| {
        format!(
            r#"{{"TemplateId":{id},"Category":"style_partner",
                "CombatItemType":"EQUIP_STYLE_PARTNER","CompanionStyle":{style}}}"#
        )
    };
    let soon = tera_database::computer_time() + STAY;
    Setup::new()
        .file(
            "item_metadata.json",
            r#"{"equipment":{},"cooldowns":{},"categories":{"209907":"style_partner",
                "209908":"style_partner","209925":"style_partner","30000":"dual"},
                "max_stacks":{"209907":1,"209908":1,"209925":1},
                "bound_when_worn":[209907,209908,209925]}"#,
        )
        .file(
            "item_use.json",
            format!(
                "[{},{},{}]",
                cloth(DRESS, 800_532),
                cloth(GOWN, 800_532),
                cloth(ARMOUR, 800_610)
            ),
        )
        .file(
            "companions.json",
            r#"{"Storage":10,"Templates":[
                {"Id":84,"Partner":false,"Npc":{"HuntingZoneId":1023,"TemplateId":84000},"MaxEnergy":100,"Name":"Luna"},
                {"Id":1001,"Partner":true,"Npc":{"HuntingZoneId":1023,"TemplateId":85000},"MaxEnergy":300,"Name":"Rumi","Styles":[800532]}]}"#,
        )
        .file(
            "npcs.tsv",
            "header\n\
             1023\t84000\t840\t1\t10\t1\t0\tLuna\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t60\t110\t[]\n\
             1023\t85000\t850\t1\t10\t1\t0\tRumi\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t180\t280\t[]\n",
        )
        .bag(1, &[(100, DRESS, 0, 1), (101, GOWN, 1, 1), (102, ARMOUR, 2, 1), (103, SWORD, 3, 1)])
        .sql(&format!(
            "UPDATE inventory_items SET soulbound=1 WHERE db_id IN (101,102);
             INSERT INTO owned_companions(id,character_id,template,energy,expires_at) VALUES
             ({PARTNER},1,1001,300,0),({PET},1,84,100,0),({GUEST},1,1001,300,{soon});"
        ))
}

fn put_on(slot: u32) -> C_EQUIP_SERVANT_ITEM {
    C_EQUIP_SERVANT_ITEM {
        GameId: player_game_id(1),
        Slot: slot,
        ..Default::default()
    }
}

fn take_off(companion: u64) -> C_UNEQUIP_SERVANT_ITEM {
    C_UNEQUIP_SERVANT_ITEM {
        CompanionId: companion,
        ..Default::default()
    }
}

fn contract(id: u64, slot: i32) -> C_REQUEST_CONTRACT {
    let mut data = id.to_le_bytes().to_vec();
    for field in [0, slot, 0, 0x5EED] {
        data.extend(i32::to_le_bytes(field));
    }
    C_REQUEST_CONTRACT {
        Type: 32,
        Data: data,
        ..Default::default()
    }
}

/// Calls a companion, in exchange for the one that is out.
async fn call(client: &mut TestClient, companion: u64) -> S_REQUEST_SPAWN_SERVANT {
    let kind = if companion == PET { 84 } else { 1001 };
    let request = C_REQUEST_SPAWN_SERVANT {
        ServantId: kind,
        CompanionId: companion,
    };
    let mut frames = all::<S_REQUEST_SPAWN_SERVANT>(&ask(client, request).await);
    frames.pop().expect("a companion")
}

/// What the list says a companion wears: kind and instance.
async fn worn(client: &mut TestClient, companion: u64) -> (i32, u64) {
    let request = C_REQUEST_SERVANT_INFO_LIST {
        GameId: player_game_id(1),
        Mode: 1,
    };
    let list = all::<S_REQUEST_SERVANT_INFO_LIST>(&ask(client, request).await).remove(0);
    let mut all = list.Servants.into_iter();
    let entry = all.find(|entry| entry.CompanionId == companion).unwrap();
    (entry.StyleItem, entry.StyleItemId)
}

fn slots(db: &Database) -> Vec<(u32, i64)> {
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    bag.iter()
        .map(|item| (item.position.slot, item.db_id))
        .collect()
}

#[tokio::test]
async fn a_partner_is_dressed_and_everybody_sees_it() {
    let world = setup().host(3).await;
    let db = world.db.clone();
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    // Somebody has to be there, and it has to be made for it.
    let frames = ask(&mut alice, put_on(1)).await;
    assert!(says(&frames, "SMT_CANNOT_EQUIP_PARTNER_STYLE_DESPAWN"));
    call(&mut alice, PET).await;
    let frames = ask(&mut alice, put_on(1)).await;
    assert!(says(&frames, "SMT_CANNOT_EQUIP_PARTNER_STYLE_DESPAWN"));
    let out = call(&mut alice, PARTNER).await;
    assert_eq!(out.StyleItem, 0);
    let frames = ask(&mut alice, put_on(2)).await;
    assert!(says(&frames, "SMT_CANNOT_EQUIP_PARTNER_STYLE_MISMATCH"));
    // A sword, an empty slot, a slot nobody has and somebody else's partner do nothing.
    for slot in [3, 60, u32::MAX] {
        assert!(all::<S_EQUIP_SERVANT_ITEM>(&ask(&mut alice, put_on(slot)).await).is_empty());
    }

    let frames = ask(&mut alice, put_on(1)).await;
    let news = all::<S_EQUIP_SERVANT_ITEM>(&frames).remove(0);
    let expected = S_EQUIP_SERVANT_ITEM {
        Success: true,
        GameId: out.GameId,
        Item: GOWN as i32,
        DbId: 101,
    };
    assert_eq!(news, expected);
    assert!(!all::<S_ITEMLIST>(&frames).is_empty());
    assert_eq!(boris.receive_next::<S_EQUIP_SERVANT_ITEM>().await, expected);
    let foreign = ask(&mut boris, take_off(PARTNER)).await;
    assert!(all::<S_UNEQUIP_SERVANT_ITEM>(&foreign).is_empty());
    assert_eq!(worn(&mut alice, PARTNER).await, (GOWN as i32, 101));
    assert_eq!(slots(&db), [(0, 100), (2, 102), (3, 103)]);

    // Who comes later sees it as well, and so does whoever logs in again.
    drop(boris);
    let mut boris = companions::relog(&db, world.address, "second", 2).await;
    let seen = boris.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
    assert_eq!((seen.GameId, seen.StyleItem), (out.GameId, GOWN as i32));

    // Nobody lets go of a dressed partner.
    call(&mut alice, PET).await;
    let farewell = C_DELETE_SERVANT {
        CompanionId: PARTNER,
    };
    let frames = ask(&mut alice, farewell).await;
    assert!(says(&frames, "SMT_CANNOT_SERVANT_DELETE_EQUIPSTYLE"));
    // It can be undressed while it is away. A second click does nothing.
    let frames = ask(&mut alice, take_off(PARTNER)).await;
    let news = all::<S_UNEQUIP_SERVANT_ITEM>(&frames).remove(0);
    assert_eq!((news.GameId, news.CompanionId), (0, PARTNER));
    assert!(ask(&mut alice, take_off(PARTNER)).await.is_empty());
    assert_eq!(slots(&db), [(0, 100), (1, 101), (2, 102), (3, 103)]);
    let out = call(&mut alice, PARTNER).await;
    assert_eq!(out.StyleItem, 0);
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn new_clothes_ask_before_they_bind() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let frames = ask(&mut alice, contract(100, 0)).await;
    assert!(says(&frames, "SMT_CANNOT_EQUIP_PARTNER_STYLE_DESPAWN"));
    call(&mut alice, PARTNER).await;
    assert!(says(
        &ask(&mut alice, put_on(0)).await,
        "SMT_CANT_UNBIND_NOT_BOUND"
    ));
    let question = |frames: Vec<Vec<u8>>| all::<S_REQUEST_CONTRACT>(&frames).remove(0).Id;
    let yes = |id| C_BIND_ITEM_EXECUTE { ContractId: id };

    // The partner that was asked about has to be there still.
    let id = question(ask(&mut alice, contract(100, 0)).await);
    call(&mut alice, GUEST).await;
    let frames = ask(&mut alice, yes(id)).await;
    assert!(says(&frames, "SMT_CANNOT_CONTINUE_CONTRACT"));
    assert_eq!(all::<S_CANCEL_CONTRACT>(&frames)[0].Id, id);
    assert!(!db.lock().item(1, 100).unwrap().unwrap().soulbound);

    // An item that has gone meanwhile dresses nobody.
    let id = question(ask(&mut alice, contract(100, 0)).await);
    world
        .sql
        .execute(
            "UPDATE inventory_items SET container=100 WHERE db_id=100",
            [],
        )
        .unwrap();
    let frames = ask(&mut alice, yes(id)).await;
    assert!(says(&frames, "SMT_CANNOT_CONTINUE_CONTRACT"));
    world
        .sql
        .execute("UPDATE inventory_items SET container=0 WHERE db_id=100", [])
        .unwrap();

    let id = question(ask(&mut alice, contract(100, 0)).await);
    let frames = ask(&mut alice, yes(id)).await;
    assert_eq!(all::<S_EQUIP_SERVANT_ITEM>(&frames)[0].DbId, 100);
    assert!(
        ask(&mut alice, yes(id)).await.is_empty(),
        "one answer to a question"
    );
    let item = db.lock().item(1, 100).unwrap().unwrap();
    assert!(item.soulbound && item.position.container == Container::Companion);

    // With a full bag the gown and the dress change places, and nothing comes off.
    for slot in (0..120).filter(|slot| !(1..=3).contains(slot)) {
        let sword =
            "INSERT INTO inventory_items(character_id,item_id,container,slot) VALUES (1,?1,0,?2)";
        world.sql.execute(sword, [SWORD, slot]).unwrap();
    }
    assert!(says(
        &ask(&mut alice, take_off(GUEST)).await,
        "SMT_INVEN_FULL"
    ));
    let frames = ask(&mut alice, put_on(1)).await;
    assert_eq!(all::<S_EQUIP_SERVANT_ITEM>(&frames)[0].DbId, 101);
    assert!(slots(&db).contains(&(1, 100)));

    // The guest leaves after its time, and what it wore comes by mail.
    tokio::time::sleep(Duration::from_secs(STAY as u64 + 1)).await;
    let frames = alice.frames_so_far().await;
    assert!(!all::<S_REQUEST_DESPAWN_SERVANT>(&frames).is_empty());
    let mail = db.lock().items(1, Container::Mail).unwrap();
    assert_eq!(
        mail.iter().map(|item| item.db_id).collect::<Vec<_>>(),
        [101]
    );
    drop(alice);
    world.end().await;
}
