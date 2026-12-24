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
        let actor = match self.nearest(portal) {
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

    /// The nearest `npc` in sight. Some portals stand in several rooms.
    fn nearest(&self, npc: QuestNpc) -> Option<(u64, [f32; 3])> {
        let (space, here) = (self.visit.world_space(), self.visit.location().1);
        let npcs = self.npcs.lock();
        let seen = self.seen.iter().filter(|(_, (key, _))| *key == npc);
        seen.filter_map(|(&id, _)| Some((id, npcs.npc_position(space, id)?)))
            .min_by(|(_, a), (_, b)| {
                let far = |at: &[f32; 3]| crate::npcs::dist_sq_2d(*at, here);
                far(a).total_cmp(&far(b))
            })
    }

    /// Whether `npc` stands anywhere on the map of the player, seen or not.
    fn stands(&self, npc: QuestNpc) -> bool {
        let space = self.visit.world_space();
        self.npcs.lock().whereabouts(space, npc).is_some()
    }

    /// Whether `npc` stands within `reach` of the player.
    fn beside(&self, npc: QuestNpc, reach: f32) -> bool {
        let here = self.visit.location().1;
        let near = self.nearest(npc);
        near.is_some_and(|(_, at)| crate::npcs::dist_sq_2d(at, here) <= reach * reach)
    }

    /// Wounds the boss `npc`, dies and comes back by the ways `back`, each with its place in the
    /// list of its portal: the boss is whole again.
    async fn lose_to(&mut self, npc: QuestNpc, back: &[(QuestNpc, u32)], outside: i32) {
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
        for &(portal, place) in back {
            assert_eq!(self.ride_to(portal, place).await, Ok(zone));
        }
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

        walker.lose_to(queen, &[(gate, 1)], OUTSIDE).await;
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
        // The cleared dungeon stays open to those who are in it, and she stays dead.
        walker.pass(301).await;
        assert_eq!(walker.visit.location().0, HALL);
        assert!(walker.life(queen).is_none());
        assert_eq!(walker.ride(way_out).await, Ok(OUTSIDE));

        // The next run begins with a reset, has her again and is paid again.
        walker.reset_dungeons().await;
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

/// Both Ice Thrones, room by room: a portal leads to Kethro and, once Kethro is dead, one from the
/// room and one from the entrance to Hellen. Every room has a way out at any time. Lost fights, a
/// relog between the bosses, a stay after the clear and a second run.
#[test]
#[ignore = "requires a local GF catalog"]
fn the_ice_thrones_can_be_entered_cleared_and_left() {
    const OUTSIDE: i32 = 7012;
    /// Farther than from any arrival to the portals of its room, nearer than to the next room.
    const ROOM: f32 = 900.0;
    let catalog = load_catalog();
    let mut places = placements(&catalog);
    for throne in [3109, 3209] {
        // Events bring both, and no list of places knows such NPCs.
        for (boss, xyz) in [
            (1_000, [11_266.0, 160_242.0, 3_699.0]),
            (2_000, [4_907.0, 164_060.0, 4_260.0]),
        ] {
            places.insert(npc(throne, boss), vec![(i32::from(throne), xyz)]);
        }
    }
    let places = Arc::new(places);
    // The place in the list of the teleportal, the enchant that is too little and the one that does.
    for (throne, place, too_low, enough) in [(3109, 1, 5, 6), (3209, 2, 7, 8)] {
        let maps = Arc::new(BTreeSet::from([throne, OUTSIDE, 7031]));
        let (catalog, ways) = (catalog.clone(), (places.clone(), maps));
        let dir = tempfile::tempdir().unwrap();
        run(async move {
            let own = |template| npc(throne as u16, template);
            let [kethro, hellen] = [own(1_000), own(2_000)];
            let [out, to_kethro, to_hellen] = [own(1_501), own(1_502), own(1_503)];
            let gate = npc(34, 40_200);
            let mut walker = gear::dressed(&catalog, ways, dir.path(), (0, 70, too_low)).await;
            assert!(walker.ride_to(gate, place).await.is_err(), "{throne}");
            assert_eq!(walker.visit.location().0, OUTSIDE);
            walker.enchant_all(enough).await;
            assert_eq!(walker.ride_to(gate, place).await, Ok(throne));
            let start = tera_assets::dungeon_place(throne).unwrap().start.unwrap().0;
            assert_eq!(walker.visit.location().1, start);
            let coins = walker.visit.purse.coins.amount;
            let price = catalog.adventure_coins.price(throne);
            walker.simulate(2, |_| false).await;
            assert!(walker.beside(out, ROOM) && walker.beside(to_kethro, ROOM));
            assert!(!walker.beside(to_hellen, ROOM), "Kethro lives");

            assert_eq!(walker.ride(to_kethro).await, Ok(throne));
            walker.simulate(1, |_| false).await;
            assert!(walker.beside(out, ROOM), "a way out of the room");
            assert!(!walker.beside(to_hellen, ROOM), "Kethro lives");
            assert_eq!(walker.ride(out).await, Ok(OUTSIDE));
            let to_room = [(gate, place), (to_kethro, 1)];
            for (portal, place) in to_room {
                assert_eq!(walker.ride_to(portal, place).await, Ok(throne));
            }
            walker.lose_to(kethro, &to_room, OUTSIDE).await;
            // Whoever got past Kethro would find nobody.
            assert!(!walker.stands(hellen), "Kethro lives");
            walker.kill(kethro).await.unwrap();
            walker.simulate(3, |_| false).await;
            assert!(walker.stands(hellen), "Kethro's death brings her");
            assert!(walker.beside(out, ROOM) && walker.beside(to_hellen, ROOM));

            let mut walker = walker.relog().await;
            assert_eq!(walker.visit.location().0, throne, "the run goes on");
            walker.simulate(1, |_| false).await;
            assert!(walker.life(kethro).is_none() && walker.stands(hellen));
            assert_eq!(walker.ride(to_hellen).await, Ok(throne));
            walker.simulate(1, |_| false).await;
            // Nor does a death between the fights lose her.
            walker.fall().await;
            assert_eq!(walker.visit.location().0, OUTSIDE);
            walker.pass(20).await;
            for (portal, place) in [(gate, place), (to_hellen, 1)] {
                assert_eq!(walker.ride_to(portal, place).await, Ok(throne));
            }
            assert!(walker.stands(hellen) && !walker.stands(kethro));
            assert!(
                walker.beside(out, ROOM),
                "a way out of the hall while she lives"
            );
            assert_eq!(walker.ride(out).await, Ok(OUTSIDE));
            // From the entrance straight to her: Kethro stays dead in this run.
            let to_hall = [(gate, place), (to_hellen, 1)];
            for (portal, place) in to_hall {
                assert_eq!(walker.ride_to(portal, place).await, Ok(throne));
            }
            walker.lose_to(hellen, &to_hall, OUTSIDE).await;
            walker.kill(hellen).await.unwrap();
            walker.simulate(3, |_| false).await;
            assert_eq!(walker.visit.purse.coins.amount, coins - price, "one run");
            walker.pass(60).await;
            assert!(walker.life(hellen).is_none(), "she stays dead");
            assert_eq!(walker.ride(out).await, Ok(OUTSIDE));
            // Whoever comes back to the cleared dungeon may stay, and finds nobody.
            assert_eq!(walker.ride_to(gate, place).await, Ok(throne));
            walker.pass(301).await;
            assert_eq!(walker.visit.location().0, throne);
            assert!(!walker.stands(kethro) && !walker.stands(hellen));
            assert_eq!(walker.ride(out).await, Ok(OUTSIDE));

            walker.reset_dungeons().await;
            assert_eq!(walker.ride_to(gate, place).await, Ok(throne));
            walker.simulate(2, |_| false).await;
            assert!(
                !walker.beside(to_hellen, ROOM),
                "a new run begins with Kethro"
            );
            assert!(walker.stands(kethro) && !walker.stands(hellen));
            assert_eq!(walker.ride(to_kethro).await, Ok(throne));
            walker.kill(kethro).await.unwrap();
            walker.simulate(3, |_| false).await;
            assert_eq!(walker.ride(to_hellen).await, Ok(throne));
            walker.kill(hellen).await.unwrap();
            walker.simulate(3, |_| false).await;
            assert_eq!(walker.visit.purse.coins.amount, coins - 2 * price);
            assert_eq!(walker.ride(out).await, Ok(OUTSIDE));
            assert_eq!(walker.blocks, [""; 0], "{throne}");
            walker.walked(throne);
            // One drops into Kethro's room. Without a portal nobody would get out again.
            let room = walker.places_of(kethro)[0].1;
            if let Some(geometry) = std::env::var_os("TERA_STORY_GEOMETRY") {
                let geometry = std::path::Path::new(&geometry);
                let walks = |stretch| ways::walks(geometry, &catalog, throne, stretch);
                assert!(walks([start, room]) && !walks([room, start]));
            }
        });
    }
}

/// Kezzel's Gorge: by the teleportal outside to the start, on foot to the boss and out again. The
/// barricades that close the way behind the party when the fight begins are gone after a lost and
/// after a won one.
#[test]
#[ignore = "requires a local GF catalog"]
fn kezzels_gorge_can_be_entered_cleared_and_left() {
    const GORGE: i32 = 9053;
    const OUTSIDE: i32 = 7013;
    let catalog = load_catalog();
    let ways = (
        Arc::new(placements(&catalog)),
        Arc::new(BTreeSet::from([GORGE, OUTSIDE, 7031])),
    );
    let dir = tempfile::tempdir().unwrap();
    run(async move {
        let [gate, kezzel] = [npc(75, 1501), npc(453, 999)];
        let [out, barricade] = [npc(453, 1501), npc(453, 300)];
        // The gear is enough for it, level 65 is not.
        let mut walker = gear::dressed(&catalog, ways, dir.path(), (0, 65, 0)).await;
        let refused = walker.ride(gate).await.unwrap_err();
        assert!(refused.contains("needs level 68"), "{refused}");
        assert_eq!(walker.visit.location().0, OUTSIDE);
        walker.reach_level(gear::BARAKAS, 68).await;
        assert_eq!(walker.ride(gate).await, Ok(GORGE));
        let start = tera_assets::dungeon_place(GORGE).unwrap().start.unwrap().0;
        assert_eq!(walker.visit.location().1, start);
        let coins = walker.visit.purse.coins.amount;
        let price = catalog.adventure_coins.price(GORGE);
        walker.simulate(1, |_| false).await;
        assert!(walker.beside(out, 900.0), "a way out at the start");
        assert_eq!(walker.ride(out).await, Ok(OUTSIDE));
        assert_eq!(walker.ride(gate).await, Ok(GORGE));
        assert!(!walker.stands(barricade));

        // The barricades rise behind whoever fights.
        walker.approach(kezzel).await.unwrap();
        let xyz = walker.visit.location().1;
        let (_, most) = walker.life(kezzel).unwrap();
        assert!(walker.strike(xyz, most / 20) > 0);
        walker.simulate(8, |_| false).await;
        assert!(walker.stands(barricade), "nobody runs from the fight");
        walker.fall().await;
        assert_eq!(walker.visit.location().0, OUTSIDE);
        walker.pass(20).await;
        assert!(!walker.stands(barricade), "nobody could come back to him");
        assert_eq!(walker.ride(gate).await, Ok(GORGE));
        walker.lose_to(kezzel, &[(gate, 1)], OUTSIDE).await;
        // A lost connection in there keeps the place and the run.
        let mut walker = walker.relog().await;
        assert_eq!(walker.visit.location().0, GORGE);
        assert!(walker.stands(kezzel));

        walker.kill(kezzel).await.unwrap();
        walker.simulate(8, |_| false).await;
        assert_eq!(walker.visit.purse.coins.amount, coins - price, "one run");
        assert!(!walker.stands(barricade) && walker.beside(out, 900.0));
        walker.pass(60).await;
        assert!(walker.life(kezzel).is_none(), "he stays dead");
        let mut walker = walker.relog().await;
        assert_eq!(walker.visit.location().0, GORGE, "the run goes on");
        assert_eq!(walker.ride(out).await, Ok(OUTSIDE));
        // Whoever comes back to the cleared dungeon may stay, and finds nobody.
        assert_eq!(walker.ride(gate).await, Ok(GORGE));
        walker.pass(301).await;
        assert_eq!(walker.visit.location().0, GORGE);
        assert!(!walker.stands(kezzel));
        assert_eq!(walker.ride(out).await, Ok(OUTSIDE));

        walker.reset_dungeons().await;
        assert_eq!(walker.ride(gate).await, Ok(GORGE));
        walker.kill(kezzel).await.unwrap();
        walker.simulate(3, |_| false).await;
        assert_eq!(walker.visit.purse.coins.amount, coins - 2 * price);
        assert_eq!(walker.ride(out).await, Ok(OUTSIDE));
        assert_eq!(walker.blocks, [""; 0]);
        walker.walked(GORGE);
    });
}
