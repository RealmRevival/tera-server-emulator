// SPDX-License-Identifier: AGPL-3.0-only

//! Vanguard requests: handed out by level, credited by kills, paid once, and limited by day and
//! week.

use super::*;
use tera_database::Container;

/// The hunt with full pay, and the one that takes its place after the day's limit.
const HUNT: i32 = 800030;
const LESS: i32 = 810030;
/// The same with enhancement points for those who have some.
const HIGH: i32 = 800060;
/// The hunt of the next levels.
const LATER: i32 = 800031;
/// Its monsters stand where no journey leads.
const CLOSED: i32 = 98311;
/// Asks for ten fish, from level 65 on.
const FISH: i32 = 98351;
/// Asks for two plants, another one for plants that grow nowhere, and one of a festival.
const PLANTS: i32 = 98359;
const NO_PLANTS: i32 = 98360;
const FESTIVAL: i32 = 7001;
const PLANT: i32 = 815;
const SHELL: u32 = 46_734;
/// The item level [`HUNT`] asks for. A sword alone gives 115, nothing at all 0.
const ITEM_LEVEL: f32 = 50.0;
const SWORD: i32 = 30_000;
/// A cast of five seconds that reaches nobody.
const LONG_CAST: u64 = 10_200;
/// More than one swing takes.
const HP: i64 = 40_000;
const BOX: u32 = 98309;
const BADGE: u32 = 366;
const VANGUARD: i32 = 609;
const DAY: i64 = 86_400;
/// 2026-12-22, 12:00 UTC, a Tuesday.
const NOON: i64 = 1_797_940_800;

const QUESTS: &str = r#"[
    {"QuestId":800030,"IsMission":false,"Title":"Hunt Basilisks","Tasks":[
        {"Id":1,"NextId":2,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":3,"TemplateId":300811}],"RequiredCount":2}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":800060,"IsMission":false,"Title":"Hunt Basilisks","Tasks":[
        {"Id":1,"NextId":2,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":3,"TemplateId":300811}],"RequiredCount":2}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":810030,"IsMission":false,"Title":"Hunt Basilisks","Tasks":[
        {"Id":1,"NextId":2,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":3,"TemplateId":300811}],"RequiredCount":2}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":800031,"IsMission":false,"Title":"Clean Up","Tasks":[
        {"Id":1,"NextId":2,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":3,"TemplateId":300811}],"RequiredCount":9}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":98311,"IsMission":false,"Title":"Echoes of Aranea","Tasks":[
        {"Id":1,"NextId":2,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":569,"TemplateId":1000}],"RequiredCount":1}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":98351,"IsMission":false,"Title":"Fishing! So much fun!","Tasks":[
        {"Id":1,"NextId":2,"Kind":25,"Objectives":[{"RequiredCount":10}]},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]},
    {"QuestId":98359,"IsMission":false,"Title":"Gathering at Exodor Fishery","Tasks":[
        {"Id":1,"NextId":2,"Kind":5,"Objectives":[
            {"RequiredCount":2,"CollectionId":815,"ItemId":46734}],
            "GrantedItems":[{"ItemId":46734,"Amount":2}]},
        {"Id":2,"Kind":7,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":2,"ItemId":46734}],
            "ConsumedItems":[{"ItemId":46734,"Amount":2}]}]},
    {"QuestId":98360,"IsMission":false,"Title":"Collect Taproots","Tasks":[
        {"Id":1,"NextId":2,"Kind":5,"Objectives":[
            {"RequiredCount":2,"CollectionId":52,"ItemId":71425}],
            "GrantedItems":[{"ItemId":71425,"Amount":2}]},
        {"Id":2,"Kind":7,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":2,"ItemId":71425}],
            "ConsumedItems":[{"ItemId":71425,"Amount":2}]}]},
    {"QuestId":7001,"IsMission":false,"Title":"Collect Sarberries","Tasks":[
        {"Id":1,"NextId":2,"Kind":5,"Objectives":[
            {"RequiredCount":2,"CollectionId":815,"ItemId":46734}],
            "GrantedItems":[{"ItemId":46734,"Amount":2}]},
        {"Id":2,"Kind":7,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":2,"ItemId":46734}],
            "ConsumedItems":[{"ItemId":46734,"Amount":2}]}]},
    {"QuestId":800050,"IsMission":false,"Title":"Win in Kumas Royale","Tasks":[
        {"Id":1,"NextId":2,"Kind":0},
        {"Id":2,"Kind":1,"Objectives":[
            {"Targets":[{"HuntingZoneId":9999,"TemplateId":9999}],"RequiredCount":1}]}]}
]"#;

fn request(id: i32, category: i32, full_pay: bool, levels: [i32; 3], pay: &str) -> String {
    let [low, high, keep] = levels;
    let item_level = if id == HUNT { ITEM_LEVEL } else { 0.0 };
    format!(
        r#"{{"Id":{id},"Kind":"Field","QuestId":{id},"Category":{category},"FullPay":{full_pay},
        "Repeats":true,"ItemLevel":{item_level:?},"MinLevel":{low},"MaxLevel":{high},"KeepLevel":{keep},
        "Places":[{{"Id":3,"ZoneId":5,"X":17000.0,"Y":1253.0,"Z":-4410.0}}],"Pay":[{pay}]}}"#
    )
}

/// The data of the client, with one report a day and one a week.
fn vanguard() -> String {
    let pay = format!(
        r#"{{"Kind":"Exp","ItemId":20000001,"Amount":500}},
        {{"Kind":"Money","ItemId":20000000,"Amount":60000}},
        {{"Kind":"Item","ItemId":{BOX},"Amount":3}},
        {{"Kind":"ElitePointExp","ItemId":20000018,"Amount":60}},
        {{"Kind":"SkillPolishingExp","ItemId":20000023,"Amount":250}},
        {{"Kind":"Reputation","ItemId":20000008,"Amount":40,"Reputation":{VANGUARD}}}"#
    );
    let less = r#"{"Kind":"Money","ItemId":20000000,"Amount":100}"#;
    let requests = [
        request(HUNT, HUNT, true, [20, 22, 23], &pay),
        request(LESS, HUNT, false, [20, 22, 23], less),
        request(HIGH, HIGH, true, [65, 70, 0], &pay),
        request(LATER, LATER, true, [23, 25, 26], less),
        request(800050, 800050, true, [20, 25, 0], less),
        request(CLOSED, CLOSED, true, [20, 25, 0], less),
        request(FISH, FISH, true, [65, 0, 0], less),
        request(PLANTS, PLANTS, true, [50, 59, 0], less),
        request(NO_PLANTS, NO_PLANTS, true, [50, 59, 0], less),
        request(FESTIVAL, FESTIVAL, true, [50, 59, 0], less),
    ]
    .join(",");
    let letter = |title| format!(r#"{{"Sender":"Vanguard Request","Title":"{title}","Body":""}}"#);
    format!(
        r#"{{"FromLevel":20,"Reputation":{VANGUARD},"ResetWeekday":2,
        "Limits":[{{"MinLevel":10,"MaxLevel":70,
            "Total":1,"Dungeons":1,"Battlegrounds":1,"Fields":1}}],
        "WeeklyBonuses":[{{"MinLevel":20,"MaxLevel":70,"Goal":1,
            "Items":[{{"ItemId":{BADGE},"Amount":1}},{{"ItemId":6550,"Amount":10}}]}}],
        "PayLetter":{},"BonusLetter":{},"Requests":[{requests}]}}"#,
        letter("Rewards"),
        letter("Weekly Bonus"),
    )
}

struct World {
    db: Database,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

impl World {
    /// Characters of these levels, and a basilisk that one swing kills at each of `packs`.
    async fn new(levels: [i32; 2], packs: &[f32], connections: usize) -> Self {
        Self::with_hp(levels, packs, connections, 1).await
    }

    async fn with_hp(levels: [i32; 2], packs: &[f32], connections: usize, hp: i64) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        let sql = rusqlite::Connection::open(&path).unwrap();
        sql.busy_timeout(Duration::from_secs(5)).unwrap();
        for (id, level) in (1..).zip(levels) {
            sql.execute("UPDATE characters SET level=?2 WHERE id=?1", (id, level))
                .unwrap();
            sql.execute(
                "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                 VALUES (?1,?2,?3,1,1)",
                (id, SWORD, Container::Equipment as u32),
            )
            .unwrap();
        }
        let write = |name: &str, text: &str| {
            put(&temp, name, text);
        };
        write("quests.json", QUESTS);
        write(
            "quest_collections.json",
            &format!(
                r#"[{{"TemplateId":{PLANT},"Locations":[
                    {{"ZoneId":5,"X":16270.0,"Y":1253.0,"Z":-4410.0}},
                    {{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}}]}}]"#
            ),
        );
        write(
            "reputations.json",
            r#"[{"Id":609,"Group":3,"Grade":6,"MostPoints":20000}]"#,
        );
        write("vanguard.json", &vanguard());
        write("ep.json", super::ep::EP);
        write(
            "abnormalities.json",
            r#"[{"Id":901,"DurationMs":3600000,"IsBuff":true,"TooltipValues":[
                {"EffectType":42,"Value":1.5},{"EffectType":289,"Value":2.0},
                {"EffectType":47,"Value":1.1},{"EffectType":47,"Value":1.1},
                {"EffectType":41,"Value":3.0},{"EffectType":23,"Value":3.0}]}]"#,
        );
        write(
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
                "DamageMultiplier":1.0,"StageDurationsMs":[100]},
                {"TemplateId":10101,"SkillId":10200,"AttackRange":1.0,"AttackAngle":360.0,
                "DamageMultiplier":1.0,"StageDurationsMs":[5000]}]"#,
        );
        let spawns: Vec<String> = packs
            .iter()
            .map(|x| format!(r#"{{"ZoneId":5,"X":{x},"Y":1253.0,"Z":-4410.0}}"#))
            .collect();
        write(
            "gameplay.json",
            &format!(
                r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":3,"TemplateId":300811}},
                    "Name":"Basilisk","Level":20,"MaxHp":{hp},"Exp":0,
                    "Behavior":{{"RespawnMs":600000}},"Spawns":[{}]}},
                    {{"Npc":{{"HuntingZoneId":569,"TemplateId":1000}},"Name":"Aranea",
                    "Level":68,"MaxHp":1,"Exp":0,
                    "Spawns":[{{"ZoneId":9069,"X":0.0,"Y":0.0,"Z":0.0}}]}}]}}"#,
                spawns.join(",")
            ),
        );
        let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        catalog
            .load_gameplay_rules(&temp.path().join("gameplay.json"))
            .unwrap();
        let (address, server) =
            host_test_world(db.clone(), Arc::new(catalog), None, connections).await;
        db.lock().clock().stop(NOON);
        Self {
            db,
            address,
            server,
            _temp: temp,
        }
    }

    /// Enters the world. Returns the client and all it was sent about requests.
    async fn enter(&self, account: &str, id: i32) -> (TestClient, Vec<Vec<u8>>) {
        let mut client = TestClient::select(self.address, account, id).await;
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        let mut frames = Vec::new();
        loop {
            let packet = client.read().await;
            // The greeting comes last.
            if field_u16(&packet, 2).unwrap() == opcode::S_CHAT {
                break;
            }
            frames.push(packet);
        }
        frames.extend(client.frames_so_far().await);
        let journals: Vec<S_QUEST_INFO> = all(&frames);
        assert!(journals.iter().all(|journal| journal.Quests.is_empty()));
        (client, frames)
    }

    async fn alice(&self) -> (TestClient, Vec<Vec<u8>>) {
        self.enter("first", 1).await
    }

    fn copies(&self, owner: i32, item: u32) -> u32 {
        let items = self.db.lock().items(owner, Container::Inventory).unwrap();
        let copies = items.iter().filter(|held| held.template == item);
        copies.map(|held| held.amount).sum()
    }

    fn money(&self, owner: i32) -> i64 {
        self.db.lock().money(owner).unwrap()
    }

    /// Points for the Vanguard and polishing experience of `owner`.
    fn points(&self, owner: i32) -> Vec<(i32, i32)> {
        self.db.lock().reputations(owner).unwrap()
    }
}

fn one<P: Packet>(frames: &[Vec<u8>]) -> P {
    let mut found = all(frames);
    assert_eq!(found.len(), 1, "{}", P::OPCODE);
    found.remove(0)
}

/// No answer at all. Only the end of a fight may come at any time: `S_HIDE_HP` takes the bar of
/// a monster away and `S_USER_STATUS` ends the combat stance.
fn silent(frames: &[Vec<u8>]) -> bool {
    let kinds = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    let others: Vec<_> = kinds
        .filter(|kind| ![opcode::S_HIDE_HP, opcode::S_USER_STATUS].contains(kind))
        .collect();
    if !others.is_empty() {
        eprintln!("not silent: opcodes {others:?}");
    }
    others.is_empty()
}

fn ids(added: &S_ADD_NEW_EVENT_MATCHING_QUEST) -> Vec<i32> {
    added.Requests.iter().map(|entry| entry.Request).collect()
}

async fn window(client: &mut TestClient) -> S_AVAILABLE_EVENT_MATCHING_LIST {
    client
        .send(C_AVAILABLE_EVENT_MATCHING_LIST { Show: true })
        .await;
    client.receive_next().await
}

/// `(request, done, wanted, ready)` of each entry.
fn entries(list: &S_AVAILABLE_EVENT_MATCHING_LIST) -> Vec<(i32, i32, i32, bool)> {
    list.Requests
        .iter()
        .map(|entry| {
            let goal = &entry.Goals[0];
            (entry.Request, goal.Count, goal.Required, entry.Ready)
        })
        .collect()
}

/// Kills what stands within reach of `x`.
async fn swing(client: &mut TestClient, x: f32) {
    cast(client, 10_100, x).await;
}

async fn cast(client: &mut TestClient, skill: u64, x: f32) {
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | skill,
            X: x - 20.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: x,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
}

async fn report(client: &mut TestClient, request: i32) -> Vec<Vec<u8>> {
    client
        .send(C_COMPLETE_DAILY_EVENT { Request: request })
        .await;
    client.frames_so_far().await
}

async fn collect(client: &mut TestClient) -> Vec<Vec<u8>> {
    client.send(C_COMPLETE_EXTRA_EVENT { Daily: false }).await;
    client.frames_so_far().await
}

/// Swings once and reads until the swing is over and a frame of this `kind` was there.
async fn swing_until(client: &mut TestClient, x: f32, kind: u16) -> Vec<Vec<u8>> {
    swing(client, x).await;
    let mut frames = Vec::new();
    let mut missing = vec![kind, opcode::S_ACTION_END];
    while !missing.is_empty() {
        let packet = client.read().await;
        let code = field_u16(&packet, 2).unwrap();
        missing.retain(|&missing| missing != code);
        frames.push(packet);
    }
    frames
}

/// Swings until the request is ready to be reported.
async fn slay(client: &mut TestClient) {
    loop {
        swing(client, 16280.0).await;
        let frames = client.frames_so_far().await;
        if !all::<S_COMPLETE_EVENT_MATCHING_QUEST>(&frames).is_empty() {
            return;
        }
    }
}

/// Reads until the request is ready to be reported.
async fn until_ready(client: &mut TestClient) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    loop {
        let packet = client.read().await;
        let ready = field_u16(&packet, 2).unwrap() == opcode::S_COMPLETE_EVENT_MATCHING_QUEST;
        frames.push(packet);
        if ready {
            return frames;
        }
    }
}

#[tokio::test]
async fn a_request_pays_experience_for_enhancement_points() {
    let world = World::new([65, 1], &[16280.0, 16290.0], 1).await;
    let (mut alice, _) = world.alice().await;
    let list = window(&mut alice).await;
    let high = list.Requests.iter().find(|entry| entry.Request == HIGH);
    let high = high.expect("the request of level 65");
    assert!(
        high.Pay
            .iter()
            .any(|pay| (pay.Item, pay.Amount) == (20_000_018, 60))
    );
    slay(&mut alice).await;
    let paid = report(&mut alice, HIGH).await;
    let news = one::<S_PLAYER_CHANGE_EP>(&paid);
    assert_eq!((news.Gained, news.Exp, news.GainedToday), (180, 481, 180));
    assert_eq!(world.db.lock().ep(1).unwrap().exp, 481);
    // It is paid once.
    let again = report(&mut alice, HIGH).await;
    assert!(all::<S_PLAYER_CHANGE_EP>(&again).is_empty());
    assert_eq!(world.db.lock().ep(1).unwrap().exp, 481);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn boosts_raise_the_points_of_a_request_but_not_its_gold() {
    let world = World::new([65, 1], &[16280.0, 16290.0], 1).await;
    let (mut alice, _) = world.alice().await;
    kit::console(&mut alice, "/@abnormality 901 3600000").await;
    assert_eq!(alice.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 901);
    slay(&mut alice).await;
    let before = world.money(1);
    let paid = report(&mut alice, HIGH).await;
    assert_eq!(one::<S_PLAYER_CHANGE_EP>(&paid).Gained, 360);
    assert_eq!(world.points(1), [(VANGUARD, 60)]);
    assert_eq!(world.db.lock().skill_polishing(1).unwrap().exp, 275);
    assert_eq!(one::<S_PLAYER_CHANGE_EXP>(&paid).GainedTotalExp, 500);
    assert_eq!(world.money(1) - before, 60_000);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_hunt_alone_fills_pays_once_and_brings_the_reduced_request() {
    let world = World::new([20, 1], &[16280.0, 16290.0], 1).await;
    let (mut alice, entry) = world.alice().await;
    // Left out: a battleground, a dungeon without a way in, and a hunt for higher levels.
    assert_eq!(ids(&one(&entry)), [HUNT]);

    let list = window(&mut alice).await;
    assert!(list.Show && !list.LimitReached && list.WeeklyBonusOpen);
    assert_eq!(entries(&list), [(HUNT, 0, 2, false)]);
    // Experience for enhancement points is not promised below level 65.
    let pay: Vec<(u32, i64)> = list.Requests[0]
        .Pay
        .iter()
        .map(|pay| (pay.Item, pay.Amount))
        .collect();
    assert_eq!(
        pay,
        [
            (20_000_001, 500),
            (20_000_000, 60_000),
            (BOX, 3),
            (20_000_023, 250),
            (20_000_008, 40)
        ]
    );
    assert_eq!((list.Today, list.Limit, list.WeekGoal), (0, 1, 1));
    // The day ends at 07:00, the week with this day.
    assert_eq!((list.SecondsToDay, list.SecondsToWeek), (68_400, 68_400));
    assert_eq!(list.WeeklyBonus.len(), 2);
    assert!(silent(&report(&mut alice, HUNT).await), "nothing is done");

    let frames = swing_until(&mut alice, 16280.0, opcode::S_COMPLETE_EVENT_MATCHING_QUEST).await;
    let progress: Vec<S_EVENT_QUEST_SUMMARY> = all(&frames);
    let counts: Vec<_> = progress
        .iter()
        .map(|entry| (entry.Counts[0].Count, entry.Task, entry.Ready, entry.Kind))
        .collect();
    assert_eq!(counts, [(1, 1, false, 2), (2, 2, true, 2)]);
    // It never is a quest for the client.
    assert!(all::<S_UPDATE_QUEST>(&frames).is_empty());
    assert!(all::<S_QUEST_INFO>(&frames).is_empty());
    assert_eq!(entries(&window(&mut alice).await), [(HUNT, 2, 2, true)]);

    let money = world.money(1);
    let paid = report(&mut alice, HUNT).await;
    assert_eq!(one::<S_REMOVE_EVENT_MATCHING_QUEST>(&paid).Quest, HUNT);
    assert_eq!(one::<S_PLAYER_CHANGE_EXP>(&paid).GainedTotalExp, 500);
    let points = one::<S_UPDATE_NPCGUILD>(&paid);
    assert_eq!((points.Reputation, points.Points), (VANGUARD, 40));
    assert_eq!(one::<S_SEND_CHANGE_REPUTATION_POINT>(&paid).Gained, 40);
    assert_eq!(one::<S_RP_SKILL_POLISHING_EXP_INFO>(&paid).Exp, 250);
    assert!(says(
        &paid,
        "SMT_RECEIVE_DAILY_PLAY_GUIDE_COMPENSATION_TO_INVENTORY"
    ));
    assert!(says(&paid, "SMT_PLAY_GUIDE_TODAY_COMPLETE"));
    assert_eq!(ids(&one(&paid)), [LESS]);
    let bonus = one::<S_UPDATE_EVENT_MATCHING_BONUS_INFO>(&paid);
    assert_eq!((bonus.Reports, bonus.Goal, bonus.Open), (1, 1, true));
    assert_eq!(world.money(1), money + 60_000);
    assert_eq!(world.copies(1, BOX), 3);

    assert!(silent(&report(&mut alice, HUNT).await), "paid already");
    let list = window(&mut alice).await;
    assert_eq!(entries(&list), [(LESS, 0, 2, false)]);
    assert_eq!((list.Today, list.TodayFields, list.Points), (1, 1, 40));
    assert!(list.LimitReached);

    let bonus = collect(&mut alice).await;
    assert!(says(
        &bonus,
        "SMT_RECEIVE_DAILY_PLAY_GUIDE_EXTRA_REWARD_PLURAL_TO_INVENTORY"
    ));
    assert!(!one::<S_UPDATE_EVENT_MATCHING_BONUS_INFO>(&bonus).Open);
    assert!(silent(&collect(&mut alice).await));
    assert_eq!((world.copies(1, BADGE), world.copies(1, 6550)), (1, 10));

    alice
        .send(C_NPCGUILD_LIST {
            Name: "Alice".into(),
            ..Default::default()
        })
        .await;
    let known = alice.receive_next::<S_NPCGUILD_LIST>().await;
    assert_eq!(known.GameId, player_game_id(1));
    let known = &known.Reputations[0];
    assert_eq!((known.Reputation, known.Points), (VANGUARD, 40));
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_party_shares_the_kills_and_each_member_is_paid_for_its_own_request() {
    let world = World::with_hp([20, 22], &[16280.0, 16290.0], 2, HP).await;
    let (mut alice, _) = world.alice().await;
    let (mut boris, _) = world.enter("second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    // Both strike both monsters, whoever kills them.
    swing(&mut boris, 16280.0).await;
    boris.frames_so_far().await;
    slay(&mut alice).await;
    until_ready(&mut boris).await;

    let before = (world.money(1), world.money(2));
    report(&mut boris, HUNT).await;
    assert_eq!(world.money(1), before.0);
    assert_eq!(world.money(2), before.1 + 60_000);
    assert_eq!(entries(&window(&mut alice).await), [(HUNT, 2, 2, true)]);
    report(&mut alice, HUNT).await;
    assert_eq!(world.money(1), before.0 + 60_000);
    assert_eq!((world.copies(1, BOX), world.copies(2, BOX)), (3, 3));
    drop(alice);
    drop(boris);
    world.server.await.unwrap();
}

/// Members of one guild strike the same monsters: each death counts once for its quest, and both
/// of them contributed.
#[tokio::test]
async fn a_monster_counts_once_for_the_quest_of_a_guild() {
    let world = World::with_hp([20, 22], &[16280.0, 16290.0], 2, HP).await;
    rusqlite::Connection::open(world._temp.path().join("test.db"))
        .unwrap()
        .execute_batch(
            "INSERT INTO guilds(id, name, name_key, leader_id, founded)
                 VALUES (7, 'Hunters', 'hunters', 1, 5);
             INSERT INTO guild_ranks(guild_id, id, name) VALUES (7, 1, 'Master');
             INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (1, 7, 1), (2, 7, 1);",
        )
        .unwrap();
    let now = world.db.lock().clock().now();
    let accepted = world.db.lock().accept_guild_quest(1, 10_002, |_| 0, now);
    assert_eq!(accepted.unwrap(), Ok(7));
    let (mut alice, _) = world.alice().await;
    let (mut boris, _) = world.enter("second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    swing(&mut boris, 16280.0).await;
    boris.frames_so_far().await;
    slay(&mut alice).await;
    until_ready(&mut boris).await;
    let guild = world.db.lock().guild(7).unwrap().unwrap();
    let given: Vec<i64> = guild.members.iter().map(|one| one.contribution).collect();
    assert_eq!(given, [448, 448]);
    let board = world.db.lock().guild_quest_board(7, 1, now).unwrap();
    assert_eq!(board.running[0].value, 2);
    drop(alice);
    drop(boris);
    world.server.await.unwrap();
}

/// What a party member does while the other one kills the monsters.
#[derive(Clone, Copy, Debug)]
enum Member {
    /// Strikes them once and goes far away.
    Leaves,
    /// Strikes them once and dies.
    Dies,
    /// Stands next to them.
    Watches,
}

#[tokio::test]
async fn a_member_shares_the_kills_it_took_part_in_however_far_away_and_even_dead() {
    for member in [Member::Leaves, Member::Dies, Member::Watches] {
        let world = World::with_hp([20, 22], &[16280.0, 16290.0], 2, HP).await;
        let (mut alice, _) = world.alice().await;
        let (mut boris, _) = world.enter("second", 2).await;
        form_party(&mut alice, &mut boris, "Boris").await;
        // She keeps the monsters in the fight. They forget who struck them when it ends.
        swing_until(&mut alice, 16280.0, opcode::S_EACH_SKILL_RESULT).await;
        if !matches!(member, Member::Watches) {
            swing(&mut boris, 16280.0).await;
            boris.frames_so_far().await;
        }
        match member {
            Member::Leaves => move_to(&mut boris, 60_000.0).await,
            Member::Dies => {
                let command = C_CHAT {
                    Message: "/@killme".into(),
                    Channel: 0,
                };
                boris.send(command).await;
                while boris.receive_next::<S_CREATURE_LIFE>().await.Alive {}
            }
            Member::Watches => {}
        }
        slay(&mut alice).await;
        // What he gets for the kill comes before the window.
        boris.frames_so_far().await;
        let wanted = match member {
            Member::Leaves | Member::Dies => (HUNT, 2, 2, true),
            Member::Watches => (HUNT, 0, 2, false),
        };
        assert_eq!(entries(&window(&mut boris).await), [wanted], "{member:?}");
        drop(alice);
        drop(boris);
        world.server.await.unwrap();
    }
}

#[tokio::test]
async fn a_sword_taken_off_costs_only_a_hunt_that_was_not_begun() {
    let world = World::new([20, 20], &[16280.0], 2).await;
    let undress = |id| C_UNEQUIP_ITEM {
        GameId: player_game_id(id),
        ProfileSlot: 1,
        InvenSlot: u32::MAX,
        ..Default::default()
    };
    let (mut alice, _) = world.alice().await;
    alice.send(undress(1)).await;
    assert_eq!(entries(&window(&mut alice).await), []);
    drop(alice);

    let (mut boris, _) = world.enter("second", 2).await;
    swing(&mut boris, 16280.0).await;
    let half = boris.receive_next::<S_EVENT_QUEST_SUMMARY>().await;
    assert_eq!(half.Counts[0].Count, 1);
    boris.send(undress(2)).await;
    assert_eq!(entries(&window(&mut boris).await), [(HUNT, 1, 2, false)]);
    drop(boris);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_request_for_fish_is_handed_out() {
    let world = World::new([65, 20], &[], 1).await;
    let (mut alice, _) = world.alice().await;
    assert_eq!(entries(&window(&mut alice).await), [(FISH, 0, 10, false)]);
    drop(alice);
    world.server.await.unwrap();
}

/// The report hands over what was gathered, or what is left of it. Nobody asks for plants that
/// grow nowhere, nor for those of a festival.
#[tokio::test]
async fn a_request_for_plants_takes_them_with_the_report() {
    let world = World::new([50, 20], &[], 1).await;
    let (mut alice, frames) = world.alice().await;
    assert_eq!(entries(&window(&mut alice).await), [(PLANTS, 0, 2, false)]);
    let plants: Vec<S_SPAWN_COLLECTION> = all(&frames);
    assert_eq!(plants.len(), 2);
    for (picked, plant) in (1..).zip(plants) {
        assert!(report(&mut alice, PLANTS).await.is_empty(), "not yet");
        let pick = C_COLLECTION_PICKSTART {
            GameId: plant.GameId,
        };
        alice.send(pick).await;
        assert_eq!(alice.receive_next::<S_COLLECTION_PICKEND>().await.Type, 3);
        let shown = alice.receive_next::<S_EVENT_QUEST_SUMMARY>().await;
        assert_eq!((shown.Counts[0].Count, shown.Ready), (picked, picked == 2));
    }
    alice.frames_so_far().await;
    assert_eq!(world.copies(1, SHELL), 2);
    // One is thrown away, which keeps nobody from reporting.
    let bag = world.db.lock().items(1, Container::Inventory).unwrap();
    let shells = bag.iter().find(|held| held.template == SHELL).unwrap();
    let away = C_DEL_ITEM {
        Slot: shells.position.slot,
        Amount: 1,
        ..Default::default()
    };
    alice.send(away).await;
    alice.receive_next::<S_ITEMLIST>().await;
    alice.frames_so_far().await;
    assert_eq!(world.copies(1, SHELL), 1);
    let before = world.money(1);
    // Two reports at once pay once.
    for _ in 0..2 {
        alice.send(C_COMPLETE_DAILY_EVENT { Request: PLANTS }).await;
    }
    let paid = alice.frames_so_far().await;
    assert_eq!(all::<S_REMOVE_EVENT_MATCHING_QUEST>(&paid).len(), 1);
    assert_eq!((world.copies(1, SHELL), world.money(1)), (0, before + 100));
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_full_bag_gets_its_pay_by_mail() {
    let world = World::new([20, 1], &[16280.0, 16290.0], 1).await;
    {
        let mut store = world.db.lock();
        let mut filler = 500;
        while store.grant_loot(1, filler, 1, 0).unwrap().is_some() {
            filler += 1;
        }
        store.set_reputation(1, VANGUARD, 19_970).unwrap();
    }
    let (mut alice, _) = world.alice().await;
    swing_until(&mut alice, 16280.0, opcode::S_COMPLETE_EVENT_MATCHING_QUEST).await;
    let paid = report(&mut alice, HUNT).await;
    assert!(says(&paid, "SMT_RECEIVE_DAILY_PLAY_GUIDE_COMPENSATION"));
    assert_eq!(one::<S_PARCEL_READ_RECV_STATUS>(&paid).Unread, 1);
    assert_eq!(world.copies(1, BOX), 0);
    let mails = world.db.lock().list_parcels(1).unwrap();
    assert_eq!(mails.len(), 1);
    assert_eq!(
        (mails[0].title.as_str(), mails[0].items[0].amount),
        ("Rewards", 3)
    );
    // The money and points do not wait for room, but ten points are above the maximum.
    assert_eq!(world.points(1), [(VANGUARD, 20_000)]);
    assert_eq!(one::<S_SEND_CHANGE_REPUTATION_POINT>(&paid).Gained, 30);
    assert!(says(&paid, "SMT_CANNOT_GAIN_REPUTATION_POINT_BY_MAXLIMIT"));

    let bonus = collect(&mut alice).await;
    assert!(says(
        &bonus,
        "SMT_RECEIVE_DAILY_PLAY_GUIDE_EXTRA_REWARD_PLURAL"
    ));
    let mails = world.db.lock().list_parcels(1).unwrap();
    assert_eq!((mails.len(), mails[0].items.len()), (2, 2));
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn progress_survives_relogs_and_forged_or_repeated_reports_pay_nothing() {
    let world = World::new([20, 20], &[16280.0, 17000.0], 5).await;
    let (mut alice, _) = world.alice().await;
    let money = world.money(1);
    for forged in [HUNT, LESS, LATER, 800050, 0, -1, 999_999] {
        assert!(silent(&report(&mut alice, forged).await), "{forged}");
    }
    assert!(silent(&collect(&mut alice).await), "no bonus yet");
    let frames = swing_until(&mut alice, 16280.0, opcode::S_EVENT_QUEST_SUMMARY).await;
    let half = one::<S_EVENT_QUEST_SUMMARY>(&frames);
    assert_eq!((half.Counts[0].Count, half.Ready), (1, false));
    assert!(silent(&report(&mut alice, HUNT).await));
    drop(alice);

    let (mut alice, entry) = world.alice().await;
    // The tracker shows what it showed before.
    let shown = one::<S_EVENT_QUEST_SUMMARY>(&entry);
    assert_eq!((shown.Request, shown.Counts[0].Count), (HUNT, 1));
    assert_eq!(entries(&window(&mut alice).await), [(HUNT, 1, 2, false)]);
    move_to(&mut alice, 16980.0).await;
    swing_until(&mut alice, 17000.0, opcode::S_COMPLETE_EVENT_MATCHING_QUEST).await;
    drop(alice);

    // Another character of the server has a request of its own.
    let (mut boris, _) = world.enter("second", 2).await;
    assert!(silent(&report(&mut boris, HUNT).await));
    drop(boris);

    let (mut alice, _) = world.alice().await;
    assert_eq!(entries(&window(&mut alice).await), [(HUNT, 2, 2, true)]);
    // Two reports in one breath.
    let twice = C_COMPLETE_DAILY_EVENT { Request: HUNT };
    alice.send(twice.clone()).await;
    alice.send(twice).await;
    let frames = alice.frames_so_far().await;
    assert_eq!(one::<S_REMOVE_EVENT_MATCHING_QUEST>(&frames).Quest, HUNT);
    assert_eq!(world.money(1), money + 60_000);
    drop(alice);

    let (mut alice, _) = world.alice().await;
    assert!(silent(&report(&mut alice, HUNT).await));
    assert_eq!(world.money(1), money + 60_000);
    assert_eq!(world.copies(1, BOX), 3);
    assert_eq!(window(&mut alice).await.Today, 1);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_new_day_brings_full_pay_back_and_wednesday_the_weekly_bonus() {
    let world = World::new([20, 1], &[16280.0, 16290.0], 1).await;
    let (mut alice, _) = world.alice().await;
    swing_until(&mut alice, 16280.0, opcode::S_COMPLETE_EVENT_MATCHING_QUEST).await;
    report(&mut alice, HUNT).await;
    collect(&mut alice).await;
    let clock = world.db.lock().clock();

    // One second before the reset nothing has changed.
    let reset = NOON + 19 * 3_600;
    clock.stop(reset - 1);
    let list = window(&mut alice).await;
    assert_eq!(entries(&list), [(LESS, 0, 2, false)]);
    assert_eq!((list.Today, list.SecondsToDay), (1, 1));

    clock.stop(reset);
    alice
        .send(C_AVAILABLE_EVENT_MATCHING_LIST { Show: false })
        .await;
    let frames = alice.frames_so_far().await;
    assert_eq!(one::<S_REMOVE_EVENT_MATCHING_QUEST>(&frames).Quest, LESS);
    assert_eq!(ids(&one(&frames)), [HUNT]);
    let list = one::<S_AVAILABLE_EVENT_MATCHING_LIST>(&frames);
    assert!(!list.Show && !list.LimitReached && list.WeeklyBonusOpen);
    assert_eq!((list.Today, list.Week), (0, 0));
    assert!(silent(&collect(&mut alice).await), "a new week");

    // A clock that goes back gives nothing again.
    clock.stop(NOON);
    let list = window(&mut alice).await;
    assert_eq!(entries(&list), [(HUNT, 0, 2, false)]);
    assert_eq!(world.copies(1, BADGE), 1);

    // One that had run a year ahead does not stop the days: the next one begins as usual.
    clock.stop(NOON + 365 * DAY);
    window(&mut alice).await;
    clock.stop(NOON);
    window(&mut alice).await;
    let ahead = |day| {
        let period = tera_database::RequestPeriod { day, week: 0 };
        let state = world.db.lock().request_state(1, period).unwrap();
        !state.new_day
    };
    // Days begin at 07:00 UTC.
    let today = (NOON - 7 * 3_600) / DAY;
    assert!(ahead(today) && !ahead(today + 1));

    // On Thursday the week goes on.
    clock.stop(reset + DAY);
    assert_eq!(window(&mut alice).await.SecondsToWeek, 6 * DAY as i32);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn the_window_tracks_teleports_and_follows_the_level() {
    let world = World::new([20, 1], &[16280.0], 1).await;
    let (mut alice, _) = world.alice().await;
    let toggle = C_CHECK_EVENT_MATCHING_LIST_CHECKBOX { Request: HUNT };
    alice.send(toggle.clone()).await;
    let shown = one::<S_EVENT_QUEST_SUMMARY>(&alice.frames_so_far().await);
    assert_eq!((shown.Request, shown.Kind), (HUNT, 1));
    alice.send(toggle).await;
    assert!(silent(&alice.frames_so_far().await));

    // It can neither be given up nor shared.
    alice
        .send(C_CANCEL_QUEST {
            Quests: vec![QuestCancelEntry {
                QuestId: HUNT as u32,
            }],
        })
        .await;
    alice.send(C_REQUEST_SHARE_QUEST { QuestId: HUNT }).await;
    alice.frames_so_far().await;
    assert_eq!(entries(&window(&mut alice).await).len(), 1);

    let travel = |request, place| C_REQUEST_EVENT_MATCHING_TELEPORT {
        Request: request,
        Place: place,
        ..Default::default()
    };
    alice.send(travel(HUNT, 4)).await;
    alice.send(travel(LATER, 3)).await;
    assert!(silent(&alice.frames_so_far().await));
    alice.send(travel(HUNT, 3)).await;
    let arrival = alice.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!((arrival.Zone, arrival.X), (5, 17000.0));
    drop(alice);
    world.server.await.unwrap();

    // Level 23 is too high for a hunt that was not begun.
    let world = World::new([22, 1], &[17000.0], 2).await;
    let (alice, _) = world.alice().await;
    drop(alice);
    {
        let mut store = world.db.lock();
        let mut progression = store.progression(1).unwrap().unwrap();
        progression.level = 23;
        assert!(store.save_progression(1, progression).unwrap());
    }
    let (mut alice, entry) = world.alice().await;
    assert_eq!(one::<S_REMOVE_EVENT_MATCHING_QUEST>(&entry).Quest, HUNT);
    assert_eq!(ids(&one(&entry)), [LATER]);
    assert_eq!(entries(&window(&mut alice).await), [(LATER, 0, 9, false)]);

    // Nobody leaves in the middle of a cast.
    cast(&mut alice, LONG_CAST, 16280.0).await;
    alice.send(travel(LATER, 3)).await;
    let frames = alice.frames_so_far().await;
    assert!(says(
        &frames,
        "SMT_TELEPORT_CANNOT_TELEPORT_IN_COMBAT_OR_PEGASUS"
    ));
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
    drop(alice);
    world.server.await.unwrap();
}
