// SPDX-License-Identifier: AGPL-3.0-only

use std::io;

use tera_protocol::{
    packets::{S_DESPAWN_USER, S_USER_EXTERNAL_CHANGE, S_USER_LOCATION},
    wire::Packet,
};

use crate::{
    followers,
    online::{Online, Player},
};

/// Retries the viewer's pending despawns; true when none are left.
fn flush_despawns(viewer: &mut Player) -> bool {
    while let Some(frame) = viewer.pending_despawns.first() {
        if viewer.mailbox.try_send(frame.clone()).is_err() {
            return false;
        }
        viewer.pending_despawns.remove(0);
    }
    true
}

/// Sends a despawn, keeping it for a retry when the viewer's mailbox is full.
fn send_despawn(viewer: &mut Player, frame: Vec<u8>) {
    if !flush_despawns(viewer) || viewer.mailbox.try_send(frame.clone()).is_err() {
        viewer.pending_despawns.push(frame);
    }
}

impl Online {
    pub fn equipment(&mut self, actor: i32, change: S_USER_EXTERNAL_CHANGE) -> io::Result<Vec<u8>> {
        if let Some(player) = self.players.get_mut(&actor) {
            let avatar = std::sync::Arc::make_mut(&mut player.avatar);
            macro_rules! copy_fields {
                ($($field:ident),* $(,)?) => { $(avatar.$field = change.$field;)* };
            }
            copy_fields!(
                Weapon,
                Body,
                Hand,
                Feet,
                Underwear,
                Head,
                Face,
                WeaponEnchant,
                StyleHead,
                StyleFace,
                StyleBack,
                StyleWeapon,
                StyleBody,
                StyleFootprint,
            );
        }
        let frame = change.encode()?;
        for peer in self
            .players
            .values()
            .filter(|peer| peer.displayed.contains(&actor))
        {
            let _ = peer.mailbox.try_send(frame.clone());
        }
        Ok(frame)
    }

    pub fn reconcile(&mut self, player: i32, rebuild_receiver: bool) -> io::Result<()> {
        if let Some(viewer) = self.players.get_mut(&player) {
            flush_despawns(viewer);
        }
        let Some(viewer) = self.players.get(&player) else {
            return Ok(());
        };
        let peers: Vec<_> = self
            .players
            .values()
            .filter(|peer| peer.id != player && self.same_space(viewer, peer))
            .map(|peer| peer.id)
            .collect();
        for peer in peers {
            if rebuild_receiver {
                self.despawn(player, peer)?;
                self.despawn_followers(player, peer, followers::SIGHT, &[])?;
            }
            self.spawn(player, peer)?;
            self.spawn(peer, player)?;
            self.sync_followers(player, peer, followers::SIGHT)?;
            self.sync_followers(peer, player, followers::SIGHT)?;
        }
        Ok(())
    }

    /// Shows a change of `owner`'s followers to everyone in the same space.
    pub fn reconcile_followers(&mut self, owner: i32) -> io::Result<()> {
        let Some(source) = self.players.get(&owner) else {
            return Ok(());
        };
        let viewers: Vec<_> = self
            .players
            .values()
            .filter(|viewer| viewer.id != owner && self.same_space(source, viewer))
            .map(|viewer| viewer.id)
            .collect();
        for viewer in viewers {
            self.sync_followers(viewer, owner, followers::SUMMON)?;
        }
        Ok(())
    }

    /// Removes the followers of `owner` from the viewer's screen, except the IDs in `keep`.
    fn despawn_followers(
        &mut self,
        viewer: i32,
        owner: i32,
        reason: i32,
        keep: &[u64],
    ) -> io::Result<()> {
        let viewer = self.players.get_mut(&viewer).unwrap();
        let gone: Vec<_> = viewer
            .displayed_followers
            .iter()
            .filter(|&(id, &(of, _))| of == owner && !keep.contains(id))
            .map(|(&id, &(_, kind))| (id, kind))
            .collect();
        for (id, kind) in gone {
            send_despawn(viewer, kind.despawn(id, reason)?);
            viewer.displayed_followers.remove(&id);
        }
        Ok(())
    }

    fn sync_followers(&mut self, viewer: i32, owner: i32, reason: i32) -> io::Result<()> {
        let followers = &self.players[&owner].followers;
        let shown = &self.players[&viewer].displayed_followers;
        let current: Vec<_> = followers.iter().map(|follower| follower.id()).collect();
        let new = followers
            .iter()
            .filter(|follower| !shown.contains_key(&follower.id()))
            .map(|follower| Ok((follower.id(), follower.kind(), follower.spawn(reason)?)))
            .collect::<io::Result<Vec<_>>>()?;
        self.despawn_followers(viewer, owner, reason, &current)?;
        let viewer = self.players.get_mut(&viewer).unwrap();
        for (id, kind, frame) in new {
            if viewer.displayed.contains(&owner) && viewer.mailbox.try_send(frame).is_ok() {
                viewer.displayed_followers.insert(id, (owner, kind));
            }
        }
        Ok(())
    }

    fn spawn(&mut self, viewer: i32, actor: i32) -> io::Result<()> {
        if self.players[&viewer].displayed.contains(&actor) {
            return Ok(());
        }
        let source = &self.players[&actor];
        let mut packet = (*source.avatar).clone();
        (packet.X, packet.Y, packet.Z) = (source.x, source.y, source.z);
        packet.Heading = source.heading;
        let viewer = self.players.get_mut(&viewer).unwrap();
        if flush_despawns(viewer) && viewer.mailbox.try_send(packet.encode()?).is_ok() {
            viewer.displayed.insert(actor);
        }
        Ok(())
    }

    fn despawn(&mut self, viewer: i32, actor: i32) -> io::Result<()> {
        let viewer = self.players.get_mut(&viewer).unwrap();
        if viewer.displayed.contains(&actor) {
            let packet = S_DESPAWN_USER {
                GameId: crate::online::game_id(actor),
                ..Default::default()
            };
            send_despawn(viewer, packet.encode()?);
            viewer.displayed.remove(&actor);
        }
        Ok(())
    }

    pub fn remove(&mut self, actor: i32) {
        crate::channels::leave_all(self, actor);
        let _ = self.leave_duel(actor);
        self.players.remove(&actor);
        let viewers: Vec<_> = self.players.values().map(|viewer| viewer.id).collect();
        for viewer in viewers {
            let _ = self.despawn_followers(viewer, actor, followers::SUMMON, &[]);
        }
        for viewer in self.players.values_mut() {
            if viewer.displayed.remove(&actor) {
                let packet = S_DESPAWN_USER {
                    GameId: crate::online::game_id(actor),
                    ..Default::default()
                };
                if let Ok(frame) = packet.encode() {
                    send_despawn(viewer, frame);
                }
            }
        }
    }

    pub fn movement(&mut self, actor: i32, motion: S_USER_LOCATION, first: bool) -> io::Result<()> {
        let Some(player) = self.players.get_mut(&actor) else {
            return Ok(());
        };
        (player.x, player.y, player.z) = (motion.X, motion.Y, motion.Z);
        player.heading = motion.Heading;
        self.reconcile(actor, first)?;
        let frame = motion.encode()?;
        for peer in self
            .players
            .values()
            .filter(|peer| peer.displayed.contains(&actor))
        {
            let _ = peer.mailbox.try_send(frame.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tera_protocol::packets::S_SPAWN_USER;
    use tokio::sync::mpsc;

    use super::*;

    fn player(id: i32, mailbox: mpsc::Sender<Vec<u8>>) -> Player {
        let (work_mailbox, _) = mpsc::channel(1);
        Player {
            id,
            name: String::new(),
            zone: 5,
            level: 1,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            class: 0,
            race: 0,
            gender: 0,
            hp: 100,
            mp: 100,
            max_hp: 100,
            max_mp: 100,
            mana: Default::default(),
            incoming_stats: Default::default(),
            abnormalities: Default::default(),
            mailbox,
            work_mailbox,
            avatar: Arc::new(S_SPAWN_USER::default()),
            heading: 0,
            displayed: Default::default(),
            followers: Vec::new(),
            displayed_followers: Default::default(),
            pending_despawns: Vec::new(),
            visible_npcs: Default::default(),
            shields: Default::default(),
            damage_guard: Default::default(),
            reaction: None,
            skill_hit_invincibility: None,
            block: Default::default(),
            pve_damaged_at: None,
            pve_cleared_at: None,
            recent_skills: Default::default(),
            duel: None,
        }
    }

    #[test]
    fn a_despawn_that_meets_a_full_mailbox_is_retried() {
        let (viewer_mailbox, mut viewer_inbox) = mpsc::channel(1);
        let (actor_mailbox, _actor_inbox) = mpsc::channel(8);
        let mut online = Online::default();
        online.players.insert(1, player(1, viewer_mailbox));
        online.players.insert(2, player(2, actor_mailbox));
        online.reconcile(1, false).unwrap();
        assert!(online.players[&1].displayed.contains(&2));
        // The spawn fills the viewer's one-frame mailbox, so the despawn has to wait.
        online.remove(2);
        assert_eq!(online.players[&1].pending_despawns.len(), 1);
        viewer_inbox.try_recv().unwrap();
        online.reconcile(1, false).unwrap();
        assert!(online.players[&1].pending_despawns.is_empty());
        let frame = viewer_inbox.try_recv().unwrap();
        assert_eq!(
            u16::from_le_bytes([frame[2], frame[3]]),
            tera_protocol::opcode::S_DESPAWN_USER
        );
    }
}
