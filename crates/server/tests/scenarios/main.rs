// SPDX-License-Identifier: AGPL-3.0-only

//! Encrypted loopback scenarios: each test hosts an in-process world through the public
//! `ServerConfig`/`spawn_server` API and drives it with headless clients.
use parking_lot::Mutex;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use tera_database::Store;
use tera_protocol::{packets::*, wire::Packet};

#[path = "../common/mod.rs"]
mod common;
use common::HeadlessClient as TestClient;
use kit::*;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{field_u16, frame, opcode};
use tera_server::{Database, ServerConfig, spawn_server};
use tokio::io::AsyncWriteExt;

mod abnormalities;
mod abnormality_lifecycle;
mod abnormality_stats;
mod ace_dungeons;
mod at_once;
mod auras;
mod battlegrounds;
mod binding;
mod blocks;
mod boards;
mod boosts;
mod boxes;
mod broker;
mod campfires;
mod cards;
mod chat_channels;
mod class_chains;
mod class_mechanics;
mod class_passives;
mod coins;
mod combat;
mod combining;
mod companion_adventures;
mod companion_clothes;
mod companion_growth;
mod companion_looks;
mod companions;
mod costume_emotes;
mod crafting;
mod crystals;
mod cubes;
mod deletions;
mod dismantling;
mod dressing_room;
mod duels;
mod dungeon_retries;
mod dungeon_visits;
mod dungeon_waves;
mod enchant_scrolls;
mod enchanting;
mod ep;
mod etching;
mod fallback_usage;
mod fishing;
mod fixed_damage;
mod friends;
mod gear;
mod glyphs;
mod gm;
mod group_duels;
mod guardian;
mod guild_wars;
mod guilds;
mod haggling;
mod healers;
mod healing;
mod held_monsters;
mod inventory;
mod journal;
mod journeys;
mod jump_gears;
mod kill_shares;
mod kit;
mod landing;
mod lifetimes;
mod looks;
mod mail;
mod matching;
mod megaphone;
mod merchant;
mod monster_projectiles;
mod monster_stats;
mod motes;
mod noctenium;
mod npc_ai;
mod options;
mod party;
mod passivities;
mod pledges;
mod pockets;
mod point_shops;
mod polishing;
mod quest_world;
mod rankings;
mod reactions;
mod resurrection;
mod rewards;
mod riding;
mod services;
mod skills;
mod switches;
mod target_count;
mod token_merchants;
mod token_shops;
mod trades;
mod travel;
mod vanguard;
mod weak_side;
mod work_outcomes;
mod world_content;
mod world_interactions;

async fn start_test_world(
    solo_zone: Option<i32>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let db = test_store(Path::new(":memory:"));
    host_test_world(db, Arc::default(), solo_zone, 2).await
}

fn test_store(path: &Path) -> Database {
    let db = Arc::new(Mutex::new(Store::open(path).unwrap()));
    for (account, name) in [("first", "Alice"), ("second", "Boris")] {
        db.lock()
            .create(
                account,
                &C_CREATE_USER {
                    Name: name.into(),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    db
}

// These characters have already used or discarded their starter loadout.
fn empty_inventory_fixture(path: &Path) -> Database {
    let store = test_store(path);
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(
            "INSERT INTO equipment_seeded SELECT id FROM characters;
         INSERT INTO inventory_seeded SELECT id FROM characters;",
        )
        .unwrap();
    store
}

/// Player game IDs on the wire tag the character ID with the user object class bit.
fn player_game_id(character_id: i32) -> u64 {
    0x0000_8000_0000_0000 | u64::from(character_id as u32)
}

async fn host_test_world(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    solo_zone: Option<i32>,
    connections: usize,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    host_test_world_reporting(db, catalog, solo_zone, connections, None).await
}

/// Hosts a scenario world that writes its fallback usage report to `fallback_report` when the
/// last scenario client disconnects.
async fn host_test_world_reporting(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    solo_zone: Option<i32>,
    connections: usize,
    fallback_report: Option<PathBuf>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    common::simulate_time();
    db.lock().write_carelessly().unwrap();
    let mut config = ServerConfig::new(db, catalog).unwrap();
    config.solo_zones.extend(solo_zone);
    config.scenario_connections = Some(connections);
    config.fallback_path = fallback_report;
    // Scenarios place their player with jumps no runner could make.
    config.movement_checks = false;
    host(config).await
}

/// The same with the checks of movement that players have.
async fn host_checked_world(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    connections: usize,
) -> std::net::SocketAddr {
    let mut config = ServerConfig::new(db, catalog).unwrap();
    config.scenario_connections = Some(connections);
    host(config).await.0
}

async fn host(mut config: ServerConfig) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    config.name = "Test".into();
    let server = spawn_server(config).await.unwrap();
    let address = server.game_addr;
    let task = tokio::spawn(async move { server.run_until(std::future::pending()).await.unwrap() });
    (address, task)
}

#[tokio::test]
async fn encrypted_clients_replicate_peers_and_exchange_social_packets() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;

    let alice_actor = boris.receive::<S_SPAWN_USER>().await;
    let boris_actor = alice.receive::<S_SPAWN_USER>().await;
    assert_eq!(alice_actor.Name, "Alice");
    assert_eq!(boris_actor.Name, "Boris");
    boris
        .send(C_PLAYER_LOCATION {
            X: 16510.0,
            Y: 1253.0,
            Z: -4410.0,
            Heading: 92,
            DestX: 16520.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    assert_eq!(
        boris.receive::<S_DESPAWN_USER>().await.GameId,
        alice_actor.GameId
    );
    assert_eq!(boris.receive::<S_SPAWN_USER>().await, alice_actor);
    let movement = alice.receive::<S_USER_LOCATION>().await;
    assert_eq!(movement.GameId, boris_actor.GameId);
    assert_eq!((movement.X, movement.Heading), (16510.0, 92));
    alice
        .send(C_SOCIAL {
            Emote: 3,
            ..Default::default()
        })
        .await;
    assert_eq!(
        boris.receive::<S_SOCIAL>().await,
        alice.receive::<S_SOCIAL>().await
    );

    // A peer response can arrive while a different packet is only half read.
    let mut partial = frame(opcode::C_UPDATE_FRIEND_INFO, &[]).unwrap();
    boris.crypto.outbound.apply(&mut partial);
    boris.stream.write_all(&partial[..2]).await.unwrap();
    let whisper = C_WHISPER {
        Target: "Boris".into(),
        Message: "Salut!".into(),
    };
    alice.send(whisper.clone()).await;
    let delivered = boris.receive::<S_WHISPER>().await;
    assert_eq!(alice.receive::<S_WHISPER>().await, delivered);
    assert_eq!(delivered.Message, "Salut!");
    boris.stream.write_all(&partial[2..]).await.unwrap();
    assert!(
        boris
            .receive::<S_FRIEND_GROUP_LIST>()
            .await
            .Groups
            .is_empty()
    );
    assert!(boris.receive::<S_FRIEND_LIST>().await.Friends.is_empty());
    boris.expect(opcode::S_UPDATE_FRIEND_INFO).await;

    boris
        .send(C_ADD_FRIEND {
            Name: "Alice".into(),
            ..Default::default()
        })
        .await;
    boris.expect(opcode::S_FRIEND_GROUP_LIST).await;
    let friend = boris.receive::<S_FRIEND_LIST>().await.Friends.remove(0);
    assert_eq!((friend.Group, friend.Type), (0, 1));
    // Alice sees the request at once.
    alice.expect(opcode::S_FRIEND_GROUP_LIST).await;
    let request = alice.receive::<S_FRIEND_LIST>().await.Friends.remove(0);
    assert_eq!((request.Name.as_str(), request.Type), ("Boris", 2));
    alice.expect(opcode::S_UPDATE_FRIEND_INFO).await;
    let states = boris.receive::<S_UPDATE_FRIEND_INFO>().await;
    // An unanswered request does not tell that Alice is online.
    assert_eq!(states.Friends[0].Status, 2);

    // A group with the friend in it, renamed, then deleted: the friend stays.
    boris
        .send(C_ADD_FRIEND_GROUP {
            Friends: vec![FriendIdEntry { Id: friend.Id }],
            Name: "Raiders".into(),
            ..Default::default()
        })
        .await;
    let groups = boris.receive::<S_FRIEND_GROUP_LIST>().await.Groups;
    assert_eq!((groups.len(), groups[0].Name.as_str()), (1, "Raiders"));
    let id = groups[0].Id;
    assert_eq!(boris.receive::<S_FRIEND_LIST>().await.Friends[0].Group, id);
    boris.expect(opcode::S_UPDATE_FRIEND_INFO).await;
    boris
        .send(C_EDIT_FRIEND_GROUP {
            Friends: vec![FriendMoveEntry {
                Friend: friend.Id,
                Group: 0,
            }],
            Name: "Old raiders".into(),
            Id: id as u32,
        })
        .await;
    let groups = boris.receive::<S_FRIEND_GROUP_LIST>().await.Groups;
    assert_eq!(groups[0].Name, "Old raiders");
    assert_eq!(boris.receive::<S_FRIEND_LIST>().await.Friends[0].Group, 0);
    boris.expect(opcode::S_UPDATE_FRIEND_INFO).await;
    boris.send(C_DELETE_FRIEND_GROUP { Id: id as u32 }).await;
    assert!(
        boris
            .receive::<S_FRIEND_GROUP_LIST>()
            .await
            .Groups
            .is_empty()
    );
    assert_eq!(boris.receive::<S_FRIEND_LIST>().await.Friends.len(), 1);
    boris.expect(opcode::S_UPDATE_FRIEND_INFO).await;
    boris
        .send(C_UPDATE_MY_DESCRIPTION {
            Text: " Hello ".into(),
        })
        .await;
    assert_eq!(boris.receive::<S_MY_DESCRIPTION>().await.Text, "Hello");

    boris.send(C_DELETE_FRIEND { Id: friend.Id }).await;
    boris.expect(opcode::S_DELETE_FRIEND).await;
    boris.expect(opcode::S_FRIEND_GROUP_LIST).await;
    let list = boris.receive::<S_FRIEND_LIST>().await;
    // The description of a character is not the introduction that friends read.
    assert!(list.Friends.is_empty() && list.PersonalNote.is_empty());
    boris.expect(opcode::S_UPDATE_FRIEND_INFO).await;
    // The withdrawn request leaves Alice's list too.
    assert_eq!(alice.receive::<S_DELETE_FRIEND>().await.Id, request.Id);
    alice.expect(opcode::S_FRIEND_GROUP_LIST).await;
    assert!(alice.receive::<S_FRIEND_LIST>().await.Friends.is_empty());
    alice.expect(opcode::S_UPDATE_FRIEND_INFO).await;
    boris
        .send(C_BLOCK_USER {
            Name: "Alice".into(),
            ServerId: 2800,
        })
        .await;
    let block = boris.receive::<S_ADD_BLOCKED_USER>().await;
    alice.send(whisper).await;
    assert_eq!(
        alice.receive::<S_SYSTEM_MESSAGE>().await.Message,
        format!(
            "@{}",
            tera_protocol::sysmsg::id("SMT_FRIEND_BLOCKED_USER").unwrap()
        )
    );
    boris
        .send(C_REMOVE_BLOCKED_USER {
            PlayerId: block.Id,
            ServerId: 2800,
        })
        .await;
    assert_eq!(boris.receive::<S_REMOVE_BLOCKED_USER>().await.Id, block.Id);

    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: 4,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    let invite = alice.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(boris.receive::<S_REQUEST_CONTRACT>().await, invite);
    let question = boris.receive::<S_BEGIN_THROUGH_ARBITER_CONTRACT>().await;
    let response = C_ACCEPT_CONTRACT {
        Type: 4,
        Id: invite.Id,
    };
    alice.send(response).await; // Only the recipient may answer.
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    alice.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    boris.send(arbiter_reply("Alice", &question, true)).await;
    assert!(
        boris
            .receive::<S_END_THROUGH_ARBITER_CONTRACT>()
            .await
            .Success
    );
    for client in [&mut alice, &mut boris] {
        client.expect(opcode::S_ACCEPT_CONTRACT).await;
        let roster = client.receive::<S_PARTY_MEMBER_LIST>().await;
        assert_eq!(roster.LeaderPlayerId, 1);
        assert_eq!(roster.Members.len(), 2);
        for _ in 0..2 {
            client.expect(opcode::S_PARTY_INFO).await;
            let vitals = client.receive::<S_PARTY_MEMBER_STAT_UPDATE>().await;
            let max_hp = tera_database::class_max_vitals(0, 1).0;
            assert_eq!((vitals.CurHp, vitals.MaxHp), (max_hp, max_hp));
        }
    }
    boris
        .send(C_CHAT {
            Channel: 1,
            Message: "Party chat".into(),
        })
        .await;
    assert_eq!(
        alice.receive::<S_CHAT>().await,
        boris.receive::<S_CHAT>().await
    );
    drop(boris);
    assert_eq!(
        alice.receive::<S_DESPAWN_USER>().await.GameId,
        boris_actor.GameId
    );
    // The remaining member hears who is offline, and the party lasts.
    let gone = alice.receive::<S_LOGOUT_PARTY_MEMBER>().await;
    assert_eq!(gone.PlayerId, 2);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn solo_zones_hide_peers_and_local_chat_but_keep_global_chat() {
    let (address, server) = start_test_world(Some(5)).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;

    alice
        .send(C_CHAT {
            Channel: 0,
            Message: "Private area".into(),
        })
        .await;
    assert_eq!(alice.receive::<S_CHAT>().await.Message, "Private area");
    assert!(boris.frames_after(&mut alice).await.is_empty());
    alice.expect(opcode::S_WHISPER).await;

    boris
        .send(C_CHAT {
            Channel: 27,
            Message: "Global".into(),
        })
        .await;
    assert_eq!(
        alice.receive::<S_CHAT>().await,
        boris.receive::<S_CHAT>().await
    );
    drop(boris);
    drop(alice);
    server.await.unwrap();
}

fn rules(temp: &tempfile::TempDir, json: &str) -> Arc<RuntimeCatalog> {
    let path = temp.path().join("gameplay.json");
    std::fs::write(&path, json).unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&path).unwrap();
    Arc::new(catalog)
}

/// The client's answer to `question`, with both IDs it was asked with.
fn arbiter_reply(
    sender: &str,
    question: &S_BEGIN_THROUGH_ARBITER_CONTRACT,
    accept: bool,
) -> C_REPLY_THROUGH_ARBITER_CONTRACT {
    C_REPLY_THROUGH_ARBITER_CONTRACT {
        SenderName: sender.into(),
        Type: question.Type as i32,
        Id: question.Id as i32,
        ArbiterId: question.ArbiterId as i32,
        Answer: if accept { 1 } else { 2 },
        ..Default::default()
    }
}

/// `alice`, who is called Alice, invites `guest` to her party, and the guest accepts.
async fn form_party(alice: &mut TestClient, guest: &mut TestClient, name: &str) {
    form_party_of(alice, "Alice", guest, name).await;
}

/// `leader` invites `guest` to its party, and the guest accepts.
async fn form_party_of(
    leader: &mut TestClient,
    leader_name: &str,
    guest: &mut TestClient,
    name: &str,
) {
    leader
        .send(C_REQUEST_CONTRACT {
            Name: name.into(),
            Type: 4,
            ..Default::default()
        })
        .await;
    let question = guest
        .receive_next::<S_BEGIN_THROUGH_ARBITER_CONTRACT>()
        .await;
    guest
        .send(arbiter_reply(leader_name, &question, true))
        .await;
    leader.receive_next::<S_PARTY_MEMBER_LIST>().await;
    guest.receive_next::<S_PARTY_MEMBER_LIST>().await;
}

async fn ping(client: &mut TestClient) {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
}

async fn move_to(client: &mut TestClient, x: f32) {
    client
        .send(C_PLAYER_LOCATION {
            X: x,
            Y: 1253.0,
            Z: -4410.0,
            DestX: x,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
}

/// Reads until the character's action ends; the last frame is its end.
async fn frames_until_end(client: &mut TestClient) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    loop {
        let frame = client.read().await;
        let ended = field_u16(&frame, 2).unwrap() == opcode::S_ACTION_END
            && S_ACTION_END::decode(&frame).unwrap().GameId == player_game_id(1);
        frames.push(frame);
        if ended {
            return frames;
        }
    }
}

/// A line that broke without a word leaves its session in the world. Whoever logs in again must
/// not wait for that one.
#[tokio::test]
async fn a_new_login_takes_the_character_over_from_an_old_session() {
    let db = test_store(Path::new(":memory:"));
    let (address, server) = host_test_world(db, Arc::default(), None, 3).await;
    let mut old = TestClient::connect(address, "first", 1).await;
    move_to(&mut old, 16_300.0).await;
    old.frames_so_far().await;
    // Another account cannot push her out, whatever character it names.
    let mut boris = TestClient::login(address, "second").await;
    boris
        .write(frame(opcode::C_SELECT_USER, &1i32.to_le_bytes()).unwrap())
        .await;
    ping(&mut boris).await;
    boris.choose(2).await;
    boris.enter().await;
    form_party(&mut old, &mut boris, "Boris").await;

    let mut new = TestClient::connect(address, "first", 1).await;
    // The old session has saved the character before.
    assert_eq!(new.entry.X, 16_300.0);
    // Its place in the party has passed over, and it has told its client why.
    let gone = boris.receive_next::<S_LOGOUT_PARTY_MEMBER>().await;
    assert_eq!(gone.PlayerId, 1);
    let party = new.receive_next::<S_PARTY_MEMBER_LIST>().await.Members;
    assert!(party.len() == 2 && party.iter().all(|member| member.Online));
    let taken = "SMT_LOBBY_CANNOT_CONNECT_ALREADY_LOGIN";
    let taken = tera_protocol::sysmsg::format(taken, &[]);
    while old.receive_next::<S_SYSTEM_MESSAGE>().await.Message != taken {}
    let mut rest = [0; 64];
    let end = tokio::io::AsyncReadExt::read(&mut old.stream, &mut rest).await;
    assert!(end.is_err() || end.is_ok_and(|read| read == 0));
    drop((old, new, boris));
    server.await.unwrap();
}

/// Holds the database until it is dropped, from a thread of its own.
struct Stuck {
    release: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Stuck {
    fn new(db: &Database) -> Self {
        let db = db.clone();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (locked, is_locked) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let _store = db.lock();
            locked.send(()).unwrap();
            let _ = released.recv();
        });
        is_locked.recv().unwrap();
        Self {
            release: Some(release),
            thread: Some(thread),
        }
    }
}

impl Drop for Stuck {
    fn drop(&mut self) {
        drop(self.release.take());
        self.thread.take().unwrap().join().unwrap();
    }
}

#[tokio::test]
async fn a_client_is_told_when_a_character_cannot_be_had() {
    let db = test_store(Path::new(":memory:"));
    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 1).await;
    // Something else holds her and does not give her up.
    assert!(db.lock().select("first", 1).unwrap().is_some());
    let mut new = TestClient::login(address, "first").await;
    new.write(frame(opcode::C_SELECT_USER, &1i32.to_le_bytes()).unwrap())
        .await;
    assert_eq!(
        new.receive::<S_SYSTEM_MESSAGE>().await.Message,
        tera_protocol::sysmsg::format("SMT_LOBBY_CANNOT_CONNECT_ALREADY_LOGIN", &[])
    );
    // It may ask again.
    db.lock().release(1);
    new.choose(1).await;
    drop(new);
    server.await.unwrap();
}
