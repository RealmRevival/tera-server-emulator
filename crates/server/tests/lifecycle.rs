// SPDX-License-Identifier: AGPL-3.0-only

use emu_testkit::{Reservation, assert_released, bounded};
use parking_lot::Mutex;
use std::{io, path::Path, sync::Arc, time::Duration};
use tera_database::Store;
use tera_protocol::{frame, opcode};
use tera_server::{ServerConfig, spawn_server};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

fn config() -> ServerConfig {
    let db = Arc::new(Mutex::new(Store::open(Path::new(":memory:")).unwrap()));
    ServerConfig::new(db, Arc::default()).unwrap()
}

#[tokio::test]
async fn busy_status_port_rolls_back_game_bind() {
    let status = Reservation::new().unwrap();
    let game = Reservation::new().unwrap();
    let addr = game.addr();
    let mut cfg = config();
    cfg.status_port = status.addr().port();
    cfg.game_port = addr.port();
    drop(game);
    assert_eq!(
        spawn_server(cfg).await.err().unwrap().kind(),
        io::ErrorKind::AddrInUse
    );
    assert_released(&[addr]);
}

#[tokio::test]
async fn ephemeral_status_and_game_ports_can_restart() {
    bounded("restart", Duration::from_secs(10), async {
        let server = spawn_server(config()).await.unwrap();
        let mut next = config();
        next.status_port = server.status_addr.port();
        next.game_port = server.game_addr.port();
        let mut status = TcpStream::connect(server.status_addr).await.unwrap();
        status
            .write_all(b"GET /api/status HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut text = String::new();
        status.read_to_string(&mut text).await.unwrap();
        assert!(text.starts_with("HTTP/1.1 200"));
        assert!(text.contains("\"online\":0"));
        let mut game = TcpStream::connect(server.game_addr).await.unwrap();
        assert_eq!(game.read_u32_le().await.unwrap(), 1);
        server.shutdown().await.unwrap();
        drop(game);
        spawn_server(next).await.unwrap().shutdown().await.unwrap();
    })
    .await
}

pub mod common;

#[tokio::test]
async fn encrypted_client_reconnects_after_shutdown_during_travel() {
    bounded("encrypted reconnect", Duration::from_secs(30), async {
        let mut cfg = config();
        cfg.name = "Test".into();
        let db = cfg.db.clone();
        db.lock()
            .create(
                "first",
                &tera_protocol::packets::C_CREATE_USER {
                    Name: "Alice".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let server = spawn_server(cfg).await.unwrap();
        let mut first = common::HeadlessClient::connect(server.game_addr, "first", 1).await;
        first.unstuck().await;
        let target = first
            .receive_next::<tera_protocol::packets::S_LOAD_TOPO>()
            .await;
        // Shut down before the client acknowledges the new topology.
        server.shutdown().await.unwrap();
        drop(first);
        let mut cfg = ServerConfig::new(db, Arc::default()).unwrap();
        cfg.name = "Test".into();
        let second = spawn_server(cfg).await.unwrap();
        let entry = common::HeadlessClient::connect(second.game_addr, "first", 1)
            .await
            .entry;
        assert_eq!(target.Zone, 5);
        assert_eq!(
            (entry.Zone, entry.X, entry.Y, entry.Z),
            (target.Zone, target.X, target.Y, target.Z)
        );
        second.shutdown().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_connection_that_does_not_log_in_is_closed() {
    let mut cfg = config();
    cfg.login_deadline = Duration::ZERO;
    let server = spawn_server(cfg).await.unwrap();
    let mut client = common::HeadlessClient::handshake(server.game_addr).await;
    let mut rest = [0; 16];
    let end = client.stream.read(&mut rest).await;
    assert!(end.is_err() || end.is_ok_and(|read| read == 0));
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_client_that_has_logged_in_may_stay_in_the_lobby() {
    let mut cfg = config();
    cfg.name = "Test".into();
    cfg.login_deadline = Duration::from_secs(5);
    let limit = cfg.login_deadline;
    let server = spawn_server(cfg).await.unwrap();
    let mut client = common::HeadlessClient::login(server.game_addr, "first").await;
    tokio::time::sleep(limit).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    server.shutdown().await.unwrap();
}
