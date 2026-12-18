// SPDX-License-Identifier: AGPL-3.0-only
//! Position changes, teleports, mounts and the companion.

use super::*;

impl Visit {
    pub(crate) fn reaction_motion(
        &self,
        code: u16,
        packet: &[u8],
    ) -> io::Result<Option<C_PLAYER_LOCATION>> {
        if !self.entered() {
            return Ok(None);
        }
        let (id, seq, xyz) = if code == opcode::C_UPDATE_REACTION_POS {
            let r = C_UPDATE_REACTION_POS::decode(packet)?;
            (r.BehaviorId, Some(r.Sequence), [r.X, r.Y, r.Z])
        } else {
            let r = C_NOTIFY_LOCATION_IN_REACTION::decode(packet)?;
            (r.BehaviorId, None, [r.X, r.Y, r.Z])
        };
        let mut online = self.online.lock();
        let Some(player) = online.players.get_mut(&self.character().Id) else {
            return Ok(None);
        };
        if player.hp <= 0
            || !player
                .reaction
                .as_mut()
                .is_some_and(|state| state.accept(id, seq, xyz))
        {
            return Ok(None);
        }
        let [x, y, z] = xyz;
        Ok(Some(C_PLAYER_LOCATION {
            X: x,
            Y: y,
            Z: z,
            DestX: x,
            DestY: y,
            DestZ: z,
            Heading: self.state.heading,
            ..Default::default()
        }))
    }

    pub(crate) fn clear_reaction(&self) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.reaction = None;
        }
    }

    pub fn set_action_position(&mut self, xyz: [f32; 3], heading: i16) {
        self.state.xyz = xyz;
        self.state.heading = heading;
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.reaction = None;
            player.x = xyz[0];
            player.y = xyz[1];
            player.z = xyz[2];
            player.heading = heading;
        }
    }

    /// Discard map-local interactions immediately. The next topology may be
    /// the same zone and the player may still be within range of the old NPC.
    fn clear_interactions(&mut self) {
        (self.work_mailbox, self.work_inbox) = mpsc::channel(64);
        self.has_moved = false;
        self.dialogs.leave_space();
        self.gathering = Gathering::default();
        self.merchant = None;
        self.warehouse_contract = None;
        self.enchant_contract = None;
        self.ingame_store_contract = None;
        self.companion_tick = None;
        self.item_sections.clear();
        self.work_objects.clear();
        self.pending_recipe = None;
        self.visible_npcs.clear();
        self.encounter_deadline = None;
    }

    pub fn teleport_to(
        &mut self,
        zone: i32,
        xyz: [f32; 3],
        heading: i16,
    ) -> io::Result<Vec<Vec<u8>>> {
        self.unpublish();
        self.phase = VisitPhase::Transferring;
        self.clear_interactions();
        self.state.zone = zone;
        self.state.xyz = xyz;
        self.state.heading = heading;
        Ok(vec![
            S_LOAD_TOPO {
                Zone: zone,
                X: xyz[0],
                Y: xyz[1],
                Z: xyz[2],
                ..Default::default()
            }
            .encode()?,
        ])
    }

    pub fn set_mount(&mut self, vehicle_id: u32, skill_id: u32) -> io::Result<Vec<Vec<u8>>> {
        if self.mount_id == vehicle_id {
            return Ok(Vec::new());
        }
        self.mount_id = vehicle_id;
        let frame = if vehicle_id == 0 {
            S_UNMOUNT_VEHICLE {
                GameId: self.game_id(),
                Skill: skill_id,
            }
            .encode()?
        } else {
            S_MOUNT_VEHICLE {
                GameId: self.game_id(),
                Id: vehicle_id,
                Skill: skill_id,
                ..Default::default()
            }
            .encode()?
        };
        self.broadcast_space_except(&frame);
        Ok(vec![frame])
    }

    pub fn set_companion(&mut self, companion: Option<S_SPAWN_NPC>) -> io::Result<Vec<Vec<u8>>> {
        let owner = self.character().Id;
        let mut online = self.online.lock();
        let Some(player) = online.players.get_mut(&owner) else {
            return Ok(Vec::new());
        };
        let mut frames = Vec::new();
        if let Some(previous) = &player.companion {
            frames.push(actors::despawn(previous).encode()?);
        }
        if let Some(actor) = &companion {
            frames.push(actor.encode()?);
        }
        player.companion = companion;
        self.companion_tick = None;
        online.reconcile_companions(owner)?;
        Ok(frames)
    }

    /// The player's companion actor, if one follows them.
    pub fn companion(&self) -> Option<S_SPAWN_NPC> {
        self.online
            .lock()
            .players
            .get(&self.character().Id)
            .and_then(|player| player.companion.clone())
    }

    pub fn move_companion(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let frame = companions::follow(&mut self.online.lock(), self.character().Id)?;
        self.companion_tick = frame.as_ref().map(|_| companions::next_tick());
        Ok(frame.into_iter().collect())
    }

    pub fn schedule_companion(&mut self) {
        if self.companion_tick.is_none()
            && self
                .online
                .lock()
                .players
                .get(&self.character().Id)
                .is_some_and(|player| player.companion.is_some())
        {
            self.companion_tick = Some(companions::next_tick());
        }
    }
}
