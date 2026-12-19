// SPDX-License-Identifier: AGPL-3.0-only
//! NPCs a player's skill summons (`SummonNpc`): Warrior shadows, Mystic thralls. Like the
//! historical summons they follow their owner, fight the monster the owner strikes and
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
}

/// Who summons what, from where.
pub struct SummonRequest {
    pub owner: i32,
    pub owner_max_hp: i64,
    pub anchor: [f32; 3],
    pub heading: i16,
    pub spec: tera_assets::PlayerSummon,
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
            anchor,
            heading,
            spec,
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
            xyz: [
                anchor[0] + rad.cos() * spec.distance,
                anchor[1] + rad.sin() * spec.distance,
                anchor[2],
            ],
            heading,
            passive: true,
            patrol_points: Vec::new(),
        };
        let npc = self.insert_spawn(space, catalog, &spawn, None)?;
        // GF strips the summon's own `isAggressiveMonster` placement; a summon fights for its
        // owner within its alert radius and follows the owner as its home.
        let behavior = &mut npc.template.behavior;
        behavior.aggressive = true;
        behavior.aggro_radius = behavior.aggro_radius.max(behavior.alert_radius).max(500.0);
        behavior.leash_range = behavior.leash_range.max(FOLLOW_LEASH);
        // Like the historical `hpRatio`, a summon authored with a token pool scales its owner's.
        if npc.max_hp <= 1 && spec.hp_ratio > 0.0 {
            npc.max_hp = ((owner_max_hp as f64) * f64::from(spec.hp_ratio)).round() as i64;
            npc.hp = npc.max_hp;
        }
        npc.player_owner = Some(PlayerOwner {
            char_id: owner,
            expires_at: now + Duration::from_millis(u64::from(spec.lifetime_ms.max(1_000))),
            target: None,
        });
        let id = npc.game_id;
        super::events::notify_space(online, space, || WorkEvent::RefreshNpcs);
        Some(id)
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
            npc.spawn_xyz = [owner.x, owner.y, owner.z];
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
