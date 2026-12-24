// SPDX-License-Identifier: AGPL-3.0-only

use std::io;

use tera_database::{CardState, Container, EpState, Item, PolishingState, Store};
use tera_datacenter::{EquipmentCombatStats, RuntimeCatalog, WornItem};

use crate::{
    game::immunity::Immunity,
    skill_effects::{self, Contact, RunningEffect},
    stat_sheet::{LinkedStat, Stat, StatSheet},
};

pub(crate) struct Inputs {
    pub gear: EquipmentCombatStats,
    pub item_level: f32,
    pub crests: tera_database::Crests,
    /// The skills the character learned.
    pub learned: Vec<u64>,
    /// Passivities of the crystals, the equipped items, their enchant effects and equipment
    /// sets.
    pub passives: Vec<i32>,
    /// Skill polishing experience, levels and options.
    pub polishing: PolishingState,
    /// Passivities of the reached levels and the active options.
    pub polishing_passives: Vec<i32>,
    pub ep: EpState,
    /// Passivities of the perks on the page in use.
    pub ep_passives: Vec<i32>,
    /// Passivities of the skills its guild learned.
    pub guild_passives: Vec<i32>,
    /// The tabs of its bank.
    pub guild_bank_tabs: u32,
    pub cards: CardState,
    /// Passivities of the cards in the preset in use and of the chosen sets.
    pub card_passives: Vec<i32>,
}

impl Inputs {
    pub fn load(store: &Store, catalog: &RuntimeCatalog, owner: i32) -> io::Result<Self> {
        let mut equipment = store
            .items(owner, Container::Equipment)
            .map_err(io::Error::other)?;
        // Items that were put into a wrong slot by an older version do nothing there.
        equipment.retain(|item| catalog.items.belongs_in(item.template, item.position.slot));
        let worn: Vec<_> = equipment.iter().map(worn_item).collect();
        let polishing = store.skill_polishing(owner).map_err(io::Error::other)?;
        let active = polishing.owned.iter().filter(|owned| owned.active);
        let polishing_passives = active
            .filter_map(|owned| {
                let polishing = catalog.skill_polishing(owned.polishing)?;
                polishing.effect(owned.effect)
            })
            .flat_map(|effect| effect.passivities.iter().copied())
            .collect();
        let ep = store.ep(owner).map_err(io::Error::other)?;
        let guild = store.guild_of(owner).map_err(io::Error::other)?;
        let perks = guild.map_or(Ok(Vec::new()), |guild| store.guild_perks(guild));
        let perks = perks.map_err(io::Error::other)?;
        let guild_passives = catalog
            .guild_rules
            .current_perks(&perks)
            .filter(|perk| !perk.active)
            .map(|perk| perk.id)
            .collect();
        let cards = store.cards(owner).map_err(io::Error::other)?;
        Ok(Self {
            guild_passives,
            guild_bank_tabs: catalog.guild_effect(tera_datacenter::GuildEffect::BankTabs, &perks),
            card_passives: catalog
                .cards
                .passivities(&cards.copies, cards.worn(), &cards.sets),
            cards,
            polishing,
            polishing_passives,
            ep_passives: catalog.ep().passivities(ep.perks()),
            ep,
            gear: catalog.gear_stats(&worn),
            item_level: item_level(catalog, &equipment),
            crests: store.crests(owner).map_err(io::Error::other)?,
            learned: store.learned_skills(owner).map_err(io::Error::other)?,
            passives: catalog.gear_passivities(&worn),
        })
    }
}

/// What the state of an item adds to its effects.
fn worn_item(item: &Item) -> WornItem {
    WornItem {
        template: item.template,
        enchant: item.enchant,
        crystals: item.state.crystals.iter().map(|one| one.item).collect(),
        options: item
            .state
            .options
            .get(item.state.traits.active_set as usize)
            .cloned()
            .unwrap_or_default(),
        merged: item.state.merged.clone(),
        etching: item.state.etching.map_or_else(Vec::new, |etching| {
            tera_assets::etching_passivities(etching.item).to_vec()
        }),
    }
}

/// Slot revision weights from `EquipmentItemLevelData.xml` (`totalCoefficient = 6.75`).
fn slot_item_level_weight(slot: u32) -> f32 {
    match slot {
        1 => 1.85,                // EQUIP_WEAPON
        3 => 1.40,                // EQUIP_ARMOR_BODY
        4 | 5 => 1.25,            // EQUIP_ARMOR_ARM, EQUIP_ARMOR_LEG
        6..=10 | 19 | 20 => 0.20, // EQUIP_ACCESSORY (earrings, rings, necklace, belt, brooch)
        11 => 0.10,               // EQUIP_UNDERWEAR
        _ => 0.0,
    }
}

pub(crate) fn item_level(catalog: &RuntimeCatalog, equipped: &[Item]) -> f32 {
    let worn = equipped
        .iter()
        .map(|item| (item.position.slot, item.template, item.enchant));
    if let Some(level) = weighted_item_level(catalog, worn) {
        level
    } else if equipped.is_empty() {
        0.0
    } else {
        100.0
            + equipped
                .iter()
                .map(|item| 15.0 + item.enchant as f32 * 5.0)
                .sum::<f32>()
    }
}

/// The item level of `worn` gear (slot, item, enchant); `None` when nothing in it has one.
fn weighted_item_level(
    catalog: &RuntimeCatalog,
    worn: impl Iterator<Item = (u32, u32, u32)>,
) -> Option<f32> {
    const TOTAL_COEFFICIENT: f32 = 6.75;
    let levels = worn.filter_map(|(slot, item, enchant)| {
        let weight = slot_item_level_weight(slot);
        let level = tera_assets::equipment_item_level(item, enchant as i32).or_else(|| {
            let level = catalog.items.item_level(item)?;
            Some(level as f32 + enchant as f32 * 2.0)
        });
        (weight != 0.0).then_some(level? * weight)
    });
    let weighted = levels.reduce(|all, level| all + level)?;
    Some(weighted / TOTAL_COEFFICIENT)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct CombatStats {
    pub gear: EquipmentCombatStats,
    pub power_bonus: i32,
}

impl CombatStats {
    pub fn outgoing_damage(
        self,
        level: i32,
        variance: i64,
        multiplier: f32,
        critical: bool,
    ) -> i64 {
        let baseline = 50 + level * 2;
        let power = i64::from(baseline) + i64::from(self.power_bonus);
        let scale = power.max(1) as f32 / baseline as f32;
        let raw = 150 + i64::from(level) * 85 + variance + i64::from(self.gear.max_atk);
        (raw as f32 * multiplier * scale * if critical { 2.0 } else { 1.0 })
            .round()
            .max(1.0) as i64
    }
}

/// What another actor's hit needs from a player: equipment defence, the player's own stats
/// and the stat effects of their abnormalities until they end.
#[derive(Clone, Default)]
pub(crate) struct IncomingStats {
    pub gear_defense: i32,
    /// Class, level and equipment.
    pub own: StatSheet,
    /// The same after passivities.
    pub base: StatSheet,
    /// Stat effects with their stacks.
    pub effects: Vec<(tokio::time::Instant, tera_datacenter::StatEffect, u32)>,
    /// What those abnormalities draw from the stats of their casters, with their stacks.
    pub links: Vec<(tokio::time::Instant, LinkedStat, u32)>,
    pub skill_effects: Vec<(tokio::time::Instant, RunningEffect)>,
    pub immunities: Vec<(tokio::time::Instant, Immunity)>,
    /// Conditional passivities that change the hits it takes (see [`crate::passive_conditions`]).
    pub guards: Vec<tera_datacenter::ConditionalPassive>,
    /// Passivities that change the landing chance of debuffs (228).
    pub received: Vec<tera_datacenter::ReceivedAbnormality>,
    /// Its passivities that answer a hit on it (106, 252).
    pub answers: Vec<tera_datacenter::PassiveTrigger>,
    /// Who takes a part of the damage it would take (abnormality effect 233).
    pub protectors: Vec<Protector>,
    /// What its passivities throw back of the damage it takes (203).
    pub reflections: Vec<tera_datacenter::Reflection>,
    /// What its passivities add to the healing by skills (110), as a share.
    pub healing_share: f64,
    /// Share added to the resistance against reactions while a skill runs (passivity 74).
    pub skill_resistance: f64,
    /// Flat damage absorbed by a held block (`DamageReduction`, passivity 109).
    pub block_damage_reduction: i64,
    /// Abnormalities that scale the block value (effect 113).
    pub block_scales: Vec<BlockScale>,
    /// What saves the player from a fatal hit of a monster (242).
    pub rescues: Vec<Rescue>,
    /// Until when monsters do not notice the player (effect 216).
    pub unnoticed: Vec<tokio::time::Instant>,
    /// Until when no damage kills it at once (effect 328).
    pub postponed: Vec<tokio::time::Instant>,
    /// Until when no ordinary blow kills it (effect 275).
    pub last_stands: Vec<tokio::time::Instant>,
}

/// Somebody who takes a share of the damage of another player near.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Protector {
    pub player: i32,
    pub share: f64,
    /// Only from nearer than this.
    pub radius: f32,
    /// When the protection runs out.
    pub until: tokio::time::Instant,
}

/// A passivity that saves its holder once from a fatal hit, when it has rested.
#[derive(Clone, Copy)]
pub(crate) struct Rescue {
    pub from: tokio::time::Instant,
    pub passivity: i32,
    pub abnormality: u32,
}

/// One abnormality's change of the block value.
#[derive(Clone)]
pub(crate) struct BlockScale {
    pub until: tokio::time::Instant,
    /// Share of the block value it adds, all stacks together.
    pub share: f64,
    /// Categories of the attacks it counts against; none mean every attack.
    pub categories: Vec<i32>,
}

impl IncomingStats {
    /// Whether monsters neither notice nor hate the player.
    pub fn is_unnoticed(&self) -> bool {
        let now = tokio::time::Instant::now();
        self.unnoticed.iter().any(|&until| until > now)
    }

    /// What is left of `damage` when an abnormality keeps the player alive: a blow that would
    /// kill leaves one of its `hp`, unless it does as much as its `max_hp` at once.
    pub fn survived(&self, damage: i64, hp: i64, max_hp: i64) -> i64 {
        let now = tokio::time::Instant::now();
        let stands = || self.last_stands.iter().any(|&until| until > now);
        if hp > 0 && (hp..max_hp).contains(&damage) && stands() {
            hp - 1
        } else {
            damage
        }
    }

    /// Whether the player can regain no HP, and no MP.
    pub fn recovery_blocked(&self) -> (bool, bool) {
        let now = tokio::time::Instant::now();
        let running = self.skill_effects.iter().filter(|(until, _)| *until > now);
        skill_effects::recovery_blocked(running.map(|(_, running)| running))
    }

    /// Multiplier of the healing the player receives.
    pub fn healing_received(&self) -> f64 {
        let now = tokio::time::Instant::now();
        skill_effects::healing_received(
            self.skill_effects
                .iter()
                .filter(|(until, _)| *until > now)
                .map(|(_, running)| running),
            Contact::HEALING,
        )
    }

    /// The player's stats with the abnormalities still running.
    pub fn sheet(&self) -> StatSheet {
        self.run_abnormalities(self.base, &self.own)
    }

    /// `sheet` after the abnormalities still running on a creature whose own stats are `own`.
    fn run_abnormalities(&self, mut sheet: StatSheet, own: &StatSheet) -> StatSheet {
        let now = tokio::time::Instant::now();
        let running = self.effects.iter().filter(|(until, ..)| *until > now);
        sheet.apply(own, running.map(|(_, effect, stacks)| (effect, *stacks)));
        let running = self.links.iter().filter(|(until, ..)| *until > now);
        sheet.apply_links(running.map(|&(_, link, stacks)| (link, stacks)));
        sheet
    }

    /// `own` after the running abnormalities that change `stat`.
    pub fn changed(&self, stat: Stat, own: f64) -> f64 {
        let mut sheet = StatSheet::default();
        sheet.set(stat, own);
        self.run_abnormalities(sheet, &sheet).get(stat)
    }

    /// Multiplier of the damage a hit does to the player.
    pub fn damage_taken(&self, contact: Contact) -> f64 {
        let now = tokio::time::Instant::now();
        skill_effects::damage_taken(
            self.skill_effects
                .iter()
                .filter(|(until, _)| *until > now)
                .map(|(_, running)| running),
            contact,
        )
    }

    /// What the abnormalities still running add to the chance that a hit staggers the player or
    /// throws it down.
    pub fn reaction_share(&self, contact: Contact) -> f64 {
        let now = tokio::time::Instant::now();
        let running = self.skill_effects.iter().filter(|(until, _)| *until > now);
        skill_effects::reaction_share(running.map(|(_, running)| running), contact)
    }

    /// Immunities of the abnormalities still running.
    pub fn immunity(&self) -> Immunity {
        let now = tokio::time::Instant::now();
        self.immunities
            .iter()
            .filter(|(until, _)| *until > now)
            .map(|&(_, immunity)| immunity)
            .collect()
    }

    /// What an attacker of size `from` (`None` for a player) takes back from a hit for `damage`
    /// on the character with `hp`: the shares add up, and neither the hit nor its reflection
    /// counts for more than the HP that are left. Shields and immunities of the character do not
    /// lower it.
    pub fn reflected(&self, from: Option<tera_datacenter::NpcSize>, damage: i64, hp: i64) -> i64 {
        let share: f32 = self
            .reflections
            .iter()
            .filter(|part| part.from.is_none_or(|wanted| wanted.includes(from)))
            .map(|part| part.share)
            .sum();
        // Single precision, as the values are authored: 6% of 10,000 are 600.
        ((damage.min(hp) as f32 * share) as i64).clamp(0, hp.max(0))
    }

    /// Damage a held block absorbs from an attack with `categories`.
    pub fn block_value(&self, categories: &[i32]) -> f64 {
        let now = tokio::time::Instant::now();
        let shares: f64 = self
            .block_scales
            .iter()
            .filter(|scale| {
                scale.until > now
                    && (scale.categories.is_empty()
                        || scale.categories.iter().any(|id| categories.contains(id)))
            })
            .map(|scale| scale.share)
            .sum();
        self.block_damage_reduction as f64 * (1.0 + shares).max(0.0)
    }

    /// Endurance from active abnormalities.
    pub fn endurance_bonus(&self) -> i32 {
        (self.sheet().get(Stat::Endurance) - self.base.get(Stat::Endurance)).round() as i32
    }

    /// Damage of an estimated (non-formula) hit after defence and damage taken.
    pub fn damage(&self, level: i32, damage: i64, contact: Contact) -> i64 {
        let level = i64::from(level.max(1));
        let endurance = i64::from(self.endurance_bonus());
        let endurance_defense = endurance * (80 + level * 15) / (50 + level * 2);
        let mitigation = (i64::from(self.gear_defense) + endurance_defense) / 4;
        scaled(
            damage.saturating_sub(mitigation).max(10),
            self.damage_taken(contact),
        )
    }
}

/// `damage` times `factor`; a hit keeps at least one point unless the factor is zero.
pub(crate) fn scaled(damage: i64, factor: f64) -> i64 {
    let scaled = damage as f64 * factor;
    (scaled.round() as i64).max(i64::from(damage > 0 && factor > 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn abnormalities_scale_the_block_value() {
        let now = tokio::time::Instant::now();
        let scale = |seconds: i64, share, categories: &[i32]| BlockScale {
            until: if seconds < 0 {
                now - Duration::from_secs(1)
            } else {
                now + Duration::from_secs(60)
            },
            share,
            categories: categories.to_vec(),
        };
        let mut stats = IncomingStats {
            block_damage_reduction: 84_776,
            block_scales: vec![scale(1, 0.6, &[]), scale(-1, 5.0, &[])],
            ..IncomingStats::default()
        };
        assert!((stats.block_value(&[]) - 135_641.6).abs() < 0.01);
        // One limited to a category counts only against such attacks.
        stats.block_scales = vec![scale(1, 0.5, &[147])];
        assert_eq!(stats.block_value(&[9011]), 84_776.0);
        assert_eq!(stats.block_value(&[9011, 147]), 127_164.0);
        // Stacked reductions never turn the value negative.
        stats.block_scales = vec![scale(1, -1.4, &[])];
        assert_eq!(stats.block_value(&[]), 0.0);
    }

    #[tokio::test]
    async fn no_blow_below_the_maximum_kills_the_unbreakable() {
        let now = tokio::time::Instant::now();
        let mut stats = IncomingStats::default();
        assert_eq!(stats.survived(500, 100, 1_000), 500);
        stats.last_stands = vec![now + Duration::from_secs(8)];
        assert_eq!(stats.survived(500, 100, 1_000), 99);
        assert_eq!(stats.survived(500, 1, 1_000), 0);
        // It does not lessen what it survives anyway, and gives way to one great blow.
        assert_eq!(stats.survived(99, 100, 1_000), 99);
        assert_eq!(stats.survived(1_000, 100, 1_000), 1_000);
        stats.last_stands = vec![now];
        assert_eq!(stats.survived(500, 100, 1_000), 500);
    }

    /// A full set: weapon, body, hands and feet with `enchant`, belt and brooch, and the ring,
    /// earring, necklace and underwear that a quest of level 65 gives.
    fn set_level(gear: [u32; 4], enchant: u32, belt_and_brooch: [u32; 2]) -> f32 {
        let [weapon, body, hands, feet] = gear;
        let [belt, brooch] = belt_and_brooch;
        let worn = [
            (1, weapon, enchant),
            (3, body, enchant),
            (4, hands, enchant),
            (5, feet, enchant),
            (6, 89_990, 0),
            (7, 89_990, 0),
            (8, 89_988, 0),
            (9, 89_988, 0),
            (10, 89_989, 0),
            (11, 97_913, 0),
            (19, belt, 0),
            (20, brooch, 0),
        ];
        weighted_item_level(&RuntimeCatalog::default(), worn.into_iter()).unwrap()
    }

    #[test]
    fn the_last_sets_follow_one_another_and_open_their_dungeons() {
        // Twin swords, cuirass, gloves and boots, the belt and brooch of a quest.
        let quest = [89_996, 89_994];
        let of = |gear, enchant| set_level(gear, enchant, quest);
        let kaias_fury = [90_747, 90_859, 90_883, 90_907];
        let kaias_soul = [98_880, 98_940, 98_960, 98_980];
        let rare = [4_717, 4_762, 4_777, 4_792];
        let legendary = [4_718, 4_763, 4_778, 4_793];
        let mythical = [4_719, 4_764, 4_779, 4_794];
        let frost_flower = [9_400, 9_415, 9_420, 9_425];
        let best = [9_428, 9_443, 9_448, 9_453];
        // The dungeons that came with a set ask for no more than it reaches.
        assert!(of(kaias_soul, 0) >= 498.0 && of(kaias_soul, 9) >= 501.0);
        assert!(of(legendary, 0) >= 504.0 && of(mythical, 12) >= 510.0);
        assert!((512.0..513.0).contains(&of(frost_flower, 0)));
        // The dungeons that drop the material for its next three steps.
        for (enchant, asked) in [(3, 517.0), (6, 522.0), (9, 526.0)] {
            let level = of(frost_flower, enchant);
            assert!((asked..asked + 2.0).contains(&level), "+{enchant}: {level}");
        }
        // A better set begins above the weaker one at its best, and grades follow one another.
        assert!(of(kaias_fury, 15) < of(kaias_soul, 0));
        // Legendary Mahtnan beats Kaia's Soul +9 in both attack values, the rare one in one.
        assert!(of(kaias_soul, 0) < of(rare, 0));
        assert!(of(kaias_soul, 9) < of(legendary, 0));
        assert!(of(mythical, 12) < of(frost_flower, 0));
        for enchant in 0..=9 {
            let levels = [kaias_fury, kaias_soul, rare].map(|set| of(set, enchant));
            assert!(levels.is_sorted_by(|a, b| a < b), "+{enchant}: {levels:?}");
        }
        for enchant in 0..=12 {
            let levels =
                [rare, legendary, mythical, frost_flower, best].map(|set| of(set, enchant));
            assert!(levels.is_sorted_by(|a, b| a < b), "+{enchant}: {levels:?}");
        }
        // The belt and the brooch are twins of those from raids.
        assert_eq!(
            of(frost_flower, 0),
            set_level(frost_flower, 0, [89_685, 88_875])
        );
    }

    #[test]
    fn reflected_damage_adds_shares_and_stays_within_the_hp() {
        let part = |share, from| tera_datacenter::Reflection { from, share };
        let mut stats = IncomingStats {
            reflections: vec![part(0.15, None)],
            ..IncomingStats::default()
        };
        let wolf = Some(tera_datacenter::NpcSize::Medium);
        // "Reflects 15% of damage to the attacker."
        assert_eq!(stats.reflected(wolf, 10_000, 50_000), 1_500);
        assert_eq!(stats.reflected(wolf, 10_000, 4_000), 600);
        // PvP gear reflects the hits of players only.
        let player = Some(tera_datacenter::PassiveTarget::Player);
        stats.reflections.push(part(0.06, player));
        assert_eq!(stats.reflected(wolf, 10_000, 50_000), 1_500);
        assert_eq!(stats.reflected(None, 10_000, 50_000), 2_100);
        stats.reflections = vec![part(3.0, None)];
        assert_eq!(stats.reflected(wolf, 10_000, 4_000), 4_000);
        assert_eq!(IncomingStats::default().reflected(None, 10_000, 4_000), 0);
    }

    #[test]
    fn combat_modifiers_apply_and_expired_endurance_is_ignored() {
        let now = tokio::time::Instant::now();
        let effect = |kind, value| tera_datacenter::StatEffect {
            kind,
            method: 2,
            value,
            stat_link: None,
        };
        let mut defenses = IncomingStats {
            gear_defense: 160,
            effects: vec![
                (now - Duration::from_secs(1), effect(4, 200.0), 1),
                (now + Duration::from_secs(1), effect(4, 26.0), 2),
            ],
            ..IncomingStats::default()
        };
        let contact = Contact {
            categories: &[],
            other: None,
        };
        assert_eq!(defenses.damage(1, 200, contact), 137);
        // Contagion-style debuff: 20% more damage taken.
        let contagion = RunningEffect {
            effect: tera_datacenter::SkillEffect {
                kind: 104,
                method: 3,
                value: 1.2,
                target: None,
                range: None,
                step: 0.0,
            },
            stacks: 1,
            categories: Vec::new(),
        };
        defenses
            .skill_effects
            .push((now + Duration::from_secs(1), contagion));
        assert_eq!(defenses.damage(1, 200, contact), 164);
        assert_eq!((scaled(3, 0.01), scaled(3, 0.0)), (1, 0));
        assert_eq!(
            CombatStats::default().outgoing_damage(1, 0, 1.0, false),
            235
        );
        let stronger = CombatStats {
            power_bonus: 52,
            ..CombatStats::default()
        };
        assert_eq!(stronger.outgoing_damage(1, 0, 1.0, false), 470);
    }
}
