// SPDX-License-Identifier: AGPL-3.0-only
//! Goes into the last dungeons by their teleportals, to the last boss, and out again.

use super::*;

fn npc(hunting_zone_id: u16, template_id: u32) -> QuestNpc {
    QuestNpc {
        hunting_zone_id,
        template_id,
    }
}

impl Walker {
    /// Takes the first way that the teleportal `portal` offers.
    async fn ride(&mut self, portal: QuestNpc) -> Result<i32, String> {
        let before = self.visit.location().0;
        // An event may have brought it, and then no list of places knows it.
        let actor = match self.find(portal) {
            Some((actor, xyz)) => {
                self.go((before, xyz)).await?;
                actor
            }
            None => self.approach(portal).await?,
        };
        let before = self.visit.location().0;
        self.contact(actor).await;
        // Its menu, then the list of places.
        for _ in 0..3 {
            self.settle().await;
            if self.visit.location().0 != before {
                break;
            }
            let Some(page) = self.dialog.take() else {
                break;
            };
            let choice = C_DIALOG {
                Id: page.Id,
                Index: 1,
                ..Default::default()
            };
            self.say(opcode::C_DIALOG, &choice.encode().unwrap()).await;
        }
        self.settle().await;
        let now = self.visit.location().0;
        let reason = self.chat.last().cloned().unwrap_or_default();
        (now != before).then_some(now).ok_or_else(|| {
            let (zone, id) = (portal.hunting_zone_id, portal.template_id);
            format!("{zone}:{id} leads nowhere: {reason}")
        })
    }
}

/// The Hall of the Argon Queen: by the teleportal of Val Kaeli to the start, over the way to the
/// boss, and out by the teleportal that her death brings.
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
        // +8 is not enough for its item level.
        let mut walker = gear::dressed(&catalog, ways, dir.path(), (0, 70, 8)).await;
        assert!(walker.ride(npc(50, 1501)).await.is_err());
        assert_eq!(walker.visit.location().0, OUTSIDE);
        walker.enchant_all(9).await;
        assert_eq!(walker.ride(npc(50, 1501)).await, Ok(HALL));
        let start = tera_assets::dungeon_place(HALL).unwrap().start.unwrap().0;
        assert_eq!(walker.visit.location().1, start);
        let coins = walker.visit.purse.coins.amount;

        assert!(walker.find(npc(3047, 1501)).is_some(), "the way back");
        assert!(walker.find(npc(3047, 1502)).is_none(), "she lives");
        walker.kill(npc(3047, 1000)).await.unwrap();
        walker.simulate(3, |_| false).await;
        assert_eq!(walker.visit.purse.coins.amount, coins - 265);
        assert_eq!(walker.ride(npc(3047, 1502)).await, Ok(OUTSIDE));
        assert_eq!(walker.blocks, [""; 0]);
    });
}
