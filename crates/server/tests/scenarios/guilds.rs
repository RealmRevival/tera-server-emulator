// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const FOUNDING: i32 = 10;
const PRICE: i64 = 1_000_000;
const PURSE: i64 = 1_500_000;
const GUILD_CHAT: u32 = 2;
/// Something the guild bank takes, and something it does not.
const ORE: u32 = 900;
const RING: u32 = 901;

/// A hosted world with Alice, Boris and Clara (1, 2 and 3), old and rich enough to found a
/// guild.
struct GuildWorld {
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    db: Database,
    temp: tempfile::TempDir,
}

impl GuildWorld {
    async fn host(connections: usize) -> Self {
        Self::host_with(connections, true).await
    }

    async fn host_with(connections: usize, emblems: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        db.lock()
            .create(
                "third",
                &C_CREATE_USER {
                    Name: "Clara".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        put(
            &temp,
            "guild_rules.json",
            format!(
                r#"[{{"Id":1,"Rule":"FounderLevel","Step":0,"Value":8}},
                    {{"Id":2,"Rule":"FounderMoney","Step":0,"Value":{PRICE}}},
                    {{"Id":3,"Rule":"LevelExp","Step":2,"Value":100}},
                    {{"Id":4,"Rule":"SizeAccounts","Step":0,"Value":1}},
                    {{"Id":5,"Rule":"SizeAccounts","Step":1,"Value":2}},
                    {{"Id":6,"Rule":"SizeAccounts","Step":2,"Value":80}}]"#
            ),
        );
        put(
            &temp,
            "guild_perks.json",
            r#"[{"Id":501,"Active":false,"Level":1,"Points":1,"Previous":null},
                {"Id":502,"Active":false,"Level":1,"Points":1,"Previous":501},
                {"Id":503,"Active":false,"Level":9,"Points":1,"Previous":null},
                {"Id":504,"Active":true,"Level":1,"Points":9,"Previous":null},
                {"Id":505,"Active":false,"Level":1,"Points":1,"Previous":null},
                {"Id":506,"Active":false,"Level":1,"Points":1,"Previous":null}]"#,
        );
        put(
            &temp,
            "passivities.json",
            r#"[{"Id":501,"Type":1,"Method":2,"Value":300.0,"Condition":0},
                {"Id":502,"Type":1,"Method":2,"Value":700.0,"Condition":0},
                {"Id":505,"Type":503,"Method":0,"Value":5.0,"Condition":0},
                {"Id":506,"Type":502,"Method":0,"Value":1.0,"Condition":0}]"#,
        );
        put(
            &temp,
            "abnormalities.json",
            r#"[{"Id":15200006,"DurationMs":300000,"IsBuff":true,"Kind":2504,"Level":99,
                "Property":4,"Priority":1,"KeptOnDeath":true,
                "TooltipValues":[{"EffectType":168,"Value":10.0}]}]"#,
        );
        put(
            &temp,
            "item_metadata.json",
            format!(
                r#"{{"equipment":{{}},"categories":{{}},"cooldowns":{{}},
                    "max_stacks":{{"{ORE}":50,"{RING}":1}},"guild_storable":[{ORE}]}}"#
            ),
        );
        let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
        let world = Self::with(db, catalog, connections, temp, emblems).await;
        world.sql(&format!("UPDATE characters SET level = 8, money = {PURSE}"));
        world
    }

    async fn with(
        db: Database,
        catalog: Arc<RuntimeCatalog>,
        connections: usize,
        temp: tempfile::TempDir,
        emblems: bool,
    ) -> Self {
        let mut config = ServerConfig::new(db.clone(), catalog).unwrap();
        config.name = "Test".into();
        config.scenario_connections = Some(connections);
        config.movement_checks = false;
        config.guild_emblems = emblems;
        let server = spawn_server(config).await.unwrap();
        let address = server.game_addr;
        let server =
            tokio::spawn(async move { server.run_until(std::future::pending()).await.unwrap() });
        Self {
            address,
            server,
            db,
            temp,
        }
    }

    fn sql(&self, statement: &str) {
        rusqlite::Connection::open(self.temp.path().join("test.db"))
            .unwrap()
            .execute_batch(statement)
            .unwrap();
    }

    async fn alice(&self) -> TestClient {
        TestClient::connect(self.address, "first", 1).await
    }

    async fn boris(&self) -> TestClient {
        TestClient::connect(self.address, "second", 2).await
    }

    async fn clara(&self) -> TestClient {
        TestClient::connect(self.address, "third", 3).await
    }

    /// Alice and Boris, who founded the guild Wolves.
    async fn wolves(&self) -> (TestClient, TestClient) {
        let mut alice = self.alice().await;
        let mut boris = self.boris().await;
        form_party(&mut alice, &mut boris, "Boris").await;
        alice.send(founding("Wolves")).await;
        let question = asked(&mut boris).await;
        boris.send(arbiter_reply("Alice", &question, true)).await;
        for client in [&mut alice, &mut boris] {
            assert!(client.receive_next::<S_CREATE_GUILD_RESULT>().await.Founded);
            assert_eq!(client.receive_next::<S_GUILD_INFO>().await.Name, "Wolves");
            client.receive_next::<S_REQUEST_INVITE_GUILD_TAG>().await;
        }
        // The founder hears last of the founding.
        assert_eq!(name_over(&mut alice, 2).await, named("Wolves", "Recruit"));
        (alice, boris)
    }

    async fn end(self, clients: Vec<TestClient>) {
        drop(clients);
        self.server.await.unwrap();
    }
}

fn founding(name: &str) -> C_REQUEST_CONTRACT {
    let mut data = Vec::new();
    for (text, units) in [(name, 37), ("Master", 16), ("Recruit", 16)] {
        let mut field: Vec<u16> = text.encode_utf16().collect();
        field.resize(units, 0);
        data.extend(field.into_iter().flat_map(u16::to_le_bytes));
    }
    C_REQUEST_CONTRACT {
        Type: FOUNDING,
        Data: data,
        ..Default::default()
    }
}

/// The founding question on a party member's screen.
async fn asked(client: &mut TestClient) -> S_BEGIN_THROUGH_ARBITER_CONTRACT {
    loop {
        let question = client
            .receive_next::<S_BEGIN_THROUGH_ARBITER_CONTRACT>()
            .await;
        if question.Type == FOUNDING as u32 {
            return question;
        }
    }
}

/// Reads until the system message `name` arrives with these values.
async fn read_message(client: &mut TestClient, name: &str, params: &[(&str, &str)]) {
    let expected = tera_protocol::sysmsg::format(name, params);
    while client.receive_next::<S_SYSTEM_MESSAGE>().await.Message != expected {}
}

/// Reads until the system message `name` arrives, with `params` before the end of the wait.
async fn read_cooldown(client: &mut TestClient, name: &str, params: &str) {
    let id = tera_protocol::sysmsg::id(name).unwrap();
    let expected = format!("@{id}{params}\x0bdateTime\x0b");
    loop {
        let message = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        if message.starts_with(&expected) {
            return;
        }
    }
}

/// Asserts that nothing about guilds is on its way to `client` after all that it and `other`
/// have sent.
async fn hears_nothing(client: &mut TestClient, other: &mut TestClient) {
    for frame in client.frames_after(other).await {
        let heard = opcode::name(field_u16(&frame, 2).unwrap()).unwrap();
        assert!(
            !heard.contains("GUILD") && heard != "S_SYSTEM_MESSAGE",
            "{heard}"
        );
    }
}

/// The guild name shown over the character `id`.
async fn name_over(client: &mut TestClient, id: i32) -> (String, String) {
    loop {
        let shown = client.receive_next::<S_GUILD_NAME>().await;
        if shown.GameId == player_game_id(id) {
            return (shown.Guild, shown.Rank);
        }
    }
}

fn named(guild: &str, rank: &str) -> (String, String) {
    (guild.into(), rank.into())
}

async fn member_list(client: &mut TestClient, guild: i32) -> Vec<(String, i32, i32)> {
    client
        .send(C_REQUEST_GUILD_INFO {
            GuildId: guild,
            Kind: 5,
        })
        .await;
    loop {
        let page = client.receive_next::<S_GUILD_MEMBER_LIST>().await;
        if page.OpenWindow {
            let members = page.Members.into_iter();
            return members
                .map(|member| (member.Name, member.RankId, member.Status))
                .collect();
        }
    }
}

/// Alice's guild invites Clara, who accepts.
async fn clara_joins(alice: &mut TestClient, clara: &mut TestClient) -> i32 {
    alice
        .send(C_INVITE_USER_TO_GUILD {
            Name: "Clara".into(),
            ..Default::default()
        })
        .await;
    clara.receive_next::<S_REQUEST_INVITE_GUILD_TAG>().await;
    send_empty(clara, opcode::C_REQUEST_INVITE_GUILD_LIST).await;
    let list = clara.receive_next::<S_REPLY_INVITE_GUILD_LIST>().await;
    let guild = list.Guilds[0].GuildId;
    clara
        .send(C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
            GuildId: guild,
            ..Default::default()
        })
        .await;
    assert_eq!(clara.receive_next::<S_GUILD_INFO>().await.GuildId, guild);
    guild
}

#[tokio::test]
async fn a_party_founds_a_guild_with_the_first_yes() {
    let world = GuildWorld::host(3).await;
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    let mut clara = world.clara().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    form_party(&mut alice, &mut clara, "Clara").await;

    alice.send(founding("Wolves")).await;
    read_message(&mut alice, "SMT_GUILD_MAKE_MESSAGE_SEND_TO_PARTY", &[]).await;
    let question = asked(&mut boris).await;
    assert_eq!(question.SenderName, "Alice");
    assert_eq!(question.Data, founding("Wolves").Data);
    assert_eq!(asked(&mut clara).await, question);

    boris.send(arbiter_reply("Alice", &question, false)).await;
    let refused = [("Name1", "Boris"), ("Name2", "Alice")];
    for client in [&mut alice, &mut boris] {
        read_message(client, "SMT_GC_MSGBOX_APPLYRESULT_2", &refused).await;
    }
    clara.send(arbiter_reply("Alice", &question, true)).await;
    for (client, other, rank) in [
        (&mut alice, "Clara", "Master"),
        (&mut clara, "Alice", "Recruit"),
    ] {
        // The founder's purse is shown too, before or after the rest.
        let (mut result, mut info, mut purse) = (None, None, None);
        while result.is_none() || info.is_none() || (other == "Clara" && purse.is_none()) {
            let bytes = client.read().await;
            match field_u16(&bytes, 2).unwrap() {
                opcode::S_CREATE_GUILD_RESULT => {
                    result = Some(S_CREATE_GUILD_RESULT::decode(&bytes).unwrap());
                }
                opcode::S_GUILD_INFO => info = Some(S_GUILD_INFO::decode(&bytes).unwrap()),
                opcode::S_ITEMLIST => purse = Some(S_ITEMLIST::decode(&bytes).unwrap().Money),
                _ => {}
            }
        }
        assert_eq!(purse, (other == "Clara").then_some(PURSE - PRICE));
        let (result, info) = (result.unwrap(), info.unwrap());
        assert_eq!(
            (
                result.Founded,
                result.Guild.as_str(),
                result.Member.as_str()
            ),
            (true, "Wolves", other)
        );
        assert_eq!((info.Kind, info.RankName.as_str()), (0, rank));
        assert_eq!((info.LeaderId, info.LeaderName.as_str()), (1, "Alice"));
        assert_eq!((info.Characters, info.Accounts, info.Online), (2, 2, 2));
        assert_eq!((info.Level, info.NextLevelExp), (1, 100));
        let ranks: Vec<_> = info.Ranks.iter().map(|rank| rank.Name.as_str()).collect();
        assert_eq!(ranks, ["Master", "Recruit"]);
    }
    // Boris sees both guild names.
    assert_eq!(name_over(&mut boris, 1).await, named("Wolves", "Master"));
    assert_eq!(name_over(&mut boris, 3).await, named("Wolves", "Recruit"));
    // Boris may answer once only.
    boris.send(arbiter_reply("Alice", &question, true)).await;
    hears_nothing(&mut boris, &mut alice).await;

    // The name is taken for the next founder, whose money stays.
    send_empty(&mut boris, opcode::C_LEAVE_PARTY).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    boris.send(founding("Bears")).await;
    read_message(&mut boris, "SMT_GUILD_CREATE_PARTY", &[]).await;
    alice.send(founding("Bears")).await;
    read_message(&mut alice, "SMT_GC_SYSMSG_ALREADY_IN_GUILD", &[]).await;
    assert_eq!(world.db.lock().money(2).unwrap(), PURSE);
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn founding_fails_for_a_bad_or_taken_name_or_an_empty_purse() {
    let world = GuildWorld::host(2).await;
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    world.sql(
        "INSERT INTO guilds(id, name, name_key, leader_id, founded)
             VALUES (9, 'Wolves', 'wolves', 3, 1);
         INSERT INTO guild_ranks(guild_id, id, name) VALUES (9, 1, 'Master'), (9, 2, 'Recruit');
         INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (3, 9, 1);",
    );

    alice.send(founding("Two Words")).await;
    read_message(&mut alice, "SMT_GUILD_NAME_WHITESPACE", &[]).await;
    alice.send(founding("<b>")).await;
    read_message(&mut alice, "SMT_GUILD_NAME_SPECIAL_LETTER", &[]).await;

    let taken = [("GuildName", "wolves")];
    alice.send(founding("wolves")).await;
    read_message(&mut alice, "SMT_GUILD_CANT_MAKE_GUILD_ALREADY_NAME", &taken).await;
    hears_nothing(&mut boris, &mut alice).await;

    // Everyone says no.
    alice.send(founding("Bears")).await;
    let question = asked(&mut boris).await;
    boris.send(arbiter_reply("Alice", &question, false)).await;
    assert_eq!(
        alice.receive_next::<S_REJECT_CONTRACT>().await.Id,
        question.Id as i32
    );
    assert!(!alice.receive_next::<S_CREATE_GUILD_RESULT>().await.Founded);

    // Asked again at once, the party is left in peace.
    alice.send(founding("Bears")).await;
    ping_past(&mut alice).await;
    let refused = [("Name1", "Boris"), ("Name2", "Alice")];
    read_message(&mut boris, "SMT_GC_MSGBOX_APPLYRESULT_2", &refused).await;
    hears_nothing(&mut boris, &mut alice).await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    // The money is gone by the time Boris agrees.
    alice.send(founding("Bears")).await;
    let question = asked(&mut boris).await;
    world.sql("UPDATE characters SET money = 5 WHERE id = 1");
    boris.send(arbiter_reply("Alice", &question, true)).await;
    read_message(&mut alice, "SMT_INVEN_NOT_ENOUGH_MONEY", &[]).await;
    assert_eq!(world.db.lock().guild_named("Bears").unwrap(), None);
    assert_eq!(world.db.lock().money(1).unwrap(), 5);

    // Without the money nobody is even asked.
    alice.send(founding("Bears")).await;
    ping_past(&mut alice).await;
    hears_nothing(&mut boris, &mut alice).await;
    world.end(vec![alice, boris]).await;
}

/// Waits until the server has handled everything `client` sent.
async fn ping_past(client: &mut TestClient) {
    send_empty(client, opcode::C_REQUEST_GAMESTAT_PING).await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
}

#[tokio::test]
async fn an_invited_player_joins_chats_and_leaves() {
    let world = GuildWorld::host(4).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    let seen = clara.receive_next::<S_SPAWN_USER>().await;
    assert_eq!((seen.GuildName, seen.GuildRank), named("Wolves", "Master"));

    // The guild window of someone without a guild, and guild chat.
    clara
        .send(C_REQUEST_GUILD_INFO {
            GuildId: 0,
            Kind: 1,
        })
        .await;
    clara.receive_next::<S_EMPTY_GUILD_WINDOW>().await;
    let chat = |text: &str| C_CHAT {
        Channel: GUILD_CHAT,
        Message: text.into(),
    };
    clara.send(chat("Anyone?")).await;
    read_message(&mut clara, "SMT_CHAT_CANT_INPUT_GUILD", &[]).await;

    // Boris's rank may not invite; Alice may, but only once and only someone online.
    let invite = |name: &str| C_INVITE_USER_TO_GUILD {
        Name: name.into(),
        ..Default::default()
    };
    boris.send(invite("Clara")).await;
    read_message(&mut boris, "SMT_INVITE_GUILD_FAIL_HAVENOT_POWER", &[]).await;
    alice.send(invite("Nobody")).await;
    read_message(&mut alice, "SMT_INVITE_GUILD_FAIL_MSG", &[]).await;
    let target = [("userName", "Boris")];
    alice.send(invite("Boris")).await;
    let already = "SMT_GUILD_CANNOT_INVITE_BECAUSE_ALREADY_GUILD_JOIN";
    read_message(&mut alice, already, &target).await;
    let block = C_BLOCK_USER {
        Name: "Alice".into(),
        ServerId: 2800,
    };
    clara.send(block).await;
    let blocked = clara.receive_next::<S_ADD_BLOCKED_USER>().await;
    alice.send(invite("Clara")).await;
    read_message(&mut alice, "SMT_FRIEND_BLOCKED_USER", &[]).await;
    let unblock = C_REMOVE_BLOCKED_USER {
        PlayerId: blocked.Id,
        ServerId: 2800,
    };
    clara.send(unblock).await;
    clara.receive_next::<S_REMOVE_BLOCKED_USER>().await;
    let target = [("userName", "Clara")];
    alice.send(invite("Clara")).await;
    read_message(
        &mut alice,
        "SMT_INVITE_GUILD_SUCCESS_MSG_FOR_INVITOR",
        &target,
    )
    .await;
    let tag = clara.receive_next::<S_REQUEST_INVITE_GUILD_TAG>().await;
    assert_eq!(tag.Invitations, 1);
    let sender = [("guildName", "Wolves")];
    read_message(
        &mut clara,
        "SMT_INVITE_GUILD_SUCCESS_MSG_FOR_INVITEE",
        &sender,
    )
    .await;
    alice.send(invite("Clara")).await;
    read_message(&mut alice, "SMT_INVITE_GUILD_FAIL_BECAUSE_ALREADY", &[]).await;

    // Turned down, the invitation is gone; a guild cannot be joined without one.
    send_empty(&mut clara, opcode::C_REQUEST_INVITE_GUILD_LIST).await;
    let list = clara.receive_next::<S_REPLY_INVITE_GUILD_LIST>().await;
    assert_eq!((list.Page, list.Pages, list.Guilds.len()), (1, 1, 1));
    assert_eq!(list.Guilds[0].Name, "Wolves");
    let guild = list.Guilds[0].GuildId;
    clara
        .send(C_REJECT_INVITE_USER_TO_GUILD { GuildId: guild })
        .await;
    let tag = clara.receive_next::<S_REQUEST_INVITE_GUILD_TAG>().await;
    assert_eq!(tag.Invitations, 0);
    clara
        .send(C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
            Name: "Wolves".into(),
            GuildId: 0,
        })
        .await;
    // Without the invitation the client asks about an application.
    let question = clara
        .receive_next::<S_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD>()
        .await;
    assert_eq!(question.Name, "Wolves");
    clara
        .send(C_REQUEST_GUILD_INFO {
            GuildId: guild,
            Kind: 3,
        })
        .await;
    let info = clara.receive_next::<S_GUILD_INFO>().await;
    assert_eq!((info.Kind, info.RankName.as_str()), (3, ""));

    clara_joins(&mut alice, &mut clara).await;
    let joined = [("Name", "Clara")];
    for client in [&mut alice, &mut boris] {
        assert_eq!(name_over(client, 3).await, named("Wolves", "Recruit"));
        let member = client.receive_next::<S_ADD_GUILD_MEMBER>().await;
        assert_eq!((member.PlayerId, member.RankId, member.Status), (3, 2, 0));
        read_message(client, "SMT_GC_MSGBOX_APPLYLIST_1", &joined).await;
    }
    clara.send(chat("Hello")).await;
    for client in [&mut alice, &mut boris, &mut clara] {
        let heard = client.receive_next::<S_CHAT>().await;
        assert_eq!(
            (
                heard.Channel,
                heard.AuthorName.as_str(),
                heard.Message.as_str()
            ),
            (GUILD_CHAT, "Clara", "Hello")
        );
    }

    // A member can neither remove another nor end the guild, and the leader cannot leave.
    boris.send(C_BANISH_GUILD_MEMBER { PlayerId: 3 }).await;
    send_empty(&mut boris, opcode::C_DESTROY_GUILD).await;
    ping_past(&mut boris).await;
    send_empty(&mut alice, opcode::C_LEAVE_GUILD).await;
    ping_past(&mut alice).await;
    let everyone = [("Alice", 1, 0), ("Boris", 2, 0), ("Clara", 2, 0)]
        .map(|(name, rank, status)| (name.to_owned(), rank, status));
    assert_eq!(member_list(&mut alice, guild).await, everyone);

    // Clara logs out and in again.
    send_empty(&mut clara, opcode::C_RETURN_TO_LOBBY).await;
    let user = [("UserName", "Clara")];
    for client in [&mut alice, &mut boris] {
        let member = client.receive_next::<S_UPDATE_GUILD_MEMBER>().await;
        assert_eq!((member.PlayerId, member.Status), (3, 2));
        read_message(client, "SMT_GUILD_MEMBER_LOGOUT", &user).await;
    }
    while field_u16(&clara.read().await, 2).unwrap() != opcode::S_RETURN_TO_LOBBY {}
    assert_eq!(member_list(&mut alice, guild).await[2].2, 2);
    drop(clara);
    let mut clara = world.clara().await;
    // The guild is part of the world entry, ahead of everyone who stands around.
    let info = clara.receive::<S_GUILD_INFO>().await;
    assert_eq!((info.GuildId, info.Online), (guild, 3));
    let member = boris.receive_next::<S_UPDATE_GUILD_MEMBER>().await;
    assert_eq!((member.PlayerId, member.Status), (3, 0));
    read_message(&mut boris, "SMT_GUILD_MEMBER_LOGON_NO_MESSAGE", &user).await;
    let returned = boris.receive_next::<S_CHAT>();
    clara.send(chat("Back")).await;
    assert_eq!(returned.await.Message, "Back");

    // The member list knows where Clara went.
    clara
        .send(C_VISIT_NEW_SECTION {
            MapId: 1,
            GuardId: 24,
            SectionId: 183_001,
        })
        .await;
    clara.receive_next::<S_VISIT_NEW_SECTION>().await;
    let request = C_REQUEST_GUILD_INFO {
        GuildId: guild,
        Kind: 5,
    };
    alice.send(request).await;
    let list = alice.receive_next::<S_GUILD_MEMBER_LIST>().await;
    let entry = &list.Members[2];
    assert_eq!(
        (entry.WorldId, entry.GuardId, entry.SectionId),
        (1, 24, 183_001)
    );

    // Boris leaves, loses the name and has to wait before he joins again.
    send_empty(&mut boris, opcode::C_LEAVE_GUILD).await;
    let name = [("GuildName", "Wolves")];
    read_message(&mut boris, "SMT_GC_SYSMSG_LEAVE_GUILD", &name).await;
    boris.receive_next::<S_LEAVE_GUILD>().await;
    assert_eq!(name_over(&mut boris, 2).await, named("", ""));
    let user = [("UserName", "Boris")];
    for client in [&mut alice, &mut clara] {
        read_message(client, "SMT_GUILD_LOG_LEAVE", &user).await;
        assert_eq!(client.receive_next::<S_GUILD_INFO>().await.Characters, 2);
        let list = client.receive_next::<S_GUILD_MEMBER_LIST>().await;
        assert_eq!((list.Members.len(), list.OpenWindow), (2, false));
    }
    boris.send(chat("Still here?")).await;
    read_message(&mut boris, "SMT_CHAT_CANT_INPUT_GUILD", &[]).await;
    alice.send(invite("Boris")).await;
    boris.receive_next::<S_REQUEST_INVITE_GUILD_TAG>().await;
    boris
        .send(C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
            GuildId: guild,
            ..Default::default()
        })
        .await;
    read_cooldown(&mut boris, "SMT_CANNOT_GUILD_JOIN_COOLTIME", "").await;
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn the_leader_manages_ranks_the_announcement_and_the_members() {
    let world = GuildWorld::host(3).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    let guild = clara_joins(&mut alice, &mut clara).await;

    // A rank that may write the announcement, given to Boris.
    alice
        .send(C_CREATE_GUILDGROUP {
            Name: "Officer".into(),
        })
        .await;
    let rank = boris.receive_next::<S_ADD_GUILD_GROUP>().await;
    assert_eq!((rank.Id, rank.Authority), (3, 0));
    let announcement = |text: &str| C_REQUEST_UPDATE_ANNOUNCE { Text: text.into() };
    boris.send(announcement("Not allowed")).await;
    ping_past(&mut boris).await;
    alice
        .send(C_SET_GUILDGROUP_AUTHORITY {
            Name: "Herald".into(),
            Id: 3,
            Authority: 4,
        })
        .await;
    let rank = boris.receive_next::<S_UPDATE_GUILD_GROUP>().await;
    assert_eq!((rank.Name.as_str(), rank.Authority), ("Herald", 4));
    alice
        .send(C_CHANGE_GUILDGROUP {
            PlayerId: 2,
            RankId: 3,
        })
        .await;
    let member = clara.receive_next::<S_UPDATE_GUILD_MEMBER>().await;
    assert_eq!((member.PlayerId, member.RankId), (2, 3));
    assert_eq!(name_over(&mut clara, 2).await, named("Wolves", "Herald"));
    boris.send(announcement("Raid <today>\r\nBe there")).await;
    for client in [&mut alice, &mut clara] {
        let shown = client.receive_next::<S_UPDATE_GUILD_ANNOUNCE>().await;
        assert_eq!(shown.Text, "Raid &lt;today&gt;\nBe there");
    }

    // The new leader removes the old one and the rank; Boris becomes an ordinary member.
    alice
        .send(C_CHANGE_GUILD_CHIEF {
            Name: "Clara".into(),
        })
        .await;
    for client in [&mut alice, &mut boris, &mut clara] {
        assert_eq!(
            client.receive_next::<S_CHANGE_GUILD_CHIEF>().await.PlayerId,
            3
        );
    }
    alice.send(C_BANISH_GUILD_MEMBER { PlayerId: 2 }).await;
    ping_past(&mut alice).await;
    clara.send(C_REMOVE_GUILDGROUP { Id: 3 }).await;
    assert_eq!(boris.receive_next::<S_REMOVE_GUILD_GROUP>().await.Id, 3);
    assert_eq!(name_over(&mut boris, 2).await, named("Wolves", "Recruit"));
    clara.send(C_BANISH_GUILD_MEMBER { PlayerId: 1 }).await;
    alice.receive_next::<S_LEAVE_GUILD>().await;
    let removed = [("UserName", "Alice")];
    read_message(&mut boris, "SMT_GUILD_LOG_BAN", &removed).await;
    let left = [("Boris", 2, 0), ("Clara", 1, 0)]
        .map(|(name, rank, status)| (name.to_owned(), rank, status));
    assert_eq!(member_list(&mut boris, guild).await, left);

    // Alice has to wait before she founds another guild, and then still needs somebody.
    world.sql(&format!("UPDATE characters SET money = {PURSE}"));
    alice.send(founding("Bears")).await;
    read_cooldown(&mut alice, "SMT_CANNOT_GUILD_CREATE_COOLTIME", "").await;
    world.sql("DELETE FROM guild_departures;");
    alice.send(founding("Bears")).await;
    read_message(&mut alice, "SMT_GC_MSGBOX_CREATERESULT_4", &[]).await;
    world.sql("INSERT INTO guild_departures(character_id, left_at) VALUES (1, unixepoch());");

    // Disbanding takes the names away and the window is empty again. Everyone hears of the
    // end before any name goes.
    clara.frames_after(&mut boris).await;
    send_empty(&mut clara, opcode::C_DESTROY_GUILD).await;
    loop {
        let code = field_u16(&clara.read().await, 2).unwrap();
        assert_ne!(code, opcode::S_GUILD_NAME);
        if code == opcode::S_DESTROY_GUILD {
            break;
        }
    }
    boris.receive_next::<S_DESTROY_GUILD>().await;
    for (client, id) in [(&mut boris, 2), (&mut clara, 3)] {
        assert_eq!(name_over(client, id).await, named("", ""));
    }
    boris
        .send(C_REQUEST_GUILD_INFO {
            GuildId: guild,
            Kind: 2,
        })
        .await;
    boris.receive_next::<S_EMPTY_GUILD_WINDOW>().await;
    read_message(&mut boris, "SMT_GUILD_NOT_EXIST", &[]).await;

    // Boris may found one now, but not with Alice, who is not even asked.
    alice.frames_after(&mut clara).await;
    boris.send(founding("Bears")).await;
    let alone = "SMT_CANNOT_GUILD_CREATE_JOIN_COOLTIME";
    read_cooldown(&mut boris, alone, "\x0bUSERNAME\x0bAlice").await;
    hears_nothing(&mut alice, &mut boris).await;
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn a_guild_ends_when_its_last_member_deletes_the_character() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    send_empty(&mut boris, opcode::C_RETURN_TO_LOBBY).await;
    while field_u16(&boris.read().await, 2).unwrap() != opcode::S_RETURN_TO_LOBBY {}
    send_empty(&mut boris, opcode::C_GET_USER_LIST).await;
    let list = boris.receive_next::<S_GET_USER_LIST>().await;
    assert_eq!(list.Characters[0].Guild, "Wolves");
    boris
        .write(frame(opcode::C_DELETE_USER, &2i32.to_le_bytes()).unwrap())
        .await;
    assert_eq!(boris.expect(opcode::S_DELETE_USER).await[4], 1);
    read_message(&mut alice, "SMT_GUILD_LOG_LEAVE", &[("UserName", "Boris")]).await;
    alice.receive_next::<S_DESTROY_GUILD>().await;
    assert_eq!(world.db.lock().guild_named("Wolves").unwrap(), None);
    world.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn a_guild_manager_opens_the_founding_window() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         63\t1058\t100\t1\t5000\t1.0\t1\tManager\n",
    );
    put(
        &temp,
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t63\t1058\t16290.0\t1253.0\t-4410.0\n",
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let world = GuildWorld::with(db, catalog, 1, temp, true).await;
    let mut alice = world.alice().await;
    let manager = alice.receive_next::<S_SPAWN_NPC>().await;
    alice
        .send(C_NPC_CONTACT {
            GameId: manager.GameId,
        })
        .await;
    let menu = alice.receive_next::<S_DIALOG>().await;
    let entry = menu
        .Buttons
        .iter()
        .find(|button| button.Text == "@npc:5")
        .unwrap();
    alice
        .send(C_DIALOG {
            Id: menu.Id,
            Index: entry.Index,
            ..Default::default()
        })
        .await;
    assert_eq!(alice.receive_next::<S_NPC_MENU_SELECT>().await.Type, 5);
    alice.receive_next::<S_DIALOG_CLOSE>().await;
    world.end(vec![alice]).await;
}

#[tokio::test]
async fn a_member_who_revives_does_not_log_on_again() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    boris
        .send(C_CHAT {
            Channel: 0,
            Message: "/@killme".into(),
        })
        .await;
    boris.receive_next::<S_SHOW_DEAD_UI>().await;
    boris.send(C_REVIVE_NOW::default()).await;
    boris.receive_next::<S_LOAD_TOPO>().await;
    send_empty(&mut boris, opcode::C_LOAD_TOPO_FIN).await;
    boris.receive_next::<S_SPAWN_ME>().await;
    hears_nothing(&mut boris, &mut alice).await;
    hears_nothing(&mut alice, &mut boris).await;
    world.end(vec![alice, boris]).await;
}

/// Eight guilds of one member each, by SQL: Guild10 to Guild17 with the IDs 10 to 17.
fn eight_guilds() -> String {
    let guild = |id: i32| {
        format!(
            "INSERT INTO characters(id, account_name, name, gender, race, class, appearance, details,
                                    shape, created_at_unix)
                 SELECT {id}, 'owner{id}', 'Owner{id}', gender, race, class, appearance, details,
                        shape, created_at_unix
                 FROM characters WHERE id = 1;
             INSERT INTO guilds(id, name, name_key, leader_id, founded)
                 VALUES ({id}, 'Guild{id}', 'guild{id}', {id}, 5);
             INSERT INTO guild_ranks(guild_id, id, name) VALUES ({id}, 1, 'Master');
             INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES ({id}, {id}, 1);"
        )
    };
    (10..18).map(guild).collect()
}

#[tokio::test]
async fn a_player_finds_a_guild_and_reads_about_it() {
    let world = GuildWorld::host(3).await;
    let (mut alice, boris) = world.wolves().await;
    let mut clara = world.clara().await;
    let any = || C_REQUEST_GUILD_LIST {
        Size: -1,
        ..Default::default()
    };
    let names = |list: &S_REPLY_GUILD_LIST| -> Vec<String> {
        list.Guilds.iter().map(|guild| guild.Name.clone()).collect()
    };
    // A page before any search shows every guild.
    clara.send(C_REQUEST_GUILD_LIST_PAGE { Page: 1 }).await;
    let list = clara.receive_next::<S_REPLY_GUILD_LIST>().await;
    assert_eq!(
        (names(&list), list.Page, list.Pages),
        (vec!["Wolves".into()], 1, 1)
    );
    let wolves = &list.Guilds[0];
    assert_eq!((wolves.Accounts, wolves.JoinMethod), (2, 1));
    assert_eq!((wolves.MinLevel, wolves.MaxLevel), (1, 70));
    // The own guild is not among them.
    alice.send(any()).await;
    let list = alice.receive_next::<S_REPLY_GUILD_LIST>().await;
    assert_eq!((list.Guilds.len(), list.Page, list.Pages), (0, 1, 0));

    world.sql(&eight_guilds());
    world.sql(
        "INSERT INTO guild_recruiting
             SELECT id, 'We hunt at NIGHT', 5, 20, 40, 2, 0 FROM guilds WHERE name = 'Wolves';
         UPDATE guilds SET announcement = 'Siege at nine', funds = 7, exp = 5
             WHERE name = 'Wolves'",
    );
    clara.send(any()).await;
    let first = clara.receive_next::<S_REPLY_GUILD_LIST>().await;
    assert_eq!((first.Guilds.len(), first.Page, first.Pages), (6, 1, 2));
    assert_eq!(first.Guilds[0].Name, "Wolves", "the most accounts");
    clara.send(C_REQUEST_GUILD_LIST_PAGE { Page: 2 }).await;
    let second = clara.receive_next::<S_REPLY_GUILD_LIST>().await;
    assert_eq!(
        (names(&second), second.Page),
        (
            vec!["Guild15".into(), "Guild16".into(), "Guild17".into()],
            2
        )
    );
    for (page, shown) in [(99, 2), (0, 1), (-5, 1)] {
        clara.send(C_REQUEST_GUILD_LIST_PAGE { Page: page }).await;
        assert_eq!(clara.receive_next::<S_REPLY_GUILD_LIST>().await.Page, shown);
    }

    // Sizes go by accounts: one, two and more, eighty and more.
    for (size, pages, count) in [(0, 2, 6), (1, 1, 1), (2, 0, 0)] {
        clara
            .send(C_REQUEST_GUILD_LIST {
                Size: size,
                ..any()
            })
            .await;
        let list = clara.receive_next::<S_REPLY_GUILD_LIST>().await;
        assert_eq!((list.Pages, list.Guilds.len()), (pages, count), "{size}");
    }

    // Every filter, which the next page keeps.
    let search = C_REQUEST_GUILD_LIST {
        Keywords: "night wolv".into(),
        Level: 30,
        Size: -1,
        JoinMethod: 2,
        PlayStyle: 4,
    };
    clara.send(search).await;
    let found = clara.receive_next::<S_REPLY_GUILD_LIST>().await;
    assert_eq!((names(&found), found.Pages), (vec!["Wolves".into()], 1));
    assert_eq!(found.Guilds[0].Introduction, "We hunt at NIGHT");
    assert_eq!(
        (found.Guilds[0].JoinMethod, found.Guilds[0].PlayStyle),
        (2, 5)
    );
    clara.send(C_REQUEST_GUILD_LIST_PAGE { Page: 2 }).await;
    assert_eq!(clara.receive_next::<S_REPLY_GUILD_LIST>().await.Pages, 1);

    // What the client cannot have sent changes nothing and gets no answer.
    for forged in [
        C_REQUEST_GUILD_LIST { Size: 7, ..any() },
        C_REQUEST_GUILD_LIST { Size: -2, ..any() },
        C_REQUEST_GUILD_LIST {
            JoinMethod: 4,
            ..any()
        },
        C_REQUEST_GUILD_LIST {
            PlayStyle: 8,
            ..any()
        },
        C_REQUEST_GUILD_LIST { Level: 71, ..any() },
        C_REQUEST_GUILD_LIST { Level: -1, ..any() },
        C_REQUEST_GUILD_LIST {
            Keywords: "x".repeat(31),
            ..any()
        },
    ] {
        clara.send(forged).await;
    }
    for frame in clara.frames_so_far().await {
        assert_ne!(field_u16(&frame, 2).unwrap(), opcode::S_REPLY_GUILD_LIST);
    }
    clara.send(C_REQUEST_GUILD_LIST_PAGE { Page: 1 }).await;
    let kept = clara.receive_next::<S_REPLY_GUILD_LIST>().await;
    assert_eq!(names(&kept), ["Wolves"]);

    // The page of the guild.
    let about = C_REQUEST_GUILD_INFO {
        GuildId: kept.Guilds[0].GuildId,
        Kind: 3,
    };
    clara.send(about.clone()).await;
    let page = clara.receive_next::<S_GUILD_INFO>().await;
    assert_eq!(
        (page.Name.as_str(), page.LeaderName.as_str()),
        ("Wolves", "Alice")
    );
    assert_eq!((page.Kind, page.Accounts, page.Characters), (3, 2, 2));
    assert_eq!(page.Introduction, "We hunt at NIGHT");
    assert_eq!(
        (
            page.PlayStyle,
            page.MinLevel,
            page.MaxLevel,
            page.JoinMethod
        ),
        (5, 20, 40, 2)
    );
    // What the guild keeps to itself does not go to strangers.
    assert_eq!((&*page.Announcement, page.Ranks.len()), ("", 0));
    assert_eq!((page.Funds, page.Exp, page.Online), (0, 0, 0));
    alice.send(C_REQUEST_GUILD_INFO { Kind: 2, ..about }).await;
    let own = alice.receive_next::<S_GUILD_INFO>().await;
    assert_eq!((&*own.Announcement, own.Ranks.len()), ("Siege at nine", 2));
    assert_eq!((own.Funds, own.Exp, own.Online), (7, 5, 2));
    world.end(vec![alice, boris, clara]).await;
}

/// Reads until the members hear that `count` applications wait.
async fn waiting(client: &mut TestClient, count: i32) {
    while client
        .receive_next::<S_GUILD_APPLY_COUNT>()
        .await
        .Applications
        != count
    {}
}

fn application(message: &str) -> C_APPLY_GUILD {
    C_APPLY_GUILD {
        Name: "Wolves".into(),
        Message: message.into(),
    }
}

fn decision(accept: bool) -> C_ACCEPT_GUILD_APPLY {
    C_ACCEPT_GUILD_APPLY {
        Accept: accept,
        PlayerId: 3,
    }
}

#[tokio::test]
async fn a_guild_takes_in_an_applicant_who_is_offline() {
    let world = GuildWorld::host(4).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    // The guild by its name, as the chat command also by a member's.
    for name in ["wolves", "Boris"] {
        clara
            .send(C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
                Name: name.into(),
                GuildId: 0,
            })
            .await;
        let question = clara
            .receive_next::<S_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD>()
            .await;
        assert_eq!((&*question.Name, question.Wars), ("Wolves", 0));
    }
    clara
        .send(C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
            Name: "Nobody".into(),
            GuildId: 0,
        })
        .await;
    let nobody = [("UserName", "Nobody")];
    let unknown = "SMT_CONTRACT_GUILD_JOIN_FAIL_MISS_USERNAME";
    read_message(&mut clara, unknown, &nobody).await;

    let sent = [("GuildName", "Wolves")];
    clara.send(application("First")).await;
    read_message(&mut clara, "SMT_REQUEST_JOIN_GUILD", &sent).await;
    waiting(&mut alice, 1).await;
    waiting(&mut boris, 1).await;
    // A flood reaches nobody, and a new message later raises no number.
    for _ in 0..30 {
        clara.send(application("Again")).await;
        read_message(&mut clara, "SMT_GUILD_CANNOT_APPLY", &[]).await;
    }
    world.sql("UPDATE guild_applications SET applied = applied - 10");
    clara
        .send(application("I heal,\n<b>every</b> evening"))
        .await;
    read_message(&mut clara, "SMT_REQUEST_JOIN_GUILD", &sent).await;
    hears_nothing(&mut alice, &mut clara).await;

    // Boris sees the list and decides nothing.
    send_empty(&mut boris, opcode::C_GUILD_APPLY_LIST).await;
    let list = boris.receive_next::<S_GUILD_APPLY_LIST>().await;
    assert_eq!((list.MayDecide, list.Page, list.Pages), (false, 1, 1));
    let [clara_applies] = &list.Applicants[..] else {
        panic!("{list:?}");
    };
    assert_eq!(
        (&*clara_applies.Name, &*clara_applies.Message),
        ("Clara", "I heal,bevery/b evening")
    );
    assert_eq!((clara_applies.PlayerId, clara_applies.Level), (3, 8));
    boris.send(decision(true)).await;
    read_message(&mut boris, "SMT_INVITE_GUILD_FAIL_HAVENOT_POWER", &[]).await;
    let list = boris.receive_next::<S_GUILD_APPLY_LIST>().await;
    assert_eq!((list.MayDecide, list.Applicants.len()), (false, 1));
    // Nobody outside the guild gets the list or decides.
    send_empty(&mut clara, opcode::C_GUILD_APPLY_LIST).await;
    clara.send(decision(true)).await;
    hears_nothing(&mut clara, &mut boris).await;

    drop(clara);
    alice.expect(opcode::S_DESPAWN_USER).await;
    alice.send(C_GUILD_APPLY_LIST_PAGE { Page: 7 }).await;
    let list = alice.receive_next::<S_GUILD_APPLY_LIST>().await;
    assert_eq!((list.MayDecide, list.Page), (true, 1));
    assert_eq!(list.Applicants.len(), 1);
    alice.send(decision(true)).await;
    let list = alice.receive_next::<S_GUILD_APPLY_LIST>().await;
    assert!(list.Applicants.is_empty());
    let news = [
        ("Acceptor", "Alice"),
        ("Acceptee", "Clara"),
        ("GuildName", "Wolves"),
    ];
    waiting(&mut boris, 0).await;
    // She is offline for them, too.
    let member = boris.receive_next::<S_ADD_GUILD_MEMBER>().await;
    assert_eq!((member.PlayerId, member.Status), (3, 2));
    read_message(&mut boris, "SMT_GC_SYSMSG_ACCEPT_GUILD_APPLY", &news).await;

    let mut clara = world.clara().await;
    assert_eq!(clara.receive_next::<S_GUILD_INFO>().await.Name, "Wolves");
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn a_guild_refuses_applicants_is_closed_or_lets_everybody_in() {
    let world = GuildWorld::host(3).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    clara.send(application("Please")).await;
    waiting(&mut alice, 1).await;
    alice.send(decision(false)).await;
    let refused = [
        ("Acceptor", "Alice"),
        ("Acceptee", "Clara"),
        ("GuildName", "Wolves"),
    ];
    for client in [&mut alice, &mut clara] {
        read_message(client, "SMT_GC_SYSMSG_REFUSE_GUILD_APPLY", &refused).await;
    }
    waiting(&mut boris, 0).await;

    let recruit = |levels: &str, method: i32| {
        world.sql(&format!(
            "INSERT OR REPLACE INTO guild_recruiting
                 SELECT id, '', 0, {levels}, {method}, 0 FROM guilds"
        ));
    };
    // Closed, and for higher levels only: a forged application is refused like the question.
    for (levels, method) in [("1, 70", 3), ("9, 70", 2)] {
        recruit(levels, method);
        clara
            .send(C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
                Name: "Wolves".into(),
                GuildId: 0,
            })
            .await;
        read_message(&mut clara, "SMT_GUILD_CANNOT_APPLY", &[]).await;
        clara.send(application("Please")).await;
        read_message(&mut clara, "SMT_GUILD_CANNOT_APPLY", &[]).await;
    }
    recruit("1, 70", 2);
    clara.send(application("")).await;
    let joined = clara.receive_next::<S_GUILD_INFO>().await;
    assert_eq!((&*joined.Name, joined.Characters), ("Wolves", 3));
    let name = [("Name", "Clara")];
    for client in [&mut alice, &mut boris] {
        read_message(client, "SMT_GC_MSGBOX_APPLYLIST_1", &name).await;
    }
    clara.send(application("Again")).await;
    read_message(&mut clara, "SMT_GC_SYSMSG_ALREADY_IN_GUILD", &[]).await;
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn the_leader_changes_what_the_guild_finder_shows() {
    let world = GuildWorld::host(3).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    let said = || C_SET_GUILD_JOIN_CONDITION {
        Introduction: "Quiet <b>evenings</b>".into(),
        MinLevel: 5,
        MaxLevel: 60,
        JoinMethod: 3,
        PlayStyle: 5,
    };
    // Only the leader, and only what the window can send.
    boris.send(said()).await;
    assert!(!boris.receive_next::<S_SET_GUILD_JOIN_CONDITION>().await.Set);
    for forged in [
        C_SET_GUILD_JOIN_CONDITION {
            JoinMethod: 0,
            ..said()
        },
        C_SET_GUILD_JOIN_CONDITION {
            JoinMethod: 4,
            ..said()
        },
        C_SET_GUILD_JOIN_CONDITION {
            PlayStyle: 8,
            ..said()
        },
        C_SET_GUILD_JOIN_CONDITION {
            MinLevel: 61,
            ..said()
        },
        C_SET_GUILD_JOIN_CONDITION {
            MinLevel: 0,
            ..said()
        },
        C_SET_GUILD_JOIN_CONDITION {
            MaxLevel: 71,
            ..said()
        },
    ] {
        alice.send(forged).await;
        assert!(!alice.receive_next::<S_SET_GUILD_JOIN_CONDITION>().await.Set);
    }
    alice.send(said()).await;
    assert!(alice.receive_next::<S_SET_GUILD_JOIN_CONDITION>().await.Set);
    let shown = "Quiet &lt;b&gt;evenings&lt;/b&gt;";
    let info = boris.receive_next::<S_GUILD_INFO>().await;
    assert_eq!((&*info.Introduction, info.JoinMethod), (shown, 3));
    clara
        .send(C_REQUEST_GUILD_LIST {
            Keywords: "evenings".into(),
            Size: -1,
            ..Default::default()
        })
        .await;
    let list = clara.receive_next::<S_REPLY_GUILD_LIST>().await;
    let wolves = &list.Guilds[0];
    assert_eq!((&*wolves.Introduction, wolves.PlayStyle), (shown, 5));
    assert_eq!((wolves.MinLevel, wolves.MaxLevel), (5, 60));
    clara.send(application("Please")).await;
    read_message(&mut clara, "SMT_GUILD_CANNOT_APPLY", &[]).await;
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn a_guild_invites_a_player_who_looks_for_one_and_is_offline() {
    let world = GuildWorld::host(4).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    let wish = |size: i32, style: i32| C_REQUEST_SET_GUILD_WANTED_WRITING {
        Message: "I tank".into(),
        Size: size,
        PlayStyle: style,
    };
    let list = async |client: &mut TestClient| {
        send_empty(client, opcode::C_REQUEST_GUILD_WANTED_WRITING_LIST).await;
        client
            .receive_next::<S_REPLY_GUILD_WANTED_WRITING_LIST>()
            .await
    };
    let answer = async |client: &mut TestClient| {
        client
            .receive_next::<S_REPLY_SET_GUILD_WANTED_WRITING>()
            .await
            .Set
    };
    let empty = list(&mut clara).await;
    assert_eq!((empty.MayRegister, empty.MayInvite), (true, false));
    assert_eq!((empty.Adverts.len(), empty.Page, empty.Pages), (0, 1, 0));
    // Nobody in a guild, and nothing the window cannot send.
    alice.send(wish(0, 1)).await;
    assert!(!answer(&mut alice).await);
    for (size, style) in [(4, 1), (-1, 1), (0, 8), (0, -1)] {
        clara.send(wish(size, style)).await;
        assert!(!answer(&mut clara).await);
    }
    // An invitation from the list needs an advert.
    let invitation = || C_INVITE_USER_TO_GUILD {
        Name: "Clara".into(),
        PlayerId: 3,
        ..Default::default()
    };
    clara.send(wish(2, 5)).await;
    assert!(answer(&mut clara).await);
    let own = list(&mut clara).await;
    assert!(!own.MayRegister && (86_000..=86_400).contains(&own.Pause));
    clara.send(wish(1, 1)).await;
    assert!(!answer(&mut clara).await, "too soon");
    drop(clara);

    let seen = list(&mut boris).await;
    assert_eq!((seen.MayRegister, seen.MayInvite), (false, false));
    let seen = list(&mut alice).await;
    assert!(seen.MayInvite);
    let [advert] = &seen.Adverts[..] else {
        panic!("{seen:?}");
    };
    assert_eq!((&*advert.Name, &*advert.Message), ("Clara", "I tank"));
    assert_eq!((advert.PlayerId, advert.Level, advert.Free), (3, 8, true));
    assert_eq!((advert.Size, advert.PlayStyle), (2, 5));
    alice.send(invitation()).await;
    let user = [("userName", "Clara")];
    read_message(
        &mut alice,
        "SMT_INVITE_GUILD_SUCCESS_MSG_FOR_INVITOR",
        &user,
    )
    .await;
    assert!(!list(&mut alice).await.Adverts[0].Free);

    let mut clara = world.clara().await;
    let tag = clara.receive_next::<S_REQUEST_INVITE_GUILD_TAG>().await;
    assert_eq!(tag.Invitations, 1);
    clara
        .send(C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
            Name: "Wolves".into(),
            GuildId: 0,
        })
        .await;
    assert_eq!(clara.receive_next::<S_GUILD_INFO>().await.Name, "Wolves");
    // The advert went with the search, so nobody can use the old list.
    assert!(list(&mut alice).await.Adverts.is_empty());
    world.sql("DELETE FROM guild_members WHERE character_id = 3");
    drop(clara);
    let gone = "SMT_INVITE_GUILD_FAIL_BECAUSE_NOT_EXIST_WANTEDWRITING";
    loop {
        // Until the server has noticed that Clara left.
        alice.send(invitation()).await;
        let message = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        if message == tera_protocol::sysmsg::format(gone, &[]) {
            break;
        }
    }
    world.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn a_blocked_player_applies_unseen() {
    let world = GuildWorld::host(3).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    let block = C_BLOCK_USER {
        Name: "Clara".into(),
        ..Default::default()
    };
    alice.send(block).await;
    alice.frames_so_far().await;
    clara.send(application("Look at this")).await;
    waiting(&mut boris, 1).await;
    assert_eq!(
        alice
            .receive_next::<S_GUILD_APPLY_COUNT>()
            .await
            .Applications,
        0
    );
    for (client, seen) in [(&mut alice, 0), (&mut boris, 1)] {
        send_empty(client, opcode::C_GUILD_APPLY_LIST).await;
        let list = client.receive_next::<S_GUILD_APPLY_LIST>().await;
        assert_eq!(list.Applicants.len(), seen);
    }
    world.end(vec![alice, boris, clara]).await;
}

/// However an applicant finds a guild or goes, nobody waits for an answer to them any more.
#[tokio::test]
async fn the_number_of_applications_falls_when_the_applicant_is_gone() {
    // Invited to the same guild.
    let world = GuildWorld::host(3).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    clara.send(application("")).await;
    waiting(&mut boris, 1).await;
    clara_joins(&mut alice, &mut clara).await;
    waiting(&mut boris, 0).await;
    world.end(vec![alice, boris, clara]).await;

    // Everybody may join by now.
    let world = GuildWorld::host(3).await;
    let (alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    clara.send(application("")).await;
    waiting(&mut boris, 1).await;
    world.sql("INSERT INTO guild_recruiting SELECT id, '', 0, 1, 70, 2, 0 FROM guilds");
    clara.send(application("")).await;
    waiting(&mut boris, 0).await;
    world.end(vec![alice, boris, clara]).await;

    // The character is deleted.
    let world = GuildWorld::host(3).await;
    let (alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    clara.send(application("")).await;
    waiting(&mut boris, 1).await;
    send_empty(&mut clara, opcode::C_RETURN_TO_LOBBY).await;
    while field_u16(&clara.read().await, 2).unwrap() != opcode::S_RETURN_TO_LOBBY {}
    clara
        .write(frame(opcode::C_DELETE_USER, &3i32.to_le_bytes()).unwrap())
        .await;
    assert_eq!(clara.expect(opcode::S_DELETE_USER).await[4], 1);
    waiting(&mut boris, 0).await;
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn founders_wait_for_no_other_guild() {
    let world = GuildWorld::host(3).await;
    world.sql(&eight_guilds());
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    // Clara is in a guild to which both apply.
    world.sql("UPDATE guild_members SET guild_id = 10 WHERE character_id = 10");
    world.sql("INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (3, 10, 1)");
    let mut clara = world.clara().await;
    for (client, count) in [(&mut alice, 1), (&mut boris, 2)] {
        client
            .send(C_APPLY_GUILD {
                Name: "Guild10".into(),
                Message: String::new(),
            })
            .await;
        waiting(&mut clara, count).await;
    }
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(founding("Wolves")).await;
    let question = asked(&mut boris).await;
    boris.send(arbiter_reply("Alice", &question, true)).await;
    waiting(&mut clara, 0).await;
    world.end(vec![alice, boris, clara]).await;
}

/// An emblem of 64 by 64 pixels in one of 256 greys, as the client writes it.
fn emblem(grey: u8) -> Vec<u8> {
    let mut data = b"TERA".to_vec();
    for number in [1u32, 64, 2, 64 * 64] {
        data.extend(number.to_le_bytes());
    }
    data.resize(data.len() + 64 * 64, grey);
    data
}

/// Reads until the character `id` is shown with an emblem of this name.
async fn emblem_over(client: &mut TestClient, id: i32, name: &str) {
    loop {
        let shown = client.receive_next::<S_GUILD_NAME>().await;
        if shown.GameId == player_game_id(id) && shown.Emblem == name {
            return;
        }
    }
}

fn learning(perks: &[i32]) -> C_REQUEST_LEARN_GUILD_PERK {
    C_REQUEST_LEARN_GUILD_PERK {
        Perks: perks
            .iter()
            .map(|&perk| WantedPerkEntry {
                SkillId: perk,
                ..Default::default()
            })
            .collect(),
    }
}

/// The highest HP the client is told next.
async fn max_hp(client: &mut TestClient) -> i64 {
    client.receive_next::<S_PLAYER_STAT_UPDATE>().await.MaxHp
}

#[tokio::test]
async fn members_raise_the_level_of_their_guild_and_its_skills_strengthen_them() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    // A new guild has the point of its first level.
    send_empty(&mut alice, opcode::C_REQUEST_GUILD_PERK_LIST).await;
    let list = alice.receive_next::<S_GUILD_PERK_LIST>().await;
    assert_eq!((list.Points, list.Perks.len()), (1, 0));

    console(&mut boris, "/@level 30").await;
    let grown = alice.receive_next::<S_GUILD_LEVEL_INFO_CHANGED>().await;
    assert_eq!((grown.Level, grown.Exp), (1, 20 + 25 + 30));
    console(&mut boris, "/@level 36").await;
    let grown = alice.receive_next::<S_GUILD_LEVEL_INFO_CHANGED>().await;
    assert_eq!((grown.Level, grown.Exp), (2, 110));
    assert_eq!(
        alice
            .receive_next::<S_GUILD_POINT_INFO_CHANGED>()
            .await
            .Points,
        2
    );
    read_message(&mut alice, "SMT_CHANGE_GUILDLEVEL", &[("GuildLevel", "2")]).await;
    assert_eq!(alice.receive_next::<S_GUILD_INFO>().await.Level, 2);
    boris.frames_so_far().await;

    // Only the master chooses, and only what level, points and ranks allow.
    boris.send(learning(&[501])).await;
    read_message(&mut boris, "SMT_SKILL_LEARN_FAILED", &[]).await;
    for (perk, refusal) in [
        (502, "SMT_LEARN_GUILD_SKILL_FAIL_GUILD_PRE_SKILL"),
        (503, "SMT_LEARN_GUILD_SKILL_FAIL_GUILD_LEVEL"),
        (504, "SMT_LEARN_GUILD_SKILL_FAIL_GUILD_POINT"),
    ] {
        alice.send(learning(&[perk])).await;
        read_message(&mut alice, refusal, &[]).await;
    }
    for forged in [learning(&[]), learning(&[999]), learning(&[501; 200])] {
        alice.send(forged).await;
    }

    // Each rank takes the place of the one before, for every member at once.
    alice.send(learning(&[501])).await;
    assert!(
        alice
            .receive_next::<S_RESULT_LEARN_GUILD_PERK>()
            .await
            .Learned
    );
    let with_first = max_hp(&mut boris).await;
    alice.send(learning(&[502])).await;
    let list = boris.receive_next::<S_GUILD_PERK_LIST>().await;
    let perks = list.Perks.iter().map(|perk| (perk.SkillId, perk.Replaced));
    assert_eq!(perks.collect::<Vec<_>>(), [(501, true), (502, false)]);
    assert_eq!(list.Points, 0);
    let with_second = max_hp(&mut boris).await;
    assert_eq!(with_second - with_first, 400);

    // Whoever leaves loses it, whoever comes back later has it from the start.
    send_empty(&mut boris, opcode::C_LEAVE_GUILD).await;
    assert_eq!(max_hp(&mut boris).await, with_first - 300);
    world.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn a_skill_makes_room_for_more_members() {
    let world = GuildWorld::host(3).await;
    world.sql(&eight_guilds());
    let mut alice = world.alice().await;
    let mut clara = world.clara().await;
    // A guild that is full but for the room its skill makes.
    world.sql("INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (1, 10, 1)");
    world.sql("INSERT INTO guild_ranks(guild_id, id, name) VALUES (10, 2, 'Recruit')");
    world.sql("UPDATE guilds SET leader_id = 1 WHERE id = 10");
    drop(alice);
    alice = world.alice().await;
    let most = tera_assets::guild_joining().accounts as i32;
    assert_eq!(
        alice.receive_next::<S_GUILD_INFO>().await.AccountLimit,
        most
    );
    world.sql(&(0..most).fold(String::new(), |sql, id| {
        sql + &format!(
            "INSERT INTO characters(id, account_name, name, gender, race, class, appearance,
                                    details, shape, created_at_unix)
                 SELECT {0}, 'crowd{id}', 'Crowd{id}', gender, race, class, appearance, details,
                        shape, created_at_unix
                 FROM characters WHERE id = 1;
             INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES ({0}, 10, 1);",
            1_000 + id
        )
    }));
    let invite = || C_INVITE_USER_TO_GUILD {
        Name: "Clara".into(),
        ..Default::default()
    };
    alice.send(invite()).await;
    read_message(
        &mut clara,
        "SMT_INVITE_GUILD_SUCCESS_MSG_FOR_INVITEE",
        &[("guildName", "Guild10")],
    )
    .await;
    let accept = || C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
        Name: String::new(),
        GuildId: 10,
    };
    clara.send(accept()).await;
    read_message(&mut clara, "SMT_INVITE_GUILD_FAIL_BECAUSE_LIMIT", &[]).await;
    alice.send(learning(&[505])).await;
    let limit = alice
        .receive_next::<S_GUILD_ACCOUNT_LIMIT_INFO_CHANGED>()
        .await;
    assert_eq!(limit.Accounts, most + 5);
    clara.send(accept()).await;
    assert_eq!(
        clara.receive_next::<S_GUILD_INFO>().await.AccountLimit,
        most + 5
    );
    world.end(vec![alice, clara]).await;
}

#[tokio::test]
async fn a_level_the_server_did_not_get_to_comes_with_the_next_login() {
    let world = GuildWorld::host(3).await;
    let (alice, boris) = world.wolves().await;
    drop(alice);
    drop(boris);
    world.sql("UPDATE guilds SET exp = 100");
    let mut alice = world.alice().await;
    while alice.receive_next::<S_GUILD_INFO>().await.Level != 2 {}
    world.end(vec![alice]).await;
}

fn pass(world: &GuildWorld, seconds: i64) {
    let clock = world.db.lock().clock();
    clock.set(clock.now() + seconds);
}

/// The name of the only emblem, once it is stored.
fn emblem_name(world: &GuildWorld) -> String {
    let read = |db: &rusqlite::Connection| {
        db.query_row(
            "SELECT 'guildlogo_' || guild_id || '_' || uploaded FROM guild_emblems",
            [],
            |row| row.get(0),
        )
    };
    read(&rusqlite::Connection::open(world.temp.path().join("test.db")).unwrap()).unwrap()
}

#[tokio::test]
async fn pictures_come_as_fast_as_a_client_asks_and_no_faster() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    alice.send(C_UPDATE_GUILD_LOGO { Data: emblem(7) }).await;
    read_message(&mut alice, "SMT_GUILDSETTING_SUCCESS_MSG", &[]).await;
    let ask = || C_REQUEST_IMAGE_DATA {
        Name: emblem_name(&world),
    };
    let request = ask();
    for _ in 0..400 {
        boris.send(request.clone()).await;
    }
    let pictures = |frames: Vec<Vec<u8>>| {
        let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
        codes.filter(|&code| code == opcode::S_IMAGE_DATA).count()
    };
    let first = pictures(boris.frames_so_far().await);
    assert!((100..200).contains(&first), "{first}");
    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    for _ in 0..20 {
        boris.send(request.clone()).await;
    }
    assert_eq!(pictures(boris.frames_so_far().await), 20);
    world.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn the_character_list_shows_the_emblem() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    alice.send(C_UPDATE_GUILD_LOGO { Data: emblem(7) }).await;
    read_message(&mut alice, "SMT_GUILDSETTING_SUCCESS_MSG", &[]).await;
    send_empty(&mut boris, opcode::C_RETURN_TO_LOBBY).await;
    while field_u16(&boris.read().await, 2).unwrap() != opcode::S_RETURN_TO_LOBBY {}
    send_empty(&mut boris, opcode::C_GET_USER_LIST).await;
    let list = boris.receive_next::<S_GET_USER_LIST>().await;
    let own = &list.Characters[0];
    assert!(own.GuildLogo > 0);
    // Another account's character and an old number get no answer.
    for (id, number) in [(1, own.GuildLogo), (2, 1), (2, own.GuildLogo)] {
        boris
            .send(C_GET_USER_GUILD_LOGO {
                PlayerId: id,
                GuildLogo: number,
            })
            .await;
    }
    let shown = boris.receive_next::<S_GET_USER_GUILD_LOGO>().await;
    assert_eq!((shown.PlayerId, shown.GuildLogo), (2, own.GuildLogo));
    assert_eq!(shown.Data, emblem(7));
    world.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn the_leader_gives_the_guild_an_emblem_that_others_fetch() {
    let world = GuildWorld::host(4).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    let upload = |picture: Vec<u8>| C_UPDATE_GUILD_LOGO { Data: picture };
    let failed = "SMT_GUILDSETTING_FAIL_MSG";
    // Another member, and what is no emblem.
    boris.send(upload(emblem(7))).await;
    read_message(&mut boris, failed, &[]).await;
    for bad in [emblem(7)[..4_000].to_vec(), b"BM".repeat(2_000)] {
        alice.send(upload(bad)).await;
        read_message(&mut alice, "SMT_GUILD_SYMBOL_CANT_REG_IMAGE", &[]).await;
    }
    alice.send(upload(emblem(7))).await;
    let mut names = Vec::new();
    while names.is_empty() {
        let info = boris.receive_next::<S_GUILD_INFO>().await;
        names.extend(Some(info.Emblem).filter(|name| !name.is_empty()));
    }
    let name = names[0].clone();
    assert!(name.starts_with("guildlogo_"), "{name}");
    emblem_over(&mut clara, 1, &name).await;
    read_message(&mut alice, "SMT_GUILDSETTING_SUCCESS_MSG", &[]).await;

    // Clara is in no guild and asks for the picture; an unknown name gets no answer.
    let ask = |name: &str| C_REQUEST_IMAGE_DATA { Name: name.into() };
    clara.send(ask("guildlogo_1_99")).await;
    clara.send(ask(&name)).await;
    let picture = clara.receive_next::<S_IMAGE_DATA>().await;
    assert_eq!((&picture.Name, picture.Data), (&name, emblem(7)));
    clara
        .send(C_REQUEST_GUILD_LIST {
            Size: -1,
            ..Default::default()
        })
        .await;
    let list = clara.receive_next::<S_REPLY_GUILD_LIST>().await;
    assert_eq!(list.Guilds[0].Emblem, name);
    // Whoever comes later sees it at once.
    drop(clara);
    let mut clara = world.clara().await;
    loop {
        let seen = clara.receive_next::<S_SPAWN_USER>().await;
        if seen.Name == "Alice" {
            assert_eq!(seen.GuildLogo, name);
            break;
        }
    }

    // Not again at once. Taking it away works at any time, and nobody gets the old picture.
    alice.send(upload(emblem(9))).await;
    read_message(&mut alice, failed, &[]).await;
    boris.frames_so_far().await;
    let mut told = 0;
    // The client's own request for it: an offset to nothing.
    let remove = frame(opcode::C_UPDATE_GUILD_LOGO, &[8, 0, 0, 0]).unwrap();
    alice.write(remove).await;
    emblem_over(&mut clara, 1, "").await;
    clara.send(ask(&name)).await;
    clara.send(ask(&name)).await;
    for frame in clara.frames_so_far().await {
        assert_ne!(field_u16(&frame, 2).unwrap(), opcode::S_IMAGE_DATA);
    }

    // Nobody hears of an emblem that is taken away again.
    for _ in 0..3 {
        alice.send(upload(Vec::new())).await;
    }
    ping_through(&mut alice).await;
    for frame in boris.frames_so_far().await {
        if field_u16(&frame, 2).unwrap() == opcode::S_GUILD_INFO {
            let info = S_GUILD_INFO::decode(&frame).unwrap();
            assert!(info.Emblem.is_empty(), "the second one was refused");
            told += 1;
        }
    }
    assert_eq!(told, 1);

    // A GM takes the next one away.
    pass(&world, 600);
    alice.send(upload(emblem(9))).await;
    ping_through(&mut alice).await;
    let next = emblem_name(&world);
    assert_ne!(next, name);
    emblem_over(&mut clara, 1, &next).await;
    clara
        .send(C_CHAT {
            Message: "/@remove_guildlogo Wolves".into(),
            ..Default::default()
        })
        .await;
    emblem_over(&mut clara, 1, "").await;

    // The end of the guild takes the emblem along.
    pass(&world, 600);
    alice.send(upload(emblem(5))).await;
    ping_through(&mut alice).await;
    let last = emblem_name(&world);
    emblem_over(&mut clara, 1, &last).await;
    send_empty(&mut alice, opcode::C_DESTROY_GUILD).await;
    emblem_over(&mut clara, 1, "").await;
    clara.send(ask(&last)).await;
    for frame in clara.frames_so_far().await {
        assert_ne!(field_u16(&frame, 2).unwrap(), opcode::S_IMAGE_DATA);
    }
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn a_server_can_do_without_new_emblems() {
    let world = GuildWorld::host_with(2, false).await;
    let (mut alice, mut boris) = world.wolves().await;
    alice.send(C_UPDATE_GUILD_LOGO { Data: emblem(7) }).await;
    read_message(&mut alice, "SMT_GUILDSETTING_FAIL_MSG", &[]).await;
    // One from before is still sent, and the leader can take it away.
    world.sql("INSERT INTO guild_emblems SELECT id, x'01', 3 FROM guilds");
    let own: i32 = rusqlite::Connection::open(world.temp.path().join("test.db"))
        .unwrap()
        .query_row("SELECT id FROM guilds", [], |row| row.get(0))
        .unwrap();
    let name = format!("guildlogo_{own}_3");
    boris.send(C_REQUEST_IMAGE_DATA { Name: name }).await;
    assert_eq!(boris.receive_next::<S_IMAGE_DATA>().await.Data, [1]);
    alice.send(C_UPDATE_GUILD_LOGO::default()).await;
    read_message(&mut alice, "SMT_GUILDSETTING_SUCCESS_MSG", &[]).await;
    world.end(vec![alice, boris]).await;
}

/// Lets the founders be members for longer than a week.
fn settle_in(world: &GuildWorld) {
    world.sql("UPDATE guild_joined SET joined = joined - 14 * 86400");
}

/// The quest `id` on the board the client gets next.
fn on_board(board: &S_GUILD_QUEST_LIST, id: i32) -> &GuildQuestEntry {
    let mut quests = board.Quests.iter();
    quests.find(|quest| quest.QuestId == id).unwrap()
}

/// Reads boards until quest `id` has `status`.
async fn board_with(client: &mut TestClient, id: i32, status: i32) -> S_GUILD_QUEST_LIST {
    loop {
        let board = client.receive_next::<S_GUILD_QUEST_LIST>().await;
        if on_board(&board, id).Status == status {
            return board;
        }
    }
}

const FISH_QUEST: i32 = 10_004;

#[tokio::test]
async fn members_do_guild_quests_that_pay_the_guild() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    let own: i32 = alice_guild(&world);
    let tab = || C_REQUEST_GUILD_INFO {
        GuildId: own,
        Kind: 6,
    };
    // Who joined this week can only look.
    boris.send(tab()).await;
    let board = boris.receive_next::<S_GUILD_QUEST_LIST>().await;
    assert!(board.Newcomer);
    assert_eq!((board.Tokens, board.MostTokens), (0, 1_300));
    assert_eq!(on_board(&board, FISH_QUEST).Title, "@GuildQuest:10004001");
    let accept = || C_REQUEST_START_GUILD_QUEST {
        QuestId: FISH_QUEST,
    };
    boris.send(accept()).await;
    board_with(&mut boris, FISH_QUEST, 0).await;

    settle_in(&world);
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    boris.send(accept()).await;
    for client in [&mut alice, &mut boris] {
        let started = client.receive_next::<S_START_GUILD_QUEST>().await;
        assert_eq!((started.Started, started.QuestId), (true, FISH_QUEST));
        let board = board_with(client, FISH_QUEST, 1).await;
        assert_eq!(on_board(&board, FISH_QUEST).Goals[0].Goal, 50);
        assert_eq!(on_board(&board, FISH_QUEST).OccupiedBy, "Wolves");
        // What runs comes first.
        assert_eq!(board.Quests[0].QuestId, FISH_QUEST);
    }

    // Handing it in before the goal changes nothing, and Boris may not give it up.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let finish = || C_REQUEST_FINISH_GUILD_QUEST {
        QuestId: FISH_QUEST,
    };
    boris.send(finish()).await;
    board_with(&mut boris, FISH_QUEST, 1).await;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    boris
        .send(C_REQUEST_CANCEL_GUILD_QUEST {
            QuestId: FISH_QUEST,
        })
        .await;
    board_with(&mut boris, FISH_QUEST, 1).await;

    world.sql("UPDATE guild_quests SET value = 50");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    // Two hands at once, one pay.
    alice.send(finish()).await;
    boris.send(finish()).await;
    let paid = alice.receive_next::<S_GUILD_MONEY_INFO_CHANGED>().await;
    assert_eq!(paid.Funds, 415);
    let grown = alice.receive_next::<S_GUILD_LEVEL_INFO_CHANGED>().await;
    assert_eq!((grown.Level, grown.Exp), (1, 30));
    let board = board_with(&mut alice, FISH_QUEST, 0).await;
    assert_eq!((board.Tokens, board.Funds, board.Exp), (20, 415, 30));
    // Both have read every answer to what they sent.
    boris.frames_so_far().await;
    let more = alice.frames_so_far().await;
    let codes = more.iter().map(|frame| field_u16(frame, 2).unwrap());
    let twice = codes.filter(|&code| code == opcode::S_GUILD_MONEY_INFO_CHANGED);
    assert_eq!(twice.count(), 0);

    // The tokens of the week bring each member a box, once.
    world.sql("UPDATE guild_tokens SET tokens = 260");
    let reward = || C_GET_GUILD_QUEST_WEEKLY_REWARD { Step: 0 };
    for _ in 0..2 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        boris.send(reward()).await;
        let board = boris.receive_next::<S_GUILD_QUEST_LIST>().await;
        assert!(board.Rewards[0].Taken && !board.Rewards[0].Free);
    }
    let boxes = world
        .db
        .lock()
        .items(2, tera_database::Container::Inventory)
        .unwrap();
    assert_eq!(boxes.iter().filter(|item| item.template == 574).count(), 1);
    world.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn a_guild_quest_fails_when_its_time_is_over() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    settle_in(&world);
    alice
        .send(C_REQUEST_START_GUILD_QUEST {
            QuestId: FISH_QUEST,
        })
        .await;
    board_with(&mut boris, FISH_QUEST, 1).await;
    world.sql("UPDATE guild_quests SET accepted = accepted - 721 * 60");
    // The server looks every half a minute, which is as long as a client waits for an answer.
    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    let failed = boris.receive_next::<S_FAIL_GUILD_QUEST>().await;
    assert_eq!(failed.QuestId, FISH_QUEST);
    board_with(&mut boris, FISH_QUEST, 0).await;
    world.end(vec![alice, boris]).await;
}

fn alice_guild(world: &GuildWorld) -> i32 {
    world.db.lock().guild_of(1).unwrap().unwrap()
}

fn into_bank(slot: i32, id: u64, item: u32, amount: i32) -> C_PUT_WARE_ITEM {
    C_PUT_WARE_ITEM {
        GameId: 0,
        Container: 3,
        FromSlot: slot,
        DbId: id,
        ItemId: item,
        Amount: amount,
        ToSlot: 0,
        ..Default::default()
    }
}

fn out_of_bank(slot: i32, id: u64, amount: i32) -> C_GET_WARE_ITEM {
    C_GET_WARE_ITEM {
        GameId: 0,
        Container: 3,
        FromSlot: slot,
        DbId: id,
        ItemId: ORE,
        Amount: amount,
        ToPocket: -1,
        ToSlot: -1,
        ..Default::default()
    }
}

/// The guild bank as the client gets it next.
async fn guild_bank(client: &mut TestClient) -> S_VIEW_WARE_EX {
    loop {
        let bank = client.receive_next::<S_VIEW_WARE_EX>().await;
        if bank.Container == 3 {
            return bank;
        }
    }
}

#[tokio::test]
async fn members_share_a_bank_and_its_log() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    world.sql(&format!(
        "INSERT INTO inventory_items(db_id, character_id, item_id, amount, container, slot)
         VALUES (700, 2, {ORE}, 30, 0, 50), (701, 2, {RING}, 1, 0, 51)"
    ));
    let look = || C_VIEW_WARE {
        Type: 3,
        ..Default::default()
    };
    // Without an open window nothing happens, and without the skill there is no slot.
    boris.send(look()).await;
    for client in [&mut alice, &mut boris] {
        client
            .send(C_REQUEST_CONTRACT {
                Type: 26,
                ..Default::default()
            })
            .await;
        assert_eq!(client.receive_next::<S_VIEW_WARE_EX>().await.Container, 1);
        client.send(look()).await;
        let empty = guild_bank(client).await;
        assert_eq!((empty.Slots, empty.Items.len()), (0, 0));
    }
    boris.send(into_bank(50, 700, ORE, 30)).await;
    read_message(&mut boris, "SMT_WAREHOUSE_FULL", &[]).await;
    alice.send(learning(&[506])).await;
    assert!(
        alice
            .receive_next::<S_RESULT_LEARN_GUILD_PERK>()
            .await
            .Learned
    );

    boris.send(into_bank(51, 701, RING, 1)).await;
    read_message(&mut boris, "SMT_CANNOT_STORE_GUILDWAREHOUSE", &[]).await;
    guild_bank(&mut boris).await;
    boris.send(into_bank(50, 700, ORE, 20)).await;
    let bank = guild_bank(&mut boris).await;
    assert_eq!((bank.Slots, bank.NumUsedSlots), (72, 1));
    let stored = &bank.Items[0];
    assert_eq!((stored.Id, stored.Amount, stored.Slot), (ORE as i32, 20, 0));
    let id = stored.DbId;

    // Boris may not take out what he stored; Alice takes a part, and both ask for the rest.
    boris.send(out_of_bank(0, id, 5)).await;
    read_message(&mut boris, "SMT_CANNOT_COLLECT_GUILDWAREHOUSE", &[]).await;
    guild_bank(&mut boris).await;
    alice.send(out_of_bank(0, id, 5)).await;
    assert_eq!(guild_bank(&mut alice).await.Items[0].Amount, 15);
    alice.send(out_of_bank(0, id, 15)).await;
    alice.send(out_of_bank(0, id, 15)).await;
    assert!(guild_bank(&mut alice).await.Items.is_empty());
    assert!(guild_bank(&mut alice).await.Items.is_empty());
    let held = |who| {
        let items = world
            .db
            .lock()
            .items(who, tera_database::Container::Inventory);
        let ore = items
            .unwrap()
            .into_iter()
            .filter(|item| item.template == ORE);
        ore.map(|item| item.amount).sum::<u32>()
    };
    assert_eq!((held(1), held(2)), (20, 10));

    // Money too.
    let purse = world.db.lock().money(2).unwrap();
    boris
        .send(C_PUT_WARE_ITEM {
            Container: 3,
            Money: 1_000,
            FromPocket: -1,
            FromSlot: -1,
            ItemId: u32::MAX,
            ..Default::default()
        })
        .await;
    assert_eq!(guild_bank(&mut boris).await.Money, 1_000);
    assert_eq!(world.db.lock().money(2).unwrap(), purse - 1_000);
    alice.send(C_GET_GUILD_WARE_HISTORY { Page: 1 }).await;
    let log = alice.receive_next::<S_GUILD_WARE_HISTORY>().await;
    let told: Vec<_> = log
        .Entries
        .iter()
        .map(|entry| (entry.Name.as_str(), entry.Action, entry.Amount, entry.Money))
        .collect();
    assert_eq!(
        told,
        [
            ("Boris", 4, 0, 1_000),
            ("Alice", 1, 15, 0),
            ("Alice", 1, 5, 0),
            ("Boris", 3, 20, 0)
        ]
    );

    // Whoever leaves has the window closed at the next request.
    send_empty(&mut boris, opcode::C_LEAVE_GUILD).await;
    boris.receive_next::<S_LEAVE_GUILD>().await;
    boris.send(look()).await;
    assert_eq!(guild_bank(&mut boris).await.Action, 1);
    world.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn the_log_tells_members_what_happened_and_strangers_nothing() {
    let world = GuildWorld::host(3).await;
    let (mut alice, mut boris) = world.wolves().await;
    let mut clara = world.clara().await;
    let ask = |page| C_GET_GUILD_HISTORY { Page: page };
    assert!(all::<S_GUILD_HISTORY>(&kit::ask(&mut clara, ask(1)).await).is_empty());

    world.db.lock().add_guild_rank(1, "Scout").unwrap().unwrap();
    send_empty(&mut boris, opcode::C_LEAVE_GUILD).await;
    boris.receive_next::<S_LEAVE_GUILD>().await;
    // The guild ends with its last member but the leader, and its log with it.
    assert!(all::<S_GUILD_HISTORY>(&kit::ask(&mut alice, ask(1)).await).is_empty());
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn log_lines_name_texts_of_the_client_with_their_values() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    let clock = world.db.lock().clock();
    clock.stop(1_798_000_000);
    let scout = world.db.lock().add_guild_rank(1, "Scout").unwrap().unwrap();
    let given = world.db.lock().set_guild_member_rank(1, 2, scout.1.id);
    given.unwrap().unwrap();
    let frames = kit::ask(&mut boris, C_GET_GUILD_HISTORY { Page: 1 }).await;
    let log: S_GUILD_HISTORY = all(&frames).pop().unwrap();
    assert_eq!((log.Page, log.Pages), (1, 1));
    let line = |name: &str, values: &str| {
        let id = tera_protocol::sysmsg::id(name).unwrap();
        format!("@guild:{id}{values}")
    };
    let entries: Vec<_> = log
        .Entries
        .iter()
        .map(|one| (one.Name.as_str(), one.Text.clone(), one.Kind))
        .collect();
    assert_eq!(
        entries,
        [
            (
                "Alice",
                line(
                    "SMT_GUILDLOG_CHANGE_GROUP",
                    "\x0bUserName\x0bBoris\x0bGroupName\x0bScout"
                ),
                32
            ),
            (
                "",
                line("SMT_GUILDLOG_CREATE_GROUP", "\x0bGroupName\x0bScout"),
                21
            ),
            (
                "",
                line("SMT_GUILDLOG_ADD_MEMBER", "\x0bUserName\x0bBoris"),
                11
            ),
            ("Alice", line("SMT_GUILDLOG_CREATE_GUILD", ""), 1),
        ]
    );
    assert_eq!(log.Entries[0].At, 1_798_000_000);
    // Made-up pages show the nearest one.
    for page in [i32::MIN, 0, 2, i32::MAX] {
        let frames = kit::ask(&mut alice, C_GET_GUILD_HISTORY { Page: page }).await;
        let log: S_GUILD_HISTORY = all(&frames).pop().unwrap();
        assert_eq!((log.Page, log.Entries.len()), (1, 4));
    }
    world.end(vec![alice, boris]).await;
}

/// Asks for the window with which a guild shares out funds.
fn incentive_window() -> C_REQUEST_CONTRACT {
    C_REQUEST_CONTRACT {
        Type: 84,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_guild_master_shares_out_funds_by_mail_once_a_week() {
    let world = GuildWorld::host(2).await;
    let (mut alice, mut boris) = world.wolves().await;
    let guild = world.db.lock().guild_of(1).unwrap().unwrap();
    // Without funds there is nothing to choose.
    let frames = kit::ask(&mut alice, incentive_window()).await;
    assert!(says(&frames, "SMT_GUILD_STORE_FAIL_GUILD_MONEY"));
    assert!(all::<S_REQUEST_CONTRACT>(&frames).is_empty());
    world.sql("UPDATE guilds SET funds = 1000");
    let frames = kit::ask(&mut boris, incentive_window()).await;
    assert!(says(&frames, "SMT_GUILD_STORE_FAIL_AUTHORITY"));
    assert!(all::<S_REQUEST_CONTRACT>(&frames).is_empty());

    let frames = kit::ask(&mut alice, incentive_window()).await;
    let window: S_REQUEST_CONTRACT = all(&frames).pop().unwrap();
    assert_eq!((window.Type, window.SenderName.as_str()), (84, "Alice"));
    let share = |guild: i32, rate: f32| C_REQUEST_GUILD_INCENTIVE {
        GuildId: guild,
        ContractId: window.Id,
        Rate: rate,
    };
    // Two accounts make a medium guild here: 20 to 40 percent.
    for (guild, rate, refusal) in [
        (guild, 0.1, "SMT_GUILD_INCENTIVE_FAIL_RATE"),
        (guild, 1.0, "SMT_GUILD_INCENTIVE_FAIL_RATE"),
        (guild, f32::NAN, "SMT_GUILD_INCENTIVE_FAIL_RATE"),
        (guild + 1, 0.2, "SMT_GUILD_INCENTIVE_FAIL"),
    ] {
        let frames = kit::ask(&mut alice, share(guild, rate)).await;
        assert!(says(&frames, refusal), "{rate}");
        assert_eq!(all::<S_CANCEL_CONTRACT>(&frames)[0].Id, window.Id);
    }
    // A member who makes up the request learns the same as at the button.
    let frames = kit::ask(&mut boris, share(guild, 0.2)).await;
    assert!(says(&frames, "SMT_GUILD_STORE_FAIL_AUTHORITY"));

    // Two requests at once pay once.
    alice.send(share(guild, 0.4)).await;
    let frames = kit::ask(&mut alice, share(guild, 0.4)).await;
    assert!(says(&frames, "SMT_GUILD_INCENTIVE_FAIL_COOLTIME"));
    for (client, told) in [(&mut alice, Some(frames)), (&mut boris, None)] {
        let frames = match told {
            Some(frames) => frames,
            None => client.frames_so_far().await,
        };
        assert!(says(&frames, "SMT_GUILD_INCENTIVE_SUCCESS"));
        let funds: Vec<S_GUILD_MONEY_INFO_CHANGED> = all(&frames);
        assert_eq!((funds.len(), funds[0].Funds), (1, 600));
        assert_eq!(all::<S_PARCEL_READ_RECV_STATUS>(&frames)[0].Unread, 1);
    }
    // 400 funds are 4,000,000 copper, 3,200,000 after the fee, in six parts.
    let part = 3_200_000 / 6;
    let mailed = |owner| {
        let sql = "SELECT SUM(money) FROM character_parcels WHERE character_id = ?1";
        let sql_db = rusqlite::Connection::open(world.temp.path().join("test.db")).unwrap();
        sql_db
            .query_row(sql, [owner], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!([mailed(1), mailed(2)], [5 * part, part]);
    let frames = kit::ask(&mut boris, C_GET_GUILD_HISTORY { Page: 1 }).await;
    let log: S_GUILD_HISTORY = all(&frames).pop().unwrap();
    assert_eq!(
        (log.Entries[0].Kind, log.Entries[0].Name.as_str()),
        (45, "Alice")
    );
    world.end(vec![alice, boris]).await;
}

const CONVERGENCE: u32 = 8_881_001;
const BATTLE_WILL: u32 = 8_881_002;

fn guild_skill(skill: u32) -> C_START_GUILD_SKILL {
    C_START_GUILD_SKILL {
        SkillId: action(skill),
        X: 16_260.0,
        Y: 1_253.0,
        Z: -4_410.0,
        ..Default::default()
    }
}

/// What `client` hears within a second: enough for whatever others have set off.
async fn later(client: &mut TestClient) -> Vec<Vec<u8>> {
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.frames_so_far().await
}

/// The wolves with their guild skills and these funds.
async fn skilled_wolves(connections: usize, funds: i64) -> (GuildWorld, TestClient, TestClient) {
    let world = GuildWorld::host(connections).await;
    let (alice, boris) = world.wolves().await;
    world.sql(&format!(
        "UPDATE guilds SET funds = {funds};
         INSERT INTO guild_perks SELECT id, {CONVERGENCE}, 5 FROM guilds;
         INSERT INTO guild_perks SELECT id, {BATTLE_WILL}, 5 FROM guilds;"
    ));
    (world, alice, boris)
}

#[tokio::test]
async fn a_guild_master_calls_the_members_and_they_may_come() {
    let (world, mut alice, mut boris) = skilled_wolves(2, 1_000).await;
    // Only the master, and only what there is.
    let frames = kit::ask(&mut boris, guild_skill(CONVERGENCE)).await;
    assert!(says(&frames, "SMT_GUILD_SKILL_FAIL_AUTHORITY"));
    assert_eq!(all::<S_CANNOT_START_SKILL>(&frames).len(), 1);
    for made_up in [0, 501, 8_885_001, u32::MAX >> 4] {
        let frames = kit::ask(&mut alice, guild_skill(made_up)).await;
        assert_eq!(all::<S_CANNOT_START_SKILL>(&frames).len(), 1);
        assert!(all::<S_GUILD_MONEY_INFO_CHANGED>(&frames).is_empty());
    }

    // Boris is on another map.
    console(&mut boris, "/@teleport 7031 22657 3464 5859").await;
    boris.receive_next::<S_LOAD_TOPO>().await;
    arrive(&mut boris).await;
    boris.frames_so_far().await;
    let frames = kit::ask(&mut alice, guild_skill(CONVERGENCE)).await;
    let cooldown: S_START_COOLTIME_SKILL = all(&frames).pop().unwrap();
    assert_eq!(
        (cooldown.SkillId, cooldown.Milliseconds),
        (action(CONVERGENCE), 3_600_000)
    );
    assert_eq!(all::<S_GUILD_MONEY_INFO_CHANGED>(&frames)[0].Funds, 520);
    assert!(all::<S_ASK_TELEPORT>(&frames).is_empty(), "not the caller");
    let frames = boris.frames_so_far().await;
    assert_eq!(all::<S_ASK_TELEPORT>(&frames)[0].Name, "Alice");
    boris.send(C_REPLY_TELEPORT { Accept: 1 }).await;
    let there = boris.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!((there.Zone, there.X), (5, 16_260.0));
    arrive(&mut boris).await;
    boris.frames_so_far().await;

    // It rests for an hour, whatever the funds.
    let frames = kit::ask(&mut alice, guild_skill(CONVERGENCE)).await;
    assert_eq!(all::<S_CANNOT_START_SKILL>(&frames).len(), 1);
    assert!(later(&mut boris).await.is_empty());
    assert_eq!(world.db.lock().guild_funds(1).unwrap().unwrap().1, 520);
    let frames = kit::ask(&mut alice, guild_skill(BATTLE_WILL)).await;
    assert!(says(&frames, "SMT_GUILD_SKILL_FAIL_NOCOIN"));
    world.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn nobody_is_called_into_or_out_of_a_dungeon() {
    let (world, mut alice, mut boris) = skilled_wolves(2, 5_000).await;
    // Boris says yes only once he is in a dungeon.
    kit::ask(&mut alice, guild_skill(CONVERGENCE)).await;
    assert_eq!(all::<S_ASK_TELEPORT>(&boris.frames_so_far().await).len(), 1);
    console(&mut boris, "/@teleport 9017 22984 -130320 12251").await;
    boris.receive_next::<S_LOAD_TOPO>().await;
    arrive(&mut boris).await;
    boris.frames_so_far().await;
    let frames = kit::ask(&mut boris, C_REPLY_TELEPORT { Accept: 1 }).await;
    assert!(all::<S_LOAD_TOPO>(&frames).is_empty());
    // The strength for all does not reach him there either.
    let frames = kit::ask(&mut alice, guild_skill(BATTLE_WILL)).await;
    assert_eq!(all::<S_GUILD_MONEY_INFO_CHANGED>(&frames)[0].Funds, 2_120);
    let begun = |frames: &[Vec<u8>]| -> Vec<(u32, u32)> {
        let begun: Vec<S_ABNORMALITY_BEGIN> = all(frames);
        begun
            .iter()
            .map(|one| (one.Id, one.Duration as u32))
            .collect()
    };
    assert_eq!(begun(&frames), [(15_200_006, 300_000)]);
    assert!(begun(&later(&mut boris).await).is_empty());

    // And from inside nobody calls.
    world.sql("DELETE FROM guild_perks; INSERT INTO guild_perks SELECT id, 8881001, 5 FROM guilds");
    drop(alice);
    let frames = kit::ask(&mut boris, guild_skill(CONVERGENCE)).await;
    assert!(says(&frames, "SMT_SUMMON_PARTY_INVALID_LOCATION"));
    world.end(vec![boris]).await;
}

#[tokio::test]
async fn nobody_is_called_out_of_a_duel() {
    let (world, mut alice, mut boris) = skilled_wolves(3, 5_000).await;
    let mut clara = world.clara().await;
    alice.frames_so_far().await;
    // The countdown runs, and nobody can strike yet.
    duels::agree(&mut clara, &mut boris).await;
    let frames = kit::ask(&mut alice, guild_skill(CONVERGENCE)).await;
    assert_eq!(all::<S_START_COOLTIME_SKILL>(&frames).len(), 1);
    assert!(all::<S_ASK_TELEPORT>(&later(&mut boris).await).is_empty());
    world.end(vec![alice, boris, clara]).await;
}

#[tokio::test]
async fn nobody_is_called_out_of_a_duel_between_groups() {
    let (world, mut alice, mut boris) = skilled_wolves(3, 5_000).await;
    let mut clara = world.clara().await;
    alice.frames_so_far().await;
    // Nobody in a party joins one.
    send_empty(&mut boris, opcode::C_LEAVE_PARTY).await;
    boris.frames_so_far().await;
    group_duels::agree(&mut clara, "Clara", &mut boris).await;
    let frames = kit::ask(&mut alice, guild_skill(CONVERGENCE)).await;
    assert_eq!(all::<S_START_COOLTIME_SKILL>(&frames).len(), 1);
    assert!(all::<S_ASK_TELEPORT>(&later(&mut boris).await).is_empty());
    world.end(vec![alice, boris, clara]).await;
}
