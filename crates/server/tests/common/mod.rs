// SPDX-License-Identifier: AGPL-3.0-only

//! Encrypted loopback client for integration and in-crate scenario tests.
use std::{
    io,
    time::{Duration, Instant},
};
use tera_crypto::Session;
use tera_protocol::{field_u16, frame, opcode, packets::*, wire::Packet};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

pub async fn read_frame(
    stream: &mut TcpStream,
    cipher: &mut tera_crypto::Pike,
) -> io::Result<Vec<u8>> {
    let mut header = [0; 4];
    stream.read_exact(&mut header).await?;
    cipher.apply(&mut header);
    let len = usize::from(field_u16(&header, 0)?);
    if len < 4 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "short game frame",
        ));
    }
    let mut frame = vec![0; len];
    frame[..4].copy_from_slice(&header);
    stream.read_exact(&mut frame[4..]).await?;
    cipher.apply(&mut frame[4..]);
    Ok(frame)
}

/// The shortest time a player stays in combat after a skill (the server's `COMBAT_PEACE_GRACE`).
const PEACE_GRACE: Duration = Duration::from_secs(2);

/// What a scenario knows about its player's fight.
#[derive(Clone, Copy)]
enum Fight {
    /// It began at this time or later.
    Since(Instant),
    /// It began at this time or later and has ended.
    Over(Instant),
}

pub struct HeadlessClient {
    pub stream: TcpStream,
    pub crypto: Session,
    pub entry: S_LOAD_TOPO,
    pub skills: S_SKILL_LIST,
    pub completed: S_COMPLETED_MISSION_INFO,
    pub journal: S_QUEST_INFO,
    /// The achievement list pushed at world entry.
    pub achievements: S_LOAD_ACHIEVEMENT_LIST,
    pub stats: S_PLAYER_STAT_UPDATE,
    /// Area section item rules, collected aside: the client keeps them as background state.
    pub item_rules: Vec<S_ENABLE_DISABLE_SELLABLE_ITEM_LIST>,
    fight: Option<Fight>,
    /// Opcode a timer sends once, and its frame if it came before the scenario asked for it.
    timed: Option<(u16, Option<Vec<u8>>)>,
}

impl HeadlessClient {
    pub async fn handshake(address: std::net::SocketAddr) -> Self {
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
        Self {
            stream,
            crypto,
            entry: S_LOAD_TOPO::default(),
            skills: S_SKILL_LIST::default(),
            completed: S_COMPLETED_MISSION_INFO::default(),
            journal: S_QUEST_INFO::default(),
            achievements: S_LOAD_ACHIEVEMENT_LIST::default(),
            stats: S_PLAYER_STAT_UPDATE::default(),
            item_rules: Vec::new(),
            fight: None,
            timed: None,
        }
    }
    pub async fn connect(address: std::net::SocketAddr, account: &str, id: i32) -> Self {
        let mut client = Self::handshake(address).await;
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
        client.entry = client.receive().await;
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
        client.expect(opcode::S_LOAD_CLIENT_USER_SETTING).await;
        client.expect(opcode::S_USER_BLOCK_LIST).await;
        // The first world entry of a connection announces the server in the system chat.
        client.expect(opcode::S_CHAT).await;
        client
    }

    pub async fn send(&mut self, packet: impl Packet) {
        self.write(packet.encode().unwrap()).await;
    }

    pub async fn write(&mut self, mut wire: Vec<u8>) {
        self.crypto.outbound.apply(&mut wire);
        self.stream.write_all(&wire).await.unwrap();
    }

    pub async fn read(&mut self) -> Vec<u8> {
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
    pub async fn receive_next<P: Packet>(&mut self) -> P {
        loop {
            let bytes = self.read().await;
            if field_u16(&bytes, 2).unwrap() == P::OPCODE {
                return P::decode(&bytes).unwrap();
            }
            self.by_timer(&bytes);
        }
    }

    /// Keeps the next frame of this opcode for the `expect` that asks for it, should its timer
    /// run out while the scenario still waits for other frames.
    pub fn may_come_early(&mut self, opcode: u16) {
        self.timed = Some((opcode, None));
    }

    /// Lets [`Self::expect`] pass over the end of a fight that begins now or later. On a slow
    /// machine a scenario may outlast the fight it started.
    pub fn fight_may_lapse(&mut self) {
        self.fight = Some(Fight::Since(Instant::now()));
    }

    /// Whether `packet` ends a fight that has lasted its time, or is the stance of the first
    /// skill after such an end. A stance change at any other moment is not excused.
    fn fight_lapsed(&mut self, packet: &[u8]) -> bool {
        if field_u16(packet, 2).unwrap() != S_USER_STATUS::OPCODE {
            return false;
        }
        let stance = S_USER_STATUS::decode(packet).unwrap();
        let next = match (self.fight, stance.Status, stance.BySkill) {
            (Some(Fight::Since(start)), 0, false) if start.elapsed() >= PEACE_GRACE => {
                Fight::Over(start)
            }
            (Some(Fight::Over(start)), 1, true) => Fight::Since(start + PEACE_GRACE),
            _ => return false,
        };
        self.fight = Some(next);
        true
    }

    /// Whether a timer sent `packet`, so that it may come between any two other frames: the HP
    /// bar of a finished fight goes, and what [`Self::fight_may_lapse`] and
    /// [`Self::may_come_early`] announce.
    fn by_timer(&mut self, packet: &[u8]) -> bool {
        let opcode = field_u16(packet, 2).unwrap();
        if let Some((timed, early @ None)) = &mut self.timed
            && *timed == opcode
        {
            *early = Some(packet.to_vec());
            return true;
        }
        opcode == S_HIDE_HP::OPCODE || self.fight_lapsed(packet)
    }

    /// The next frame, which must have this opcode. Frames that timers send may come in between.
    pub async fn expect(&mut self, opcode: u16) -> Vec<u8> {
        if self
            .timed
            .as_ref()
            .is_some_and(|(timed, _)| *timed == opcode)
            && let Some((_, Some(early))) = self.timed.take()
        {
            return early;
        }
        let mut packet = self.read().await;
        while field_u16(&packet, 2).unwrap() != opcode && self.by_timer(&packet) {
            packet = self.read().await;
        }
        assert_eq!(field_u16(&packet, 2).unwrap(), opcode);
        packet
    }

    pub async fn receive<P: Packet>(&mut self) -> P {
        P::decode(&self.expect(P::OPCODE).await).unwrap()
    }
}
