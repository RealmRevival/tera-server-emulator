// SPDX-License-Identifier: AGPL-3.0-only

//! Typed identifiers for TERA abnormality and passivity effects.
//!
//! Replaces raw numeric effect IDs in the catalog extractor and runtime with named enum variants,
//! and exposes the canonical catalog for `tera-codegen progress` (`docs/COMBAT_REGISTRY.md`).

/// Total distinct `AbnormalityEffect@type` IDs authored in the historical `Abnormality.xml` sheet.
pub const ABNORMALITY_EFFECT_TYPES_TOTAL: usize = 213;

/// Total distinct `Passive@type` IDs authored across the historical `Passivity_*.xml` sheets.
pub const PASSIVITY_EFFECT_TYPES_TOTAL: usize = 154;

/// Known `AbnormalityEffect@type` values used by the emulator or tracked for implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum AbnormalityEffectType {
    MaxHp = 1,
    MaxMp = 2,
    Power = 3,
    Endurance = 4,
    MoveSpeed = 5,
    CritFactor = 6,
    CritResist = 7,
    ImpactFactor = 8,
    BalanceFactor = 9,
    CritPower = 19,
    /// Threat the holder's attacks generate.
    Threat = 20,
    /// Attack speed of every skill (45 lowers the same stat).
    AttackSpeed = 24,
    CombatMoveSpeed = 25,
    MoveSpeedPercent = 27,
    /// Multiplies how far skill stages move the holder; slows author it next to their run-speed cut.
    SkillMoveRate = 28,
    /// Full-charge and overcharge bonuses.
    ChargeBoost = 29,
    Condition = 30,
    GatheringSkill = 31,
    /// Lowers attack speed through the same stat as 24.
    AttackSpeedCut = 45,
    /// HP change per tick (`method` 3: fraction of maximum, 2: flat); negative values drain.
    PeriodicHpChange = 51,
    /// MP change per tick, with the same methods as HP.
    PeriodicMpChange = 52,
    /// Stamina (class resource) change per tick.
    PeriodicStaminaChange = 53,
    /// Multiplies the damage the holder takes: `0` makes it invulnerable, `1.2` adds 20%.
    DamageTaken = 104,
    /// Multiplies the healing the holder receives.
    HealReceived = 105,
    /// Multiplies the damage the holder deals (`method` 3), e.g. potions of power and glyphs.
    DamageDealtMultiplier = 162,
    /// Multiplies the cooldown of the skills in the abnormality's `bySkillCategory`.
    SkillCooldown = 208,
    /// Forbids the skills of the abnormality's `bySkillCategory`, or every skill (silence).
    Restraint = 210,
    Stun = 211,
    /// HP change when the abnormality finishes; a large negative amount kills the holder.
    HpChange = 221,
    /// Applies the abnormality named by its value when this one runs its course.
    ApplyAbnormality = 223,
    /// Absorbs incoming damage up to a flat pool before HP drops.
    Shield = 227,
    /// Attack speed of the skill categories the abnormality names (chained and basic attacks).
    SkillAttackSpeed = 235,
    /// An abnormality without effect of its own: shown, held and checked by conditions.
    Marker = 241,
    /// Immunity to damage, reactions or abnormalities (`method` selects which). NPCs holding
    /// it take no damage, as the Argon Predator during its argon spike phase (`99000085`).
    Immunity = 245,
    StackTrigger = 248,
    /// Ends the abnormality named by its value when this one finishes.
    EndAbnormality = 264,
    AwakeningStat = 335,
}

impl AbnormalityEffectType {
    /// Every catalogued abnormality effect variant, in numeric ID order.
    pub const ALL: &'static [Self] = &[
        Self::MaxHp,
        Self::MaxMp,
        Self::Power,
        Self::Endurance,
        Self::MoveSpeed,
        Self::CritFactor,
        Self::CritResist,
        Self::ImpactFactor,
        Self::BalanceFactor,
        Self::CritPower,
        Self::Threat,
        Self::AttackSpeed,
        Self::CombatMoveSpeed,
        Self::MoveSpeedPercent,
        Self::SkillMoveRate,
        Self::ChargeBoost,
        Self::Condition,
        Self::GatheringSkill,
        Self::AttackSpeedCut,
        Self::PeriodicHpChange,
        Self::PeriodicMpChange,
        Self::PeriodicStaminaChange,
        Self::DamageTaken,
        Self::HealReceived,
        Self::DamageDealtMultiplier,
        Self::SkillCooldown,
        Self::Restraint,
        Self::Stun,
        Self::HpChange,
        Self::ApplyAbnormality,
        Self::Shield,
        Self::SkillAttackSpeed,
        Self::Marker,
        Self::Immunity,
        Self::StackTrigger,
        Self::EndAbnormality,
        Self::AwakeningStat,
    ];

    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(Self::MaxHp),
            2 => Some(Self::MaxMp),
            3 => Some(Self::Power),
            4 => Some(Self::Endurance),
            5 => Some(Self::MoveSpeed),
            6 => Some(Self::CritFactor),
            7 => Some(Self::CritResist),
            8 => Some(Self::ImpactFactor),
            9 => Some(Self::BalanceFactor),
            19 => Some(Self::CritPower),
            20 => Some(Self::Threat),
            24 => Some(Self::AttackSpeed),
            25 => Some(Self::CombatMoveSpeed),
            27 => Some(Self::MoveSpeedPercent),
            28 => Some(Self::SkillMoveRate),
            29 => Some(Self::ChargeBoost),
            30 => Some(Self::Condition),
            31 => Some(Self::GatheringSkill),
            45 => Some(Self::AttackSpeedCut),
            51 => Some(Self::PeriodicHpChange),
            52 => Some(Self::PeriodicMpChange),
            53 => Some(Self::PeriodicStaminaChange),
            104 => Some(Self::DamageTaken),
            105 => Some(Self::HealReceived),
            162 => Some(Self::DamageDealtMultiplier),
            208 => Some(Self::SkillCooldown),
            210 => Some(Self::Restraint),
            211 => Some(Self::Stun),
            221 => Some(Self::HpChange),
            223 => Some(Self::ApplyAbnormality),
            227 => Some(Self::Shield),
            235 => Some(Self::SkillAttackSpeed),
            241 => Some(Self::Marker),
            245 => Some(Self::Immunity),
            248 => Some(Self::StackTrigger),
            264 => Some(Self::EndAbnormality),
            335 => Some(Self::AwakeningStat),
            _ => None,
        }
    }

    pub const fn id(self) -> i32 {
        self as i32
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::MaxHp => "MaxHp",
            Self::MaxMp => "MaxMp",
            Self::Power => "Power",
            Self::Endurance => "Endurance",
            Self::MoveSpeed => "MoveSpeed",
            Self::CritFactor => "CritFactor",
            Self::CritResist => "CritResist",
            Self::ImpactFactor => "ImpactFactor",
            Self::BalanceFactor => "BalanceFactor",
            Self::CritPower => "CritPower",
            Self::Threat => "Threat",
            Self::AttackSpeed => "AttackSpeed",
            Self::CombatMoveSpeed => "CombatMoveSpeed",
            Self::MoveSpeedPercent => "MoveSpeedPercent",
            Self::SkillMoveRate => "SkillMoveRate",
            Self::ChargeBoost => "ChargeBoost",
            Self::Condition => "Condition",
            Self::GatheringSkill => "GatheringSkill",
            Self::AttackSpeedCut => "AttackSpeedCut",
            Self::PeriodicHpChange => "PeriodicHpChange",
            Self::PeriodicMpChange => "PeriodicMpChange",
            Self::PeriodicStaminaChange => "PeriodicStaminaChange",
            Self::DamageTaken => "DamageTaken",
            Self::HealReceived => "HealReceived",
            Self::DamageDealtMultiplier => "DamageDealtMultiplier",
            Self::SkillCooldown => "SkillCooldown",
            Self::Restraint => "Restraint",
            Self::Stun => "Stun",
            Self::HpChange => "HpChange",
            Self::ApplyAbnormality => "ApplyAbnormality",
            Self::Shield => "Shield",
            Self::SkillAttackSpeed => "SkillAttackSpeed",
            Self::Marker => "Marker",
            Self::Immunity => "Immunity",
            Self::StackTrigger => "StackTrigger",
            Self::EndAbnormality => "EndAbnormality",
            Self::AwakeningStat => "AwakeningStat",
        }
    }

    /// Whether the runtime currently evaluates this abnormality effect.
    pub const fn implemented(self) -> bool {
        matches!(
            self,
            Self::MaxHp
                | Self::MaxMp
                | Self::Power
                | Self::Endurance
                | Self::CritFactor
                | Self::CritResist
                | Self::ImpactFactor
                | Self::BalanceFactor
                | Self::AttackSpeed
                | Self::AttackSpeedCut
                | Self::DamageTaken
                | Self::DamageDealtMultiplier
                | Self::Stun
                | Self::ApplyAbnormality
                | Self::EndAbnormality
                | Self::HpChange
                | Self::Marker
                | Self::SkillCooldown
                | Self::SkillMoveRate
                | Self::Restraint
                | Self::MoveSpeed
                | Self::CombatMoveSpeed
                | Self::MoveSpeedPercent
                | Self::PeriodicHpChange
                | Self::PeriodicMpChange
                | Self::Shield
                | Self::SkillAttackSpeed
                | Self::StackTrigger
                | Self::Immunity
        )
    }
}

/// Known `Passive@type` values used by class passives, crests, and equipment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum PassivityEffectType {
    MaxHp = 1,
    MaxMp = 2,
    Power = 3,
    Endurance = 4,
    /// Run speed before the peace or combat bonus.
    RunSpeed = 5,
    CritFactor = 6,
    CritResist = 7,
    ImpactFactor = 8,
    BalanceFactor = 9,
    /// Run speed added in combat.
    CombatRunSpeed = 17,
    /// Run speed added out of combat (the class speed passives).
    PeaceRunSpeed = 18,
    SkillCooldownScale = 71,
    SkillMpCostDelta = 72,
    SkillCooldownReset = 76,
    /// Multiplies damage taken under the condition (frontal hits, HP above a share).
    IncomingDamageRate = 102,
    DamageReduction = 109,
    PvpDamage = 113,
    /// Multiplies damage dealt to the targets the condition names.
    DamageBonus = 152,
    SkillCritRateMultiplier = 155,
    /// Refers to another skill, passivity or abnormality by its value.
    LinkedEffect = 156,
    ApplyAbnormalityOnHit = 157,
    SkillPower = 161,
    HealPower = 168,
    AirTargetCritMultiplier = 179,
    StaminaRecoveryOnHit = 183,
    RunemarkOrEdgeStack = 193,
    CritPowerScale = 194,
    SkillAbnormalityTrigger = 209,
    ComboHotkeyTrigger = 247,
}

impl PassivityEffectType {
    /// Every catalogued passivity effect variant, in numeric ID order.
    pub const ALL: &'static [Self] = &[
        Self::MaxHp,
        Self::MaxMp,
        Self::Power,
        Self::Endurance,
        Self::RunSpeed,
        Self::CritFactor,
        Self::CritResist,
        Self::ImpactFactor,
        Self::BalanceFactor,
        Self::CombatRunSpeed,
        Self::PeaceRunSpeed,
        Self::SkillCooldownScale,
        Self::SkillMpCostDelta,
        Self::SkillCooldownReset,
        Self::IncomingDamageRate,
        Self::DamageReduction,
        Self::PvpDamage,
        Self::DamageBonus,
        Self::SkillCritRateMultiplier,
        Self::LinkedEffect,
        Self::ApplyAbnormalityOnHit,
        Self::SkillPower,
        Self::HealPower,
        Self::AirTargetCritMultiplier,
        Self::StaminaRecoveryOnHit,
        Self::RunemarkOrEdgeStack,
        Self::CritPowerScale,
        Self::SkillAbnormalityTrigger,
        Self::ComboHotkeyTrigger,
    ];

    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(Self::MaxHp),
            2 => Some(Self::MaxMp),
            3 => Some(Self::Power),
            4 => Some(Self::Endurance),
            5 => Some(Self::RunSpeed),
            6 => Some(Self::CritFactor),
            7 => Some(Self::CritResist),
            8 => Some(Self::ImpactFactor),
            9 => Some(Self::BalanceFactor),
            17 => Some(Self::CombatRunSpeed),
            18 => Some(Self::PeaceRunSpeed),
            71 => Some(Self::SkillCooldownScale),
            72 => Some(Self::SkillMpCostDelta),
            76 => Some(Self::SkillCooldownReset),
            102 => Some(Self::IncomingDamageRate),
            109 => Some(Self::DamageReduction),
            113 => Some(Self::PvpDamage),
            152 => Some(Self::DamageBonus),
            155 => Some(Self::SkillCritRateMultiplier),
            156 => Some(Self::LinkedEffect),
            157 => Some(Self::ApplyAbnormalityOnHit),
            161 => Some(Self::SkillPower),
            168 => Some(Self::HealPower),
            179 => Some(Self::AirTargetCritMultiplier),
            183 => Some(Self::StaminaRecoveryOnHit),
            193 => Some(Self::RunemarkOrEdgeStack),
            194 => Some(Self::CritPowerScale),
            209 => Some(Self::SkillAbnormalityTrigger),
            247 => Some(Self::ComboHotkeyTrigger),
            _ => None,
        }
    }

    pub const fn id(self) -> i32 {
        self as i32
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::MaxHp => "MaxHp",
            Self::MaxMp => "MaxMp",
            Self::Power => "Power",
            Self::Endurance => "Endurance",
            Self::RunSpeed => "RunSpeed",
            Self::CritFactor => "CritFactor",
            Self::CritResist => "CritResist",
            Self::ImpactFactor => "ImpactFactor",
            Self::BalanceFactor => "BalanceFactor",
            Self::CombatRunSpeed => "CombatRunSpeed",
            Self::PeaceRunSpeed => "PeaceRunSpeed",
            Self::SkillCooldownScale => "SkillCooldownScale",
            Self::SkillMpCostDelta => "SkillMpCostDelta",
            Self::SkillCooldownReset => "SkillCooldownReset",
            Self::IncomingDamageRate => "IncomingDamageRate",
            Self::DamageReduction => "DamageReduction",
            Self::PvpDamage => "PvpDamage",
            Self::DamageBonus => "DamageBonus",
            Self::SkillCritRateMultiplier => "SkillCritRateMultiplier",
            Self::LinkedEffect => "LinkedEffect",
            Self::ApplyAbnormalityOnHit => "ApplyAbnormalityOnHit",
            Self::SkillPower => "SkillPower",
            Self::HealPower => "HealPower",
            Self::AirTargetCritMultiplier => "AirTargetCritMultiplier",
            Self::StaminaRecoveryOnHit => "StaminaRecoveryOnHit",
            Self::RunemarkOrEdgeStack => "RunemarkOrEdgeStack",
            Self::CritPowerScale => "CritPowerScale",
            Self::SkillAbnormalityTrigger => "SkillAbnormalityTrigger",
            Self::ComboHotkeyTrigger => "ComboHotkeyTrigger",
        }
    }

    /// Whether the runtime currently evaluates this passivity effect.
    pub const fn implemented(self) -> bool {
        matches!(
            self,
            Self::MaxHp
                | Self::MaxMp
                | Self::Power
                | Self::Endurance
                | Self::CritFactor
                | Self::CritResist
                | Self::ImpactFactor
                | Self::BalanceFactor
                | Self::RunSpeed
                | Self::CombatRunSpeed
                | Self::PeaceRunSpeed
                | Self::IncomingDamageRate
                | Self::DamageBonus
                | Self::SkillPower
                | Self::SkillCooldownScale
                | Self::SkillMpCostDelta
                | Self::SkillCooldownReset
                | Self::SkillCritRateMultiplier
        )
    }
}
