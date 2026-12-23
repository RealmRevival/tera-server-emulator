// SPDX-License-Identifier: AGPL-3.0-only
//! Enhancement points: their beginning, perks, pages and the item that clears one.
use super::*;
use tera_protocol::sysmsg;

const RESET_ITEM: u32 = 201_106;
/// 20 and 30 power, for every class.
const POWER: i32 = 1;
/// Needs the second level of [`POWER`].
const AFTER: i32 = 2;
/// Of another class.
const LANCER: i32 = 3;
/// Asks for six points in all, spent or not.
const RICH: i32 = 4;

/// Five levels with one point each, the last with two; a page costs 100.
const EP: &str = r#"{"MaxLevel":5,"MaxPoints":50,"Pages":2,"PageCost":100,
    "Levels":[{"Ends":1,"Points":0},{"Ends":100,"Points":1},{"Ends":200,"Points":1},
              {"Ends":300,"Points":1},{"Ends":500,"Points":1},{"Ends":900,"Points":2}],
    "Perks":[
      {"Id":1,"Levels":[
        {"Cost":1,"RequiredLevel":1,"RequiredPoints":1,"Effects":[{"Passivity":10,"Value":20,"Prob":1}]},
        {"Cost":1,"RequiredLevel":65,"RequiredPoints":1,"Effects":[{"Passivity":10,"Value":30,"Prob":1}]}]},
      {"Id":2,"CharacterClass":0,"Levels":[
        {"Cost":2,"RequiredLevel":1,"RequiredPoints":1,"Needs":[[1,2]],"Effects":[]}]},
      {"Id":3,"CharacterClass":1,"Levels":[
        {"Cost":1,"RequiredLevel":1,"RequiredPoints":1,"Effects":[]}]},
      {"Id":4,"CharacterClass":0,"Levels":[
        {"Cost":1,"RequiredLevel":1,"RequiredPoints":6,"Effects":[]}]}]}"#;

struct World {
    path: PathBuf,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

/// Alice, a Warrior of `level` with 150 money and two items that clear a page.
async fn world(level: i32, connections: usize) -> World {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "UPDATE characters SET level={level}, money=150 WHERE id=1;
             INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (900,1,{RESET_ITEM},0,0,2);"
        ))
        .unwrap();
    for (name, text) in [
        ("ep.json", EP),
        (
            "passivities.json",
            r#"[{"Id":10,"Type":3,"Method":2,"Value":1,"Condition":0}]"#,
        ),
        (
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
                "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, connections).await;
    World {
        path,
        address,
        server,
        _temp: temp,
    }
}

impl World {
    /// Enters the world, asking for the window on the way as the client does.
    async fn enter(&self) -> (TestClient, Vec<Vec<u8>>) {
        let mut client = TestClient::select(self.address, "first", 1).await;
        for code in [opcode::C_LOAD_EP_INFO, opcode::C_LOAD_TOPO_FIN] {
            client.write(frame(code, &[]).unwrap()).await;
        }
        let frames = client.frames_so_far().await;
        (client, frames)
    }

    fn store(&self) -> tera_database::EpState {
        Store::open(&self.path).unwrap().ep(1).unwrap()
    }

    /// Money, and items that clear a page.
    fn wealth(&self) -> (i64, u32) {
        let store = Store::open(&self.path).unwrap();
        let bag = store.items(1, tera_database::Container::Inventory).unwrap();
        let items = bag.iter().filter(|item| item.template == RESET_ITEM);
        (store.money(1).unwrap(), items.map(|item| item.amount).sum())
    }
}

fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
    let kind = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == P::OPCODE;
    let packets = frames.iter().filter(kind);
    packets.map(|frame| P::decode(frame).unwrap()).collect()
}

fn last<P: Packet>(frames: &[Vec<u8>]) -> P {
    all(frames).pop().expect("the packet")
}

fn says(frames: &[Vec<u8>], message: &str) -> bool {
    let wanted = format!("@{}", sysmsg::id(message).unwrap());
    all::<S_SYSTEM_MESSAGE>(frames)
        .iter()
        .any(|said| said.Message.split('\x0b').next() == Some(wanted.as_str()))
}

fn perks(list: &[EpPerkEntry]) -> Vec<(i32, i32)> {
    list.iter().map(|perk| (perk.Id, perk.Level)).collect()
}

fn power(frames: &[Vec<u8>]) -> i32 {
    let stats: S_PLAYER_STAT_UPDATE = last(frames);
    stats.Power + stats.PowerBonus
}

async fn ask(client: &mut TestClient, request: impl Packet) -> Vec<Vec<u8>> {
    client.send(request).await;
    client.frames_so_far().await
}

async fn console(client: &mut TestClient, line: &str) -> Vec<Vec<u8>> {
    let chat = C_CHAT {
        Message: line.into(),
        Channel: 0,
    };
    ask(client, chat).await
}

async fn open(client: &mut TestClient) -> Vec<Vec<u8>> {
    let request = C_REQUEST_CONTRACT {
        Type: 78,
        ..Default::default()
    };
    ask(client, request).await
}

/// Asks for `wanted`; the page after it, and whether that is news.
async fn learn(client: &mut TestClient, wanted: &[(i32, i32)]) -> (Vec<(i32, i32)>, bool) {
    let frames = ask(client, request(wanted)).await;
    let answer: S_LEARN_EP_PERK = last(&frames);
    (perks(&answer.Perks), answer.Success)
}

fn request(wanted: &[(i32, i32)]) -> C_LEARN_EP_PERK {
    let entry = |&(id, level): &(i32, i32)| EpPerkEntry {
        Id: id,
        Level: level,
    };
    C_LEARN_EP_PERK {
        Perks: wanted.iter().map(entry).collect(),
    }
}

async fn turn(client: &mut TestClient, page: i32) -> Vec<Vec<u8>> {
    ask(client, C_LOAD_EP_PAGE { Page: page }).await
}

async fn use_reset(client: &mut TestClient) -> Vec<Vec<u8>> {
    let request = C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: RESET_ITEM,
        DbId: 900,
        Amount: 1,
        ..Default::default()
    };
    ask(client, request).await
}

#[tokio::test]
async fn points_begin_with_level_65() {
    let world = world(64, 2).await;
    let (mut alice, frames) = world.enter().await;
    let info: S_LOAD_EP_INFO = last(&frames);
    assert_eq!((info.Level, info.Points, info.Exp), (0, 0, 0));
    let frames = open(&mut alice).await;
    assert!(says(&frames, "SMT_EP_CANT_OPEN_WINDOW_WHEN_ACTION"));
    let frames = use_reset(&mut alice).await;
    assert!(says(&frames, "SMT_EP_CANT_USE_ITEM_BY_EP_LEVEL_ZERO"));
    assert_eq!(world.store(), Default::default());

    console(&mut alice, "/@level 63").await;
    let low = power(&console(&mut alice, "/@level 64").await);
    let mut frames = console(&mut alice, "/@level 65").await;
    let plain = (low, power(&frames));
    frames.extend(alice.frames_so_far().await);
    assert_eq!(last::<S_LOAD_EP_INFO>(&frames).Points, 4);
    let state = world.store();
    assert_eq!((state.exp, state.pages.len()), (301, 1));

    // The layout of the window's state.
    alice
        .write(frame(opcode::C_LOAD_EP_INFO, &[]).unwrap())
        .await;
    let info = alice.receive_next::<S_LOAD_EP_INFO>().await;
    let raw = info.encode().unwrap();
    let int = |at: usize| i32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
    assert_eq!(raw.len(), 56);
    assert_eq!((int(12), int(16), int(24), int(28)), (4, 301, 4, 0));
    assert_eq!((int(40), int(44)), (0, 0), "never opened");
    assert_eq!((int(48), int(52)), (0, 0), "the first page is the last one");
    open(&mut alice).await;
    alice
        .write(frame(opcode::C_LOAD_EP_INFO, &[]).unwrap())
        .await;
    let info = alice.receive_next::<S_LOAD_EP_INFO>().await;
    assert_eq!((info.SeenLevel, info.SeenPoints), (4, 4));

    // Below the level its perks rest, and they are back with it.
    assert_eq!(learn(&mut alice, &[(POWER, 1)]).await, (vec![(1, 1)], true));
    let low = power(&console(&mut alice, "/@level 64").await);
    let high = power(&console(&mut alice, "/@level 65").await);
    assert_eq!((low, high), (plain.0, plain.1 + 20));
    assert_eq!(world.store().perks().len(), 1);
    drop(alice);
    // One that reached the level before there were points begins on entry.
    rusqlite::Connection::open(&world.path)
        .unwrap()
        .execute_batch("UPDATE characters SET level=70 WHERE id=2;")
        .unwrap();
    let mut boris = TestClient::select(world.address, "second", 2).await;
    boris
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let info = boris.receive_next::<S_LOAD_EP_INFO>().await;
    assert_eq!((info.Level, info.Points), (4, 4));
    drop(boris);
    world.server.await.unwrap();
}

#[tokio::test]
async fn perks_are_learned_only_by_the_rules() {
    let world = world(65, 1).await;
    let (mut alice, _) = world.enter().await;
    // Without the window there is no answer at all.
    let frames = ask(&mut alice, request(&[(POWER, 1)])).await;
    assert!(all::<S_LEARN_EP_PERK>(&frames).is_empty());
    let contract: S_REQUEST_CONTRACT = last(&open(&mut alice).await);
    assert_eq!(contract.Type, 78);
    for wanted in [
        &[][..],
        &[(LANCER, 1)],
        &[(RICH, 1)],
        &[(AFTER, 1)],
        &[(POWER, 1), (AFTER, 1)],
        &[(POWER, 3)],
        &[(POWER, 0)],
        &[(POWER, -1)],
        &[(99, 1)],
        &[(POWER, 1), (POWER, 2)],
        // One of them is not allowed, so none is learned.
        &[(POWER, 1), (LANCER, 1)],
    ] {
        assert_eq!(
            learn(&mut alice, wanted).await,
            (vec![], false),
            "{wanted:?}"
        );
    }
    let before = power(&console(&mut alice, "/@add_ep 0").await);
    let frames = ask(&mut alice, request(&[(POWER, 1)])).await;
    assert_eq!(power(&frames), before + 20);
    // What it needs may come with it, and the higher level replaces the lower one.
    let frames = ask(&mut alice, request(&[(POWER, 2), (AFTER, 1)])).await;
    assert_eq!(power(&frames), before + 30);
    let answer: S_LEARN_EP_PERK = last(&frames);
    assert_eq!(answer.PointsUsed, 4);
    assert_eq!(perks(&answer.Perks), [(POWER, 2), (AFTER, 1)]);
    // Twice the same is refused, and so is one without a point left.
    let page = vec![(POWER, 2), (AFTER, 1)];
    assert_eq!(learn(&mut alice, &page).await, (page.clone(), false));
    console(&mut alice, "/@add_ep 2").await;
    assert!(learn(&mut alice, &[(RICH, 1)]).await.1);

    // Fewer points than the page costs: it is emptied on the next entry.
    console(&mut alice, "/@add_ep -2").await;
    assert!(world.store().perks().is_empty());

    // Closed, the window learns nothing any more.
    let close = C_CANCEL_CONTRACT {
        Type: 78,
        Id: contract.Id,
    };
    let closed: S_CANCEL_CONTRACT = last(&ask(&mut alice, close).await);
    assert_eq!((closed.Type, closed.Id), (78, contract.Id));
    let frames = ask(&mut alice, request(&[(POWER, 1)])).await;
    assert!(all::<S_LEARN_EP_PERK>(&frames).is_empty());

    // Nor does a fight allow anything.
    open(&mut alice).await;
    let swing = C_START_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    ask(&mut alice, swing).await;
    assert_eq!(learn(&mut alice, &[(POWER, 1)]).await, (vec![], false));
    let frames = turn(&mut alice, 0).await;
    assert!(says(
        &frames,
        "SMT_EP_PAGE_CANT_CHANGE_PAGE_ON_COMBAT_STATE"
    ));
    let frames = ask(&mut alice, C_EXPAND_EP_PAGE {}).await;
    assert!(says(
        &frames,
        "SMT_EP_PAGE_CANT_CHANGE_PAGE_ON_COMBAT_STATE"
    ));
    let frames = open(&mut alice).await;
    assert!(says(&frames, "SMT_EP_CANT_OPEN_WINDOW_WHEN_ACTION"));
    assert_eq!(world.wealth(), (150, 2));
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn pages_are_bought_turned_and_cleared() {
    let world = world(65, 1).await;
    let (mut alice, _) = world.enter().await;
    open(&mut alice).await;
    assert!(learn(&mut alice, &[(POWER, 1)]).await.1);
    // A page it does not have.
    for page in [1, -1, i32::MAX] {
        let now: S_LOAD_EP_PAGE = last(&turn(&mut alice, page).await);
        assert_eq!((now.Page, now.Pages), (0, 0));
    }
    // The new page is empty and in use at once.
    let frames = ask(&mut alice, C_EXPAND_EP_PAGE {}).await;
    let second: S_LOAD_EP_PAGE = last(&frames);
    assert_eq!((second.Page, second.Pages, second.PointsUsed), (1, 1, 0));
    assert!(second.Perks.is_empty());
    let bare = power(&frames);
    assert_eq!(world.wealth(), (50, 2));
    assert!(learn(&mut alice, &[(POWER, 2)]).await.1);
    let frames = turn(&mut alice, 0).await;
    let first: S_LOAD_EP_PAGE = last(&frames);
    assert_eq!((perks(&first.Perks), first.PointsUsed), (vec![(1, 1)], 1));
    assert_eq!(power(&frames), bare + 20);
    // There are no more than two, and no money for one either.
    let frames = ask(&mut alice, C_EXPAND_EP_PAGE {}).await;
    assert!(says(&frames, "SMT_EP_PAGE_CANT_EXPAND_OVER_MAX_VALUE"));
    assert_eq!((world.wealth(), world.store().page), ((50, 2), 0));

    // The item asks first; no answer, no change.
    let frames = use_reset(&mut alice).await;
    let asked: S_REQUEST_CONTRACT = last(&frames);
    assert_eq!(asked.Type, 79);
    assert_eq!(all::<S_OPEN_EPPERK_RESET_POPUP>(&frames).len(), 1);
    let refuse = C_CANCEL_CONTRACT {
        Type: 79,
        Id: asked.Id,
    };
    ask(&mut alice, refuse).await;
    let frames = ask(&mut alice, C_REQUEST_RESET_EPPERK {}).await;
    assert!(all::<S_RESET_EP_PERK>(&frames).is_empty());
    assert_eq!(world.wealth().1, 2);
    use_reset(&mut alice).await;
    let frames = ask(&mut alice, C_REQUEST_RESET_EPPERK {}).await;
    assert!(last::<S_RESET_EP_PERK>(&frames).Success);
    assert!(says(&frames, "SMT_EP_RESET_EP_PERK"));
    assert_eq!(power(&frames), bare);
    // Only the page in use is empty, and one item is gone.
    let state = world.store();
    assert_eq!((state.pages[0].len(), state.pages[1].len()), (0, 1));
    assert_eq!(world.wealth(), (50, 1));
    let frames = use_reset(&mut alice).await;
    assert!(says(&frames, "SMT_EP_CANT_RESET_NO_USED_EP"));
    assert_eq!(world.wealth(), (50, 1));
    drop(alice);
    world.server.await.unwrap();
}
