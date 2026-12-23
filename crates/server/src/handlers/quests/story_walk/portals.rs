// SPDX-License-Identifier: AGPL-3.0-only
//! Goes into the last dungeons by their teleportals, to the last boss, and out again.

use super::{walker::Place, *};

fn npc(hunting_zone_id: u16, template_id: u32) -> QuestNpc {
    QuestNpc {
        hunting_zone_id,
        template_id,
    }
}

impl Walker {
    /// Takes the first way that the teleportal `portal` offers. Returns the map it leads to.
    async fn ride(&mut self, portal: QuestNpc) -> Result<i32, String> {
        self.ride_to(portal, 1).await
    }

    /// Takes the way at `place` in the list of the teleportal `portal`.
    async fn ride_to(&mut self, portal: QuestNpc, place: u32) -> Result<i32, String> {
        let before = self.visit.location().0;
        // An event may have brought it, and then no list of places knows it.
        let actor = match self.find(portal) {
            Some((actor, xyz)) => {
                self.go((before, xyz)).await?;
                actor
            }
            None => self.approach(portal).await?,
        };
        // Some lead to another place of the same map. Whoever a dungeon refuses is put beside
        // its entrance, which is no ride.
        let (map, from) = self.visit.location();
        let rode = |(now, xyz): Place| {
            let far = from
                .iter()
                .zip(xyz)
                .any(|(from, to)| (from - to).abs() > 1_000.0);
            now != map || far
        };
        self.contact(actor).await;
        // Its menu, then the list of places.
        for index in [1, place, place] {
            self.settle().await;
            if rode(self.visit.location()) {
                break;
            }
            let Some(page) = self.dialog.take() else {
                break;
            };
            let choice = C_DIALOG {
                Id: page.Id,
                Index: index,
                ..Default::default()
            };
            self.say(opcode::C_DIALOG, &choice.encode().unwrap()).await;
        }
        self.settle().await;
        let now = self.visit.location();
        let reason = self.chat.last().cloned().unwrap_or_default();
        rode(now).then_some(now.0).ok_or_else(|| {
            let (zone, id) = (portal.hunting_zone_id, portal.template_id);
            format!("{zone}:{id} leads nowhere: {reason}")
        })
    }

    /// Dies where it stands and returns to the revive point.
    async fn fall(&mut self) {
        let online = self.visit.online().clone();
        online.lock().players.get_mut(&1).unwrap().hp = 0;
        assert!(self.visit.settle_death());
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let frames = crate::combat::return_and_revive(db, catalog, &mut self.visit).await;
        self.read(frames.unwrap());
        self.settle().await;
        assert!(self.visit.vitals().hp > 0);
    }

    /// Lets `seconds` pass in the world, most of them at once.
    async fn pass(&mut self, seconds: u64) {
        self.simulate_ticks(1).await;
        self.now += std::time::Duration::from_secs(seconds);
        self.simulate_ticks(3).await;
    }

    /// The life `npc` has left, if it is there and alive.
    fn life(&self, npc: QuestNpc) -> Option<(i64, i64)> {
        let (id, _) = self.find(npc)?;
        let life = self.npcs.lock().npc_hp(self.visit.world_space(), id);
        life.map(|(hp, most, _)| (hp, most))
    }

    /// Wounds the boss `npc`, dies and comes back by `portal`: the boss is whole again.
    async fn lose_to(&mut self, npc: QuestNpc, portal: QuestNpc, outside: i32) {
        let zone = self.visit.location().0;
        self.approach(npc).await.unwrap();
        let xyz = self.visit.location().1;
        let (_, most) = self.life(npc).unwrap();
        assert!(self.strike(xyz, most / 2) > 0);
        self.simulate(1, |_| false).await;
        assert!(self.life(npc).unwrap().0 < most, "it is wounded");
        self.fall().await;
        assert_eq!(self.visit.location().0, outside, "nobody gets up beside it");
        self.pass(20).await;
        assert_eq!(self.ride(portal).await, Ok(zone));
        self.approach(npc).await.unwrap();
        assert_eq!(self.life(npc), Some((most, most)), "a lost fight is lost");
    }

    /// Every stretch the walker went on the map `zone` has to be open on foot.
    fn walked(&self, zone: i32) {
        let Some(geometry) = std::env::var_os("TERA_STORY_GEOMETRY") else {
            println!("without TERA_STORY_GEOMETRY nobody knows whether {zone} is open on foot");
            return;
        };
        let geometry = std::path::Path::new(&geometry);
        let barred = ways::barred(geometry, &self.catalog, &self.ways, zone);
        let stretches = self.ways.iter().filter(|way| way.to.0 == zone).count();
        println!("{zone}: {stretches} stretches, {} barred", barred.len());
        assert!(barred.is_empty(), "{barred:#?}");
    }
}

/// The Hall of the Argon Queen: by the teleportal of Val Kaeli to the start, on foot to the boss,
/// and out by the teleportal that her death brings. A lost fight, a stay after the clear and a
/// second run.
#[test]
#[ignore = "requires a local GF catalog"]
fn the_hall_of_the_argon_queen_can_be_entered_cleared_and_left() {
    const HALL: i32 = 3047;
    const OUTSIDE: i32 = 8001;
    let catalog = load_catalog();
    let ways = (
        Arc::new(placements(&catalog)),
        Arc::new(BTreeSet::from([HALL, OUTSIDE, 7031])),
    );
    let dir = tempfile::tempdir().unwrap();
    run(async move {
        let [gate, queen] = [npc(50, 1501), npc(3047, 1000)];
        let [entrance, way_out] = [npc(3047, 1501), npc(3047, 1502)];
        // +8 is not enough for its item level.
        let mut walker = gear::dressed(&catalog, ways, dir.path(), (0, 70, 8)).await;
        assert!(walker.ride(gate).await.is_err());
        assert_eq!(walker.visit.location().0, OUTSIDE);
        walker.enchant_all(9).await;
        assert_eq!(walker.ride(gate).await, Ok(HALL));
        let start = tera_assets::dungeon_place(HALL).unwrap().start.unwrap().0;
        assert_eq!(walker.visit.location().1, start);
        let coins = walker.visit.purse.coins.amount;
        // Out and in again before anything has happened.
        assert_eq!(walker.ride(entrance).await, Ok(OUTSIDE));
        assert_eq!(walker.ride(gate).await, Ok(HALL));
        assert!(walker.find(way_out).is_none(), "she lives");

        walker.lose_to(queen, gate, OUTSIDE).await;
        walker.kill(queen).await.unwrap();
        walker.simulate(3, |_| false).await;
        assert_eq!(walker.visit.purse.coins.amount, coins - 265, "one run");
        assert!(walker.find(way_out).is_some(), "a way out beside her");
        // She does not come back in this run.
        walker.pass(60).await;
        assert!(walker.life(queen).is_none());
        assert_eq!(walker.ride(way_out).await, Ok(OUTSIDE));
        assert_eq!(walker.ride(gate).await, Ok(HALL));
        let hers = walker.places_of(queen)[0];
        walker.go(hers).await.unwrap();
        assert!(walker.life(queen).is_none());
        // Whoever stays is led out, although nobody else is there to wait for it.
        walker.pass(301).await;
        assert_eq!(walker.visit.location().0, OUTSIDE);

        // The next run has her again and is paid again.
        walker.pass(5).await;
        assert_eq!(walker.ride(gate).await, Ok(HALL));
        assert!(walker.find(way_out).is_none());
        walker.kill(queen).await.unwrap();
        walker.simulate(3, |_| false).await;
        assert_eq!(walker.visit.purse.coins.amount, coins - 2 * 265);
        assert_eq!(walker.ride(way_out).await, Ok(OUTSIDE));
        assert_eq!(walker.blocks, [""; 0]);
        walker.walked(HALL);
    });
}

/// Both Ice Thrones: by the teleportal outside to the start, to Kethro, by the one that his death
/// brings to Hellen, and out by the one that hers brings.
#[test]
#[ignore = "requires a local GF catalog"]
fn the_ice_thrones_can_be_entered_cleared_and_left() {
    const OUTSIDE: i32 = 7012;
    let catalog = load_catalog();
    let mut places = placements(&catalog);
    for throne in [3109, 3209] {
        // An event brings Kethro, and no list of places knows such NPCs.
        let kethro = (i32::from(throne), [11_266.0, 160_242.0, 3_699.0]);
        places.insert(npc(throne, 1_000), vec![kethro]);
    }
    let places = Arc::new(places);
    // The place in the list of the teleportal, the enchant that is too little and the one that does.
    for (throne, place, too_low, enough) in [(3109, 1, 5, 6), (3209, 2, 7, 8)] {
        let maps = Arc::new(BTreeSet::from([throne, OUTSIDE, 7031]));
        let (catalog, ways) = (catalog.clone(), (places.clone(), maps));
        let dir = tempfile::tempdir().unwrap();
        run(async move {
            let own = |template| npc(throne as u16, template);
            let gate = npc(34, 40_200);
            let mut walker = gear::dressed(&catalog, ways, dir.path(), (0, 70, too_low)).await;
            assert!(walker.ride_to(gate, place).await.is_err(), "{throne}");
            assert_eq!(walker.visit.location().0, OUTSIDE);
            walker.enchant_all(enough).await;
            assert_eq!(walker.ride_to(gate, place).await, Ok(throne));
            let start = tera_assets::dungeon_place(throne).unwrap().start.unwrap().0;
            assert_eq!(walker.visit.location().1, start);
            let coins = walker.visit.purse.coins.amount;

            assert!(walker.find(own(1_501)).is_some(), "the way back");
            walker.simulate(2, |_| false).await;
            assert!(walker.find(own(1_503)).is_none(), "Kethro lives");
            assert_eq!(walker.ride(own(1_502)).await, Ok(throne));
            assert_eq!(walker.visit.location().1, [11_255.0, 159_500.0, 3_700.0]);
            assert!(walker.find(own(1_000)).is_some(), "Kethro waits");
            walker.kill(own(1_000)).await.unwrap();
            walker.simulate(3, |_| false).await;
            assert!(walker.find(own(1_502)).is_none(), "Kethro is dead");

            walker.go((throne, start)).await.unwrap();
            walker.simulate(2, |_| false).await;
            assert_eq!(walker.ride(own(1_503)).await, Ok(throne));
            assert_eq!(walker.visit.location().1, [6_301.0, 164_058.0, 4_243.0]);
            walker.kill(own(2_000)).await.unwrap();
            walker.simulate(3, |_| false).await;
            let price = catalog.adventure_coins.price(throne);
            assert_eq!(walker.visit.purse.coins.amount, coins - price);
            // The way out that Hellen's death brings, and not the one at the entrance.
            let beside = walker.find(own(1_501)).expect("the way out").1;
            assert!((beside[0] - 4_314.0).abs() < 50.0, "{beside:?}");
            assert_eq!(walker.ride(own(1_501)).await, Ok(OUTSIDE));
            assert_eq!(walker.blocks, [""; 0], "{throne}");
        });
    }
}
