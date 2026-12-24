// SPDX-License-Identifier: AGPL-3.0-only
//! Boxes, in the client's box window (contract 53) and without it.

use super::*;
use tera_database::Container;

const CONTRACT: i32 = 53;
/// Two potions and a sword for everybody, a helmet for warriors, a hat for lancers.
const CRATE: u32 = 700;
/// Halloween Trick Box: a candle, and one of nine goods by chances the server knows.
const TRICK_BOX: u32 = 557;
/// Holds something for lancers only.
const LANCER_BOX: u32 = 701;
/// Two goods, but nobody knows their chances.
const RIDDLE: u32 = 702;
const CHOICE: u32 = 703;
/// Naga Guard's Belongings: opens at once and gives one of three sets.
const BELONGINGS: u32 = 203_981;
/// Consumables Boon Box: opens at once, and the next one has to wait half an hour here.
const BOON_BOX: u32 = 97_010;
const LOCKED: u32 = 704;
const KEY: u32 = 705;
const POTION: u32 = 800;
const SWORD: u32 = 801;
const HELMET: u32 = 802;
const CANDLE: u32 = 560;

fn rules(directory: &Path) -> Arc<RuntimeCatalog> {
    let file = |name: &str, text: &str| put(directory, name, text);
    file(
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{"97010":1800},
            "max_stacks":{"97010":100,"88997":100,"700":100,"557":100,"701":100,"702":100,"703":100,"704":100,"705":100,
                "203981":100,"800":10,"560":100,"369":100,"368":100,"367":100,"200999":100,
                "359":100,"337":100,"338":100,"339":100}}"#,
    );
    file(
        "boxes.json",
        r#"[{"Id":700,"Kind":"Window","Fixed":[[[0,0,0],[[800,2],[801,1]]],[[1,0,0],[[802,1]]],
                [[2,0,0],[[803,1]]]]},
            {"Id":557,"Kind":"Window","Fixed":[[[0,0,0],[[560,1]]]],
             "Random":[[[0,0,0],[[369,3,3],[369,1,1],[368,1,1],[367,1,1],[200999,1,1],[359,2,2],
                [337,5,5],[338,5,5],[339,2,2]]]]},
            {"Id":701,"Kind":"Window","Fixed":[[[2,0,0],[[803,1]]]]},
            {"Id":702,"Kind":"Window","Fixed":[[[0,0,0],[[800,1]]]],
             "Random":[[[0,0,0],[[801,1,1],[802,1,1]]]]},
            {"Id":703,"Kind":"Choice"},
            {"Id":704,"Kind":"Locked","Fixed":[[[0,0,0],[[800,1]]]],"Keys":[705]},
            {"Id":97010,"Kind":"Direct"},
            {"Id":203981,"Kind":"Direct","Sets":[2,2,1]}]"#,
    );
    Arc::new(RuntimeCatalog::from_cache(directory).unwrap())
}

struct Scene {
    client: TestClient,
    db: Database,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

impl Scene {
    /// Alice, a human warrior, with these stacks in her bag.
    async fn new(items: &[(u32, u32)], connections: usize) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        let sql = rusqlite::Connection::open(&path).unwrap();
        for (slot, &(item, amount)) in items.iter().enumerate() {
            sql.execute(
                "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                 VALUES (1,?1,0,?2,?3)",
                (item, slot as u32, amount),
            )
            .unwrap();
        }
        let world = host_test_world(db.clone(), rules(temp.path()), None, connections).await;
        Self {
            client: TestClient::connect(world.0, "first", 1).await,
            db,
            address: world.0,
            server: world.1,
            _temp: temp,
        }
    }

    fn held(&self, item: u32) -> u32 {
        let bag = self.db.lock().items(1, Container::Inventory).unwrap();
        let stacks = bag.iter().filter(|held| held.template == item);
        stacks.map(|held| held.amount).sum()
    }

    async fn use_box(&mut self, item: u32) {
        let using = C_USE_ITEM {
            ItemId: item,
            ..Default::default()
        };
        self.client.send(using).await;
    }

    /// Uses a box and returns the contract of its window.
    async fn open_window(&mut self, item: u32) -> i32 {
        self.use_box(item).await;
        let contract = self.client.receive_next::<S_REQUEST_CONTRACT>().await;
        assert_eq!(contract.Type, CONTRACT);
        self.client.receive::<S_GACHA_START>().await;
        contract.Id
    }

    async fn ask(&mut self, contract: i32) {
        let asking = C_GACHA_TRY {
            ContractId: contract,
            Count: 1,
        };
        self.client.send(asking).await;
    }

    /// Opens one box and returns its fixed goods and the drawn one, as item, amount and by mail.
    async fn open_one(&mut self, contract: i32) -> (Vec<(i32, i32, bool)>, (i32, i32, bool)) {
        self.ask(contract).await;
        // The client counts its boxes when the result comes.
        self.client.receive_next::<S_ITEMLIST>().await;
        let end = self.client.receive_next::<S_GACHA_END>().await;
        let [result] = &end.Results[..] else {
            panic!("the client takes one result, not {}", end.Results.len());
        };
        let fixed = result.Fixed.iter();
        (
            fixed.map(|g| (g.ItemId, g.Amount, g.ByMail)).collect(),
            (result.ItemId, result.Amount, result.ByMail),
        )
    }

    async fn refused(&mut self, reason: &str) {
        let refusal = self.client.receive_next::<S_SYSTEM_MESSAGE>().await;
        assert_eq!(refusal.Message, message(reason, &[]));
    }

    async fn closed(&mut self, contract: i32) {
        let end = self.client.receive_next::<S_CANCEL_CONTRACT>().await;
        assert_eq!((end.Type, end.Id), (CONTRACT, contract));
    }

    /// Nothing answers what was sent, before the next box window opens.
    async fn unanswered(&mut self) {
        self.use_box(CHOICE).await;
        self.refused("SMT_CANT_USE_ITEM_NOW").await;
    }

    async fn end(self) {
        drop(self.client);
        self.server.await.unwrap();
    }
}

fn message(name: &str, params: &[(&str, &str)]) -> String {
    tera_protocol::sysmsg::format(name, params)
}

#[tokio::test]
async fn a_window_opens_one_box_after_another() {
    let mut scene = Scene::new(&[(CRATE, 2), (CHOICE, 1)], 1).await;
    let contract = scene.open_window(CRATE).await;
    // A contract the server never gave opens nothing.
    scene.ask(contract + 1).await;
    for left in [1, 0] {
        let (fixed, drawn) = scene.open_one(contract).await;
        let goods = [(POTION, 2), (SWORD, 1), (HELMET, 1)];
        assert_eq!(
            fixed,
            goods.map(|(item, amount)| (item as i32, amount, false))
        );
        assert_eq!(drawn, (0, 0, false));
        assert_eq!(scene.held(CRATE), left);
    }
    let held = [POTION, SWORD, HELMET, 803].map(|item| scene.held(item));
    assert_eq!(held, [4, 2, 2, 0]);

    scene.ask(contract).await;
    let short = scene.client.receive_next::<S_SYSTEM_MESSAGE>().await;
    let name = ("ItemName", "@item:700");
    assert_eq!(
        short.Message,
        message("SMT_GACHA_NO_MORE_ITEM_SHORT", &[name])
    );
    scene.closed(contract).await;
    scene.ask(contract).await;
    scene.unanswered().await;
    assert_eq!(scene.held(POTION), 4);
    scene.end().await;
}

#[tokio::test]
async fn a_drawn_good_comes_with_the_fixed_ones() {
    let mut scene = Scene::new(&[(TRICK_BOX, 20)], 1).await;
    let contract = scene.open_window(TRICK_BOX).await;
    let mut drawn = std::collections::BTreeMap::new();
    for opened in 1..=20 {
        let (fixed, (item, amount, _)) = scene.open_one(contract).await;
        assert_eq!(fixed, [(CANDLE as i32, 1, false)]);
        *drawn.entry(item as u32).or_default() += amount as u32;
        assert_eq!(scene.held(TRICK_BOX), 20 - opened);
    }
    let goods = [369, 368, 367, 200_999, 359, 337, 338, 339];
    assert!(drawn.keys().all(|item| goods.contains(item)));
    // What the window shows is what the bag holds, and nothing else came.
    for item in goods {
        assert_eq!(scene.held(item), drawn.get(&item).copied().unwrap_or(0));
    }
    scene.end().await;
}

#[tokio::test]
async fn boxes_that_cannot_be_opened_stay_as_they_are() {
    let boxes = [LANCER_BOX, RIDDLE, CHOICE, LOCKED];
    let mut scene = Scene::new(&boxes.map(|item| (item, 1)), 1).await;
    for (item, reason) in [
        (LANCER_BOX, "SMT_BATTLE_USE_ITEM_DISABLE_CLASS"),
        (RIDDLE, "SMT_CANT_USE_ITEM_NOW"),
        (CHOICE, "SMT_CANT_USE_ITEM_NOW"),
    ] {
        scene.use_box(item).await;
        scene.refused(reason).await;
    }
    // The key is missing.
    let contract = scene.open_window(LOCKED).await;
    scene.ask(contract).await;
    let short = scene.client.receive_next::<S_SYSTEM_MESSAGE>().await;
    let name = ("ItemName", "@item:705");
    assert_eq!(
        short.Message,
        message("SMT_GACHA_NO_MORE_ITEM_SHORT", &[name])
    );
    scene.closed(contract).await;
    assert_eq!(boxes.map(|item| scene.held(item)), [1; 4]);
    assert_eq!(scene.held(POTION), 0);
    // With a key it opens and takes the key along.
    scene.db.lock().grant_loot(1, KEY, 1, 0).unwrap().unwrap();
    let contract = scene.open_window(LOCKED).await;
    assert_eq!(
        scene.open_one(contract).await.0,
        [(POTION as i32, 1, false)]
    );
    assert_eq!(
        [LOCKED, KEY, POTION].map(|item| scene.held(item)),
        [0, 0, 1]
    );
    // A box she does not have.
    scene.use_box(CRATE).await;
    scene.unanswered().await;
    scene.end().await;
}

#[tokio::test]
async fn goods_without_room_come_by_mail() {
    let mut items = vec![(CRATE, 2), (POTION, 9)];
    let slots = 200;
    items.extend(std::iter::repeat_n((SWORD, 1), slots));
    let mut scene = Scene::new(&items, 1).await;
    let contract = scene.open_window(CRATE).await;
    let (fixed, _) = scene.open_one(contract).await;
    let goods = [(POTION, 2), (SWORD, 1), (HELMET, 1)];
    assert_eq!(
        fixed,
        goods.map(|(item, amount)| (item as i32, amount, true))
    );
    let mail = scene.client.receive::<S_PARCEL_READ_RECV_STATUS>().await;
    assert_eq!(mail.Unread, 1);
    let parcels = scene.db.lock().list_parcels(1).unwrap();
    let inside: Vec<_> = parcels[0]
        .items
        .iter()
        .map(|i| (i.item, i.amount))
        .collect();
    assert_eq!(inside, goods.map(|(item, amount)| (item, amount as u32)));
    let title = message("SMT_GACHA_REWARD_SEND_PARCEL", &[]);
    let name = ("gachaItemName", "@item:700");
    let body = message("SMT_GACHA_REWARD_SEND_PARCEL_MSG", &[name]);
    assert_eq!((&parcels[0].title, &parcels[0].body), (&title, &body));
    assert_eq!((scene.held(CRATE), scene.held(POTION)), (1, 9));

    // A hundred mails wait: the next box stays shut, and so does the window.
    let sql = rusqlite::Connection::open(scene._temp.path().join("test.db")).unwrap();
    sql.execute_batch(
        "WITH RECURSIVE mails(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM mails WHERE n<99)
         INSERT INTO character_parcels
             (character_id,recipient,sender,title,body,money,sent_at)
         SELECT 1,'Alice','System','','',1,unixepoch() FROM mails;",
    )
    .unwrap();
    scene.ask(contract).await;
    scene.refused("SMT_CANNOT_CONVERT_EVENT_SEED").await;
    scene.closed(contract).await;
    assert_eq!((scene.held(CRATE), scene.held(POTION)), (1, 9));
    scene.end().await;
}

#[tokio::test]
async fn a_box_without_a_window_starts_its_cooldown() {
    let mut scene = Scene::new(&[(BOON_BOX, 3), (CHOICE, 1)], 1).await;
    scene.use_box(BOON_BOX).await;
    let cooldown = scene.client.receive_next::<S_START_COOLTIME_ITEM>().await;
    assert_eq!((cooldown.ItemId, cooldown.Cooldown), (BOON_BOX, 1_800));
    let coins = scene.held(200_999);
    assert!((10..=20).contains(&coins), "{coins}");
    let opened = scene.client.receive_next::<S_SYSTEM_MESSAGE>().await;
    let name = ("ItemName", "@item:97010");
    let good = ("ItemName1", "@item:200999");
    let count = coins.to_string();
    assert_eq!(
        opened.Message,
        message(
            "SMT_CONVERT_EVENT_SEED_SUCCESS",
            &[name, good, ("ItemCount", &count)]
        )
    );
    scene.use_box(BOON_BOX).await;
    scene.unanswered().await;
    assert_eq!((scene.held(BOON_BOX), scene.held(200_999)), (2, coins));
    scene.end().await;
}

#[tokio::test]
async fn a_full_bag_does_not_let_players_choose_the_draw() {
    // The third set has room on its stack, the others have none.
    let mut items = vec![(BELONGINGS, 2), (88_997, 1)];
    items.extend(std::iter::repeat_n((SWORD, 1), 200));
    let mut scene = Scene::new(&items, 1).await;
    for _ in 0..12 {
        scene.use_box(BELONGINGS).await;
        scene.refused("SMT_CANNOT_CONVERT_EVENT_SEED").await;
    }
    assert_eq!((scene.held(BELONGINGS), scene.held(88_997)), (2, 1));
    scene.end().await;
}

#[tokio::test]
async fn a_box_without_a_window_opens_at_once_if_there_is_room() {
    let mut scene = Scene::new(&[(BELONGINGS, 2)], 1).await;
    scene.use_box(BELONGINGS).await;
    let opened = scene.client.receive_next::<S_SYSTEM_MESSAGE>().await;
    let sets = [&[21_360, 21_358][..], &[21_356, 21_362], &[88_997]];
    let whole = |set: &&[u32]| set.iter().all(|&item| scene.held(item) > 0);
    let found: Vec<_> = sets.iter().filter(|set| whole(set)).collect();
    let [set] = found[..] else {
        panic!("one set comes, not {}", found.len());
    };
    let name = ("ItemName", "@item:203981");
    let text = if set.len() > 1 {
        message("SMT_CONVERT_EVENT_SEED_SUCCESS_SET", &[name])
    } else {
        let good = ("ItemName1", "@item:88997");
        // One or two of them come.
        let count = scene.held(88_997).to_string();
        let count = ("ItemCount", count.as_str());
        message("SMT_CONVERT_EVENT_SEED_SUCCESS", &[name, good, count])
    };
    assert_eq!(opened.Message, text);
    assert_eq!(scene.held(BELONGINGS), 1);

    // Another one needs room for whatever comes.
    while scene
        .db
        .lock()
        .grant_loot(1, SWORD, 1, 0)
        .unwrap()
        .is_some()
    {}
    scene.use_box(BELONGINGS).await;
    scene.refused("SMT_CANNOT_CONVERT_EVENT_SEED").await;
    assert_eq!(scene.held(BELONGINGS), 1);
    scene.end().await;
}

#[tokio::test]
async fn a_box_that_is_gone_or_a_window_of_before_gives_nothing() {
    let mut scene = Scene::new(&[(CRATE, 1), (TRICK_BOX, 1), (CHOICE, 1)], 2).await;
    // The box leaves the bag while its window is open.
    let contract = scene.open_window(CRATE).await;
    assert!(
        scene
            .db
            .lock()
            .remove_bag_amount(
                1,
                tera_database::ItemSlot {
                    container: tera_database::Container::Inventory,
                    slot: 0
                },
                1
            )
            .unwrap()
    );
    scene.ask(contract).await;
    scene.closed(contract).await;
    assert_eq!(scene.held(POTION), 0);

    // Another box takes over the window, and the client gives it back.
    let first = scene.open_window(TRICK_BOX).await;
    let second = scene.open_window(TRICK_BOX).await;
    assert!(second != first);
    scene.ask(first).await;
    scene.unanswered().await;
    let third = scene.open_window(TRICK_BOX).await;
    let cancel = C_GACHA_CANCEL { ContractId: third };
    scene.client.send(cancel).await;
    scene.closed(third).await;
    scene.ask(third).await;
    scene.unanswered().await;

    // A login ends the window as well.
    let last = scene.open_window(TRICK_BOX).await;
    let again = TestClient::connect(scene.address, "first", 1).await;
    scene.client = again;
    scene.ask(last).await;
    scene.unanswered().await;
    assert_eq!((scene.held(TRICK_BOX), scene.held(CANDLE)), (1, 0));
    scene.end().await;
}
