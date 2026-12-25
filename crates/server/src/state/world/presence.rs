// SPDX-License-Identifier: AGPL-3.0-only
//! What other players and the NPC simulation see of this player.

use super::*;
use crate::party::{CopyId, CopyKind};

/// A party member in the same world space.
pub struct Teammate {
    pub id: i32,
    pub alive: bool,
}

impl Visit {
    /// The number of the player's party.
    pub fn party_id(&self) -> Option<u64> {
        self.parties.lock().party_id(self.character().Id)
    }

    /// The player has killed a monster: its party kicks nobody for a moment.
    pub fn note_party_kill(&self) {
        let now = tokio::time::Instant::now();
        self.parties.lock().note_kill(self.character().Id, now);
    }

    /// Whether the player has attacked, or a monster has hurt it or its party, since `moment`.
    pub fn has_fought_since(&self, moment: tokio::time::Instant) -> bool {
        let hurt = self.take_pve_damaged_at(false);
        let last = self.combat.attacked_at.max(hurt);
        self.combat.in_combat() && last.is_some_and(|last| last >= moment)
    }

    /// Finish visible effects in the departing space before peers see the despawn.
    /// Snapshot the live pools under the same lock for both transfer and logout.
    pub(super) fn unpublish(&mut self) {
        self.leave_auras_behind();
        let endings = self.combat.leave_space();
        if !self.entered() {
            return;
        }
        let id = self.state.character.Id;
        let mut online = self.online.lock();
        if let Some(player) = online.players.get_mut(&id) {
            // Whoever travels out of a mission gets the points of its last blows.
            player.settle_mission_points();
            self.state.character.Hp = player.hp;
            self.state.character.Mp = player.mp;
            if !endings.is_empty() {
                let space = WorldSpace::for_player(&online, self.state.zone, id);
                for frame in endings {
                    broadcast_space_except(&online, space, id, &frame);
                }
            }
        }
        online.remove(id);
    }

    /// When this player revives on its own: 30 minutes after its death, `None` while it lives.
    pub fn revival_deadline(&mut self) -> Option<tokio::time::Instant> {
        self.revives_at = if self.vitals().hp > 0 {
            None
        } else {
            self.revives_at
                .or_else(|| Some(tokio::time::Instant::now() + crate::combat::revival_time()))
        };
        self.revives_at
    }

    /// The open resurrection offer, which the character answers now.
    pub(crate) fn take_resurrection(&mut self) -> Option<tera_assets::Resurrection> {
        let mut online = self.online.lock();
        let player = online.players.get_mut(&self.state.character.Id)?;
        player.resurrection.take()
    }

    /// Whether the dead character is about to get up, so that no offer reaches it any more.
    pub(crate) fn set_getting_up(&self, getting_up: bool) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.getting_up = getting_up;
        }
    }

    /// Tells the other members of the character's party.
    pub(crate) fn tell_party(&self, frame: &[u8]) {
        self.parties.lock().tell_others(self.character().Id, frame);
    }

    /// Tells the party that the character died and by whom. Returns the same for itself.
    pub(crate) fn tell_death(&self) -> io::Result<Vec<u8>> {
        let id = self.character().Id;
        let mut online = self.online.lock();
        let player = online.players.get_mut(&id);
        let killer = player.and_then(|player| player.killer.take());
        drop(online);
        let frame = S_USER_DEATH {
            Name: self.character().Name.clone(),
            Killer: killer.unwrap_or_default(),
            ..Default::default()
        }
        .encode()?;
        self.tell_party(&frame);
        Ok(frame)
    }

    /// Tells the other members of the character's party who are in the same world space.
    pub(crate) fn tell_party_here(&self, frame: &[u8]) {
        let mates = self.party_teammates_in_space();
        let online = self.online.lock();
        for mate in mates.iter().filter_map(|mate| online.players.get(&mate.id)) {
            let _ = mate.mailbox.try_send(frame.to_vec());
        }
    }

    /// The death window with the time that is left until the player revives on its own.
    pub(crate) fn death_window(&mut self) -> S_SHOW_DEAD_UI {
        let left = self
            .revival_deadline()
            .map_or(std::time::Duration::ZERO, |at| {
                // The countdown shows a started second in full.
                at.duration_since(tokio::time::Instant::now())
                    + std::time::Duration::from_millis(999)
            });
        crate::combat::death_window(self.location(), left)
    }

    pub fn sync_online_visible_npcs(&self) {
        if let Some(player) = self.online.lock().players.get_mut(&self.state.character.Id)
            && player.visible_npcs != self.visible_npcs
        {
            for id in self.visible_npcs.difference(&player.visible_npcs) {
                tracing::debug!(target: "npc", "Sent gid={id:#x} to character {}", player.id);
            }
            player.visible_npcs.clone_from(&self.visible_npcs);
        }
    }

    /// Tells other players' requests whether this player has a contract open.
    pub(crate) fn sync_engaged(&self) {
        if self.entered() {
            self.online
                .lock()
                .set_engaged(self.state.character.Id, self.contracts.any_open());
        }
    }

    pub fn revoke_hidden_npcs(&self) {
        if let Some(player) = self.online.lock().players.get_mut(&self.state.character.Id) {
            player
                .visible_npcs
                .retain(|id| self.visible_npcs.contains(id));
        }
    }

    pub fn world_space(&self) -> WorldSpace {
        WorldSpace::for_player(&self.online.lock(), self.state.zone, self.character().Id)
    }

    /// The map and place where the Guardian Legion mission it takes part in lets it get up: one
    /// of several at random.
    pub(crate) fn mission_revive(&self) -> Option<(i32, tera_datacenter::MissionPlace)> {
        let online = self.online.lock();
        let player = online.players.get(&self.character().Id)?;
        let seat = player.mission.as_ref()?;
        let last = seat.revive.len().checked_sub(1)?;
        let mut dice = crate::damage::SplitMix(getrandom::u64().unwrap_or_default());
        let place = seat.revive[crate::damage::Roll::between(&mut dice, 0, last as i32) as usize];
        Some((seat.place.0, place))
    }

    /// Whether the character is in the copy of a dungeon that belongs to its matched party.
    pub(crate) fn in_party_dungeon(&self) -> bool {
        self.world_space().is_for(CopyKind::Matched)
    }

    /// Whether the character stands in a battleground match.
    pub(crate) fn in_battleground(&self) -> bool {
        let online = self.online.lock();
        let player = online.players.get(&self.character().Id);
        player.is_some_and(|player| player.side.is_some())
    }

    /// Labels the character a deserter if it has left a battleground match too early, and takes
    /// what that costs off its rating.
    pub(crate) async fn label_deserter(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let id = self.character().Id;
        let deserted = self.online.lock().battlegrounds.take_deserter(id);
        let Some(deserted) = deserted else {
            return Ok(Vec::new());
        };
        let rating = tera_database::RatingChange {
            battleground: deserted.battleground,
            first: tera_assets::first_rating(),
            change: deserted.rating_change,
        };
        crate::persistence::with_database(self.db.clone(), move |store| {
            let changed = store.change_battleground_rating(id, rating);
            changed.map_err(io::Error::other)
        })
        .await?;
        let label = tera_assets::constant("deserter_abnormality") as u32;
        match self.catalog.abnormality_duration(label) {
            Some(duration_ms) => self.apply_abnormality(label, duration_ms),
            None => Ok(Vec::new()),
        }
    }

    /// Whether the character is in a copy of a dungeon that it would not come back into, because
    /// its party has changed.
    pub(crate) fn is_stranger_here(&self) -> bool {
        let (id, zone) = (self.character().Id, self.state.zone);
        let copy = self.world_space().copy();
        copy.is_some_and(|copy| self.parties.lock().is_stranger(id, zone, copy))
    }

    /// Whether the character is a GM in the dungeon of somebody else.
    pub(crate) fn is_guest_here(&self) -> bool {
        let (id, zone) = (self.character().Id, self.state.zone);
        self.parties.lock().is_guest(id, zone)
    }

    /// A quest that leads into `dungeons` has gone back.
    pub(crate) fn forget_visits(&self, dungeons: &[i32]) {
        let id = self.character().Id;
        self.parties.lock().forget_visits(id, dungeons);
    }

    /// The character has given up a quest that leads into `dungeons`.
    pub(crate) fn give_up_dungeons(&self, dungeons: &[i32]) {
        let id = self.character().Id;
        self.parties.lock().give_up(id, dungeons);
    }

    /// The copy of `dungeon` that the character would come into, if there is one, and whether it
    /// has been in it before.
    pub(crate) fn copy_in(&self, dungeon: i32) -> Option<(CopyId, bool)> {
        let id = self.character().Id;
        self.parties.lock().copy_of(id, dungeon)
    }

    /// See [`crate::party::Directory::run_key`].
    pub(crate) fn run_key(&self, dungeon: i32) -> u64 {
        let id = self.character().Id;
        self.parties.lock().run_key(id, dungeon)
    }

    /// Whether the character stands in a dungeon without a copy of it, as after a login when the
    /// copy it was in has ended.
    pub(crate) fn lacks_copy(&self) -> bool {
        let zone = self.state.zone;
        self.world_space().copy().is_none() && self.parties.lock().is_copied(zone)
    }

    /// Gives the character, whose world is not loaded yet, a copy of the dungeon it stands in.
    pub(crate) fn place_here(&self) -> io::Result<()> {
        let (id, zone) = (self.character().Id, self.state.zone);
        if let Some(copy) = self.parties.lock().moved(id, zone)? {
            self.online.lock().instances.insert(id, (zone, copy));
        }
        Ok(())
    }

    /// Lets the time of the parties and their dungeons go on until `now`. Returns the copies that
    /// have ended.
    #[cfg(test)]
    pub(crate) fn pass_time(&self, now: tokio::time::Instant) -> Vec<CopyId> {
        let mut parties = self.parties.lock();
        parties.end_runs(now).unwrap();
        parties.take_ended_copies(|_| false)
    }

    /// The character wants its dungeons to begin anew.
    pub(crate) fn reset_dungeons(&self) -> io::Result<Vec<Vec<u8>>> {
        self.parties.lock().ask_reset(self.character().Id)
    }

    /// The character has paid its run in the copy with this number.
    pub(crate) fn note_paid(&self, copy: u64, now: bool) {
        let player = self.character().Id;
        self.parties.lock().note_paid(player, copy, now);
    }

    /// See [`crate::party::Directory::welcome`].
    pub(crate) fn is_welcomed(&self, copy: u64) -> bool {
        self.parties.lock().welcome(self.character().Id, copy)
    }

    /// How many players are where the character is, itself among them, and whether one of them
    /// carries one of `marks`.
    pub(crate) fn company(&self, marks: &[u32]) -> (usize, bool) {
        let now = Instant::now();
        let online = self.online.lock();
        let space = WorldSpace::for_player(&online, self.state.zone, self.character().Id);
        let there = online.players.values();
        let there = there.filter(|one| WorldSpace::for_player(&online, one.zone, one.id) == space);
        there.fold((0, false), |(count, marked), one| {
            let runs = |id| one.abnormalities.get(id).is_some_and(|&until| until > now);
            (count + 1, marked || marks.iter().any(runs))
        })
    }

    /// The character has cleared its run in the copy with this number.
    pub(crate) fn note_cleared(&self, copy: u64) {
        let player = self.character().Id;
        self.parties.lock().note_cleared(player, copy);
    }

    /// Whether the dungeon `zone` has no place for the character; see
    /// [`crate::party::Directory::is_full_for`].
    pub(crate) fn finds_full(&self, zone: i32) -> bool {
        self.parties.lock().is_full_for(self.character().Id, zone)
    }

    /// Whether everybody comes into some copy of `zone`.
    pub(crate) fn is_copied(&self, zone: i32) -> bool {
        self.parties.lock().is_copied(zone)
    }

    /// The character has arrived in the dungeon it is in.
    pub(crate) fn note_run_entry(&self) {
        let id = self.character().Id;
        self.parties.lock().note_entry(id, self.state.zone);
    }

    /// What keeps a dropout from being matched for a while.
    pub(super) fn dropout_label(&self) -> Option<tera_database::SavedAbnormality> {
        let id = tera_assets::constant("dropout_abnormality") as u32;
        let remaining_ms = self.catalog.abnormality_duration(id)? as i64;
        Some(tera_database::SavedAbnormality {
            id,
            remaining_ms,
            stacks: 1,
        })
    }

    /// Takes the character off the wait for dungeons that its level or gear no longer fits.
    pub(super) fn look_at_waiting_again(&self) -> io::Result<()> {
        let (level, item_level) = (self.character().Level, self.stat_inputs.item_level);
        let dungeons = &self.catalog.dungeon_matching;
        let may = |content: crate::party::Content| {
            let dungeon = dungeons.dungeon(content.dungeon);
            dungeon.is_some_and(|dungeon| dungeon.fits(level, item_level))
        };
        self.parties.lock().look_again(self.character().Id, may)
    }

    /// Takes the character's place in its party again, if it has kept one.
    pub(crate) fn rejoin_party(&mut self) -> io::Result<()> {
        let me = self
            .online
            .lock()
            .players
            .get(&self.character().Id)
            .cloned();
        if let Some(me) = me {
            // It has joined before: no achievement counts it again.
            self.party_size = self.parties.lock().rejoin(me)?;
        }
        Ok(())
    }

    /// Labels the character a dropout if it has left a matched party too early.
    pub(crate) fn label_dropout(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let id = self.character().Id;
        if !self.parties.lock().take_dropout(id) {
            return Ok(Vec::new());
        }
        match self.dropout_label() {
            Some(label) => self.apply_abnormality(label.id, label.remaining_ms as u64),
            None => Ok(Vec::new()),
        }
    }

    /// Tells the character's matched party that the dungeon it is in is cleared.
    pub(crate) fn cleared_run(&self) -> io::Result<()> {
        let id = self.character().Id;
        self.parties.lock().cleared(id, self.state.zone)
    }

    /// The members of the party whom its buffs reach, the character included: in a raid its
    /// group. Empty without a party.
    pub(crate) fn squad(&self) -> HashSet<i32> {
        // The team of a duel between groups can be larger than a group of a raid.
        if let Some(team) = self.online.lock().duel_team(self.character().Id) {
            return team.into_iter().collect();
        }
        let parties = self.parties.lock();
        let members = parties.squad(self.character().Id);
        members.map(|member| member.id).collect()
    }

    /// Why the character does not come into the dungeon `zone` with its raid.
    pub(crate) fn raid_refusal(&self, zone: i32) -> Option<&'static str> {
        tera_assets::dungeon_place(zone)?;
        let size = self.parties.lock().raid_size(self.character().Id)?;
        match tera_assets::raid_dungeon(zone) {
            None => Some("SMT_CANT_ENTER_DUNGEON_UNIONPARTY"),
            Some(most) => (size > most).then_some("SMT_ENTER_FAILED_REASON_UNIONPARTY_MEMBER_OVER"),
        }
    }

    /// Shows the party of player `id` its changed HP and MP.
    pub(crate) fn show_party_vitals(&self, id: i32, vitals: &Vitals) -> io::Result<()> {
        self.parties.lock().update_vitals(id, vitals)
    }

    /// The other party members in the same world space, dead or alive.
    pub fn party_teammates_in_space(&self) -> Vec<Teammate> {
        let me = self.character().Id;
        let space = self.world_space();
        let member_ids: Vec<i32> = self
            .parties
            .lock()
            .members(me)
            .iter()
            .map(|member| member.id)
            .filter(|&id| id != me)
            .collect();
        if member_ids.is_empty() {
            return Vec::new();
        }
        let online = self.online.lock();
        member_ids
            .into_iter()
            .filter_map(|id| online.players.get(&id))
            .filter(|player| space.contains_player(player))
            .map(|player| Teammate {
                id: player.id,
                alive: player.hp > 0,
            })
            .collect()
    }

    /// Sends this player's position to their party (rate-limited by the party directory).
    pub fn update_party_position(&self) -> io::Result<()> {
        let (zone, xyz) = self.location();
        self.parties
            .lock()
            .update_position(self.character().Id, zone, xyz)
    }

    /// Who may pick up the drops of this player's kill: the party members in the same world
    /// space, with the looting rule that shares them.
    pub fn drop_owners(&self) -> crate::party::DropOwners {
        let me = self.character().Id;
        let space = self.world_space();
        let present: Vec<i32> = {
            let online = self.online.lock();
            online
                .players
                .within(space)
                .map(|player| player.id)
                .collect()
        };
        self.parties.lock().drop_owners(me, &present)
    }

    /// Whether the living player with `target` game ID shares this player's world space.
    pub fn sees_player(&self, target: u64) -> bool {
        let online = self.online.lock();
        let space = WorldSpace::for_player(&online, self.state.zone, self.character().Id);
        online.players.values().any(|player| {
            game_id(player.id) == target && player.hp > 0 && space.contains_player(player)
        })
    }

    /// Sends `frame` to the visible player `target` (a game ID) in the same space.
    pub fn send_to_player(&self, target: u64, frame: Vec<u8>) {
        let online = self.online.lock();
        let space = WorldSpace::for_player(&online, self.state.zone, self.character().Id);
        if let Some(player) = online
            .players
            .values()
            .find(|player| game_id(player.id) == target && space.contains_player(player))
        {
            let _ = player.mailbox.try_send(frame);
        }
    }

    /// The character is called `name` from now on, for whoever meets it too.
    pub(crate) fn rename(&mut self, name: String) {
        let me = self.character().Id;
        if let Some(player) = self.online.lock().players.get_mut(&me) {
            player.name.clone_from(&name);
            Arc::make_mut(&mut player.avatar).Name.clone_from(&name);
        }
        self.parties.lock().rename(me, &name);
        self.state.character.Name = name;
    }

    /// The costume piece `item` in `slot` sits like this from now on, for whoever meets the
    /// character too. Returns what shows it.
    pub(crate) fn fit(&mut self, slot: u32, item: u32, fit: StyleTransform) -> io::Result<Vec<u8>> {
        if let Some(index) = [14, 15, 18].iter().position(|&known| known == slot) {
            self.fittings[index] = fit.clone();
        }
        let me = self.character().Id;
        if let Some(player) = self.online.lock().players.get_mut(&me) {
            let avatar = Arc::make_mut(&mut player.avatar);
            avatar.StyleHeadTransform = self.fittings[0].clone();
            avatar.StyleFaceTransform = self.fittings[1].clone();
            avatar.StyleBackTransform = self.fittings[2].clone();
            avatar.UsedStyleHeadTransform = self.fittings[0] != StyleTransform::default();
        }
        S_ITEM_TRANSFORM_DATA {
            GameId: self.game_id(),
            Item: item as i32,
            Fit: fit,
            Fitted: true,
        }
        .encode()
    }

    /// Shows the player its own fitted pieces, which `S_LOGIN` does not tell.
    pub(crate) fn show_fittings(&self) -> io::Result<Vec<Vec<u8>>> {
        let styles = self.character().Styles;
        let pieces = styles
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&item| i32::from_le_bytes(item));
        let fitted = pieces
            .zip(&self.fittings)
            .filter(|&(item, fit)| item > 0 && *fit != StyleTransform::default());
        fitted
            .map(|(item, fit)| {
                S_ITEM_TRANSFORM_DATA {
                    GameId: self.game_id(),
                    Item: item,
                    Fit: fit.clone(),
                    Fitted: true,
                }
                .encode()
            })
            .collect()
    }

    /// The character has another face from now on, for whoever meets it too.
    pub(crate) fn set_face(&mut self, appearance: [u8; 8], details: Option<Vec<u8>>) {
        let character = &mut self.state.character;
        character.Appearance = appearance;
        if let Some(details) = details {
            character.Details = details;
        }
        if let Some(player) = self.online.lock().players.get_mut(&character.Id) {
            let avatar = Arc::make_mut(&mut player.avatar);
            avatar.Appearance = appearance;
            avatar.Details.clone_from(&character.Details);
        }
    }

    /// Sends `frame` to everybody who sees this player.
    pub(crate) fn tell_viewers(&self, frame: &[u8]) {
        let me = self.character().Id;
        let online = self.online.lock();
        let viewers = online.players.values();
        for viewer in viewers.filter(|viewer| viewer.displayed.contains(&me)) {
            let _ = viewer.mailbox.try_send(frame.to_vec());
        }
    }

    pub fn broadcast_space_except(&self, frame: &[u8]) {
        let online = self.online.lock();
        let space = WorldSpace::for_player(&online, self.state.zone, self.character().Id);
        broadcast_space_except(&online, space, self.character().Id, frame);
    }

    /// Sends `frame` to the other players in `space`, wherever this one is by now.
    pub fn broadcast_in(&self, space: WorldSpace, frame: &[u8]) {
        broadcast_space_except(&self.online.lock(), space, self.character().Id, frame);
    }

    pub fn broadcast_npc_viewers(&self, npc_id: u64, frame: &[u8]) {
        let online = self.online.lock();
        let owner = self.character().Id;
        let space = WorldSpace::for_player(&online, self.state.zone, owner);
        broadcast_npc_viewers(&online, space, npc_id, Some(owner), frame);
    }

    pub fn notify_work_peers(&self, event: impl Fn(&Player) -> Option<WorkEvent>) {
        let online = self.online.lock();
        let Some(player) = online.players.get(&self.character().Id) else {
            return;
        };
        for peer in online.players.values() {
            if peer.id != player.id
                && online.same_space(peer, player)
                && let Some(message) = event(peer)
            {
                let _ = peer.work_mailbox.try_send(message);
            }
        }
    }

    pub fn share_quest(&self, quest_id: i32) -> io::Result<Vec<String>> {
        self.parties
            .lock()
            .offer_quest(&self.online.lock(), self.character().Id, quest_id)
    }

    /// Lets the looting rule of the party the drop fell to decide who receives it.
    pub fn pick_up(&self, drop: crate::npcs::LootDrop) -> io::Result<crate::party::Pickup> {
        self.parties.lock().pick_up(
            &self.online.lock(),
            &self.catalog.items,
            self.character().Id,
            drop,
        )
    }

    /// Shows the space of `drop` that this player took it and that it is gone. Returns the
    /// frames for the player, who may have travelled on before a roll ended.
    pub(crate) fn show_pickup(&self, drop: &crate::npcs::LootDrop) -> io::Result<Vec<Vec<u8>>> {
        let me = self.character().Id;
        let mut frames = vec![
            S_LOOT_DROPITEM {
                DropId: drop.game_id,
                LooterId: self.game_id(),
                OwnerId: drop.owner_game_id,
                Success: true,
            }
            .encode()?,
            S_DESPAWN_DROPITEM {
                GameId: drop.game_id,
            }
            .encode()?,
        ];
        let online = self.online.lock();
        for frame in &frames {
            broadcast_space_except(&online, drop.space, me, frame);
        }
        if drop.space != WorldSpace::for_player(&online, self.state.zone, me) {
            frames.clear();
        }
        Ok(frames)
    }

    /// Shows the party whether this player is in combat.
    pub(crate) fn publish_combat(&self, in_combat: bool) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.in_combat = in_combat;
        }
    }

    pub fn take_quest_share(&self) -> Option<(i32, i32)> {
        self.parties
            .lock()
            .take_quest_share(&self.online.lock(), self.character().Id)
    }

    /// Names of the other members of this player's party.
    pub fn party_member_names(&self) -> Vec<String> {
        let me = self.character().Id;
        self.parties
            .lock()
            .members(me)
            .iter()
            .filter(|member| member.id != me)
            .map(|member| member.name.clone())
            .collect()
    }

    /// Sends `event` to the online player called `name`; `false` when nobody has that name.
    pub fn send_to_player_named(&self, name: &str, event: crate::online::WorkEvent) -> bool {
        let online = self.online.lock();
        online
            .players
            .values()
            .find(|player| player.name.eq_ignore_ascii_case(name))
            .is_some_and(|player| player.work_mailbox.try_send(event).is_ok())
    }

    /// Names, zones and levels of every online player.
    pub fn online_roster(&self) -> Vec<(String, i32, i32)> {
        self.online
            .lock()
            .players
            .values()
            .map(|player| (player.name.clone(), player.zone, player.level))
            .collect()
    }

    /// Queues `frame` for every online player except this one.
    pub fn broadcast_all_except(&self, frame: &[u8]) {
        let online = self.online.lock();
        for player in online
            .players
            .values()
            .filter(|player| player.id != self.character().Id)
        {
            let _ = player.mailbox.try_send(frame.to_vec());
        }
    }

    /// Shows what the character wears to everybody, also to those it meets on the next map.
    pub fn publish_equipment(&mut self, appearance: S_USER_EXTERNAL_CHANGE) -> io::Result<Vec<u8>> {
        let look = &appearance;
        let character = &mut self.state.character;
        let put = |bytes: &mut [u8], index: usize, value: u32| {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        };
        for (index, item, dye) in [
            (0, look.Weapon, look.WeaponDye),
            (3, look.Body, look.BodyDye),
            (4, look.Hand, look.HandDye),
            (5, look.Feet, look.FeetDye),
            (9, look.Underwear, look.UnderwearDye),
        ] {
            put(&mut character.Equipment, index, item);
            put(&mut character.Dyes, index, dye);
        }
        put(&mut character.Equipment, 10, look.Head);
        put(&mut character.Equipment, 11, look.Face);
        for (index, dye) in [
            (10, look.StyleBackDye),
            (11, look.StyleHeadDye),
            (12, look.StyleFaceDye),
        ] {
            put(&mut character.Dyes, index, dye);
        }
        for (index, style) in [
            look.StyleHead,
            look.StyleFace,
            look.StyleBack,
            look.StyleWeapon,
            look.StyleBody,
            look.StyleFootprint,
        ]
        .into_iter()
        .enumerate()
        {
            put(&mut character.Styles, index, style);
        }
        character.CostumeDye = look.StyleBodyDye;
        self.fittings = [
            look.StyleHeadTransform.clone(),
            look.StyleFaceTransform.clone(),
            look.StyleBackTransform.clone(),
        ];
        character.WeaponEnchant = look.WeaponEnchant;
        self.online
            .lock()
            .equipment(self.character().Id, appearance)
    }
}
