// SPDX-License-Identifier: AGPL-3.0-only
//! Deleting characters in the lobby, and taking it back.
use super::*;

async fn list(client: &mut TestClient) -> S_GET_USER_LIST {
    send_empty(client, opcode::C_GET_USER_LIST).await;
    client.receive_next().await
}

async fn delete(client: &mut TestClient, id: i32) -> bool {
    let request = frame(opcode::C_DELETE_USER, &id.to_le_bytes()).unwrap();
    client.write(request).await;
    loop {
        let answer = client.read().await;
        if field_u16(&answer, 2).unwrap() == opcode::S_DELETE_USER {
            return answer[4] != 0;
        }
    }
}

async fn keep(client: &mut TestClient, id: i32) -> bool {
    client.send(C_CANCEL_DELETE_USER { CharacterId: id }).await;
    client.receive_next::<S_CANCEL_DELETE_USER>().await.Success
}

async fn can_create(client: &mut TestClient) -> bool {
    send_empty(client, opcode::C_CAN_CREATE_USER).await;
    client.expect(opcode::S_CAN_CREATE_USER).await[4] != 0
}

#[tokio::test]
async fn a_character_from_level_40_on_can_be_taken_back_for_a_day() {
    let world = Setup::new()
        .sql("UPDATE characters SET level=40 WHERE id=1; UPDATE characters SET level=39 WHERE id=2")
        .host(3)
        .await;
    let mut first = TestClient::login(world.address, "first").await;
    let known = list(&mut first).await;
    assert_eq!(
        (known.DeletionLevel, known.ExpireHour1, known.ExpireHour2),
        (40, 0, 24)
    );
    assert!(!known.Characters[0].Deleting);
    // Nobody deletes or keeps the character of somebody else, nor one that is not deleted.
    assert!(!delete(&mut first, 2).await && !keep(&mut first, 2).await);
    assert!(!keep(&mut first, 1).await);

    assert!(delete(&mut first, 1).await);
    tokio::time::sleep(Duration::from_secs(600)).await;
    let waiting = &list(&mut first).await.Characters[0];
    assert!(waiting.Deleting);
    assert!(
        (85_000..=85_800).contains(&waiting.DeletionLeft),
        "{}",
        waiting.DeletionLeft
    );
    // Asked twice, the time does not start again; and it cannot play.
    assert!(delete(&mut first, 1).await);
    let again = list(&mut first).await.Characters[0].DeletionLeft;
    assert!(again <= waiting.DeletionLeft);
    let select = frame(opcode::C_SELECT_USER, &[1, 0, 0, 0, 0]).unwrap();
    first.write(select).await;
    assert!(list(&mut first).await.Characters[0].Deleting);

    let mut second = TestClient::login(world.address, "second").await;
    assert!(!keep(&mut second, 1).await);
    assert!(keep(&mut first, 1).await);
    assert!(!list(&mut first).await.Characters[0].Deleting);
    assert!(world.db.lock().deletion(1).unwrap().is_none());

    // The second time nobody takes it back.
    assert!(delete(&mut first, 1).await);
    // The day is over.
    let over = "UPDATE character_deletions SET ends_at=ends_at-86400";
    world.sql.execute_batch(over).unwrap();
    assert!(!keep(&mut first, 1).await);
    assert!(list(&mut first).await.Characters.is_empty());

    // Below level 40 it is gone at once.
    assert!(delete(&mut second, 2).await);
    assert!(list(&mut second).await.Characters.is_empty());
    drop((first, second));
    let mut last = TestClient::login(world.address, "first").await;
    assert!(can_create(&mut last).await);
    drop(last);
    world.end().await;
}

#[tokio::test]
async fn a_place_that_is_taken_and_goods_at_the_broker_stand_in_the_way() {
    let world = Setup::new().level(60).host(1).await;
    for number in 0..7 {
        let more = C_CREATE_USER {
            Name: format!("Twin{number}"),
            ..Default::default()
        };
        assert!(world.db.lock().create("first", &more).unwrap());
    }
    let mut first = TestClient::login(world.address, "first").await;
    assert!(!can_create(&mut first).await);
    assert!(delete(&mut first, 1).await);
    // The place is free at once. Once it is taken, the old one cannot come back.
    assert!(can_create(&mut first).await);
    let eighth = C_CREATE_USER {
        Name: "Eighth".into(),
        ..Default::default()
    };
    assert!(world.db.lock().create("first", &eighth).unwrap());
    first.send(C_CANCEL_DELETE_USER { CharacterId: 1 }).await;
    told(&mut first, "SMT_CANNOT_CANCEL_DEL_CHARACTER").await;
    assert!(!first.receive_next::<S_CANCEL_DELETE_USER>().await.Success);

    world
        .sql
        .execute_batch(
            "UPDATE characters SET level=60;
             INSERT INTO broker_offers(seller,seller_name,instance,item_id,amount,enchant,
                                       masterwork,price,registered_at)
             VALUES (3,'Twin0',900,777,1,0,0,10,4000000000);",
        )
        .unwrap();
    let request = frame(opcode::C_DELETE_USER, &3_i32.to_le_bytes()).unwrap();
    first.write(request).await;
    told(
        &mut first,
        "SMT_LOBBY_CANNOT_DELETE_CHARACTER_WITH_REG_ITEM",
    )
    .await;
    assert_eq!(first.expect(opcode::S_DELETE_USER).await[4], 0);
    assert!(delete(&mut first, 4).await);
    drop(first);
    world.end().await;
}
