// SPDX-License-Identifier: AGPL-3.0-only

//! Encrypted loopback client for integration and in-crate scenario tests.
use std::{io, time::Duration};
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

pub struct HeadlessClient {
    pub stream: TcpStream,
    pub crypto: Session,
    pub entry: S_LOAD_TOPO,
    pub skills: S_SKILL_LIST,
    /// Skill categories the server locked along with a skill list.
    pub locked: Vec<u32>,
    pub completed: S_COMPLETED_MISSION_INFO,
    pub journal: S_QUEST_INFO,
    /// The achievement list pushed at world entry.
    pub achievements: S_LOAD_ACHIEVEMENT_LIST,
    pub stats: S_PLAYER_STAT_UPDATE,
    /// Area section item rules, collected aside: the client keeps them as background state.
    pub item_rules: Vec<S_ENABLE_DISABLE_SELLABLE_ITEM_LIST>,
    /// What the character carried when it entered.
    pub abnormalities: Vec<S_ABNORMALITY_BEGIN>,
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
            locked: Vec::new(),
            completed: S_COMPLETED_MISSION_INFO::default(),
            journal: S_QUEST_INFO::default(),
            achievements: S_LOAD_ACHIEVEMENT_LIST::default(),
            stats: S_PLAYER_STAT_UPDATE::default(),
            item_rules: Vec::new(),
            abnormalities: Vec::new(),
        }
    }
    pub async fn connect(address: std::net::SocketAddr, account: &str, id: i32) -> Self {
        Self::connect_slowly(address, account, id, Duration::ZERO).await
    }

    /// Enters the world with a client that needs `loading` for its first zone.
    pub async fn connect_slowly(
        address: std::net::SocketAddr,
        account: &str,
        id: i32,
        loading: Duration,
    ) -> Self {
        let mut client = Self::select(address, account, id).await;
        tokio::time::sleep(loading).await;
        client.enter().await;
        client
    }

    /// Logs in and selects a character, up to the first map to load.
    pub async fn select(address: std::net::SocketAddr, account: &str, id: i32) -> Self {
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
    }

    /// Reports the first map as loaded and reads what the server sends on entry.
    pub async fn enter(&mut self) {
        let client = self;
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        client.expect(opcode::S_SPAWN_ME).await;
        client.expect(opcode::S_CURRENT_CHANNEL).await;
        // Abnormalities kept over the last logout.
        loop {
            let frame = client.read().await;
            match field_u16(&frame, 2).unwrap() {
                opcode::S_ABNORMALITY_BEGIN => client
                    .abnormalities
                    .push(S_ABNORMALITY_BEGIN::decode(&frame).unwrap()),
                opcode::S_ABNORMALITY_END => {}
                other => {
                    assert_eq!(other, opcode::S_SERVER_TIME);
                    break;
                }
            }
        }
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

    /// Goes to the town of the section with "Unstuck" of the system menu; `S_LOAD_TOPO` is the
    /// next frame. The countdown takes 9 of the client's 10 s.
    pub async fn unstuck(&mut self) {
        let command = |action| C_MAIN_MENU_COMMAND_EXEC {
            Menu: 1,
            Action: action,
        };
        self.send(command(0)).await;
        let question = self.receive_next::<S_MAIN_MENU_COMMAND>().await;
        assert_eq!((question.Menu, question.Action), (1, 0));
        self.send(C_REQUEST_CONTRACT {
            Type: 16,
            ..Default::default()
        })
        .await;
        let contract = self.receive_next::<S_REQUEST_CONTRACT>().await;
        assert_eq!(contract.Type, 16);
        let countdown = self.receive::<S_MAIN_MENU_COMMAND>().await;
        assert_eq!((countdown.Menu, countdown.Action), (1, 1));
        assert_eq!(countdown.Region, question.Region);
        tokio::time::sleep(Duration::from_millis(9_100)).await;
        self.send(command(2)).await;
        let closed = self.receive_next::<S_CANCEL_CONTRACT>().await;
        assert_eq!((closed.Type, closed.Id), (16, contract.Id));
    }

    /// Reads frames until one of type `P` arrives, skipping the others.
    pub async fn receive_next<P: Packet>(&mut self) -> P {
        loop {
            let bytes = self.read().await;
            if field_u16(&bytes, 2).unwrap() == P::OPCODE {
                return P::decode(&bytes).unwrap();
            }
        }
    }

    /// The next frame, which must have this opcode. A timer hides the HP bars of finished
    /// fights, so that frame may come in between. The notices of locked skill categories that
    /// follow every skill list are kept in `locked`.
    pub async fn expect(&mut self, opcode: u16) -> Vec<u8> {
        let mut packet = self.read().await;
        loop {
            let read = field_u16(&packet, 2).unwrap();
            if read == opcode {
                break;
            } else if read == S_SKILL_CATEGORY::OPCODE {
                let notice = S_SKILL_CATEGORY::decode(&packet).unwrap();
                assert!(!notice.Enabled);
                self.locked.push(notice.Category);
            } else if read != S_HIDE_HP::OPCODE {
                break;
            }
            packet = self.read().await;
        }
        assert_eq!(field_u16(&packet, 2).unwrap(), opcode);
        packet
    }

    pub async fn receive<P: Packet>(&mut self) -> P {
        P::decode(&self.expect(P::OPCODE).await).unwrap()
    }
}
