// SPDX-License-Identifier: AGPL-3.0-only
//! Main NPC simulation tick: loot drop expiry, respawns, abnormality/anger timers, idle patrol,
//! perception, attack advancement, combat engagement, and dungeon event dispatch.

use super::*;

impl NpcRegistry {
    /// Out-of-combat recovery. HP follows `UserHpRecovery` (a fraction of maximum HP per
    /// interval). Mana follows the class profile on each user heartbeat.
    pub fn regenerate_vitals(&self, players: &Players, hp: bool, mp: bool) {
        let mut online = players.lock();
        let aggroed_players: HashSet<i32> = self
            .npcs
            .awake()
            .filter(|npc| npc.alive)
            .filter_map(|npc| npc.aggro_target)
            .collect();
        for player in online.players.values_mut() {
            if player.hp <= 0 {
                continue;
            }
            let gid = player.game_id();
            let (hp_off, mp_off) = recovery_off(player.id);
            let (no_hp, no_mp) = player.incoming_stats.recovery_blocked();
            let (hp_off, mp_off) = (hp_off || no_hp, mp_off || no_mp);
            if hp && !hp_off && player.hp < player.max_hp && !aggroed_players.contains(&player.id) {
                let gain = ((player.max_hp as f64) * constant("hp_recovery_rate"))
                    .round_ties_even()
                    .max(1.0) as i64;
                let before = player.hp;
                player.hp = (player.hp + gain).min(player.max_hp);
                if let Ok(frame) = (S_CREATURE_CHANGE_HP {
                    CurHp: player.hp,
                    MaxHp: player.max_hp,
                    Diff: player.hp - before,
                    Type: 1,
                    Target: gid,
                    Source: gid,
                    ..Default::default()
                })
                .encode()
                {
                    let _ = player.mailbox.try_send(frame);
                }
            }
            if mp && !mp_off {
                let before = player.mp;
                let mp_bonus = player
                    .incoming_stats
                    .sheet()
                    .whole(crate::stat_sheet::Stat::MpRegen) as i32;
                player.mp =
                    player
                        .mana
                        .heartbeat_with_bonus(player.class, before, player.max_mp, mp_bonus);
                if before == player.mp {
                    continue;
                }
                if let Ok(frame) = (S_PLAYER_CHANGE_MP {
                    Current: player.mp,
                    Max: player.max_mp,
                    Diff: player.mp - before,
                    Type: 1,
                    Target: gid,
                    Source: gid,
                })
                .encode()
                {
                    let _ = player.mailbox.try_send(frame);
                }
            }
        }
    }

    pub fn tick(
        &mut self,
        players: &Players,
        fallback_usage: &Usage,
        timing: Option<&crate::timing::Trace>,
    ) {
        self.tick_at(players, fallback_usage, timing, Instant::now());
    }

    /// [`Self::tick`] at a given time, which tests may move ahead of the clock.
    pub(crate) fn tick_at(
        &mut self,
        players: &Players,
        fallback_usage: &Usage,
        timing: Option<&crate::timing::Trace>,
        now: Instant,
    ) {
        let _tick = emu_telemetry::scope!("npc.tick");
        let _searches = crate::game::terrain::SearchLimit::start();
        let lock = emu_telemetry::scope!("npc.tick.lock_players");
        let mut online = players.lock();
        lock.stop();
        self.heed_unnoticed(&online);

        // 1. Expire old loot drops.
        let drops = emu_telemetry::scope!("npc.tick.drops");
        let expired_drops: Vec<(u64, WorldSpace)> = self
            .drops
            .iter()
            .filter(|(_, drop)| now >= drop.expires_at)
            .map(|(&id, drop)| (id, drop.space))
            .collect();
        for (drop_id, space) in expired_drops {
            self.drops.remove(&drop_id);
            if let Ok(frame) = (S_DESPAWN_DROPITEM { GameId: drop_id }).encode() {
                broadcast_space(&online, space, &frame);
            }
        }

        drops.stop();

        // Player positions cannot change while the tick holds the player lock.
        let index = emu_telemetry::scope!("npc.tick.index_players");
        let mut by_space: HashMap<WorldSpace, Vec<(i32, [f32; 3])>> = HashMap::new();
        for space in self.npcs.spaces() {
            let there = online.players.within(space);
            let there: Vec<_> = there.map(|one| (one.id, [one.x, one.y, one.z])).collect();
            if !there.is_empty() {
                by_space.insert(space, there);
            }
        }
        index.stop();

        self.npcs.wake(|space| by_space.contains_key(&space), now);
        let npc_index = self.snapshot(|space| by_space.contains_key(&space));

        // 2. Update NPCs (respawns, perception, chase, leash, retaliation attacks).
        let _npcs = emu_telemetry::scope!("npc.tick.npcs");
        let Self {
            npcs,
            next_action_id,
            next_hit_id,
            impact_deadlines,
            npc_hits,
            recoils,
            launched,
            catalog,
            ..
        } = self;
        let mut finished = Vec::new();
        let mut gone = Vec::new();
        let mut resets = Vec::new();
        let mut homebound = HashSet::new();
        // Copies of dungeons in which somebody is back whom players may never have seen.
        let mut refreshed = HashSet::new();
        let mut shares = Vec::new();
        for npc in npcs.awake_mut() {
            // Its scene moves it.
            if npc.is_airborne() {
                continue;
            }
            if let Some(act) = npc.last_act {
                let runs = if act == LastAct::Runs {
                    npc.advance_attack(
                        &mut online,
                        now,
                        impact_deadlines.is_some(),
                        next_hit_id,
                        (&npc_index, npc_hits, recoils, launched),
                        (catalog.as_deref(), timing),
                    )
                } else {
                    // Its target is whoever struck it last, wherever that one is by now.
                    let target = npc.last_player_attacker.unwrap_or_default();
                    let player = online.players.get(&target);
                    let xyz = player
                        .filter(|player| npc.space.contains_player(player))
                        .map_or(npc.xyz, |player| [player.x, player.y, player.z]);
                    npc.start_attack(
                        (&online, &npc_index, catalog.as_deref()),
                        now,
                        (target, None, xyz),
                        (dist_sq_2d(xyz, npc.xyz).sqrt(), 0.0),
                        (next_action_id, impact_deadlines),
                        fallback_usage,
                    );
                    npc.last_act = Some(LastAct::Runs);
                    true
                };
                if !runs || npc.active_attack.is_none() {
                    npc.last_act = None;
                    npc.leave_body(&online);
                    gone.push(npc.game_id);
                }
                continue;
            }
            if !npc.alive {
                let _respawn = emu_telemetry::scope!("npc.tick.npcs.respawn");
                if npc.respawn_at.is_some_and(|at| now >= at) {
                    npc.alive = true;
                    npc.hp = npc.max_hp;
                    npc.xyz = npc.spawn_xyz;
                    npc.heading = npc.spawn_heading;
                    npc.alert_target = None;
                    npc.aggro_target = None;
                    npc.active_attack = None;
                    npc.air_reaction = None;
                    npc.reaction = None;
                    npc.wear = Default::default();
                    npc.parts.clear();
                    npc.repeats.clear();
                    npc.next_attack_at = None;
                    npc.combat_ai.reset();
                    npc.respawn_at = None;
                    npc.patrol_index = 0;
                    npc.next_patrol_at = None;
                    npc.abnormalities.clear();
                    npc.hp_events_fired.clear();
                    npc.npc_target = None;
                    npc.last_player_attacker = None;
                    npc.tally.clear();
                    npc.returning = false;
                    npc.in_fight = false;
                    npc.moving_speed = None;
                    npc.state = NpcStatus::Peace;
                    if npc.space.copy().is_some() {
                        refreshed.insert(npc.space);
                    }
                    if let Ok(frame) = npc.spawn_packet().encode() {
                        for player in online.players.within(npc.space) {
                            if player.visible_npcs.contains(&npc.game_id) {
                                let _ = player.mailbox.try_send(frame.clone());
                            }
                        }
                    }
                }
                continue;
            }
            if let Some(mut air) = npc.air_reaction {
                if !air.landed && now >= air.airborne_until {
                    // The landing was settled when the reaction started.
                    npc.xyz = air.dest_xyz;
                    air.landed = true;
                }
                if now >= air.standing_until {
                    // Normal air-reaction completion does not send `S_AIR_REACTION_END`:
                    // the client plays the fall and `DownEnd` stand-up animation on its own
                    // and `S_AIR_REACTION_END` is only for abnormal cancels.
                    npc.air_reaction = None;
                } else {
                    npc.air_reaction = Some(air);
                    continue;
                }
            }
            if npc.recover(&online, now) {
                finished.push(npc.game_id);
                continue;
            }
            shares.extend(npc.decay_aggro(now));
            if let Some(until) = npc.enraged_until
                && now >= until
            {
                npc.end_anger();
                let target = npc
                    .aggro_target
                    .map_or(npc.npc_target.unwrap_or(0), game_id);
                if let Ok(frame) = npc.state.encode_with_enrage(
                    npc.game_id,
                    i32::from(npc.hp_level()),
                    target,
                    false,
                    0,
                ) {
                    npc.broadcast(&online, &frame);
                }
            }
            npc.effects = Default::default();
            if !npc.abnormalities.is_empty() || !npc.abnormality_frames.is_empty() {
                if let Some(catalog) = catalog.as_deref() {
                    npc.effects = npc.current_effects(now, catalog);
                }
                if npc.expire_abnormalities(&online, now, catalog.as_deref()) {
                    // Scripted self-destruction: the death runs after this pass.
                    finished.push(npc.game_id);
                    continue;
                }
            }
            if std::mem::take(&mut npc.cut_short) {
                npc.drop_everything(&online, now);
            }
            npc.run_scared(&online, &npc_index, now);
            // Without control it begins nothing. A skill that takes its own caster's control goes on.
            if npc.active_attack.is_none() && (npc.effects.held || npc.effects.frightened) {
                continue;
            }
            if npc.on_orders {
                npc.advance_attack(
                    &mut online,
                    now,
                    impact_deadlines.is_some(),
                    next_hit_id,
                    (&npc_index, npc_hits, recoils, launched),
                    (catalog.as_deref(), timing),
                );
                if npc.ordered.is_some() {
                    // The next order cuts what is left of the last skill, but not what was due.
                    npc.drop_attack();
                    let near = by_space.get(&npc.space).into_iter().flatten();
                    let near = near.map(|&(id, xyz)| (id, xyz, dist_sq_2d(xyz, npc.xyz)));
                    if let Some((player, xyz, distance)) = near.min_by(|a, b| a.2.total_cmp(&b.2)) {
                        npc.start_attack(
                            (&online, &npc_index, catalog.as_deref()),
                            now,
                            (player, None, xyz),
                            (distance.sqrt(), 0.0),
                            (next_action_id, impact_deadlines),
                            fallback_usage,
                        );
                    }
                } else if npc.active_attack.is_none() && npc.has_way_to_go() {
                    npc.idle(&online, now);
                }
                continue;
            }
            npc.speak(&online, now);
            npc.heed_new_target(&online, now);
            npc.heed_the_time(&online, now);
            if npc.advance_reaction(&online, now) {
                continue;
            }
            if npc.returning
                && npc.aggro_target.is_none()
                && npc.npc_target.is_none()
                && npc.active_attack.is_none()
            {
                npc.step_home(&online);
                continue;
            }
            // A device neither notices nor fights anybody: it repeats its skill.
            if npc.repeated_skill.is_some() {
                let playing = npc.advance_attack(
                    &mut online,
                    now,
                    impact_deadlines.is_some(),
                    next_hit_id,
                    (&npc_index, npc_hits, recoils, launched),
                    (catalog.as_deref(), timing),
                );
                let near = by_space.get(&npc.space).into_iter().flatten();
                // Somebody called it into a fight, which is over once nobody alive is near.
                let fights = |id: &i32| online.players.get(id).is_some_and(Player::targetable);
                if !playing
                    && npc.state == NpcStatus::Combat
                    && !near
                        .clone()
                        .any(|&(id, xyz)| fights(&id) && !npc.out_of_view(xyz))
                {
                    npc.leave_combat(&online);
                }
                let nearest = near
                    .filter(|&&(_, xyz)| !npc.out_of_view(xyz))
                    .map(|&(id, xyz)| (id, xyz, dist_sq_2d(xyz, npc.xyz)))
                    .min_by(|a, b| a.2.total_cmp(&b.2));
                if !playing && let Some((player, xyz, distance)) = nearest {
                    npc.start_attack(
                        (&online, &npc_index, catalog.as_deref()),
                        now,
                        (player, None, xyz),
                        (distance.sqrt(), 0.0),
                        (next_action_id, impact_deadlines),
                        fallback_usage,
                    );
                }
                continue;
            }
            if npc.npc_target.is_none()
                && npc.aggro_target.is_none()
                && !npc.returning
                && npc.active_attack.is_none()
                && npc.is_ally_fighter()
                && let Some(other) = npc.find_npc_target(&npc_index)
            {
                npc.wander_target = None;
                npc.stop_moving(&online);
                npc.npc_target = Some(other);
                npc.set_state(&online, NpcStatus::Combat, other);
            }
            if npc.alert_target.is_none()
                && npc.aggro_target.is_none()
                && npc.npc_target.is_none()
                && npc.active_attack.is_none()
            {
                let _patrol = emu_telemetry::scope!("npc.tick.npcs.patrol");
                npc.idle(&online, now);
            }

            npc.perceive(&online, &by_space, now);

            if npc.advance_attack(
                &mut online,
                now,
                impact_deadlines.is_some(),
                next_hit_id,
                (&npc_index, npc_hits, recoils, launched),
                (catalog.as_deref(), timing),
            ) {
                continue;
            }

            // A decoy holds the monster while it lives; then the monster returns to its player.
            if let Some(decoy) = npc.decoy {
                if npc_index
                    .get(&decoy)
                    .is_some_and(|target| target.space() == npc.space)
                {
                    npc.npc_target = Some(decoy);
                } else {
                    npc.decoy = None;
                    npc.npc_target = None;
                }
            }
            let player_target = npc.aggro_target.filter(|_| npc.decoy.is_none());
            let Some(target_id) = player_target else {
                // No player to fight: an NPC opponent, if any.
                let Some(other) = npc.npc_target else {
                    npc.combat_ai.reset();
                    // The opponent died or was dropped: leave combat instead of idling in it.
                    if npc.in_fight && npc.active_attack.is_none() {
                        npc.next_attack_at = None;
                        npc.leave_combat(&online);
                        resets.extend(npc.reset_key());
                    }
                    continue;
                };
                let within_leash = !npc.has_strayed();
                let Some(target_xyz) = npc_index
                    .get(&other)
                    .filter(|target| {
                        target.space() == npc.space
                            && (!target.returning || npc.decoy == Some(other))
                            && within_leash
                    })
                    .map(|target| target.xyz)
                else {
                    npc.npc_target = None;
                    npc.next_attack_at = None;
                    npc.combat_ai.reset();
                    npc.leave_combat(&online);
                    resets.extend(npc.reset_key());
                    continue;
                };
                let gave_up = npc.engage(
                    &online,
                    (&npc_index, catalog.as_deref()),
                    now,
                    (0, Some(other), target_xyz),
                    (next_action_id, impact_deadlines),
                    fallback_usage,
                );
                if gave_up {
                    npc.give_up(&online);
                    resets.extend(npc.reset_key());
                    homebound.extend(npc.own_party());
                }
                continue;
            };
            let _engage = emu_telemetry::scope!("npc.tick.npcs.engage");
            // The client of its target hears of a called monster a moment later.
            let unknown =
                |p: &Player| npc.space.contains_player(p) && !p.visible_npcs.contains(&npc.game_id);
            if npc.has_just_come(now) && online.players.get(&target_id).is_some_and(unknown) {
                continue;
            }
            let target_pos = online
                .players
                .get(&target_id)
                .filter(|p| {
                    npc.space.contains_player(p)
                        && npc.can_reach(p)
                        && p.visible_npcs.contains(&npc.game_id)
                })
                .map(|p| [p.x, p.y, p.z]);
            // `returnDistance` / leash limits how far the NPC itself
            // strays from its spawn; measuring the target instead made an NPC at home drop a
            // player standing at the edge of its view radius in the same tick it engaged.
            let within_leash = !npc.has_strayed();
            let Some(target_xyz) = target_pos.filter(|_| within_leash) else {
                npc.drop_attack();
                npc.next_attack_at = None;
                npc.release_target(&online);
                // A lost target leaves the hate list and the next entry takes over; past the
                // leash the NPC forgets everyone and returns to spawn.
                if within_leash && let Some(next) = npc.drop_aggro(target_id) {
                    if let Some(player) = online.players.get(&next)
                        && let Ok(frame) = (S_NPC_TARGET_USER {
                            Target: npc.game_id,
                            Status: 1,
                        })
                        .encode()
                    {
                        let _ = player.mailbox.try_send(frame);
                    }
                    continue;
                }
                npc.combat_ai.reset();
                npc.leave_combat(&online);
                resets.extend(npc.reset_key());
                // One that merely has nobody left to hate leaves the others fighting.
                if !within_leash {
                    homebound.extend(npc.own_party());
                }
                continue;
            };

            let gave_up = npc.engage(
                &online,
                (&npc_index, catalog.as_deref()),
                now,
                (target_id, None, target_xyz),
                (next_action_id, impact_deadlines),
                fallback_usage,
            );
            // It found no way to its target. At its spawn point it is home at once.
            if gave_up {
                npc.give_up(&online);
                resets.extend(npc.reset_key());
                homebound.extend(npc.own_party());
            }
        }

        // A member that finds no way, or strayed too far (an emulator choice), takes its whole
        // party home.
        for npc in npcs.awake_mut().filter(|npc| {
            npc.alive
                && npc.state == NpcStatus::Combat
                && npc
                    .event_party
                    .is_some_and(|party| homebound.contains(&party))
        }) {
            npc.give_up(&online);
            resets.extend(npc.reset_key());
        }

        super::aggro::share_aggro(npcs, &online, shares);

        // 3. Scripted zone events started by AI works, health thresholds and flags.
        let groups: Vec<(events::Layer, u32)> = npcs
            .awake_mut()
            .filter_map(|npc| {
                let group = npc.combat_ai.pending_event.take()?;
                Some((npc.layer(), group))
            })
            .collect();
        let summons: Vec<(u64, u32)> = npcs
            .awake_mut()
            .filter_map(|npc| Some((npc.game_id, npc.combat_ai.pending_spawn.take()?)))
            .collect();
        self.advance_projectiles(&mut online, now);
        self.drop_abandoned_projectiles(&online);
        self.show_lying_projectiles(&online);
        self.apply_npc_hits(&online, now);
        self.settle_aftermath(&online, &npc_index, now);
        for id in finished {
            self.kill_npc(&online, id, None, now);
        }
        for id in gone {
            self.forget_if_scripted(id);
        }
        for (layer, group) in groups {
            self.in_layer(layer, |world| world.queue_group(layer.space, group));
        }
        for (summoner, group) in summons {
            self.queue_summons(&online, summoner, group, now);
        }
        self.update_summons(&mut online, now);
        self.update_player_summons(&mut online, now);
        for party in homebound {
            self.revive_party(party, now);
        }
        for (layer, key) in resets {
            self.in_layer(layer, |world| {
                world.queue_npc_reset(layer.space, key);
            });
        }
        self.run_events(&mut online, now);
        for space in refreshed {
            events::notify_space(&online, space, || crate::online::WorkEvent::RefreshNpcs);
        }
        self.end_attempts(|space| by_space.contains_key(&space));
        for (&space, there) in &by_space {
            self.watch_attempt(space, there.iter().map(|&(player, _)| player), now);
        }
        self.npcs.settle(|space| by_space.contains_key(&space));
    }
}
