// SPDX-License-Identifier: AGPL-3.0-only
//! NPCs a player's skill summons (`SummonNpc`): Warrior shadows, Mystic thralls.
//! They follow their owner, fight the monster the owner strikes and
//! disappear when their life time ends or the owner leaves.

use super::*;
use crate::online::WorkEvent;
use tera_datacenter::NpcSpawn;

/// How far a following summon may stray from its owner before it walks back (emulator choice).
const FOLLOW_LEASH: f32 = 600.0;

/// The player who summoned an NPC.
#[derive(Clone, Copy)]
pub(crate) struct PlayerOwner {
    pub(crate) char_id: i32,
    /// When the summon leaves (`NpcData@lifeTime`).
    pub(crate) expires_at: Instant,
    /// The monster the owner last struck; the summon's `TargetMyOwnerTarget()`.
    pub(crate) target: Option<u64>,
    /// `getAggroFromPc`/`aggroRate`: monsters fighting the owner turn to the summon.
    pub(crate) draws_aggro: bool,
    /// Ordered to stand by (`spiritStandBy`): it holds its place instead of following.
    pub(crate) standing: bool,
}

/// How far from a decoy a monster fighting its owner is drawn to it (emulator choice).
const DECOY_RADIUS: f32 = 1_000.0;

/// Who summons what, from where.
pub struct SummonRequest {
    pub owner: i32,
    pub owner_max_hp: i64,
    /// HP the cast cost the owner (`Cost@hpRate`).
    pub sacrificed_hp: i64,
    pub owner_attack: i32,
    pub owner_defence: i32,
    pub anchor: [f32; 3],
    pub heading: i16,
    pub spec: tera_assets::PlayerSummon,
    /// What the owner's passivities add (227).
    pub bonus: tera_datacenter::SummonBonus,
}

impl NpcRegistry {
    /// Spawns a player's summon in front of `anchor`, replacing the owner's earlier summon of
    /// the same template, and returns its game ID.
    pub fn spawn_player_summon(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        request: SummonRequest,
        now: Instant,
    ) -> Option<u64> {
        let SummonRequest {
            owner,
            owner_max_hp,
            sacrificed_hp,
            owner_attack,
            owner_defence,
            anchor,
            heading,
            spec,
            bonus,
        } = request;
        self.ensure_space(space, catalog);
        let key = QuestNpc {
            hunting_zone_id: spec.hunting_zone_id,
            template_id: spec.template_id,
        };
        let replaced: Vec<u64> = self
            .npcs
            .values()
            .filter(|npc| {
                npc.template.key == key
                    && npc
                        .player_owner
                        .is_some_and(|summon| summon.char_id == owner)
            })
            .map(|npc| npc.game_id)
            .collect();
        for id in replaced {
            self.despawn_player_summon(online, id);
        }
        let rad = f32::from(heading) * (PI / 32_768.0);
        let spawn = NpcSpawn {
            zone_id: space.zone_id(),
            npc: key,
            xyz: crate::game::terrain::walk_reachable(
                space.zone_id(),
                anchor,
                [
                    anchor[0] + rad.cos() * spec.distance,
                    anchor[1] + rad.sin() * spec.distance,
                    anchor[2],
                ],
                true,
            )
            .end,
            heading,
            passive: true,
            patrol_points: Vec::new(),
        };
        let npc = self.insert_spawn(space, catalog, &spawn, None)?;
        // A summon fights for its
        // owner within its alert radius and follows the owner as its home.
        let behavior = &mut npc.template.behavior;
        behavior.aggressive = true;
        behavior.aggro_radius = behavior.aggro_radius.max(behavior.alert_radius).max(500.0);
        behavior.leash_range = behavior.leash_range.max(FOLLOW_LEASH);
        // The owner's sacrifice, health and gear add to the template's own values.
        npc.max_hp += (sacrificed_hp as f32 * spec.hp_ratio) as i64
            + (owner_max_hp as f32 * spec.bonus_hp_rate) as i64;
        npc.hp = npc.max_hp;
        npc.template.attack += (owner_attack as f32 * spec.atk_ratio).trunc();
        npc.template.defence += (owner_defence as f32 * spec.def_ratio).trunc();
        if bonus.damage != 1.0 {
            // Damage grows with 1 + attack x rate, so this raises it by exactly the bonus.
            let rate = constant("attack_stat_rate");
            let attack = f64::from(npc.template.attack);
            npc.template.attack = (((1.0 + attack * rate) * bonus.damage - 1.0) / rate) as f32;
        }
        npc.template.defence *= bonus.defence as f32;
        npc.player_owner = Some(PlayerOwner {
            char_id: owner,
            expires_at: now
                + Duration::from_millis(u64::from(spec.lifetime_ms.max(1_000)))
                    .mul_f64(bonus.duration),
            target: None,
            draws_aggro: spec.aggro_rate > 0.0,
            standing: false,
        });
        let id = npc.game_id;
        super::events::notify_space(online, space, || WorkEvent::RefreshNpcs);
        Some(id)
    }

    /// Gives `owner`'s summons an order (`Targeting@method` `spirit*`). Attack orders go at
    /// `target` when it is a living monster, otherwise at the nearest one within `radius` of
    /// `origin`.
    pub fn command_player_summons(
        &mut self,
        owner: i32,
        command: tera_datacenter::SummonCommand,
        (target, origin, radius): (u64, [f32; 3], f32),
    ) {
        use tera_datacenter::SummonCommand;
        let space = self
            .npcs
            .values()
            .find(|npc| {
                npc.player_owner
                    .is_some_and(|summon| summon.char_id == owner)
            })
            .map(|npc| npc.space);
        let Some(space) = space else {
            return;
        };
        let hostile = |npc: &SpawnedNpc| {
            npc.alive && npc.space == space && !npc.template.is_villager && npc.can_be_attacked()
        };
        let victim = match command {
            SummonCommand::Attack | SummonCommand::UseSkill => self
                .npcs
                .get(&target)
                .filter(|npc| hostile(npc))
                .map(|npc| npc.game_id)
                .or_else(|| {
                    self.npcs
                        .values()
                        .filter(|npc| hostile(npc))
                        .map(|npc| (npc.game_id, dist_sq_2d(npc.xyz, origin)))
                        .filter(|&(_, d2)| d2 <= radius * radius)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(id, _)| id)
                }),
            SummonCommand::Follow | SummonCommand::StandBy => None,
        };
        for npc in self.npcs.values_mut() {
            let Some(summon) = npc.player_owner.as_mut() else {
                continue;
            };
            if summon.char_id != owner {
                continue;
            }
            summon.standing = command == SummonCommand::StandBy;
            summon.target = victim;
            if victim.is_none() {
                npc.npc_target = None;
                npc.active_attack = None;
                npc.combat_ai.reset();
                if summon.standing {
                    npc.spawn_xyz = npc.xyz;
                } else {
                    npc.returning = true;
                }
            }
        }
    }

    /// Records the monster `owner` struck, for that owner's summons.
    pub fn note_owner_target(&mut self, owner: i32, target: u64) {
        for npc in self.npcs.values_mut() {
            if let Some(summon) = npc.player_owner.as_mut()
                && summon.char_id == owner
            {
                summon.target = Some(target);
            }
        }
    }

    /// Moves each player's summon with its owner, sends it at its owner's target, and
    /// despawns it once its time is up or its owner is gone.
    pub(super) fn update_player_summons(&mut self, online: &mut Online, now: Instant) {
        let mut gone = Vec::new();
        let mut decoys = Vec::new();
        let hostile: HashSet<u64> = self
            .npcs
            .values()
            .filter(|npc| npc.alive && !npc.template.is_villager && npc.can_be_attacked())
            .map(|npc| npc.game_id)
            .collect();
        for npc in self.npcs.values_mut() {
            let Some(summon) = npc.player_owner.as_mut() else {
                continue;
            };
            let owner = online.players.get(&summon.char_id);
            let Some(owner) = owner.filter(|owner| {
                npc.alive
                    && summon.expires_at > now
                    && owner.hp > 0
                    && npc.space.contains_player(owner.id, owner.zone)
            }) else {
                gone.push(npc.game_id);
                continue;
            };
            // The owner is the summon's home: it follows them and leashes around them.
            if !summon.standing {
                npc.spawn_xyz = [owner.x, owner.y, owner.z];
            }
            if summon.draws_aggro {
                decoys.push((npc.game_id, summon.char_id, npc.space, npc.xyz));
            }
            summon.target = summon.target.filter(|target| hostile.contains(target));
            if let Some(target) = summon.target
                && npc.npc_target != Some(target)
                && npc.active_attack.is_none()
            {
                npc.npc_target = Some(target);
                npc.returning = false;
                npc.set_state(online, NpcStatus::Combat, target);
            }
        }
        for id in gone {
            self.despawn_player_summon(online, id);
        }
        // A monster whose decoy fell or left goes back to its player.
        let live: HashSet<u64> = self
            .npcs
            .values()
            .filter(|npc| npc.alive && npc.player_owner.is_some())
            .map(|npc| npc.game_id)
            .collect();
        for npc in self.npcs.values_mut() {
            if let Some(decoy) = npc.decoy
                && !live.contains(&decoy)
            {
                npc.decoy = None;
                if npc.npc_target == Some(decoy) {
                    npc.npc_target = None;
                }
            }
        }
        // Like `getAggroFromPc`, monsters fighting the owner near a decoy turn to it.
        for (decoy, owner, space, at) in decoys {
            for npc in self.npcs.values_mut() {
                if npc.alive
                    && npc.space == space
                    && npc.aggro_target == Some(owner)
                    && npc.decoy.is_none()
                    && dist_sq_2d(npc.xyz, at) <= DECOY_RADIUS * DECOY_RADIUS
                {
                    npc.decoy = Some(decoy);
                }
            }
        }
    }

    fn despawn_player_summon(&mut self, online: &mut Online, id: u64) {
        let Some(npc) = self.npcs.remove(&id) else {
            return;
        };
        let Ok(frame) = (S_DESPAWN_NPC {
            GameId: id,
            X: npc.xyz[0],
            Y: npc.xyz[1],
            Z: npc.xyz[2],
            Type: 1,
            DespawnScript: npc.template.despawn_script_id,
        })
        .encode() else {
            return;
        };
        for player in online.players.values_mut() {
            if npc.space.contains_player(player.id, player.zone) && player.visible_npcs.remove(&id)
            {
                let _ = player.mailbox.try_send(frame.clone());
            }
        }
    }
}
