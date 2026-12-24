// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use tera_database::Container;

#[tokio::test]
async fn merchant_contact_binds_the_dialog_and_basket_to_the_selected_actor() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let catalog = rules(
        &temp,
        r#"{"Storefronts":[
        {"Name":"Central Shop","ZoneId":5,"Position":[16260,1253,-4410],"Radius":350,
         "Offers":[{"ItemId":500,"BuyPrice":10}]},
        {"Name":"Garden Shop","ZoneId":5,"Position":[16300,1253,-4410],"Radius":350,
         "Npc":{"HuntingZoneId":9,"TemplateId":90},
         "Offers":[{"ItemId":500,"BuyPrice":250}]}
    ]}"#,
    );
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let actor = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!((actor.HuntingZoneId, actor.TemplateId), (9, 90));
    client
        .send(C_NPC_CONTACT {
            GameId: actor.GameId + 1,
        })
        .await;
    ping(&mut client).await;
    let contact = C_NPC_CONTACT {
        GameId: actor.GameId,
    };
    client.send(contact.clone()).await;
    let dialog = client.receive::<S_DIALOG>().await;
    assert_eq!(dialog.GameId, actor.GameId);
    assert_eq!(dialog.Buttons[0].Text, "Open Shop");
    let choice = C_DIALOG {
        Id: dialog.Id,
        Index: dialog.Buttons[0].Index,
        ..Default::default()
    };
    move_to(&mut client, 17300.0).await;
    assert_eq!(client.receive::<S_DIALOG_CLOSE>().await.Id, dialog.Id);
    client.send(contact.clone()).await;
    client.send(choice.clone()).await;
    ping(&mut client).await;

    move_to(&mut client, 16260.0).await;
    client.send(contact).await;
    let fresh = client.receive::<S_DIALOG>().await;
    assert_ne!(fresh.Id, dialog.Id);
    client.send(choice.clone()).await;
    ping(&mut client).await;
    client
        .send(C_DIALOG {
            Id: fresh.Id,
            ..choice
        })
        .await;
    let contract = client.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.RecipientName, "Garden Shop");
    let sell_list = client.receive::<S_STORE_SELL_LIST>().await;
    assert_eq!(sell_list.ContractId, contract.Id);
    assert_eq!(sell_list.Tabs[0].Items[0].ItemId, 500);
    assert_eq!(sell_list.Tabs[0].Items[0].Price, 250);
    client.expect(opcode::S_STORE_BASKET).await;
    assert_eq!(client.receive::<S_DIALOG_CLOSE>().await.Id, fresh.Id);
    client
        .send(C_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(1),
            ContractId: contract.Id,
            ItemId: 500,
            Amount: 2,
        })
        .await;
    assert_eq!(client.receive::<S_STORE_BASKET>().await.Cost, 500);

    // "Unstuck" reloads the same zone inside the radius of both stores.
    let before = db.lock().money(1).unwrap();
    client.unstuck().await;
    client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let replacement = client.receive_next::<S_SPAWN_NPC>().await;
    assert_ne!(replacement.GameId, actor.GameId);
    client
        .send(C_STORE_COMMIT {
            GameId: player_game_id(1),
            ContractId: contract.Id,
        })
        .await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
    assert_eq!(db.lock().money(1).unwrap(), before);
    assert!(
        !db.lock()
            .items(1, Container::Inventory)
            .unwrap()
            .iter()
            .any(|item| item.template == 500)
    );

    // A fresh contract on the replacement actor must still work.
    client
        .send(C_NPC_CONTACT {
            GameId: replacement.GameId,
        })
        .await;
    let reopened = client.receive_next::<S_DIALOG>().await;
    assert_ne!(reopened.Id, fresh.Id);
    client
        .send(C_DIALOG {
            Id: reopened.Id,
            Index: reopened.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let current = client.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_ne!(current.Id, contract.Id);
    let sell_list = client.receive::<S_STORE_SELL_LIST>().await;
    assert_eq!(sell_list.ContractId, current.Id);
    assert!(client.receive::<S_STORE_BASKET>().await.BuyItems.is_empty());
    client.expect(opcode::S_DIALOG_CLOSE).await;
    client
        .send(C_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(1),
            ContractId: current.Id,
            ItemId: 500,
            Amount: 1,
        })
        .await;
    assert_eq!(client.receive::<S_STORE_BASKET>().await.Cost, 250);
    client
        .send(C_STORE_COMMIT {
            GameId: player_game_id(1),
            ContractId: current.Id,
        })
        .await;
    assert!(
        client
            .receive_next::<S_STORE_BASKET>()
            .await
            .BuyItems
            .is_empty()
    );
    assert_eq!(db.lock().money(1).unwrap(), before - 250);
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!(
        bag.iter().find(|item| item.template == 500).unwrap().amount,
        1
    );

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn configured_gathering_checks_attempt_ownership_and_restores_cooldown_on_reconnect() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let catalog = rules(
        &temp,
        r#"{"GatheringNodes":[{
        "Id":4,"TemplateId":90,"Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},
        "Reward":{"ItemId":500,"Amount":2},"PrepareMs":3000,"RespawnMs":60000
    }]}"#,
    );
    let (address, server) = host_test_world(db.clone(), catalog, Some(5), 4).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let owned = alice.receive::<S_SPAWN_COLLECTION>().await;
    let foreign = boris.receive::<S_SPAWN_COLLECTION>().await;
    assert_eq!(owned.TemplateId, 90);
    assert_ne!(owned.GameId, foreign.GameId);
    alice
        .send(C_COLLECTION_PICKSTART {
            GameId: foreign.GameId,
        })
        .await;
    ping(&mut alice).await;
    let start = C_COLLECTION_PICKSTART {
        GameId: owned.GameId,
    };
    alice.send(start.clone()).await;
    let started = alice.receive::<S_COLLECTION_PICKSTART>().await;
    assert_eq!((started.User, started.Duration), (player_game_id(1), 3000));
    // No gear changes meanwhile.
    alice
        .send(C_UNEQUIP_ITEM {
            ProfileSlot: 1,
            ..Default::default()
        })
        .await;
    assert_eq!(
        alice.receive::<S_SYSTEM_MESSAGE>().await.Message,
        tera_protocol::sysmsg::format("SMT_COLLECTION_CANT_THIS_ACTION", &[])
    );
    alice
        .send(C_COLLECTION_PICKEND {
            Type: 0,
            ..Default::default()
        })
        .await;
    assert_eq!(alice.receive::<S_COLLECTION_PICKEND>().await.Type, 1);
    alice.send(start.clone()).await;
    alice.expect(opcode::S_COLLECTION_PICKSTART).await;
    move_to(&mut alice, 16760.0).await;
    assert_eq!(alice.receive::<S_COLLECTION_PICKEND>().await.Type, 0);
    alice.send(start.clone()).await;
    ping(&mut alice).await;

    move_to(&mut alice, 16260.0).await;
    alice.send(start.clone()).await;
    alice.send(start.clone()).await;
    alice.expect(opcode::S_COLLECTION_PICKSTART).await;
    assert_eq!(alice.receive::<S_COLLECTION_PICKEND>().await.Type, 3);
    let despawn = alice.receive::<S_DESPAWN_COLLECTION>().await;
    assert_eq!(despawn.GameId, owned.GameId);
    assert!(despawn.Collected);
    assert_eq!(
        alice.receive::<S_PLAYER_CHANGE_EXP>().await.GainedTotalExp,
        196
    );
    let popup = alice.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (500, 2));
    alice.expect(opcode::S_INVEN_USERDATA).await;
    let item = alice.receive::<S_ITEMLIST>().await.Items.remove(0);
    assert_eq!((item.Id, item.Amount), (500, 2));
    alice.expect(opcode::S_ITEMLIST).await;
    alice.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let changed = alice.receive::<S_INVEN_CHANGEDSLOT>().await;
    assert_eq!(changed.Slots.len(), 1);
    assert_eq!(changed.Slots[0].Slot, 0);
    alice
        .write(frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap())
        .await;
    alice.expect(opcode::S_PREPARE_RETURN_TO_LOBBY).await;
    alice.expect(opcode::S_RETURN_TO_LOBBY).await;
    drop(alice);
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(start).await;
    // The node stays away, or its frame would come before the answer.
    ping(&mut alice).await;
    ping(&mut boris).await;
    drop(alice);
    companions::left_world(&db, "first", 1).await;
    // Most of the minute passes.
    let left = Duration::from_millis(500);
    let clock = db.lock().clock();
    let ready = clock.now_ms() + left.as_millis() as i64;
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE character_gathering SET ready_at = ?1 WHERE character_id = 1",
            [ready],
        )
        .unwrap();
    let mut alice = TestClient::connect(address, "first", 1).await;
    let respawn = alice.receive::<S_SPAWN_COLLECTION>().await;
    assert!(clock.now_ms() >= ready);
    assert_ne!(respawn.GameId, owned.GameId);
    drop(alice);
    drop(boris);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    assert_eq!(store.items(1, Container::Inventory).unwrap()[0].amount, 2);
    assert!(store.items(2, Container::Inventory).unwrap().is_empty());
}

#[tokio::test]
async fn channel_lists_and_private_channels_carry_chat() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;

    alice
        .send(C_LIST_CHANNEL {
            Zone: 5,
            ..Default::default()
        })
        .await;
    let list = alice.receive_next::<S_LIST_CHANNEL>().await;
    assert_eq!(list.Channels.len(), 1);
    assert_eq!((list.Channels[0].Channel, list.Channels[0].Density), (1, 0));
    alice
        .send(C_SELECT_CHANNEL {
            Zone: 5,
            Channel: 2,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_CANCEL_SELECT_CHANNEL>().await;

    alice
        .send(C_CREATE_PRIVATE_CHANNEL {
            Password: 1234,
            Name: "Raid".into(),
            Members: Vec::new(),
        })
        .await;
    let joined = alice.receive_next::<S_JOIN_PRIVATE_CHANNEL>().await;
    assert_eq!((joined.Index, joined.Name.as_str()), (0, "Raid"));
    boris
        .send(C_JOIN_PRIVATE_CHANNEL {
            Password: 1,
            Name: "raid".into(),
        })
        .await;
    told(&mut boris, "SMT_CHAT_CANT_COMMAND_IS_PASSWORD_FAIL").await;
    boris
        .send(C_JOIN_PRIVATE_CHANNEL {
            Password: 1234,
            Name: "raid".into(),
        })
        .await;
    assert_eq!(
        boris
            .receive_next::<S_JOIN_PRIVATE_CHANNEL>()
            .await
            .ChannelId,
        joined.ChannelId
    );
    let notice = alice.receive_next::<S_PRIVATE_CHANNEL_NOTICE>().await;
    assert_eq!(notice.Name, "Boris");
    boris
        .send(C_CHAT {
            Message: "hello raid".into(),
            Channel: 11,
        })
        .await;
    let heard = alice.receive_next::<S_CHAT>().await;
    assert_eq!((heard.Channel, heard.Message.as_str()), (11, "hello raid"));
    boris.send(C_LEAVE_PRIVATE_CHANNEL { Index: 0 }).await;
    assert_eq!(
        boris
            .receive_next::<S_LEAVE_PRIVATE_CHANNEL>()
            .await
            .ChannelId,
        joined.ChannelId
    );
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn placed_signs_show_to_the_space_and_only_their_owner_removes_them() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice
        .send(C_SPAWN_BUILD_OBJECT {
            Message: "Raid at noon".into(),
            ItemId: 1,
            Heading: 0,
        })
        .await;
    let sign = boris.receive_next::<S_SPAWN_BUILD_OBJECT>().await;
    assert_eq!(
        (sign.OwnerName.as_str(), sign.Message.as_str()),
        ("Alice", "Raid at noon")
    );
    alice.receive_next::<S_SPAWN_BUILD_OBJECT>().await;
    // Another player cannot take the sign down.
    boris
        .send(C_DESPAWN_BUILD_OBJECT {
            GameId: sign.GameId,
        })
        .await;
    alice
        .send(C_DESPAWN_BUILD_OBJECT {
            GameId: sign.GameId,
        })
        .await;
    assert_eq!(
        boris.receive_next::<S_DESPAWN_BUILD_OBJECT>().await.GameId,
        sign.GameId
    );
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn climbing_starts_relays_positions_and_ends_for_the_space() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.send(C_START_CLIMBING {}).await;
    assert!(alice.receive_next::<S_START_CLIMBING>().await.IsClimbing);
    assert!(boris.receive_next::<S_START_CLIMBING>().await.IsClimbing);
    alice
        .send(C_BROADCAST_CLIMBING {
            X: 16260.0,
            Y: 1253.0,
            Z: -4300.0,
        })
        .await;
    assert_eq!(
        boris.receive_next::<S_BROADCAST_CLIMBING>().await.Z,
        -4300.0
    );
    alice
        .send(C_END_CLIMBING {
            X: 16260.0,
            Y: 1260.0,
            Z: -4250.0,
            Heading: 0,
        })
        .await;
    let ended = boris.receive_next::<S_START_CLIMBING>().await;
    assert!(!ended.IsClimbing);
    assert_eq!(ended.Z, -4250.0);
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn name_cards_answer_and_aims_reach_the_space() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice
        .send(C_ASK_INTERACTIVE {
            Name: "boris".into(),
            Type: 1,
            ServerId: 2800,
        })
        .await;
    let card = alice.receive_next::<S_ANSWER_INTERACTIVE>().await;
    assert_eq!((card.Name.as_str(), card.PlayerId), ("Boris", 2));
    assert!(!card.HasParty);
    alice
        .send(C_USER_AIM {
            Yaw: 100,
            Pitch: 5,
            ..Default::default()
        })
        .await;
    let aim = boris.receive_next::<S_USER_AIM>().await;
    assert_eq!((aim.Yaw, aim.Pitch), (100, 5));
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

/// The client offers an invitation to whoever has no party or guild by this answer.
#[tokio::test]
async fn the_menu_over_a_name_offers_only_what_works() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    let clara = C_CREATE_USER {
        Name: "Clara".into(),
        ..Default::default()
    };
    assert!(db.lock().create("third", &clara).unwrap());
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "UPDATE characters SET zone_id=7001,x=0,y=0,z=0 WHERE id=2;
             UPDATE characters SET level=40,race=1,gender=1,class=4 WHERE id=3;",
        )
        .unwrap();
    let (address, server) = host_test_world(db, Arc::default(), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let by_id = |id: u32, kind: i32| C_ASK_INTERACTIVE_BY_DBID {
        Type: kind,
        PlayerId: id,
        ServerId: 2800,
    };
    let by_name = |name: &str| C_ASK_INTERACTIVE {
        Name: name.into(),
        Type: 1,
        ServerId: 2800,
    };
    let shown = |card: &S_ANSWER_INTERACTIVE| {
        let invitations = (!card.HasParty, !card.HasGuild);
        (card.Name.clone(), card.PlayerId, card.Type, invitations)
    };

    // By number only of players the client knows: nothing about Boris, and nothing about Clara.
    alice.send(by_id(2, 1)).await;
    alice.send(by_id(3, 1)).await;
    let frames = alice.frames_so_far().await;
    let answered = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == S_ANSWER_INTERACTIVE::OPCODE;
    assert_eq!(frames.iter().filter(answered).count(), 0);
    // Boris is heard. Far away, but there: both invitations work.
    boris
        .send(C_CHAT {
            Channel: 27,
            Message: "<FONT>hello</FONT>".into(),
        })
        .await;
    alice.receive_next::<S_CHAT>().await;
    alice.send(by_id(2, 1)).await;
    let card = alice.receive_next::<S_ANSWER_INTERACTIVE>().await;
    assert_eq!(shown(&card), ("Boris".into(), 2, 1, (true, true)));
    assert_eq!(card.ServerId, 2800);
    // A member of a party, from the party window.
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(by_id(2, 2)).await;
    let card = alice.receive_next::<S_ANSWER_INTERACTIVE>().await;
    assert_eq!(shown(&card), ("Boris".into(), 2, 2, (false, true)));
    // Nobody has this number and this name, so the next answer is about Clara, who is offline and
    // whom Alice blocks.
    alice
        .send(C_BLOCK_USER {
            Name: "Clara".into(),
            ServerId: 2800,
        })
        .await;
    alice.receive_next::<S_ADD_BLOCKED_USER>().await;
    alice.send(by_id(u32::MAX, 1)).await;
    alice.send(by_name("Nobody")).await;
    alice.send(by_id(3, 1)).await;
    alice.send(by_name("clara")).await;
    for _ in 0..2 {
        let card = alice.receive_next::<S_ANSWER_INTERACTIVE>().await;
        assert_eq!(shown(&card), ("Clara".into(), 3, 1, (false, false)));
        assert_eq!((card.Level, card.TemplateId), (40, 10_405));
    }
    // A flood is answered only in part.
    for _ in 0..200 {
        alice.send(by_id(3, 1)).await;
    }
    let frames = alice.frames_so_far().await;
    let answers = frames.iter().filter(answered).count();
    assert!((1..20).contains(&answers), "{answers}");
    // Tooltips have a limit of their own.
    alice.send(C_REQUEST_NONDB_ITEM_INFO::default()).await;
    alice.receive_next::<S_REPLY_NONDB_ITEM_INFO>().await;
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn party_looting_positions_leader_changes_and_bans_reach_the_members() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;

    alice
        .send(C_PARTY_LOOTING_METHOD {
            MethodLoot: 1,
            ..Default::default()
        })
        .await;
    agree_on_rule(&mut boris).await;
    assert_eq!(
        boris
            .receive_next::<S_PARTY_LOOTING_METHOD>()
            .await
            .MethodLoot,
        1
    );

    move_to(&mut boris, 16_300.0).await;
    let position = alice
        .receive_next::<S_PARTY_MEMBER_INTERVAL_POS_UPDATE>()
        .await;
    assert_eq!((position.PlayerId, position.X), (2, 16_300.0));

    alice
        .send(C_CHANGE_PARTY_MANAGER {
            PlayerId: 2,
            ..Default::default()
        })
        .await;
    assert_eq!(
        alice.receive_next::<S_CHANGE_PARTY_MANAGER>().await.Name,
        "Boris"
    );

    // The GM party summon asks the other members to teleport to the leader.
    boris
        .send(C_CHAT {
            Message: "/@summonParty".into(),
            Channel: 0,
        })
        .await;
    assert_eq!(alice.receive_next::<S_ASK_TELEPORT>().await.Name, "Boris");
    alice.send(C_REPLY_TELEPORT { Accept: 0 }).await;

    boris
        .send(C_BAN_PARTY_MEMBER {
            PlayerId: 1,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_BAN_PARTY>().await;
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn a_listing_is_announced_and_pings_reach_the_party() {
    let db = test_store(Path::new(":memory:"));
    let clara = C_CREATE_USER {
        Name: "Clara".into(),
        ..Default::default()
    };
    assert!(db.lock().create("third", &clara).unwrap());
    let (address, server) = host_test_world(db, Arc::default(), None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let mut clara = TestClient::connect(address, "third", 3).await;
    let count = |frames: &[Vec<u8>], wanted: u16| {
        let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
        codes.filter(|&code| code == wanted).count()
    };
    let ping = C_SHARE_USER_PING {
        Place: "1@2@16260.0,1253.0,-4410.0".into(),
        Unk: 0,
        Kind: 156,
    };
    // Nothing is listed, and nobody is there to see a ping.
    alice.send(C_REQUEST_PARTY_MATCH_LINK {}).await;
    assert_eq!(
        alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        message_id("SMT_PARTY_MATCHING_CANT_PR_NO_INFORMATION")
    );
    alice.send(ping.clone()).await;
    let frames = alice.frames_so_far().await;
    assert_eq!(count(&frames, S_SHARE_USER_PING::OPCODE), 0);

    form_party(&mut alice, &mut boris, "Boris").await;
    alice
        .send(C_REGISTER_PARTY_INFO {
            Message: "Bastion of Lok run".into(),
            IsRaid: 0,
        })
        .await;
    // Any member announces it, once in a while.
    for _ in 0..3 {
        boris.send(C_REQUEST_PARTY_MATCH_LINK {}).await;
    }
    boris.frames_so_far().await;
    alice.send(C_REQUEST_PARTY_MATCH_LINK {}).await;
    alice.frames_so_far().await;
    let link = clara.receive_next::<S_PARTY_MATCH_LINK>().await;
    assert_eq!((link.Name.as_str(), link.PlayerId), ("Alice", 1));
    assert_eq!(
        (link.Message.as_str(), link.Raid),
        ("Bastion of Lok run", false)
    );
    let frames = clara.frames_so_far().await;
    assert_eq!(count(&frames, S_PARTY_MATCH_LINK::OPCODE), 0);

    boris.send(ping.clone()).await;
    let seen = alice.receive_next::<S_SHARE_USER_PING>().await;
    assert_eq!((seen.Place, seen.PlayerId, seen.Kind), (ping.Place, 2, 156));
    boris.frames_so_far().await;
    let frames = clara.frames_so_far().await;
    assert_eq!(count(&frames, S_SHARE_USER_PING::OPCODE), 0);

    // The command applies by the name of any member; the leader is asked.
    for (name, answer) in [
        ("Nobody", message_id("SMT_GENERAL_NOT_IN_THE_WORLD")),
        (
            "Boris",
            tera_protocol::sysmsg::format("SMT_PARTYBOARD_APPLY", &[("UserName", "Alice")]),
        ),
    ] {
        clara
            .send(C_REQUEST_CONTRACT {
                Name: name.into(),
                Type: 5,
                ..Default::default()
            })
            .await;
        assert_eq!(
            clara.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
            answer
        );
    }
    let application = alice.receive_next::<S_OTHER_USER_APPLY_PARTY>().await;
    assert_eq!(
        (application.Name.as_str(), application.PlayerId),
        ("Clara", 3)
    );
    drop((alice, boris, clara));
    server.await.unwrap();
}

/// Whom a leader blocks does not reach them, nobody asks them over and over, and a listing goes on
/// with the party when its leader changes.
#[tokio::test]
async fn applications_respect_blocks_and_a_listing_outlives_its_leader() {
    let db = test_store(Path::new(":memory:"));
    let clara = C_CREATE_USER {
        Name: "Clara".into(),
        ..Default::default()
    };
    assert!(db.lock().create("third", &clara).unwrap());
    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let mut clara = TestClient::connect(address, "third", 3).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    alice
        .send(C_REGISTER_PARTY_INFO {
            Message: "<b>Bastion</b>\nrun\u{202E}".into(),
            IsRaid: 0,
        })
        .await;
    let mine = alice.receive_next::<S_MY_PARTY_MATCH_INFO>().await;
    assert_eq!(mine.Message, "bBastion/b run");
    alice.send(C_REQUEST_PARTY_MATCH_LINK {}).await;
    clara.receive_next::<S_PARTY_MATCH_LINK>().await;

    // Boris leads now. The listing is still the one Alice posted.
    alice
        .send(C_CHANGE_PARTY_MANAGER {
            ServerId: 2800,
            PlayerId: 2,
        })
        .await;
    boris.frames_so_far().await;
    alice.frames_so_far().await;
    db.lock().block_user(2, "Clara").unwrap();
    let command = C_REQUEST_CONTRACT {
        Name: "Boris".into(),
        Type: 5,
        ..Default::default()
    };
    let button = C_APPLY_PARTY {
        PlayerId: 1,
        ServerId: 2800,
    };
    for by_command in [true, false] {
        if by_command {
            clara.send(command.clone()).await;
        } else {
            clara.send(button.clone()).await;
        }
        let refused = clara.receive_next::<S_SYSTEM_MESSAGE>().await;
        assert_eq!(refused.Message, message_id("SMT_FRIEND_BLOCKED_USER"));
    }
    let block = db.lock().blocked_users(2).unwrap()[0].id;
    db.lock().unblock_user(2, block).unwrap();
    for _ in 0..10 {
        clara.send(command.clone()).await;
        clara.send(button.clone()).await;
    }
    clara.frames_so_far().await;
    let count = |frames: &[Vec<u8>], wanted: u16| {
        let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
        codes.filter(|&code| code == wanted).count()
    };
    let asked = boris.frames_so_far().await;
    assert_eq!(count(&asked, S_OTHER_USER_APPLY_PARTY::OPCODE), 1);

    // The pause belongs to the party, whoever leads it, and ends.
    boris.send(C_REQUEST_PARTY_MATCH_LINK {}).await;
    boris.frames_so_far().await;
    let frames = clara.frames_so_far().await;
    assert_eq!(count(&frames, S_PARTY_MATCH_LINK::OPCODE), 0);
    tokio::time::sleep(Duration::from_millis(10_100)).await;
    boris.send(C_REQUEST_PARTY_MATCH_LINK {}).await;
    let link = clara.receive_next::<S_PARTY_MATCH_LINK>().await;
    assert_eq!((link.Name.as_str(), link.PlayerId), ("Boris", 2));
    assert_eq!(link.Message, "bBastion/b run");
    drop((alice, boris, clara));
    server.await.unwrap();
}

#[tokio::test]
async fn party_board_lists_searches_and_carries_applications() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;

    alice
        .send(C_REGISTER_PARTY_INFO {
            Message: "  ".into(),
            IsRaid: 0,
        })
        .await;
    assert_eq!(
        alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        message_id("SMT_PARTYBOARD_FAIL_CHANGE_TITLE")
    );
    alice
        .send(C_REGISTER_PARTY_INFO {
            Message: "Bastion of Lok run".into(),
            IsRaid: 0,
        })
        .await;
    assert_eq!(
        alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        message_id("SMT_PARTYBOARD_RECORDED_YOUR_LIST")
    );
    let mine = alice.receive_next::<S_MY_PARTY_MATCH_INFO>().await;
    assert_eq!(
        (mine.Registered, mine.Message.as_str()),
        (1, "Bastion of Lok run")
    );

    // Boris searches by goal; a goal that matches nothing returns an empty page.
    boris
        .send(C_REQUEST_PARTY_MATCH_INFO {
            Purpose: "bastion".into(),
            MinLevel: 1,
            MaxLevel: 70,
            ..Default::default()
        })
        .await;
    let page = boris.receive_next::<S_SHOW_PARTY_MATCH_INFO>().await;
    assert_eq!((page.PageCurrent, page.PageCount), (0, 0));
    assert_eq!(page.Listings.len(), 1);
    let listing = &page.Listings[0];
    assert_eq!(
        (
            listing.LeaderName.as_str(),
            listing.LeaderPlayerId,
            listing.PlayerCount
        ),
        ("Alice", 1, 1)
    );
    boris
        .send(C_REQUEST_PARTY_MATCH_INFO {
            Purpose: "velik".into(),
            ..Default::default()
        })
        .await;
    assert!(
        boris
            .receive_next::<S_SHOW_PARTY_MATCH_INFO>()
            .await
            .Listings
            .is_empty()
    );
    boris
        .send(C_REQUEST_PARTY_INFO {
            PlayerId: 1,
            ..Default::default()
        })
        .await;
    let members = boris.receive_next::<S_PARTY_MEMBER_INFO>().await;
    assert_eq!(members.Members.len(), 1);
    assert!(members.Members[0].Leader);

    // Boris applies; Alice sees the application and turns it down.
    boris
        .send(C_APPLY_PARTY {
            PlayerId: 1,
            ..Default::default()
        })
        .await;
    assert_eq!(
        boris.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        format!(
            "{}\x0bUserName\x0bAlice",
            message_id("SMT_PARTYBOARD_APPLY")
        )
    );
    let application = alice.receive_next::<S_OTHER_USER_APPLY_PARTY>().await;
    assert_eq!(
        (application.Name.as_str(), application.PlayerId),
        ("Boris", 2)
    );
    alice
        .send(C_PARTY_APPLICATION_DENIED {
            PlayerId: 2,
            ..Default::default()
        })
        .await;
    assert_eq!(
        boris.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        format!(
            "{}\x0bUserName\x0bAlice",
            message_id("SMT_PARTYBOARD_CANT_APPLY_OPPONENT_IS_REFUSE")
        )
    );

    // An application lapses after 20 seconds: a later no is heard by nobody, and until then the
    // same leader cannot be asked again.
    let apply = || C_APPLY_PARTY {
        PlayerId: 1,
        ..Default::default()
    };
    let deny = || C_PARTY_APPLICATION_DENIED {
        PlayerId: 2,
        ..Default::default()
    };
    let refused = "SMT_PARTYBOARD_CANT_APPLY_OPPONENT_IS_REFUSE";
    assert!(says(
        &kit::ask(&mut boris, apply()).await,
        "SMT_PARTY_WAITING_UI_MESSAGE"
    ));
    for (waits, heard) in [(19, true), (21, false)] {
        tokio::time::sleep(Duration::from_secs(21)).await;
        assert!(says(
            &kit::ask(&mut boris, apply()).await,
            "SMT_PARTYBOARD_APPLY"
        ));
        tokio::time::sleep(Duration::from_secs(waits)).await;
        alice.send(deny()).await;
        ping_through(&mut alice).await;
        assert_eq!(
            says(&boris.frames_so_far().await, refused),
            heard,
            "{waits}"
        );
    }

    // Joining Alice's party takes Boris's own listing down and grows hers.
    boris
        .send(C_REGISTER_PARTY_INFO {
            Message: "Looking for anything".into(),
            IsRaid: 0,
        })
        .await;
    boris.receive_next::<S_MY_PARTY_MATCH_INFO>().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    boris.send(C_REQUEST_PARTY_MATCH_INFO::default()).await;
    let page = boris.receive_next::<S_SHOW_PARTY_MATCH_INFO>().await;
    assert_eq!(page.Listings.len(), 1);
    assert_eq!(
        (
            page.Listings[0].LeaderPlayerId,
            page.Listings[0].PlayerCount
        ),
        (1, 2)
    );
    // Only the leader posts for a party.
    boris
        .send(C_REGISTER_PARTY_INFO {
            Message: "Again".into(),
            IsRaid: 0,
        })
        .await;
    assert_eq!(
        boris.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        message_id("SMT_PARTYBOARD_CANT_ORDER_YOUR_SOLO")
    );

    alice.send(C_UNREGISTER_PARTY_INFO::default()).await;
    assert_eq!(
        alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        message_id("SMT_PARTYBOARD_DELETE_YOUR_LIST")
    );
    assert_eq!(
        alice
            .receive_next::<S_MY_PARTY_MATCH_INFO>()
            .await
            .Registered,
        0
    );
    boris
        .send(C_REQUEST_PARTY_MATCH_INFO_PAGE {
            Page: 3,
            ..Default::default()
        })
        .await;
    let page = boris.receive_next::<S_SHOW_PARTY_MATCH_INFO>().await;
    assert!(page.Listings.is_empty());
    assert_eq!(page.PageCurrent, 0);
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn party_dice_rolls_give_a_rare_drop_to_the_highest_roll() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{},"rare_grades":{"5000":3},
            "unidentified":{"5000":3},"option_pools":{"5000":[1]},"identified_drops":[5000]}"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("passivity_pools.json"),
        r#"[{"Id":1,"Passivities":[11,12]}]"#,
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    alice
        .send(C_PARTY_LOOTING_METHOD {
            MethodLoot: 1,
            RareGrade: 2,
            MethodRare: 1,
            ..Default::default()
        })
        .await;
    agree_on_rule(&mut boris).await;
    boris.receive_next::<S_PARTY_LOOTING_METHOD>().await;
    // From a merchant or a box it comes unidentified.
    let about = C_REQUEST_NONDB_ITEM_INFO {
        ItemId: 5000,
        ..Default::default()
    };
    boris.send(about.clone()).await;
    let told = boris.receive_next::<S_REPLY_NONDB_ITEM_INFO>().await;
    assert_eq!(told.Enigma, 3);

    alice
        .send(C_CHAT {
            Message: "/@dropitem 5000 1".into(),
            Channel: 0,
        })
        .await;
    let dropped = alice.receive_next::<S_SPAWN_DROPITEM>().await;
    alice
        .send(C_TRY_LOOT_DROPITEM {
            GameId: dropped.GameId,
        })
        .await;
    let ask = alice.receive_next::<S_ASK_BIDDING_RARE_ITEM>().await;
    assert_eq!((ask.Item, ask.Method, ask.CanBid), (5000, 1, 1));
    assert_eq!(ask.Duration, 60);
    assert_eq!(
        boris.receive_next::<S_ASK_BIDDING_RARE_ITEM>().await.Index,
        ask.Index
    );
    // As a drop it does not, and the party rolls for a drop.
    boris.send(about).await;
    let told = boris.receive_next::<S_REPLY_NONDB_ITEM_INFO>().await;
    assert_eq!(told.Enigma, 0);

    alice
        .send(C_TRY_ITEM_BIDDING {
            Index: ask.Index as u32,
            Bid: 1,
            Gold: 0,
        })
        .await;
    let thrown = boris.receive_next::<S_RESULT_BIDDING_DICE_THROW>().await;
    assert_eq!(thrown.PlayerId, 1);
    assert!((1..=100).contains(&thrown.Roll));
    boris
        .send(C_TRY_ITEM_BIDDING {
            Index: ask.Index as u32,
            Bid: 0,
            Gold: 0,
        })
        .await;
    assert_eq!(
        boris
            .receive_next::<S_RESULT_ITEM_BIDDING>()
            .await
            .WinnerPlayerId,
        1
    );
    // The winner's session takes the drop into the bag; the result and the loot popup travel
    // separately, so either may come first.
    let (mut winner, mut looted) = (None, None);
    while winner.is_none() || looted.is_none() {
        let frame = alice.read().await;
        let code = field_u16(&frame, 2).unwrap();
        if code == S_RESULT_ITEM_BIDDING::OPCODE {
            winner = Some(
                S_RESULT_ITEM_BIDDING::decode(&frame)
                    .unwrap()
                    .WinnerPlayerId,
            );
        } else if code == S_SYSTEM_MESSAGE_LOOT_ITEM::OPCODE {
            looted = Some(S_SYSTEM_MESSAGE_LOOT_ITEM::decode(&frame).unwrap().Item);
        }
    }
    assert_eq!((winner, looted), (Some(1), Some(5000)));

    // `/roll` reaches the party.
    boris
        .send(C_REQUEST_DICE_THROW {
            Channel: 1,
            MinRoll: 1,
            MaxRoll: 100,
        })
        .await;
    let rolled = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert!(
        rolled.starts_with(&format!(
            "{}\x0bUserName\x0bBoris",
            message_id("SMT_CHAT_DICE_THROW")
        )),
        "{rolled:?}"
    );
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn inspecting_a_player_shows_their_gear_to_the_viewer_only() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount,enchant)
             VALUES (2,10001,14,1,1,7);",
        )
        .unwrap();
    let (address, server) = host_test_world(db, Arc::default(), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    let by_name = C_REQUEST_USER_PAPERDOLL_INFO {
        Name: "boris".into(),
        ServerId: 0,
        Zoom: true,
    };
    let by_id = C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID {
        GameId: player_game_id(2),
        Zoom: false,
    };
    // The same requests with the client's send counter and checksum after the header.
    let counted = |frame: Vec<u8>, name: bool| {
        let mut long = frame[..4].to_vec();
        long.extend([9, 0, 0, 0, 1, 2, 3, 4]);
        long.extend(&frame[4..]);
        let length = long.len() as u16;
        long[..2].copy_from_slice(&length.to_le_bytes());
        if name {
            long[12] += 8;
        }
        long
    };
    let requests = [
        (by_name.encode().unwrap(), true),
        (counted(by_name.encode().unwrap(), true), true),
        (by_id.encode().unwrap(), false),
        (counted(by_id.encode().unwrap(), false), false),
    ];
    for (request, zoom) in requests {
        alice.write(request).await;
        let info = alice.receive_next::<S_USER_PAPERDOLL_INFO>().await;
        assert_eq!((info.Name.as_str(), info.PlayerId), ("Boris", 2));
        assert_eq!((info.GameId, info.Zoom), (player_game_id(2), zoom));
        assert_eq!(info.Weapon, 10001);
        let weapon = &info.Items[0];
        assert_eq!((weapon.Id, weapon.Slot, weapon.Enchant), (10001, 1, 7));
        assert!(info.AttackMax > 0 && info.RunSpeed > 0);
    }
    alice
        .send(C_REQUEST_USER_PAPERDOLL_INFO {
            Name: "Nobody".into(),
            ..by_name
        })
        .await;
    let missing = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(
        missing.Message,
        tera_protocol::sysmsg::format("SMT_PAPERDOLL_CANNOT_FIND_TARGET", &[])
    );
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

/// The only weed of its set in the south grows on its only place.
#[tokio::test]
async fn a_weed_for_everybody_is_gathered_and_picked_up() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let place = [-32_265.0f32, 56_054.0, 640.0];
    let [x, y, z] = place;
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "UPDATE characters SET zone_id=7002,x={x}+30,y={y},z={z},heading=0;"
        ))
        .unwrap();
    let catalog = rules(&temp, "{}");
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let points = &alice.production;
    assert_eq!((points.Kind, points.Most, points.Points), (1, 4_000, 1_500));
    let mut seen = Vec::new();
    for client in [&mut alice, &mut boris] {
        loop {
            let node = client.receive_next::<S_SPAWN_COLLECTION>().await;
            if [node.X, node.Y, node.Z] == place {
                seen.push(node);
                break;
            }
        }
    }
    let weed = seen[0].clone();
    assert!(weed.TemplateId == 1 && weed == seen[1]);

    let start = C_COLLECTION_PICKSTART {
        GameId: weed.GameId,
    };
    alice.send(start.clone()).await;
    let started = alice.receive_next::<S_COLLECTION_PICKSTART>().await;
    assert_eq!(
        (started.User, started.Duration),
        (player_game_id(1), 15_000)
    );
    assert_eq!(
        boris.receive_next::<S_COLLECTION_PICKSTART>().await,
        started
    );
    boris.send(start).await;
    assert_eq!(
        boris.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        tera_protocol::sysmsg::format("SMT_COLLECTION_OTHER_PARTY_OCCUPIED", &[])
    );

    let end = alice.receive_next::<S_COLLECTION_PICKEND>().await;
    assert_eq!((end.Collection, end.Type), (weed.GameId, 3));
    let points = alice.receive_next::<S_FATIGABILITY_POINT>().await;
    assert_eq!(points.Points, 1_490);
    let gone = boris.receive_next::<S_DESPAWN_COLLECTION>().await;
    assert_eq!((gone.GameId, gone.Collected), (weed.GameId, true));
    // Harmony Grass comes with every weed.
    let grass = loop {
        let drop = alice.receive_next::<S_SPAWN_DROPITEM>().await;
        if drop.Item == 206_800 {
            break drop;
        }
    };
    alice
        .send(C_TRY_LOOT_DROPITEM {
            GameId: grass.GameId,
        })
        .await;
    loop {
        let popup = alice.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
        if popup.Item == 206_800 {
            assert_eq!(popup.Amount, grass.Amount);
            break;
        }
    }
    let bag = db
        .lock()
        .items(1, tera_database::Container::Inventory)
        .unwrap();
    let held = bag.iter().find(|item| item.template == 206_800).unwrap();
    assert_eq!(held.amount as i32, grass.Amount);
    drop((alice, boris));
    server.await.unwrap();
}
