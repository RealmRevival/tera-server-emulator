// SPDX-License-Identifier: AGPL-3.0-only
//! Combat stats, vitals, progression and the class resource.

use super::*;
use crate::{
    game::immunity::Immunity,
    skill_effects::{Contact, RunningEffect},
    stat_sheet::LinkedStat,
};
use std::sync::atomic::Ordering;
use tera_assets::effects::AbnormalityEffectType;

/// What passivity `id` draws from the stats of its holder, if it is linked to one.
fn drawn(id: i32, sheet: &StatSheet) -> Option<f64> {
    let (source, ratio) = tera_assets::passivity_stat_link(id)?;
    Some(sheet.get(Stat::from_effect(source)?) * ratio)
}

/// `Status` of a player at peace and of a rider in `S_USER_STATUS` and `S_PLAYER_STAT_UPDATE`;
/// 1 is a fight.
pub(crate) const USER_AT_PEACE: u32 = 0;
/// At a campfire.
const USER_RESTING: u32 = 2;
pub(crate) const USER_FLYING: u32 = 3;

impl Visit {
    /// Skill speed: the attack-speed stat's share of the class base, plus the percentages of
    /// abnormalities limited to `categories` (added, as the stat engine adds percentages).
    /// Passivities and buffs take their shares of the class base too.
    pub(crate) fn attack_speed_multiplier(&self, categories: &[i32]) -> f32 {
        if let Some(multiplier) = self.combat.gm_attack_speed {
            return multiplier;
        }
        let base = self.class_stat_sheet().get(Stat::AttackSpeed).max(1.0);
        let stat = self.stat_sheet().get(Stat::AttackSpeed);
        let multiplier =
            stat / base + f64::from(self.category_attack_speed_bonus(categories)) / 100.0;
        let skill = if categories.is_empty() {
            1.0
        } else {
            self.catalog
                .passive_skill_speed(&self.active_passivity_ids(), categories)
        };
        (multiplier * skill).max(0.25) as f32
    }

    /// How fast the skill plays that the character casts, which has `categories`.
    pub(crate) fn cast_speed(&self, categories: &[i32]) -> f32 {
        self.attack_speed_multiplier(categories) * self.infused_now().speed as f32
    }

    /// Multiplier on the damage the character takes while it plays `skill`.
    pub(crate) fn damage_while_casting(&self, skill: u32) -> f64 {
        let skill = self.catalog.combat.player_skill(self.template_id(), skill);
        skill.map_or(1.0, |skill| {
            let passivities = self.active_passivity_ids();
            let catalog = &self.catalog;
            catalog.passive_damage_while_casting(&passivities, &skill.categories)
        })
    }

    /// What passivities and the size of the character make of the reach of a skill with
    /// `categories`.
    pub(crate) fn skill_reach(&self, categories: &[i32]) -> tera_datacenter::SkillReach {
        let passivities = self.active_passivity_ids();
        let mut reach = self.catalog.passive_skill_reach(&passivities, categories);
        reach.scale *= self.body_scale();
        reach
    }

    /// What buffs and passivities add to the speed at which a skill with `categories` charges.
    /// Their shares add up, also with the attack speed.
    pub(crate) fn charge_speed_bonus(&self, categories: &[i32]) -> f32 {
        let running = self.active_abnormalities();
        let buffs: f64 = running
            .iter()
            .map(|&(id, _)| self.catalog.abnormality_charge_speed(id, categories) - 1.0)
            .sum();
        let passivities = self.active_passivity_ids();
        (buffs
            + self
                .catalog
                .passive_charge_speed(&passivities, categories, |condition, value| {
                    self.event_holds(condition, value)
                })
            - 1.0) as f32
    }

    /// Attack-speed bonus the stat update shows: the class base times the global multiplier.
    fn attack_speed_bonus(&self) -> i16 {
        let base = self.class_stat_sheet().get(Stat::AttackSpeed);
        let bonus = base * (f64::from(self.attack_speed_multiplier(&[])) - 1.0);
        bonus
            .round()
            .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
    }

    fn category_attack_speed_bonus(&self, categories: &[i32]) -> i16 {
        let now = tokio::time::Instant::now();
        self.abnormalities
            .active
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
            player.block = stance;
        }
        self.publish_block_stamina();
    }

    /// Tells a held block how much stamina it can spend: the session's pool less what blocked
    /// hits have cost since it was last booked.
    pub(crate) fn publish_block_stamina(&self) {
        let (current, max) = self.stamina();
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id)
            && let Some(stance) = player.block.as_mut()
        {
            stance.stamina = (current - player.block_toll.stamina).max(0);
            stance.max_stamina = max;
        }
    }

    /// Takes over what blocked hits have cost.
    pub(crate) fn take_block_toll(&self) -> crate::online::BlockToll {
        self.online
            .lock()
            .players
            .get_mut(&self.character().Id)
            .map(|player| std::mem::take(&mut player.block_toll))
            .unwrap_or_default()
    }

    /// Whether the block the player holds has stopped an attack, which opens its follow-ups.
    pub(crate) fn block_succeeded(&self) -> bool {
        self.online
            .lock()
            .players
            .get(&self.character().Id)
            .and_then(|player| player.block)
            .is_some_and(|stance| stance.succeeded)
    }

    /// Strength of the staggers and knockdowns the character's hits cause.
    pub(crate) fn reaction_strength(&self) -> f64 {
        let own = tera_assets::class_reactions(self.character().Class).strength;
        self.online
            .lock()
            .players
            .get(&self.character().Id)
            .map_or(own, |player| {
                player.incoming_stats.changed(Stat::Impact, own)
            })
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

    /// Stats after the unconditional passivities of learned passive skills, glyphs and equipped
    /// items, before abnormalities.
    pub(crate) fn base_stat_sheet(&self) -> StatSheet {
        let mut sheet = self.class_stat_sheet();
        let level = self.character().Level;
        let passives: Vec<_> = self
            .passivities(self.crest_passivities())
            .into_iter()
            .filter_map(|id| self.catalog.passive_stat_effect(id, level))
            .collect();
        sheet.apply_passives(&passives);
        sheet
    }

    /// Stats after the running abnormalities.
    pub(crate) fn stat_sheet(&self) -> StatSheet {
        let base = self.base_stat_sheet();
        let mut sheet = base;
        let effects: Vec<_> = self
            .running_abnormalities()
            .flat_map(|(id, _, stacks)| {
                let strength = self.abnormalities.strength(id);
                let effects = self.catalog.abnormality_stat_effects(id);
                effects
                    .iter()
                    .map(move |effect| (effect.strengthened(strength), stacks))
            })
            .collect();
        sheet.apply(
            &self.class_stat_sheet(),
            effects.iter().map(|(effect, stacks)| (effect, *stacks)),
        );
        sheet.apply_links(
            self.running_links()
                .into_iter()
                .map(|(_, link, stacks)| (link, stacks)),
        );
        // What passivities draw from another stat of the character.
        let before = sheet;
        for id in self.active_passivity_ids() {
            if let Some(drawn) = drawn(id, &before)
                && let Some(effect) = self
                    .catalog
                    .passive_stat_effect(id, self.character().Level)
                    .filter(|effect| effect.method == 2)
                && let Some(stat) = Stat::from_effect(effect.kind)
            {
                sheet.add(stat, drawn);
            }
        }
        sheet
    }

    /// What the running abnormalities draw from their casters, each with its end and stacks, in
    /// the order they began.
    fn running_links(&self) -> Vec<(tokio::time::Instant, LinkedStat, u32)> {
        let running: Vec<_> = self.running_abnormalities().collect();
        self.abnormalities
            .links
            .iter()
            .filter_map(|(id, link)| {
                let &(_, until, stacks) = running.iter().find(|(held, ..)| *held == id)?;
                Some((until, link, stacks))
            })
            .collect()
    }

    /// Running abnormalities with their end and stacks, in ID order.
    pub(crate) fn running_abnormalities(
        &self,
    ) -> impl Iterator<Item = (u32, tokio::time::Instant, u32)> + use<> {
        let now = tokio::time::Instant::now();
        let mut running: Vec<_> = self
            .abnormalities
            .active
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .map(|(&id, &until)| {
                let stacks = self.abnormalities.levels.get(&id).copied().unwrap_or(1);
                (id, until, stacks)
            })
            .collect();
        running.sort_unstable_by_key(|&(id, ..)| id);
        running.into_iter()
    }

    /// What the running abnormalities do to the character's skills and hits.
    pub(crate) fn skill_effects(&self) -> Vec<RunningEffect> {
        self.running_abnormalities()
            .flat_map(|(id, _, stacks)| crate::skill_effects::running(&self.catalog, id, stacks))
            .collect()
    }

    /// Multiplier of healing from periodic effects and potions.
    pub(crate) fn healing_received(&self) -> f64 {
        crate::skill_effects::healing_received(&self.skill_effects(), Contact::HEALING)
    }

    /// Share added to the heals of skills with `categories` (passivity 165).
    pub(crate) fn healing_bonus(&self, categories: &[i32]) -> f64 {
        self.catalog
            .passive_skill_heal_scale(&self.active_passivity_ids(), categories)
            - 1.0
    }

    /// Multiplier of the heal power for skills with `categories` (passivity 169).
    pub(crate) fn heal_power_scale(&self, categories: &[i32]) -> f64 {
        self.catalog
            .passive_heal_power_scale(&self.active_passivity_ids(), categories)
    }

    /// Multiplier of the MP that skills with `categories` give (passivity 166).
    pub(crate) fn given_mp_scale(&self, categories: &[i32]) -> f64 {
        self.catalog
            .passive_skill_mp_scale(&self.active_passivity_ids(), categories)
    }

    /// What the running abnormalities protect the character from.
    pub(crate) fn immunity(&self) -> Immunity {
        Immunity::of(
            &self.catalog,
            self.running_abnormalities().map(|(id, ..)| id),
        )
    }

    /// The MP a skill with `categories` costs under the newest MP cost abnormality.
    pub(crate) fn abnormality_mp_cost(&self, categories: &[i32], cost: i32) -> i32 {
        self.abnormalities
            .mp_cost
            .and_then(|newest| {
                self.running_abnormalities()
                    .find(|&(id, ..)| id == newest)
                    .map(|(id, _, stacks)| (id, stacks))
            })
            .into_iter()
            .flat_map(|(id, stacks)| crate::skill_effects::running(&self.catalog, id, stacks))
            .fold(cost, |cost, running| running.mp_cost(categories, cost))
    }

    /// Whether abnormality `id` changes anything the stat update shows or other actors' hits
    /// read.
    pub(crate) fn abnormality_changes_stats(&self, id: u32) -> bool {
        let effect = self.catalog.abnormality_stats(id);
        effect.attack_speed_bonus != 0
            || !self.catalog.abnormality_stat_effects(id).is_empty()
            || !self.catalog.abnormality_skill_effects(id).is_empty()
            || self.catalog.abnormality_immunity(id) != 0
            || self.catalog.abnormality_block_scale(id).is_some()
            || [
                AbnormalityEffectType::Unnoticed,
                AbnormalityEffectType::LastStand,
                AbnormalityEffectType::PostponedDeath,
            ]
            .into_iter()
            .any(|effect| self.catalog.abnormality_has_effect(id, effect))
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
    pub(super) fn sync_max_vitals(&self) {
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
        self.abnormalities.active.iter().any(|(&id, &deadline)| {
            deadline > now && self.catalog.abnormality_blocks_skill(id, categories)
        })
    }

    /// Cooldown multiplier of the running abnormalities for a skill with `categories`.
    pub(crate) fn abnormality_cooldown_scale(&self, categories: &[i32]) -> f64 {
        let now = tokio::time::Instant::now();
        self.abnormalities
            .active
            .iter()
            .filter(|(_, deadline)| **deadline > now)
            .map(|(&id, _)| self.catalog.abnormality_cooldown_scale(id, categories))
            .product()
    }

    /// The glyphs of the character as the store has them.
    pub(crate) fn glyphs(&self) -> &tera_database::Crests {
        &self.stat_inputs.crests
    }

    /// Its active glyphs, as far as it knows them and has the points.
    fn active_crests(&self) -> Vec<&tera_datacenter::Crest> {
        let character = self.character();
        let glyphs = self.glyphs();
        let owner = tera_datacenter::CrestOwner {
            character_class: character.Class,
            level: character.Level.max(1),
            learned: &glyphs.learned,
            extra_points: glyphs.extra_points,
        };
        self.catalog.fitting_crests(&owner, &glyphs.active)
    }

    /// The passivities of its active glyphs.
    pub(crate) fn crest_passivities(&self) -> Vec<i32> {
        let crests = self.active_crests();
        crests.iter().map(|crest| crest.passivity_id).collect()
    }

    /// The glyph `id` is on.
    pub(crate) fn has_crest(&self, id: i32) -> bool {
        self.active_crests().iter().any(|crest| crest.id == id)
    }

    /// What the character's passivities make of the costs of a skill with `categories`.
    pub(crate) fn skill_costs(&self, categories: &[i32]) -> tera_datacenter::SkillCosts {
        self.catalog
            .passive_skill_costs(&self.active_passivity_ids(), categories)
    }

    pub(crate) async fn refresh_stat_inputs(&mut self) -> io::Result<()> {
        let owner = self.character().Id;
        let catalog = self.catalog.clone();
        let before = self.stat_inputs.item_level;
        self.stat_inputs = with_database(self.db.clone(), move |store| {
            Inputs::load(store, &catalog, owner)
        })
        .await?;
        self.quest.conditions_changed |= self.stat_inputs.item_level != before;
        self.sync_max_vitals();
        self.sync_combat_stats();
        self.sync_regeneration();
        self.look_at_waiting_again()
    }

    pub(super) fn sync_combat_stats(&self) {
        let stats = self.incoming_stats();
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.incoming_stats = stats;
        }
    }

    /// Passivities of granted and learned passive skills, `crests`, worn gear with its crystals, and the GM,
    /// in this order: of those of one kind only the first counts.
    pub(super) fn passivities(&self, crests: Vec<i32>) -> Vec<i32> {
        let learned = self.passive_skills().into_iter();
        self.catalog.first_of_each_kind(
            learned
                .filter_map(|id| i32::try_from(id).ok())
                .chain(crests)
                .chain(self.stat_inputs.passives.iter().copied())
                .chain(self.stat_inputs.polishing_passives.iter().copied())
                .chain(self.ep_passives().iter().copied())
                .chain(self.stat_inputs.guild_passives.iter().copied())
                .chain(self.card_passives().iter().copied())
                .chain(self.combat.gm_passivities.iter().copied()),
        )
    }

    /// All active passivity IDs: learned passive skills, usable crests and equipped items, less
    /// those whose stance or buff the character does not carry.
    pub(crate) fn active_passivity_ids(&self) -> Vec<i32> {
        self.passivities(self.crest_passivities())
            .into_iter()
            .filter(|&id| self.passivity_awake(id))
            .collect()
    }

    /// The character carries the stance or buff passivity `id` needs, if any.
    fn passivity_awake(&self, id: i32) -> bool {
        self.catalog
            .passivity_needs(id)
            .is_none_or(|needed| self.abnormalities.active.contains_key(&needed))
    }

    /// Whether the guild of the character has a bank.
    pub(crate) fn has_guild_bank(&self) -> bool {
        self.stat_inputs.guild_bank_tabs > 0
    }

    /// Whether something about the guild waits for the session.
    pub(crate) fn guild_news(&self) -> bool {
        self.guild_exp || self.perks_changed.load(Ordering::Acquire)
    }

    pub(crate) fn take_guild_exp(&mut self) -> bool {
        std::mem::take(&mut self.guild_exp)
    }

    pub(crate) fn take_perk_change(&self) -> bool {
        self.perks_changed.swap(false, Ordering::AcqRel)
    }

    /// Enhancement points and the perks bought with them.
    pub(crate) fn ep(&self) -> &tera_database::EpState {
        &self.stat_inputs.ep
    }

    /// Shows what the store has, after a change that leaves the perks as they are.
    pub(crate) fn set_ep(&mut self, ep: tera_database::EpState) {
        self.stat_inputs.ep = ep;
    }

    /// Whether a perk that works now brings passivity `id`, as the client names it.
    pub(crate) fn ep_grants(&self, id: i32) -> bool {
        let mut own = self.ep_passives().iter();
        own.any(|&own| self.catalog.authored_passivity(own) == Some(id))
    }

    /// Passivities of the perks. They rest while the character is below the level that opens them.
    pub(crate) fn ep_passives(&self) -> &[i32] {
        if self.character().Level < crate::handlers::ep::from_level() {
            return &[];
        }
        &self.stat_inputs.ep_passives
    }

    /// [`RuntimeCatalog::passive_share`] of the character.
    pub(crate) fn passive_share(&self, kind: tera_assets::effects::PassivityEffectType) -> f64 {
        let held = self.active_passivity_ids();
        self.catalog.passive_share(&held, kind)
    }

    /// The cards of its account and the presets of the character.
    pub(crate) fn cards(&self) -> &tera_database::CardState {
        &self.stat_inputs.cards
    }

    /// Passivities of the cards in the preset in use and of the chosen sets.
    pub(crate) fn card_passives(&self) -> &[i32] {
        &self.stat_inputs.card_passives
    }

    /// Skill polishing experience, levels and options.
    pub(crate) fn polishing(&self) -> &tera_database::PolishingState {
        &self.stat_inputs.polishing
    }

    /// Passivities of the reached polishing levels and the active options.
    pub(crate) fn polishing_passives(&self) -> &[i32] {
        &self.stat_inputs.polishing_passives
    }

    /// The skills that the active polishing options put in place of learned ones, whether or not
    /// the character carries the buff some of them need.
    pub(crate) fn unlocked_skills(&self) -> impl Iterator<Item = u32> + '_ {
        self.stat_inputs
            .polishing_passives
            .iter()
            .filter_map(|&id| self.catalog.replacement_skill(id))
    }

    /// Whether the active polishing options let the character use `skill`: a skill that replaces
    /// another one needs its option, the replaced one gives way to it, and an option may forbid
    /// other skills.
    pub(crate) fn polishing_allows(&self, skill: u32, categories: &[i32]) -> bool {
        let passives = &self.stat_inputs.polishing_passives;
        let replacing = self.catalog.replacement_passivities(skill);
        let unlocked = replacing.is_empty()
            || replacing
                .iter()
                .any(|id| passives.contains(id) && self.passivity_awake(*id));
        let replaced = passives
            .iter()
            .any(|&id| self.catalog.passivity_replaces(id, skill) && self.passivity_awake(id));
        unlocked && !replaced && !self.catalog.passive_skill_ban(passives, categories)
    }

    /// Whether `skill` is on cooldown.
    pub(crate) fn skill_cooling(&self, skill: u32) -> bool {
        let info = self
            .catalog
            .combat
            .skill_cooldown(self.template_id(), skill);
        self.combat
            .cooling(info.map_or(skill, |info| info.skill_id))
    }

    /// What passivities make of the strikes that answer an attacker after a perfect block
    /// (type 252, method 1).
    pub(crate) fn strike_back_share(&self) -> f64 {
        let ids = self.active_passivity_ids();
        let shares: Vec<_> = self.catalog.passive_strike_back(&ids).collect();
        if shares.is_empty() {
            return 1.0;
        }
        let sheet = self.stat_sheet();
        let more = |(id, share): (i32, f64)| share - 1.0 + drawn(id, &sheet).unwrap_or_default();
        1.0 + shares.into_iter().map(more).sum::<f64>()
    }

    /// Passivities of passive skills, equipped items and usable crests that scale damage under
    /// a condition.
    pub(crate) fn conditional_passives(&self) -> Vec<tera_datacenter::ConditionalPassive> {
        let ids = self.active_passivity_ids();
        let linked = ids
            .iter()
            .any(|&id| tera_assets::passivity_stat_link(id).is_some());
        let sheet = linked.then(|| self.stat_sheet());
        ids.into_iter()
            .filter_map(|id| {
                let mut passive = self.catalog.conditional_passive(id)?;
                let drawn = sheet.as_ref().and_then(|sheet| drawn(id, sheet));
                passive.value += drawn.unwrap_or_default() as f32;
                Some(passive)
            })
            .collect()
    }

    /// The stats a hit of a skill with `categories` strikes with: some passivities add piercing
    /// and ignored resistance to it by another stat (1007 to 1010 with condition 25).
    pub(crate) fn strike_sheet(&self, categories: &[i32]) -> StatSheet {
        let sheet = self.stat_sheet();
        let mut strike = sheet;
        for id in self.active_passivity_ids() {
            if let Some(drawn) = drawn(id, &sheet)
                && let Some((kind, value)) = self.catalog.passive_strike_stat(id, categories)
                && let Some(stat) = Stat::from_effect(kind)
            {
                strike.add(stat, (value + drawn).max(0.0));
            }
        }
        strike
    }

    /// Until when abnormalities with `effect` run.
    fn running_until(&self, effect: AbnormalityEffectType) -> Vec<tokio::time::Instant> {
        let mut running: Vec<_> = self.running_abnormalities().collect();
        running.retain(|&(id, ..)| self.catalog.abnormality_has_effect(id, effect));
        running.into_iter().map(|(_, until, _)| until).collect()
    }

    pub(super) fn incoming_stats(&self) -> IncomingStats {
        let passivities = self.active_passivity_ids();
        let base = self.base_stat_sheet();
        IncomingStats {
            rescues: self
                .catalog
                .passive_rescues(&passivities)
                .into_iter()
                .map(|(passivity, abnormality)| crate::stats::Rescue {
                    from: self.combat.rested_at(passivity),
                    passivity,
                    abnormality,
                })
                .collect(),
            unnoticed: self.running_until(AbnormalityEffectType::Unnoticed),
            postponed: self.running_until(AbnormalityEffectType::PostponedDeath),
            last_stands: self.running_until(AbnormalityEffectType::LastStand),
            guards: passivities
                .iter()
                .filter_map(|&id| self.catalog.conditional_passive(id))
                .filter(|passive| matches!(passive.kind, 102 | 103 | 105 | 111 | 113 | 116 | 117))
                .collect(),
            received: self
                .catalog
                .received_abnormalities(&passivities, 3)
                .collect(),
            answers: self
                .catalog
                .passive_answers(&passivities, &crate::game::passive_triggers::WHEN_HIT),
            reflections: self.catalog.passive_reflections(&passivities),
            protectors: self.protectors(),
            healing_share: self.catalog.passive_healing_received(&passivities) - 1.0,
            skill_resistance: self.catalog.passive_skill_resistance(&passivities) - 1.0,
            block_damage_reduction: self.catalog.passive_block_damage_reduction(&passivities),
            block_scales: self
                .abnormalities
                .active
                .iter()
                .filter_map(|(&id, &until)| {
                    let (scale, categories) = self.catalog.abnormality_block_scale(id)?;
                    let stacks = self.abnormalities.levels.get(&id).copied().unwrap_or(1);
                    Some(crate::stats::BlockScale {
                        until,
                        share: (f64::from(scale) - 1.0) * f64::from(stacks),
                        categories: categories.to_vec(),
                    })
                })
                .collect(),
            gear_defense: self.stat_inputs.gear.defense,
            own: self.class_stat_sheet(),
            base,
            effects: self
                .running_abnormalities()
                .flat_map(|(id, until, stacks)| {
                    let strength = self.abnormalities.strength(id);
                    self.catalog
                        .abnormality_stat_effects(id)
                        .iter()
                        .map(move |effect| (until, effect.strengthened(strength), stacks))
                })
                .collect(),
            links: self.running_links(),
            skill_effects: self
                .running_abnormalities()
                .flat_map(|(id, until, stacks)| {
                    crate::skill_effects::running(&self.catalog, id, stacks)
                        .map(move |running| (until, running))
                })
                .collect(),
            immunities: self
                .running_abnormalities()
                .filter(|&(id, ..)| self.catalog.abnormality_immunity(id) != 0)
                .map(|(id, until, _)| (until, Immunity::of(&self.catalog, [id])))
                .collect(),
        }
    }

    /// Run speed above the class base: the run-speed
    /// stat plus the combat bonus in combat or the peace bonus out of it. In the saddle only the
    /// speed of the mount counts.
    pub(crate) fn run_speed_bonus(&self) -> i32 {
        let base = self.class_stat_sheet().get(Stat::RunSpeed);
        let sheet = self.stat_sheet();
        let status = if self.combat.in_combat() {
            Stat::CombatSpeed
        } else {
            Stat::PeaceSpeed
        };
        let mut speed = sheet.get(Stat::RunSpeed) + sheet.get(status) - base;
        if let Some(mount) = self.mount_speed() {
            // What slows or holds the rider holds its mount, too.
            let share = (sheet.get(Stat::RunSpeed) / base.max(1.0)).clamp(0.0, 1.0);
            speed = f64::from(mount) * share - base;
        }
        if let Some(multiplier) = self.combat.gm_run_speed {
            speed = (base + speed) * f64::from(multiplier) - base;
        }
        speed.round() as i32
    }

    /// What the player does, as `S_USER_STATUS` and every stat update tell its client.
    pub(super) fn user_status(&self) -> u32 {
        if self.flight.is_some() {
            USER_FLYING
        } else if !self.combat.in_combat() && self.campfire() != 0 {
            USER_RESTING
        } else {
            u32::from(self.combat.in_combat())
        }
    }

    pub fn build_stat_update(&self) -> S_PLAYER_STAT_UPDATE {
        let vitals = self.vitals();
        let level = self.character().Level.max(1);
        let base = self.class_stat_sheet();
        let post_passives = self.base_stat_sheet();
        let sheet = self.stat_sheet();
        let whole = |sheet: &StatSheet, stat| sheet.whole(stat) as i32;
        let bonus = |stat| whole(&sheet, stat) - whole(&base, stat);
        let abn_bonus = |stat| whole(&sheet, stat) - whole(&post_passives, stat);
        let gear = self.stat_inputs.gear;
        // Attack and defence at the class's own Power and Endurance, and what bonuses to those
        // two add.
        let attack = |gear_attack| {
            let [own, all] = [&base, &sheet]
                .map(|sheet| crate::damage::player_attack(gear_attack, sheet.get(Stat::Power)));
            (own as i32, (all - own) as i32)
        };
        let (attack_min, attack_min_bonus) = attack(gear.min_atk);
        let (attack_max, attack_max_bonus) = attack(gear.max_atk);
        let [own_defence, defence] = [&base, &sheet].map(|sheet| {
            crate::damage::player_defence(gear.defense, sheet.get(Stat::Endurance)) as f32
        });
        let character = self.character();
        let speed = self.run_speed_bonus();
        let now = tokio::time::Instant::now();
        let edge = self.combat.edge().count(now);
        let elements = self.combat.elements().gauge();
        let (base_walk_speed, base_run_speed) =
            crate::stat_sheet::class_base_speeds(character.Class);
        S_PLAYER_STAT_UPDATE {
            Hp: vitals.hp,
            Mp: vitals.mp,
            MaxHp: vitals.max_hp,
            MaxMp: vitals.max_mp,
            Power: whole(&base, Stat::Power),
            Endurance: whole(&base, Stat::Endurance),
            CritRate: base.get(Stat::CritFactor) as f32,
            CritResist: base.get(Stat::CritResist) as f32,
            CritPower: base.get(Stat::CritPower) as f32,
            CritPowerPhysical: base.get(Stat::PhysicalCritPower) as f32,
            CritPowerMagical: base.get(Stat::MagicalCritPower) as f32,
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
            CritPowerBonus: (sheet.get(Stat::CritPower) - base.get(Stat::CritPower)) as f32,
            ResistWeakening: base.get(Stat::WeakeningResist) as f32,
            ResistPeriodic: base.get(Stat::PeriodicResist) as f32,
            ResistStun: base.get(Stat::StunResist) as f32,
            ResistWeakeningBonus: (sheet.get(Stat::WeakeningResist)
                - base.get(Stat::WeakeningResist)) as f32,
            ResistPeriodicBonus: (sheet.get(Stat::PeriodicResist) - base.get(Stat::PeriodicResist))
                as f32,
            ResistStunBonus: (sheet.get(Stat::StunResist) - base.get(Stat::StunResist)) as f32,
            CritPowerPhysicalBonus: (sheet.get(Stat::PhysicalCritPower)
                - base.get(Stat::PhysicalCritPower)) as f32,
            CritPowerMagicalBonus: (sheet.get(Stat::MagicalCritPower)
                - base.get(Stat::MagicalCritPower)) as f32,
            // HpBonus and MpBonus carry only abnormality changes
            // above the post-equipment/post-passive maximum, so permanent gear raises MaxHp/MaxMp
            // directly instead of splitting into `base + gear` on the HUD (#47).
            HpBonus: abn_bonus(Stat::MaxHp),
            MpBonus: abn_bonus(Stat::MaxMp),
            TotalAttack: attack_max,
            TotalDefense: own_defence as i32,
            AttackMin: attack_min,
            AttackMax: attack_max,
            AttackMinBonus: attack_min_bonus,
            AttackMaxBonus: attack_max_bonus,
            AttackPhysicalMin: whole(&base, Stat::PhysicalAttack),
            AttackPhysicalMax: whole(&base, Stat::PhysicalAttack),
            AttackMagicalMin: whole(&base, Stat::MagicalAttack),
            AttackMagicalMax: whole(&base, Stat::MagicalAttack),
            AttackPhysicalMinBonus: bonus(Stat::PhysicalAttack),
            AttackPhysicalMaxBonus: bonus(Stat::PhysicalAttack),
            AttackMagicalMinBonus: bonus(Stat::MagicalAttack),
            AttackMagicalMaxBonus: bonus(Stat::MagicalAttack),
            Defense: own_defence as i32,
            DefenseBonus: (defence - own_defence) as i32,
            DefensePhysical: whole(&base, Stat::PhysicalDefence),
            DefenseMagical: whole(&base, Stat::MagicalDefence),
            DefensePhysicalBonus: bonus(Stat::PhysicalDefence),
            DefenseMagicalBonus: bonus(Stat::MagicalDefence),
            DefenseReductionPhysical: whole(&base, Stat::PhysicalIgnoreDefence),
            DefenseReductionMagical: whole(&base, Stat::MagicalIgnoreDefence),
            DefenseReductionPhysicalBonus: bonus(Stat::PhysicalIgnoreDefence),
            DefenseReductionMagicalBonus: bonus(Stat::MagicalIgnoreDefence),
            PiercingPhysical: base.get(Stat::PhysicalPiercing) as f32,
            PiercingMagical: base.get(Stat::MagicalPiercing) as f32,
            PiercingPhysicalBonus: (sheet.get(Stat::PhysicalPiercing)
                - base.get(Stat::PhysicalPiercing)) as f32,
            PiercingMagicalBonus: (sheet.get(Stat::MagicalPiercing)
                - base.get(Stat::MagicalPiercing)) as f32,
            HealValue: sheet.get(Stat::HealPower) as f32,
            RunSpeedBonus: speed.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            AttackSpeedBonus: self.attack_speed_bonus(),
            Level: level as u16,
            // The client takes its state from here too: at peace in every update, it would leave
            // the fight that `S_USER_STATUS` has just announced.
            Status: self.user_status() as u16,
            TrueLevel: level,
            Alive: vitals.hp > 0,
            Condition: 120,
            ConditionMax: 120,
            Edge: edge as i32,
            EdgePercentage: edge as f32 / crate::combat::edge_max() as f32,
            EdgeTimeRemaining: self.combat.edge().remaining(now).as_millis() as i32,
            // Only Warriors build Edge.
            EdgeMin: if character.Class == 0 {
                crate::combat::edge_min() as i32
            } else {
                0
            },
            FireEdge: elements[0],
            IceEdge: elements[1],
            LightningEdge: elements[2],
            Stamina: self.stamina().0,
            StaminaMax: self.stamina().1,
            ItemLevel: self.stat_inputs.item_level,
            ItemLevelInventory: self.stat_inputs.item_level,
            AdventureCoins: self.purse.coins.amount as u32,
            AdventureCoinsMax: self.purse.coins.most as u32,
            AffectedByCampfire: self.campfire(),
            ..Default::default()
        }
    }

    pub fn initial_vitals_packets(&self) -> io::Result<Vec<Vec<u8>>> {
        let vitals = self.vitals();
        let now = S_SERVER_TIME {
            Time: self.clock.now(),
        };
        Ok(vec![
            now.encode()?,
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
        let (max_hp, max_mp) = self.max_vitals();
        Vitals::within(c.Hp, c.Mp, max_hp, max_mp)
    }

    /// Sets HP and MP to values derived from [`Self::vitals`] just before. After an `await`,
    /// use [`Self::change_vitals`]: other actors change the live values at any time.
    pub fn apply_vitals(&mut self, vitals: Vitals) -> io::Result<Vec<Vec<u8>>> {
        let previous = self.vitals();
        let mut vitals = vitals;
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            Self::hold_back(player, &mut vitals);
            Self::write_vitals(player, &vitals);
        }
        if vitals.hp > 0 {
            self.death_settled = false;
            self.fell = false;
        }
        self.publish_vitals(previous, vitals)
    }

    /// Whether the character has died and nothing has followed from this death yet. Asking
    /// settles it.
    pub(crate) fn settle_death(&mut self) -> bool {
        if !self.entered() {
            return false;
        }
        let dead = self.vitals().hp <= 0;
        let settled = std::mem::replace(&mut self.death_settled, dead);
        dead && !settled
    }

    /// Whether [`Self::settle_death`] has something to do.
    pub(crate) fn death_pending(&self) -> bool {
        self.entered() && !self.death_settled && self.vitals().hp <= 0
    }

    /// Changes the live HP and MP of the entered character in one step, so no hit in between is
    /// lost. `None` when the character is dead: nothing changes then.
    pub(crate) fn change_vitals(
        &mut self,
        change: impl FnOnce(&mut Vitals),
    ) -> io::Result<Option<Vec<Vec<u8>>>> {
        let (previous, vitals) = {
            let mut online = self.online.lock();
            let Some(player) = online
                .players
                .get_mut(&self.character().Id)
                .filter(|player| player.hp > 0)
            else {
                return Ok(None);
            };
            let previous = Vitals {
                hp: player.hp,
                max_hp: player.max_hp,
                mp: player.mp,
                max_mp: player.max_mp,
            };
            let mut vitals = previous;
            change(&mut vitals);
            Self::hold_back(player, &mut vitals);
            Self::write_vitals(player, &vitals);
            (previous, vitals)
        };
        self.publish_vitals(previous, vitals).map(Some)
    }

    /// Whether an abnormality keeps the character from regaining HP, and MP (202).
    pub(super) fn recovery_blocked(&self) -> (bool, bool) {
        let online = self.online.lock();
        let player = online.players.get(&self.character().Id);
        player.map_or((false, false), |player| {
            player.incoming_stats.recovery_blocked()
        })
    }

    /// Takes back what a living player gained although an abnormality blocks its recovery.
    fn hold_back(player: &Player, vitals: &mut Vitals) {
        let (no_hp, no_mp) = player.incoming_stats.recovery_blocked();
        if player.hp > 0 && no_hp {
            vitals.hp = vitals.hp.min(player.hp);
        }
        if player.hp > 0 && no_mp {
            vitals.mp = vitals.mp.min(player.mp);
        }
    }

    fn write_vitals(player: &mut Player, vitals: &Vitals) {
        if player.hp > 0 {
            player
                .mana
                .record_gain(player.class, player.mp, vitals.mp, player.max_mp);
        }
        player.hp = vitals.hp;
        player.mp = vitals.mp;
        if player.hp > 0 {
            player.resurrection = None;
            player.getting_up = false;
        }
    }

    /// Tells the client, its viewers and the party about changed HP and MP.
    fn publish_vitals(&mut self, previous: Vitals, vitals: Vitals) -> io::Result<Vec<Vec<u8>>> {
        let id = self.character().Id;
        let game_id = self.game_id();
        self.state.character.Hp = vitals.hp;
        self.state.character.Mp = vitals.mp;
        let mut frames = Vec::new();
        {
            let online = self.online.lock();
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
        if previous.mp > 0 && vitals.mp == 0 && vitals.hp > 0 {
            frames.extend(self.cancel_abnormalities(CancelCondition::MpEmpty)?);
        }
        Ok(frames)
    }

    /// The active skills the character has learned, at their current ranks.
    pub(crate) fn learned_skills(&self) -> &[u32] {
        let known = self.startable.as_ref();
        known.map_or(&[], |known| known.learned.as_slice())
    }

    /// Whether `skill` stands on its own: learned, put in place of a learned one, or not among the
    /// skills of the client.
    pub(crate) fn is_button(&self, catalog: &RuntimeCatalog, skill: u32) -> bool {
        let known = self.startable.as_ref();
        known.is_none_or(|known| known.skills.is_none())
            || self.learned_skills().contains(&skill)
            || self.unlocked_skills().any(|id| id == skill)
            || catalog
                .combat
                .player_skill(self.template_id(), skill)
                .is_none()
    }

    /// Passive skills the character was granted or learned, at their current ranks.
    pub(crate) fn passive_skills(&self) -> Vec<u64> {
        let character = self.character();
        self.catalog.passive_skills(
            character.Class,
            character.Level.max(1),
            self.template_id(),
            (character.Race, character.Gender),
            &self.stat_inputs.learned,
        )
    }

    /// Takes over the skills the character has `learned` now. When they are others than before,
    /// their passive effects change the stats.
    pub(crate) fn update_learned(&mut self, learned: Vec<u64>) -> io::Result<Vec<Vec<u8>>> {
        if self.stat_inputs.learned == learned {
            return Ok(Vec::new());
        }
        let before = self.passive_skills();
        self.stat_inputs.learned = learned;
        if self.passive_skills() == before {
            return Ok(Vec::new());
        }
        self.sync_regeneration();
        self.refresh_stats()
    }

    /// Class resource pool at the current level (`combat/resources/stamina.tsv`).
    pub fn class_resource(&self) -> Option<tera_assets::ClassResource> {
        let c = self.character();
        let mut pool = tera_assets::class_resource(c.Class, c.Level)?;
        pool.max += self
            .catalog
            .passive_max_stamina(&self.active_passivity_ids());
        Some(pool)
    }

    /// Current and maximum class resource.
    pub fn stamina(&self) -> (i32, i32) {
        self.combat.stamina(self.class_resource())
    }

    /// What active abnormalities multiply the class resource's recovery or decay by: skills that
    /// land stop the decay of built-up resources for a while.
    pub(crate) fn stamina_recovery_scale(&self) -> f64 {
        let effect = tera_assets::effects::AbnormalityEffectType::StaminaRecovery.id() as u32;
        self.active_abnormalities()
            .iter()
            .flat_map(|&(id, _)| self.catalog.abnormality_tooltip_values(id))
            .filter(|value| value.effect_type == effect)
            .fold(1.0, |_, value| f64::from(value.value))
    }

    /// Applies a signed `delta` to the character's class resource and returns the update frame.
    pub(crate) fn change_stamina(&mut self, delta: i32) -> io::Result<Option<Vec<u8>>> {
        let pool = self.class_resource();
        self.combat.change_stamina(pool, delta)
    }
}
