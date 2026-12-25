// SPDX-License-Identifier: AGPL-3.0-only
//! Level and experience changes, and the skills a new level grants.

use super::*;

impl Visit {
    pub fn apply_progression(
        &mut self,
        progression: tera_database::CharacterProgression,
        gained_exp: i64,
    ) -> io::Result<Vec<Vec<u8>>> {
        self.apply_progression_from(progression, gained_exp, 0)
    }

    pub fn apply_progression_from(
        &mut self,
        progression: tera_database::CharacterProgression,
        gained_exp: i64,
        monster_game_id: u64,
    ) -> io::Result<Vec<Vec<u8>>> {
        let previous_level = self.state.character.Level;
        let perks = self.ep_passives().to_vec();
        self.state.character.Level = progression.level;
        self.state.character.Hp = progression.hp;
        self.state.character.Mp = progression.mp;
        self.state.exp = progression.exp;
        self.sync_max_vitals();
        let vitals = self.vitals();
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.level = progression.level;
            player.hp = vitals.hp;
            player.mp = vitals.mp;
            player.max_hp = vitals.max_hp;
            player.max_mp = vitals.max_mp;
            std::sync::Arc::make_mut(&mut player.avatar).Level = progression.level;
        }
        self.look_at_waiting_again()?;
        self.rested.most = tera_assets::rest_rule(progression.level).most;
        let level = progression.level.clamp(1, tera_assets::max_level());
        // Below the level of the perks they rest.
        let mut frames = self.end_what_perks_brought(&perks)?;
        // Send `S_USER_LEVELUP` before `S_PLAYER_CHANGE_EXP`:
        // the client resets the XP bar on level-up, so sending the new level's XP afterwards
        // preserves the overflow progress.
        if progression.level > previous_level {
            self.quest.conditions_changed = true;
            let reached = previous_level + 1..=progression.level;
            let mut rewards = tera_assets::guild_member_levels().iter();
            self.guild_exp |= rewards.any(|reward| reached.contains(&reward.level));
            // The store has filled the coins together with the level.
            let rules = crate::handlers::coins::rules(&self.catalog, progression.level);
            if self.purse.coins.amount < rules.most {
                let coins = tera_database::Coins {
                    amount: rules.most,
                    most: rules.most,
                    grows_in: None,
                };
                frames.push(crate::handlers::coins::changed(self, coins)?);
            }
            let levelup = S_USER_LEVELUP {
                GameId: self.game_id(),
                Level: progression.level,
            }
            .encode()?;
            frames.push(levelup.clone());
            let online = self.online.lock();
            if let Some(player) = online.players.get(&self.character().Id) {
                for peer in online
                    .players
                    .values()
                    .filter(|peer| peer.id != player.id && peer.displayed.contains(&player.id))
                {
                    let _ = peer.mailbox.try_send(levelup.clone());
                }
            }
            drop(online);
            // A new level fills HP and MP up to what the stats of that level and the gear give;
            // the saved progression knows only the numbers of the class. The dead stay dead.
            let filled = self.change_vitals(|vitals| {
                vitals.hp = vitals.max_hp;
                vitals.mp = vitals.max_mp;
            })?;
            frames.push(self.build_stat_update().encode()?);
            frames.extend(filled.unwrap_or_default());
            let catalog = self.catalog.clone();
            let glyphs = crate::handlers::glyphs::leveled(&catalog, self, previous_level)?;
            frames.extend(glyphs);
        }
        frames.push(
            S_PLAYER_CHANGE_EXP {
                GainedTotalExp: gained_exp,
                TotalExp: tera_assets::cumulative_exp(level, progression.exp),
                LevelExp: progression.exp,
                NextLevelExp: tera_assets::exp_to_next(level).unwrap_or(0),
                MonsterGameId: monster_game_id & 0x7fff_ffff_ffff_ffff,
                UsedRestBonusXp: std::mem::take(&mut self.rest_used),
                RestBonusXp: self.rested.points,
                MaxRestBonusXp: self.rested.most,
                XpBonusPercent: if self.rested.points > 0 { 1.0 } else { 0.0 },
                ..Default::default()
            }
            .encode()?,
        );
        if progression.level > previous_level {
            frames.extend(self.granted_skill_results(previous_level, progression.level)?);
        }
        Ok(frames)
    }

    /// One successful `S_SKILL_LEARN_RESULT` per active skill rank the new level grants.
    /// The client puts `NewSkill` on the hotbar
    /// itself: it replaces `OldSkill` (the previous rank) where that sits, or takes the skill's
    /// default column or a free slot. `S_SKILL_LIST` alone never touches the hotbar.
    fn granted_skill_results(&self, previous: i32, level: i32) -> io::Result<Vec<Vec<u8>>> {
        let character = &self.state.character;
        let ranks = |level| {
            tera_datacenter::current_ranks(self.catalog.granted_skills(
                character.Class,
                level,
                self.template_id(),
                character.Race,
                character.Gender,
            ))
            .into_iter()
            .filter_map(|(id, active)| active.then_some(id))
            .collect::<Vec<_>>()
        };
        let before: HashMap<_, _> = ranks(previous)
            .into_iter()
            .map(|id| (tera_datacenter::skill_rank_key(id), id))
            .collect();
        ranks(level)
            .into_iter()
            .filter(|id| before.get(&tera_datacenter::skill_rank_key(*id)) != Some(id))
            .filter_map(|id| {
                let old = before
                    .get(&tera_datacenter::skill_rank_key(id))
                    .copied()
                    .unwrap_or(0);
                Some((u32::try_from(id).ok()?, u32::try_from(old).ok()?))
            })
            .map(|(new, old)| {
                S_SKILL_LEARN_RESULT {
                    Success: true,
                    OldSkill: old,
                    NewSkill: new,
                    ..Default::default()
                }
                .encode()
            })
            .collect()
    }
}
