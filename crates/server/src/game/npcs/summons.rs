// SPDX-License-Identifier: AGPL-3.0-only
//! AI `dynamicSpawn` works: party members an NPC summons around itself or its target, after
//! each member's delay. Summons never respawn and hate whom their summoner hates. They join its
//! party, which has room for 64, and leave when their data says so: with the death of their
//! summoner, with the end of its fight or with that of their own.

use super::*;
use crate::online::WorkEvent;
use tera_datacenter::{NpcAiSpawnMember, NpcSpawn};

/// Who summoned an NPC.
#[derive(Clone, Copy, Default)]
pub(super) struct Summoner {
    pub(super) id: u64,
    /// The first summoner: what a companion calls joins the same party.
    pub(super) first: u64,
    /// `despawnByOwnerDeath`.
    pub(super) leaves_with_owner: bool,
    /// `despawnByCombatReset`: leaves with the end of its own fight.
    pub(super) leaves_on_reset: bool,
    /// `despawnByOwnerCombatReset`: leaves as soon as its summoner does not fight.
    pub(super) leaves_on_owner_reset: bool,
    /// Whether it has fought yet.
    pub(super) fought: bool,
}

/// How many monsters a party holds. Its authored members keep their places when they are dead.
const PARTY_PLACES: usize = 64;

/// A member waiting for its delay.
pub(super) struct PendingSummon {
    due: Instant,
    space: WorldSpace,
    summoner: u64,
    first: u64,
    member: NpcAiSpawnMember,
    anchor: [f32; 3],
    heading: i16,
    target: Option<i32>,
}

impl SpawnedNpc {
    /// Joins the fight of its summoner, who hates `hated`: all of them as much, or, if it comes
    /// to the target with `extraAggro`, that one alone.
    fn share_hatred(&mut self, hated: &HashMap<i32, f64>, target: Option<i32>, alone: bool) {
        match target {
            Some(target) if alone || hated.is_empty() => {
                let hate = hated.get(&target).copied().unwrap_or(0.0);
                self.threat.insert(target, hate.max(1.0));
            }
            _ => self.threat.clone_from(hated),
        }
        self.retarget_by_aggro();
    }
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
        // A group comes whole or not at all, and then it does not count as called.
        let first = npc.summoner.map_or(summoner, |by| by.first);
        if self.party_size(npc, first) + spawn.members.len() > PARTY_PLACES {
            if let Some(npc) = self.npcs.get_mut(&summoner) {
                npc.combat_ai.summons_refused();
            }
            return;
        }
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
                first,
                member: *member,
                anchor,
                heading,
                target,
            });
        }
    }

    /// How many places of the party of `npc` are taken: by its authored members and the living
    /// companions of all of them. Without a party of an event territory it is that of the
    /// `first` summoner.
    fn party_size(&self, npc: &SpawnedNpc, first: u64) -> usize {
        let same = |id: u64, by: u64| match npc.event_party {
            Some(party) => {
                let member = self.npcs.get(&id);
                member.is_some_and(|member| member.event_party == Some(party))
            }
            None => by == first,
        };
        let here = self.npcs.within(npc.space);
        let companions =
            here.filter(|it| it.alive && it.summoner.is_some_and(|by| same(it.game_id, by.first)));
        let on_their_way = self.summons.iter().filter(|it| same(it.summoner, it.first));
        let first = self.npcs.get(&first).unwrap_or(npc);
        let authored = first.template.behavior.party.as_ref();
        authored.map_or(1, |party| party.members.len()) + companions.count() + on_their_way.count()
    }

    /// Places the due summons of living summoners and dismisses those that leave with their
    /// summoner or with the end of a fight.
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
                let Some(owner) = owner.filter(|owner| owner.alive) else {
                    continue;
                };
                let (territory, party) = (owner.event_territory, owner.event_party);
                let hated = owner.threat.clone();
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
                        first: summon.first,
                        leaves_with_owner: summon.member.despawn_with_owner,
                        leaves_on_reset: !summon.member.stays_on_reset,
                        leaves_on_owner_reset: summon.member.despawn_on_owner_reset,
                        fought: false,
                    });
                    npc.event_territory = territory;
                    npc.event_party = party;
                    let alone = summon.member.at_target && summon.member.extra_aggro;
                    npc.share_hatred(&hated, summon.target, alone);
                    if let Some(target) = npc.aggro_target {
                        npc.set_state(online, NpcStatus::Combat, game_id(target));
                    }
                    changed.insert(summon.space);
                }
            }
        }
        for npc in self.npcs.awake_mut() {
            if let Some(summoner) = &mut npc.summoner {
                summoner.fought |= npc.state == NpcStatus::Combat;
            }
        }
        let orphans: Vec<u64> = self
            .npcs
            .awake()
            .filter(|npc| {
                npc.alive
                    && npc.summoner.is_some_and(|summoner| {
                        let owner = self.npcs.get(&summoner.id).filter(|owner| owner.alive);
                        let fights = |npc: &SpawnedNpc| npc.state == NpcStatus::Combat;
                        summoner.leaves_with_owner && owner.is_none()
                            || summoner.leaves_on_owner_reset && !owner.is_some_and(fights)
                            || summoner.leaves_on_reset && summoner.fought && !fights(npc)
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
            stays_on_reset: false,
            despawn_on_owner_reset: false,
            extra_aggro: false,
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
                            "z": 0.0, "despawnWithOwner": true, "staysOnReset": true},
                        {"npc": {"huntingZoneId": 99, "templateId": 20}, "x": 0.0, "y": 50.0,
                            "z": 0.0, "delayMs": 50, "staysOnReset": true}]}]}]}"#,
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

    #[test]
    fn a_group_that_finds_no_place_in_the_party_is_not_called() {
        let (mut registry, chieftain) = chieftain_registry();
        let now = Instant::now();
        let players = crate::online::Players::default();
        let mut online = players.lock();
        let living = |registry: &NpcRegistry| registry.npcs.len() - 1;
        // Its party holds 64 and has the chieftain alone: 31 pairs of cubs fit.
        for called in 1..=33 {
            let npc = registry.npcs.get_mut(&chieftain).unwrap();
            npc.combat_ai = Default::default();
            assert!(matches!(
                npc.choose_work(20.0, now),
                super::super::combat_ai::Chosen::Act(tera_datacenter::NpcAiAction::Spawn(1))
            ));
            let group = npc.combat_ai.pending_spawn.take().unwrap();
            registry.queue_summons(&online, chieftain, group, now);
            registry.update_summons(&mut online, now + Duration::from_millis(60));
            assert_eq!(living(&registry), 2 * called.min(31));
        }
        // The refused call does not count: `GetDynamicSpawnCount() < 1` still holds.
        let npc = registry.npcs.get_mut(&chieftain).unwrap();
        assert!(matches!(
            npc.choose_work(20.0, now),
            super::super::combat_ai::Chosen::Act(tera_datacenter::NpcAiAction::Spawn(1))
        ));
        // One pair falls, and there is room again.
        let cubs = registry.npcs.values_mut();
        let cubs = cubs.filter(|npc| npc.summoner.is_some());
        cubs.take(2).for_each(|cub| cub.alive = false);
        registry.queue_summons(&online, chieftain, 1, now);
        registry.update_summons(&mut online, now + Duration::from_millis(60));
        let alive = registry.npcs.values().filter(|npc| npc.alive).count();
        assert_eq!(alive, 63);
    }

    /// The chieftain fights character 7 with two cubs, who have what `change` gives them.
    fn fight_with_cubs(change: impl Fn(&mut NpcAiSpawnMember)) -> (NpcRegistry, u64, Vec<u64>) {
        let (mut registry, chieftain) = chieftain_registry();
        let now = Instant::now();
        let players = crate::online::Players::default();
        let mut online = players.lock();
        let npc = registry.npcs.get_mut(&chieftain).unwrap();
        npc.threat = [(7, 300.0), (8, 100.0)].into();
        npc.aggro_target = Some(7);
        npc.state = NpcStatus::Combat;
        let ai = npc.template.behavior.combat_ai.as_mut().unwrap();
        ai.spawns[0].members.iter_mut().for_each(change);
        registry.queue_summons(&online, chieftain, 1, now);
        registry.update_summons(&mut online, now + Duration::from_millis(60));
        let cubs = registry.npcs.values().filter(|npc| npc.summoner.is_some());
        let cubs = cubs.map(|npc| npc.game_id).collect();
        (registry, chieftain, cubs)
    }

    #[test]
    fn companions_leave_with_the_end_of_a_fight_if_their_data_says_so() {
        let players = crate::online::Players::default();
        for (stays, with_owner, owner_ends, left) in [
            (false, false, false, 1),
            (false, false, true, 2),
            (true, true, true, 0),
            (true, true, false, 2),
            (true, false, false, 2),
        ] {
            let (mut registry, chieftain, cubs) = fight_with_cubs(|member| {
                (member.stays_on_reset, member.despawn_on_owner_reset) = (stays, with_owner);
            });
            let mut online = players.lock();
            assert!(
                cubs.iter()
                    .all(|id| registry.npcs[id].state == NpcStatus::Combat)
            );
            registry.update_summons(&mut online, Instant::now());
            let ends = if owner_ends { chieftain } else { cubs[0] };
            registry.npcs.get_mut(&ends).unwrap().state = NpcStatus::Peace;
            registry.update_summons(&mut online, Instant::now());
            assert_eq!(
                registry.npcs.len() - 1,
                left,
                "{stays} {with_owner} {owner_ends}"
            );
        }
    }

    #[test]
    fn companions_hate_whom_their_summoner_hates() {
        // The first target of a monster gets 100 more.
        for (at_target, extra_aggro, hated) in [
            (false, true, vec![(7, 400.0), (8, 100.0)]),
            (true, false, vec![(7, 400.0), (8, 100.0)]),
            (true, true, vec![(7, 400.0)]),
        ] {
            let (registry, _, cubs) = fight_with_cubs(|member| {
                (member.at_target, member.extra_aggro) = (at_target, extra_aggro);
            });
            let mut threat: Vec<_> = registry.npcs[&cubs[0]].threat.clone().into_iter().collect();
            threat.sort_by_key(|(id, _)| *id);
            assert_eq!(threat, hated);
            assert_eq!(registry.npcs[&cubs[0]].aggro_target, Some(7));
        }
    }

    #[test]
    fn the_members_of_a_party_share_its_places() {
        let (mut registry, chieftain) = chieftain_registry();
        let now = Instant::now();
        let players = crate::online::Players::default();
        let mut online = players.lock();
        let catalog = registry.catalog.clone().unwrap();
        let space = registry.npcs[&chieftain].space;
        let spawn = catalog.combat.spawns(9099)[0].clone();
        let brother = registry.insert_spawn(space, &catalog, &spawn, None);
        let brother = brother.unwrap().game_id;
        let party = super::super::events::PartyKey::new(space, 99, 3);
        for id in [chieftain, brother] {
            registry.npcs.get_mut(&id).unwrap().event_party = Some(party);
        }
        for call in 0..80 {
            registry.queue_summons(&online, [chieftain, brother][call % 2], 1, now);
            registry.update_summons(&mut online, now + Duration::from_millis(60));
        }
        // One place is that of the authored member; two pairs less would fit for each alone.
        let cubs = registry.npcs.values().filter(|npc| npc.summoner.is_some());
        assert_eq!(cubs.count(), 62);
    }
}
