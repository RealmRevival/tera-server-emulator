// SPDX-License-Identifier: AGPL-3.0-only
//! Enhancement points: their beginning, experience, perks, pages and items.
use super::*;
use tera_protocol::sysmsg;

const RESET_ITEM: u32 = 201_106;
/// One point for good, 500 experience, and the limit of the day anew.
const POINT: u32 = 96_011;
const EXP: u32 = 96_010;
const DAY: u32 = 201_107;
/// 20 and 30 power, for every class.
const POWER: i32 = 1;
/// Needs the second level of [`POWER`].
const AFTER: i32 = 2;
/// Of another class.
const LANCER: i32 = 3;
/// Asks for six points in all, spent or not.
const RICH: i32 = 4;
/// Attack through the skill, twice as much at the second level.
const STRIKE: i32 = 5;
/// A kill ends the cooldown of the skill, and a cast gives a shield that lasts longer with
/// [`LONGER`].
const RELOAD: i32 = 6;
const SHIELD: i32 = 7;
const LONGER: i32 = 8;
/// Less damage after getting up from the dead.
const PHOENIX: i32 = 9;

/// Five levels with one point each, the last with two; a page costs 100.
pub(super) const EP: &str = r#"{"MaxLevel":5,"MaxPoints":50,"Pages":2,"PageCost":100,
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
        {"Cost":1,"RequiredLevel":1,"RequiredPoints":6,"Effects":[]}]},
      {"Id":5,"Levels":[
        {"Cost":0,"RequiredLevel":1,"RequiredPoints":0,"Effects":[{"Passivity":11,"Value":0.5,"Prob":1}]},
        {"Cost":0,"RequiredLevel":1,"RequiredPoints":0,"Effects":[{"Passivity":11,"Value":1,"Prob":1}]}]},
      {"Id":6,"Levels":[
        {"Cost":0,"RequiredLevel":1,"RequiredPoints":0,"Effects":[{"Passivity":12,"Value":88000012,"Prob":1}]}]},
      {"Id":7,"Levels":[
        {"Cost":0,"RequiredLevel":1,"RequiredPoints":0,"Effects":[{"Passivity":13,"Value":88000013,"Prob":1}]}]},
      {"Id":8,"Levels":[
        {"Cost":0,"RequiredLevel":1,"RequiredPoints":0,"Effects":[{"Passivity":14,"Value":2000,"Prob":1}]}]},
      {"Id":9,"Levels":[
        {"Cost":0,"RequiredLevel":1,"RequiredPoints":0,"Effects":[{"Passivity":15,"Value":88000015,"Prob":1}]}]}]}"#;

const PASSIVITIES: &str = r#"[
    {"Id":10,"Type":3,"Method":2,"Value":1,"Condition":0},
    {"Id":11,"Type":181,"Method":2,"Value":1,"Condition":25,"SkillCategory":700},
    {"Id":12,"Type":262,"Method":4,"Value":1,"Condition":25,"SkillCategory":700},
    {"Id":13,"Type":209,"Method":4,"Value":1,"Condition":0,"SkillCategory":700,"AlsoCategory":701},
    {"Id":14,"Type":240,"Method":2,"Value":1,"Condition":0,"SkillCategory":700,"AbnormalityKind":13},
    {"Id":15,"Type":206,"Method":4,"Value":1,"Condition":0}]"#;

const ABNORMALITIES: &str = r#"[
    {"Id":88000012,"Kind":12,"DurationMs":100,"IsBuff":true,"CooldownResets":[700]},
    {"Id":88000013,"Kind":13,"DurationMs":10000,"IsBuff":true,"Shield":2500},
    {"Id":88000015,"Kind":15,"DurationMs":5000,"IsBuff":true,
     "SkillEffects":[{"Type":104,"Method":3,"Value":0.5}]}]"#;

/// Two like it, but only the first has category 701.
const SKILLS: &str = r#"[
    {"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
     "DamageMultiplier":1.0,"StageDurationsMs":[100]},
    {"TemplateId":10101,"SkillId":20100,"Categories":[700,701],"PhysicalFactor":1.0,
     "StageDurationsMs":[100],"CooldownMs":60000,
     "Impacts":[{"DelayMs":0,"Power":10.0,"Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]},
    {"TemplateId":10101,"SkillId":30100,"Categories":[700],"PhysicalFactor":1.0,
     "StageDurationsMs":[100],
     "Impacts":[{"DelayMs":0,"Power":10.0,"Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]}]"#;

const CLASS_SKILLS: &str = r#"{"0":[
    {"SkillId":10100,"IsActive":true,"RequiredLevel":1,"Race":-1,"Gender":-1,"AutoLearn":true},
    {"SkillId":20100,"IsActive":true,"RequiredLevel":1,"Race":-1,"Gender":-1,"AutoLearn":true},
    {"SkillId":30100,"IsActive":true,"RequiredLevel":1,"Race":-1,"Gender":-1,"AutoLearn":true}]}"#;

struct World {
    path: PathBuf,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

/// Alice, a Warrior of `level` with 150 money and two items that clear a page.
async fn world(level: i32, connections: usize) -> World {
    world_with(level, 1, connections).await
}

/// The same with a monster of `hp` before Alice.
async fn world_with(level: i32, hp: i64, connections: usize) -> World {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "UPDATE characters SET level={level}, money=150 WHERE id=1;
             INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (900,1,{RESET_ITEM},0,0,2), ({POINT},1,{POINT},0,1,2),
                ({EXP},1,{EXP},0,2,2), ({DAY},1,{DAY},0,3,2);"
        ))
        .unwrap();
    for (name, text) in [
        ("ep.json", EP),
        (
            "npcs.tsv",
            &format!(
                "header\n3035\t1003\t31\t65\t{hp}\t1\t0\tShade{}\t0\t100{}\t\t0\t0\t0\t0\t0\t1\n",
                "\t0".repeat(6),
                "\t0".repeat(4),
            ),
        ),
        ("passivities.json", PASSIVITIES),
        ("abnormalities.json", ABNORMALITIES),
        ("class_skills.json", CLASS_SKILLS),
        ("player_skills.json", SKILLS),
        (
            "gameplay.json",
            &format!(
                r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":3035,"TemplateId":1003}},"Name":"Shade",
                "Level":65,"MaxHp":{hp},"Exp":0,"Behavior":{{"RespawnMs":600000}},
                "Spawns":[{{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}}]}}]}}"#
            ),
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, connections).await;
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

    fn copies(&self, item: u32) -> u32 {
        let store = Store::open(&self.path).unwrap();
        let bag = store.items(1, tera_database::Container::Inventory).unwrap();
        let copies = bag.iter().filter(|held| held.template == item);
        copies.map(|held| held.amount).sum()
    }

    /// Money, and items that clear a page.
    fn wealth(&self) -> (i64, u32) {
        let store = Store::open(&self.path).unwrap();
        (store.money(1).unwrap(), self.copies(RESET_ITEM))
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
    consume(client, RESET_ITEM, 900).await
}

async fn consume(client: &mut TestClient, item: u32, instance: u64) -> Vec<Vec<u8>> {
    let request = C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item,
        DbId: instance,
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

#[tokio::test]
async fn experience_brings_levels_within_the_limit_of_the_day() {
    let world = world(65, 1).await;
    let (mut alice, _) = world.enter().await;
    let frames = console(&mut alice, "/@add_epexp 100").await;
    let news: S_PLAYER_CHANGE_EP = last(&frames);
    let raw = news.encode().unwrap();
    let int = |at: usize| i32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
    assert_eq!(raw.len(), 41);
    // Gained, all of it, the level, and today out of its limit.
    assert_eq!((int(4), int(8), int(16)), (100, 401, 4));
    assert_eq!((int(20), int(24)), (100, 500));
    assert_eq!((raw[28], int(29)), (0, 4));
    let share = |at: usize| f32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
    assert_eq!((share(33), share(37)), (1.0, 1.0));
    alice
        .write(frame(opcode::C_LOAD_EP_INFO, &[]).unwrap())
        .await;
    let info = alice.receive_next::<S_LOAD_EP_INFO>().await;
    assert_eq!((info.GainedToday, info.DailyLimit), (100, 500));

    // A fresh day is asked for once there is something to forget.
    let frames = consume(&mut alice, DAY, DAY.into()).await;
    let info: S_LOAD_EP_INFO = last(&frames);
    assert_eq!((info.Exp, info.GainedToday, info.DailyLimit), (401, 0, 500));
    let frames = consume(&mut alice, DAY, DAY.into()).await;
    assert!(says(&frames, "SMT_EP_CANT_USE_RESET_EP_ITEM"));
    assert_eq!(world.copies(DAY), 1);

    // Points for good.
    let frames = consume(&mut alice, POINT, POINT.into()).await;
    let points: S_CHANGE_EP_POINT = last(&frames);
    assert_eq!((points.Points, points.Gained), (5, 1));
    assert_eq!((world.copies(POINT), world.store().extra_points), (1, 1));

    // The last level ends the experience, and then the item stays.
    let frames = consume(&mut alice, EXP, EXP.into()).await;
    let news: S_PLAYER_CHANGE_EP = last(&frames);
    assert_eq!((news.Exp, news.Level, news.Points), (500, 5, 7));
    assert!(news.LevelUp);
    let frames = consume(&mut alice, EXP, EXP.into()).await;
    assert!(says(&frames, "SMT_EP_CANT_USE_ITEM_BY_EP_LEVEL_MAX"));
    assert_eq!(world.copies(EXP), 1);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_kill_gives_experience_to_those_who_have_begun() {
    for (level, wanted) in [(64, None), (65, Some((500, 5)))] {
        let world = world(level, 1).await;
        let (mut alice, _) = world.enter().await;
        let swing = C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16280.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        };
        alice.send(swing).await;
        let mut frames = Vec::new();
        while all::<S_PLAYER_CHANGE_EXP>(&frames).is_empty() {
            frames.push(alice.read().await);
        }
        frames.extend(alice.frames_so_far().await);
        let news = all::<S_PLAYER_CHANGE_EP>(&frames);
        let news = news.last().map(|news| (news.Exp, news.Level));
        assert_eq!(news, wanted, "level {level}");
        drop(alice);
        world.server.await.unwrap();
    }
}

/// Casts `skill` at the monster and returns all that came of it.
async fn cast(client: &mut TestClient, skill: u64) -> Vec<Vec<u8>> {
    let request = C_START_SKILL {
        SkillId: (1u64 << 28) | skill,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    client.send(request).await;
    let mut frames = Vec::new();
    while all::<S_ACTION_END>(&frames).is_empty() {
        frames.push(client.read().await);
    }
    frames.extend(client.frames_so_far().await);
    frames
}

fn buffs(frames: &[Vec<u8>]) -> Vec<(u32, i64)> {
    let begun: Vec<S_ABNORMALITY_BEGIN> = all(frames);
    begun.iter().map(|it| (it.Id, it.Duration)).collect()
}

#[tokio::test]
async fn attack_of_perks_goes_through_the_skill() {
    let mut damage = Vec::new();
    for level in 0..3 {
        let world = world_with(65, 2_000_000_000, 1).await;
        let (mut alice, _) = world.enter().await;
        if level > 0 {
            open(&mut alice).await;
            assert!(learn(&mut alice, &[(STRIKE, level)]).await.1);
        }
        let hits = cast(&mut alice, 30100).await;
        let hit: S_EACH_SKILL_RESULT = last(&hits);
        assert!(!hit.Crit);
        damage.push(hit.Value);
        drop(alice);
        world.server.await.unwrap();
    }
    let (one, two) = (damage[1] - damage[0], damage[2] - damage[0]);
    // Half of the 9,762 of a Warrior, times a power of 10, against a defence of 100.
    assert_eq!(one, 488, "{damage:?}");
    assert!((two - 2 * one).abs() <= 1, "{damage:?}");
}

#[tokio::test]
async fn perks_answer_casts_kills_and_a_resurrection() {
    let world = world(65, 1).await;
    let (mut alice, _) = world.enter().await;
    open(&mut alice).await;
    let all_of_them = [(RELOAD, 1), (SHIELD, 1), (PHOENIX, 1)];
    assert!(learn(&mut alice, &all_of_them).await.1);
    // The kill ends the cooldown the cast began, and the cast brought a shield.
    let frames = cast(&mut alice, 20100).await;
    assert!(buffs(&frames).contains(&(88_000_013, 10_000)));
    let cooldowns: Vec<S_START_COOLTIME_SKILL> = all(&frames);
    let times: Vec<_> = cooldowns.iter().map(|it| it.Milliseconds).collect();
    assert_eq!(times, [60_000, 0]);

    // After a death it takes less damage for a while.
    console(&mut alice, "/@killme").await;
    let frames = console(&mut alice, "/@resurrection").await;
    assert!(
        buffs(&frames).contains(&(88_000_015, 5_000)),
        "{:?}",
        buffs(&frames)
    );
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_perk_lengthens_what_another_brings_with_the_same_skill() {
    let world = world_with(65, 2_000_000_000, 1).await;
    let (mut alice, _) = world.enter().await;
    open(&mut alice).await;
    assert!(learn(&mut alice, &[(SHIELD, 1), (LONGER, 1)]).await.1);
    // It asks for both categories.
    assert!(buffs(&cast(&mut alice, 30100).await).is_empty());
    let frames = cast(&mut alice, 20100).await;
    assert_eq!(buffs(&frames), [(88_000_013, 12_000)]);
    drop(alice);
    world.server.await.unwrap();
}
