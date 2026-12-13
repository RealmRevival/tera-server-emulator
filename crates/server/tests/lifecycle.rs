// SPDX-License-Identifier: AGPL-3.0-only

use parking_lot::Mutex;
use std::{io, net::TcpListener, path::Path, sync::Arc, time::Duration};
use tera_database::Store;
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
    let status = TcpListener::bind("127.0.0.1:0").unwrap();
    let game = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = game.local_addr().unwrap();
    let mut cfg = config();
    cfg.status_port = status.local_addr().unwrap().port();
    cfg.game_port = addr.port();
    drop(game);
    assert_eq!(
        spawn_server(cfg).await.err().unwrap().kind(),
        io::ErrorKind::AddrInUse
    );
    let _game = TcpListener::bind(addr).unwrap();
}

#[tokio::test]
async fn ephemeral_status_and_game_ports_can_restart() {
    tokio::time::timeout(Duration::from_secs(5), async {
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
    .unwrap()
}

pub mod common;

#[tokio::test]
async fn encrypted_client_reconnects_to_the_same_store() {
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
    let first = common::HeadlessClient::connect(server.game_addr, "first", 1).await;
    server.shutdown().await.unwrap();
    drop(first);
    let mut cfg = ServerConfig::new(db, Arc::default()).unwrap();
    cfg.name = "Test".into();
    let second = spawn_server(cfg).await.unwrap();
    let _client = common::HeadlessClient::connect(second.game_addr, "first", 1).await;
    second.shutdown().await.unwrap();
}
