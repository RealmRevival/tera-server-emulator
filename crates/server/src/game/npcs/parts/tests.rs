// SPDX-License-Identifier: AGPL-3.0-only

use tera_datacenter::HitCylinder;
use tokio::sync::mpsc::{Receiver, channel};

use super::super::events::tests::{BOSS, ZONE, catalog_with, player};
use super::*;

const SPACE: WorldSpace = WorldSpace::Shared(ZONE);
/// Vergos on two legs: each is a part with 31,500,000 HP.
const VERGOS: QuestNpc = QuestNpc {
    hunting_zone_id: 950,
    template_id: 3000,
};
const LEG: i64 = 31_500_000;
const WORLD: &str = r#"{"dungeonEvents": [
    {"zoneId": 9088, "trigger": {"npcPartBreak": {"npc": {"huntingZoneId": 950,
        "templateId": 3000}, "part": 1, "stage": 1}}, "repeat": true, "tasks": [
        {"action": {"message": {"text": "leg", "style": 42}}}]}]}"#;

struct Fight {
    registry: NpcRegistry,
    players: Players,
    inbox: Receiver<Vec<u8>>,
    boss: u64,
}

impl Fight {
    fn new() -> Self {
        let catalog = Arc::new(catalog_with(WORLD));
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(SPACE, &catalog);
        let boss = {
            let mut npcs = registry.npcs.values();
            npcs.find(|npc| npc.template.key == BOSS).unwrap().game_id
        };
        let npc = registry.npcs.get_mut(&boss).unwrap();
        npc.template.key = VERGOS;
        (npc.hp, npc.max_hp) = (2 * LEG, 2 * LEG);
        let leg = |distance: f32| HitCylinder {
            radius: 100.0,
            angle: 0.0,
            distance,
            z: 0.0,
            height: 200.0,
        };
        npc.heading = 0;
        npc.template.hit_cylinders = vec![leg(600.0), leg(-600.0)];
        let (mailbox, inbox) = channel(256);
        let players = Players::default();
        let one = player(&registry, mailbox, channel(64).0);
        players.lock().players.insert(1, one);
        Self {
            registry,
            players,
            inbox,
            boss,
        }
    }

    fn leg(&mut self, open: bool) {
        let at = EventNpcPart {
            npc: tera_datacenter::EventNpc {
                hunting_zone_id: 950,
                template_id: 3000,
            },
            part: 1,
            stage: 1,
        };
        let online = self.players.lock();
        self.registry.open_part(&online, SPACE.into(), &at, open);
    }

    /// Strikes from `x` units before the boss. Returns what the boss and the part lost.
    fn strike(&mut self, x: f32, damage: i64) -> (i64, i64) {
        let [bx, y, z] = self.registry.npcs[&self.boss].xyz;
        let source = AggroSource {
            char_id: 1,
            party: None,
            xyz: [bx + x, y, z],
            skill_categories: &[],
            scale: 1.0,
            effect: None,
        };
        let hit = self
            .registry
            .apply_attack_damage(SPACE, self.boss, &source, damage);
        let hit = hit.unwrap();
        assert!(hit.landed);
        (hit.applied_damage, hit.part_damage)
    }

    fn heard<P: Packet>(&mut self) -> Vec<P> {
        let online = self.players.lock();
        self.registry.settle_parts(&online);
        drop(online);
        std::iter::from_fn(|| self.inbox.try_recv().ok())
            .filter(|frame| frame[2..4] == P::OPCODE.to_le_bytes())
            .map(|frame| P::decode(&frame).unwrap())
            .collect()
    }
}

#[test]
fn an_open_part_takes_the_strikes_at_its_body_until_it_breaks() {
    let mut fight = Fight::new();
    assert_eq!(fight.strike(900.0, 10), (10, 0), "no part is open");
    fight.leg(true);
    assert!(fight.heard::<S_NPC_PART_BREAK_ACTIVE>()[0].Active);
    assert_eq!(fight.strike(-900.0, 10), (10, 0), "the other leg");
    assert_eq!(fight.strike(900.0, LEG - 1), (0, LEG - 1));
    assert!(fight.heard::<S_NPC_PARTIAL_DESTRUCT>().is_empty());
    assert_eq!(fight.strike(900.0, 5), (0, 5));
    assert_eq!(fight.registry.events.broken_parts.len(), 1);
    let broken = fight.heard::<S_NPC_PARTIAL_DESTRUCT>();
    assert_eq!((broken[0].Part, broken[0].Stage), (1, 1));
    // Once broken, the leg protects the boss no more, and who comes later sees it.
    assert_eq!(fight.strike(900.0, 10), (10, 0));
    let parts = fight.registry.npcs[&fight.boss].spawn_packet().Parts;
    let told: Vec<_> = parts.iter().map(|part| (part.Id, part.Broken)).collect();
    assert_eq!(told, [(1, 1), (2, 0)]);
}

#[test]
fn a_broken_part_starts_its_events_and_a_closed_one_is_whole_again() {
    let mut fight = Fight::new();
    fight.leg(true);
    fight.strike(900.0, LEG - 1);
    fight.leg(false);
    assert_eq!(fight.strike(900.0, 10), (10, 0));
    fight.leg(true);
    assert_eq!(fight.strike(900.0, LEG - 1), (0, LEG - 1));
    fight.strike(900.0, 1);
    let usage = crate::fallbacks::Usage::default();
    fight.registry.tick(&fight.players, &usage, None);
    let said = fight.heard::<S_DUNGEON_EVENT_MESSAGE>();
    assert_eq!(said.iter().filter(|it| it.Message == "leg").count(), 1);
}
