// SPDX-License-Identifier: AGPL-3.0-only
//! NPCs that give HP and MP back for money. The one of Highwatch (183:2016) stands beside Alice.
use super::*;

async fn choose(client: &mut TestClient, menu: &S_DIALOG, label: &str) -> Vec<Vec<u8>> {
    let named = |entry: &&DialogButtonEntry| entry.Text == label;
    let button = menu.Buttons.iter().find(named).unwrap().Index;
    let choice = C_DIALOG {
        Id: menu.Id,
        Index: button,
        ..Default::default()
    };
    ask(client, choice).await
}

/// Asks the healer to restore HP and returns the page with the price.
async fn price(client: &mut TestClient, npc: u64) -> S_DIALOG {
    let menu = ask(client, C_NPC_CONTACT { GameId: npc }).await;
    let menu = all::<S_DIALOG>(&menu).remove(0);
    let labels: Vec<_> = menu.Buttons.iter().map(|it| it.Text.as_str()).collect();
    assert_eq!(labels, ["@npc:37", "@npc:38", "@npc:39"]);
    let page = choose(client, &menu, "@npc:37").await;
    all::<S_DIALOG>(&page).remove(0)
}

#[tokio::test]
async fn a_healer_names_its_price_and_takes_it_only_from_the_wounded() {
    let world = Setup::new()
        .file(
            "npcs.tsv",
            "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
             183\t2016\t100\t1\t5000\t1.0\t1\tHealer\n",
        )
        .file(
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
             5\t183\t2016\t16290.0\t1253.0\t-4410.0\n",
        )
        .level(20)
        .sql("UPDATE characters SET hp=1, money=CASE id WHEN 1 THEN 1000 ELSE 934 END")
        .host(2)
        .await;
    let mut alice = world.alice().await;
    let npc = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let money = || world.db.lock().money(1).unwrap();

    // The price comes first, and looking at it costs nothing.
    let page = price(&mut alice, npc).await;
    assert_eq!(money(), 1_000);
    let frames = choose(&mut alice, &page, "Pay 9 silver 35 copper").await;
    let hp = &all::<S_CREATURE_CHANGE_HP>(&frames)[0];
    assert_eq!(hp.CurHp, hp.MaxHp);
    assert_eq!(money(), 65);

    // Whoever lacks nothing keeps the money.
    let page = price(&mut alice, npc).await;
    choose(&mut alice, &page, "Pay 9 silver 35 copper").await;
    assert_eq!(money(), 65);
    drop(alice);

    // Whoever cannot pay stays wounded.
    let mut boris = world.boris().await;
    let npc = boris.receive_next::<S_SPAWN_NPC>().await.GameId;
    let page = price(&mut boris, npc).await;
    let frames = choose(&mut boris, &page, "Pay 9 silver 35 copper").await;
    assert!(says(&frames, "SMT_INVEN_NOT_ENOUGH_MONEY"));
    assert!(
        all::<S_CREATURE_CHANGE_HP>(&frames)
            .iter()
            .all(|it| it.CurHp < it.MaxHp)
    );
    assert_eq!(world.db.lock().money(2).unwrap(), 934);
    drop(boris);
    world.end().await;
}
