// SPDX-License-Identifier: AGPL-3.0-only
//! Combat stats, vitals, progression and the class resource.

use super::*;

impl Visit {
    /// Skill speed: the attack-speed stat's share of the class base, plus the percentages of
    /// abnormalities limited to `categories` (added, as the stat engine adds percentages).
    pub(crate) fn attack_speed_multiplier(&self, categories: &[i32]) -> f32 {
        let base = self.base_stat_sheet().get(Stat::AttackSpeed).max(1.0);
        let stat = self.stat_sheet().get(Stat::AttackSpeed);
        let multiplier =
            stat / base + f64::from(self.category_attack_speed_bonus(categories)) / 100.0;
        multiplier.max(0.25) as f32
    }

    /// Attack-speed bonus the stat update shows: the class base times the global multiplier.
    fn attack_speed_bonus(&self) -> i16 {
        let base = self.base_stat_sheet().get(Stat::AttackSpeed);
        let bonus = base * (f64::from(self.attack_speed_multiplier(&[])) - 1.0);
        bonus
            .round()
            .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
    }

    fn category_attack_speed_bonus(&self, categories: &[i32]) -> i16 {
        let now = tokio::time::Instant::now();
        self.abnormalities
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .fold(0_i32, |bonus, (&id, _)| {
                bonus.saturating_add(self.catalog.attack_speed_for(id, categories))
            })
            .clamp(-75, i32::from(i16::MAX)) as i16
    }

    pub(crate) fn set_skill_hit_invincibility(
        &self,
        window: Option<crate::online::SkillHitWindow>,
    ) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.skill_hit_invincibility = window;
        }
    }

    pub(crate) fn set_block_stance(&self, stance: Option<crate::online::BlockStance>) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.block.stance = stance;
        }
    }

    /// Whether the player's last block allows a follow-up skill; `spend` uses it up.
    pub(crate) fn block_follow_up(&self, spend: bool) -> bool {
        self.online
            .lock()
            .players
            .get_mut(&self.character().Id)
            .is_some_and(|player| player.block.follow_up(std::time::Instant::now(), spend))
    }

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
        let level = progression.level.clamp(1, tera_assets::max_level());
        let mut frames = Vec::with_capacity(3);
        // Send `S_USER_LEVELUP` before `S_PLAYER_CHANGE_EXP` (matching the historical server):
        // the client resets the XP bar on level-up, so sending the new level's XP afterwards
        // preserves the overflow progress.
        if progression.level > previous_level {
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
            frames.push(self.build_stat_update().encode()?);
        }
        frames.push(
            S_PLAYER_CHANGE_EXP {
                GainedTotalExp: gained_exp,
                TotalExp: tera_assets::cumulative_exp(level, progression.exp),
                LevelExp: progression.exp,
                NextLevelExp: tera_assets::exp_to_next(level).unwrap_or(0),
                MonsterGameId: monster_game_id & 0x7fff_ffff_ffff_ffff,
                ..Default::default()
            }
            .encode()?,
        );
        if progression.level > previous_level {
            frames.extend(self.granted_skill_results(previous_level, progression.level)?);
        }
        Ok(frames)
    }

    /// One successful `S_SKILL_LEARN_RESULT` per active skill rank the new level grants, as the
    /// historical server sends for each learned skill. The client puts `NewSkill` on the hotbar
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

    pub(crate) fn combat_stats(&self) -> CombatStats {
        let base = self.class_stat_sheet();
        let sheet = self.stat_sheet();
        let bonus = |stat| (sheet.get(stat) - base.get(stat)).round() as i32;
        CombatStats {
            gear: self.stat_inputs.gear,
            power_bonus: bonus(Stat::Power),
        }
    }

    /// The character's own stats: class, level and equipment, before passivities.
    pub(crate) fn class_stat_sheet(&self) -> StatSheet {
        let character = self.character();
        crate::stat_sheet::player_base(
            character.Class,
            character.Level.max(1),
            &self.stat_inputs.gear,
        )
    }

    /// Stats after the unconditional passivities of learned passive skills and equipped items,
    /// before abnormalities.
    pub(crate) fn base_stat_sheet(&self) -> StatSheet {
        let mut sheet = self.class_stat_sheet();
        let passives: Vec<_> = self
            .granted_passives()
            .into_iter()
            .filter_map(|id| i32::try_from(id).ok())
            .chain(self.stat_inputs.passives.iter().copied())
            .filter_map(|id| self.catalog.passive_stat_effect(id))
            .collect();
        sheet.apply_passives(&passives);
        sheet
    }

    /// Stats after the running abnormalities, in the historical order.
    pub(crate) fn stat_sheet(&self) -> StatSheet {
        let now = tokio::time::Instant::now();
        let mut sheet = self.base_stat_sheet();
        sheet.apply(
            self.abnormalities
                .iter()
                .filter(|(_, deadline)| **deadline > now)
                .flat_map(|(&id, _)| self.catalog.abnormality_stat_effects(id))
                .map(|effect| (effect, 1)),
        );
        sheet
    }

    /// Whether abnormality `id` changes anything the stat update shows.
    pub(crate) fn abnormality_changes_stats(&self, id: u32) -> bool {
        let effect = self.catalog.abnormality_stats(id);
        effect.attack_speed_bonus != 0
            || effect.speed_bonus != 0
            || effect.combat_speed_bonus != 0
            || !self.catalog.abnormality_stat_effects(id).is_empty()
    }

    /// Republishes stats after abnormalities changed: maximum HP and MP follow the stat sheet
    /// (current values never exceed the new maximum), and other actors' hits see the change.
    pub(crate) fn refresh_stats(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.sync_max_vitals();
        self.sync_combat_stats();
        Ok(vec![self.build_stat_update().encode()?])
    }

    /// Maximum HP and MP from the stat sheet.
    pub(crate) fn max_vitals(&self) -> (i64, i32) {
        let sheet = self.stat_sheet();
        (
            sheet.whole(Stat::MaxHp).max(1),
            i32::try_from(sheet.whole(Stat::MaxMp).max(0)).unwrap_or(i32::MAX),
        )
    }

    /// Moves the live maxima to the stat sheet; current values never exceed them.
    fn sync_max_vitals(&self) {
        let (max_hp, max_mp) = self.max_vitals();
        if self.entered()
            && let Some(player) = self.online.lock().players.get_mut(&self.character().Id)
        {
            player.max_hp = max_hp;
            player.max_mp = max_mp;
            player.hp = player.hp.min(max_hp);
            player.mp = player.mp.min(max_mp);
        }
    }

    /// Whether a running abnormality forbids a skill with `categories` (silence, restraint).
    pub(crate) fn skill_blocked(&self, categories: &[i32]) -> bool {
        let now = tokio::time::Instant::now();
        self.abnormalities.iter().any(|(&id, &deadline)| {
            deadline > now && self.catalog.abnormality_blocks_skill(id, categories)
        })
    }

    /// Cooldown multiplier of the running abnormalities for a skill with `categories`.
    pub(crate) fn abnormality_cooldown_scale(&self, categories: &[i32]) -> f64 {
        let now = tokio::time::Instant::now();
        self.abnormalities
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .map(|(&id, _)| self.catalog.abnormality_cooldown_scale(id, categories))
            .product()
    }

    pub(crate) fn crest_skill_modifiers(&self, categories: &[i32]) -> (f64, i32) {
        self.catalog.crest_skill_modifiers(
            &self.stat_inputs.crests,
            self.character().Class,
            self.character().Level,
            categories,
        )
    }

    pub(crate) async fn refresh_stat_inputs(&mut self) -> io::Result<()> {
        let owner = self.character().Id;
        let catalog = self.catalog.clone();
        self.stat_inputs = with_database(self.db.clone(), move |store| {
            Inputs::load(store, &catalog, owner)
        })
        .await?;
        self.sync_max_vitals();
        self.sync_combat_stats();
        Ok(())
    }

    pub(super) fn sync_combat_stats(&self) {
        let stats = self.incoming_stats();
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.incoming_stats = stats;
        }
    }

    /// Passivities of passive skills, equipped items and usable crests that scale damage under
    /// a condition.
    pub(crate) fn conditional_passives(&self) -> Vec<tera_datacenter::ConditionalPassive> {
        let character = self.character();
        let crests = self.catalog.crest_passivities(
            &self.stat_inputs.crests,
            character.Class,
            character.Level.max(1),
        );
        self.granted_passives()
            .into_iter()
            .filter_map(|id| i32::try_from(id).ok())
            .chain(self.stat_inputs.passives.iter().copied())
            .chain(crests)
            .filter_map(|id| self.catalog.conditional_passive(id))
            .collect()
    }

    pub(super) fn incoming_stats(&self) -> IncomingStats {
        IncomingStats {
            guards: self
                .conditional_passives()
                .into_iter()
                .filter(|passive| passive.kind == 102)
                .collect(),
            gear_defense: self.stat_inputs.gear.defense,
            base: self.base_stat_sheet(),
            effects: self
                .abnormalities
                .iter()
                .flat_map(|(&id, &until)| {
                    self.catalog
                        .abnormality_stat_effects(id)
                        .iter()
                        .map(move |&effect| (until, effect))
                })
                .collect(),
        }
    }

    pub(crate) fn combat_speed_bonus(&self) -> i32 {
        if !self.combat.in_combat() {
            return 0;
        }
        let now = tokio::time::Instant::now();
        self.abnormalities
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .fold(0_i32, |speed, (&id, _)| {
                speed.saturating_add(self.catalog.abnormality_stats(id).combat_speed_bonus)
            })
    }

    pub fn build_stat_update(&self) -> S_PLAYER_STAT_UPDATE {
        let vitals = self.vitals();
        let level = self.character().Level.max(1);
        let base = self.class_stat_sheet();
        let sheet = self.stat_sheet();
        let class_stats = tera_assets::class_stats(self.character().Class);
        let whole = |sheet: &StatSheet, stat| sheet.whole(stat) as i32;
        let bonus = |stat| whole(&sheet, stat) - whole(&base, stat);
        let stats = self.combat_stats();
        let atk_min = (80 + level * 25).saturating_add(stats.gear.min_atk);
        let atk_max = (120 + level * 35)
            .saturating_add(stats.gear.max_atk)
            .max(atk_min);
        let def = (80 + level * 15).saturating_add(stats.gear.defense);
        let character = self.character();
        let passive_speed = self
            .catalog
            .granted_skills(
                character.Class,
                level,
                self.template_id(),
                character.Race,
                character.Gender,
            )
            .into_iter()
            .filter(|&(_, active)| !active)
            .fold(0_i32, |speed, (id, _)| {
                speed.saturating_add(self.catalog.passive_run_speed(id))
            });
        let now = tokio::time::Instant::now();
        let speed = self
            .abnormalities
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .fold(passive_speed, |speed, (&id, _)| {
                speed.saturating_add(self.catalog.abnormality_stats(id).speed_bonus)
            });
        let speed = speed
            .saturating_add(self.combat_speed_bonus())
            .saturating_add(if self.mount_id != 0 { 130 } else { 0 });
        let (base_walk_speed, base_run_speed) = class_base_speeds(character.Class);
        S_PLAYER_STAT_UPDATE {
            Hp: vitals.hp,
            Mp: vitals.mp,
            MaxHp: vitals.max_hp,
            MaxMp: vitals.max_mp,
            Power: whole(&base, Stat::Power),
            Endurance: whole(&base, Stat::Endurance),
            CritRate: base.get(Stat::CritFactor) as f32,
            CritResist: base.get(Stat::CritResist) as f32,
            CritPower: class_stats.critical_power as f32,
            CritPowerPhysical: class_stats.physical_critical_power as f32,
            CritPowerMagical: class_stats.magical_critical_power as f32,
            AttackSpeed: whole(&base, Stat::AttackSpeed) as i16,
            RunSpeed: base_run_speed,
            WalkSpeed: base_walk_speed,
            PowerBonus: bonus(Stat::Power),
            EnduranceBonus: bonus(Stat::Endurance),
            ImpactFactor: whole(&base, Stat::Impact),
            BalanceFactor: whole(&base, Stat::Balance),
            ImpactFactorBonus: bonus(Stat::Impact),
            BalanceFactorBonus: bonus(Stat::Balance),
            CritRateBonus: (sheet.get(Stat::CritFactor) - base.get(Stat::CritFactor)) as f32,
            CritResistBonus: (sheet.get(Stat::CritResist) - base.get(Stat::CritResist)) as f32,
            HpBonus: bonus(Stat::MaxHp),
            MpBonus: bonus(Stat::MaxMp),
            TotalAttack: atk_max,
            TotalDefense: def,
            AttackMin: atk_min,
            AttackMax: atk_max,
            AttackPhysicalMin: atk_min,
            AttackPhysicalMax: atk_max,
            AttackMagicalMin: atk_min,
            AttackMagicalMax: atk_max,
            Defense: def,
            DefensePhysical: def,
            DefenseMagical: def,
            RunSpeedBonus: speed.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            AttackSpeedBonus: self.attack_speed_bonus(),
            Level: level as u16,
            TrueLevel: level,
            Alive: vitals.hp > 0,
            Condition: 120,
            ConditionMax: 120,
            Stamina: self.stamina().0,
            StaminaMax: self.stamina().1,
            ItemLevel: self.stat_inputs.item_level,
            ItemLevelInventory: self.stat_inputs.item_level,
            // Nothing spends adventure coins yet, so they stay full at the GF maximum (1,400 on
            // a level 1 character in GF footage).
            AdventureCoins: ADVENTURE_COINS_MAX,
            AdventureCoinsMax: ADVENTURE_COINS_MAX,
            ..Default::default()
        }
    }

    pub fn initial_vitals_packets(&self) -> io::Result<Vec<Vec<u8>>> {
        let vitals = self.vitals();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        Ok(vec![
            frame(opcode::S_SERVER_TIME, &now.to_le_bytes())?,
            frame(opcode::S_GUARD_PK_POLICY, &[1])?,
            self.build_stat_update().encode()?,
            S_PLAYER_CHANGE_STAMINA {
                Current: self.stamina().0,
                Max: self.stamina().1,
                ..Default::default()
            }
            .encode()?,
            S_PLAYER_CHANGE_MP {
                Current: vitals.mp,
                Max: vitals.max_mp,
                Diff: 0,
                Type: 0,
                Target: self.game_id(),
                Source: self.game_id(),
            }
            .encode()?,
        ])
    }

    pub fn vitals(&self) -> Vitals {
        let c = self.character();
        if self.entered()
            && let Some(player) = self.online.lock().players.get(&c.Id)
        {
            return Vitals {
                hp: player.hp,
                max_hp: player.max_hp,
                mp: player.mp,
                max_mp: player.max_mp,
            };
        }
        Vitals::from_saved(c.Class, c.Level, c.Hp, c.Mp)
    }

    pub fn apply_vitals(&mut self, vitals: Vitals) -> io::Result<Vec<Vec<u8>>> {
        let previous = self.vitals();
        let id = self.character().Id;
        let game_id = self.game_id();
        self.state.character.Hp = vitals.hp;
        self.state.character.Mp = vitals.mp;
        let mut frames = Vec::new();
        {
            let mut online = self.online.lock();
            if let Some(player) = online.players.get_mut(&id) {
                player.hp = vitals.hp;
                if previous.hp > 0 {
                    player
                        .mana
                        .record_gain(player.class, player.mp, vitals.mp, player.max_mp);
                }
                player.mp = vitals.mp;
            }
            if vitals.hp != previous.hp {
                let frame = S_CREATURE_CHANGE_HP {
                    CurHp: vitals.hp,
                    MaxHp: vitals.max_hp,
                    Diff: vitals.hp - previous.hp,
                    Type: 1,
                    Target: game_id,
                    Source: game_id,
                    ..Default::default()
                }
                .encode()?;
                for peer in online
                    .players
                    .values()
                    .filter(|peer| peer.displayed.contains(&id))
                {
                    let _ = peer.mailbox.try_send(frame.clone());
                }
                frames.push(frame);
            }
        }
        self.parties.lock().update_vitals(id, &vitals)?;
        frames.push(
            S_PLAYER_CHANGE_MP {
                Current: vitals.mp,
                Max: vitals.max_mp,
                Diff: vitals.mp - previous.mp,
                Type: 1,
                Target: game_id,
                Source: game_id,
            }
            .encode()?,
        );
        Ok(frames)
    }

    /// Passive skills granted to the character at its current level.
    pub(crate) fn granted_passives(&self) -> Vec<u64> {
        let character = self.character();
        let level = character.Level.max(1);
        self.catalog
            .granted_skills(
                character.Class,
                level,
                self.template_id(),
                character.Race,
                character.Gender,
            )
            .into_iter()
            .filter_map(|(id, active)| (!active).then_some(id))
            .collect()
    }

    /// Class resource pool at the current level (`combat/stamina.tsv`).
    pub fn class_resource(&self) -> Option<tera_assets::ClassResource> {
        let c = self.character();
        tera_assets::class_resource(c.Class, c.Level)
    }

    /// Current and maximum class resource.
    pub fn stamina(&self) -> (i32, i32) {
        self.combat.stamina(self.class_resource())
    }
}

/// Authored base `(walk_speed, run_speed)` per class from `UserData`, before starting speed
/// passives (`RunSpeedBonus`). Attack speed comes from the class stats.
fn class_base_speeds(class: i32) -> (i16, i16) {
    match class {
        0 => (54, 120),  // Warrior (+50 passive = 170)
        1 => (54, 105),  // Lancer (+65 passive = 170)
        2 => (54, 110),  // Slayer (+60 passive = 170)
        3 => (54, 105),  // Berserker (+65 passive = 170)
        4 => (54, 110),  // Sorcerer (+60 passive = 170)
        5 => (54, 110),  // Archer (+60 passive = 170)
        6 => (54, 110),  // Priest (+60 passive = 170)
        7 => (54, 110),  // Mystic (+60 passive = 170)
        8 => (50, 110),  // Reaper (+50 passive = 160)
        9 => (56, 95),   // Gunner (+75 passive = 170)
        10 => (52, 110), // Brawler (+60 passive = 170)
        11 => (50, 130), // Ninja (+60 passive = 190)
        12 => (56, 110), // Valkyrie (+60 passive = 170)
        _ => (54, 110),
    }
}

const ADVENTURE_COINS_MAX: u32 = 1400;
