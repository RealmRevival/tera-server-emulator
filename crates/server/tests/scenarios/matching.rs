// SPDX-License-Identifier: AGPL-3.0-only
//! The instance matching window: who may enter a dungeon, ready parties and the way back.
use super::*;

const TANK: i32 = 0;
const DAMAGE: i32 = 1;
const HEALER: i32 = 2;
/// Two entries a day, paid at the door.
const DAILY: i32 = 9031;
const HIDEOUT: i32 = 9087;
/// One tank, one healer and one for damage.
const TRIO: i32 = 9088;
/// Only for level 60 and higher.
const TEMPLE: i32 = 9025;
/// Without entries of a day and without a price; from level 60 on.
const FREE: i32 = 9029;
/// Adventure coins of a run, and the most a character holds.
const PRICE: i32 = 40;
const MOST: i32 = 100;
/// Macellarius Catacombs, whose boss drops materials.
const CATACOMBS: i32 = 9809;
const FRAGMENT: i32 = 9_456;
/// Where Alice stands in the world.
const OUTSIDE: (i32, [f32; 3]) = (5, [16_260.0, 1_253.0, -4_410.0]);
/// The label of those who leave a matched party too early.
const DROPOUT: u32 = 999_994;
/// What rookies of a dungeon get: health, a resurrection, and luck for the whole party.
const BLESSING: u32 = 30;
const OVERSIGHT: u32 = 4_951;
const LUCK: u32 = 4_651;
/// What two players get together.
const JOY: u32 = 999_001_040;
/// Pieces of loot that the boss of the trio may drop.
const LIKELY: usize = 30;
/// Whose entrance is not known.
const LABORATORY: i32 = 3105;

/// Parties of two for [`DAILY`], of three of any role for [`HIDEOUT`].
fn window(temp: &tempfile::TempDir) -> Arc<RuntimeCatalog> {
    let dungeon = |id: i32, composition: i32, levels: [i32; 2]| {
        format!(
            r#"{{"Id":{id},"Composition":{composition},"MinLevel":{},"MaxLevel":{},"MinItemLevel":0.0,"Coins":40}}"#,
            levels[0], levels[1]
        )
    };
    let dungeons = [
        dungeon(DAILY, 2, [1, 70]),
        dungeon(HIDEOUT, 32, [1, 70]),
        dungeon(TRIO, 3, [1, 70]),
        dungeon(TEMPLE, 2, [60, 65]),
        dungeon(FREE, 2, [60, 65]),
        dungeon(LABORATORY, 2, [1, 70]),
        dungeon(CATACOMBS, 32, [1, 70]),
    ];
    put(
        temp,
        "dungeon_matching.json",
        format!(
            r#"{{"Dungeons":[{}],
                "Compositions":[
                  {{"Id":2,"Members":2,"Least":[0,0,0],"Most":[2,2,2]}},
                  {{"Id":3,"Members":3,"Least":[1,1,1],"Most":[1,1,1],"Free":32}},
                  {{"Id":32,"Members":3,"Least":[0,0,0],"Most":[3,3,3]}}],
                "ClassRoles":[
                  {{"Class":0,"Role":"Damage"}},{{"Class":0,"Role":"Tank"}},
                  {{"Class":6,"Role":"Healer"}}]}}"#,
            dungeons.join(",")
        ),
    );
    put(
        temp,
        "adventure_coins.json",
        format!(
            r#"{{"Levels":[{{"Level":1,"Most":{MOST},"Growth":0}}],
                "Prices":{{"{DAILY}":{PRICE},"{TRIO}":{PRICE},"{CATACOMBS}":{PRICE}}}}}"#
        ),
    );
    put(
        temp,
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
            "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
    );
    // The window offers only dungeons with an NPC that clears them. Those of the trio and the
    // catacombs stand at the entrance and die of anything, the others stand far away.
    let bosses = [
        (DAILY, 431, 5005),
        (HIDEOUT, 487, 3006),
        (TRIO, 488, 18),
        (TEMPLE, 425, 8005),
        (FREE, 429, 3000),
        (CATACOMBS, 809, 6001),
    ];
    let (mut npcs, mut spawns) = (String::from("header\n"), String::from("header\n"));
    for (dungeon, zone, template) in bosses {
        npcs += &format!(
            "{zone}\t{template}\t31\t1\t1\t1\t0\tBoss{}\t[]\n",
            "\t0".repeat(12)
        );
        let [x, y, z] = if [TRIO, CATACOMBS].contains(&dungeon) {
            let [x, y, z] = tera_assets::dungeon_place(dungeon)
                .unwrap()
                .start
                .unwrap()
                .0;
            [x + 20.0, y, z]
        } else {
            [0.0; 3]
        };
        spawns += &format!("{dungeon}\t{zone}\t{template}\t{x}\t{y}\t{z}\n");
    }
    put(temp, "npcs.tsv", npcs);
    put(temp, "spawns.tsv", spawns);
    put(
        temp,
        "abnormalities.json",
        format!(
            r#"[{{"Id":{DROPOUT},"DurationMs":900000,"IsBuff":false,"Kind":22439,"Level":99,"Priority":1}},
                {{"Id":{BLESSING},"DurationMs":900000,"IsBuff":true,"Kind":1,"Level":1,"Priority":1}},
                {{"Id":{OVERSIGHT},"DurationMs":3600000,"IsBuff":true,"Kind":2,"Level":1,"Priority":1,
                  "Rebirth":{{"Share":1.0,"Mp":true}}}},
                {{"Id":{LUCK},"DurationMs":3600000,"IsBuff":true,"Kind":3,"Level":1,"Priority":1}},
                {{"Id":{JOY},"DurationMs":3600000,"IsBuff":true,"Kind":4,"Level":1,"Priority":1}}]"#
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    // Adds what bosses drop. That of the trio has much that is likely, but not certain.
    let bags = vec![r#"{"chanceBp":8000,"bag":1}"#; LIKELY].join(",");
    let content = format!(
        r#"{{"lootBags":[{{"id":1,"items":[{{"itemId":{FRAGMENT},"minAmount":1,"maxAmount":1,"weightBp":10000}}]}}],
            "npcLoot":[{{"npc":{{"huntingZoneId":488,"templateId":18}},"bags":[{bags}]}}]}}"#
    );
    catalog.apply_world_content(&content).unwrap();
    Arc::new(catalog)
}

struct Scene {
    db: Database,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

/// Alice and Boris are Warriors, Clara is a Priest and Doran a Warrior.
async fn scene(connections: usize, small_parties: bool) -> Scene {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    for (account, name, class) in [("third", "Clara", 6), ("fourth", "Doran", 0)] {
        let character = C_CREATE_USER {
            Name: name.into(),
            Class: class,
            ..Default::default()
        };
        db.lock().create(account, &character).unwrap();
    }
    // Everybody has a sword.
    let sql = rusqlite::Connection::open(temp.path().join("test.db")).unwrap();
    sql.execute(
        "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
         SELECT id,30000,?1,1,1 FROM characters",
        [tera_database::Container::Equipment as u32],
    )
    .unwrap();
    let mut config = ServerConfig::new(db.clone(), window(&temp)).unwrap();
    config.name = "Test".into();
    config.scenario_connections = Some(connections);
    config.movement_checks = false;
    config.small_parties = small_parties;
    let server = spawn_server(config).await.unwrap();
    let address = server.game_addr;
    let server =
        tokio::spawn(async move { server.run_until(std::future::pending()).await.unwrap() });
    Scene {
        db,
        address,
        server,
        _temp: temp,
    }
}

impl Scene {
    async fn alice(&self) -> TestClient {
        TestClient::connect(self.address, "first", 1).await
    }

    async fn boris(&self) -> TestClient {
        TestClient::connect(self.address, "second", 2).await
    }

    async fn clara(&self) -> TestClient {
        TestClient::connect(self.address, "third", 3).await
    }

    /// Alice, who leads Boris.
    async fn pair(&self) -> (TestClient, TestClient) {
        let (mut alice, mut boris) = (self.alice().await, self.boris().await);
        form_party(&mut alice, &mut boris, "Boris").await;
        (alice, boris)
    }

    fn today(&self) -> i64 {
        let now = std::time::SystemTime::now();
        let elapsed = now.duration_since(std::time::UNIX_EPOCH).unwrap();
        elapsed.as_secs() as i64 / 86_400
    }

    fn coins(&self, owner: i32) -> i32 {
        self.db.lock().coins(owner).unwrap().amount
    }

    /// Uses up both entries of today into [`DAILY`].
    fn use_up_entries(&self, owner: i32) {
        for copy in [98, 99] {
            let terms = tera_database::RunTerms {
                continent: DAILY,
                copy,
                day: self.today(),
                daily_limit: 2,
                on_entry: true,
                ..Default::default()
            };
            let mut store = self.db.lock();
            store.enter_run(owner, &terms).unwrap().unwrap();
        }
    }

    fn entries(&self, owner: i32, dungeon: i32) -> u32 {
        let entries = self.db.lock().dungeon_entries(owner, self.today()).unwrap();
        let known = entries.iter().find(|(continent, _)| *continent == dungeon);
        known.map_or(0, |(_, entries)| *entries)
    }
}

fn wish(dungeon: i32, members: &[(u32, i32)]) -> C_MATCH_ADD {
    C_MATCH_ADD {
        Contents: vec![MatchRequest {
            Id: dungeon,
            ..Default::default()
        }],
        Members: members
            .iter()
            .map(|&(player, role)| MatchRequestMember {
                PlayerId: player,
                Role: role,
            })
            .collect(),
        ..Default::default()
    }
}

/// The next system message called `name`, with what follows its number.
async fn told(client: &mut TestClient, name: &str) -> String {
    let start = format!("@{}", tera_protocol::sysmsg::id(name).unwrap());
    loop {
        let text = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        if text.split('\x0b').next() == Some(&start) {
            return text[start.len()..].to_owned();
        }
    }
}

/// The question whether to enter now, after the roster and the roles of a matched party.
async fn asked(client: &mut TestClient, dungeon: i32) -> (S_PARTY_MEMBER_LIST, Vec<(u32, i32)>) {
    let roster = client.receive_next::<S_PARTY_MEMBER_LIST>().await;
    assert!(roster.InstanceMatching);
    let roles = client.receive::<S_SYS_PARTY_INFO>().await.Members;
    let question = client.receive_next::<S_FIN_INTER_PARTY_MATCH>().await;
    assert_eq!((question.Id, question.Type), (dungeon, 0));
    let roles = roles.iter().map(|member| (member.PlayerId, member.Role));
    (roster, roles.collect())
}

async fn arrive(client: &mut TestClient) -> (i32, [f32; 3]) {
    let map = client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    while field_u16(&client.read().await, 2).unwrap() != opcode::S_SPAWN_ME {}
    (map.Zone, [map.X, map.Y, map.Z])
}

/// "Enter now"; the character stands in the dungeon afterwards.
async fn enter(client: &mut TestClient, dungeon: i32) {
    client
        .send(C_ENTER_DUNGEON {
            Id: dungeon,
            ..Default::default()
        })
        .await;
    let (zone, xyz) = arrive(client).await;
    assert_eq!(zone, dungeon);
    let start = tera_assets::dungeon_place(dungeon).unwrap().start.unwrap();
    assert_eq!(xyz, start.0);
}

fn spawned(frames: &[Vec<u8>]) -> Vec<String> {
    frames
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_USER)
        .map(|frame| S_SPAWN_USER::decode(frame).unwrap().Name)
        .collect()
}

#[tokio::test]
async fn a_ready_party_has_the_dungeon_to_itself_and_returns_to_where_it_came_from() {
    let scene = scene(3, false).await;
    let (mut alice, mut boris) = scene.pair().await;
    let mut clara = scene.clara().await;
    move_to(&mut alice, 16_300.0).await;

    alice.send(C_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST {}).await;
    let list = alice
        .receive_next::<S_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST>()
        .await;
    let ids: Vec<_> = list.Dungeons.iter().map(|dungeon| dungeon.Id).collect();
    // Neither the one for higher levels nor the one without a known entrance.
    assert_eq!(ids, [DAILY, HIDEOUT, TRIO, CATACOMBS]);
    let daily = &list.Dungeons[0];
    assert_eq!((daily.Status, daily.Coins), (-1, 40));
    assert_eq!((daily.EntriesDay, daily.EntriesLeftDay), (2, 2));

    // Only the leader asks.
    let wish = |dungeon| wish(dungeon, &[(1, TANK), (2, DAMAGE)]);
    boris.send(wish(DAILY)).await;
    told(&mut boris, "SMT_CANT_DUNGEONMATCHING_PARTY_MEMBER").await;
    alice.send(wish(DAILY)).await;
    for client in [&mut alice, &mut boris] {
        let (roster, roles) = asked(client, DAILY).await;
        assert_eq!((roster.MemberLimit, roster.Members.len()), (2, 2));
        assert_eq!(roles, [(1, TANK), (2, DAMAGE)]);
    }

    // Each enters on its own, and nobody else is in their copy.
    enter(&mut alice, DAILY).await;
    assert_eq!(
        alice.receive_next::<S_ENTER_DUNGEON>().await.Id,
        DAILY as u32
    );
    console(&mut clara, &format!("/@teleport {DAILY} 68482 125779 776")).await;
    arrive(&mut clara).await;
    enter(&mut boris, DAILY).await;
    assert_eq!(spawned(&boris.frames_so_far().await), ["Alice"]);
    assert_eq!(spawned(&alice.frames_after(&mut boris).await), ["Boris"]);
    assert!(spawned(&clara.frames_after(&mut boris).await).is_empty());
    assert_eq!((scene.entries(1, DAILY), scene.entries(2, DAILY)), (1, 1));

    // Back where Alice asked, and in again without a second entry.
    console(&mut alice, "/@leave_dungeon").await;
    assert_eq!(arrive(&mut alice).await, (5, [16_300.0, 1253.0, -4410.0]));
    enter(&mut alice, DAILY).await;
    alice.receive_next::<S_ENTER_DUNGEON>().await;
    assert_eq!(scene.entries(1, DAILY), 1);

    // Whom the leader kicks does not stay in the party's dungeon.
    alice
        .send(C_BAN_PARTY_MEMBER {
            PlayerId: 2,
            ..Default::default()
        })
        .await;
    boris.receive_next::<S_BAN_PARTY>().await;
    assert_eq!(arrive(&mut boris).await.0, 5);
    boris
        .send(C_ENTER_DUNGEON {
            Id: DAILY,
            ..Default::default()
        })
        .await;
    told(&mut boris, "SMT_DUNGEONMATCHING_CANNOT_TELEPORT").await;
    drop((alice, boris, clara));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn a_party_goes_on_without_the_member_who_refuses_or_logs_out() {
    let scene = scene(6, false).await;
    let (mut alice, mut boris) = scene.pair().await;
    let wish = || wish(DAILY, &[(1, DAMAGE), (2, DAMAGE)]);
    alice.send(wish()).await;
    asked(&mut alice, DAILY).await;
    asked(&mut boris, DAILY).await;

    // Nobody is kicked from outside the dungeon.
    alice
        .send(C_BAN_PARTY_MEMBER {
            PlayerId: 2,
            ..Default::default()
        })
        .await;
    told(&mut alice, "SMT_CAN_PARTY_BAN_ONLY_IN_DUNGEON").await;
    // "Enter later" sends nothing; Boris goes away.
    boris.send(C_LEAVE_PARTY {}).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    let roster = alice.receive_next::<S_PARTY_MEMBER_LIST>().await;
    assert!(roster.InstanceMatching && roster.Members.len() == 1);
    enter(&mut alice, DAILY).await;
    alice.send(C_LEAVE_PARTY {}).await;
    alice.receive_next::<S_LEAVE_PARTY>().await;
    assert_eq!(arrive(&mut alice).await.0, 5);

    // Nobody asks for a party with a member who is offline.
    form_party(&mut alice, &mut boris, "Boris").await;
    drop(boris);
    alice.receive_next::<S_LOGOUT_PARTY_MEMBER>().await;
    alice.send(wish()).await;
    told(&mut alice, "SMT_CANT_REQUEST_PARTYWAITING_OFFLINE").await;
    let mut boris = scene.boris().await;
    for client in [&mut alice, &mut boris] {
        client.receive_next::<S_PARTY_MEMBER_LIST>().await;
    }

    // It goes on without him when he logs out during the question.
    alice.send(wish()).await;
    asked(&mut alice, DAILY).await;
    asked(&mut boris, DAILY).await;
    drop(boris);
    let gone = alice.receive_next::<S_LOGOUT_PARTY_MEMBER>().await;
    assert_eq!(gone.PlayerId, 2);
    enter(&mut alice, DAILY).await;
    assert_eq!(scene.entries(1, DAILY), 2);
    assert_eq!(scene.entries(2, DAILY), 0);
    // He is asked again when he is back.
    let mut boris = scene.boris().await;
    let (roster, _) = asked(&mut boris, DAILY).await;
    assert_eq!(roster.LeaderPlayerId, 1);
    enter(&mut boris, DAILY).await;
    assert_eq!(spawned(&boris.frames_so_far().await), ["Alice"]);

    // Alice logs out inside and comes back to where she stood, without a third entry.
    drop(alice);
    let leader = boris.receive_next::<S_CHANGE_PARTY_MANAGER>().await;
    assert_eq!(leader.PlayerId, 2);
    let mut alice = TestClient::select(scene.address, "first", 1).await;
    assert_eq!(alice.entry.Zone, DAILY);
    alice.enter().await;
    assert_eq!(spawned(&alice.frames_so_far().await), ["Boris"]);
    assert_eq!(scene.entries(1, DAILY), 2);

    // Whoever comes back when the party has ended finds its dungeon gone.
    let lobby = frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap();
    alice.write(lobby).await;
    while field_u16(&alice.read().await, 2).unwrap() != opcode::S_RETURN_TO_LOBBY {}
    drop(alice);
    boris.send(C_DISMISS_PARTY {}).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    let mut alice = TestClient::select(scene.address, "first", 1).await;
    assert_eq!(alice.entry.Zone, 5);
    alice.enter().await;
    drop((alice, boris));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn the_window_names_who_may_not_enter() {
    let scene = scene(2, false).await;
    let (mut alice, mut boris) = scene.pair().await;
    console(&mut alice, "/@level 60").await;
    alice.frames_so_far().await;
    let wish = |dungeon| wish(dungeon, &[(1, TANK), (2, DAMAGE)]);

    // Boris is far too low for the temple; the leader learns who it is.
    alice.send(C_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST {}).await;
    let list = alice
        .receive_next::<S_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST>()
        .await;
    let temple = list.Dungeons.iter().find(|row| row.Id == TEMPLE).unwrap();
    let barred: Vec<_> = temple.Barred.iter().map(|one| one.Name.as_str()).collect();
    assert_eq!((temple.Status, barred), (4, vec!["Boris"]));
    alice.send(wish(TEMPLE)).await;
    let reason = told(&mut alice, "SMT_DUNGEONMATCHING_CANT_REQUEST4").await;
    assert_eq!(reason, "\x0bUserName\x0bBoris");

    // A role the class cannot play, three places for two, a dungeon nobody knows the way to.
    let healer = C_MATCH_ADD {
        Members: vec![
            MatchRequestMember {
                PlayerId: 1,
                Role: TANK,
            },
            MatchRequestMember {
                PlayerId: 2,
                Role: HEALER,
            },
        ],
        ..wish(DAILY)
    };
    alice.send(healer).await;
    told(&mut alice, "SMT_CANT_DUNGEONMATCHING_INVALID_ROLE").await;
    alice.send(wish(LABORATORY)).await;
    told(&mut alice, "SMT_CANT_ENTER_TO_RESTRICTED_DUNGEON").await;

    // The entries of today are used up.
    scene.use_up_entries(1);
    alice.send(wish(DAILY)).await;
    told(&mut alice, "SMT_CANT_ENTER_DUNGEON_COUNT_LIMIT").await;
    let quiet = boris.frames_after(&mut alice).await;
    let codes = quiet.iter().map(|frame| field_u16(frame, 2).unwrap());
    assert!(
        !codes
            .into_iter()
            .any(|code| code == opcode::S_FIN_INTER_PARTY_MATCH)
    );
    drop((alice, boris));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn an_option_lets_small_parties_and_lone_players_in() {
    let scene = scene(1, true).await;
    let mut alice = scene.alice().await;
    alice.send(wish(TRIO, &[(1, DAMAGE)])).await;
    let (roster, roles) = asked(&mut alice, TRIO).await;
    assert_eq!((roster.MemberLimit, roster.Members.len()), (3, 1));
    assert_eq!(roles, [(1, DAMAGE)]);
    enter(&mut alice, TRIO).await;
    drop(alice);
    scene.server.await.unwrap();
}

/// Waits until `client` hears that it waits, and for what.
async fn waits(client: &mut TestClient) -> Vec<(i32, Vec<(u32, i32)>)> {
    let pool = client.receive_next::<S_ADD_INTER_PARTY_MATCH_POOL>().await;
    let roles = |content: &MatchPoolContent| {
        let members = content.Members.iter();
        members
            .map(|member| (member.PlayerId, member.Role))
            .collect()
    };
    let contents = pool.Contents.iter();
    contents
        .map(|content| (content.Id, roles(content)))
        .collect()
}

fn leave_it(dungeon: i32) -> C_MATCH_DEL {
    C_MATCH_DEL {
        Contents: vec![MatchContent {
            Id: dungeon,
            ..Default::default()
        }],
    }
}

#[tokio::test]
async fn a_pair_and_a_healer_are_matched_by_role_while_too_much_damage_waits() {
    let scene = scene(4, false).await;
    let (mut alice, mut boris) = scene.pair().await;
    let mut clara = scene.clara().await;
    let mut doran = TestClient::connect(scene.address, "fourth", 4).await;

    alice.send(wish(TRIO, &[(1, TANK), (2, DAMAGE)])).await;
    for client in [&mut alice, &mut boris] {
        assert_eq!(waits(client).await, [(TRIO, vec![(1, TANK), (2, DAMAGE)])]);
        told(client, "SMT_DUNGEONMATCHING_PARTYREQUEST").await;
    }
    doran.send(wish(TRIO, &[(4, DAMAGE)])).await;
    waits(&mut doran).await;
    alice.send(wish(TRIO, &[(1, TANK), (2, DAMAGE)])).await;
    told(&mut alice, "SMT_DUNGEONMATCHING_ALREADYREQUEST").await;

    // Clara makes a party of the pair, and would like to lead it.
    let mut lead = wish(TRIO, &[(3, HEALER)]);
    lead.Contents[0].WantsLead = true;
    clara.send(lead).await;
    for client in [&mut alice, &mut boris, &mut clara] {
        let gone = client.receive_next::<S_DEL_INTER_PARTY_MATCH_POOL>().await;
        assert_eq!(gone.Contents[0].Id, TRIO);
        let (roster, mut roles) = asked(client, TRIO).await;
        roles.sort_unstable();
        assert_eq!((roster.LeaderPlayerId, roster.MemberLimit), (3, 3));
        assert_eq!(roles, [(1, TANK), (2, DAMAGE), (3, HEALER)]);
        told(client, "SMT_DUNGEONMATCHING_SECESSION_PENALTY").await;
    }
    enter(&mut alice, TRIO).await;
    enter(&mut clara, TRIO).await;
    let seen = spawned(&clara.frames_so_far().await);
    assert_eq!(seen, ["Alice"]);

    // Boris leaves instead: a dropout, who may not ask for a while.
    boris.send(C_LEAVE_PARTY {}).await;
    let label = boris.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((label.Id, label.Duration), (DROPOUT, 900_000));
    boris.send(wish(HIDEOUT, &[(2, DAMAGE)])).await;
    told(&mut boris, "SMT_CANT_DUNGEONMATCHING_PENALTY_BUFF").await;
    boris.send(C_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST {}).await;
    told(&mut boris, "SMT_CANT_DUNGEONMATCHING_PENALTY_BUFF").await;
    // Nor does anybody else ask with him.
    form_party_of(&mut doran, "Doran", &mut boris, "Boris").await;
    doran.send(leave_it(TRIO)).await;
    told(&mut doran, "SMT_PARTYMATCHING_CANT_CANCEL").await;
    doran.send(wish(HIDEOUT, &[(4, DAMAGE), (2, DAMAGE)])).await;
    let reason = told(&mut doran, "SMT_DUNGEONMATCHING_CANT_REQUEST4").await;
    assert_eq!(reason, "\x0bUserName\x0bBoris");
    drop((alice, boris, clara, doran));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn waiting_can_be_cancelled_and_ends_with_the_party_or_in_a_dungeon() {
    let scene = scene(2, false).await;
    let (mut alice, mut boris) = scene.pair().await;
    let request = |dungeon| wish(dungeon, &[(1, TANK), (2, DAMAGE)]);
    // Any three will do for the hideout; both dungeons wait side by side.
    alice.send(request(HIDEOUT)).await;
    waits(&mut boris).await;
    alice.send(request(TRIO)).await;
    assert_eq!(waits(&mut boris).await[0].0, TRIO);

    boris.send(leave_it(TRIO)).await;
    told(&mut boris, "SMT_CANT_DUNGEONMATCHING_CANCEL_PARTY_MEMBER").await;
    alice.send(leave_it(TRIO)).await;
    let gone = boris.receive_next::<S_DEL_INTER_PARTY_MATCH_POOL>().await;
    assert_eq!(gone.Contents.len(), 1);
    told(&mut boris, "SMT_DUNGEONMATCHING_CANCEL").await;
    alice.send(leave_it(TRIO)).await;
    told(&mut alice, "SMT_PARTYMATCHING_CANT_CANCEL").await;

    // Boris goes into a dungeon through a portal: the pair no longer waits.
    console(&mut boris, &format!("/@teleport {DAILY} 68482 125779 776")).await;
    let gone = alice.receive_next::<S_DEL_INTER_PARTY_MATCH_POOL>().await;
    assert_eq!(gone.Contents[0].Id, HIDEOUT);
    arrive(&mut boris).await;
    alice.send(request(HIDEOUT)).await;
    told(&mut alice, "SMT_DUNGEONMATCHING_CANT_REQUEST4").await;

    // Alone Alice may wait; when she logs out nobody finds her there.
    alice.send(C_LEAVE_PARTY {}).await;
    alice.receive_next::<S_LEAVE_PARTY>().await;
    alice.send(wish(HIDEOUT, &[(1, TANK)])).await;
    assert_eq!(waits(&mut alice).await, [(HIDEOUT, vec![(1, TANK)])]);
    drop((alice, boris));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn a_party_in_the_dungeon_finds_somebody_for_the_place_of_one_who_left() {
    let scene = scene(4, false).await;
    let (mut alice, mut boris) = scene.pair().await;
    let mut clara = scene.clara().await;
    let mut doran = TestClient::connect(scene.address, "fourth", 4).await;
    alice.send(wish(TRIO, &[(1, TANK), (2, DAMAGE)])).await;
    waits(&mut boris).await;
    clara.send(wish(TRIO, &[(3, HEALER)])).await;
    for client in [&mut alice, &mut boris, &mut clara] {
        asked(client, TRIO).await;
    }
    enter(&mut alice, TRIO).await;
    enter(&mut clara, TRIO).await;

    let more = |member| C_MATCH_ADD {
        Additional: true,
        ..wish(TRIO, &[(member, TANK)])
    };
    alice.send(more(1)).await;
    told(&mut alice, "SMT_DUNGEONMATCHING_CANT_REQUEST2").await;
    boris.send(C_LEAVE_PARTY {}).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    clara.send(more(3)).await;
    told(&mut clara, "SMT_CANT_DUNGEONMATCHING_PARTY_MEMBER").await;
    alice.send(more(1)).await;
    let sought = [(TRIO, vec![(1, TANK), (3, HEALER)])];
    assert_eq!(waits(&mut alice).await, sought);
    assert_eq!(waits(&mut clara).await, sought);
    // The leader thinks better of it, and once more.
    alice.send(leave_it(TRIO)).await;
    told(&mut clara, "SMT_DUNGEONMATCHING_CANCEL").await;
    alice.send(more(1)).await;
    waits(&mut alice).await;

    // The party has a tank, whatever its leader's window claims about roles.
    alice.send(leave_it(TRIO)).await;
    told(&mut alice, "SMT_DUNGEONMATCHING_CANCEL").await;
    let mut free = more(1);
    free.Contents[0].FreeRoles = 1;
    alice.send(free).await;
    waits(&mut alice).await;
    doran.send(wish(TRIO, &[(4, TANK)])).await;
    waits(&mut doran).await;
    let frames = doran.frames_after(&mut alice).await;
    let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    assert!(
        !codes
            .into_iter()
            .any(|code| code == opcode::S_ASK_INTER_PARTY_MAKE)
    );
    doran.send(leave_it(TRIO)).await;
    told(&mut doran, "SMT_DUNGEONMATCHING_CANCEL").await;

    // Doran is asked, joins and stands where the others are.
    doran.send(wish(TRIO, &[(4, DAMAGE)])).await;
    let question = doran.receive_next::<S_ASK_INTER_PARTY_MAKE>().await;
    assert_eq!((question.Id, question.Type), (TRIO, 0));
    doran
        .send(C_REPLY_INTER_PARTY_MAKE {
            Question: question.Question as u32,
            Accept: true,
        })
        .await;
    let (roster, roles) = asked(&mut doran, TRIO).await;
    assert_eq!((roster.LeaderPlayerId, roster.Members.len()), (1, 3));
    assert_eq!(roles, [(1, TANK), (3, HEALER), (4, DAMAGE)]);
    // The party is full and seeks nobody any more.
    let gone = alice.receive_next::<S_DEL_INTER_PARTY_MATCH_POOL>().await;
    assert_eq!(gone.Contents[0].Id, TRIO);
    enter(&mut doran, TRIO).await;
    let mut seen = spawned(&doran.frames_so_far().await);
    seen.sort_unstable();
    assert_eq!(seen, ["Alice", "Clara"]);
    drop((alice, boris, clara, doran));
    scene.server.await.unwrap();
}

/// Alice, who leads Boris, and Boris 100 units further; both are asked for the dungeon.
async fn asked_pair(scene: &Scene) -> (TestClient, TestClient) {
    let (mut alice, mut boris) = scene.pair().await;
    move_to(&mut boris, 16_300.0).await;
    alice.send(wish(DAILY, &[(1, TANK), (2, DAMAGE)])).await;
    asked(&mut alice, DAILY).await;
    asked(&mut boris, DAILY).await;
    (alice, boris)
}

#[tokio::test]
async fn whose_party_ends_while_loading_is_back_without_an_entry() {
    let scene = scene(2, false).await;
    let (mut alice, mut boris) = asked_pair(&scene).await;
    enter(&mut alice, DAILY).await;
    boris
        .send(C_ENTER_DUNGEON {
            Id: DAILY,
            ..Default::default()
        })
        .await;
    assert_eq!(boris.receive_next::<S_LOAD_TOPO>().await.Zone, DAILY);
    alice.send(C_DISMISS_PARTY {}).await;
    assert_eq!(arrive(&mut alice).await.0, 5);
    boris.receive_next::<S_LEAVE_PARTY>().await;
    let loaded = frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    boris.write(loaded).await;
    assert_eq!(arrive(&mut boris).await, (5, [16_300.0, 1253.0, -4410.0]));
    assert_eq!((scene.entries(1, DAILY), scene.entries(2, DAILY)), (1, 0));
    drop((alice, boris));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn the_dead_leave_the_dungeon_of_their_party_once_they_are_alive() {
    let scene = scene(2, false).await;
    let (mut alice, mut boris) = asked_pair(&scene).await;
    enter(&mut boris, DAILY).await;
    console(&mut boris, "/@killme").await;
    boris.receive_next::<S_SHOW_DEAD_UI>().await;
    alice.send(C_DISMISS_PARTY {}).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    let frames = boris.frames_after(&mut alice).await;
    let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    assert!(!codes.into_iter().any(|code| code == opcode::S_LOAD_TOPO));
    console(&mut boris, "/@resurrection").await;
    assert_eq!(arrive(&mut boris).await, (5, [16_300.0, 1253.0, -4410.0]));
    drop((alice, boris));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn the_door_looks_again_at_entries_and_levels() {
    let scene = scene(1, true).await;
    let mut alice = scene.alice().await;
    let enter_now = |dungeon| C_ENTER_DUNGEON {
        Id: dungeon,
        ..Default::default()
    };
    alice.send(wish(DAILY, &[(1, DAMAGE)])).await;
    asked(&mut alice, DAILY).await;
    scene.use_up_entries(1);
    // The second try is refused like the first.
    for _ in 0..2 {
        alice.send(enter_now(DAILY)).await;
        told(&mut alice, "SMT_CANT_ENTER_DUNGEON_COUNT_LIMIT").await;
        alice.receive_next::<S_ENTER_DUNGEON_POP_UP_REOPEN>().await;
    }
    assert_eq!(scene.entries(1, DAILY), 2);

    alice.send(C_LEAVE_PARTY {}).await;
    alice.receive_next::<S_LEAVE_PARTY>().await;
    console(&mut alice, "/@level 60").await;
    alice.frames_so_far().await;
    alice.send(wish(TEMPLE, &[(1, DAMAGE)])).await;
    asked(&mut alice, TEMPLE).await;
    console(&mut alice, "/@level 66").await;
    alice.frames_so_far().await;
    alice.send(enter_now(TEMPLE)).await;
    told(&mut alice, "SMT_ENTER_FAILED_REASON_LEVEL_UNDER").await;
    // Nor does a portal lead into the party's copy.
    console(&mut alice, &format!("/@teleport {TEMPLE} 0 0 0")).await;
    assert_eq!(arrive(&mut alice).await.0, TEMPLE);
    told(&mut alice, "SMT_CANT_ENTER_TO_RESTRICTED_DUNGEON").await;
    assert_eq!(arrive(&mut alice).await.0, 7015);
    // Who has been inside may have grown there.
    console(&mut alice, "/@level 65").await;
    alice.frames_so_far().await;
    enter(&mut alice, TEMPLE).await;
    console(&mut alice, "/@level 66").await;
    console(&mut alice, "/@leave_dungeon").await;
    assert_eq!(arrive(&mut alice).await.0, 7015);
    enter(&mut alice, TEMPLE).await;
    drop(alice);
    scene.server.await.unwrap();
}

#[tokio::test]
async fn a_party_that_ends_while_a_member_logs_in_leaves_nobody_in_its_dungeon() {
    let exit = tera_assets::dungeon_place(DAILY).unwrap().exit.unwrap();
    for (portal, place) in [(false, OUTSIDE), (true, (exit.0, exit.1))] {
        end_a_party_during_a_login(portal, place).await;
    }
}

async fn end_a_party_during_a_login(portal: bool, place: (i32, [f32; 3])) {
    let scene = scene(3, false).await;
    let (mut alice, mut boris) = scene.pair().await;
    alice.send(wish(DAILY, &[(1, DAMAGE), (2, DAMAGE)])).await;
    for client in [&mut alice, &mut boris] {
        asked(client, DAILY).await;
    }
    enter(&mut boris, DAILY).await;
    if portal {
        // It leads into the party's copy too, but stores no way back.
        console(&mut alice, &format!("/@teleport {DAILY} 68482 125779 776")).await;
        assert_eq!(arrive(&mut alice).await.0, DAILY);
    } else {
        enter(&mut alice, DAILY).await;
    }
    drop(alice);
    boris.receive_next::<S_CHANGE_PARTY_MANAGER>().await;
    let mut alice = TestClient::select(scene.address, "first", 1).await;
    assert_eq!(alice.entry.Zone, DAILY);
    boris.send(C_DISMISS_PARTY {}).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    let loaded = frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    alice.write(loaded).await;
    assert_eq!(arrive(&mut alice).await, place);
    drop((alice, boris));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn neither_a_logout_nor_a_higher_level_slips_through() {
    let scene = scene(4, false).await;
    let (mut alice, mut boris) = (scene.alice().await, scene.boris().await);
    for client in [&mut alice, &mut boris] {
        console(client, "/@level 60").await;
        client.frames_so_far().await;
    }
    // Alice outgrows the temple while she waits, so Boris does not find her there.
    alice.send(wish(TEMPLE, &[(1, TANK)])).await;
    waits(&mut alice).await;
    console(&mut alice, "/@level 66").await;
    let gone = alice.receive_next::<S_DEL_INTER_PARTY_MATCH_POOL>().await;
    assert_eq!(gone.Contents[0].Id, TEMPLE);
    told(&mut alice, "SMT_DUNGEONMATCHING_CANCEL").await;
    boris.send(wish(TEMPLE, &[(2, DAMAGE)])).await;
    waits(&mut boris).await;
    boris.send(leave_it(TEMPLE)).await;
    told(&mut boris, "SMT_DUNGEONMATCHING_CANCEL").await;

    // Boris logs out of a matched party: it waits for him, and he is asked again.
    let mut clara = scene.clara().await;
    for (client, id, role) in [
        (&mut alice, 1, TANK),
        (&mut boris, 2, DAMAGE),
        (&mut clara, 3, HEALER),
    ] {
        client.send(wish(TRIO, &[(id, role)])).await;
        waits(client).await;
    }
    asked(&mut boris, TRIO).await;
    let lobby = frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap();
    boris.write(lobby).await;
    while field_u16(&boris.read().await, 2).unwrap() != opcode::S_RETURN_TO_LOBBY {}
    drop(boris);
    let mut boris = scene.boris().await;
    let (roster, _) = asked(&mut boris, TRIO).await;
    let online = roster.Members.iter().filter(|member| member.Online);
    assert_eq!((roster.Members.len(), online.count()), (3, 3));
    enter(&mut boris, TRIO).await;
    // Leaving on purpose makes him a dropout at once.
    boris.send(C_LEAVE_PARTY {}).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    arrive(&mut boris).await;
    boris.send(wish(HIDEOUT, &[(2, DAMAGE)])).await;
    told(&mut boris, "SMT_CANT_DUNGEONMATCHING_PENALTY_BUFF").await;
    drop((alice, boris, clara));
    scene.server.await.unwrap();
}

/// Leaves the dungeon by console; where the player stands then.
async fn step_out(client: &mut TestClient) -> (i32, [f32; 3]) {
    console(client, "/@leave_dungeon").await;
    arrive(client).await
}

#[tokio::test]
async fn a_matched_pair_pays_its_run_once_each_also_after_another_dungeon() {
    let scene = scene(2, false).await;
    let (mut alice, mut boris) = asked_pair(&scene).await;
    assert_eq!((scene.coins(1), scene.coins(2)), (MOST, MOST));
    enter(&mut alice, DAILY).await;
    enter(&mut boris, DAILY).await;
    for client in [&mut alice, &mut boris] {
        let paid = client.receive_next::<S_PLAYER_CHANGE_ACTPOINT>().await;
        assert_eq!((paid.Current, paid.Max), (MOST - PRICE, MOST));
    }
    // Alice looks into another dungeon in between.
    step_out(&mut alice).await;
    console(&mut alice, &format!("/@teleport {TRIO} 0 0 0")).await;
    arrive(&mut alice).await;
    console(&mut alice, "/@teleport 5 16260 1253 -4410").await;
    arrive(&mut alice).await;
    enter(&mut alice, DAILY).await;
    alice.receive_next::<S_ENTER_DUNGEON>().await;
    for owner in [1, 2] {
        assert_eq!(scene.coins(owner), MOST - PRICE);
        assert_eq!(scene.entries(owner, DAILY), 1);
    }
    drop((alice, boris));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn who_is_short_of_coins_is_named_before_anybody_is_asked() {
    let scene = scene(2, false).await;
    let (mut alice, mut boris) = scene.pair().await;
    scene.db.lock().add_coins(2, PRICE - 1 - MOST).unwrap();
    alice.send(C_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST {}).await;
    let list = alice
        .receive_next::<S_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST>()
        .await;
    let barred = |dungeon| {
        let row = list.Dungeons.iter().find(|row| row.Id == dungeon).unwrap();
        let names = row.Barred.iter().map(|one| one.Name.clone());
        (row.Status, names.collect::<Vec<_>>())
    };
    assert_eq!(barred(DAILY), (4, vec!["Boris".to_owned()]));
    assert_eq!(barred(HIDEOUT), (-1, vec![]), "it costs nothing");
    let request = wish(DAILY, &[(1, TANK), (2, DAMAGE)]);
    alice.send(request.clone()).await;
    let reason = told(&mut alice, "SMT_DUNGEONMATCHING_CANT_REQUEST4").await;
    assert_eq!(reason, "\x0bUserName\x0bBoris");
    // The leader hears of its own coins as at any other door.
    scene.db.lock().add_coins(1, PRICE - 1 - MOST).unwrap();
    alice.send(request).await;
    alice.receive_next::<S_PLAYER_LACK_OF_ACTPOINT>().await;
    let quiet = boris.frames_after(&mut alice).await;
    let codes = quiet.iter().map(|frame| field_u16(frame, 2).unwrap());
    assert!(
        !codes
            .into_iter()
            .any(|code| code == opcode::S_FIN_INTER_PARTY_MATCH)
    );

    drop((alice, boris));
    scene.server.await.unwrap();
}

#[tokio::test]
async fn a_cleared_copy_costs_nothing_more_and_a_relog_leads_back_into_it() {
    let scene = scene(2, true).await;
    let mut alice = scene.alice().await;
    alice.send(wish(TRIO, &[(1, DAMAGE)])).await;
    asked(&mut alice, TRIO).await;
    enter(&mut alice, TRIO).await;
    assert_eq!(scene.coins(1), MOST, "a look inside costs nothing");
    // The first strike begins the run and clears it.
    let [x, y, z] = tera_assets::dungeon_place(TRIO).unwrap().start.unwrap().0;
    let clears = || scene.db.lock().dungeon_clears(1).unwrap();
    while clears().is_empty() {
        alice
            .send(C_START_SKILL {
                SkillId: (1u64 << 28) | 10100,
                X: x,
                Y: y,
                Z: z,
                DestX: x + 20.0,
                DestY: y,
                DestZ: z,
                ..Default::default()
            })
            .await;
        alice.frames_so_far().await;
    }
    assert_eq!((clears(), scene.coins(1)), (vec![(TRIO, 1)], MOST - PRICE));

    let lobby = frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap();
    alice.write(lobby).await;
    while field_u16(&alice.read().await, 2).unwrap() != opcode::S_RETURN_TO_LOBBY {}
    drop(alice);
    let mut alice = TestClient::select(scene.address, "first", 1).await;
    let entry = &alice.entry;
    assert_eq!((entry.Zone, [entry.X, entry.Y, entry.Z]), (TRIO, [x, y, z]));
    alice.enter().await;
    let frames = alice.frames_so_far().await;
    let spawns = frames
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_NPC);
    assert_eq!(spawns.count(), 0, "the monster is as dead as before");
    assert_eq!((clears(), scene.coins(1)), (vec![(TRIO, 1)], MOST - PRICE));
    // Outside the run is over. The next one is another, in a new copy.
    console(&mut alice, "/@leave_dungeon").await;
    assert_eq!(arrive(&mut alice).await, OUTSIDE);
    alice.receive_next::<S_LEAVE_PARTY>().await;
    alice.send(wish(TRIO, &[(1, DAMAGE)])).await;
    asked(&mut alice, TRIO).await;
    drop(alice);
    scene.server.await.unwrap();
}

#[tokio::test]
async fn each_copy_gives_its_loot_once_and_for_coins() {
    let scene = scene(MOST as usize / PRICE as usize + 1, true).await;
    let mut alice = scene.alice().await;
    let [x, y, z] = tera_assets::dungeon_place(CATACOMBS)
        .unwrap()
        .start
        .unwrap()
        .0;
    let clears = || {
        let clears = scene.db.lock().dungeon_clears(1).unwrap();
        clears.first().map_or(0, |&(_, count)| count)
    };
    for run in 1..=MOST / PRICE {
        alice.send(wish(CATACOMBS, &[(1, DAMAGE)])).await;
        asked(&mut alice, CATACOMBS).await;
        enter(&mut alice, CATACOMBS).await;
        let mut frames = Vec::new();
        // It goes on striking where the boss stood: nothing comes back in this copy.
        let mut after = 0;
        while after < 3 {
            after += i32::from(i64::from(clears()) >= i64::from(run));
            alice
                .send(C_START_SKILL {
                    SkillId: (1u64 << 28) | 10100,
                    X: x,
                    Y: y,
                    Z: z,
                    DestX: x + 20.0,
                    DestY: y,
                    DestZ: z,
                    ..Default::default()
                })
                .await;
            frames.extend(alice.frames_so_far().await);
        }
        let drops = frames
            .iter()
            .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_DROPITEM)
            .map(|frame| S_SPAWN_DROPITEM::decode(frame).unwrap());
        let fragments = drops.filter(|drop| drop.Item as i32 == FRAGMENT);
        assert_eq!(fragments.count(), 3, "run {run}");
        assert_eq!(scene.coins(1), MOST - run * PRICE);
        console(&mut alice, "/@leave_dungeon").await;
        assert_eq!(arrive(&mut alice).await, OUTSIDE);
        alice.receive_next::<S_LEAVE_PARTY>().await;
        // A new login ends the fight at once.
        drop(alice);
        alice = scene.alice().await;
    }
    // What is left does not pay for another run.
    assert!((1..PRICE).contains(&scene.coins(1)));
    alice.send(wish(CATACOMBS, &[(1, DAMAGE)])).await;
    alice.receive_next::<S_PLAYER_LACK_OF_ACTPOINT>().await;
    assert_eq!(i64::from(clears()), i64::from(MOST / PRICE));
    drop(alice);
    scene.server.await.unwrap();
}

#[tokio::test]
async fn a_dungeon_without_entries_and_price_is_announced_too() {
    assert!(tera_assets::dungeon_rule(FREE).is_none());
    let scene = scene(1, true).await;
    let mut alice = scene.alice().await;
    console(&mut alice, "/@level 60").await;
    alice.frames_so_far().await;
    alice.send(wish(FREE, &[(1, DAMAGE)])).await;
    asked(&mut alice, FREE).await;
    enter(&mut alice, FREE).await;
    assert_eq!(
        alice.receive_next::<S_ENTER_DUNGEON>().await.Id,
        FREE as u32
    );
    drop(alice);
    scene.server.await.unwrap();
}

#[tokio::test]
async fn who_left_by_a_scroll_is_not_sent_back_at_the_next_portal() {
    let scene = scene(2, true).await;
    let mut alice = scene.alice().await;
    alice.send(wish(HIDEOUT, &[(1, DAMAGE)])).await;
    asked(&mut alice, HIDEOUT).await;
    enter(&mut alice, HIDEOUT).await;
    // Out by another way, and gone while the map loads.
    console(&mut alice, "/@teleport 7001 119824 25332 2801").await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, 7001);
    let lobby = frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap();
    alice.write(lobby).await;
    while field_u16(&alice.read().await, 2).unwrap() != opcode::S_RETURN_TO_LOBBY {}
    drop(alice);
    let mut alice = TestClient::select(scene.address, "first", 1).await;
    assert_eq!(alice.entry.Zone, 7001);
    alice.enter().await;
    console(&mut alice, "/@level 20").await;
    console(&mut alice, &format!("/@teleport {HIDEOUT} 76339 583 310")).await;
    assert_eq!(arrive(&mut alice).await.0, HIDEOUT);
    let frames = alice.frames_so_far().await;
    let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    assert!(!codes.into_iter().any(|code| code == opcode::S_LOAD_TOPO));
    drop(alice);
    scene.server.await.unwrap();
}

/// Reads until the abnormality `id` begins; which others have begun by then.
async fn begins(client: &mut TestClient, id: u32) -> Vec<u32> {
    let mut before = Vec::new();
    loop {
        let begun = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
        if begun.Id == id {
            return before;
        }
        before.push(begun.Id);
    }
}

async fn ends(client: &mut TestClient, id: u32) {
    while client.receive_next::<S_ABNORMALITY_END>().await.Id != id {}
}

#[tokio::test]
async fn rookies_of_a_dungeon_are_helped_and_bring_their_party_luck() {
    let scene = scene(2, true).await;
    for run in 0..10 {
        let mut db = scene.db.lock();
        db.clear_dungeon(2, HIDEOUT, 1_000 + run, None).unwrap();
    }
    let (mut alice, mut boris) = scene.pair().await;
    alice.send(wish(HIDEOUT, &[(1, DAMAGE), (2, DAMAGE)])).await;
    asked(&mut alice, HIDEOUT).await;
    asked(&mut boris, HIDEOUT).await;
    enter(&mut alice, HIDEOUT).await;
    assert_eq!(begins(&mut alice, LUCK).await, [OVERSIGHT, BLESSING]);
    told(&mut alice, "SMT_GET_DUNGEON_NEWBIE_BONUS").await;

    // Boris knows the dungeon well.
    enter(&mut boris, HIDEOUT).await;
    assert!(begins(&mut boris, LUCK).await.is_empty());
    told(&mut boris, "SMT_GET_DUNGEON_NEWBIE_BONUS").await;
    // The pair is counted for both.
    begins(&mut alice, JOY).await;

    // The luck goes with the rookie, who gets the resurrection once in this copy.
    step_out(&mut alice).await;
    ends(&mut boris, LUCK).await;
    enter(&mut alice, HIDEOUT).await;
    assert_eq!(begins(&mut alice, LUCK).await, [BLESSING]);
    begins(&mut boris, LUCK).await;
    drop((alice, boris));
    scene.server.await.unwrap();
}

/// The pieces the boss of the trio drops for Alice, who has cleared it `clears` times.
async fn pieces(clears: u64) -> usize {
    let scene = scene(1, true).await;
    for run in 0..clears {
        let mut db = scene.db.lock();
        db.clear_dungeon(1, TRIO, 1_000 + run, None).unwrap();
    }
    let mut alice = scene.alice().await;
    alice.send(wish(TRIO, &[(1, DAMAGE)])).await;
    asked(&mut alice, TRIO).await;
    enter(&mut alice, TRIO).await;
    let [x, y, z] = tera_assets::dungeon_place(TRIO).unwrap().start.unwrap().0;
    let mut drops = 0;
    while drops == 0 {
        alice
            .send(C_START_SKILL {
                SkillId: (1u64 << 28) | 10100,
                X: x,
                Y: y,
                Z: z,
                DestX: x + 20.0,
                DestY: y,
                DestZ: z,
                ..Default::default()
            })
            .await;
        let frames = alice.frames_so_far().await;
        let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
        drops = codes
            .filter(|&code| code == opcode::S_SPAWN_DROPITEM)
            .count();
    }
    drop(alice);
    scene.server.await.unwrap();
    drops
}

#[tokio::test]
async fn a_rookie_makes_the_loot_of_the_last_boss_likelier() {
    assert_eq!(pieces(9).await, LIKELY, "four of five are certain now");
    assert!(pieces(10).await < LIKELY);
}
