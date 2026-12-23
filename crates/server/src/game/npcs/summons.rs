// SPDX-License-Identifier: AGPL-3.0-only
//! AI `dynamicSpawn` works: party members an NPC summons around itself or its target, after
//! each member's delay. Summons never respawn, start fighting the summoner's target, and those
//! authored to leave with their summoner despawn when it dies.

use super::*;
use crate::online::WorkEvent;
use tera_datacenter::{NpcAiSpawnMember, NpcSpawn};

/// Who summoned an NPC.
#[derive(Clone, Copy)]
pub(super) struct Summoner {
    pub(super) id: u64,
    /// `despawnByOwnerDeath`.
    pub(super) leaves_with_owner: bool,
}

/// A member waiting for its delay.
pub(super) struct PendingSummon {
    due: Instant,
    space: WorldSpace,
    summoner: u64,
    member: NpcAiSpawnMember,
    anchor: [f32; 3],
    heading: i16,
    target: Option<i32>,
}

impl NpcRegistry {
    /// Queues the members of the group `group` that `summoner`'s AI started.
    pub(super) fn queue_summons(
        &mut self,
        online: &Online,
        summoner: u64,
        group: u32,
        now: Instant,
    ) {
        let Some(npc) = self.npcs.get(&summoner) else {
            return;
        };
        let Some(spawn) = npc
            .template
            .behavior
            .combat_ai
            .as_ref()
            .and_then(|ai| ai.spawn(group))
        else {
            return;
        };
        let target = npc.aggro_target;
        let target_pose = target
            .and_then(|id| online.players.get(&id))
            .map(|player| ([player.x, player.y, player.z], player.heading));
        for member in &spawn.members {
            let (anchor, heading) = match target_pose {
                Some(pose) if member.at_target => pose,
                _ => (npc.xyz, npc.heading),
            };
            self.summons.push(PendingSummon {
                due: now + Duration::from_millis(u64::from(member.delay_ms)),
                space: npc.space,
                summoner,
                member: *member,
                anchor,
                heading,
                target,
            });
        }
    }

    /// Places the due summons of living summoners and dismisses the summons whose summoner
    /// died.
    pub(super) fn update_summons(&mut self, online: &mut Online, now: Instant) {
        let mut changed = HashSet::new();
        if !self.summons.is_empty()
            && let Some(catalog) = self.catalog.clone()
        {
            let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.summons)
                .into_iter()
                .partition(|summon| summon.due <= now);
            self.summons = waiting;
            for summon in due {
                let owner = self.npcs.get(&summon.summoner);
                let Some((territory, party)) = owner
                    .filter(|owner| owner.alive)
                    .map(|owner| (owner.event_territory, owner.event_party))
                else {
                    continue;
                };
                let spawn = NpcSpawn {
                    zone_id: summon.space.zone_id(),
                    npc: summon.member.npc.key(),
                    xyz: summon_position(summon.anchor, summon.heading, &summon.member),
                    heading: summon.heading,
                    passive: false,
                    patrol_points: Vec::new(),
                };
                if let Some(npc) = self.insert_spawn(summon.space, &catalog, &spawn, None) {
                    npc.summoner = Some(Summoner {
                        id: summon.summoner,
                        leaves_with_owner: summon.member.despawn_with_owner,
                    });
                    npc.event_territory = territory;
                    npc.event_party = party;
                    if let Some(target) = summon.target {
                        npc.add_aggro(target, f64::from(summon.member.extra_aggro).max(1.0));
                    }
                    changed.insert(summon.space);
                }
            }
        }
        let orphans: Vec<u64> = self
            .npcs
            .values()
            .filter(|npc| {
                npc.alive
                    && npc.summoner.is_some_and(|summoner| {
                        summoner.leaves_with_owner
                            && !self.npcs.get(&summoner.id).is_some_and(|owner| owner.alive)
                    })
            })
            .map(|npc| npc.game_id)
            .collect();
        let mut left = HashSet::new();
        for id in orphans {
            let Some(npc) = self.npcs.remove(&id) else {
                continue;
            };
            left.insert((npc.space, npc.template.key));
            if let Ok(frame) = (S_DESPAWN_NPC {
                GameId: id,
                X: npc.xyz[0],
                Y: npc.xyz[1],
                Z: npc.xyz[2],
                Type: 2,
                DespawnScript: npc.template.despawn_script_id,
            })
            .encode()
            {
                for player in online.players.values_mut() {
                    if npc.space.contains_player(player) && player.visible_npcs.remove(&id) {
                        let _ = player.mailbox.try_send(frame.clone());
                    }
                }
            }
        }
        if let Some(catalog) = self.catalog.clone() {
            for (space, key) in left {
                self.release_from(online, &catalog, space, key, now);
            }
        }
        for space in changed {
            super::events::notify_space(online, space, || WorkEvent::RefreshNpcs);
        }
    }
}

/// The offset's length is laid out at the anchor's heading
/// minus the offset's own angle.
fn summon_position(anchor: [f32; 3], heading: i16, member: &NpcAiSpawnMember) -> [f32; 3] {
    let distance = member.x.hypot(member.y);
    let angle = f32::from(heading) * (PI / 32_768.0) - member.y.atan2(member.x);
    [
        anchor[0] + angle.cos() * distance,
        anchor[1] + angle.sin() * distance,
        anchor[2] + member.z,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_are_placed_by_the_anchor_heading_minus_their_offset_angle() {
        let member = |x, y| NpcAiSpawnMember {
            npc: tera_datacenter::EventNpc {
                hunting_zone_id: 10,
                template_id: 20,
            },
            x,
            y,
            z: 5.0,
            delay_ms: 0,
            at_target: false,
            despawn_with_owner: false,
            extra_aggro: 0.0,
        };
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        // Facing +x, an offset straight ahead lands ahead.
        assert!(close(
            summon_position([100.0, 0.0, 0.0], 0, &member(50.0, 0.0)),
            [150.0, 0.0, 5.0]
        ));
        // Facing +y (16384), the same offset lands at +y.
        assert!(close(
            summon_position([0.0; 3], 16_384, &member(50.0, 0.0)),
            [0.0, 50.0, 5.0]
        ));
        // A positive side offset turns against the heading.
        assert!(close(
            summon_position([0.0; 3], 0, &member(0.0, 50.0)),
            [0.0, -50.0, 5.0]
        ));
    }

    /// A chieftain (99:10) whose only work summons two cubs (99:20), one at once and one after
    /// 50 ms; the first leaves with its summoner.
    fn chieftain_registry() -> (NpcRegistry, u64) {
        let directory = tempfile::tempdir().unwrap();
        let write = |name: &str, content: &str| {
            std::fs::write(directory.path().join(name), content).unwrap();
        };
        for empty in [
            "teleports.json",
            "work_objects.json",
            "quests.json",
            "abnormalities.json",
            "npc_skills.json",
        ] {
            write(empty, "[]");
        }
        write(
            "npcs.tsv",
            "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
             99\t10\t61\t20\t4000\t1\t0\tChieftain\n\
             99\t20\t62\t5\t300\t1\t0\tCub\n",
        );
        write(
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n9099\t99\t10\t0\t0\t0\n",
        );
        let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
        catalog
            .apply_world_content(
                r#"{"npcCombatAi": [{"npc": {"huntingZoneId": 99, "templateId": 10},
                    "attacks": [{"id": 355, "action": {"spawn": 1}, "probability": 1.0,
                        "distanceRate": 1.0, "cooldownMs": 0,
                        "conditions": [{"dynamicSpawnCount": {"compare": "less", "value": 1}}]}],
                    "flee": null,
                    "spawns": [{"id": 1, "members": [
                        {"npc": {"huntingZoneId": 99, "templateId": 20}, "x": 50.0, "y": 0.0,
                            "z": 0.0, "despawnWithOwner": true, "extraAggro": 30.0},
                        {"npc": {"huntingZoneId": 99, "templateId": 20}, "x": 0.0, "y": 50.0,
                            "z": 0.0, "delayMs": 50}]}]}]}"#,
            )
            .unwrap();
        let catalog = Arc::new(catalog);
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(WorldSpace::Shared(9099), &catalog);
        let chieftain = registry
            .npcs
            .values()
            .find(|npc| npc.template.key.template_id == 10)
            .unwrap()
            .game_id;
        (registry, chieftain)
    }

    #[test]
    fn a_spawn_work_summons_its_group_once_with_delays_aggro_and_owner_despawn() {
        let (mut registry, chieftain) = chieftain_registry();
        let now = Instant::now();
        let npc = registry.npcs.get_mut(&chieftain).unwrap();
        npc.aggro_target = Some(7);
        let party = Some(super::super::events::PartyKey::new(npc.space, 99, 3));
        (npc.event_territory, npc.event_party) = (Some(4), party);
        // `GetDynamicSpawnCount() < 1`: the work runs once, then waits.
        assert!(matches!(
            npc.choose_work(20.0, now),
            super::super::combat_ai::Chosen::Act(tera_datacenter::NpcAiAction::Spawn(1))
        ));
        let group = npc.combat_ai.pending_spawn.take().unwrap();
        assert!(matches!(
            npc.choose_work(20.0, now + Duration::from_secs(1)),
            super::super::combat_ai::Chosen::Wait
        ));
        let players = crate::online::Players::default();
        let mut online = players.lock();
        registry.queue_summons(&online, chieftain, group, now);
        registry.update_summons(&mut online, now);
        let cubs = |registry: &NpcRegistry| -> Vec<(u64, [f32; 3], Option<i32>)> {
            registry
                .npcs
                .values()
                .filter(|npc| npc.summoner.is_some_and(|s| s.id == chieftain))
                .map(|npc| (npc.game_id, npc.xyz, npc.aggro_target))
                .collect()
        };
        let first = cubs(&registry);
        assert_eq!(first.len(), 1, "the second cub waits for its delay");
        assert_eq!(first[0].1, [50.0, 0.0, 0.0]);
        assert_eq!(first[0].2, Some(7), "a summon fights the summoner's target");
        registry.update_summons(&mut online, now + Duration::from_millis(60));
        assert_eq!(cubs(&registry).len(), 2);
        for (id, ..) in cubs(&registry) {
            let cub = &registry.npcs[&id];
            assert!(
                cub.event_party == party,
                "a summon joins the summoner's party"
            );
            assert_eq!(cub.event_territory, Some(4));
        }
        // The summoner dies: the first cub leaves with it, the second stays; neither respawns.
        registry.npcs.get_mut(&chieftain).unwrap().alive = false;
        registry.update_summons(&mut online, now + Duration::from_millis(70));
        let left = cubs(&registry);
        assert_eq!(left.len(), 1);
        assert!(!registry.npcs.contains_key(&first[0].0));
        let survivor = registry.npcs.get_mut(&left[0].0).unwrap();
        survivor.die(now);
        assert!(survivor.respawn_at.is_none());
    }
}
