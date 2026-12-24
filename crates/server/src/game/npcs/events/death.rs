// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

impl NpcRegistry {
    /// Kills an NPC without a hit (an event `killNpc`, periodic or reflected damage). `by`
    /// receives the kill credit, or else the player it fought.
    pub(in crate::game::npcs) fn kill_npc(
        &mut self,
        online: &Online,
        npc_id: u64,
        by: Option<i32>,
        now: Instant,
    ) {
        if let Some(npc) = self.npcs.get(&npc_id) {
            let fought = npc.aggro_target.or(npc.last_player_attacker);
            self.finish_npc(online, npc_id, [by, fought], now);
        }
    }

    /// The end of an NPC no player's hit kills: its action ends, and the events of its space hear
    /// of it. The kill belongs to those who struck it first, or to the first of the players in
    /// `credit` who is still there if nobody has struck it.
    pub(in crate::game::npcs) fn finish_npc(
        &mut self,
        online: &Online,
        npc_id: u64,
        credit: [Option<i32>; 2],
        now: Instant,
    ) {
        let Some(npc) = self.npcs.get_mut(&npc_id).filter(|npc| npc.alive) else {
            return;
        };
        let cancelled = npc.die(now);
        let tally = std::mem::take(&mut npc.tally);
        // Only credit a scripted `killNpc` (e.g. Argon Predator 828:5000 when the spike dies) to
        // a player who actually fought/damaged that NPC; unaggroed cleanup kills (e.g. remaining
        // Agitated Ghilliedhus 827:5017 after Varkas dies) drop no loot and award no XP.
        // Whoever hears of it decides who owns it.
        let strikers = tally.strikes().iter().map(|strike| strike.player);
        let credited = credit.into_iter().flatten().chain(strikers).find_map(|id| {
            let player = online.players.get(&id)?;
            npc.space.contains_player(player).then_some(player)
        });
        if let Some(player) = credited {
            let kill = super::super::Kill {
                npc_id,
                space: npc.space,
                xyz: npc.xyz,
                max_hp: npc.max_hp,
                template: npc.template.clone(),
                tally,
                encore: npc.encore.is_some(),
                handed_on: false,
            };
            let _ = player
                .work_mailbox
                .try_send(WorkEvent::NpcKilled(Box::new(kill)));
        }
        if let Some(attack) = cancelled
            && let Ok(frame) = (S_ACTION_END {
                GameId: npc_id,
                X: npc.xyz[0],
                Y: npc.xyz[1],
                Z: npc.xyz[2],
                Heading: attack.heading,
                TemplateId: npc.template.key.skill_lender().template_id,
                SkillId: attack.skill_id,
                Type: 23,
                ActionId: attack.action_id,
            })
            .encode()
        {
            npc.broadcast(online, &frame);
        }
        if npc.last_act.is_none() {
            npc.leave_body(online);
        }
        let (space, key, territory) = (npc.space, npc.template.key, npc.event_territory);
        let party = npc.event_party;
        self.check_hp_triggers(npc_id);
        self.on_npc_death(space, npc_id, key, territory, party);
        self.note_fallen(npc_id);
        self.forget_if_scripted(npc_id);
    }

    /// Removes a dead NPC that never respawns in place (work-object and event spawns).
    pub(in crate::game::npcs) fn forget_if_scripted(&mut self, npc_id: u64) {
        if self.npcs.get(&npc_id).is_some_and(|npc| {
            !npc.alive
                && npc.last_act.is_none()
                && (npc.work_origin.is_some()
                    || npc.event_territory.is_some()
                    || npc.summoner.is_some())
        }) {
            self.queue_event_respawn(npc_id);
            self.npcs.remove(&npc_id);
        }
    }
}

impl SpawnedNpc {
    /// Tells its viewers that it is dead and gone.
    pub(in crate::game::npcs) fn leave_body(&mut self, online: &Online) {
        self.set_state(online, NpcStatus::Dead, 0);
        if let Ok(frame) = (S_DESPAWN_NPC {
            GameId: self.game_id,
            X: self.xyz[0],
            Y: self.xyz[1],
            Z: self.xyz[2],
            Type: 5,
            ..Default::default()
        })
        .encode()
        {
            self.broadcast(online, &frame);
        }
    }

    /// Marks the NPC dead and schedules its respawn; returns the attack its death cancels.
    pub(in crate::game::npcs) fn die(&mut self, now: Instant) -> Option<CancelledNpcAttack> {
        self.hp = 0;
        self.alive = false;
        self.aggro_target = None;
        self.npc_target = None;
        self.air_reaction = None;
        self.reaction = None;
        self.fear = None;
        self.cut_short = false;
        self.next_attack_at = None;
        self.combat_ai.reset();
        self.abnormalities.clear();
        self.abnormality_levels.clear();
        self.abnormality_damage.clear();
        self.hp_changes.clear();
        self.abnormality_casters.clear();
        self.abnormality_frames.clear();
        self.left_behind.clear();
        self.aftermath.clear();
        // It comes back with its own speed and pace.
        self.effects = Default::default();
        self.abnormality_follow_ups.clear();
        self.shield = Default::default();
        self.abnormality_ticks.clear();
        self.stat_links.clear();
        self.abnormality_strength.clear();
        self.clear_aggro();
        self.end_anger();
        if self.back {
            self.respawn_at = None;
        } else if self.encounter.is_none()
            && self.event_territory.is_none()
            && self.summoner.is_none()
        {
            let usual_ms = self.template.behavior.respawn_ms;
            let roll = || crate::damage::Roll::unit(&mut self.wander_rng);
            let after = clears::respawn_ms(self.space, self.template.key, usual_ms, roll);
            self.respawn_at = after.map(|ms| now + Duration::from_millis(ms));
        } else if let Some(respawn) = self.event_place.and_then(|place| place.respawn) {
            let roll = crate::damage::Roll::unit(&mut self.wander_rng);
            self.respawn_at = Some(now + Duration::from_millis(respawn.delay_ms(roll)));
        }
        let known = |skill: &u32| self.attack_skills.iter().any(|it| it.skill_id == *skill);
        self.last_act = self
            .death_skill
            .filter(known)
            .map(crate::npcs::LastAct::Due);
        self.active_attack.take().map(|attack| CancelledNpcAttack {
            skill_id: attack.skill_id,
            action_id: attack.action_id,
            heading: attack.heading,
        })
    }
}
