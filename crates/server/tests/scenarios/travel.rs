// SPDX-License-Identifier: AGPL-3.0-only
//! Teleport scrolls, the Village Atlas, "Unstuck" and the journeys of NPCs.

use super::*;
use tera_database::Container;

const SCROLL: u32 = 143;
const HAVEN_SCROLL: u32 = 160;
/// Village Atlas (15 Days).
const ATLAS: u32 = 5250;
/// A scroll whose `requiredUserStatus` leaves fights out.
const PEACE_SCROLL: u32 = 201_025;
/// A buff that ends with the fight.
const UNWAVERING: u32 = 201_809;
/// Velika.
const TOWN: [f32; 3] = [-2496.0, 9380.0, 2765.0];

/// Alice with two Velika scrolls (item instance 100), a Safe Haven scroll and an atlas.
fn bag(path: &Path) -> Database {
    let db = empty_inventory_fixture(path);
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id, character_id, item_id, container, slot, amount)
             VALUES (100, 1, 143, 0, 0, 2), (101, 1, 160, 0, 1, 1),
                    (102, 1, 5250, 0, 2, 1),
                    (103, 1, 201025, 0, 3, 1);",
        )
        .unwrap();
    db
}

fn scrolls(temp: &tempfile::TempDir) -> Arc<RuntimeCatalog> {
    std::fs::write(
        temp.path().join("item_use.json"),
        r#"[{"TemplateId":143,"Name":"","Category":"magical","CombatItemType":"DISPOSAL",
             "LinkSkillId":60130111,"Recall":{"CastMs":400,"Target":{"Place":
             {"Continent":7005,"Xyz":[-2496.0,9380.0,2765.0],"Region":63001}}}},
            {"TemplateId":5250,"Name":"","Category":"magical",
             "CombatItemType":"TELEPORT_TO_VILLAGE","LinkSkillId":60130134,
             "Recall":{"CastMs":400,"Target":"Chosen"}},
            {"TemplateId":201025,"Name":"","Category":"magical","CombatItemType":"DISPOSAL",
             "LinkSkillId":60130111,"Recall":{"CastMs":400,"PeaceOnly":true,"Target":{"Place":
             {"Continent":7005,"Xyz":[-2496.0,9380.0,2765.0],"Region":63001}}}},
            {"TemplateId":160,"Name":"","Category":"magical","CombatItemType":"DISPOSAL",
             "LinkSkillId":60130100,"Recall":{"CastMs":400,"Target":"Haven"}}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("pegasus_routes.json"),
        r#"[{"DestinationRegionId":63001,"PegasusId":1,"PathId":9,"ContinentId":7005},
            {"DestinationRegionId":105,"PegasusId":2000,"PathId":2000,"ContinentId":5}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{"143":30}}"#,
    )
    .unwrap();
    // A strike that starts a fight, and an abnormality that hurts all the time and kills.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
             "DamageMultiplier":1000.0,"StageDurationsMs":[100]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":70005,"DurationMs":1000,"HpOnEnd":{"Method":2,"Value":-10000000},
             "Ticks":[{"Resource":"Hp","IntervalMs":200,"Value":-10,"Percent":false}]},
            {"Id":201809,"DurationMs":60000}]"#,
    )
    .unwrap();
    // The first flights of the Pegasus of Velika: to the Island of Dawn, and to Lumbertown
    // with a change of continents on the way (here from Stepstone Isle).
    std::fs::write(
        temp.path().join("flight_paths.json"),
        r#"[{"Id":1,"Stages":[{"Continent":13,"Heading":16384,"Steps":[
              {"TimeMs":0,"Xyz":[0.0,9000.0,2800.0]},
              {"TimeMs":1500,"Xyz":[93957.0,-89037.0,-4554.0]}]}]},
            {"Id":2,"Stages":[{"Continent":5,"Heading":0,"Steps":[
              {"TimeMs":0,"Xyz":[16260.0,1253.0,-4400.0]},
              {"TimeMs":400,"Xyz":[17260.0,1253.0,-3400.0]}]},
             {"Continent":7001,"Heading":-4008,"Steps":[
              {"TimeMs":0,"Xyz":[85461.0,-12920.0,2977.0]},
              {"TimeMs":400,"Xyz":[88029.0,-5677.0,1072.0]}]}]},
            {"Id":9,"Stages":[{"Continent":5,"Heading":0,"Steps":[
              {"TimeMs":0,"Xyz":[16290.0,1253.0,-4400.0]},
              {"TimeMs":400,"Xyz":[16490.0,1253.0,-4200.0]}]},
             {"Continent":7005,"Heading":22448,"Steps":[
              {"TimeMs":0,"Xyz":[-8000.0,3000.0,3000.0]},
              {"TimeMs":300,"Xyz":[1603.0,3044.0,1746.0]}]}]},
            {"Id":9781,"Dungeon":true,"Stages":[{"Continent":9781,"Heading":0,"Steps":[
              {"TimeMs":0,"Xyz":[0.0,0.0,0.0]},{"TimeMs":100,"Xyz":[1.0,0.0,0.0]}]}]},
            {"Id":2000,"Stages":[{"Continent":5,"Heading":-5,"Steps":[
              {"TimeMs":0,"Xyz":[16290.0,1253.0,-4400.0]},
              {"TimeMs":5000,"Xyz":[17290.0,1253.0,-4400.0]}]}]}]"#,
    )
    .unwrap();
    Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap())
}

async fn ask(client: &mut TestClient, item: u32, kind: i32) -> S_REPLY_RET_VILLAGE_INFO {
    client
        .send(C_REQUEST_RET_VILLAGE_INFO {
            ItemId: item,
            DbId: 100,
            Kind: kind,
            // A forged place: the server only looks at the item.
            Continent: 9827,
            ..Default::default()
        })
        .await;
    client.receive_next().await
}

fn use_item(item: u32) -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item,
        ..Default::default()
    }
}

fn message(name: &str) -> String {
    format!("@{}", tera_protocol::sysmsg::id(name).unwrap())
}

fn amount(db: &Database, item: u32) -> Option<u32> {
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    bag.iter()
        .find(|held| held.template == item)
        .map(|held| held.amount)
}

#[tokio::test]
async fn a_scroll_names_its_town_and_is_used_up_only_by_the_teleport() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let (address, server) = host_test_world(db.clone(), scrolls(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    let reply = ask(&mut alice, SCROLL, 2).await;
    assert_eq!((reply.ItemId, reply.DbId, reply.Kind), (SCROLL, 100, 2));
    assert_eq!((reply.Allowed, reply.Region), (true, 63_001));
    alice
        .send(C_REQUEST_RET_VILLAGE_INFO {
            ItemId: 144,
            ..Default::default()
        })
        .await;
    let refusal = alice.receive::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_NO_ITEM"));

    // Moving breaks the cast off: the player stays and keeps the scroll.
    alice.send(use_item(SCROLL)).await;
    let cast = alice.receive_next::<S_ACTION_STAGE>().await;
    alice
        .send(C_CANCEL_SKILL {
            SkillId: cast.SkillId,
            Type: 2,
        })
        .await;
    alice.receive_next::<S_ACTION_END>().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    ping(&mut alice).await;
    assert_eq!(amount(&db, SCROLL), Some(2));

    // Read to the end it teleports and takes one scroll.
    alice.send(use_item(SCROLL)).await;
    alice.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(amount(&db, SCROLL), Some(2));
    alice.receive_next::<S_ACTION_END>().await;
    assert_eq!(alice.receive::<S_START_COOLTIME_ITEM>().await.Cooldown, 30);
    let topo = alice.receive::<S_LOAD_TOPO>().await;
    assert_eq!((topo.Zone, [topo.X, topo.Y, topo.Z]), (7005, TOWN));
    assert_eq!(amount(&db, SCROLL), Some(1));

    // The cooldown runs on in the other town.
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    alice.receive_next::<S_SPAWN_ME>().await;
    alice.send(use_item(SCROLL)).await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let code = field_u16(&alice.read().await, 2).unwrap();
        assert_ne!(code, opcode::S_ACTION_STAGE);
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
    }
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_scroll_counts_for_the_task_that_asks_for_its_use() {
    let temp = tempfile::tempdir().unwrap();
    let db = bag(&temp.path().join("test.db"));
    let start = tera_database::QuestStart {
        id: 2501,
        step: 21,
        target_count: 1,
    };
    assert!(db.lock().accept_quest(1, start).unwrap());
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":2501,"IsMission":true,"Tasks":[
            {"Id":21,"NextId":22,"Kind":14,"Objectives":[{"ItemId":143,"RequiredCount":1}]},
            {"Id":22,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}]}]"#,
    )
    .unwrap();
    let (address, server) = host_test_world(db.clone(), scrolls(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(use_item(SCROLL)).await;
    alice.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(
        db.lock().quest_journal(1).unwrap()[0].step,
        21,
        "only reading it"
    );
    alice.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!(db.lock().quest_journal(1).unwrap()[0].step, 22);
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let journal = alice.receive_next::<S_QUEST_INFO>().await;
    assert_eq!(journal.Quests[0].Step, 22);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_safe_haven_scroll_leads_to_the_town_of_the_section_but_not_from_there() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let (address, server) = host_test_world(db.clone(), scrolls(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    // A new character stands in the village the scroll would lead to.
    assert!(!ask(&mut alice, HAVEN_SCROLL, 1).await.Allowed);
    alice.send(use_item(HAVEN_SCROLL)).await;
    let refusal = alice.receive::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_TOWN_TELEPORT_CANT_USE"));

    move_to(&mut alice, 16_510.0).await;
    let reply = ask(&mut alice, HAVEN_SCROLL, 1).await;
    assert_eq!((reply.Allowed, reply.Region), (true, 599_002));
    alice.send(use_item(HAVEN_SCROLL)).await;
    let topo = alice.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!((topo.Zone, topo.X), (5, 16_260.0));
    assert_eq!(amount(&db, HAVEN_SCROLL), None);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn the_village_atlas_leads_to_one_choice_per_opening_and_stays_in_the_bag() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let (address, server) = host_test_world(db.clone(), scrolls(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let choice = |region| C_TELEPORT_TO_VILLAGE { Region: region };

    // A choice without an open list is ignored. It used to be read as "unstuck".
    alice.send(choice(60_001)).await;
    ping(&mut alice).await;

    alice.send(use_item(ATLAS)).await;
    let contract = alice.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 54);
    let list = alice.receive::<S_VILLAGE_LIST_TO_TELEPORT>().await;
    let villages: Vec<_> = list
        .Villages
        .iter()
        .map(|village| (village.Region, village.Continent, village.X))
        .collect();
    assert_eq!(
        villages,
        [
            (105, 5, 17_290.0),
            (13_001, 13, 93_957.0),
            (60_001, 7001, 88_029.0),
            (63_001, 7005, 1_603.0)
        ]
    );

    // A place that is not on the list closes it for nothing.
    alice.send(choice(65_001)).await;
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract.Id);
    alice.send(choice(60_001)).await;
    ping(&mut alice).await;

    alice.send(use_item(ATLAS)).await;
    alice.receive_next::<S_VILLAGE_LIST_TO_TELEPORT>().await;
    alice.send(choice(60_001)).await;
    alice.receive::<S_CANCEL_CONTRACT>().await;
    alice.receive::<S_ACTION_STAGE>().await;
    let topo = alice.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!(
        (topo.Zone, [topo.X, topo.Y, topo.Z]),
        (7001, [88_029.0, -5_677.0, 1_072.0])
    );
    assert_eq!(amount(&db, ATLAS), Some(1));
    drop(alice);
    server.await.unwrap();
}

/// Opens "Unstuck" up to the countdown and returns its contract.
async fn count_down(client: &mut TestClient) -> i32 {
    client
        .send(C_REQUEST_CONTRACT {
            Type: 16,
            ..Default::default()
        })
        .await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    client.receive::<S_MAIN_MENU_COMMAND>().await;
    contract.Id
}

/// Strikes at nobody, which starts a fight all the same.
fn strike() -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    }
}

#[tokio::test]
async fn unstuck_needs_its_countdown() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let leave = C_MAIN_MENU_COMMAND_EXEC { Menu: 1, Action: 2 };
    alice.send(leave.clone()).await;
    ping(&mut alice).await;

    // Closing the countdown gives up the journey.
    let contract = count_down(&mut alice).await;
    alice
        .send(C_CANCEL_CONTRACT {
            Type: 16,
            Id: contract,
        })
        .await;
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract);
    alice.send(leave.clone()).await;
    ping(&mut alice).await;

    // Its end is not believed before it is due.
    let contract = count_down(&mut alice).await;
    alice.send(leave.clone()).await;
    ping(&mut alice).await;
    tokio::time::sleep(Duration::from_millis(9_100)).await;
    alice.send(leave).await;
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract);
    let topo = alice.receive::<S_LOAD_TOPO>().await;
    assert_eq!((topo.Zone, topo.X), (5, 16_260.0));
    drop(alice);
    server.abort();
}

#[tokio::test]
async fn a_fight_ends_the_countdown_and_the_village_list() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let (address, server) = host_test_world(db.clone(), scrolls(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let busy = message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT");

    // Unstuck, opened at peace: the first blow closes it.
    let contract = count_down(&mut alice).await;
    alice.send(strike()).await;
    assert_eq!(alice.receive_next::<S_USER_STATUS>().await.Status, 1);
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract);
    tokio::time::sleep(Duration::from_millis(150)).await;
    alice
        .send(C_MAIN_MENU_COMMAND_EXEC { Menu: 1, Action: 2 })
        .await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 16,
            ..Default::default()
        })
        .await;
    let refusal = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_ESCAPE_FAILED_BUSY"));

    // Neither the atlas nor a scroll for peace opens in the fight; an ordinary one can be read.
    alice.send(use_item(ATLAS)).await;
    assert_eq!(alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message, busy);
    alice.send(use_item(PEACE_SCROLL)).await;
    assert_eq!(
        alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        message("SMT_BATTLE_CANT_USE_ITEM_THIS_STATUS")
    );

    // A list opened at peace closes with the first blow, so its choice comes too late.
    tokio::time::sleep(Duration::from_millis(2_300)).await;
    alice.send(use_item(ATLAS)).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    alice.receive::<S_VILLAGE_LIST_TO_TELEPORT>().await;
    alice.send(strike()).await;
    assert_eq!(
        alice.receive_next::<S_CANCEL_CONTRACT>().await.Id,
        contract.Id
    );
    tokio::time::sleep(Duration::from_millis(150)).await;
    alice.send(C_TELEPORT_TO_VILLAGE { Region: 60_001 }).await;
    alice.send(use_item(SCROLL)).await;
    let cast = alice.receive_next::<S_ACTION_STAGE>().await;
    assert_ne!(cast.SkillId & 0x0FFF_FFFF, 60_130_134);
    let topo = alice.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!(topo.Zone, 7005);
    drop(alice);
    server.await.unwrap();
}

/// A world whose villagers stand beside the new character, with the client's names and
/// conditions for the destinations `destinations`.
fn villagers(
    temp: &tempfile::TempDir,
    npcs: &[(u16, u32)],
    destinations: &str,
) -> Arc<RuntimeCatalog> {
    let mut templates =
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n".to_owned();
    let mut spawns = "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n".to_owned();
    for (zone, template) in npcs {
        templates += &format!("{zone}\t{template}\t100\t1\t5000\t1.0\t1\tGuide\n");
        spawns += &format!("5\t{zone}\t{template}\t16290.0\t1253.0\t-4410.0\n");
    }
    std::fs::write(temp.path().join("npcs.tsv"), templates).unwrap();
    std::fs::write(temp.path().join("spawns.tsv"), spawns).unwrap();
    std::fs::write(temp.path().join("teleport_destinations.json"), destinations).unwrap();
    scrolls(temp)
}

/// Contacts the villager and picks the first entry of its menu, which `label` names.
async fn pick(client: &mut TestClient, actor: u64, label: &str) -> S_DIALOG {
    client.send(C_NPC_CONTACT { GameId: actor }).await;
    let menu = client.receive_next::<S_DIALOG>().await;
    assert_eq!(menu.Buttons[0].Text, label);
    client
        .send(C_DIALOG {
            Id: menu.Id,
            Index: 1,
            ..Default::default()
        })
        .await;
    menu
}

#[tokio::test]
async fn an_npc_teleports_for_a_fare_and_offers_what_it_can() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    // 469:5000 has two destinations; nothing tells where the second lies.
    let catalog = villagers(
        &temp,
        &[(469, 5000)],
        r#"[{"Id":46990001,"Continent":7001,"Name":"@rgn:1","Dungeon":false,
             "Conditions":[{"Item":77},{"Gold":60000}]},
            {"Id":46990002,"Continent":7001,"Name":"@rgn:2","Dungeon":true,"Conditions":[]}]"#,
    );
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let money = db.lock().money(1).unwrap();
    let destination = |page: &S_DIALOG, index: usize| C_DIALOG {
        Id: page.Id,
        Index: page.Buttons[index].Index,
        ..Default::default()
    };

    pick(&mut alice, actor, "Teleport").await;
    assert_eq!(alice.receive::<S_NPC_MENU_SELECT>().await.Type, 19);
    let page = alice.receive::<S_DIALOG>().await;
    assert_eq!((page.Type, page.GameId, page.Key1), (5, actor, 5000));
    let buttons: Vec<_> = page
        .Buttons
        .iter()
        .map(|button| (button.Text.as_str(), button.Id, button.Type))
        .collect();
    assert_eq!(
        buttons,
        [("@rgn:1", 46_990_001, 1)],
        "nobody knows where the second lies"
    );

    // Neither the item nor enough money: nothing is taken, and the player stays.
    db.lock().exchange(1, &[], 50_000 - money).unwrap();
    pick(&mut alice, actor, "Teleport").await;
    let page = alice.receive_next::<S_DIALOG>().await;
    alice.send(destination(&page, 0)).await;
    alice.receive::<S_DIALOG_CLOSE>().await;
    let refusal = alice.receive::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_INVEN_NOT_ENOUGH_MONEY"));
    assert_eq!(db.lock().money(1).unwrap(), 50_000);

    db.lock().exchange(1, &[], 20_000).unwrap();
    pick(&mut alice, actor, "Teleport").await;
    let page = alice.receive_next::<S_DIALOG>().await;
    // The client may also answer with the button's ID.
    alice
        .send(C_DIALOG {
            Id: page.Id,
            Index: page.Buttons[0].Id,
            ..Default::default()
        })
        .await;
    alice.receive::<S_DIALOG_CLOSE>().await;
    let topo = alice.receive::<S_LOAD_TOPO>().await;
    assert_eq!(
        (topo.Zone, [topo.X, topo.Y, topo.Z]),
        (7001, [22_598.0, 10_206.0, 6_638.0])
    );
    assert_eq!(db.lock().money(1).unwrap(), 10_000);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn an_npc_teleports_nobody_out_of_a_fight() {
    let temp = tempfile::tempdir().unwrap();
    let db = bag(&temp.path().join("test.db"));
    let catalog = villagers(
        &temp,
        &[(469, 5000)],
        r#"[{"Id":46990001,"Continent":7001,"Name":"@rgn:1","Dungeon":false,"Conditions":[]}]"#,
    );
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    alice.send(strike()).await;
    alice.receive_next::<S_ACTION_END>().await;
    pick(&mut alice, actor, "Teleport").await;
    let page = alice.receive_next::<S_DIALOG>().await;
    let answer = C_DIALOG {
        Id: page.Id,
        Index: 1,
        ..Default::default()
    };
    alice.send(answer).await;
    alice.receive_next::<S_DIALOG_CLOSE>().await;
    let refusal = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_CANNOT_TELEPORT_DURING_BATTLE"));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_camp_is_paid_on_departure_and_its_list_closes_behind_the_player() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let catalog = villagers(&temp, &[(13, 5012)], "[]");
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let money = db.lock().money(1).unwrap();
    let choice = |camp| C_TELEPORT_TO_CAMP { Camp: camp };

    // Walking away closes the list.
    pick(&mut alice, actor, "Travel to a Camp").await;
    assert_eq!(alice.receive::<S_NPC_MENU_SELECT>().await.Type, 23);
    let contract = alice.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 17);
    let list = alice.receive::<S_TELEPORT_TO_CAMP>().await;
    let camps: Vec<_> = list.Camps.iter().map(|camp| (camp.Id, camp.Fee)).collect();
    assert_eq!(
        camps,
        [(13_032, 24_000), (13_033, 24_000), (13_034, 24_000)]
    );
    assert!(!list.Other && list.Camps.iter().all(|camp| camp.Usable));
    alice.receive::<S_DIALOG_CLOSE>().await;
    move_to(&mut alice, 16_700.0).await;
    alice.receive_next::<S_DONE_TEL_CAMP>().await;
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract.Id);
    alice.send(choice(13_032)).await;
    move_to(&mut alice, 16_260.0).await;

    // Too little money leaves the list open for another try.
    db.lock().exchange(1, &[], 1_000 - money).unwrap();
    pick(&mut alice, actor, "Travel to a Camp").await;
    alice.receive_next::<S_TELEPORT_TO_CAMP>().await;
    alice.receive::<S_DIALOG_CLOSE>().await;
    alice.send(choice(13_032)).await;
    let refusal = alice.receive::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_INVEN_NOT_ENOUGH_MONEY"));
    db.lock().exchange(1, &[], 30_000).unwrap();
    alice.send(choice(13_032)).await;
    alice.receive::<S_DONE_TEL_CAMP>().await;
    alice.receive::<S_CANCEL_CONTRACT>().await;
    let topo = alice.receive::<S_LOAD_TOPO>().await;
    assert_eq!((topo.Zone, topo.X, topo.Y), (13, 81_472.0, -80_507.0));
    assert_eq!(db.lock().money(1).unwrap(), 7_000);
    drop(alice);
    server.await.unwrap();
}

async fn load_map(client: &mut TestClient) {
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    client.receive_next::<S_SPAWN_ME>().await;
}

#[tokio::test]
async fn a_pegasus_flies_over_two_maps_and_lands_in_another_town() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let catalog = villagers(&temp, &[(60, 1015)], "[]");
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.receive_next::<S_SPAWN_USER>().await;
    let rider = player_game_id(1);
    let money = db.lock().money(1).unwrap();
    db.lock().exchange(1, &[], 1_500 - money).unwrap();
    let ride = C_RIDE_PEGASUS { Route: 9 };

    // Without the map a ride is ignored.
    alice.send(ride.clone()).await;
    ping(&mut alice).await;
    pick(&mut alice, actor, "Fly by Pegasus").await;
    assert_eq!(alice.receive_next::<S_NPC_MENU_SELECT>().await.Type, 12);
    let map = alice.receive::<S_SHOW_PEGASUS_MAP>().await;
    let route = map.Routes.iter().find(|route| route.Route == 9).unwrap();
    assert_eq!(
        (route.Fee, route.StartRegion, route.DestinationRegion),
        (1_000, 60_001, 63_001)
    );
    alice.receive::<S_DIALOG_CLOSE>().await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 14,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    let contract = alice.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 14);
    alice.send(ride).await;
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract.Id);

    // The rider and those who see it hear of the start and of the time.
    let status = alice.receive_next::<S_USER_STATUS>().await;
    assert_eq!((status.GameId, status.Status), (rider, 3));
    let start = alice.receive::<S_START_PEGASUS>().await;
    assert_eq!((start.GameId, start.Pegasus), (rider, 1));
    let times = |sync: S_SYNC_PEGASUS_TIME| (sync.Path, sync.Stage, sync.ElapsedMs);
    assert_eq!(times(alice.receive().await), (9, 0, 0));
    assert_eq!(boris.receive_next::<S_START_PEGASUS>().await, start);
    assert_eq!(times(boris.receive().await), (9, 0, 0));
    assert_eq!(db.lock().money(1).unwrap(), 500);
    // A location report of the way to the NPC comes too late to stop the flight.
    move_to(&mut alice, 16_260.0).await;

    assert_eq!(times(alice.receive().await), (9, 0, 400));
    assert_eq!(times(alice.receive().await), (9, 2, 0));
    let topo = alice.receive::<S_LOAD_TOPO>().await;
    assert_eq!((topo.Zone, topo.X), (7005, -8_000.0));
    assert_eq!(boris.receive_next::<S_DESPAWN_USER>().await.GameId, rider);
    load_map(&mut alice).await;
    assert_eq!(alice.receive_next::<S_START_PEGASUS>().await, start);
    assert_eq!(times(alice.receive().await), (9, 1, 0));
    assert_eq!(times(alice.receive().await), (9, 1, 300));
    assert_eq!(alice.receive::<S_USER_STATUS>().await.Status, 0);
    assert_eq!(alice.receive::<S_END_PEGASUS>().await.GameId, rider);
    drop((alice, boris));
    server.await.unwrap();

    let place: (i32, f32, i16) = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT zone_id,x,heading FROM characters WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(place, (7005, 1_603.0, 22_448));
}

#[tokio::test]
async fn a_single_route_starts_at_once_and_a_rider_who_leaves_is_saved_at_the_landing() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let catalog = villagers(&temp, &[(182, 6075)], "[]");
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;

    pick(&mut alice, actor, "Fly by Pegasus").await;
    assert_eq!(alice.receive_next::<S_START_PEGASUS>().await.Pegasus, 2_000);
    alice.receive::<S_SYNC_PEGASUS_TIME>().await;
    // The rider cannot do anything else on the way.
    alice.send(use_item(SCROLL)).await;
    alice.send(C_NPC_CONTACT { GameId: actor }).await;
    alice.send(C_START_CLIMBING::default()).await;
    alice.send(C_COLLECTION_PICKSTART::default()).await;
    alice.send(strike()).await;
    ping_quietly(&mut alice).await;
    drop(alice);

    let mut entry = None;
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let place = db.lock().select("first", 1).unwrap();
        if let Some(selected) = place {
            entry = Some((selected.zone, selected.xyz[0], selected.heading));
            db.lock().release(1);
            break;
        }
    }
    assert_eq!(entry, Some((5, 17_290.0, -5)));

    // The whole flight: the time is told after three seconds and at the end.
    let mut alice = TestClient::connect(address, "first", 1).await;
    move_to(&mut alice, 16_260.0).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    pick(&mut alice, actor, "Fly by Pegasus").await;
    alice.receive_next::<S_START_PEGASUS>().await;
    let mut elapsed = vec![alice.receive::<S_SYNC_PEGASUS_TIME>().await.ElapsedMs];
    loop {
        let packet = alice.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_SYNC_PEGASUS_TIME => {
                elapsed.push(S_SYNC_PEGASUS_TIME::decode(&packet).unwrap().ElapsedMs);
            }
            opcode::S_END_PEGASUS => break,
            _ => {}
        }
    }
    // A report that is two seconds late is the last one already.
    let between = &elapsed[1..elapsed.len() - 1];
    assert!(between.len() <= 1, "{elapsed:?}");
    assert!(between.iter().all(|ms| (3_000..5_000).contains(ms)));
    assert_eq!((elapsed[0], elapsed.last()), (0, Some(&5_000)));
    drop(alice);
    server.await.unwrap();
}

/// Starts the flight of the only route of 182:6075, which takes 5 s. The two seconds after the
/// report at 3 s are for slow machines: a report that is late by more is the last one.
async fn take_off(client: &mut TestClient, actor: u64) {
    pick(client, actor, "Fly by Pegasus").await;
    client.receive_next::<S_START_PEGASUS>().await;
    client.receive::<S_SYNC_PEGASUS_TIME>().await;
}

async fn command(client: &mut TestClient, line: &str) {
    client
        .send(C_CHAT {
            Channel: 0,
            Message: format!("/@{line}"),
        })
        .await;
}

#[tokio::test]
async fn a_rider_takes_no_damage_and_a_dead_one_does_not_arrive_alive() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let catalog = villagers(&temp, &[(182, 6075)], "[]");
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;

    // An abnormality that hurts and would kill at its end passes without harm.
    take_off(&mut alice, actor).await;
    command(&mut alice, "abnormality 70005 1000").await;
    alice.receive_next::<S_ABNORMALITY_BEGIN>().await;
    let mut ended = false;
    tokio::time::sleep(Duration::from_secs(1)).await;
    loop {
        let bytes = alice.read().await;
        match field_u16(&bytes, 2).unwrap() {
            opcode::S_CREATURE_CHANGE_HP => {
                let change = S_CREATURE_CHANGE_HP::decode(&bytes).unwrap();
                assert!(change.Diff >= 0, "{}", change.Diff);
            }
            opcode::S_ABNORMALITY_END => ended = true,
            opcode::S_END_PEGASUS => break,
            _ => {}
        }
    }
    assert!(ended);
    drop(alice);

    // Death ends the flight where it is, and the player revives as after any death.
    let mut boris = TestClient::connect(address, "second", 2).await;
    let actor = boris.receive_next::<S_SPAWN_NPC>().await.GameId;
    take_off(&mut boris, actor).await;
    command(&mut boris, "killme").await;
    boris.receive_next::<S_SHOW_DEAD_UI>().await;
    assert_eq!(boris.receive_next::<S_USER_STATUS>().await.Status, 0);
    boris.receive::<S_END_PEGASUS>().await;
    boris.send(C_REVIVE_NOW::default()).await;
    assert!(boris.receive_next::<S_CREATURE_LIFE>().await.Alive);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn a_duelist_cannot_strike_an_opponent_who_flies() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let catalog = villagers(&temp, &[(182, 6075)], "[]");
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let mut boris = TestClient::connect(address, "second", 2).await;
    super::duels::begin(&mut alice, &mut boris).await;

    take_off(&mut alice, actor).await;
    boris.receive_next::<S_SYNC_PEGASUS_TIME>().await;
    boris.send(strike()).await;
    boris.receive_next::<S_ACTION_END>().await;
    boris
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let bytes = boris.read().await;
        let code = field_u16(&bytes, 2).unwrap();
        assert_ne!(code, opcode::S_EACH_SKILL_RESULT);
        assert_ne!(code, opcode::S_DUEL_TAG);
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn the_pegasus_map_opens_only_beside_its_npc() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    let catalog = villagers(&temp, &[(60, 1015)], "[]");
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    pick(&mut alice, actor, "Fly by Pegasus").await;
    alice.receive_next::<S_SHOW_PEGASUS_MAP>().await;
    alice.receive::<S_DIALOG_CLOSE>().await;
    move_to(&mut alice, 16_900.0).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 14,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_REPLY_REQUEST_CONTRACT>().await;
    alice.send(C_RIDE_PEGASUS { Route: 9 }).await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let code = field_u16(&alice.read().await, 2).unwrap();
        assert!(![opcode::S_REQUEST_CONTRACT, opcode::S_START_PEGASUS].contains(&code));
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
    }
    drop(alice);
    server.await.unwrap();
}

/// A ping whose answer nothing but the NPCs' presence precedes.
async fn ping_quietly(client: &mut TestClient) {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let code = field_u16(&client.read().await, 2).unwrap();
        assert!(
            ![
                opcode::S_ACTION_STAGE,
                opcode::S_DIALOG,
                opcode::S_LOAD_TOPO
            ]
            .contains(&code)
        );
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
    }
}

#[tokio::test]
async fn a_flight_out_of_a_fight_ends_what_lasts_as_long_as_the_fight() {
    let temp = tempfile::tempdir().unwrap();
    let db = bag(&temp.path().join("test.db"));
    let catalog = villagers(&temp, &[(182, 6075)], "[]");
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    alice.send(strike()).await;
    assert_eq!(alice.receive_next::<S_USER_STATUS>().await.Status, 1);
    alice.receive_next::<S_ACTION_END>().await;
    command(&mut alice, &format!("abnormality {UNWAVERING} 60000")).await;
    alice.receive_next::<S_ABNORMALITY_BEGIN>().await;

    pick(&mut alice, actor, "Fly by Pegasus").await;
    let ended = alice.receive_next::<S_ABNORMALITY_END>().await;
    assert_eq!(ended.Id, UNWAVERING);
    alice.receive_next::<S_START_PEGASUS>().await;
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_flight_closes_every_window_and_ends_the_trade() {
    let temp = tempfile::tempdir().unwrap();
    let db = bag(&temp.path().join("test.db"));
    let catalog = villagers(&temp, &[(182, 6075)], "[]");
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let actor = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.receive_next::<S_SPAWN_USER>().await;

    // Mail, expansion, store, enchanting, evolution, dismantling and repair.
    let mut open = Vec::new();
    for kind in [8, 37, 63, 88, 89, 90, 95] {
        alice
            .send(C_REQUEST_CONTRACT {
                Type: kind,
                ..Default::default()
            })
            .await;
        let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
        assert_eq!(contract.Type, kind);
        open.push((kind, contract.Id));
    }
    let enchanting = open[3].1;
    pick(&mut alice, actor, "Fly by Pegasus").await;
    let mut closed = Vec::new();
    while closed.len() < open.len() {
        let contract = alice.receive_next::<S_CANCEL_CONTRACT>().await;
        closed.push((contract.Type, contract.Id));
    }
    closed.sort_unstable();
    assert_eq!(closed, open);
    alice.receive_next::<S_START_PEGASUS>().await;
    alice
        .send(C_REGISTER_ENCHANT_ITEM {
            ContractId: enchanting,
            DbId: 100,
            ItemId: SCROLL as i32,
        })
        .await;
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let code = field_u16(&alice.read().await, 2).unwrap();
        assert!(![opcode::S_REGISTER_ENCHANT_ITEM, opcode::S_SYSTEM_MESSAGE].contains(&code));
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
    }

    // Boris is the one who flies away from a trade.
    alice.receive_next::<S_END_PEGASUS>().await;
    move_to(&mut alice, 16_260.0).await;
    boris
        .send(C_REQUEST_CONTRACT {
            Name: "Alice".into(),
            Type: 3,
            ..Default::default()
        })
        .await;
    let trade = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    alice
        .send(C_ACCEPT_CONTRACT {
            Type: 3,
            Id: trade.Id,
        })
        .await;
    boris.receive_next::<S_TRADE_BOX>().await;
    pick(&mut boris, actor, "Fly by Pegasus").await;
    for client in [&mut alice, &mut boris] {
        let ended = client.receive_next::<S_CANCEL_CONTRACT>().await;
        assert_eq!((ended.Type, ended.Id), (3, trade.Id));
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_reaper_leaves_the_first_map_when_the_story_says_so() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = bag(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("UPDATE characters SET class=8, level=50, zone_id=7087 WHERE id=1;")
        .unwrap();
    let start = tera_database::QuestStart {
        id: 8708,
        step: 3,
        target_count: 1,
    };
    assert!(db.lock().accept_quest(1, start).unwrap());
    let (address, server) = host_test_world(db.clone(), scrolls(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    assert!(!ask(&mut alice, SCROLL, 1).await.Allowed);
    alice.send(use_item(SCROLL)).await;
    let refusal = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refusal, message("SMT_TOWN_TELEPORT_CANT_USE"));
    assert_eq!(amount(&db, SCROLL), Some(2));
    // Nor does the matching window take it away.
    alice.send(C_MATCH_ADD::default()).await;
    let refusal = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    let busy = message("SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION");
    assert_eq!(refusal, busy);

    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("UPDATE character_quests SET step=4 WHERE quest_id=8708;")
        .unwrap();
    assert!(ask(&mut alice, SCROLL, 1).await.Allowed);
    alice.send(use_item(SCROLL)).await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, 7005);
    assert_eq!(amount(&db, SCROLL), Some(1));
    drop(alice);
    server.await.unwrap();
}
