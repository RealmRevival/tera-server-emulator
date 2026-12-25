// SPDX-License-Identifier: AGPL-3.0-only
//! AI `dynamicSpawn` works and the calls of skills: party members an NPC summons around itself or
//! its target, after each member's delay. Summons never respawn and hate whom their summoner hates. They join its
//! party, which has room for 64, and leave when their data says so: with the death of their
//! summoner, with the end of its fight or with that of their own. A skill can also bring the NPCs
//! of an event territory, who take no places in the party.

use super::*;
use crate::online::WorkEvent;
use tera_assets::{CallFacing, CallPlace, CalledMember, SkillCall};
use tera_datacenter::{NpcAiSpawnMember, NpcAiSpawnTerritory, NpcSpawn};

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
    /// It came with a territory and is no member of the party.
    pub(super) with_territory: bool,
    /// Whether it has fought yet.
    pub(super) fought: bool,
    /// When it came.
    pub(super) came_at: Option<Instant>,
}

/// So long a called monster waits for its target to see it, instead of losing it (an emulator
/// choice).
const ARRIVAL: Duration = Duration::from_secs(3);

/// How many monsters a party holds. Its authored members keep their places when they are dead.
const PARTY_PLACES: usize = 64;

/// A member waiting for its delay.
pub(super) struct PendingSummon {
    due: Instant,
    space: WorldSpace,
    summoner: u64,
    first: u64,
    member: CalledMember,
    anchor: [f32; 3],
    /// The heading at the anchor, by which its place is laid out.
    heading: i16,
    target: Option<i32>,
    aim: Option<i32>,
    /// Whether its summoner fought when it called.
    in_fight: bool,
}

/// A call of a running skill.
pub(super) struct DueCall {
    pub(super) at: Instant,
    pub(super) call: &'static SkillCall,
}

impl DueCall {
    /// The calls of the skill `skill` of `npc`, which starts at `start`; the first one last.
    pub(super) fn of(
        npc: QuestNpc,
        skill: u32,
        start: Instant,
        pace: impl Fn(u64) -> u64,
    ) -> Vec<Self> {
        let calls = tera_assets::npc_skill_calls(npc.hunting_zone_id, npc.template_id, skill);
        let mut calls: Vec<_> = calls
            .iter()
            .map(|call| Self {
                at: start + Duration::from_millis(pace(u64::from(call.at_ms))),
                call,
            })
            .collect();
        calls.sort_by_key(|due| std::cmp::Reverse(due.at));
        calls
    }
}

/// A member that a work of the AI calls.
fn called(member: &NpcAiSpawnMember) -> CalledMember {
    CalledMember {
        template_id: member.npc.template_id,
        place: if member.at_target {
            CallPlace::Target
        } else {
            CallPlace::Caller
        },
        offset: [member.x, member.y, member.z],
        delay_ms: member.delay_ms,
        facing: CallFacing::AsCaller,
        leaves_with_caller: member.despawn_with_owner,
        stays: member.stays_on_reset,
        leaves_with_fight: member.despawn_on_owner_reset,
        hates_one: member.extra_aggro,
        flies: false,
    }
}

impl SpawnedNpc {
    /// Whether it is a companion that joined the party of its summoner.
    pub(super) fn is_companion(&self) -> bool {
        self.summoner.is_some_and(|by| !by.with_territory)
    }

    /// Whether somebody called it only a moment ago.
    pub(super) fn has_just_come(&self, now: Instant) -> bool {
        let came_at = self.summoner.and_then(|by| by.came_at);
        came_at.is_some_and(|at| now < at + ARRIVAL)
    }

    /// Whether it lives and has a place of its own in the data.
    pub(super) fn is_authored(&self) -> bool {
        self.alive && !self.is_companion()
    }

    /// The party that goes home with it. A companion that finds no way or strays too far goes
    /// alone (an emulator choice).
    pub(super) fn own_party(&self) -> Option<super::events::PartyKey> {
        self.event_party.filter(|_| !self.is_companion())
    }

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
        let members: Vec<_> = spawn.members.iter().map(called).collect();
        let territories = spawn.territories.clone();
        if !self.call(online, summoner, &members, None, now)
            && let Some(npc) = self.npcs.get_mut(&summoner)
        {
            npc.combat_ai.summons_refused();
        }
        for territory in territories {
            self.bring_territory(online, summoner, territory, now);
        }
    }

    /// Carries out the call of a skill of `caller` that aims at the player `aim`.
    pub(super) fn answer_call(
        &mut self,
        online: &Online,
        caller: u64,
        call: &SkillCall,
        aim: i32,
        now: Instant,
    ) {
        if self.call(online, caller, &call.members, Some(aim), now)
            && let Some(npc) = self.npcs.get_mut(&caller)
        {
            npc.combat_ai.summons_called();
        }
        for &id in &call.territories {
            let territory = NpcAiSpawnTerritory {
                id,
                ..Default::default()
            };
            self.bring_territory(online, caller, territory, now);
        }
    }

    /// Fills `territory` for `caller`. Who comes hates the target of the caller as much as the
    /// caller does, and leaves when the data says so: usually with the end of its own fight.
    fn bring_territory(
        &mut self,
        online: &Online,
        caller: u64,
        territory: NpcAiSpawnTerritory,
        now: Instant,
    ) {
        let (Some(npc), Some(catalog)) = (self.npcs.get(&caller), self.catalog.clone()) else {
            return;
        };
        let (space, target, hated) = (npc.space, npc.aggro_target, npc.threat.clone());
        let layer = npc.layer();
        let there: HashSet<u64> = self.npcs.within(space).map(|npc| npc.game_id).collect();
        self.in_layer(layer, |world| {
            world.spawn_territory(online, &catalog, space, territory.id);
        });
        for npc in self.npcs.within_mut(space) {
            if there.contains(&npc.game_id) {
                continue;
            }
            npc.summoner = Some(Summoner {
                id: caller,
                // It stands in no party of its caller's.
                first: npc.game_id,
                leaves_with_owner: territory.despawn_with_owner,
                leaves_on_reset: !territory.stays_on_reset,
                leaves_on_owner_reset: territory.despawn_on_owner_reset,
                with_territory: true,
                came_at: Some(now),
                ..Default::default()
            });
            if let Some(target) = target {
                npc.share_hatred(&hated, Some(target), true);
                npc.set_state(online, NpcStatus::Combat, game_id(target));
            }
        }
    }

    /// Queues `members` that `summoner` calls. Returns whether its party has room for them.
    fn call(
        &mut self,
        online: &Online,
        summoner: u64,
        members: &[CalledMember],
        aim: Option<i32>,
        now: Instant,
    ) -> bool {
        let Some(npc) = self.npcs.get(&summoner).filter(|npc| npc.alive) else {
            return false;
        };
        // A group comes whole or not at all, and then it does not count as called.
        let first = npc.summoner.map_or(summoner, |by| by.first);
        if self.party_size(npc, first) + members.len() > PARTY_PLACES {
            return false;
        }
        let target = npc.aggro_target;
        for member in members {
            let at = pose_of(online, member.place, target, aim);
            let (anchor, heading) = at.unwrap_or((npc.xyz, npc.heading));
            self.summons.push(PendingSummon {
                due: now + Duration::from_millis(u64::from(member.delay_ms)),
                space: npc.space,
                summoner,
                first,
                member: *member,
                anchor,
                heading,
                target,
                aim,
                in_fight: npc.state == NpcStatus::Combat,
            });
        }
        true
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
        let companions = here.filter(|it| {
            it.alive
                && it.is_companion()
                && it.summoner.is_some_and(|by| same(it.game_id, by.first))
        });
        let on_their_way = self.summons.iter().filter(|it| same(it.summoner, it.first));
        let first = self.npcs.get(&first).unwrap_or(npc);
        let authored = first.template.behavior.party.as_ref();
        authored.map_or(1, |party| party.members.len()) + companions.count() + on_their_way.count()
    }

    /// Places the due summons of living summoners and dismisses those that leave with their
    /// summoner or with the end of a fight.
    pub(super) fn update_summons(&mut self, online: &mut Online, now: Instant) {
        let mut changed = HashSet::new();
        // Nobody comes any more for a fight that is over (an emulator choice).
        let npcs = &self.npcs;
        self.summons.retain(|summon| {
            let owner = npcs.get(&summon.summoner).filter(|owner| owner.alive);
            owner.is_some_and(|owner| !summon.in_fight || owner.state == NpcStatus::Combat)
        });
        if !self.summons.is_empty()
            && let Some(catalog) = self.catalog.clone()
        {
            let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.summons)
                .into_iter()
                .partition(|summon| summon.due <= now);
            self.summons = waiting;
            for summon in due {
                let Some(owner) = self.npcs.get(&summon.summoner) else {
                    continue;
                };
                let (territory, party) = (owner.event_territory, owner.event_party);
                let hated = owner.threat.clone();
                let (encore, mission) = (owner.encore, owner.mission);
                let xyz = summon.place(owner.xyz);
                let spawn = NpcSpawn {
                    zone_id: summon.space.zone_id(),
                    npc: QuestNpc {
                        template_id: summon.member.template_id,
                        ..owner.template.key
                    },
                    xyz,
                    heading: summon.look(online, xyz, (owner.xyz, owner.heading)),
                    passive: false,
                    patrol_points: Vec::new(),
                };
                if let Some(npc) = self.insert_spawn(summon.space, &catalog, &spawn, None) {
                    npc.summoner = Some(Summoner {
                        id: summon.summoner,
                        first: summon.first,
                        leaves_with_owner: summon.member.leaves_with_caller,
                        leaves_on_reset: !summon.member.stays,
                        leaves_on_owner_reset: summon.member.leaves_with_fight,
                        with_territory: false,
                        fought: false,
                        came_at: Some(now),
                    });
                    (npc.encore, npc.mission) = (encore, mission);
                    npc.event_territory = territory;
                    npc.event_party = party;
                    if summon.member.flies {
                        (npc.xyz, npc.spawn_xyz) = (xyz, xyz);
                    }
                    let beside = summon.member.place == CallPlace::Target;
                    let alone = beside && summon.member.hates_one;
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
        // Whoever leaves clears its territory like one that dies: nobody else would. Those of a
        // territory that a living caller can bring again are not beaten by that.
        let returns = |npc: &SpawnedNpc| {
            let caller = npc.summoner.and_then(|by| self.npcs.get(&by.id));
            !npc.is_companion() && caller.is_some_and(|caller| caller.alive)
        };
        let held: HashSet<_> = orphans
            .iter()
            .filter_map(|id| self.npcs.get(id))
            .filter(|npc| !returns(npc))
            .filter_map(|npc| Some((npc.layer(), npc.event_territory?)))
            .filter(|&(layer, territory)| self.is_held(layer, territory))
            .collect();
        let mut left = HashSet::new();
        for id in orphans {
            let Some(npc) = self.npcs.remove(&id) else {
                continue;
            };
            left.extend(npc.reset_key());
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
        for (layer, territory) in held {
            self.in_layer(layer, |world| {
                world.check_eliminate_trigger(layer.space, territory);
            });
        }
        if let Some(catalog) = self.catalog.clone() {
            for (layer, key) in left {
                self.in_layer(layer, |world| {
                    world.release_from(online, &catalog, layer.space, key, now);
                });
            }
        }
        for space in changed {
            super::events::notify_space(online, space, || WorkEvent::RefreshNpcs);
        }
    }
}

/// Where the player is, and where it looks, whom `place` means; `None` for the caller, and for a
/// player who is gone.
fn pose_of(
    online: &Online,
    place: CallPlace,
    target: Option<i32>,
    aim: Option<i32>,
) -> Option<([f32; 3], i16)> {
    let id = match place {
        CallPlace::Caller => return None,
        CallPlace::Target => target,
        CallPlace::Aim => aim,
    };
    let player = online.players.get(&id?)?;
    Some(([player.x, player.y, player.z], player.heading))
}

impl PendingSummon {
    /// Its place. Who does not fly walks there from its caller, so neither a wall nor a drop
    /// lies between them.
    fn place(&self, caller: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = self.member.offset;
        let [x, y, ground] = summon_position(self.anchor, self.heading, [x, y]);
        if self.member.flies {
            return [x, y, ground + z];
        }
        let zone = self.space.zone_id();
        crate::game::terrain::walk_reachable(zone, caller, [x, y, ground], true).end
    }

    /// Where it looks from its place `at`.
    fn look(&self, online: &Online, at: [f32; 3], caller: ([f32; 3], i16)) -> i16 {
        let toward = match self.member.facing {
            CallFacing::AsCaller => return caller.1,
            CallFacing::Fixed(heading) => return heading,
            CallFacing::Toward(CallPlace::Caller) => Some(caller.0),
            CallFacing::Toward(place) => {
                pose_of(online, place, self.target, self.aim).map(|(xyz, _)| xyz)
            }
        };
        toward.map_or(caller.1, |toward| heading_toward(at, toward))
    }
}

/// The offset's length is laid out at the anchor's heading
/// minus the offset's own angle.
fn summon_position(anchor: [f32; 3], heading: i16, [x, y]: [f32; 2]) -> [f32; 3] {
    let distance = x.hypot(y);
    let angle = f32::from(heading) * (PI / 32_768.0) - y.atan2(x);
    [
        anchor[0] + angle.cos() * distance,
        anchor[1] + angle.sin() * distance,
        anchor[2],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_are_placed_by_the_anchor_heading_minus_their_offset_angle() {
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        // Facing +x, an offset straight ahead lands ahead.
        assert!(close(
            summon_position([100.0, 0.0, 0.0], 0, [50.0, 0.0]),
            [150.0, 0.0, 0.0]
        ));
        // Facing +y (16384), the same offset lands at +y.
        assert!(close(
            summon_position([0.0; 3], 16_384, [50.0, 0.0]),
            [0.0, 50.0, 0.0]
        ));
        // A positive side offset turns against the heading.
        assert!(close(
            summon_position([0.0; 3], 0, [0.0, 50.0]),
            [0.0, -50.0, 0.0]
        ));
    }

    /// The Baal of zone 10, whose skill 1301 calls two others after 2.5 seconds, in a fight.
    fn caller_in_its_skill() -> (NpcRegistry, crate::online::Players, u64) {
        let directory = tempfile::tempdir().unwrap();
        let write = |name: &str, content: &str| {
            std::fs::write(directory.path().join(name), content).unwrap();
        };
        write("quests.json", "[]");
        write(
            "npc_skills.json",
            r#"[{"HuntingZoneId":10,"TemplateId":9802,"Skills":[{"SkillId":1301,
                "DurationMs":4000,"HitDelayMs":300,"AttackRange":300.0,"TotalAtk":0.0,
                "MotionOnly":true}]}]"#,
        );
        write(
            "npcs.tsv",
            "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
             10\t9802\t61\t20\t4000\t1\t0\tCaller\n\
             10\t9822\t62\t5\t300\t1\t0\tFirst\n\
             10\t9814\t62\t5\t300\t1\t0\tSecond\n",
        );
        write(
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n9099\t10\t9802\t0\t0\t0\n",
        );
        let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
        catalog
            .apply_world_content(
                r#"{"npcCombatAi": [{"npc": {"huntingZoneId": 10, "templateId": 9802},
                    "attacks": [{"id": 1, "action": {"skill": 1301}, "probability": 1.0,
                        "distanceRate": 1.0, "cooldownMs": 60000, "conditions": []}],
                    "flee": null}]}"#,
            )
            .unwrap();
        let catalog = Arc::new(catalog);
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(WorldSpace::Shared(9099), &catalog);
        let caller = *registry.npcs.keys().next().unwrap();
        let players = crate::online::Players::default();
        let mut hero = super::super::tick_bench::player(1, 9099, [caller].into());
        (hero.x, hero.y, hero.z) = (0.0, 100.0, 0.0);
        players.lock().players.insert(1, hero);
        let npc = registry.npcs.get_mut(&caller).unwrap();
        npc.add_aggro(1, 50.0);
        let usage = crate::fallbacks::Usage::default();
        for _ in 0..3 {
            registry.tick(&players, &usage, None);
        }
        (registry, players, caller)
    }

    #[test]
    fn a_skill_calls_members_of_the_party_at_its_moment() {
        for cut in [false, true] {
            let (mut registry, players, caller) = caller_in_its_skill();
            let npc = registry.npcs.get_mut(&caller).unwrap();
            let attack = npc.active_attack.as_mut().expect("it casts its skill");
            assert_eq!(attack.calls.len(), 1);
            let after = attack.calls[0].at - attack.started_at;
            assert_eq!(after, Duration::from_millis(2_500));
            attack.calls[0].at = Instant::now();
            if cut {
                npc.drop_attack();
                npc.ai_off = true;
            }
            let usage = crate::fallbacks::Usage::default();
            for _ in 0..3 {
                registry.tick(&players, &usage, None);
            }
            let called = registry.npcs.values().filter(|npc| npc.summoner.is_some());
            let mut called: Vec<_> = called.collect();
            called.sort_by_key(|npc| npc.template.key.template_id);
            if cut {
                assert!(called.is_empty());
                continue;
            }
            let who = called.iter().map(|npc| npc.template.key.template_id);
            assert_eq!(who.collect::<Vec<_>>(), [9814, 9822]);
            // The second stands 200 before its caller, which looks at the player.
            let at = called[0].spawn_xyz;
            assert!((at[0].abs() < 1.0) && (at[1] - 200.0).abs() < 1.0, "{at:?}");
            assert!(called.iter().all(|npc| npc.threat.contains_key(&1)));
        }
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
        let ai = npc
            .template
            .behavior
            .combat_ai
            .as_mut()
            .map(Arc::make_mut)
            .unwrap();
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
    fn nobody_comes_for_a_fight_that_is_over() {
        let players = crate::online::Players::default();
        for over in [false, true] {
            let (mut registry, chieftain) = chieftain_registry();
            let now = Instant::now();
            let mut online = players.lock();
            let npc = registry.npcs.get_mut(&chieftain).unwrap();
            npc.threat = [(7, 300.0)].into();
            npc.aggro_target = Some(7);
            npc.state = NpcStatus::Combat;
            registry.queue_summons(&online, chieftain, 1, now);
            if over {
                let npc = registry.npcs.get_mut(&chieftain).unwrap();
                npc.leave_combat(&online);
                registry.update_summons(&mut online, now);
                // A fight that begins meanwhile is another one.
                let npc = registry.npcs.get_mut(&chieftain).unwrap();
                npc.state = NpcStatus::Combat;
            }
            registry.update_summons(&mut online, now + Duration::from_millis(60));
            assert_eq!(registry.npcs.len() - 1, if over { 0 } else { 2 });
        }
    }

    #[test]
    fn a_called_monster_waits_only_for_a_player_who_can_see_it() {
        for (zone, keeps) in [(9099, true), (9098, false)] {
            let (mut registry, _, cubs) = fight_with_cubs(|_| {});
            let players = crate::online::Players::default();
            let hero = super::super::tick_bench::player(7, zone, Default::default());
            players.lock().players.insert(7, hero);
            let cub = registry.npcs.get_mut(&cubs[0]).unwrap();
            cub.threat = [(7, 100.0)].into();
            let usage = crate::fallbacks::Usage::default();
            registry.tick(&players, &usage, None);
            let fights = registry.npcs.get(&cubs[0]);
            let fights = fights.is_some_and(|cub| cub.aggro_target == Some(7));
            assert_eq!(fights, keeps, "{zone}");
        }
    }

    #[test]
    fn who_flies_comes_at_its_height() {
        let (mut registry, chieftain) = chieftain_registry();
        let players = crate::online::Players::default();
        let mut online = players.lock();
        let member = CalledMember {
            offset: [0.0, 0.0, 150.0],
            flies: true,
            ..called(
                &registry.npcs[&chieftain]
                    .template
                    .behavior
                    .combat_ai
                    .as_ref()
                    .unwrap()
                    .spawns[0]
                    .members[0],
            )
        };
        let now = Instant::now();
        assert!(registry.call(&online, chieftain, &[member], None, now));
        registry.update_summons(&mut online, now);
        let mut cubs = registry.npcs.values().filter(|npc| npc.summoner.is_some());
        let cub = cubs.next().unwrap();
        assert_eq!((cub.xyz[2], cub.spawn_xyz[2]), (150.0, 150.0));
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
