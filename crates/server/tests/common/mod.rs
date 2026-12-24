// SPDX-License-Identifier: AGPL-3.0-only

//! Encrypted loopback client for integration and in-crate scenario tests.
use std::{io, time::Duration};
use tera_crypto::Session;
use tera_protocol::{field_u16, frame, opcode, packets::*, wire::Packet};
use tokio::time::Instant;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

/// Whether a frame shows or takes away a plant or ore for everybody. They grow at random places
/// and times; the nodes of quests have other IDs.
fn is_shared_node(packet: &[u8]) -> bool {
    let opcode = field_u16(packet, 2).unwrap();
    let id = packet
        .get(4..12)
        .map(|id| u64::from_le_bytes(id.try_into().unwrap()));
    matches!(
        opcode,
        opcode::S_SPAWN_COLLECTION | opcode::S_DESPAWN_COLLECTION
    ) && id.is_some_and(|id| id >> 40 == 0xD1)
}

/// How long the client waits for the next frame. Only a server that stays silent runs into
/// it, so it leaves room for busy machines.
const RESPONSE_DEADLINE: Duration = Duration::from_secs(30);

/// Lets the time of this test's runtime jump to the next timer whenever nothing else is left to
/// do, so waiting costs nothing. Server and client share that clock. Tests on several threads
/// keep the real one.
pub fn simulate_time() {
    thread_local!(static SIMULATED: std::cell::Cell<Option<tokio::runtime::Id>> = const { std::cell::Cell::new(None) });
    let runtime = tokio::runtime::Handle::current();
    let single = runtime.runtime_flavor() == tokio::runtime::RuntimeFlavor::CurrentThread;
    if single && SIMULATED.replace(Some(runtime.id())) != Some(runtime.id()) {
        tokio::time::pause();
    }
}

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

/// A fight a scenario fights with [`HeadlessClient::attack`]. The times are when the client sent
/// a skill, so the server counts from the same moment or a later one.
#[derive(Clone, Copy)]
enum Fight {
    /// The last skill that prolonged it.
    Since(Instant),
    /// It has ended; the last skill before that.
    Over(Instant),
}

/// A frame a timer sends once, a fixed time after another frame.
struct Timed {
    opcode: u16,
    after: u16,
    delay: Duration,
    /// The earliest moment the server can send it; none before the other frame came.
    due: Option<Instant>,
    /// The frame, if it came before the scenario asked for it.
    early: Option<Vec<u8>>,
}

impl Timed {
    fn is_due(&self) -> bool {
        self.due.is_some_and(|due| Instant::now() >= due)
    }
}

pub struct HeadlessClient {
    pub stream: TcpStream,
    pub crypto: Session,
    /// The name of the character.
    pub name: String,
    pub entry: S_LOAD_TOPO,
    pub skills: S_SKILL_LIST,
    /// Skill categories the server locked along with a skill list.
    pub locked: Vec<u32>,
    pub completed: S_COMPLETED_MISSION_INFO,
    pub journal: S_QUEST_INFO,
    /// The achievement list pushed at world entry.
    pub achievements: S_LOAD_ACHIEVEMENT_LIST,
    pub stats: S_PLAYER_STAT_UPDATE,
    /// The mail counters sent at world entry.
    pub mail: S_PARCEL_READ_RECV_STATUS,
    /// Whom the character blocked when it came.
    pub blocked: S_USER_BLOCK_LIST,
    pub pocket_names: Vec<PocketName>,
    /// The production points at the login.
    pub production: S_FATIGABILITY_POINT,
    pub professions: S_ARTISAN_SKILL_LIST,
    pub recipes: S_ARTISAN_RECIPE_LIST,
    /// Area section item rules, collected aside: the client keeps them as background state.
    pub item_rules: Vec<S_ENABLE_DISABLE_SELLABLE_ITEM_LIST>,
    /// What the server said about presents for logins and about rankings, unread.
    pub presents: Vec<Vec<u8>>,
    /// What the character carried when it entered.
    pub abnormalities: Vec<S_ABNORMALITY_BEGIN>,
    /// The stances and auras of the character, on or off, as told when it enters the world.
    pub switches: Vec<S_SWITCH_INFO>,
    fight: Option<Fight>,
    /// When the client sent an attack whose action has not started yet.
    attacking: Option<Instant>,
    timed: Option<Timed>,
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
            name: String::new(),
            entry: S_LOAD_TOPO::default(),
            skills: S_SKILL_LIST::default(),
            locked: Vec::new(),
            completed: S_COMPLETED_MISSION_INFO::default(),
            journal: S_QUEST_INFO::default(),
            achievements: S_LOAD_ACHIEVEMENT_LIST::default(),
            stats: S_PLAYER_STAT_UPDATE::default(),
            mail: S_PARCEL_READ_RECV_STATUS::default(),
            blocked: Default::default(),
            pocket_names: Vec::new(),
            production: S_FATIGABILITY_POINT::default(),
            professions: S_ARTISAN_SKILL_LIST::default(),
            recipes: S_ARTISAN_RECIPE_LIST::default(),
            item_rules: Vec::new(),
            presents: Vec::new(),
            abnormalities: Vec::new(),
            switches: Vec::new(),
            fight: None,
            attacking: None,
            timed: None,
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

    /// Logs in, up to the lobby.
    pub async fn login(address: std::net::SocketAddr, account: &str) -> Self {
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
    }

    /// Logs in and selects a character, up to the first map to load.
    pub async fn select(address: std::net::SocketAddr, account: &str, id: i32) -> Self {
        let mut client = Self::login(address, account).await;
        client.choose(id).await;
        client
    }

    /// Selects a character in the lobby, up to the first map to load.
    pub async fn choose(&mut self, id: i32) {
        let client = self;
        client
            .write(frame(opcode::C_SELECT_USER, &id.to_le_bytes()).unwrap())
            .await;
        client.expect(opcode::S_SELECT_USER).await;
        client.name = client.receive::<S_LOGIN>().await.Name;
        client.entry = client.receive().await;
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
        // The bag, an extra pocket if there is one, and what is worn.
        let mut lists = 0;
        while field_u16(&client.read().await, 2).unwrap() != opcode::S_USER_ITEMLEVEL_INFO {
            lists += 1;
        }
        assert!((2..=3).contains(&lists), "{lists}");
        client.skills = client.receive().await;
        client.expect(opcode::S_CLEAR_QUEST_INFO).await;
        client
            .expect(opcode::S_CLEAR_WORLD_QUEST_VILLAGER_INFO)
            .await;
        client.completed = client.receive().await;
        client.journal = client.receive().await;
        client.expect(opcode::S_DAILY_QUEST_COMPLETE_COUNT).await;
        let mut next = client.read().await;
        while field_u16(&next, 2).unwrap() == opcode::S_SWITCH_INFO {
            let told = S_SWITCH_INFO::decode(&next).unwrap();
            client.switches.push(told);
            next = client.read().await;
        }
        assert_eq!(field_u16(&next, 2).unwrap(), opcode::S_CREST_INFO);
        client.achievements = client.receive().await;
        client.expect(opcode::S_VISITED_SECTION_LIST).await;
        client.expect(opcode::S_LOAD_CLIENT_USER_SETTING).await;
        client.blocked = client.receive().await;
        client.mail = client.receive().await;
        client.production = client.receive().await;
        client.professions = client.receive().await;
        client.recipes = client.receive().await;
        // The first world entry of a connection announces the server in the system chat.
        let mut next = client.read().await;
        if field_u16(&next, 2).unwrap() == opcode::S_CHANGE_POCKET_NAME {
            client.pocket_names = S_CHANGE_POCKET_NAME::decode(&next).unwrap().Names;
            next = client.read().await;
        }
        assert_eq!(field_u16(&next, 2).unwrap(), opcode::S_CHAT);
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
                RESPONSE_DEADLINE,
                read_frame(&mut self.stream, &mut self.crypto.inbound),
            )
            .await
            .expect("response deadline")
            .unwrap();
            let code = field_u16(&frame, 2).unwrap();
            // They come with a login and with a new day, whatever else goes on.
            if matches!(
                code,
                S_START_STACK_ATTENDANCE_EVENT_INFO::OPCODE
                    | S_UPDATE_STACK_ATTENDANCE_EVENT_INFO::OPCODE
                    | S_UPDATE_STACK_ATTENDANCE_EVENT_RESET_TIME::OPCODE
                    | S_RETURN_USER::OPCODE
                    | S_PVE_LEADER_BOARD_INFO::OPCODE
                    | S_PVP_LEADER_BOARD_INFO::OPCODE
            ) {
                self.presents.push(frame);
                continue;
            }
            if code != S_ENABLE_DISABLE_SELLABLE_ITEM_LIST::OPCODE {
                self.start_timers(code);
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
            self.by_timer(&bytes);
        }
    }

    /// Every frame that is on its way to this player once the server has handled what it has
    /// sent. What other sessions and monsters cause waits in the player's work queue or in its
    /// mailbox, and the answer to a ping can overtake both. A player who inspects itself sends
    /// the request through the one and gets the answer through the other, behind all of that.
    /// The frames may show a hit from after the request without what it causes.
    pub async fn frames_so_far(&mut self) -> Vec<Vec<u8>> {
        self.send(C_REQUEST_USER_PAPERDOLL_INFO {
            Name: self.name.clone(),
            ..Default::default()
        })
        .await;
        let mut frames = Vec::new();
        loop {
            let packet = self.read().await;
            if field_u16(&packet, 2).unwrap() == opcode::S_USER_PAPERDOLL_INFO {
                return frames;
            }
            frames.push(packet);
        }
    }

    /// [`Self::frames_so_far`], once the server has also handled what `other` has sent. A
    /// whisper of `other` tells so; `other` gets a copy of it and does not read that here.
    pub async fn frames_after(&mut self, other: &mut Self) -> Vec<Vec<u8>> {
        other
            .send(C_WHISPER {
                Target: self.name.clone(),
                Message: "That was all".into(),
            })
            .await;
        let mut frames = Vec::new();
        loop {
            let packet = self.read().await;
            if field_u16(&packet, 2).unwrap() == opcode::S_WHISPER
                && S_WHISPER::decode(&packet).unwrap().Recipient == self.name
            {
                break;
            }
            frames.push(packet);
        }
        frames.extend(self.frames_so_far().await);
        frames
    }

    /// Sends a skill the server will play and that keeps the player in combat, so neither a
    /// refused one nor a self buff. [`Self::expect`] then passes over the end of the fight, should
    /// a slow machine outlast it.
    pub async fn attack(&mut self, skill: impl Packet) {
        self.attacking = Some(Instant::now());
        self.send(skill).await;
    }

    /// Keeps the next `P` for the [`Self::expect`] that asks for it, should its timer run out
    /// while the scenario still waits for other frames. The timer starts with the next frame
    /// `after`, which the last attack caused, and takes at least `delay`.
    pub fn may_come_early<P: Packet>(&mut self, after: u16, delay: Duration) {
        self.timed = Some(Timed {
            opcode: P::OPCODE,
            after,
            delay,
            due: None,
            early: None,
        });
    }

    fn start_timers(&mut self, opcode: u16) {
        if opcode == S_ACTION_STAGE::OPCODE
            && let Some(sent) = self.attacking.take()
        {
            self.fight = Some(Fight::Since(sent));
        }
        if let Some(timed) = &mut self.timed
            && timed.after == opcode
            && timed.due.is_none()
            && let Some(Fight::Since(sent) | Fight::Over(sent)) = self.fight
        {
            timed.due = Some(sent + timed.delay);
        }
    }

    /// Whether `packet` ends a fight that has lasted its time, or is the stance of the first
    /// attack after such an end. A stance change at any other moment is not excused.
    fn fight_lapsed(&mut self, packet: &[u8]) -> bool {
        if field_u16(packet, 2).unwrap() != S_USER_STATUS::OPCODE {
            return false;
        }
        let stance = S_USER_STATUS::decode(packet).unwrap();
        match (self.fight, stance.Status, stance.BySkill) {
            (Some(Fight::Since(sent)), 0, false) if sent.elapsed() >= PEACE_GRACE => {
                self.fight = Some(Fight::Over(sent));
                true
            }
            (Some(Fight::Over(_)), 1, true) => self.attacking.is_some(),
            _ => false,
        }
    }

    /// Whether a timer sent `packet`, so that it may come between any two other frames: the HP
    /// bar of a finished fight goes, the fight ends ([`Self::attack`]), or what
    /// [`Self::may_come_early`] announces.
    fn by_timer(&mut self, packet: &[u8]) -> bool {
        let opcode = field_u16(packet, 2).unwrap();
        if let Some(timed) = &mut self.timed
            && timed.opcode == opcode
            && timed.early.is_none()
            && timed.is_due()
        {
            timed.early = Some(packet.to_vec());
            return true;
        }
        opcode == S_HIDE_HP::OPCODE || is_shared_node(packet) || self.fight_lapsed(packet)
    }

    /// The next frame, which must have this opcode. Frames that timers send may come in
    /// between, and so may the count of hits and the news of a death, which only show something.
    /// The notices of locked skill categories that follow every skill list are kept in
    /// `locked`.
    pub async fn expect(&mut self, opcode: u16) -> Vec<u8> {
        let mut timed = self.timed.take_if(|timed| timed.opcode == opcode);
        if let Some(early) = timed.as_mut().and_then(|timed| timed.early.take()) {
            return early;
        }
        let mut packet = self.read().await;
        loop {
            let read = field_u16(&packet, 2).unwrap();
            if read == opcode {
                break;
            } else if read == S_SKILL_CATEGORY::OPCODE {
                let notice = S_SKILL_CATEGORY::decode(&packet).unwrap();
                assert!(!notice.Enabled);
                self.locked.push(notice.Category);
            } else if ![S_HIT_COMBO::OPCODE, S_USER_DEATH::OPCODE].contains(&read)
                && !self.by_timer(&packet)
            {
                break;
            }
            packet = self.read().await;
        }
        assert_eq!(field_u16(&packet, 2).unwrap(), opcode);
        if let Some(timed) = timed {
            assert!(timed.is_due(), "{opcode} came before its time");
        }
        packet
    }

    pub async fn receive<P: Packet>(&mut self) -> P {
        P::decode(&self.expect(P::OPCODE).await).unwrap()
    }
}
