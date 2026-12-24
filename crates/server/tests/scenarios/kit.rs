// SPDX-License-Identifier: AGPL-3.0-only

//! What the scenarios share. [`Setup`] builds a world of its own step by step and [`World`] is
//! the running one; the functions ask, answer and read what most systems have in common. What
//! only one system needs stays with its scenarios.
use super::*;
use tera_database::Container;
use tera_protocol::sysmsg;

/// Writes a file of the catalog, or any other, into `folder`.
pub fn put(folder: impl AsRef<Path>, name: &str, text: impl AsRef<[u8]>) {
    std::fs::write(folder.as_ref().join(name), text).unwrap();
}

/// A world that is not running yet: a folder with a database and the files of a catalog. Alice
/// (account `first`, 1) and Boris (`second`, 2) live there with empty bags.
pub struct Setup {
    temp: tempfile::TempDir,
    db: Database,
    sql: rusqlite::Connection,
}

impl Setup {
    pub fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        let sql = rusqlite::Connection::open(path).unwrap();
        Self { temp, db, sql }
    }

    /// Adds a file of the catalog. `gameplay.json` holds the rules of the operator, and
    /// `content.json` what the tables of `assets/world` hold in the game.
    pub fn file(self, name: &str, text: impl AsRef<[u8]>) -> Self {
        put(&self.temp, name, text);
        self
    }

    pub fn sql(self, statements: &str) -> Self {
        self.sql.execute_batch(statements).unwrap();
        self
    }

    /// Adds a character of `class` with an account of its own. The next one has the number 3.
    pub fn character(self, account: &str, name: &str, class: i32) -> Self {
        let character = C_CREATE_USER {
            Name: name.into(),
            Class: class,
            ..Default::default()
        };
        assert!(self.db.lock().create(account, &character).unwrap());
        self
    }

    /// Puts all characters on `level`.
    pub fn level(self, level: i32) -> Self {
        self.sql(&format!("UPDATE characters SET level={level}"))
    }

    /// Puts items into the bag of the character `owner`: instance, template, slot and amount.
    pub fn bag(self, owner: i32, items: &[(i64, u32, u32, u32)]) -> Self {
        let items = items.iter();
        let rows = items.map(|&(id, item, slot, amount)| (id, owner, item, 0, slot, amount));
        let rows: Vec<_> = rows.collect();
        self.items(&rows)
    }

    /// Puts items anywhere: instance, owner, template, container, slot and amount.
    pub fn items(self, rows: &[(i64, i32, u32, u32, u32, u32)]) -> Self {
        for &row in rows {
            self.sql
                .execute(
                    "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
                     VALUES (?1,?2,?3,?4,?5,?6)",
                    row,
                )
                .unwrap();
        }
        self
    }

    /// Runs the world until `connections` clients have come and gone.
    pub async fn host(self, connections: usize) -> World {
        self.host_with(connections, None).await
    }

    /// The same, and at its end it writes down in `report` which fallbacks it used.
    pub async fn host_reporting(self, connections: usize, report: PathBuf) -> World {
        self.host_with(connections, Some(report)).await
    }

    async fn host_with(self, connections: usize, report: Option<PathBuf>) -> World {
        let mut catalog = RuntimeCatalog::from_cache(self.temp.path()).unwrap();
        let rules = self.temp.path().join("gameplay.json");
        if rules.exists() {
            catalog.load_gameplay_rules(&rules).unwrap();
        }
        let content = self.temp.path().join("content.json");
        catalog.load_world_content(&content).unwrap();
        let catalog = Arc::new(catalog);
        let (address, server) =
            host_test_world_reporting(self.db.clone(), catalog.clone(), None, connections, report)
                .await;
        World {
            address,
            catalog,
            db: self.db,
            sql: self.sql,
            server,
            _temp: self.temp,
        }
    }
}

/// A running world.
pub struct World {
    pub address: std::net::SocketAddr,
    pub catalog: Arc<RuntimeCatalog>,
    pub db: Database,
    /// A second way into the database, past the server.
    pub sql: rusqlite::Connection,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

impl World {
    pub async fn alice(&self) -> TestClient {
        TestClient::connect(self.address, "first", 1).await
    }

    pub async fn boris(&self) -> TestClient {
        TestClient::connect(self.address, "second", 2).await
    }

    /// Waits until the server has written everything down and is gone. The clients must have left.
    pub async fn end(self) {
        self.server.await.unwrap();
    }
}

/// The action ID of a player's skill.
pub fn action(skill: u32) -> u64 {
    (1u64 << 28) | u64::from(skill)
}

/// A line for the chat; `/@` leads a command.
pub fn chat(line: &str) -> C_CHAT {
    C_CHAT {
        Message: line.into(),
        Channel: 0,
    }
}

pub async fn console(client: &mut TestClient, line: &str) {
    client.send(chat(line)).await;
}

/// Sends a request without contents.
pub async fn send_empty(client: &mut TestClient, code: u16) {
    client.write(frame(code, &[]).unwrap()).await;
}

/// Reports the map of the last `S_LOAD_TOPO` as loaded.
pub async fn arrive(client: &mut TestClient) {
    send_empty(client, opcode::C_LOAD_TOPO_FIN).await;
}

/// Sends `request` and returns everything that comes of it.
pub async fn ask(client: &mut TestClient, request: impl Packet) -> Vec<Vec<u8>> {
    client.send(request).await;
    client.frames_so_far().await
}

/// Waits for the answer to a ping, whatever comes before it.
pub async fn ping_through(client: &mut TestClient) {
    send_empty(client, opcode::C_REQUEST_GAMESTAT_PING).await;
    while field_u16(&client.read().await, 2).unwrap() != opcode::S_RESPONSE_GAMESTAT_PONG {}
}

pub async fn frames_within(client: &mut TestClient, window: Duration) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let deadline = tokio::time::Instant::now() + window;
    while let Ok(frame) = tokio::time::timeout_at(deadline, client.read()).await {
        frames.push(frame);
    }
    frames
}

/// Every `P` among `frames`.
pub fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
    let kind = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == P::OPCODE;
    let packets = frames.iter().filter(kind);
    packets.map(|frame| P::decode(frame).unwrap()).collect()
}

/// Whether a system message of this name is among `frames`, with whatever values.
pub fn says(frames: &[Vec<u8>], message: &str) -> bool {
    let wanted = message_id(message);
    all::<S_SYSTEM_MESSAGE>(frames)
        .iter()
        .any(|said| said.Message.split('\x0b').next() == Some(wanted.as_str()))
}

/// The beginning of a system message on the wire.
pub fn message_id(name: &str) -> String {
    format!("@{}", sysmsg::id(name).unwrap())
}

/// A system message without values on the wire.
pub fn text(name: &str) -> String {
    sysmsg::format(name, &[])
}

/// The next system message.
pub async fn heard(client: &mut TestClient) -> String {
    client.receive_next::<S_SYSTEM_MESSAGE>().await.Message
}

/// The next system message is this one, without values.
pub async fn told(client: &mut TestClient, name: &str) {
    assert_eq!(heard(client).await, text(name));
}

/// Agrees to the looting rule that the leader wants.
pub async fn agree_on_rule(client: &mut TestClient) {
    let asked = client.receive_next::<S_PARTY_LOOTING_METHOD_VOTE>().await;
    assert!(!asked.Leader);
    client
        .send(C_PARTY_LOOTING_METHOD_VOTE { Agrees: true })
        .await;
}

/// Moves an item of Alice from the bag to what she wears.
pub fn wear(from: u32, to: u32) -> C_MOVE_ITEM {
    C_MOVE_ITEM {
        GameId: player_game_id(1),
        FromSlot: from,
        ToContainer: 14,
        ToSlot: to,
        ..Default::default()
    }
}

/// Template and amount of everything in the bag of a character.
pub fn bag(db: &Database, owner: i32) -> Vec<(u32, u32)> {
    let items = db.lock().items(owner, Container::Inventory).unwrap();
    items.iter().map(|row| (row.template, row.amount)).collect()
}

pub fn i32_at(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

pub fn i64_at(bytes: &[u8], offset: usize) -> i64 {
    i64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}
