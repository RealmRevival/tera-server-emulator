// SPDX-License-Identifier: AGPL-3.0-only
//! Cubes that fuse items (contract 66) and refiners of noctenium (contract 64).

use super::*;
use tera_database::Container;

const CUBE: u32 = 700;
/// Its chances are unknown.
const RIDDLE: u32 = 701;
const REFINER: u32 = 200_930;
const CLOTH: u32 = 800;
const RING: u32 = 801;
const DUST: u32 = 802;
const SHIRT: u32 = 900;
const ELIXIR: u32 = 901;

/// A cube for three cloths or rings that gives a cloth or a shirt, and a refiner that makes
/// elixirs of ten dust.
fn rules(directory: &Path) -> Arc<RuntimeCatalog> {
    put(
        directory,
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},
            "max_stacks":{"700":10,"701":10,"200930":10,"800":10,"802":100,"901":10}}"#,
    );
    put(
        directory,
        "cubes.json",
        r#"{"DurationMs":5000,"Cubes":[
                {"Id":700,"Slots":3,"Materials":[800,801],"Results":[[800,1,0.9],[900,1,0.1]]},
                {"Id":701,"Slots":3,"Materials":[800],"Results":[]}],
            "Refiners":[{"Id":200930,"Materials":[[802,10],[803,10]],"Result":901}]}"#,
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

    fn instances(&self, item: u32) -> Vec<i64> {
        let bag = self.db.lock().items(1, Container::Inventory).unwrap();
        let stacks = bag.iter().filter(|held| held.template == item);
        stacks.map(|held| held.db_id).collect()
    }

    /// Uses an item; every frame until its answers are through.
    async fn open(&mut self, item: u32) -> Vec<Vec<u8>> {
        let using = C_USE_ITEM {
            OwnerId: player_game_id(1),
            ItemId: item,
            Amount: 1,
            ..Default::default()
        };
        self.client.send(using).await;
        self.client.frames_so_far().await
    }

    async fn ask(&mut self, request: impl Packet) -> Vec<Vec<u8>> {
        self.client.send(request).await;
        self.client.frames_so_far().await
    }

    async fn put(&mut self, item: u32, instance: i64) -> bool {
        let add = C_PREMIUM_COMPOSE_ADD_ITEM {
            ItemId: item as i32,
            DbId: instance as u64,
        };
        let frames = self.ask(add).await;
        all::<S_PREMIUM_COMPOSE_ADD_ITEM>(&frames)[0].Success
    }

    async fn fuse(&mut self, id: i32) -> Vec<Vec<u8>> {
        self.ask(C_PREMIUM_COMPOSE_TRY { ContractId: id }).await
    }
}

fn window(frames: &[Vec<u8>]) -> i32 {
    all::<S_PREMIUM_COMPOSE_START>(frames)[0].ContractId
}

#[tokio::test]
async fn a_cube_fuses_its_materials_and_shows_the_result_after_its_time() {
    let mut scene = Scene::new(&[(CUBE, 2), (CLOTH, 7)], 1).await;
    let id = window(&scene.open(CUBE).await);
    let cloth = scene.instances(CLOTH)[0];
    for _ in 0..3 {
        assert!(scene.put(CLOTH, cloth).await);
    }
    assert!(!scene.put(CLOTH, cloth).await, "it has three slots");
    let frames = scene.fuse(id).await;
    // Three of one kind never give that kind back, so it is the shirt however rare.
    let shown = all::<S_PREMIUM_COMPOSE_UI_INFO>(&frames);
    assert_eq!(shown[0].ItemId, SHIRT as i32);
    assert!(
        all::<S_PREMIUM_COMPOSE_RESULT>(&frames).is_empty(),
        "not yet"
    );
    assert_eq!([CUBE, CLOTH, SHIRT].map(|item| scene.held(item)), [1, 4, 1]);
    // Neither a repeated request nor another cube does anything meanwhile.
    scene.fuse(id).await;
    assert!(all::<S_PREMIUM_COMPOSE_START>(&scene.open(CUBE).await).is_empty());
    assert_eq!([CUBE, CLOTH, SHIRT].map(|item| scene.held(item)), [1, 4, 1]);
    tokio::time::sleep(std::time::Duration::from_millis(5_100)).await;
    let frames = scene.client.frames_so_far().await;
    let result = &all::<S_PREMIUM_COMPOSE_RESULT>(&frames)[0];
    assert!(result.Success && result.ItemId == SHIRT as i32);
    // The next cube opens a new window.
    assert_ne!(window(&scene.open(CUBE).await), id);
    scene.server.abort();
}

#[tokio::test]
async fn whoever_leaves_during_a_fusion_keeps_what_it_gave() {
    let mut scene = Scene::new(&[(CUBE, 1), (CLOTH, 3)], 2).await;
    let id = window(&scene.open(CUBE).await);
    let cloth = scene.instances(CLOTH)[0];
    for _ in 0..3 {
        assert!(scene.put(CLOTH, cloth).await);
    }
    scene.fuse(id).await;
    scene.client = TestClient::connect(scene.address, "first", 1).await;
    assert_eq!([CUBE, CLOTH, SHIRT].map(|item| scene.held(item)), [0, 0, 1]);
    // The window is gone with the old session.
    scene.fuse(id).await;
    assert_eq!([CUBE, CLOTH, SHIRT].map(|item| scene.held(item)), [0, 0, 1]);
    scene.server.abort();
}

#[tokio::test]
async fn a_cube_takes_only_what_it_names_and_only_when_it_is_full() {
    let mut scene = Scene::new(&[(CUBE, 1), (CLOTH, 1), (RING, 1), (RING, 1), (DUST, 5)], 1).await;
    let id = window(&scene.open(CUBE).await);
    let (cloth, rings) = (scene.instances(CLOTH)[0], scene.instances(RING));
    let dust = scene.instances(DUST)[0];
    assert!(!scene.put(DUST, dust).await, "no material");
    assert!(!scene.put(CLOTH, dust).await, "a wrong name");
    assert!(!scene.put(CLOTH, 9_999).await, "nobody has it");
    assert!(
        scene.put(CLOTH, cloth).await && !scene.put(CLOTH, cloth).await,
        "there is one"
    );
    assert!(scene.put(RING, rings[0]).await);
    // Two of three slots: the client does not ask, a forged packet ends the window.
    let frames = scene.fuse(id).await;
    assert!(!all::<S_PREMIUM_COMPOSE_RESULT>(&frames)[0].Success);
    assert_eq!([CUBE, CLOTH, RING].map(|item| scene.held(item)), [1, 1, 2]);

    // Taken out again, and emptied.
    let id = window(&scene.open(CUBE).await);
    assert!(scene.put(RING, rings[0]).await && scene.put(RING, rings[1]).await);
    let out = C_PREMIUM_COMPOSE_DEL_ITEM {
        ItemId: RING as i32,
        DbId: rings[0] as u64,
    };
    let frames = scene.ask(out).await;
    assert!(all::<S_PREMIUM_COMPOSE_DEL_ITEM>(&frames)[0].Success);
    assert!(scene.put(CLOTH, cloth).await && scene.put(RING, rings[0]).await);
    let reset = C_PREMIUM_COMPOSE_RESET { ContractId: id };
    let frames = scene.ask(reset).await;
    assert!(all::<S_PREMIUM_COMPOSE_RESET>(&frames)[0].Success);
    for (item, instance) in [(CLOTH, cloth), (RING, rings[0]), (RING, rings[1])] {
        assert!(scene.put(item, instance).await);
    }
    // Material that went away meanwhile.
    let slot = scene.db.lock().item(1, rings[1]).unwrap().unwrap();
    let slot = slot.position.slot;
    scene
        .db
        .lock()
        .remove_bag_amount(
            1,
            tera_database::ItemSlot {
                container: tera_database::Container::Inventory,
                slot,
            },
            1,
        )
        .unwrap();
    let frames = scene.fuse(id).await;
    assert!(!all::<S_PREMIUM_COMPOSE_RESULT>(&frames)[0].Success);
    assert_eq!([CUBE, CLOTH, RING].map(|item| scene.held(item)), [1, 1, 1]);
    scene.server.abort();
}

#[tokio::test]
async fn a_cube_of_unknown_chances_stays_shut_and_a_full_bag_loses_nothing() {
    let mut scene = Scene::new(&[(RIDDLE, 1), (CUBE, 3), (CLOTH, 10)], 1).await;
    let frames = scene.open(RIDDLE).await;
    assert!(all::<S_PREMIUM_COMPOSE_START>(&frames).is_empty());
    assert!(says(&frames, "SMT_CANT_USE_ITEM_NOW"));
    while scene.db.lock().grant_loot(1, RING, 1, 0).unwrap().is_some() {}
    let id = window(&scene.open(CUBE).await);
    let cloth = scene.instances(CLOTH)[0];
    for _ in 0..3 {
        assert!(scene.put(CLOTH, cloth).await);
    }
    let frames = scene.fuse(id).await;
    assert!(says(&frames, "SMT_INVEN_FULL"));
    assert_eq!(
        [CUBE, CLOTH, SHIRT].map(|item| scene.held(item)),
        [3, 10, 0]
    );
    scene.server.abort();
}

#[tokio::test]
async fn a_refiner_works_as_often_as_its_material_lasts() {
    let mut scene = Scene::new(&[(REFINER, 5), (DUST, 25), (CLOTH, 1)], 1).await;
    let frames = scene.open(REFINER).await;
    assert_eq!(all::<S_REQUEST_CONTRACT>(&frames)[0].Type, 64);
    let start = C_ITEMSYNTHESIZER_REQUEST_START::default;
    assert!(all::<S_ITEMSYNTHESIZER_RESULT>(&scene.ask(start()).await).is_empty());
    let choose = |item: u32| C_ITEMSYNTHESIZER_REQUEST_MATERIAL {
        ItemId: item as i32,
    };
    let wrong = scene.ask(choose(CLOTH)).await;
    assert!(all::<S_ITEMSYNTHESIZER_MATERIAL>(&wrong).is_empty());
    let chosen = scene.ask(choose(DUST)).await;
    assert_eq!(
        all::<S_ITEMSYNTHESIZER_MATERIAL>(&chosen)[0].ItemId,
        DUST as i32
    );
    let mut made = 0;
    for _ in 0..2 {
        let frames = scene.ask(start()).await;
        let result = &all::<S_ITEMSYNTHESIZER_RESULT>(&frames)[0];
        assert!(result.ItemId == ELIXIR as i32 && (1..=3).contains(&result.Amount));
        made += result.Amount as u32;
    }
    // Five dust are too few for another one.
    let frames = scene.ask(start()).await;
    assert!(says(&frames, "SMT_NOT_ENOUGH_MATERIAL"));
    assert_eq!(
        [REFINER, DUST, ELIXIR].map(|item| scene.held(item)),
        [3, 5, made]
    );
    let closed = scene.ask(C_ITEMSYNTHESIZER_REQUEST_CANCEL {}).await;
    assert_eq!(all::<S_CANCEL_CONTRACT>(&closed)[0].Type, 64);
    scene.server.abort();
}
