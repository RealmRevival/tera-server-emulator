// SPDX-License-Identifier: AGPL-3.0-only
//! Cards: the collection book, presets, sets, rewards and fusion.
use super::*;
use tera_database::Container;

/// Fragments of two motifs in two ranks, and one that no fusion takes.
const ONE: u32 = 300_001;
const TWO: u32 = 300_002;
const FINE_ONE: u32 = 301_001;
const LONELY: u32 = 300_009;
const GIFT: u32 = 69_006;
const TOKEN: u32 = 69_026;
const FUSION: i32 = 103;

/// Two fragments complete a card. The book has two levels, the second from 10 points on. The
/// fusions use the odds of numbers 1 and 3, so the tests look at what holds for every draw.
const CARDS: &str = r#"{
    "Cards":[
      {"Id":1,"Level":0,"Property":1,"Category":1,"Needed":2,"Cost":3,"Points":2,"Superior":301001,"Passivities":[11]},
      {"Id":2,"Level":0,"Property":1,"Category":2,"Needed":2,"Cost":3,"Points":2,"Superior":0,"Passivities":[12]},
      {"Id":9,"Level":0,"Property":2,"Category":9,"Needed":2,"Cost":9,"Points":1,"Superior":0,"Passivities":[]},
      {"Id":101,"Level":1,"Property":1,"Category":1,"Needed":2,"Cost":4,"Points":5,"Superior":0,"Passivities":[13]}],
    "Fragments":{"300001":1,"300002":2,"300009":9,"301001":101},
    "Sets":[{"Id":1,"Categories":[1,2],"Passivities":[14],"Bonuses":[[1,15]]}],
    "Levels":[
      {"Points":0,"MostCost":6,"MostCards":2,"MostAlike":1,"MostSets":1},
      {"Points":10,"MostCost":9,"MostCards":2,"MostAlike":2,"MostSets":1}],
    "Rewards":[{"Id":1,"Points":4,"Item":69006,"Amount":1},{"Id":2,"Points":500,"Item":69006,"Amount":1}],
    "MostPresets":3,"PresetCosts":[100,200],
    "Fusions":[
      {"Id":1,"Kind":"Random","Level":0,"Kinds":2,"Each":1,"Money":10,"Mileage":5,
       "Failure":[300001],"Success":[301001],"Seasons":[]},
      {"Id":3,"Kind":"Same","Level":0,"Kinds":1,"Each":20,"Money":50,"Mileage":1,
       "Failure":[],"Success":[],"Seasons":[]}],
    "Unfusable":[300009],
    "Mileage":{"Full":30,"Item":69026,"Amount":20}}"#;

const PASSIVITIES: &str = r#"[
    {"Id":11,"Type":3,"Method":2,"Value":10,"Condition":0},
    {"Id":12,"Type":3,"Method":2,"Value":20,"Condition":0},
    {"Id":13,"Type":3,"Method":2,"Value":40,"Condition":0},
    {"Id":14,"Type":3,"Method":2,"Value":100,"Condition":0},
    {"Id":15,"Type":3,"Method":2,"Value":1000,"Condition":0}]"#;

const ITEMS: &str = r#"{"equipment":{},"categories":{},"cooldowns":{},
    "max_stacks":{"300001":100,"300002":100,"300009":100,"301001":100,"69006":10,"69026":100}}"#;

fn setup() -> Setup {
    Setup::new()
        .file("cards.json", CARDS)
        .file("passivities.json", PASSIVITIES)
        .file("item_metadata.json", ITEMS)
        .sql("UPDATE characters SET money=1000")
}

fn use_card(owner: i32, item: u32, amount: i32) -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(owner),
        ItemId: item,
        Amount: amount,
        ..Default::default()
    }
}

fn power(frames: &[Vec<u8>]) -> Option<i32> {
    all::<S_PLAYER_STAT_UPDATE>(frames)
        .last()
        .map(|stats| stats.PowerBonus)
}

fn count(db: &Database, owner: i32, item: u32) -> u32 {
    let held = bag(db, owner).into_iter().filter(|held| held.0 == item);
    held.map(|held| held.1).sum()
}

fn mount(preset: i32, card: i32) -> C_MOUNT_CARD {
    C_MOUNT_CARD {
        Preset: preset,
        Card: card,
    }
}

#[tokio::test]
async fn fragments_complete_a_card_whose_bonus_works_while_it_is_worn() {
    let world = setup()
        .bag(1, &[(900, ONE, 0, 5), (901, TWO, 1, 2)])
        .host(2);
    let world = world.await;
    let mut alice = world.alice().await;
    let frames = alice.frames_so_far().await;
    let [book] = &all::<S_CARD_DATA>(&frames)[..] else {
        panic!("the client gets its book once");
    };
    assert_eq!((book.PresetCount, book.Preset, book.Level), (1, 0, 1));
    assert!(book.Cards.is_empty() && book.GameId == player_game_id(1));

    let frames = ask(&mut alice, use_card(1, ONE, 1)).await;
    let news = &all::<S_REGISTER_CARD>(&frames)[0];
    assert_eq!((news.Id, news.Copies, news.Points), (1, 1, 2));
    // Not complete yet.
    let frames = ask(&mut alice, mount(0, 1)).await;
    assert!(all::<S_MOUNT_CARD>(&frames).is_empty());
    // More than it needs stay in the bag.
    let frames = ask(&mut alice, use_card(1, ONE, 99)).await;
    assert_eq!(all::<S_REGISTER_CARD>(&frames)[0].Copies, 2);
    assert_eq!(count(&world.db, 1, ONE), 3);
    let frames = ask(&mut alice, use_card(1, ONE, 1)).await;
    assert!(says(&frames, "SMT_CANT_REGISTER_CARD_MESSAGE"));
    assert_eq!(count(&world.db, 1, ONE), 3);

    let frames = ask(&mut alice, mount(0, 1)).await;
    assert_eq!(all::<S_MOUNT_CARD>(&frames)[0].Card, 1);
    assert_eq!(power(&frames), Some(10));
    // Not twice, not into a preset that is not in use, and not two of a type on the first level.
    ask(&mut alice, use_card(1, TWO, 2)).await;
    for request in [mount(0, 1), mount(1, 2), mount(-1, 2), mount(0, 2)] {
        assert!(ask(&mut alice, request).await.is_empty());
    }
    // The set counts completed cards, worn or not.
    let set = C_ACTIVATE_CARD_COMBINE_LIST { Id: 1 };
    let frames = ask(&mut alice, set).await;
    assert_eq!(all::<S_ACTIVATE_CARD_COMBINE_LIST>(&frames)[0].Id, 1);
    assert_eq!(power(&frames), Some(110));
    let set = C_ACTIVATE_CARD_COMBINE_LIST { Id: 1 };
    assert!(ask(&mut alice, set).await.is_empty());
    let taken = C_UNMOUNT_CARD { Preset: 0, Card: 1 };
    assert_eq!(power(&ask(&mut alice, taken).await), Some(100));
    let off = C_DEACTIVATE_CARD_COMBINE_LIST { Id: 1 };
    assert_eq!(power(&ask(&mut alice, off).await), Some(0));
    ask(&mut alice, mount(0, 1)).await;
    drop(alice);

    // It is there again after the next login.
    let mut alice = world.alice().await;
    let frames = alice.frames_so_far().await;
    let book = &all::<S_CARD_DATA>(&frames)[0];
    let cards: Vec<_> = book.Cards.iter().map(|it| (it.Id, it.Copies)).collect();
    assert_eq!((cards, book.Points), (vec![(1, 2), (2, 2)], 8));
    assert_eq!(book.Presets[0].Cards[0].Id, 1);
    assert_eq!(alice.stats.PowerBonus, 10);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn the_book_gives_levels_rewards_and_presets_to_the_whole_account() {
    let world = setup()
        .bag(1, &[(900, ONE, 0, 2), (901, FINE_ONE, 1, 2)])
        .sql("UPDATE characters SET account_name='first' WHERE id=2")
        .host(2)
        .await;
    let mut alice = world.alice().await;
    let mut anna = TestClient::connect(world.address, "first", 2).await;
    alice.frames_so_far().await;
    anna.frames_so_far().await;
    let reward = |id| C_RECEIVE_COLLECTION_BOOK_REWARD { Book: 7, Id: id };
    assert!(ask(&mut alice, reward(1)).await.is_empty(), "no points yet");
    ask(&mut alice, use_card(1, ONE, 2)).await;
    let frames = ask(&mut alice, use_card(1, FINE_ONE, 2)).await;
    assert_eq!(all::<S_CARD_COLLECTION_BOOK_LEVEL_UP>(&frames)[0].Level, 2);
    let frames = ask(&mut alice, reward(1)).await;
    let taken = &all::<S_RECEIVE_COLLECTION_BOOK_REWARD>(&frames)[0];
    assert_eq!((taken.Book, taken.Id), (7, 1));
    assert_eq!(count(&world.db, 1, GIFT), 1);
    // Once for an account, whoever asks, and not before it is earned.
    assert!(ask(&mut alice, reward(1)).await.is_empty());
    assert!(ask(&mut anna, reward(1)).await.is_empty());
    assert!(ask(&mut alice, reward(2)).await.is_empty());
    assert!(ask(&mut alice, reward(3)).await.is_empty());
    assert_eq!(count(&world.db, 2, GIFT), 0);

    send_empty(&mut alice, opcode::C_REQUEST_INCREASE_CARD_PRESET).await;
    let frames = alice.frames_so_far().await;
    assert_eq!(all::<S_INCREASE_CARD_PRESET>(&frames)[0].PresetCount, 2);
    assert_eq!(world.db.lock().money(1).unwrap(), 900);
    // Anna's client still thinks there is one. She pays nothing and learns what there is.
    send_empty(&mut anna, opcode::C_REQUEST_INCREASE_CARD_PRESET).await;
    let frames = anna.frames_so_far().await;
    assert_eq!(all::<S_CARD_DATA>(&frames)[0].PresetCount, 2);
    assert_eq!(world.db.lock().money(2).unwrap(), 1000);
    let turn = |preset| C_CHANGE_CARD_PRESET { Preset: preset };
    let frames = ask(&mut anna, turn(1)).await;
    assert_eq!(all::<S_CHANGE_CARD_PRESET>(&frames)[0].Preset, 1);
    for wrong in [2, -1] {
        assert!(ask(&mut anna, turn(wrong)).await.is_empty());
    }
    // Each character fills its presets for itself.
    let frames = ask(&mut anna, mount(1, 101)).await;
    assert_eq!(power(&frames), Some(40));
    let frames = ask(&mut alice, mount(0, 1)).await;
    assert_eq!(power(&frames), Some(10));
    drop((alice, anna));
    world.end().await;
}

#[tokio::test]
async fn other_players_can_look_at_the_book() {
    let world = setup().bag(1, &[(900, ONE, 0, 2)]).host(2).await;
    let mut alice = world.alice().await;
    ask(&mut alice, use_card(1, ONE, 2)).await;
    drop(alice);
    let mut boris = world.boris().await;
    boris.frames_so_far().await;
    let asked = |name: &str| C_REQUEST_OTHERS_CARD_DATA {
        Name: name.into(),
        ServerId: 2800,
    };
    let frames = ask(&mut boris, asked("Alice")).await;
    let book = &all::<S_CARD_DATA>(&frames)[0];
    assert_eq!((book.Name.as_str(), book.Points), ("Alice", 4));
    let frames = ask(&mut boris, asked("Nobody")).await;
    assert!(all::<S_CARD_DATA>(&frames).is_empty());
    // A number nobody has shown him says nothing.
    let id = C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID {
        GameId: player_game_id(1),
    };
    assert!(all::<S_CARD_DATA>(&ask(&mut boris, id).await).is_empty());
    drop(boris);
    world.end().await;
}

struct Bench<'a> {
    client: &'a mut TestClient,
    id: i32,
    mode: i32,
}

impl Bench<'_> {
    async fn put(&mut self, slot: i32, item: u32, amount: i32) -> i32 {
        let request = C_RQ_ADD_ITEM_TO_CARD_COMPOSE_CONTRACT {
            ContractId: self.id,
            Mode: self.mode,
            ItemId: item,
            Slot: slot,
            Amount: amount,
            ..Default::default()
        };
        let frames = ask(self.client, request).await;
        all::<S_RP_ADD_ITEM_TO_CARD_COMPOSE_CONTRACT>(&frames)[0].Error
    }

    async fn turn(&mut self, mode: i32) {
        let request = C_RQ_CHANGE_CARD_COMPOSE_CONTRACT_MODE {
            ContractId: self.id,
            Mode: mode,
            ..Default::default()
        };
        let frames = ask(self.client, request).await;
        let now = &all::<S_RP_CHANGE_CARD_COMPOSE_CONTRACT_MODE>(&frames)[0];
        assert_eq!(now.Mode, mode);
        self.mode = mode;
    }

    async fn fuse(&mut self) -> Vec<Vec<u8>> {
        let request = C_RQ_EXECUTE_CARD_COMPOSE_CONTRACT {
            ContractId: self.id,
            Mode: self.mode,
            ..Default::default()
        };
        ask(self.client, request).await
    }
}

async fn open(client: &mut TestClient) -> Bench<'_> {
    let request = C_REQUEST_CONTRACT {
        Type: FUSION,
        ..Default::default()
    };
    let frames = ask(client, request).await;
    let contract = &all::<S_REQUEST_CONTRACT>(&frames)[0];
    assert_eq!(contract.Type, FUSION);
    assert_eq!(all::<S_CARD_COMPOSE_MILEAGE_POINTS>(&frames).len(), 1);
    let id = contract.Id;
    Bench {
        client,
        id,
        mode: 0,
    }
}

#[tokio::test]
async fn fusion_takes_fragments_and_money_and_gives_one_of_its_results() {
    let world = setup()
        .bag(
            1,
            &[(900, ONE, 0, 30), (901, TWO, 1, 3), (902, LONELY, 2, 9)],
        )
        .host(1)
        .await;
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    let mut bench = open(&mut alice).await;
    assert_ne!(bench.put(0, ONE, 1).await, 0, "no kind chosen yet");
    bench.turn(1).await;
    assert_eq!(bench.put(0, ONE, 1).await, 0);
    // Too many, twice the same, not for fusion, another rank, no such slot.
    for (slot, item, amount) in [
        (1, TWO, 2),
        (1, ONE, 1),
        (1, LONELY, 1),
        (1, FINE_ONE, 1),
        (2, TWO, 1),
        (-1, TWO, 1),
    ] {
        assert_ne!(bench.put(slot, item, amount).await, 0, "{slot} {item}");
    }
    // One slot is empty, so nothing happens.
    let frames = bench.fuse().await;
    assert_eq!(
        all::<S_RP_EXECUTE_CARD_COMPOSE_CONTRACT>(&frames)[0].Finished,
        1
    );
    assert_eq!(count(&world.db, 1, ONE), 30);
    assert_eq!(bench.put(1, TWO, 1).await, 0);
    let (mut ones, mut fine, mut points) = (30, 0, 0);
    for left in (0..3).rev() {
        let frames = bench.fuse().await;
        let result = &all::<S_CARD_COMPOSE_REWARDS>(&frames)[0];
        ones -= 1;
        if result.Success {
            assert_eq!(result.ItemId, FINE_ONE);
            fine += result.Amount as u32;
        } else {
            assert_eq!((result.ItemId, result.Amount), (ONE, 1));
            ones += 1;
            points += 10;
        }
        assert_eq!(
            all::<S_CARD_COMPOSE_MILEAGE_POINTS>(&frames)[0].Points,
            points
        );
        // The window empties itself with the last fragment.
        let done = &all::<S_RP_EXECUTE_CARD_COMPOSE_CONTRACT>(&frames)[0];
        assert_eq!(done.Finished, i32::from(left == 0));
        let held = [ONE, TWO, FINE_ONE].map(|item| count(&world.db, 1, item));
        assert_eq!(held, [ones, left, fine]);
    }
    assert_eq!(world.db.lock().money(1).unwrap(), 970);
    let frames = bench.fuse().await;
    assert!(all::<S_CARD_COMPOSE_REWARDS>(&frames).is_empty());

    // Many of one card either become better ones or are gone.
    bench.turn(2).await;
    assert_ne!(bench.put(0, TWO, 20).await, 0, "it has no better rank");
    assert_eq!(bench.put(0, ONE, 20).await, 0);
    let frames = bench.fuse().await;
    let result = &all::<S_CARD_COMPOSE_REWARDS>(&frames)[0];
    assert_eq!(result.Success, result.ItemId == FINE_ONE);
    assert_eq!(count(&world.db, 1, ONE), ones - 20);
    assert_eq!(count(&world.db, 1, FINE_ONE), fine + result.Amount as u32);
    assert_eq!(world.db.lock().money(1).unwrap(), 920);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_fusion_that_cannot_be_paid_or_has_no_room_changes_nothing() {
    let world = setup()
        .bag(1, &[(900, ONE, 0, 9), (901, TWO, 1, 9)])
        .sql("UPDATE characters SET money=9 WHERE id=1")
        .host(1)
        .await;
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    let mut bench = open(&mut alice).await;
    bench.turn(1).await;
    for expected in ["SMT_NOT_ENOUGH_MONEY", "SMT_INVEN_FULL"] {
        assert_eq!(bench.put(0, ONE, 1).await, 0);
        assert_eq!(bench.put(1, TWO, 1).await, 0);
        let frames = bench.fuse().await;
        assert!(says(&frames, expected), "{expected}");
        assert!(all::<S_CARD_COMPOSE_REWARDS>(&frames).is_empty());
        let held = [ONE, TWO].map(|item| count(&world.db, 1, item));
        assert_eq!(held, [9, 9]);
        world
            .sql
            .execute("UPDATE characters SET money=1000 WHERE id=1", [])
            .unwrap();
        for slot in 2..40 {
            world
                .sql
                .execute(
                    "INSERT OR IGNORE INTO inventory_items
                     (character_id,item_id,container,slot,amount) VALUES (1,5,0,?1,1)",
                    [slot],
                )
                .unwrap();
        }
    }
    assert_eq!(world.db.lock().money(1).unwrap(), 1000);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_full_bar_of_mileage_points_gives_tokens_once() {
    let world = setup()
        .sql("INSERT INTO account_card_book (account_name,presets,mileage) VALUES ('first',1,35)")
        .host(1)
        .await;
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    let code = opcode::C_RQ_RECEIVE_CARD_COMPOSE_MILEAGE_POINTS_REWARD;
    for (answers, tokens) in [(1, 20), (0, 20)] {
        send_empty(&mut alice, code).await;
        let frames = alice.frames_so_far().await;
        let given = all::<S_RP_RECEIVE_CARD_COMPOSE_MILEAGE_POINTS_REWARD>(&frames);
        assert_eq!(given.len(), answers);
        assert!(
            given
                .iter()
                .all(|given| given.Error == 0 && given.Points == 5)
        );
        assert_eq!(count(&world.db, 1, TOKEN), tokens);
    }
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn fragments_in_a_trade_stay_where_they_are() {
    let world = setup().bag(1, &[(900, ONE, 0, 5)]).host(2).await;
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    alice.frames_so_far().await;
    boris.frames_so_far().await;
    alice.send(super::trades::ask("boris")).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    let yes = C_ACCEPT_CONTRACT {
        Type: contract.Type,
        Id: contract.Id,
    };
    ask(&mut boris, yes).await;
    let offer = C_ADD_TRADE_BAG {
        Requester: player_game_id(1),
        Target: player_game_id(2),
        Contract: contract.Id,
        Slot: 0,
        Amount: 5,
        ..Default::default()
    };
    let frames = ask(&mut alice, offer).await;
    let shown = all::<S_TRADE_BOX>(&frames);
    assert!(!shown.last().unwrap().RequesterItems.is_empty());
    let frames = ask(&mut alice, use_card(1, ONE, 1)).await;
    assert!(says(&frames, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT"));
    assert_eq!(count(&world.db, 1, ONE), 5);
    assert!(world.db.lock().cards(1).unwrap().copies.is_empty());
    let in_bag = world.db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!(in_bag.len(), 1);
    drop((alice, boris));
    world.end().await;
}

/// A monster of species 8 next to Alice, whose hits are magical, and its answer to who wears
/// card 1: 300,000 magical defence against that species, and a mark when it strikes. Set 1
/// brings another mark. Alice has completed cards 1 and 2 and wears nothing.
fn hunted(species: i32) -> Setup {
    // Species is the last of 28 columns.
    let monster = format!(
        "header\n2054\t1001\t31\t1\t5000\t1\t0\tCaster\t{}\t[]\t{}\t{species}\n",
        ["0"; 12].join("\t"),
        ["0"; 6].join("\t")
    );
    let passivities = r#"[
        {"Id":11,"Type":117,"Method":2,"Value":300000,"Condition":15,"Species":8},
        {"Id":12,"Type":106,"Method":2,"Value":70455,"Condition":15},
        {"Id":14,"Type":106,"Method":2,"Value":70456,"Condition":15}]"#;
    let cards = CARDS.replace(r#""Passivities":[11]"#, r#""Passivities":[11,12]"#);
    let task = |id: i32, next: i32, mark: i32| {
        format!(
            r#"{{"Id":{id},"NextId":{next},"Kind":19,"Objectives":[{{"Targets":[{{"HuntingZoneId":2054,
                "TemplateId":1001}}],"RequiredCount":1,"AbnormalityId":{mark}}}]}}"#
        )
    };
    let quests = format!(
        r#"[{{"QuestId":604,"IsMission":true,"Tasks":[{},{},{{"Id":5,"Kind":1,"Objectives":[
            {{"Targets":[{{"HuntingZoneId":9,"TemplateId":93}}],"RequiredCount":1}}]}}]}}]"#,
        task(3, 4, 70455),
        task(4, 5, 70456)
    );
    Setup::new()
        .file("cards.json", cards)
        .file("passivities.json", passivities)
        .file("item_metadata.json", ITEMS)
        .file("npcs.tsv", monster)
        .file("quests.json", quests)
        .file(
            "abnormalities.json",
            r#"[{"Id":70455,"DurationMs":1500},{"Id":70456,"DurationMs":1500}]"#,
        )
        .file(
            "gameplay.json",
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":2054,"TemplateId":1001},"Name":"Caster","Level":1,
                "MaxHp":5000,"Behavior":{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
                "AttackCooldownMs":500},"Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
        )
        .file(
            "npc_skills.json",
            r#"[{"HuntingZoneId":2054,"TemplateId":1001,"Skills":[{"SkillId":1101,"DurationMs":700,
                "AttackRange":250.0,"TypeFactors":{"Physical":5.0,"Magical":2.0,"DamageType":"Magical"},
                "Impacts":[{"DelayMs":0,"Power":26.0,"Areas":[{"Radius":250.0}]}]}]}]"#,
        )
        .sql(
            "UPDATE characters SET hp=1000000;
             INSERT INTO account_cards (account_name,card_id,copies)
             VALUES ('first',1,2),('first',2,2);",
        )
}

/// The damage of the next hit that is not critical.
async fn struck(client: &mut TestClient) -> i64 {
    loop {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Target == player_game_id(1) && !hit.Crit {
            return hit.Value;
        }
    }
}

/// The step the store has for the quest.
fn step(world: &World) -> i32 {
    let step = "SELECT step FROM character_quests WHERE quest_id=604";
    world.sql.query_row(step, [], |row| row.get(0)).unwrap()
}

const WEARS_THE_CARD: &str =
    "INSERT INTO character_card_presets (character_id,preset,place,card_id) VALUES (1,0,0,1);";
const CHOSE_THE_SET: &str =
    "INSERT INTO account_card_sets (account_name,set_id) VALUES ('first',1);";

#[tokio::test]
async fn a_card_protects_from_one_species_and_not_from_others() {
    // A quarter of what the magical attack brings is left, as with gear of that defence.
    for (species, cards, damage) in [
        (8, "", 231),
        (8, WEARS_THE_CARD, 67),
        (7, WEARS_THE_CARD, 231),
    ] {
        let world = hunted(species).sql(cards).host(1).await;
        let mut alice = world.alice().await;
        assert_eq!(struck(&mut alice).await, damage, "species {species}");
        drop(alice);
        world.end().await;
    }
}

#[tokio::test]
async fn cards_stay_as_they_are_in_a_fight() {
    let world = hunted(8).host(1).await;
    let mut alice = world.alice().await;
    struck(&mut alice).await;
    let frames = ask(&mut alice, mount(0, 1)).await;
    assert!(says(&frames, "SMT_CANNOT_CHANGE_EQUIPPOS_IN_BATTLE"));
    assert!(world.db.lock().cards(1).unwrap().worn().is_empty());
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn the_quest_about_cards_waits_for_the_marks_of_a_card_and_a_set() {
    let both = format!("{WEARS_THE_CARD}{CHOSE_THE_SET}");
    for (cards, reached) in [("", 3), (WEARS_THE_CARD, 4), (both.as_str(), 5)] {
        let world = hunted(8).sql(cards).host(1).await;
        let start = tera_database::QuestStart {
            id: 604,
            step: 3,
            target_count: 1,
        };
        assert!(world.db.lock().accept_quest(1, start).unwrap());
        let mut alice = world.alice().await;
        for _ in 0..4 {
            struck(&mut alice).await;
        }
        ping_through(&mut alice).await;
        assert_eq!(step(&world), reached);
        drop(alice);
        world.end().await;
    }
}
