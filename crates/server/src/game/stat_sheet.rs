// SPDX-License-Identifier: AGPL-3.0-only
//! Creature stats after abnormality effects.
//!
//! Every effect names a stat (`type`), a method and a value. The server starts from the
//! creature's own stats and applies the effects in four passes, one per method:
//!
//! 1. sets the stat to the value;
//! 2. adds the value;
//! 3. adds `base × (value − 0.999999)` when the value is at least 1, otherwise subtracts
//!    `base × (1 − value)`, so two `+10%` buffs give `+20%` rather than `+21%`;
//! 4. multiplies the stat by the value.
//!
//! The base of pass 3 is the creature's own stat (class, level and equipment, without
//! passivities or passes 1 and 2). Maximum HP and MP and the physical and magical stats (types
//! 1001-1010) take the stat after passes 1 and 2 instead, for passivities too; so do the peace
//! and combat run speed for abnormalities, which start at zero.
//!
//! Every pass scales the change by the effect's stack count. Effects on hits and skills, such
//! as damage taken, are no stats: see `skill_effects.rs`.

use tera_assets::effects::AbnormalityEffectType as Effect;
use tera_datacenter::StatEffect;

/// A stat abnormality effects can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stat {
    MaxHp,
    MaxMp,
    Power,
    Endurance,
    CritFactor,
    CritResist,
    Impact,
    Balance,
    AttackSpeed,
    /// Resistance to weakening effects (type 14).
    WeakeningResist,
    /// Resistance to periodic damage (type 15).
    PeriodicResist,
    /// Resistance to stuns and other loss of control (type 16).
    StunResist,
    /// Multiplier of the distance skill stages move the creature (lunges, charges); `1` by
    /// default. Slows author it next to their run-speed cut.
    SkillMoveRate,
    /// Multiplier of the speed of a mount in the air (type 44); `1` by default.
    FlightSpeed,
    /// Run speed before the peace or combat bonus (type 5).
    RunSpeed,
    /// Run speed added out of combat (type 27; class speed passives).
    PeaceSpeed,
    /// Run speed added in combat (type 25, e.g. Skirmish Running).
    CombatSpeed,
    /// Critical power multiplier (type 19).
    CritPower,
    /// Critical power added against monsters alone (type 36).
    MonsterCritPower,
    /// Threat/aggro generation multiplier (type 20); `1` by default.
    Threat,
    /// Flat MP recovered per heartbeat tick (passivity 21).
    MpRegen,
    /// Flat heal power bonus (passivity 168).
    HealPower,
    /// Physical amplification (type 1001).
    PhysicalAttack,
    /// Magical amplification (type 1002).
    MagicalAttack,
    /// Physical resistance (type 1003).
    PhysicalDefence,
    /// Magical resistance (type 1004).
    MagicalDefence,
    /// Physical critical power multiplier (type 1005).
    PhysicalCritPower,
    /// Magical critical power multiplier (type 1006).
    MagicalCritPower,
    /// Physical resistance piercing (type 1007).
    PhysicalPiercing,
    /// Magical resistance piercing (type 1008).
    MagicalPiercing,
    /// Flat physical resistance reduction (type 1009).
    PhysicalIgnoreDefence,
    /// Flat magical resistance reduction (type 1010).
    MagicalIgnoreDefence,
}

const STATS: usize = 32;

/// The floor of the skill movement multiplier.
pub const MIN_SKILL_MOVE_RATE: f64 = 0.0001;

impl Stat {
    /// The stat an effect `type` changes.
    pub fn from_effect(kind: u16) -> Option<Self> {
        if kind == 168 {
            return Some(Self::HealPower);
        }
        if kind == 21 {
            return Some(Self::MpRegen);
        }
        Some(match Effect::from_id(i32::from(kind))? {
            Effect::MaxHp => Self::MaxHp,
            Effect::MaxMp => Self::MaxMp,
            Effect::Power => Self::Power,
            Effect::Endurance => Self::Endurance,
            Effect::CritFactor => Self::CritFactor,
            Effect::CritResist => Self::CritResist,
            Effect::ImpactFactor => Self::Impact,
            Effect::BalanceFactor => Self::Balance,
            Effect::CritPower => Self::CritPower,
            Effect::MonsterCritPower => Self::MonsterCritPower,
            Effect::Threat => Self::Threat,
            Effect::AttackSpeed | Effect::AttackSpeedCut => Self::AttackSpeed,
            Effect::SkillMoveRate => Self::SkillMoveRate,
            Effect::FlightSpeed => Self::FlightSpeed,
            Effect::MoveSpeed => Self::RunSpeed,
            Effect::MoveSpeedPercent => Self::PeaceSpeed,
            Effect::CombatMoveSpeed => Self::CombatSpeed,
            Effect::WeakeningResist => Self::WeakeningResist,
            Effect::PeriodicResist => Self::PeriodicResist,
            Effect::StunResist => Self::StunResist,
            Effect::PhysicalAttack => Self::PhysicalAttack,
            Effect::MagicalAttack => Self::MagicalAttack,
            Effect::PhysicalDefence => Self::PhysicalDefence,
            Effect::MagicalDefence => Self::MagicalDefence,
            Effect::PhysicalCritPower => Self::PhysicalCritPower,
            Effect::MagicalCritPower => Self::MagicalCritPower,
            Effect::PhysicalPiercing => Self::PhysicalPiercing,
            Effect::MagicalPiercing => Self::MagicalPiercing,
            Effect::PhysicalIgnoreDefence => Self::PhysicalIgnoreDefence,
            Effect::MagicalIgnoreDefence => Self::MagicalIgnoreDefence,
            _ => return None,
        })
    }

    /// Whether percentages of abnormalities take the stat after flat changes as their base
    /// instead of the creature's own stat.
    fn shares_follow_flat_changes(self) -> bool {
        matches!(
            self,
            Self::MaxHp
                | Self::MaxMp
                | Self::PeaceSpeed
                | Self::CombatSpeed
                | Self::PhysicalAttack
                | Self::MagicalAttack
                | Self::PhysicalDefence
                | Self::MagicalDefence
                | Self::PhysicalCritPower
                | Self::MagicalCritPower
                | Self::PhysicalPiercing
                | Self::MagicalPiercing
                | Self::PhysicalIgnoreDefence
                | Self::MagicalIgnoreDefence
        )
    }

    /// The same for the percentages of passivities, which leave the speed bonuses out.
    fn passive_shares_follow_flat_changes(self) -> bool {
        !matches!(self, Self::PeaceSpeed | Self::CombatSpeed) && self.shares_follow_flat_changes()
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// A player's own stats before abnormalities: class stats from the curated `UserData`
/// table, maximum HP and MP by level, and physical and magical attack and defence from
/// equipment, which enter one to one. Attack and defence of equipment are no stats: Power and
/// Endurance multiply them. Its impact and balance leave the factors of the class alone.
pub fn player_base(
    class: i32,
    level: i32,
    gear: &tera_datacenter::EquipmentCombatStats,
) -> StatSheet {
    let class_stats = tera_assets::class_stats(class);
    let (max_hp, max_mp) = tera_database::class_max_vitals(class, level);
    let mut sheet = StatSheet::default();
    sheet.set(Stat::MaxHp, max_hp as f64);
    sheet.set(Stat::MaxMp, f64::from(max_mp));
    sheet.set(Stat::Power, class_stats.power);
    sheet.set(Stat::Endurance, class_stats.endurance);
    sheet.set(Stat::CritFactor, class_stats.critical_factor);
    sheet.set(Stat::CritResist, class_stats.critical_resist);
    sheet.set(Stat::Impact, class_stats.impact_factor);
    sheet.set(Stat::Balance, class_stats.balance_factor);
    for (stat, value) in [
        (Stat::PhysicalAttack, gear.physical_attack),
        (Stat::MagicalAttack, gear.magical_attack),
        (Stat::PhysicalDefence, gear.physical_defence),
        (Stat::MagicalDefence, gear.magical_defence),
    ] {
        sheet.set(stat, f64::from(value));
    }
    sheet.set(Stat::AttackSpeed, class_stats.attack_speed);
    sheet.set(Stat::RunSpeed, f64::from(class_base_speeds(class).1));
    sheet.set(Stat::CritPower, class_stats.critical_power);
    sheet.set(Stat::PhysicalCritPower, class_stats.physical_critical_power);
    sheet.set(Stat::MagicalCritPower, class_stats.magical_critical_power);
    for resist in [
        Stat::WeakeningResist,
        Stat::PeriodicResist,
        Stat::StunResist,
    ] {
        sheet.set(resist, class_stats.abnormality_resist);
    }
    sheet
}

/// Authored base `(walk_speed, run_speed)` per class from `UserData`, before starting speed
/// passives (`RunSpeedBonus`). Attack speed comes from the class stats.
pub fn class_base_speeds(class: i32) -> (i16, i16) {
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

/// The threshold between a raise and a cut in method 3.
const PERCENT_PIVOT: f64 = 0.999_999;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatSheet([f64; STATS]);

/// What an abnormality draws from the creature that put it on: `ratio` per stack of the stat
/// that creature had then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkedStat {
    stat: Stat,
    ratio: f64,
    source: f64,
}

/// The linked stats of `effects` put on by `caster`, whose stats are worked out only if needed.
pub fn linked_stats(effects: &[StatEffect], caster: impl FnOnce() -> StatSheet) -> Vec<LinkedStat> {
    let links: Vec<_> = effects
        .iter()
        .filter_map(|effect| {
            let link = effect.stat_link?;
            let stat = Stat::from_effect(effect.kind)?;
            Some((stat, link.ratio, Stat::from_effect(link.source_type)?))
        })
        .collect();
    if links.is_empty() {
        return Vec::new();
    }
    let caster = caster();
    links
        .into_iter()
        .map(|(stat, ratio, source)| LinkedStat {
            stat,
            ratio: f64::from(ratio),
            source: caster.get(source),
        })
        .collect()
}

/// The places a creature's abnormalities take, with their linked stats. Each takes the first
/// free place, so one that begins later can come before older ones.
#[derive(Clone, Debug, Default)]
pub struct StatLinks(Vec<Option<(u32, Vec<LinkedStat>)>>);

impl StatLinks {
    /// Abnormality `id` begins, linked or not, or a refresh takes the stats of its caster anew;
    /// one without a caster keeps what it had. The stats are those of this moment;
    /// those of a caster still around should count at every change of the holder.
    pub fn set(&mut self, id: u32, links: Vec<LinkedStat>) {
        if let Some((_, held)) = self.0.iter_mut().flatten().find(|(held, _)| *held == id) {
            if !links.is_empty() {
                *held = links;
            }
            return;
        }
        match self.0.iter_mut().find(|place| place.is_none()) {
            Some(place) => *place = Some((id, links)),
            None => self.0.push(Some((id, links))),
        }
    }

    pub fn remove(&mut self, id: u32) {
        for place in &mut self.0 {
            if place.as_ref().is_some_and(|(held, _)| *held == id) {
                *place = None;
            }
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Abnormalities and their linked stats, by place.
    pub fn iter(&self) -> impl Iterator<Item = (u32, LinkedStat)> + '_ {
        self.0
            .iter()
            .flatten()
            .flat_map(|(id, links)| links.iter().map(move |&link| (*id, link)))
    }
}

impl Default for StatSheet {
    fn default() -> Self {
        let mut sheet = Self([0.0; STATS]);
        sheet.set(Stat::SkillMoveRate, 1.0);
        sheet.set(Stat::FlightSpeed, 1.0);
        sheet.set(Stat::Threat, 1.0);
        sheet.set(Stat::CritPower, 2.0);
        sheet.set(Stat::PhysicalCritPower, 1.0);
        sheet.set(Stat::MagicalCritPower, 1.0);
        sheet
    }
}

impl StatSheet {
    /// The skill movement multiplier, no lower than the floor.
    pub fn skill_move_rate(&self) -> f64 {
        self.get(Stat::SkillMoveRate).max(MIN_SKILL_MOVE_RATE)
    }

    pub fn get(&self, stat: Stat) -> f64 {
        self.0[stat.index()]
    }

    pub fn set(&mut self, stat: Stat, value: f64) {
        self.0[stat.index()] = value;
    }

    /// Adds linked stats, each with its stacks, after everything else abnormalities change.
    /// Several on one stat add their ratios and take them of the source of the first.
    pub fn apply_links(&mut self, links: impl IntoIterator<Item = (LinkedStat, u32)>) {
        let mut sums: Vec<LinkedStat> = Vec::new();
        for (link, stacks) in links {
            let ratio = link.ratio * f64::from(stacks);
            match sums.iter_mut().find(|sum| sum.stat == link.stat) {
                Some(sum) => sum.ratio += ratio,
                None => sums.push(LinkedStat { ratio, ..link }),
            }
        }
        for sum in sums {
            self.set(sum.stat, self.get(sum.stat) + sum.ratio * sum.source);
        }
    }

    pub fn add(&mut self, stat: Stat, amount: f64) {
        self.set(stat, self.get(stat) + amount);
    }

    /// `stat` rounded to the integer the client shows.
    pub fn whole(&self, stat: Stat) -> i64 {
        self.get(stat).round() as i64
    }

    /// Applies passivity stat effects in passive order: 1 sets, 2 adds, 3 adds
    /// a share of a base. Maximum HP and MP and the physical and magical stats take the share of
    /// their value after passes 1 and 2, gear included; every other stat takes it of `self`
    /// before any passivity (the character's own stat).
    pub fn apply_passives<'a>(&mut self, effects: impl IntoIterator<Item = &'a StatEffect>) {
        let effects: Vec<_> = effects
            .into_iter()
            .filter_map(|effect| Some((Stat::from_effect(effect.kind)?, effect)))
            .collect();
        let own = *self;
        let pass = |method| {
            effects
                .iter()
                .filter(move |(_, effect)| effect.method == method)
                .map(|&(stat, effect)| (stat, f64::from(effect.value)))
        };
        for (stat, value) in pass(1) {
            self.set(stat, value);
        }
        for (stat, value) in pass(2) {
            self.set(stat, self.get(stat) + value);
        }
        let flat = *self;
        for (stat, value) in pass(3) {
            let base = if stat.passive_shares_follow_flat_changes() {
                flat.get(stat)
            } else {
                own.get(stat)
            };
            let change = if value >= 1.0 {
                base * (value - PERCENT_PIVOT)
            } else {
                -(base * (1.0 - value))
            };
            self.set(stat, self.get(stat) + change);
        }
    }

    /// Applies the `(effect, stacks)` pairs of abnormalities on top of passivities; `own` is the
    /// creature before passivities. Effects on stats this sheet does not model are skipped.
    pub fn apply<'a>(
        &mut self,
        own: &StatSheet,
        effects: impl IntoIterator<Item = (&'a StatEffect, u32)>,
    ) {
        let effects: Vec<_> = effects
            .into_iter()
            .filter_map(|(effect, stacks)| {
                Some((Stat::from_effect(effect.kind)?, effect, f64::from(stacks)))
            })
            .collect();
        let pass = |method| {
            effects
                .iter()
                .filter(move |(_, effect, _)| effect.method == method)
                .map(|&(stat, effect, stacks)| (stat, f64::from(effect.value), stacks))
        };
        for (stat, value, _) in pass(1) {
            self.set(stat, value);
        }
        for (stat, value, stacks) in pass(2) {
            self.set(stat, self.get(stat) + value * stacks);
        }
        let flat = *self;
        for (stat, value, stacks) in pass(3) {
            let base = if stat.shares_follow_flat_changes() {
                flat.get(stat)
            } else {
                own.get(stat)
            };
            let change = if value >= 1.0 {
                stacks * base * (value - PERCENT_PIVOT)
            } else {
                -(stacks * base * (1.0 - value))
            };
            self.set(stat, self.get(stat) + change);
        }
        for (stat, value, stacks) in pass(4) {
            self.set(stat, self.get(stat) * value * stacks);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(kind: u16, method: u8, value: f32) -> StatEffect {
        StatEffect {
            kind,
            method,
            value,
            stat_link: None,
        }
    }

    fn sheet(power: f64) -> StatSheet {
        let mut sheet = StatSheet::default();
        sheet.set(Stat::Power, power);
        sheet
    }

    #[test]
    fn percentages_add_up_on_the_own_stat() {
        let own = sheet(100.0);
        let mut stats = own;
        let effects = [
            effect(3, 3, 1.1),
            effect(3, 3, 1.1),
            effect(3, 2, 20.0),
            effect(3, 4, 1.5),
        ];
        stats.apply(&own, effects.iter().map(|e| (e, 1)));
        // (100 + 20) + 2 × 100 × 0.100001 = 140.0002, then × 1.5.
        assert!((stats.get(Stat::Power) - 210.0003).abs() < 1e-3);
    }

    #[test]
    fn critical_power_against_monsters_is_a_stat_of_its_own() {
        let own = StatSheet::default();
        let mut stats = own;
        let effects = [effect(36, 2, 2.0), effect(36, 2, 0.6), effect(36, 3, 0.3)];
        stats.apply(&own, effects.iter().map(|e| (e, 1)));
        assert_eq!(stats.get(Stat::CritPower), 2.0);
        // It starts at zero, so the share of the third takes nothing.
        assert!((stats.get(Stat::MonsterCritPower) - 2.6).abs() < 1e-6);
    }

    #[test]
    fn shares_of_buffs_ignore_passivities_except_for_hp_mp_and_amplification() {
        let mut own = sheet(100.0);
        own.set(Stat::MaxHp, 1000.0);
        let mut stats = own;
        stats.apply_passives(&[effect(3, 2, 20.0), effect(1, 2, 200.0)]);
        let buffs = [
            effect(3, 2, 5.0),
            effect(3, 3, 1.09),
            effect(1, 2, 100.0),
            effect(1, 3, 1.1),
            effect(1001, 2, 1000.0),
            effect(1001, 3, 1.2),
        ];
        stats.apply(&own, buffs.iter().map(|e| (e, 1)));
        // 100 + 20 + 5 + 100 × 0.090001.
        assert!((stats.get(Stat::Power) - 134.0001).abs() < 1e-3);
        // (1000 + 200 + 100) × 1.100001.
        assert!((stats.get(Stat::MaxHp) - 1430.0013).abs() < 1e-3);
        assert!((stats.get(Stat::PhysicalAttack) - 1200.001).abs() < 1e-2);
    }

    #[test]
    fn debuff_resistances_start_at_the_class_value() {
        let own = player_base(0, 1, &Default::default());
        let resists = |stats: &StatSheet| {
            [
                Stat::WeakeningResist,
                Stat::PeriodicResist,
                Stat::StunResist,
            ]
            .map(|s| stats.get(s))
        };
        assert_eq!(resists(&own), [41.0; 3]);
        // Godsword: Vulnerability lowers all three by 15%.
        let mut cursed = own;
        let cuts = [14, 15, 16].map(|kind| effect(kind, 3, 0.85));
        cursed.apply(&own, cuts.iter().map(|e| (e, 1)));
        for value in resists(&cursed) {
            assert!((value - 34.85).abs() < 1e-4);
        }
    }

    #[test]
    fn passive_shares_use_the_own_stat_except_for_hp_and_mp() {
        let mut stats = sheet(100.0);
        stats.set(Stat::MaxHp, 1000.0);
        let passives = [
            effect(3, 2, 20.0),
            effect(3, 3, 1.1),
            effect(1, 2, 200.0),
            effect(1, 3, 1.1),
            // Multiplication is no passive method.
            effect(3, 4, 2.0),
        ];
        stats.apply_passives(&passives);
        // Power: 100 + 20 + 10% of the own 100; HP: 1200 + 10% of 1200.
        assert!((stats.get(Stat::Power) - 130.0001).abs() < 1e-3);
        assert!((stats.get(Stat::MaxHp) - 1320.0012).abs() < 1e-2);
    }

    #[test]
    fn gear_enters_the_physical_and_magical_stats_one_to_one() {
        // Kaia's Fury Twin Swords +15 and Hauberk +15.
        let gear = tera_datacenter::EquipmentCombatStats {
            impact: 54_722.0,
            physical_attack: 50_852 + 6_443,
            physical_defence: 27_174,
            magical_defence: 18_116,
            ..Default::default()
        };
        let own = player_base(0, 65, &gear);
        assert_eq!(own.get(Stat::PhysicalAttack), 57_295.0);
        assert_eq!(own.get(Stat::MagicalAttack), 0.0);
        assert_eq!(own.get(Stat::PhysicalDefence), 27_174.0);
        assert_eq!(own.get(Stat::MagicalDefence), 18_116.0);
        // The factors of a Warrior, whatever the gear.
        assert_eq!(
            (own.get(Stat::Impact), own.get(Stat::Balance)),
            (40.0, 60.0)
        );
        // Shares count gear and flat passivities: (57,295 + 2,705) x 1.1.
        let mut stats = own;
        stats.apply_passives(&[effect(1001, 2, 2_705.0), effect(1001, 3, 1.1)]);
        assert!((stats.get(Stat::PhysicalAttack) - 66_000.0).abs() < 0.1);
    }

    #[test]
    fn slows_scale_skill_movement_down_to_the_floor() {
        let mut stats = StatSheet::default();
        assert_eq!(stats.skill_move_rate(), 1.0);
        let frostbite = effect(28, 3, 0.7);
        let own = stats;
        stats.apply(&own, [(&frostbite, 1)]);
        assert!((stats.skill_move_rate() - 0.7).abs() < 1e-6);
        let rooted = effect(28, 4, 0.0);
        stats.apply(&own, [(&rooted, 1)]);
        assert_eq!(stats.skill_move_rate(), MIN_SKILL_MOVE_RATE);
    }

    #[test]
    fn run_speed_slows_cut_the_base_and_bonuses_stay_separate() {
        let own = player_base(0, 1, &Default::default());
        let mut stats = own;
        assert_eq!(stats.get(Stat::RunSpeed), 120.0);
        let passives = [StatEffect {
            kind: 27,
            method: 2,
            value: 50.0,
            stat_link: None,
        }];
        stats.apply_passives(&passives);
        let slow = effect(5, 4, 0.5);
        let skirmish = effect(25, 2, 30.0);
        stats.apply(&own, [(&slow, 1), (&skirmish, 1)]);
        assert_eq!(
            (
                stats.get(Stat::RunSpeed),
                stats.get(Stat::PeaceSpeed),
                stats.get(Stat::CombatSpeed)
            ),
            (60.0, 50.0, 30.0)
        );
    }

    #[test]
    fn cuts_below_one_and_set_happens_first() {
        let own = sheet(100.0);
        let mut stats = own;
        let effects = [effect(3, 3, 0.8), effect(3, 1, 50.0)];
        stats.apply(&own, effects.iter().map(|e| (e, 1)));
        // 50 less 20% of the own 100.
        assert!((stats.get(Stat::Power) - 30.0).abs() < 1e-4);
    }

    #[test]
    fn stacks_scale_each_change() {
        let mut stats = StatSheet::default();
        let own = stats;
        let threat = effect(20, 3, 1.2);
        stats.apply(&own, [(&threat, 2)]);
        assert!((stats.get(Stat::Threat) - 1.400002).abs() < 1e-6);
        let unknown = effect(30, 2, 5.0);
        let before = stats;
        stats.apply(&own, [(&unknown, 1)]);
        assert_eq!(stats, before);
    }

    #[test]
    fn crit_and_physical_magical_stats_flow_through_sheet() {
        let mut stats = player_base(0, 1, &Default::default());
        let passives = [
            effect(19, 2, 0.06),
            effect(168, 2, 72.0),
            effect(1001, 2, 1500.0),
            effect(1005, 2, 0.04),
            effect(1007, 2, 4000.0),
            effect(1009, 2, 2000.0),
        ];
        stats.apply_passives(&passives);
        let base_phys_crit = tera_assets::class_stats(0).physical_critical_power;
        assert!((stats.get(Stat::CritPower) - 2.06).abs() < 1e-5);
        assert!((stats.get(Stat::HealPower) - 72.0).abs() < 1e-5);
        assert!((stats.get(Stat::PhysicalAttack) - 1500.0).abs() < 1e-5);
        assert!((stats.get(Stat::PhysicalCritPower) - (base_phys_crit + 0.04)).abs() < 1e-5);
        assert!((stats.get(Stat::PhysicalPiercing) - 4000.0).abs() < 1e-5);
        assert!((stats.get(Stat::PhysicalIgnoreDefence) - 2000.0).abs() < 1e-5);
    }

    #[test]
    fn linked_stats_take_a_share_of_the_caster_after_everything_else() {
        let link = |kind, source_type, ratio| StatEffect {
            stat_link: Some(tera_datacenter::StatLink { source_type, ratio }),
            ..effect(kind, 2, 0.0)
        };
        let caster = |physical, magical| {
            let mut sheet = StatSheet::default();
            sheet.set(Stat::PhysicalDefence, physical);
            sheet.set(Stat::MagicalDefence, magical);
            sheet
        };
        let lancer = linked_stats(&[effect(4, 3, 0.88), link(1003, 1003, -0.2)], || {
            caster(50_000.0, 1.0)
        });
        let priest = linked_stats(&[link(1003, 1004, -0.2), link(1004, 1004, -0.2)], || {
            caster(1.0, 30_000.0)
        });
        let own = caster(40_000.0, 40_000.0);
        let suffer = |links: &StatLinks| {
            let mut target = own;
            // A share of the resistance does not touch the linked cut.
            target.apply(&own, [(&effect(1003, 3, 0.5), 1)]);
            target.apply_links(links.iter().map(|(_, link)| (link, 1)));
            [Stat::PhysicalDefence, Stat::MagicalDefence].map(|stat| target.get(stat).round())
        };
        let mut links = StatLinks::default();
        links.set(200_302, lancer.clone());
        assert_eq!(suffer(&links), [10_000.0, 40_000.0]);
        // Both ratios count on the stat of whoever holds the first place: 20,000 - 0.4 x 50,000.
        links.set(203, priest.clone());
        assert_eq!(suffer(&links), [0.0, 34_000.0]);
        // A refresh keeps the place.
        links.set(200_302, lancer.clone());
        assert_eq!(suffer(&links), [0.0, 34_000.0]);
        // The next debuff takes the place it leaves, here one without links.
        links.remove(200_302);
        assert_eq!(suffer(&links), [14_000.0, 34_000.0]);
        links.set(200_302, lancer.clone());
        assert_eq!(suffer(&links), [0.0, 34_000.0]);
        links.remove(200_302);
        links.set(100, Vec::new());
        links.set(200_302, lancer);
        assert_eq!(suffer(&links), [8_000.0, 34_000.0]);

        // Thrall of Vengeance: 15 power and a trace of the caster's magical resistance.
        let vengeance = StatEffect {
            value: 15.0,
            ..link(3, 1004, 0.0001)
        };
        let mut mystic = caster(1.0, 100_000.0);
        let drawn = linked_stats(&[vengeance], || mystic);
        mystic.apply(&own, [(&vengeance, 1)]);
        mystic.apply_links(drawn.into_iter().map(|link| (link, 1)));
        assert!((mystic.get(Stat::Power) - 25.0).abs() < 1e-3);

        let unused = linked_stats(&[effect(3, 2, 5.0)], || unreachable!());
        assert!(unused.is_empty());
    }
}
