// SPDX-License-Identifier: AGPL-3.0-only
use parking_lot::Mutex;

use std::{path::Path, sync::Arc, time::Duration};

use tera_database::Store;
use tera_protocol::{packets::*, wire::Packet};

use super::*;
use crate::session::transport::read_frame;
use crate::session::{ServerContext, serve};
use std::io;
use tera_crypto::Session;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::OpcodeMap;
use tera_protocol::{field_u16, frame, opcode};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio::{net::TcpListener, task::JoinSet};

mod abnormalities;
mod combat;
mod fallback_usage;
mod gm;
mod inventory;
mod journal;
mod merchant;
mod npc_ai;
mod quest_world;
mod services;
mod skills;
mod work_outcomes;
mod world_content;
mod world_interactions;

struct TestClient {
    stream: TcpStream,
    crypto: Session,
    skills: S_SKILL_LIST,
    completed: S_COMPLETED_MISSION_INFO,
    journal: S_QUEST_INFO,
    /// The achievement list pushed at world entry.
    achievements: S_LOAD_ACHIEVEMENT_LIST,
    stats: S_PLAYER_STAT_UPDATE,
    /// Area section item rules, collected aside: the client keeps them as background state.
    item_rules: Vec<S_ENABLE_DISABLE_SELLABLE_ITEM_LIST>,
}

impl TestClient {
    async fn connect(address: std::net::SocketAddr, account: &str, id: i32) -> Self {
        let mut stream = TcpStream::connect(address).await.unwrap();
        assert_eq!(stream.read_u32_le().await.unwrap(), 1);
        let client_keys = [[0x17; 128], [0xfe; 128]];
        let mut server_keys = [[0; 128]; 2];
        for (client, server) in client_keys.iter().zip(&mut server_keys) {
            stream.write_all(client).await.unwrap();
            stream.read_exact(server).await.unwrap();
        }
        let crypto = Session::client(
            &client_keys[0],
            &client_keys[1],
            &server_keys[0],
            &server_keys[1],
        );
        let mut client = Self {
            stream,
            crypto,
            skills: S_SKILL_LIST::default(),
            completed: S_COMPLETED_MISSION_INFO::default(),
            journal: S_QUEST_INFO::default(),
            achievements: S_LOAD_ACHIEVEMENT_LIST::default(),
            stats: S_PLAYER_STAT_UPDATE::default(),
            item_rules: Vec::new(),
        };
        let mut login = vec![10, 0, 0, 0, 0, 0]; // name offset, empty ticket
        login.extend(account.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        client
            .write(frame(opcode::C_LOGIN_ARBITER, &login).unwrap())
            .await;
        assert_eq!(
            client.receive::<S_LOADING_SCREEN_CONTROL_INFO>().await.Unk1,
            0
        );
        let playtime = client.receive::<S_REMAIN_PLAY_TIME>().await;
        assert_eq!((playtime.Type, playtime.Seconds), (6, 0));
        assert!(client.receive::<S_LOGIN_ARBITER>().await.Passed);
        let account_info = client.receive::<S_LOGIN_ACCOUNT_INFO>().await;
        assert_eq!(
            (account_info.Unk1, account_info.ServerName.as_str()),
            (1, "Test")
        );

        client
            .write(frame(opcode::C_SELECT_USER, &id.to_le_bytes()).unwrap())
            .await;
        client.expect(opcode::S_SELECT_USER).await;
        client.expect(opcode::S_LOGIN).await;
        client.expect(opcode::S_LOAD_TOPO).await;
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        client.expect(opcode::S_SPAWN_ME).await;
        client.expect(opcode::S_CURRENT_CHANNEL).await;
        client.expect(opcode::S_SERVER_TIME).await;
        client.expect(opcode::S_GUARD_PK_POLICY).await;
        client.stats = client.receive().await;
        client.expect(opcode::S_PLAYER_CHANGE_STAMINA).await;
        client.expect(opcode::S_PLAYER_CHANGE_MP).await;
        client.expect(opcode::S_INVEN_USERDATA).await;
        client.expect(opcode::S_ITEMLIST).await;
        client.expect(opcode::S_ITEMLIST).await;
        client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
        client.skills = client.receive().await;
        client.expect(opcode::S_CLEAR_QUEST_INFO).await;
        client
            .expect(opcode::S_CLEAR_WORLD_QUEST_VILLAGER_INFO)
            .await;
        client.completed = client.receive().await;
        client.journal = client.receive().await;
        client.expect(opcode::S_DAILY_QUEST_COMPLETE_COUNT).await;
        client.expect(opcode::S_CREST_INFO).await;
        client.achievements = client.receive().await;
        client.expect(opcode::S_VISITED_SECTION_LIST).await;
        client.expect(opcode::S_USER_BLOCK_LIST).await;
        // The first world entry of a connection announces the server in the system chat.
        client.expect(opcode::S_CHAT).await;
        client
    }

    async fn send(&mut self, packet: impl Packet) {
        self.write(packet.encode().unwrap()).await;
    }

    async fn write(&mut self, mut wire: Vec<u8>) {
        self.crypto.outbound.apply(&mut wire);
        self.stream.write_all(&wire).await.unwrap();
    }

    async fn read(&mut self) -> Vec<u8> {
        loop {
            let frame = tokio::time::timeout(
                Duration::from_secs(3),
                read_frame(&mut self.stream, &mut self.crypto.inbound),
            )
            .await
            .expect("response deadline")
            .unwrap();
            if field_u16(&frame, 2).unwrap() != S_ENABLE_DISABLE_SELLABLE_ITEM_LIST::OPCODE {
                return frame;
            }
            self.item_rules
                .push(S_ENABLE_DISABLE_SELLABLE_ITEM_LIST::decode(&frame).unwrap());
        }
    }

    /// Reads frames until one of type `P` arrives, skipping the others.
    async fn receive_next<P: Packet>(&mut self) -> P {
        loop {
            let bytes = self.read().await;
            if field_u16(&bytes, 2).unwrap() == P::OPCODE {
                return P::decode(&bytes).unwrap();
            }
        }
    }

    async fn expect(&mut self, opcode: u16) -> Vec<u8> {
        let packet = self.read().await;
        assert_eq!(field_u16(&packet, 2).unwrap(), opcode);
        packet
    }

    async fn receive<P: Packet>(&mut self) -> P {
        P::decode(&self.expect(P::OPCODE).await).unwrap()
    }
}

async fn start_test_world(
    solo_zone: Option<i32>,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let db = test_store(Path::new(":memory:"));
    host_test_world(db, Arc::default(), solo_zone, 2).await
}

fn test_store(path: &Path) -> persistence::Database {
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
fn empty_inventory_fixture(path: &Path) -> persistence::Database {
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

async fn host_test_world(
    db: persistence::Database,
    catalog: Arc<RuntimeCatalog>,
    solo_zone: Option<i32>,
    connections: usize,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let (address, server, _) = host_test_world_observed(db, catalog, solo_zone, connections).await;
    (address, server)
}

async fn host_test_world_observed(
    db: persistence::Database,
    catalog: Arc<RuntimeCatalog>,
    solo_zone: Option<i32>,
    connections: usize,
) -> (
    std::net::SocketAddr,
    tokio::task::JoinHandle<()>,
    Arc<fallbacks::Usage>,
) {
    let opcodes = Arc::new(OpcodeMap::load(None).unwrap());
    let players = online::Players::default();
    players.lock().solo_zones.extend(solo_zone);
    let parties = party::Parties::default();
    let world_npcs = npcs::WorldNpcs::default();
    world_npcs.lock().attach_catalog(catalog.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let report = Arc::new(fallbacks::Usage::default());
    let fallback_usage = report.clone();
    let server = tokio::spawn(async move {
        let sim_npcs = world_npcs.clone();
        let sim_players = players.clone();
        let sim_fallbacks = fallback_usage.clone();
        let sim = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(80));
            loop {
                interval.tick().await;
                sim_npcs.lock().tick(&sim_players, &sim_fallbacks, None);
            }
        });
        let mut sessions = JoinSet::new();
        for _ in 0..connections {
            let (socket, _) = listener.accept().await.unwrap();
            let ctx = ServerContext {
                name: "Test".into(),
                db: db.clone(),
                players: players.clone(),
                parties: parties.clone(),
                npcs: world_npcs.clone(),
                opcodes: opcodes.clone(),
                catalog: catalog.clone(),
                fallback_usage: fallback_usage.clone(),
                trace_work_travel: false,
                timing: None,
                status_port: 7802,
            };
            sessions.spawn(async move { serve(socket, ctx).await });
        }
        while let Some(result) = sessions.join_next().await {
            let error = result.unwrap().unwrap_err();
            assert!(
                matches!(
                    error.kind(),
                    io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                ),
                "{error:?}"
            );
        }
        sim.abort();
    });
    (address, server, report)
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
    assert!(boris.receive::<S_FRIEND_LIST>().await.Friends.is_empty());

    boris
        .send(C_ADD_FRIEND {
            Name: "Alice".into(),
            ..Default::default()
        })
        .await;
    let friend = boris.receive::<S_ADD_FRIEND>().await;
    assert_eq!(boris.receive::<S_FRIEND_LIST>().await.Friends[0].Status, 0);
    boris.send(C_DELETE_FRIEND { Id: friend.Id }).await;
    boris.expect(opcode::S_DELETE_FRIEND).await;
    assert!(boris.receive::<S_FRIEND_LIST>().await.Friends.is_empty());
    boris
        .send(C_BLOCK_USER {
            Name: "Alice".into(),
            ServerId: 2800,
        })
        .await;
    let block = boris
        .receive::<S_USER_BLOCK_LIST>()
        .await
        .BlockList
        .remove(0);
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
    assert!(
        boris
            .receive::<S_USER_BLOCK_LIST>()
            .await
            .BlockList
            .is_empty()
    );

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
    boris.expect(opcode::S_BEGIN_THROUGH_ARBITER_CONTRACT).await;
    let response = C_ACCEPT_CONTRACT {
        Type: 4,
        Id: invite.Id,
    };
    alice.send(response).await; // Only the recipient may answer.
    alice
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    alice.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    let mut arbiter_response = vec![0; 8];
    arbiter_response.extend(30u16.to_le_bytes());
    arbiter_response.extend(4u32.to_le_bytes());
    arbiter_response.extend((invite.Id as u64).to_le_bytes());
    arbiter_response.extend(1u32.to_le_bytes());
    boris
        .write(frame(opcode::C_REPLY_THROUGH_ARBITER_CONTRACT, &arbiter_response).unwrap())
        .await;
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
    alice.expect(opcode::S_LEAVE_PARTY).await;
    assert_eq!(alice.receive::<S_PARTY_INFO>().await.PartyId, 0);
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
    boris
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    boris.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;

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
