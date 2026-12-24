// SPDX-License-Identifier: AGPL-3.0-only
//! Parties of three: looting rules and what happens when somebody leaves in the middle.
use super::*;

const LANCER: i32 = 1;
/// Common; uncommon and for Lancers; bind on pickup.
const PLAIN: u32 = 6000;
const LANCE: u32 = 5000;
const BOUND: u32 = 5001;
const GOLD: u32 = 20_000_000;
const JAB: u64 = (1 << 28) | 10100;

struct Trio {
    alice: TestClient,
    boris: TestClient,
    clara: TestClient,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

/// Alice leads Boris (both Warriors) and Clara, a Lancer.
async fn trio() -> Trio {
    trio_and(0).await
}

/// The same with room for `more` connections.
async fn trio_and(more: usize) -> Trio {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock()
        .create(
            "third",
            &C_CREATE_USER {
                Name: "Clara".into(),
                Class: LANCER,
                ..Default::default()
            },
        )
        .unwrap();
    put(
        &temp,
        "item_metadata.json",
        format!(
            r#"{{"equipment":{{}},"categories":{{}},"cooldowns":{{}},
                "rare_grades":{{"{LANCE}":3,"{BOUND}":1}},"bind_on_pickup":[{BOUND}],
                "class_masks":{{"{LANCE}":{}}}}}"#,
            1 << LANCER
        ),
    );
    put(
        &temp,
        "player_skills.json",
        r#"[{"TemplateId": 10101, "SkillId": 10100, "AttackRange": 300.0, "AttackAngle": 360.0,
             "DamageMultiplier": 0.1, "StageDurationsMs": [100]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 3 + more).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let mut clara = TestClient::connect(address, "third", 3).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    form_party(&mut alice, &mut clara, "Clara").await;
    boris.receive_next::<S_PARTY_MEMBER_LIST>().await;
    Trio {
        alice,
        boris,
        clara,
        address,
        server,
        _temp: temp,
    }
}

impl Trio {
    fn all(&mut self) -> [&mut TestClient; 3] {
        [&mut self.alice, &mut self.boris, &mut self.clara]
    }

    async fn set_rule(&mut self, rule: C_PARTY_LOOTING_METHOD) {
        self.alice.send(rule).await;
        for client in [&mut self.boris, &mut self.clara] {
            agree_on_rule(client).await;
        }
        for client in self.all() {
            client.receive_next::<S_PARTY_LOOTING_METHOD>().await;
        }
    }

    /// Alice drops `item` as a monster would and picks it up.
    async fn drop_and_take(&mut self, item: u32, amount: u32) -> u64 {
        let id = self.put_down(item, amount).await;
        self.alice.send(C_TRY_LOOT_DROPITEM { GameId: id }).await;
        id
    }

    async fn put_down(&mut self, item: u32, amount: u32) -> u64 {
        self.alice
            .send(C_CHAT {
                Message: format!("/@dropitem {item} {amount}"),
                Channel: 0,
            })
            .await;
        let shown = self.alice.receive_next::<S_SPAWN_DROPITEM>().await;
        let owners: Vec<_> = shown.Owners.iter().map(|owner| owner.PlayerId).collect();
        assert_eq!(owners, [1, 2, 3]);
        shown.GameId
    }

    async fn finish(self) {
        drop((self.alice, self.boris, self.clara));
        self.server.await.unwrap();
    }
}

/// Agrees to the kick that `client` is asked about.
async fn agree(client: &mut TestClient) {
    let asked = client.receive_next::<S_ASK_BANNING_PARTY_MEMBER>().await;
    client
        .send(C_ANSWER_BANNING_PARTY_MEMBER {
            ServerId: asked.ServerId,
            PlayerId: asked.PlayerId,
            Agrees: true,
            Echo1: asked.Echo1,
            Echo2: asked.Echo2,
        })
        .await;
}

fn rule(method: i32) -> C_PARTY_LOOTING_METHOD {
    C_PARTY_LOOTING_METHOD {
        MethodLoot: method,
        ..Default::default()
    }
}

/// The item `client` receives next.
async fn looted(client: &mut TestClient) -> i32 {
    client
        .receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>()
        .await
        .Item
}

/// Reads `count` numbers the server rolled, with their members, and whether an item arrived
/// meanwhile: both reach the winner on separate ways, so either may come first.
async fn rolls(client: &mut TestClient, count: usize) -> (Vec<(i32, String)>, bool) {
    let start = format!(
        "@{}\x0bItemName\x0b@item:{LANCE}\x0bUserName\x0b",
        tera_protocol::sysmsg::id("SMT_ITEM_ROULETTE_VALUE").unwrap()
    );
    let (mut rolls, mut taken) = (Vec::new(), false);
    while rolls.len() < count {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_SYSTEM_MESSAGE_LOOT_ITEM::OPCODE => taken = true,
            S_SYSTEM_MESSAGE::OPCODE => {
                let text = S_SYSTEM_MESSAGE::decode(&frame).unwrap().Message;
                if let Some((name, value)) = text
                    .strip_prefix(&start)
                    .and_then(|rest| rest.split_once("\x0bAmount\x0b"))
                {
                    rolls.push((value.parse().unwrap(), name.to_owned()));
                }
            }
            _ => {}
        }
    }
    (rolls, taken)
}

/// The next system message called `name`, skipping other frames.
async fn message(client: &mut TestClient, name: &str) -> String {
    let start = format!("@{}", tera_protocol::sysmsg::id(name).unwrap());
    loop {
        let text = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        if text.split('\x0b').next() == Some(&start) {
            return text;
        }
    }
}

#[tokio::test]
async fn rosters_carry_the_looting_rule() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: 4,
            ..Default::default()
        })
        .await;
    let question = boris
        .receive_next::<S_BEGIN_THROUGH_ARBITER_CONTRACT>()
        .await;
    boris.send(arbiter_reply("Alice", &question, true)).await;

    // The raw bytes the client reads: in turn, uncommon, server roll, not only gear, fitting
    // class, bind-on-pickup items by dice, also in combat.
    let number =
        |bytes: &[u8], at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let fields = |bytes: &[u8]| {
        (
            [0x1e, 0x22, 0x28, 0x2c].map(|at| number(bytes, at)),
            [0x26, 0x27, 0x30].map(|at| bytes[at]),
        )
    };
    let roster = alice.receive_next::<S_PARTY_MEMBER_LIST>().await;
    assert_eq!(fields(&roster.encode().unwrap()), ([1, 1, 0, 1], [0, 1, 0]));

    alice
        .send(C_PARTY_LOOTING_METHOD {
            MethodLoot: 1,
            RareGrade: 3,
            MethodRare: 1,
            RareEquipment: true,
            RareClass: false,
            MethodBound: 0,
            NoCombat: true,
        })
        .await;
    agree_on_rule(&mut boris).await;
    alice.receive_next::<S_PARTY_LOOTING_METHOD>().await;
    // A new leader finds the rule in the next roster.
    alice
        .send(C_CHANGE_PARTY_MANAGER {
            PlayerId: 2,
            ..Default::default()
        })
        .await;
    let roster = alice.receive_next::<S_PARTY_MEMBER_LIST>().await;
    assert_eq!(roster.LeaderPlayerId, 2);
    assert_eq!(fields(&roster.encode().unwrap()), ([1, 3, 1, 0], [1, 0, 1]));
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn ordinary_drops_go_round_and_gold_is_divided() {
    let mut party = trio().await;
    // The rule of a new party; Alice picks everything up.
    party.drop_and_take(PLAIN, 1).await;
    assert_eq!(looted(&mut party.alice).await, PLAIN as i32);
    party.drop_and_take(PLAIN, 1).await;
    assert_eq!(looted(&mut party.boris).await, PLAIN as i32);
    party.drop_and_take(PLAIN, 1).await;
    assert_eq!(looted(&mut party.clara).await, PLAIN as i32);

    party.drop_and_take(GOLD, 100).await;
    let mut shares = Vec::new();
    for client in party.all() {
        let text = message(client, "SMT_LOOTED_MONEY").await;
        shares.push(text.rsplit('\x0b').next().unwrap().parse::<i32>().unwrap());
    }
    shares.sort_unstable();
    assert_eq!(shares, [33, 33, 34]);

    // Free for all: the picker keeps it.
    party.set_rule(rule(0)).await;
    party.drop_and_take(PLAIN, 1).await;
    assert_eq!(looted(&mut party.alice).await, PLAIN as i32);
    party.finish().await;
}

#[tokio::test]
async fn the_server_rolls_among_the_members_who_can_use_the_item() {
    let mut party = trio().await;
    party.drop_and_take(LANCE, 1).await;
    // Only the Lancer rolls, and everybody sees the number.
    let mut taken = false;
    for client in party.all() {
        let (numbers, item) = rolls(client, 1).await;
        assert_eq!(numbers[0].1, "Clara");
        taken = item;
    }
    assert!(taken || looted(&mut party.clara).await == LANCE as i32);

    party
        .set_rule(C_PARTY_LOOTING_METHOD {
            RareGrade: 2,
            ..rule(1)
        })
        .await;
    party.drop_and_take(LANCE, 1).await;
    let (rolls, taken) = rolls(&mut party.boris, 3).await;
    match rolls.iter().max().unwrap().1.as_str() {
        "Alice" => assert_eq!(looted(&mut party.alice).await, LANCE as i32),
        "Clara" => assert_eq!(looted(&mut party.clara).await, LANCE as i32),
        _ => assert!(taken || looted(&mut party.boris).await == LANCE as i32),
    }
    party.finish().await;
}

#[tokio::test]
async fn a_party_can_forbid_looting_while_somebody_fights() {
    let mut party = trio().await;
    party
        .set_rule(C_PARTY_LOOTING_METHOD {
            NoCombat: true,
            ..rule(0)
        })
        .await;
    // A drop keeps the rule under which it fell.
    let id = party.put_down(PLAIN, 1).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    party.set_rule(rule(0)).await;
    party
        .boris
        .send(C_START_SKILL {
            SkillId: JAB,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16280.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    party.boris.receive_next::<S_USER_STATUS>().await;
    party.alice.send(rule(1)).await;
    message(&mut party.alice, "SMT_CANT_PARTY_ROUTINGRULES").await;
    party.alice.send(C_TRY_LOOT_DROPITEM { GameId: id }).await;
    message(&mut party.alice, "SMT_CANT_LOOT_ITEM_IN_BATTLE").await;
    party.drop_and_take(PLAIN, 1).await;
    assert_eq!(looted(&mut party.alice).await, PLAIN as i32);
    party.finish().await;
}

fn answer(index: i32, bid: u8) -> C_TRY_ITEM_BIDDING {
    C_TRY_ITEM_BIDDING {
        Index: index as u32,
        Bid: bid,
        Gold: 0,
    }
}

#[tokio::test]
async fn a_coin_that_does_not_divide_leaves_the_ground() {
    let mut party = trio().await;
    let full = tera_protocol::sysmsg::id("SMT_INVEN_FULL").unwrap();
    // One coin goes to a random member; the picker gets nothing most of the time.
    for _ in 0..10 {
        let id = party.drop_and_take(GOLD, 1).await;
        loop {
            let frame = party.alice.read().await;
            match field_u16(&frame, 2).unwrap() {
                S_DESPAWN_DROPITEM::OPCODE => {
                    assert_eq!(S_DESPAWN_DROPITEM::decode(&frame).unwrap().GameId, id);
                    break;
                }
                S_SYSTEM_MESSAGE::OPCODE => {
                    let text = S_SYSTEM_MESSAGE::decode(&frame).unwrap().Message;
                    assert_ne!(text, format!("@{full}"));
                }
                _ => {}
            }
        }
        let gone = party.boris.receive_next::<S_DESPAWN_DROPITEM>().await;
        assert_eq!(gone.GameId, id);
    }
    party.finish().await;
}

#[tokio::test]
async fn a_roll_outlasts_dismissals_and_kicks() {
    let mut party = trio().await;
    party.drop_and_take(BOUND, 1).await;
    let mut index = 0;
    for client in party.all() {
        index = client.receive_next::<S_ASK_BIDDING_RARE_ITEM>().await.Index;
    }
    party.drop_and_take(BOUND, 1).await;
    for client in party.all() {
        client.receive_next::<S_UPDATE_BIDDING_COUNT>().await;
    }
    // While Boris can still win, the leader neither ends the party nor kicks him.
    party.alice.send(answer(index, 0)).await;
    party.clara.send(answer(index, 0)).await;
    for _ in 0..2 {
        let passed = "SMT_ABANDON_DIVIDE_DICE_PARTYPLAYER";
        message(&mut party.boris, passed).await;
    }
    party.alice.send(C_DISMISS_PARTY {}).await;
    let refusal = "SMT_CANT_PARTYPLAYER_BAN_ON_ITEM_DIVISION";
    message(&mut party.alice, refusal).await;
    // Clara agrees to the kick.
    party
        .alice
        .send(C_BAN_PARTY_MEMBER {
            PlayerId: 2,
            ..Default::default()
        })
        .await;
    agree(&mut party.clara).await;
    message(&mut party.alice, refusal).await;

    // Boris wins the roll; then the kick happens and the next roll is for the others.
    party.boris.send(answer(index, 1)).await;
    let result = party.alice.receive_next::<S_RESULT_ITEM_BIDDING>().await;
    assert_eq!(result.WinnerPlayerId, 2);
    let banned = party.alice.receive_next::<S_BAN_PARTY_MEMBER>().await;
    assert_eq!(banned.Name, "Boris");
    assert_eq!(looted(&mut party.boris).await, BOUND as i32);
    let next = party.alice.receive_next::<S_ASK_BIDDING_RARE_ITEM>().await;
    party.boris.send(answer(next.Index, 1)).await;
    party.clara.send(answer(next.Index, 1)).await;
    party.alice.send(answer(next.Index, 0)).await;
    let result = party.alice.receive_next::<S_RESULT_ITEM_BIDDING>().await;
    assert_eq!(result.WinnerPlayerId, 3);

    // Without a roll the party ends, and two need no vote for that.
    party.alice.send(C_DISMISS_PARTY {}).await;
    party.clara.receive_next::<S_LEAVE_PARTY>().await;
    party.finish().await;
}

#[tokio::test]
async fn a_drop_won_from_another_zone_leaves_its_own() {
    let mut party = trio().await;
    let id = party.drop_and_take(BOUND, 1).await;
    let mut index = 0;
    for client in party.all() {
        index = client.receive_next::<S_ASK_BIDDING_RARE_ITEM>().await.Index;
    }
    let zone = party.clara.entry.Zone;
    party
        .clara
        .send(C_CHAT {
            Message: format!("/@teleport {} 0 0 0", zone + 1),
            Channel: 0,
        })
        .await;
    assert_ne!(party.clara.receive_next::<S_LOAD_TOPO>().await.Zone, zone);
    party
        .clara
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    party.clara.receive_next::<S_SPAWN_ME>().await;
    party.clara.send(answer(index, 1)).await;
    party.alice.send(answer(index, 0)).await;
    party.boris.send(answer(index, 0)).await;
    assert_eq!(looted(&mut party.clara).await, BOUND as i32);
    for client in [&mut party.alice, &mut party.boris] {
        let taken = client.receive_next::<S_LOOT_DROPITEM>().await;
        assert_eq!((taken.DropId, taken.LooterId), (id, player_game_id(3)));
        let gone = client.receive_next::<S_DESPAWN_DROPITEM>().await;
        assert_eq!(gone.GameId, id);
    }
    party.finish().await;
}

#[tokio::test]
async fn a_member_who_leaves_ends_their_part_in_the_roll() {
    let mut party = trio().await;
    // Bind-on-pickup items open the window although other rare items are rolled by the server.
    party.drop_and_take(BOUND, 1).await;
    let mut index = 0;
    for client in party.all() {
        let ask = client.receive_next::<S_ASK_BIDDING_RARE_ITEM>().await;
        assert_eq!((ask.CanBid, ask.Duration, ask.Remaining), (1, 60, 0));
        index = ask.Index;
    }
    // The next one waits, and everybody hears how many do.
    party.drop_and_take(BOUND, 1).await;
    for client in party.all() {
        let waiting = client.receive_next::<S_UPDATE_BIDDING_COUNT>().await;
        assert_eq!(waiting.encode().unwrap()[4..], 1_i32.to_le_bytes());
    }
    // Clara rolls and leaves, Alice passes, a new leader changes nothing: Boris wins.
    party.clara.send(answer(index, 1)).await;
    party
        .alice
        .receive_next::<S_RESULT_BIDDING_DICE_THROW>()
        .await;
    party.clara.send(C_LEAVE_PARTY {}).await;
    party.clara.receive_next::<S_LEAVE_PARTY>().await;
    party
        .alice
        .send(C_CHANGE_PARTY_MANAGER {
            PlayerId: 2,
            ..Default::default()
        })
        .await;
    party.alice.receive_next::<S_CHANGE_PARTY_MANAGER>().await;
    party.boris.send(answer(index, 1)).await;
    party.alice.send(answer(index, 0)).await;
    let result = party.alice.receive_next::<S_RESULT_ITEM_BIDDING>().await;
    assert_eq!(result.WinnerPlayerId, 2);

    // The second roll opens for the two who are left; Boris rolls and Alice disconnects.
    let (mut ask, mut items) = (None, 0);
    while ask.is_none() || items == 0 {
        let frame = party.boris.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_SYSTEM_MESSAGE_LOOT_ITEM::OPCODE => items += 1,
            S_ASK_BIDDING_RARE_ITEM::OPCODE => {
                ask = Some(S_ASK_BIDDING_RARE_ITEM::decode(&frame).unwrap());
            }
            _ => {}
        }
    }
    let ask = ask.unwrap();
    assert_ne!(ask.Index, index);
    party.boris.send(answer(ask.Index, 1)).await;
    party
        .boris
        .receive_next::<S_RESULT_BIDDING_DICE_THROW>()
        .await;
    drop(party.alice);
    let gone = party.boris.receive_next::<S_LOGOUT_PARTY_MEMBER>().await;
    assert_eq!(gone.PlayerId, 1);
    assert_eq!(looted(&mut party.boris).await, BOUND as i32);
    drop((party.boris, party.clara));
    party.server.await.unwrap();
}

#[tokio::test]
async fn who_leaves_the_party_loses_its_drops() {
    let mut party = trio().await;
    let id = party.put_down(PLAIN, 1).await;
    party.alice.send(C_LEAVE_PARTY {}).await;
    party.alice.receive_next::<S_LEAVE_PARTY>().await;
    party.alice.send(C_TRY_LOOT_DROPITEM { GameId: id }).await;
    message(&mut party.alice, "SMT_LOOT_ITEM_NO_PERMISSION").await;
    // The party ends; who was still in it keeps the drop.
    party.boris.send(C_DISMISS_PARTY {}).await;
    party.clara.receive_next::<S_LEAVE_PARTY>().await;
    party.clara.send(C_TRY_LOOT_DROPITEM { GameId: id }).await;
    assert_eq!(looted(&mut party.clara).await, PLAIN as i32);
    party.finish().await;
}

fn ready(check: i32, ready: bool) -> C_CHECK_TO_READY_PARTY_ANSWER {
    C_CHECK_TO_READY_PARTY_ANSWER {
        Check: check,
        Ready: ready,
    }
}

/// The members with an answer in `state`.
fn answers(state: &S_CHECK_TO_READY_PARTY) -> Vec<(u32, bool)> {
    let members = state.Members.iter();
    members
        .map(|member| (member.PlayerId, member.Ready))
        .collect()
}

#[tokio::test]
async fn a_ready_check_collects_one_answer_per_member() {
    let mut party = trio().await;
    // Only the leader starts one.
    party.boris.send(C_CHECK_TO_READY_PARTY {}).await;
    party.alice.send(C_CHECK_TO_READY_PARTY {}).await;
    let mut starts = Vec::new();
    for client in party.all() {
        let state = client.receive_next::<S_CHECK_TO_READY_PARTY>().await;
        // The bytes the client reads: one entry of 13 bytes behind the header, with the server,
        // the player and the answer.
        let bytes = state.encode().unwrap();
        assert_eq!((bytes.len(), &bytes[4..8]), (26, &[1, 0, 13, 0][..]));
        assert_eq!(bytes[17..26], [0xf0, 0x0a, 0, 0, 1, 0, 0, 0, 1]);
        assert_eq!(state.Check, 0);
        starts.push(bytes[12]);
    }
    // The leader counts as ready and is not asked.
    assert_eq!(starts, [0, 1, 1]);

    // A second start, an answer to another check and a second answer are ignored.
    party.alice.send(C_CHECK_TO_READY_PARTY {}).await;
    party.boris.send(ready(7, false)).await;
    party.boris.send(ready(0, true)).await;
    party.boris.send(ready(0, false)).await;
    for client in party.all() {
        let state = client.receive_next::<S_CHECK_TO_READY_PARTY>().await;
        assert_eq!(
            (answers(&state), state.Start),
            (vec![(1, true), (2, true)], false)
        );
    }
    party.clara.send(ready(0, true)).await;
    for client in party.all() {
        let state = client.receive_next::<S_CHECK_TO_READY_PARTY>().await;
        assert_eq!(answers(&state), [(1, true), (2, true), (3, true)]);
        let end = client.receive_next::<S_CHECK_TO_READY_PARTY_FIN>().await;
        assert_eq!(end.encode().unwrap()[4..], [1, 0, 0, 0, 1]);
    }
    party.finish().await;
}

#[tokio::test]
async fn leaving_or_disconnecting_counts_as_not_ready() {
    let mut party = trio().await;
    party.alice.send(C_CHECK_TO_READY_PARTY {}).await;
    for client in party.all() {
        client.receive_next::<S_CHECK_TO_READY_PARTY>().await;
    }
    // Clara is ready but goes; the lead changes; the check goes on for Boris.
    party.clara.send(ready(0, true)).await;
    party.alice.receive_next::<S_CHECK_TO_READY_PARTY>().await;
    party.clara.send(C_LEAVE_PARTY {}).await;
    let state = party.alice.receive_next::<S_CHECK_TO_READY_PARTY>().await;
    assert_eq!(answers(&state), [(1, true), (3, false)]);
    party
        .alice
        .send(C_CHANGE_PARTY_MANAGER {
            PlayerId: 2,
            ..Default::default()
        })
        .await;
    party.alice.receive_next::<S_CHANGE_PARTY_MANAGER>().await;
    party.boris.send(ready(0, true)).await;
    for client in [&mut party.alice, &mut party.boris] {
        let end = client.receive_next::<S_CHECK_TO_READY_PARTY_FIN>().await;
        assert!(!end.Ready);
    }

    // The new leader starts the next check, and Alice's connection breaks.
    party.boris.send(C_CHECK_TO_READY_PARTY {}).await;
    let state = party.boris.receive_next::<S_CHECK_TO_READY_PARTY>().await;
    assert_eq!((state.Check, answers(&state)), (1, vec![(2, true)]));
    drop(party.alice);
    let end = party
        .boris
        .receive_next::<S_CHECK_TO_READY_PARTY_FIN>()
        .await;
    assert!(!end.Ready);
    drop((party.boris, party.clara));
    party.server.await.unwrap();
}

#[tokio::test]
async fn whoever_loses_the_connection_keeps_the_place_in_the_party() {
    fn shown(roster: &S_PARTY_MEMBER_LIST) -> Vec<(u32, bool)> {
        let members = roster.Members.iter();
        members
            .map(|member| (member.PlayerId, member.Online))
            .collect()
    }

    let mut party = trio_and(3).await;
    party.set_rule(rule(1)).await;
    let address = party.address;

    // The line of the leader breaks: the next one leads.
    drop(party.alice);
    for client in [&mut party.boris, &mut party.clara] {
        let gone = client.receive_next::<S_LOGOUT_PARTY_MEMBER>().await;
        assert_eq!((gone.ServerId, gone.PlayerId), (2800, 1));
        let leader = client.receive_next::<S_CHANGE_PARTY_MANAGER>().await;
        assert_eq!(leader.PlayerId, 2);
        let roster = client.receive_next::<S_PARTY_MEMBER_LIST>().await;
        assert_eq!(shown(&roster), [(2, true), (1, false), (3, true)]);
    }
    let lead = C_CHANGE_PARTY_MANAGER {
        PlayerId: 1,
        ..Default::default()
    };
    party.boris.send(lead).await;
    message(&mut party.boris, "SMT_PARTY_SET_MANAGER_ONLY_WORLD").await;

    // Clara logs in while her old session is still there, and finds the party as it was.
    let mut clara = TestClient::connect(address, "third", 3).await;
    let roster = clara.receive_next::<S_PARTY_MEMBER_LIST>().await;
    assert_eq!(shown(&roster), [(2, true), (1, false), (3, true)]);
    assert_eq!((roster.LeaderPlayerId, roster.LootMethod), (2, 1));

    // So does Alice, but the lead stays with Boris.
    let mut alice = TestClient::connect(address, "first", 1).await;
    let roster = alice.receive_next::<S_PARTY_MEMBER_LIST>().await;
    assert_eq!(shown(&roster), [(2, true), (1, true), (3, true)]);
    assert_eq!((roster.LeaderPlayerId, roster.LootMethod), (2, 1));
    let hello = C_CHAT {
        Message: "back".into(),
        Channel: 1,
    };
    alice.send(hello).await;
    assert_eq!(clara.receive_next::<S_CHAT>().await.Message, "back");

    // A character that is deleted does not keep its place.
    drop(alice);
    clara.receive_next::<S_LOGOUT_PARTY_MEMBER>().await;
    let mut lobby = TestClient::login(address, "first").await;
    let delete = frame(opcode::C_DELETE_USER, &1_i32.to_le_bytes()).unwrap();
    loop {
        lobby.write(delete.clone()).await;
        if lobby.expect(opcode::S_DELETE_USER).await[4..] == [1] {
            break;
        }
    }
    let left = clara.receive_next::<S_LEAVE_PARTY_MEMBER>().await;
    assert_eq!((left.Name.as_str(), left.PlayerId), ("Alice", 1));
    drop((party.boris, party.clara, clara, lobby));
    party.server.await.unwrap();
}

#[tokio::test]
async fn the_party_sees_what_a_member_receives_and_agrees_on_the_rule() {
    let mut party = trio().await;
    // Clara does not want everybody to take what they can.
    party.alice.send(rule(0)).await;
    agree_on_rule(&mut party.boris).await;
    let asked = party.clara.receive_next::<S_PARTY_LOOTING_METHOD_VOTE>();
    let bytes = asked.await.encode().unwrap();
    assert_eq!((bytes.len(), bytes[23]), (24, 0));
    let no = C_PARTY_LOOTING_METHOD_VOTE { Agrees: false };
    party.clara.send(no).await;
    let why = message(&mut party.alice, "SMT_PARTY_BALLOT_ROUTINGRULES_DISSENT").await;
    assert!(why.ends_with("USERNAME\x0bClara"));
    tokio::time::sleep(Duration::from_secs(10)).await;
    party.set_rule(rule(0)).await;

    party.drop_and_take(PLAIN, 3).await;
    assert_eq!(looted(&mut party.alice).await, PLAIN as i32);
    for client in [&mut party.boris, &mut party.clara] {
        let told = client.receive_next::<S_PARTY_MEMBER_LOOT_ITEM>().await;
        assert_eq!((told.Name.as_str(), told.ServerId), ("Alice", 2800));
        let id = tera_protocol::sysmsg::id("SMT_PARTY_LOOT_ITEM_PARTYPLAYER").unwrap();
        let text = format!(
            "@{id}\x0bPartyPlayerName\x0b{{PartyPlayerName}}\x0bItemName\x0b@item:{PLAIN}\x0bItemAmount\x0b3"
        );
        assert_eq!(told.Message, text);
    }
    party.finish().await;
}

#[tokio::test]
async fn a_party_votes_before_it_kicks_anybody_or_ends() {
    let mut party = trio().await;
    // Boris, who does not lead, wants Clara to go. Alice is asked, Clara is not.
    let kick = C_BAN_PARTY_MEMBER {
        ServerId: 2800,
        PlayerId: 3,
    };
    party.boris.send(kick.clone()).await;
    let shown = party.boris.receive_next::<S_ASK_BANNING_PARTY_MEMBER>();
    assert!(shown.await.Asker);
    let asked = party.alice.receive_next::<S_ASK_BANNING_PARTY_MEMBER>();
    let bytes = asked.await.encode().unwrap();
    let ints = |at| i32_at(&bytes, at);
    assert_eq!((ints(4), ints(8), ints(14)), (2800, 3, 2));
    assert_eq!((bytes.len(), bytes[12], bytes[13]), (26, 0, 1));
    // Nothing else is voted about meanwhile.
    party.alice.send(C_DISMISS_PARTY {}).await;
    message(&mut party.alice, "SMT_CANT_PARTY_BALLOT").await;
    let refusal = C_ANSWER_BANNING_PARTY_MEMBER {
        ServerId: 2800,
        PlayerId: 3,
        Agrees: false,
        ..Default::default()
    };
    party.alice.send(refusal).await;
    party
        .boris
        .receive_next::<S_CANCEL_PARTY_MEMBER_BAN>()
        .await;
    let why = message(&mut party.boris, "SMT_REJECT_VOTE_PARTYPLAYER_BAN").await;
    assert!(why.ends_with("UserName\x0bAlice"));
    party.boris.send(kick).await;
    message(&mut party.boris, "SMT_CANNOT_VOTE_WAITING_TIME").await;

    // Silence is a no, and the vote about the end closes for everybody.
    party.alice.send(C_DISMISS_PARTY {}).await;
    assert!(
        party
            .alice
            .receive_next::<S_VOTE_DISMISS_PARTY>()
            .await
            .Leader
    );
    for client in [&mut party.boris, &mut party.clara] {
        assert!(!client.receive_next::<S_VOTE_DISMISS_PARTY>().await.Leader);
    }
    party
        .boris
        .send(C_VOTE_DISMISS_PARTY { Agrees: true })
        .await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    let why = message(&mut party.alice, "SMT_REJECT_VOTE_PARTY_DISMISS").await;
    assert!(why.ends_with("UserName\x0bClara"));
    let clara = party.clara.receive_next::<S_CANCEL_VOTE_DISMISS_PARTY>();
    clara.await;

    // With everybody's yes the party ends.
    party.alice.send(C_DISMISS_PARTY {}).await;
    for client in [&mut party.boris, &mut party.clara] {
        client.receive_next::<S_VOTE_DISMISS_PARTY>().await;
        client.send(C_VOTE_DISMISS_PARTY { Agrees: true }).await;
    }
    for client in party.all() {
        client.receive_next::<S_COMPLETE_VOTE>().await;
        client.receive_next::<S_LEAVE_PARTY>().await;
    }
    party.finish().await;
}

#[tokio::test]
async fn a_raid_forms_grants_the_right_to_invite_and_stays_out_of_small_dungeons() {
    let mut party = trio().await;
    // Only the leader can: Boris hears so, Alice does it.
    party.boris.send(C_EXTEND_PARTY { Raid: true }).await;
    message(&mut party.boris, "SMT_PARTY_CANT_YOUR_NOT_PARTYMASTER").await;
    party.alice.send(C_EXTEND_PARTY { Raid: true }).await;
    for client in party.all() {
        let roster = client.receive_next::<S_PARTY_MEMBER_LIST>().await;
        assert_eq!((roster.Raid, roster.MemberLimit), (true, 30));
    }
    // Clara moves to the second group.
    party.alice.send(C_SWAP_PARTY { From: 2, To: 5 }).await;
    let roster = party.boris.receive_next::<S_PARTY_MEMBER_LIST>().await;
    let places: Vec<i32> = roster.Members.iter().map(|member| member.Order).collect();
    assert_eq!(places, [0, 1, 5]);

    // Boris may invite from now on, and everybody sees it.
    let grant = |may| C_CHANGE_PARTY_MEMBER_AUTHORITY {
        ServerId: 2800,
        PlayerId: 2,
        CanInvite: may,
    };
    party.boris.send(grant(true)).await;
    party.alice.send(grant(true)).await;
    for client in party.all() {
        let told = client
            .receive_next::<S_CHANGE_PARTY_MEMBER_AUTHORITY>()
            .await;
        let bytes = told.encode().unwrap();
        assert_eq!(bytes[4..], [0xf0, 0x0a, 0, 0, 2, 0, 0, 0, 1]);
    }

    // The matching window is for parties, and so is a dungeon for five.
    party.alice.send(C_MATCH_ADD::default()).await;
    message(&mut party.alice, "SMT_CANT_DUNGEONMATCHING_RAID").await;
    console(&mut party.alice, "/@teleport 9087 68482 125779 776").await;
    arrive(&mut party.alice).await;
    message(&mut party.alice, "SMT_CANT_ENTER_DUNGEON_UNIONPARTY").await;
    party.finish().await;
}
