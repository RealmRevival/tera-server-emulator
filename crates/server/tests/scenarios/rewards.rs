// SPDX-License-Identifier: AGPL-3.0-only

//! Presents for the days an account comes, and the gift for players who return.
use super::*;
use tera_database::Clock;

const DAY: i64 = 86_400;
/// Noon on 2026-12-23, five hours after a day began.
const NOON: i64 = 1_798_027_200;
type Start = S_START_STACK_ATTENDANCE_EVENT_INFO;
type State = S_UPDATE_STACK_ATTENDANCE_EVENT_INFO;
type NewDay = S_UPDATE_STACK_ATTENDANCE_EVENT_RESET_TIME;

/// Everything the server has said about presents since the last call.
async fn presents(client: &mut TestClient) -> Vec<Vec<u8>> {
    ping_through(client).await;
    std::mem::take(&mut client.presents)
}

/// Today's present, and how many the client is told to claim.
fn today(frames: &[Vec<u8>]) -> (i32, i32) {
    let state = all::<State>(frames).pop().expect("the state");
    let received = state.Days.iter().filter(|day| day.State == 2).count() as i32;
    assert_eq!(received, state.Today - state.Waiting);
    (state.Today, state.Waiting)
}

async fn claim(client: &mut TestClient, day: i32) -> (i32, i32) {
    client
        .send(C_REQUEST_STACK_ATTENDANCE_EVENT_REWARD { Day: day })
        .await;
    today(&presents(client).await)
}

/// Items and amounts in the mails of a character.
fn mails(world: &World, owner: i32) -> Vec<(u32, u32)> {
    let sql = "SELECT item_id,SUM(amount) FROM parcel_items JOIN character_parcels p ON p.id=parcel
               WHERE character_id=?1 GROUP BY parcel ORDER BY parcel";
    let mut query = world.sql.prepare(sql).unwrap();
    let rows = query.query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

fn present(day: usize) -> (u32, u32) {
    let present = tera_assets::login_rewards()[day - 1];
    (present.item, present.amount)
}

/// A world in which Boris belongs to the account of Alice, at noon.
async fn one_account(connections: usize, statements: &str) -> (World, Clock) {
    let setup = Setup::new().sql("UPDATE characters SET account_name='first'");
    let world = setup.sql(statements).host(connections).await;
    let clock = world.db.lock().clock();
    clock.stop(NOON);
    (world, clock)
}

#[tokio::test]
async fn an_account_gets_one_present_a_day_by_mail() {
    let (world, _) = one_account(3, "").await;
    let mut alice = world.alice().await;
    let mut boris = TestClient::connect(world.address, "first", 2).await;
    let told = presents(&mut alice).await;
    let window = all::<Start>(&told).pop().unwrap();
    let table = tera_assets::login_rewards();
    assert_eq!((window.Days.len(), window.Condition), (table.len(), 1));
    assert_eq!(window.DayCount as usize, table.len());
    assert_eq!(window.NextReset, NOON + 19 * 3_600);
    assert_eq!(today(&told), (1, 1));
    assert_eq!(today(&presents(&mut boris).await), (1, 1));

    // Made-up days bring nothing, and never a state that lets the client ask for ever.
    for day in [0, -1, 2, i32::MAX] {
        alice
            .send(C_REQUEST_STACK_ATTENDANCE_EVENT_REWARD { Day: day })
            .await;
        let state = all::<State>(&presents(&mut alice).await).pop().unwrap();
        assert_eq!((state.Today, state.Waiting), (1, 0));
    }
    assert_eq!(mails(&world, 1), []);

    // Both sessions claim at once.
    for client in [&mut alice, &mut boris] {
        client
            .send(C_REQUEST_STACK_ATTENDANCE_EVENT_REWARD { Day: 1 })
            .await;
    }
    assert_eq!(today(&presents(&mut alice).await), (1, 0));
    assert_eq!(today(&presents(&mut boris).await), (1, 0));
    let both = [mails(&world, 1), mails(&world, 2)].concat();
    assert_eq!(both, [present(1)]);
    assert_eq!(claim(&mut alice, 1).await, (1, 0));
    assert_eq!(claim(&mut alice, 2).await, (1, 0));

    // Another login on the same day shows the window, and nothing waits.
    drop(boris);
    let mut boris = TestClient::connect(world.address, "first", 2).await;
    assert_eq!(today(&presents(&mut boris).await), (1, 0));
    let both = [mails(&world, 1), mails(&world, 2)].concat();
    assert_eq!(both.len(), 1);
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn a_day_that_begins_while_playing_brings_its_present_with_the_next_map() {
    let (world, clock) = one_account(1, "").await;
    let mut alice = world.alice().await;
    presents(&mut alice).await;
    assert_eq!(claim(&mut alice, 1).await, (1, 0));

    clock.stop(NOON + 19 * 3_600);
    alice.frames_so_far().await;
    let mut told = Vec::new();
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_secs(30)).await;
        told.extend(presents(&mut alice).await);
    }
    let new_day: Vec<NewDay> = all(&told);
    assert_eq!(new_day.len(), 1, "told once");
    assert_eq!(new_day[0].NextReset, NOON + 19 * 3_600 + DAY);
    assert_eq!(all::<State>(&told).len(), 0, "no window opens by itself");

    // An open window asks for its state.
    let ask = opcode::C_REQUEST_STACK_ATTENDANCE_EVENT_INFO_UPDATE;
    send_empty(&mut alice, ask).await;
    assert_eq!(today(&presents(&mut alice).await), (2, 1));

    console(&mut alice, "/@teleport 7031 0 0 0").await;
    alice.receive_next::<S_LOAD_TOPO>().await;
    arrive(&mut alice).await;
    alice.frames_so_far().await;
    assert_eq!(today(&presents(&mut alice).await), (2, 1));
    assert_eq!(claim(&mut alice, 2).await, (2, 0));
    assert_eq!(mails(&world, 1), [present(1), present(2)]);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn who_returns_after_a_month_gets_one_gift_for_the_account() {
    let away = format!(
        "INSERT INTO account_visits (account_name,last_seen) VALUES ('first',{});
         UPDATE characters SET level=65 WHERE id=1; UPDATE characters SET level=20 WHERE id=2",
        NOON - 31 * DAY
    );
    let (world, clock) = one_account(4, &away).await;
    let gift = opcode::C_RETURN_USER_GIFT;
    let mut alice = world.alice().await;
    let mut boris = TestClient::connect(world.address, "first", 2).await;
    for client in [&mut alice, &mut boris] {
        assert_eq!(all::<S_RETURN_USER>(&presents(client).await).len(), 1);
    }
    send_empty(&mut boris, gift).await;
    let frames = boris.frames_so_far().await;
    assert_eq!(all::<S_RETURN_USER_REWARD_END>(&frames).len(), 1);
    assert_eq!(all::<S_PARCEL_READ_RECV_STATUS>(&frames)[0].Unread, 1);
    assert_eq!(mails(&world, 2), [tera_assets::return_gift(20).unwrap()]);
    for client in [&mut alice, &mut boris] {
        send_empty(client, gift).await;
        let frames = client.frames_so_far().await;
        assert!(all::<S_RETURN_USER_REWARD_END>(&frames).is_empty());
    }
    assert_eq!(mails(&world, 1), []);
    drop((alice, boris));

    // The time away counts from the last logout, not from the login.
    clock.stop(NOON + 29 * DAY);
    let mut alice = world.alice().await;
    assert!(all::<S_RETURN_USER>(&presents(&mut alice).await).is_empty());
    drop(alice);
    clock.stop(NOON + 58 * DAY);
    let mut alice = world.alice().await;
    assert!(all::<S_RETURN_USER>(&presents(&mut alice).await).is_empty());
    drop(alice);
    world.end().await;
}
