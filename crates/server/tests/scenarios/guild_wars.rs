// SPDX-License-Identifier: AGPL-3.0-only
use super::duels::{FINISHER, duelists_after, swing};
use super::*;

const WOLVES: i32 = 1;
const BEARS: i32 = 2;
const RELATION_WAR: i32 = 28;
const RELATION_NEUTRAL: i32 = 1;

/// Alice leads the Wolves and Boris the Bears.
const TWO_GUILDS: &str = "
    INSERT INTO guilds(id, name, name_key, leader_id, funds, founded)
        VALUES (1, 'Wolves', 'wolves', 1, 5000, 0), (2, 'Bears', 'bears', 2, 5000, 0);
    INSERT INTO guild_ranks(guild_id, id, name) VALUES (1, 1, 'Master'), (2, 1, 'Master');
    INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (1, 1, 1), (2, 2, 1);";

async fn read_message(client: &mut TestClient, name: &str, params: &[(&str, &str)]) {
    let expected = tera_protocol::sysmsg::format(name, params);
    while client.receive_next::<S_SYSTEM_MESSAGE>().await.Message != expected {}
}

async fn window(client: &mut TestClient) -> S_OPEN_GUILD_WAR_WINDOW {
    send_empty(client, opcode::C_OPEN_GUILD_WAR_WINDOW).await;
    client.receive_next::<S_OPEN_GUILD_WAR_WINDOW>().await
}

#[tokio::test]
async fn members_of_guilds_at_war_kill_each_other_until_one_surrenders() {
    let temp = tempfile::tempdir().unwrap();
    let (mut alice, mut boris, server, temp) = duelists_after(temp, TWO_GUILDS).await;

    // The guild is named in any case of letters.
    let name = || "bears".to_owned();
    alice
        .send(C_CHECK_TO_DECLARE_GUILD_WAR { Name: name() })
        .await;
    let check = alice.receive_next::<S_CHECK_TO_DECLARE_GUILD_WAR>().await;
    assert!(check.Allowed);
    assert_eq!((check.Cost, check.ThisWeek, check.PerWeek), (1_500, 0, 10));
    alice.send(C_DECLARE_GUILD_WAR { Name: name() }).await;
    for client in [&mut alice, &mut boris] {
        let relation = client.receive_next::<S_CHANGE_RELATION>().await;
        assert_eq!(relation.Relation, RELATION_WAR);
        let names = [("GuildName1", "Wolves"), ("GuildName2", "Bears")];
        read_message(client, "SMT_GUILD_WAR_DECLARE", &names).await;
        let start = client.receive_next::<S_START_GUILD_WAR>().await;
        assert_eq!((&*start.Declarer, &*start.Target), ("Wolves", "Bears"));
        assert_eq!(
            client.receive_next::<S_TOTAL_GUILD_WAR_DATA>().await.Wars,
            1
        );
    }
    let paid = alice.receive_next::<S_GUILD_MONEY_INFO_CHANGED>().await;
    assert_eq!((paid.GuildId, paid.Funds), (WOLVES, 3_500));

    // A blow kills, which counts.
    alice.send(swing(FINISHER)).await;
    let life = boris.receive_next::<S_CREATURE_LIFE>().await;
    assert!(!life.Alive);
    read_message(
        &mut boris,
        "SMT_GUILDWAR_DEATH_LOG",
        &[
            ("USERNAME", "Boris"),
            ("HOSTILEGUILDNAME", "Wolves"),
            ("HOSTILEUSERNAME", "Alice"),
        ],
    )
    .await;
    let shown = window(&mut boris).await;
    let war = &shown.Wars[0];
    assert_eq!((war.DeclarerKills, war.TargetKills), (1, 0));
    assert_eq!((war.DeclarerSpent, war.DeclarerUpkeep), (1_500, 250));
    assert!(war.DeclarerDeclared && !war.TargetDeclared);

    // Nobody gives up in the first half hour, and no guild ends in a war.
    boris.send(C_GIVE_UP_GUILD_WAR { GuildId: WOLVES }).await;
    let refusal = boris.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    let id = tera_protocol::sysmsg::id("SMT_GUILDWAR_CANT_SURRENDER").unwrap();
    assert!(refusal.starts_with(&format!("@{id}\x0b")), "{refusal}");
    send_empty(&mut alice, opcode::C_DESTROY_GUILD).await;
    read_message(&mut alice, "SMT_GUILDWAR_CANT_BREAKUP_GUILD", &[]).await;

    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute_batch("UPDATE guild_wars SET started = started - 1800")
        .unwrap();
    boris
        .send(C_REQUEST_GUILD_WAR_PENALTY_INFO { GuildId: WOLVES })
        .await;
    let penalty = boris.receive_next::<S_GUILD_WAR_PENALTY_INFO>().await;
    assert_eq!((penalty.GuildId, penalty.Amount), (WOLVES, 750));
    boris.send(C_GIVE_UP_GUILD_WAR { GuildId: WOLVES }).await;
    for (client, funds) in [(&mut alice, (WOLVES, 4_250)), (&mut boris, (BEARS, 4_250))] {
        let relation = client.receive_next::<S_CHANGE_RELATION>().await;
        assert_eq!(relation.Relation, RELATION_NEUTRAL);
        assert_eq!(
            client.receive_next::<S_TOTAL_GUILD_WAR_DATA>().await.Wars,
            0
        );
        let paid = client.receive_next::<S_GUILD_MONEY_INFO_CHANGED>().await;
        assert_eq!((paid.GuildId, paid.Funds), funds);
    }
    boris.send(C_VIEW_GUILD_WAR { Page: 1 }).await;
    let history = boris.receive_next::<S_VIEW_GUILD_WAR>().await;
    let lines = history.Entries.iter();
    let lines: Vec<_> = lines.map(|line| (&*line.Name, line.Kind)).collect();
    assert_eq!(lines, [("Bears", 2), ("Wolves", 0)]);
    drop((alice, boris));
    server.await.unwrap();
}
