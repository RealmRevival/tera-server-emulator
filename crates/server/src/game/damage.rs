// SPDX-License-Identifier: AGPL-3.0-only

//! Skill damage.
//!
//! Skill coefficients and NPC attack and defence come from the GF `115.02` DataCenter. Class
//! stats, NPC critical, physical and magical stats, level adjustments and combat constants come from the curated
//! tables in `assets/game` (see `tera-assets`). The engine has no packet or world access;
//! callers supply the stats and a random source.
//!
//! One hit:
//! 1. Critical chance = (direction adjust × (critical factor / critical resist) × skill
//!    critical rate × [`CRITICAL_CHANCE`] + passive bonus) × passive scale + level-gap adjust,
//!    rolled against `[0, 1)`.
//! 2. Basic power = gear attack roll × weapon rate (players only) × hit power × (1 + attack × rate).
//!    Hit power is `totalAtk × Effect@atk`.
//! 3. Critical power = attacker critical power, times the target-size rate for players.
//! 4. Combined power = physical and magical attack × skill factors / type attack constant,
//!    reduced by `typeDef / (typeDef + type defence constant)`.
//! 5. Defence = max(1, raw defence ^ exponent × (1 − ignore-defence rate)).
//! 6. Damage = basic × critical power × (1 + combined) / defence.
//! 7. Unless both are players, the level gap changes it by a share per level. Between a player
//!    and an NPC, the class ratio for this kind of monster and the balance of the class at this
//!    level multiply it.
//!
//! Step 7 belongs to hits alone: periodic damage of abnormalities knows neither levels nor
//! ratios. Item skills would be spared the ratios; no class skill is one.

use tera_assets::{
    EnemyTier, class_stats, constant, damage_ratio, enemy_tier, level_adjust, level_balance,
    npc_critical, npc_type_stats,
};
use tera_datacenter::{DamageType, NpcSize};

/// Constant term added to the endurance part of player defence.
pub const ENDURANCE_DEFENCE_BASE: f64 = 0.5;
/// Scale applied to the critical factor ratio.
pub const CRITICAL_CHANCE: f64 = 0.178;
/// Floor of critical power.
pub const MIN_CRITICAL_POWER: f64 = 0.1;

/// Critical power rate by target when the attacker is a player.
pub fn critical_size_rate(target: Target) -> f64 {
    constant(match target {
        Target::Player => "critical_size_player",
        Target::Npc(NpcSize::Large) => "critical_size_large",
        Target::Npc(NpcSize::Medium) => "critical_size_medium",
        Target::Npc(NpcSize::Small) => "critical_size_small",
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Player,
    Npc(NpcSize),
}

/// Side of the defender that the attacker stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Front,
    Side,
    Back,
}

impl Direction {
    /// Side of the defender's heading the attacker stands on, in quadrants of 90°.
    pub fn from_positions(defender: [f32; 3], heading: i16, attacker: [f32; 3]) -> Self {
        match turn_to(defender, heading, attacker).unsigned_abs() {
            0..0x2000 => Self::Front,
            0x2000..0x6000 => Self::Side,
            _ => Self::Back,
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Front => 0,
            Self::Side => 1,
            Self::Back => 2,
        }
    }
}

/// Turn from the defender's heading to the attacker in TERA units (65,536 per turn). An attacker
/// on the defender's exact position counts as standing toward heading 0.
pub fn turn_to(defender: [f32; 3], heading: i16, attacker: [f32; 3]) -> i16 {
    /// Just under 32,768 / π, so that a half turn still fits.
    const UNITS_PER_RADIAN: f32 = 10_430.219;
    let angle = (attacker[1] - defender[1]).atan2(attacker[0] - defender[0]);
    ((angle * UNITS_PER_RADIAN) as i16).wrapping_sub(heading)
}

/// Angle in radians (0 to π) between the defender's facing and the direction to the attacker;
/// an attacker on the defender's position counts as straight ahead.
pub fn angle_from_facing(defender: [f32; 3], heading: i16, attacker: [f32; 3]) -> f32 {
    let dx = attacker[0] - defender[0];
    let dy = attacker[1] - defender[1];
    if dx.abs() < f32::EPSILON && dy.abs() < f32::EPSILON {
        return 0.0;
    }
    let facing = f32::from(heading) * std::f32::consts::PI / 32_768.0;
    let angle = (dy.atan2(dx) - facing).abs() % std::f32::consts::TAU;
    if angle > std::f32::consts::PI {
        std::f32::consts::TAU - angle
    } else {
        angle
    }
}

#[derive(Clone, Copy, Debug)]
pub enum AttackerKind {
    /// Attack range of all worn gear, which starts at 1.
    Player {
        class: i32,
        min_attack: i32,
        max_attack: i32,
    },
    Npc {
        tier: EnemyTier,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Attacker {
    pub kind: AttackerKind,
    pub level: i32,
    /// Power for players, `Stat@atk` for NPCs.
    pub attack: f64,
    pub critical_factor: f64,
    pub critical_power: f64,
    pub physical_critical_power: f64,
    pub magical_critical_power: f64,
    pub physical_attack: f64,
    pub magical_attack: f64,
    pub physical_piercing: f64,
    pub magical_piercing: f64,
    pub physical_ignore_defence: f64,
    pub magical_ignore_defence: f64,
}

impl Attacker {
    pub fn player(class: i32, level: i32, min_attack: i32, max_attack: i32, power: i32) -> Self {
        let base = class_stats(class);
        Self {
            kind: AttackerKind::Player {
                class,
                min_attack: min_attack.max(0),
                max_attack: max_attack.max(min_attack).max(0),
            },
            level,
            attack: base.power + f64::from(power),
            critical_factor: base.critical_factor,
            critical_power: base.critical_power,
            physical_critical_power: base.physical_critical_power,
            magical_critical_power: base.magical_critical_power,
            physical_attack: 0.0,
            magical_attack: 0.0,
            physical_piercing: 0.0,
            magical_piercing: 0.0,
            physical_ignore_defence: 0.0,
            magical_ignore_defence: 0.0,
        }
    }

    pub fn npc(
        hunting_zone_id: u16,
        template_id: u32,
        level: i32,
        attack: f32,
        elite: bool,
    ) -> Self {
        let critical = npc_critical(hunting_zone_id, template_id);
        let types = npc_type_stats(hunting_zone_id, template_id);
        Self {
            kind: AttackerKind::Npc {
                tier: enemy_tier(hunting_zone_id, template_id, elite),
            },
            level,
            attack: f64::from(attack),
            critical_factor: critical.critical_factor,
            critical_power: critical.critical_power,
            physical_critical_power: types.critical_power,
            magical_critical_power: types.critical_power,
            physical_attack: types.physical_attack,
            magical_attack: types.magical_attack,
            physical_piercing: 0.0,
            magical_piercing: 0.0,
            physical_ignore_defence: 0.0,
            magical_ignore_defence: 0.0,
        }
    }

    /// Takes offensive stats from the attacker's stat sheet after passivities and abnormalities.
    /// The attack of an NPC is its power.
    pub fn with_stats(mut self, stats: &crate::stat_sheet::StatSheet) -> Self {
        use crate::stat_sheet::Stat;
        self.attack = stats.get(Stat::Power);
        self.critical_factor = stats.get(Stat::CritFactor);
        self.critical_power = stats.get(Stat::CritPower);
        self.with_type_stats(stats)
    }

    /// Takes the physical and magical stats alone (types 1001, 1002 and 1005 to 1010).
    pub fn with_type_stats(mut self, stats: &crate::stat_sheet::StatSheet) -> Self {
        use crate::stat_sheet::Stat;
        self.physical_critical_power = stats.get(Stat::PhysicalCritPower);
        self.magical_critical_power = stats.get(Stat::MagicalCritPower);
        self.physical_attack = stats.get(Stat::PhysicalAttack);
        self.magical_attack = stats.get(Stat::MagicalAttack);
        self.physical_piercing = stats.get(Stat::PhysicalPiercing);
        self.magical_piercing = stats.get(Stat::MagicalPiercing);
        self.physical_ignore_defence = stats.get(Stat::PhysicalIgnoreDefence);
        self.magical_ignore_defence = stats.get(Stat::MagicalIgnoreDefence);
        self
    }

    fn is_player(&self) -> bool {
        matches!(self.kind, AttackerKind::Player { .. })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum DefenderKind {
    Player {
        class: i32,
        endurance: f64,
        gear_defence: i32,
    },
    Npc {
        defence: f64,
        size: NpcSize,
        tier: EnemyTier,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Defender {
    pub kind: DefenderKind,
    pub level: i32,
    pub critical_resist: f64,
    pub direction_adjust: [f64; 3],
    pub physical_defence: f64,
    pub magical_defence: f64,
}

impl Defender {
    pub fn player(class: i32, level: i32, gear_defence: i32, endurance_bonus: i32) -> Self {
        let base = class_stats(class);
        Self {
            kind: DefenderKind::Player {
                class,
                endurance: base.endurance + f64::from(endurance_bonus),
                gear_defence: gear_defence.max(0),
            },
            level,
            critical_resist: base.critical_resist,
            direction_adjust: base.direction_adjust,
            physical_defence: 0.0,
            magical_defence: 0.0,
        }
    }

    pub fn npc(
        hunting_zone_id: u16,
        template_id: u32,
        level: i32,
        defence: f32,
        size: NpcSize,
        elite: bool,
    ) -> Self {
        let critical = npc_critical(hunting_zone_id, template_id);
        let types = npc_type_stats(hunting_zone_id, template_id);
        Self {
            kind: DefenderKind::Npc {
                defence: f64::from(defence),
                size,
                tier: enemy_tier(hunting_zone_id, template_id, elite),
            },
            level,
            critical_resist: critical.critical_resist,
            direction_adjust: critical.direction_adjust,
            physical_defence: types.physical_defence,
            magical_defence: types.magical_defence,
        }
    }

    /// Takes endurance (the defence of an NPC), critical resist and physical/magical defence
    /// from the defender's stats.
    pub fn with_stats(mut self, stats: &crate::stat_sheet::StatSheet) -> Self {
        use crate::stat_sheet::Stat;
        match &mut self.kind {
            DefenderKind::Player { endurance, .. }
            | DefenderKind::Npc {
                defence: endurance, ..
            } => *endurance = stats.get(Stat::Endurance),
        }
        self.critical_resist = stats.get(Stat::CritResist);
        self.with_type_stats(stats)
    }

    /// Takes the physical and magical defence alone (types 1003 and 1004).
    pub fn with_type_stats(mut self, stats: &crate::stat_sheet::StatSheet) -> Self {
        use crate::stat_sheet::Stat;
        self.physical_defence = stats.get(Stat::PhysicalDefence);
        self.magical_defence = stats.get(Stat::MagicalDefence);
        self
    }

    fn target(&self) -> Target {
        match self.kind {
            DefenderKind::Player { .. } => Target::Player,
            DefenderKind::Npc { size, .. } => Target::Npc(size),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    /// `totalAtk × Effect@atk`.
    pub power: f64,
    pub physical_factor: f64,
    pub magical_factor: f64,
    pub damage_type: DamageType,
    pub ignore_defence_rate: f64,
    /// Factor of the targeting or its skill (`tera_assets::targeting_critical_rate`).
    pub critical_rate: f64,
    /// What the attacker's passivities and abnormalities do to the critical chance.
    pub critical_passives: CriticalPassives,
    pub direction: Direction,
}

/// Critical chance from passivities and abnormalities: the bonus is added, then the scale
/// applies to the sum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CriticalPassives {
    pub bonus: f64,
    pub scale: f64,
}

impl CriticalPassives {
    /// Both sources together: bonuses and shares add up.
    pub fn plus(self, other: Self) -> Self {
        Self {
            bonus: self.bonus + other.bonus,
            scale: (self.scale + other.scale - 1.0).max(0.0),
        }
    }

    /// The whole chance times `factor`.
    pub fn times(self, factor: f64) -> Self {
        Self {
            scale: self.scale * factor,
            ..self
        }
    }
}

impl Default for CriticalPassives {
    fn default() -> Self {
        Self {
            bonus: 0.0,
            scale: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outcome {
    pub amount: i64,
    pub critical: bool,
}

/// Uniform random source. [`SplitMix`] is the production implementation.
pub trait Roll {
    /// Value in `[0, 1)`.
    fn unit(&mut self) -> f64;

    /// Integer in `[min, max]`.
    fn between(&mut self, min: i32, max: i32) -> i32 {
        if max <= min {
            return min;
        }
        let span = f64::from(max - min + 1);
        min + (self.unit() * span).floor().min(span - 1.0) as i32
    }
}

pub struct SplitMix(pub u64);

impl Roll for SplitMix {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

pub fn critical_chance(attacker: &Attacker, defender: &Defender, hit: &Hit) -> f64 {
    let ratio = if defender.critical_resist > 0.0 {
        attacker.critical_factor / defender.critical_resist
    } else {
        0.0
    };
    let base = defender.direction_adjust[hit.direction.index()]
        * ratio
        * hit.critical_rate
        * CRITICAL_CHANCE;
    let passives = hit.critical_passives;
    (base + passives.bonus) * passives.scale + critical_level_adjust(attacker, defender)
}

/// Players gain critical chance against lower-level NPCs and lose it against higher-level ones.
/// The penalty sign for higher-level targets is inferred from the table names.
fn critical_level_adjust(attacker: &Attacker, defender: &Defender) -> f64 {
    let DefenderKind::Npc { tier, .. } = defender.kind else {
        return 0.0;
    };
    if !attacker.is_player() {
        return 0.0;
    }
    let gap = f64::from(attacker.level - defender.level);
    if gap > 0.0 {
        let weak = level_adjust("critical", "weak");
        (gap * weak.pve).min(weak.pve_max)
    } else if gap < 0.0 {
        let strong = level_adjust("critical", strong_row(tier));
        -(-gap * strong.pve).min(strong.pve_max)
    } else {
        0.0
    }
}

fn critical_power(attacker: &Attacker, defender: &Defender, critical: bool) -> f64 {
    if !critical {
        return 1.0;
    }
    let mut power = attacker.critical_power;
    if attacker.is_player() {
        power *= critical_size_rate(defender.target());
    }
    if power <= 0.0 {
        MIN_CRITICAL_POWER
    } else {
        power
    }
}

fn basic_power(attacker: &Attacker, hit: &Hit, roll: &mut impl Roll) -> f64 {
    let weapon = match attacker.kind {
        AttackerKind::Player {
            min_attack,
            max_attack,
            ..
        } => f64::from(roll.between(min_attack, max_attack)) * constant("weapon_attack_rate"),
        AttackerKind::Npc { .. } => 1.0,
    };
    weapon * hit.power * (1.0 + attacker.attack * constant("attack_stat_rate"))
}

fn combined_power(
    attacker: &Attacker,
    defender: &Defender,
    hit: &Hit,
    critical_rate: f64,
    critical: bool,
) -> f64 {
    let attack = attacker.magical_attack * hit.magical_factor
        + attacker.physical_attack * hit.physical_factor;
    let (type_power, raw_def, piercing, ignore_def) = match hit.damage_type {
        DamageType::Physical => (
            attacker.physical_critical_power,
            defender.physical_defence,
            attacker.physical_piercing,
            attacker.physical_ignore_defence,
        ),
        DamageType::Magical => (
            attacker.magical_critical_power,
            defender.magical_defence,
            attacker.magical_piercing,
            attacker.magical_ignore_defence,
        ),
        DamageType::None => (1.0, 0.0, 0.0, 0.0),
    };
    let type_power = if critical { type_power.max(1.0) } else { 1.0 };
    let type_defence = type_defence(raw_def, ignore_def, piercing);
    let defence_const = constant("type_defence_const");
    (attack * type_power / critical_rate / constant("type_attack_const"))
        * (1.0 - type_defence / (type_defence + defence_const))
}

/// The defender's physical or magical defence after the attacker's flat reduction and piercing.
///
/// Subtracts the flat reduction first and keeps the result between
/// `-max_ignore_defence` and the raw defence. Piercing then scales only a non-negative result
/// by `1 - min(piercing / (piercing + damage_penetration_const), max_damage_penetration)`.
fn type_defence(raw: f64, ignore: f64, piercing: f64) -> f64 {
    let floor = -constant("max_ignore_defence");
    let reduced = raw - ignore;
    let defence = if reduced < floor {
        floor
    } else {
        raw.min(reduced)
    };
    if defence < 0.0 {
        return defence;
    }
    let rate = (piercing / (piercing + constant("damage_penetration_const")))
        .min(constant("max_damage_penetration"));
    defence * (1.0 - rate)
}

/// Attack of a player as the client shows it: the gear's attack raised by Power.
pub fn player_attack(gear_attack: i32, power: f64) -> f32 {
    let rate = |name| constant(name) as f32;
    (power as f32 * rate("attack_stat_rate") + 1.0)
        * (gear_attack as f32 * rate("weapon_attack_rate"))
}

/// Defence of a player: the gear's defence, which itself starts at 1, raised by Endurance.
pub fn player_defence(gear_defence: i32, endurance: f64) -> f64 {
    (endurance * constant("endurance_defence_rate") + ENDURANCE_DEFENCE_BASE)
        * (f64::from(gear_defence) + 1.0)
}

pub fn defence(defender: &Defender, ignore_defence_rate: f64) -> f64 {
    let raw = match defender.kind {
        DefenderKind::Player {
            endurance,
            gear_defence,
            ..
        } => player_defence(gear_defence, endurance),
        DefenderKind::Npc { defence, .. } => defence,
    };
    let basic = raw.max(0.0).powf(constant("defence_exponent")).max(1.0);
    (basic * (1.0 - ignore_defence_rate.clamp(0.0, 1.0))).max(1.0)
}

/// Row of `combat/level_adjust.tsv` for monsters of `tier` above the player's level.
fn strong_row(tier: EnemyTier) -> &'static str {
    match tier {
        EnemyTier::Solo => "strong_solo",
        EnemyTier::LightParty => "strong_light_party",
        EnemyTier::Elite => "strong",
    }
}

/// Share the level gap adds to a hit or takes from it: attackers above their target gain damage,
/// those below lose it. Levels do not count between players.
fn level_gap(attacker: &Attacker, defender: &Defender) -> f64 {
    let strong = match (&attacker.kind, &defender.kind) {
        (AttackerKind::Player { .. }, DefenderKind::Player { .. }) => return 0.0,
        (AttackerKind::Player { .. }, DefenderKind::Npc { tier, .. }) => strong_row(*tier),
        (AttackerKind::Npc { .. }, _) => "strong",
    };
    let gap = f64::from(attacker.level - defender.level);
    let share = |enemy| {
        let adjust = level_adjust("damage", enemy);
        (gap.abs() * adjust.pve).min(adjust.pve_max)
    };
    if gap > 0.0 {
        share("weak")
    } else {
        -share(strong)
    }
}

/// Multiplier of the classes in a hit between a player and an NPC.
fn class_ratio(attacker: &Attacker, defender: &Defender) -> f64 {
    match (&attacker.kind, &defender.kind) {
        (&AttackerKind::Player { class, .. }, &DefenderKind::Npc { tier, .. }) => {
            damage_ratio(class, tier).dealt * level_balance(class, attacker.level).dealt
        }
        (&AttackerKind::Npc { tier }, &DefenderKind::Player { class, .. }) => {
            damage_ratio(class, tier).taken * level_balance(class, defender.level).taken
        }
        _ => 1.0,
    }
}

/// Damage of one hit. A hit without power deals no damage.
pub fn resolve(
    attacker: &Attacker,
    defender: &Defender,
    hit: &Hit,
    roll: &mut impl Roll,
) -> Outcome {
    if hit.power <= 0.0 {
        return Outcome {
            amount: 0,
            critical: false,
        };
    }
    let critical = critical_chance(attacker, defender, hit) > roll.unit();
    let critical_rate = critical_power(attacker, defender, critical);
    let basic = basic_power(attacker, hit, roll);
    let combined = combined_power(attacker, defender, hit, critical_rate, critical);
    let total = basic * critical_rate * (1.0 + combined);
    let amount = (total / defence(defender, hit.ignore_defence_rate)
        * (1.0 + level_gap(attacker, defender))
        * class_ratio(attacker, defender))
    .floor();
    Outcome {
        amount: if amount.is_finite() {
            (amount as i64).max(1)
        } else {
            1
        },
        critical,
    }
}

/// Damage of EP perks: their `attack` goes through the power of the skill beside that of the
/// weapon, and nothing but the defence and the level of the target changes it.
pub fn ep_damage(
    attacker: &Attacker,
    defender: &Defender,
    hit: &Hit,
    attack: f64,
    critical: bool,
) -> i64 {
    let critical = if critical {
        constant("ep_critical_power")
    } else {
        1.0
    };
    let amount = attack.max(0.0) * hit.power * critical
        / defence(defender, hit.ignore_defence_rate)
        * (1.0 + level_gap(attacker, defender))
        * class_ratio(attacker, defender);
    if amount.is_finite() { amount as i64 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Vec<f64>);

    impl Roll for Fixed {
        fn unit(&mut self) -> f64 {
            if self.0.len() > 1 {
                self.0.remove(0)
            } else {
                self.0[0]
            }
        }
    }

    fn hit(power: f64, direction: Direction) -> Hit {
        Hit {
            power,
            physical_factor: 1.2,
            magical_factor: 0.3,
            damage_type: DamageType::Physical,
            ignore_defence_rate: 0.0,
            critical_rate: 1.0,
            critical_passives: CriticalPassives::default(),
            direction,
        }
    }

    fn varkas() -> Defender {
        Defender::npc(827, 5019, 2, 30.24, NpcSize::Medium, false)
    }

    #[test]
    fn warrior_combo_against_varkas() {
        // Level 3 Warrior with a 38-attack dual sword and Combo Attack 01
        // (`totalAtk` 8.7556 × `Effect@atk` 0.5) against Varkas (def 30.24, level 2).
        let warrior = Attacker::player(0, 3, 38, 38, 0);
        let combo = hit(8.7556 * 0.5, Direction::Front);
        // 38 × 3 × (8.7556 × 0.5) × 1.58 / 30.24 = 26.07; one level above it 3% more, times 1.2
        // against a monster for one player and 1.44 up to level 22: 46.4.
        assert_eq!(
            resolve(&warrior, &varkas(), &combo, &mut Fixed(vec![0.99])),
            Outcome {
                amount: 46,
                critical: false
            }
        );
        assert_eq!(
            resolve(&warrior, &varkas(), &combo, &mut Fixed(vec![0.0])),
            Outcome {
                amount: 92,
                critical: true
            }
        );
    }

    #[test]
    fn perks_add_their_own_attack_through_the_power_of_the_skill() {
        let warrior = Attacker::player(0, 2, 38, 38, 0);
        let strike = |attack, critical| {
            ep_damage(
                &warrior,
                &varkas(),
                &hit(10.0, Direction::Front),
                attack,
                critical,
            )
        };
        // 100 x 10 / 30.24, without anything of the weapon and the type attack.
        let plain = 33.07 * class_ratio(&warrior, &varkas());
        assert_eq!(strike(100.0, false), plain as i64);
        assert!((strike(100.0, true) - (2.0 * plain) as i64).abs() <= 1);
        assert_eq!((strike(0.0, true), strike(-5.0, false)), (0, 0));
    }

    #[test]
    fn critical_chance_uses_direction_ratio_and_level_gap() {
        let warrior = Attacker::player(0, 3, 38, 38, 0);
        let front = critical_chance(&warrior, &varkas(), &hit(1.0, Direction::Front));
        let back = critical_chance(&warrior, &varkas(), &hit(1.0, Direction::Back));
        let ratio = 52.0 / 180.0 * CRITICAL_CHANCE;
        assert!((front - (ratio + 0.015)).abs() < 1e-9);
        assert!((back - (1.6 * ratio + 0.015)).abs() < 1e-9);
    }

    #[test]
    fn stronger_monsters_lower_the_critical_chance_by_their_tier() {
        let warrior = Attacker::player(0, 60, 38, 38, 0);
        // The same monster, ten levels above the player and on its level.
        let lost = |zone, template, elite| {
            let chance = |level| {
                let monster = Defender::npc(zone, template, level, 1.0, NpcSize::Medium, elite);
                critical_chance(&warrior, &monster, &hit(1.0, Direction::Front))
            };
            chance(60) - chance(70)
        };
        // Bahaar is elite, the second one is for a light party, the third for one player.
        for (zone, template, elite, share) in [
            (444, 2000, true, 0.05),
            (3, 10, true, 0.025),
            (7, 1000, true, 0.025),
            (827, 5019, false, 0.025),
        ] {
            let lost = lost(zone, template, elite);
            assert!((lost - share).abs() < 1e-9, "{zone}:{template} {lost}");
        }
    }

    #[test]
    fn npc_type_stats_enter_both_directions() {
        // Nightmare Undying Warlord: 1,200,000 physical attack, 90,000 of either defence. A
        // Warrior takes 1.34 times the damage of elite monsters.
        let strike = |physical, magical, damage_type| Hit {
            physical_factor: physical,
            magical_factor: magical,
            damage_type,
            ..hit(1_000.0, Direction::Front)
        };
        let never = || Fixed(vec![0.99]);
        let warlord = Attacker::npc(3203, 1000, 70, 0.0, true);
        let mut armour = crate::stat_sheet::StatSheet::default();
        armour.set(crate::stat_sheet::Stat::PhysicalDefence, 100_000.0);
        let bare = Defender::player(0, 70, 0, 0);
        let armoured = bare.with_type_stats(&armour);
        let taken = |defender: &Defender, strike| {
            let outcome = resolve(&warlord, defender, &strike, &mut never());
            outcome.amount as f64 * defence(defender, 0.0) / 1_340.0
        };
        let near = |value: f64, expected: f64| {
            assert!((value - expected).abs() < 2e-3, "{value} for {expected}");
        };
        // 1 + 12 x factor, halved by as much defence as the constant, of the skill's own type.
        near(taken(&bare, strike(1.0, 1.0, DamageType::Physical)), 13.0);
        near(
            taken(&armoured, strike(1.0, 1.0, DamageType::Physical)),
            7.0,
        );
        near(taken(&armoured, strike(0.5, 1.0, DamageType::Magical)), 7.0);
        near(taken(&armoured, strike(1.0, 1.0, DamageType::None)), 13.0);

        // Ventarun's 900,000 count 1.2 times in a critical hit, whose own power does not raise
        // them: 1.2 + 9 x 1.2.
        let ventarun = Attacker::npc(3034, 1000, 70, 0.0, true);
        for (roll, expected) in [(0.99, 10.0), (0.0, ventarun.critical_power + 9.0 * 1.2)] {
            let blow = strike(1.0, 1.0, DamageType::Physical);
            let outcome = resolve(&ventarun, &bare, &blow, &mut Fixed(vec![roll]));
            near(
                outcome.amount as f64 * defence(&bare, 0.0) / 1_340.0,
                expected,
            );
        }

        // A player's 100,000 x 1.35 counts for 1.35 without resistance, for 1.35 / 1.9 with it.
        let mut weapon = crate::stat_sheet::StatSheet::default();
        weapon.set(crate::stat_sheet::Stat::PhysicalAttack, 100_000.0);
        let warrior = Attacker::player(0, 70, 1_000, 1_000, 0).with_type_stats(&weapon);
        let dealt = |zone, template| {
            let monster = Defender::npc(zone, template, 70, 1.0, NpcSize::Large, true);
            let blow = strike(1.35, 1.0, DamageType::Physical);
            resolve(&warrior, &monster, &blow, &mut never()).amount as f64
                / (1_000.0 * 3.0 * 1_000.0 * 1.58)
        };
        near(dealt(1, 1), 2.35);
        near(dealt(3203, 1000), 1.0 + 1.35 / 1.9);
    }

    #[test]
    fn npc_hits_use_npc_attack_and_player_endurance_defence() {
        // Varkas `Stat@atk` 70 with a `totalAtk` 3393.57 hit against a Warrior wearing 88 defence.
        let attacker = Attacker::npc(827, 5019, 2, 70.0, false);
        let warrior = Defender::player(0, 3, 88, 0);
        assert!((defence(&warrior, 0.0) - 1.3 * 89.0).abs() < 1e-9);
        let outcome = resolve(
            &attacker,
            &warrior,
            &hit(3393.57, Direction::Front),
            &mut Fixed(vec![0.99]),
        );
        // 3393.57 × 1.7 / 115.7 = 49.86, less 3% from one level below, times 1.22 = 59.006
        assert_eq!(
            outcome,
            Outcome {
                amount: 59,
                critical: false
            }
        );
    }

    #[test]
    fn levels_and_classes_adjust_a_finished_hit() {
        const WARRIOR: i32 = 0;
        const PRIEST: i32 = 6;
        let player = |class, level| {
            (
                Attacker::player(class, level, 1, 1, 0),
                Defender::player(class, level, 0, 0),
            )
        };
        // An elite boss, a light party monster and one for a single player.
        let npc = |(zone, template, elite), level| {
            (
                Attacker::npc(zone, template, level, 0.0, elite),
                Defender::npc(zone, template, level, 1.0, NpcSize::Large, elite),
            )
        };
        let (boss, party, lone) = ((444, 2000, true), (3, 10, true), (444, 2000, false));
        let ratio = |(attacker, _): (Attacker, Defender), (_, defender): (Attacker, Defender)| {
            (1.0 + level_gap(&attacker, &defender)) * class_ratio(&attacker, &defender)
        };
        let warrior = player(WARRIOR, 70);
        for (value, expected) in [
            // A boss three levels above hits 9% harder and takes 9% less.
            (ratio(npc(boss, 73), warrior), 1.34 * 1.09),
            (ratio(warrior, npc(boss, 73)), 0.91),
            (ratio(warrior, npc(lone, 70)), 1.2),
            (ratio(player(PRIEST, 70), npc(boss, 70)), 1.8),
            (ratio(player(PRIEST, 70), npc(party, 70)), 6.0),
            (ratio(player(PRIEST, 70), npc(lone, 70)), 4.5),
            // Low levels: a Warrior deals 1.44 times as much until 22.
            (ratio(player(WARRIOR, 20), npc(lone, 20)), 1.2 * 1.44),
            // A Berserker of level 20 takes 1.3 times as much.
            (ratio(npc(lone, 20), player(3, 20)), 1.27 * 1.3),
            // The gap counts for at most 80%.
            (ratio(warrior, npc(lone, 1)), 1.2 * 1.8),
            (ratio(npc(lone, 1), warrior), 1.22 * 0.2),
            // NPCs among themselves know only levels, players neither.
            (ratio(npc(lone, 30), npc(boss, 40)), 0.7),
            (ratio(npc(boss, 40), npc(lone, 30)), 1.3),
            (ratio(warrior, player(PRIEST, 20)), 1.0),
            (ratio(player(PRIEST, 20), warrior), 1.0),
        ] {
            assert!((value - expected).abs() < 1e-9, "{value} for {expected}");
        }
    }

    #[test]
    fn powerless_hits_and_directions() {
        let warrior = Attacker::player(0, 1, 10, 20, 0);
        let npc = Defender::npc(0, 0, 1, 10.0, NpcSize::Small, false);
        assert_eq!(
            resolve(
                &warrior,
                &npc,
                &hit(0.0, Direction::Front),
                &mut SplitMix(1)
            )
            .amount,
            0
        );
        assert_eq!(
            Direction::from_positions([0.0; 3], 0, [100.0, 0.0, 0.0]),
            Direction::Front
        );
        assert_eq!(
            Direction::from_positions([0.0; 3], 0, [-100.0, 0.0, 0.0]),
            Direction::Back
        );
        assert_eq!(
            Direction::from_positions([0.0; 3], 0, [0.0, 100.0, 0.0]),
            Direction::Side
        );
    }

    #[test]
    fn quadrants_meet_at_an_eighth_of_a_turn() {
        // The attacker stands toward heading 0; the defender turns away from it.
        let side = |heading| Direction::from_positions([0.0; 3], heading, [100.0, 0.0, 0.0]);
        for sign in [-1, 1] {
            assert_eq!(side(sign * 0x1fff), Direction::Front);
            assert_eq!(side(sign * 0x2000), Direction::Side);
            assert_eq!(side(sign * 0x5fff), Direction::Side);
            assert_eq!(side(sign * 0x6000), Direction::Back);
        }
        assert_eq!(side(i16::MIN), Direction::Back);
        assert_eq!(turn_to([0.0; 3], 0, [-1.0, 0.0, 0.0]), 32_767);
    }

    #[test]
    fn flat_reduction_precedes_piercing_and_negative_defence_is_not_pierced() {
        // 50,000 - 5,000 = 45,000, then 10,000 piercing halves it.
        assert!((type_defence(50_000.0, 5_000.0, 10_000.0) - 22_500.0).abs() < 1e-6);
        // A reduction below zero keeps the negative value and skips piercing.
        assert!((type_defence(1_000.0, 5_000.0, 10_000.0) + 4_000.0).abs() < 1e-6);
        // The floor is -max_ignore_defence and a negative reduction never raises defence.
        assert!((type_defence(0.0, 1.0e9, 0.0) + constant("max_ignore_defence")).abs() < 1e-6);
        assert!((type_defence(100.0, -50.0, 0.0) - 100.0).abs() < 1e-6);
        // Piercing is capped at max_damage_penetration.
        let capped = 1.0 - constant("max_damage_penetration");
        assert!((type_defence(1_000.0, 0.0, 1.0e9) - 1_000.0 * capped).abs() < 1e-3);
    }

    #[test]
    fn physical_amplification_piercing_and_ignore_defence_raise_damage() {
        let mut sheet = crate::stat_sheet::player_base(0, 65, &Default::default());
        let base_attacker = Attacker::player(0, 65, 100, 100, 0).with_stats(&sheet);
        let mut target_sheet = crate::stat_sheet::StatSheet::default();
        target_sheet.set(crate::stat_sheet::Stat::PhysicalDefence, 50_000.0);
        let defender = Defender::player(0, 65, 500, 0).with_stats(&target_sheet);
        let strike = hit(100.0, Direction::Back);
        let base_dmg = resolve(&base_attacker, &defender, &strike, &mut Fixed(vec![0.99])).amount;

        let effects = [
            tera_datacenter::StatEffect {
                kind: 1001,
                method: 2,
                value: 20_000.0,
                stat_link: None,
            },
            tera_datacenter::StatEffect {
                kind: 1007,
                method: 2,
                value: 10_000.0,
                stat_link: None,
            },
            tera_datacenter::StatEffect {
                kind: 1009,
                method: 2,
                value: 5_000.0,
                stat_link: None,
            },
            tera_datacenter::StatEffect {
                kind: 19,
                method: 2,
                value: 0.5,
                stat_link: None,
            },
        ];
        let own = sheet;
        sheet.apply(&own, effects.iter().map(|e| (e, 1)));
        let boosted = Attacker::player(0, 65, 100, 100, 0).with_stats(&sheet);
        let boosted_dmg = resolve(&boosted, &defender, &strike, &mut Fixed(vec![0.99])).amount;
        assert!(boosted_dmg > base_dmg);

        let base_crit = resolve(&base_attacker, &defender, &strike, &mut Fixed(vec![0.0])).amount;
        let boosted_crit = resolve(&boosted, &defender, &strike, &mut Fixed(vec![0.0])).amount;
        assert!(boosted_crit > base_crit);
    }
}
