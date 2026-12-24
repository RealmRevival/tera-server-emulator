// SPDX-License-Identifier: AGPL-3.0-only

//! Typed identifiers for TERA abnormality and passivity effects.
//!
//! Replaces raw numeric effect IDs in the catalog extractor and runtime with named enum variants,
//! and exposes the canonical catalog for `tera-codegen progress` (`docs/COMBAT_REGISTRY.md`).

/// Total distinct `AbnormalityEffect@type` IDs tracked in `assets/game/coverage`.
pub const ABNORMALITY_EFFECT_TYPES_TOTAL: usize = 213;

/// Total distinct `Passive@type` IDs tracked in `assets/game/coverage`.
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
    /// Resistance to weakening effects.
    WeakeningResist = 14,
    /// Resistance to periodic damage.
    PeriodicResist = 15,
    /// Resistance to stuns and other loss of control.
    StunResist = 16,
    /// All three resistances (14, 15 and 16) at once.
    DebuffResist = 18,
    CritPower = 19,
    /// Threat the holder's attacks generate.
    Threat = 20,
    /// Experience for kills.
    HuntingExp = 23,
    /// Attack speed of every skill (45 lowers the same stat).
    AttackSpeed = 24,
    CombatMoveSpeed = 25,
    /// Multiplies the time a piece of crafting takes.
    CraftingTime = 26,
    MoveSpeedPercent = 27,
    /// Multiplies how far skill stages move the holder; slows author it next to their run-speed cut.
    SkillMoveRate = 28,
    /// Full-charge and overcharge bonuses.
    ChargeBoost = 29,
    Condition = 30,
    GatheringSkill = 31,
    /// Multiplies the recovery or decay of the class resource; `0` stops it.
    StaminaRecovery = 33,
    /// Multiplies the time gathering takes.
    GatheringTime = 35,
    /// Added to the critical power of the holder's hits on monsters.
    MonsterCritPower = 36,
    /// Gold picked up from monsters.
    MonsterGold = 40,
    /// Gold of quests.
    QuestGold = 41,
    /// Reputation points, but not those of battlegrounds.
    Reputation = 42,
    /// How fast its holder flies, as a multiple of what its mount does.
    FlightSpeed = 44,
    /// Lowers attack speed through the same stat as 24.
    AttackSpeedCut = 45,
    /// Skill polishing experience. The client data repeats it once for each source.
    PolishingExp = 47,
    /// HP change per tick (`method` 3: fraction of maximum, 2: flat); negative values drain.
    PeriodicHpChange = 51,
    /// MP change per tick, with the same methods as HP.
    PeriodicMpChange = 52,
    /// Stamina (class resource) change per tick.
    PeriodicStaminaChange = 53,
    /// Gives the party around its holder an abnormality at every beat.
    PartyPulse = 64,
    /// The same as 64.
    AlliesPulse = 66,
    /// The same as 64.
    GroupPulse = 67,
    /// Changes the chance of staggers and knockdowns of its holder.
    ReactionTaken = 103,
    /// Multiplies the damage the holder takes: `0` makes it invulnerable, `1.2` adds 20%.
    DamageTaken = 104,
    /// Multiplies the healing the holder receives.
    HealReceived = 105,
    /// Points against the damage of other players, as those of passivity 113.
    PvpDefence = 108,
    /// Multiplies the damage a block of the holder absorbs (`method` 3).
    BlockValue = 113,
    /// HP of the holder with each target that a skill in `bySkillCategory` strikes.
    HpOnHit = 151,
    /// Multiplies the damage the holder deals (`method` 3), e.g. potions of power and glyphs.
    DamageDealtMultiplier = 162,
    /// Multiplies the healing by the skills of its holder.
    HealingGiven = 164,
    /// Critical chance of the holder's hits: `method` 2 adds, 3 is a share.
    CritChance = 167,
    /// Points for the damage to other players, as those of passivity 176.
    PvpAttack = 168,
    /// Ends the cooldown of the skills in category `value`, for another skill of a glyph.
    LinkedCooldownReset = 169,
    /// Each hit of the holder changes its class resource: `method` 3 by a share of the maximum,
    /// where 0 takes all.
    ResourceOnHit = 153,
    /// The holder is larger by this share, and so is what its skills reach.
    BodyScale = 259,
    /// Changes the cooldowns that run in the skill categories of the abnormality by `value`
    /// milliseconds (`method` 2), once when it begins.
    CooldownCut = 318,
    /// The holder does not die, but owes what would have killed it until this ends.
    PostponedDeath = 328,
    /// Takes hits up to `value`, and the one that uses it up as a whole.
    GreatShield = 337,
    /// Factor on the hatred that attacks of the holder draw, less one: 3 trebles it.
    HatredFactor = 171,
    /// A hit that the holder blocks gives it abnormality `value`.
    OnBlock = 182,
    /// Runemarks that a strike adds besides its own. With 0 a strike without any still takes
    /// along those its Valkyrie holds.
    RunemarkGain = 172,
    /// Monsters do not notice the holder, and nothing it does draws their hatred.
    Unnoticed = 216,
    /// A blow for less than the maximum HP of the holder leaves it one HP.
    LastStand = 275,
    /// Class resource when it begins.
    StaminaAtOnce = 181,
    /// No recovery of HP (method 1) or MP (method 2).
    RecoveryBlock = 202,
    /// An infusion of noctenium strengthens skills and takes its item for it.
    Noctenium = 203,
    /// Multiplies the cooldown of the skills in the abnormality's `bySkillCategory`.
    SkillCooldown = 208,
    /// Unlocks the locked skill categories the abnormality names.
    SkillUnlock = 209,
    /// Forbids the skills of the abnormality's `bySkillCategory`, or every skill (silence).
    Restraint = 210,
    Stun = 211,
    /// Turns its holder to stone: it drops what it does and stands.
    Petrify = 212,
    /// HP change when the abnormality finishes; a large negative amount kills the holder.
    HpChange = 221,
    /// Applies the abnormality named by its value when this one ends.
    ApplyAbnormality = 223,
    /// Gives the abnormality named by its value to the party around its holder.
    PartyAura = 226,
    /// Absorbs incoming damage up to a flat pool before HP drops.
    Shield = 227,
    /// Absorbs incoming damage up to a flat pool, after a shield, and costs MP for it.
    ManaBarrier = 228,
    /// Offers its holder a resurrection when it dies, with a share of its HP and, by method 1,
    /// of its MP.
    Rebirth = 229,
    /// MP cost of the skills in the abnormality's `bySkillCategory`; the newest one counts.
    SkillMpCost = 230,
    /// Makes its holder drop what it does and run; the value is how far before it turns.
    Fear = 232,
    /// Whoever gives it takes a share of the damage of its holder.
    DamageShared = 233,
    /// Keeps away the debuffs of the category its value names, or all of them (`0`).
    CategoryImmunity = 234,
    /// Attack speed of the skill categories the abnormality names (chained and basic attacks).
    SkillAttackSpeed = 235,
    /// Speeds up the charging of the skills in `bySkillCategory`.
    SkillChargeSpeed = 236,
    /// Saves one crystal of a dying holder and loses a stack by it (crystalbind).
    CrystalWard = 237,
    /// Class resource cost of the skills in the abnormality's `bySkillCategory` (`method` 2 adds).
    SkillStaminaCost = 239,
    /// An abnormality without effect of its own: shown, held and checked by conditions.
    Marker = 241,
    /// Immunities, one per bit of `method`: 1 attacks, 2 damage, 4 abnormalities, 8 debuffs,
    /// 16 reactions and loss of control, 64 damage of hits.
    Immunity = 245,
    /// Puts its holder into a reaction: it drops what it does and stands.
    ForcedReaction = 246,
    /// Applies the abnormality named by its value at a stack count of this one.
    StackTrigger = 248,
    /// Keeps every crystal of a dying holder whole.
    CrystalImmunity = 249,
    /// The number of targets does not weaken the hits of the holder: its value stands instead of
    /// that share, and may grow with every further target.
    Undivided = 253,
    /// Chance of loot, averaged over the party that made the kill.
    LootChance = 255,
    /// Changes the HP of its holder when it begins or is renewed.
    HpAtOnce = 260,
    /// Starts or ends the cooldown of the skills in category `value`
    /// (`combat/abnormality_cooldowns.tsv`).
    SkillCooldownReset = 261,
    /// Class resource when it ends.
    StaminaOnEnd = 262,
    /// Falls cost its holder nothing.
    FallImmunity = 278,
    /// Brings the abnormality named by its value along with this one.
    Companion = 264,
    /// Class resource the holder gets when it begins.
    StaminaGain = 280,
    /// Noctenium strengthens the skills of its holder and takes nothing.
    FreeNoctenium = 282,
    /// Its holder blocks with every skill of the categories it names.
    BlocksWithSkills = 283,
    /// Experience for enhancement points.
    EpExp = 289,
    /// Takes debuffs up to a level off its holder.
    Cleanse = 290,
    /// Hits of the holder count as hits from behind: on everyone (`method` 0), monsters (1) or
    /// players (2).
    StrikeFromBehind = 316,
    /// The bonuses of noctenium are those of the variation `value`.
    NocteniumVariation = 317,
    /// A stun that also stops what runs by itself.
    HeavyStun = 340,
    /// Lets a Sorcerer hold all three elements at once.
    ThreeElements = 351,
    /// Gives the abnormality `value` to whoever puts it on somebody.
    ForCaster = 352,
    /// Its end uses up the elements of the Sorcerer.
    ElementsReady = 354,
    /// One side of a monster is weak against the holder's skills of category `value`.
    WeakDirection = 357,
    /// Chance of better fish (`fishing/bonuses.tsv`).
    FishingChance = 358,
    /// Multiplies how long a fish takes to be caught without playing.
    FishingTime = 359,
    /// Multiplies the wait for a bite.
    BiteWait = 360,
    /// Level of the fishing minigame.
    FishingGameLevel = 361,
    /// The bait on the hook.
    Bait = 362,
    /// Hundredths of a second that a tool takes off gathering (`gathering/tools.tsv`).
    GatheringTool = 364,
    /// Runs in dungeons cost its holder no adventure coins.
    FreeDungeonEntry = 367,
    AwakeningStat = 335,
    /// Physical amplification (flat or percent).
    PhysicalAttack = 1001,
    /// Magical amplification (flat or percent).
    MagicalAttack = 1002,
    /// Physical resistance (flat or percent).
    PhysicalDefence = 1003,
    /// Magical resistance (flat or percent).
    MagicalDefence = 1004,
    /// Physical critical power bonus.
    PhysicalCritPower = 1005,
    /// Magical critical power bonus.
    MagicalCritPower = 1006,
    /// Physical resistance piercing.
    PhysicalPiercing = 1007,
    /// Magical resistance piercing.
    MagicalPiercing = 1008,
    /// Flat physical resistance reduction.
    PhysicalIgnoreDefence = 1009,
    /// Flat magical resistance reduction.
    MagicalIgnoreDefence = 1010,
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
        Self::WeakeningResist,
        Self::PeriodicResist,
        Self::StunResist,
        Self::DebuffResist,
        Self::CritPower,
        Self::Threat,
        Self::HuntingExp,
        Self::AttackSpeed,
        Self::CombatMoveSpeed,
        Self::CraftingTime,
        Self::MoveSpeedPercent,
        Self::SkillMoveRate,
        Self::ChargeBoost,
        Self::Condition,
        Self::GatheringSkill,
        Self::StaminaRecovery,
        Self::GatheringTime,
        Self::MonsterCritPower,
        Self::MonsterGold,
        Self::QuestGold,
        Self::Reputation,
        Self::FlightSpeed,
        Self::AttackSpeedCut,
        Self::PolishingExp,
        Self::PeriodicHpChange,
        Self::PeriodicMpChange,
        Self::PeriodicStaminaChange,
        Self::PartyPulse,
        Self::AlliesPulse,
        Self::GroupPulse,
        Self::ReactionTaken,
        Self::DamageTaken,
        Self::HealReceived,
        Self::PvpDefence,
        Self::BlockValue,
        Self::HpOnHit,
        Self::DamageDealtMultiplier,
        Self::HealingGiven,
        Self::CritChance,
        Self::PvpAttack,
        Self::LinkedCooldownReset,
        Self::ResourceOnHit,
        Self::BodyScale,
        Self::CooldownCut,
        Self::PostponedDeath,
        Self::GreatShield,
        Self::HatredFactor,
        Self::OnBlock,
        Self::RunemarkGain,
        Self::Unnoticed,
        Self::LastStand,
        Self::StaminaAtOnce,
        Self::RecoveryBlock,
        Self::Noctenium,
        Self::SkillCooldown,
        Self::SkillUnlock,
        Self::Restraint,
        Self::Stun,
        Self::Petrify,
        Self::HpChange,
        Self::ApplyAbnormality,
        Self::PartyAura,
        Self::Shield,
        Self::ManaBarrier,
        Self::Rebirth,
        Self::SkillMpCost,
        Self::Fear,
        Self::DamageShared,
        Self::CategoryImmunity,
        Self::SkillAttackSpeed,
        Self::SkillChargeSpeed,
        Self::CrystalWard,
        Self::SkillStaminaCost,
        Self::Marker,
        Self::Immunity,
        Self::ForcedReaction,
        Self::StackTrigger,
        Self::CrystalImmunity,
        Self::Undivided,
        Self::LootChance,
        Self::HpAtOnce,
        Self::SkillCooldownReset,
        Self::StaminaOnEnd,
        Self::Companion,
        Self::FallImmunity,
        Self::StaminaGain,
        Self::FreeNoctenium,
        Self::BlocksWithSkills,
        Self::EpExp,
        Self::Cleanse,
        Self::StrikeFromBehind,
        Self::NocteniumVariation,
        Self::HeavyStun,
        Self::ThreeElements,
        Self::ForCaster,
        Self::ElementsReady,
        Self::WeakDirection,
        Self::FishingChance,
        Self::FishingTime,
        Self::BiteWait,
        Self::FishingGameLevel,
        Self::Bait,
        Self::GatheringTool,
        Self::FreeDungeonEntry,
        Self::AwakeningStat,
        Self::PhysicalAttack,
        Self::MagicalAttack,
        Self::PhysicalDefence,
        Self::MagicalDefence,
        Self::PhysicalCritPower,
        Self::MagicalCritPower,
        Self::PhysicalPiercing,
        Self::MagicalPiercing,
        Self::PhysicalIgnoreDefence,
        Self::MagicalIgnoreDefence,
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
            14 => Some(Self::WeakeningResist),
            15 => Some(Self::PeriodicResist),
            16 => Some(Self::StunResist),
            18 => Some(Self::DebuffResist),
            19 => Some(Self::CritPower),
            20 => Some(Self::Threat),
            23 => Some(Self::HuntingExp),
            24 => Some(Self::AttackSpeed),
            25 => Some(Self::CombatMoveSpeed),
            26 => Some(Self::CraftingTime),
            27 => Some(Self::MoveSpeedPercent),
            28 => Some(Self::SkillMoveRate),
            29 => Some(Self::ChargeBoost),
            30 => Some(Self::Condition),
            31 => Some(Self::GatheringSkill),
            33 => Some(Self::StaminaRecovery),
            35 => Some(Self::GatheringTime),
            36 => Some(Self::MonsterCritPower),
            40 => Some(Self::MonsterGold),
            41 => Some(Self::QuestGold),
            42 => Some(Self::Reputation),
            44 => Some(Self::FlightSpeed),
            45 => Some(Self::AttackSpeedCut),
            47 => Some(Self::PolishingExp),
            51 => Some(Self::PeriodicHpChange),
            52 => Some(Self::PeriodicMpChange),
            53 => Some(Self::PeriodicStaminaChange),
            64 => Some(Self::PartyPulse),
            66 => Some(Self::AlliesPulse),
            67 => Some(Self::GroupPulse),
            103 => Some(Self::ReactionTaken),
            104 => Some(Self::DamageTaken),
            105 => Some(Self::HealReceived),
            108 => Some(Self::PvpDefence),
            113 => Some(Self::BlockValue),
            151 => Some(Self::HpOnHit),
            162 => Some(Self::DamageDealtMultiplier),
            164 => Some(Self::HealingGiven),
            167 => Some(Self::CritChance),
            168 => Some(Self::PvpAttack),
            169 => Some(Self::LinkedCooldownReset),
            153 => Some(Self::ResourceOnHit),
            259 => Some(Self::BodyScale),
            318 => Some(Self::CooldownCut),
            328 => Some(Self::PostponedDeath),
            337 => Some(Self::GreatShield),
            171 => Some(Self::HatredFactor),
            172 => Some(Self::RunemarkGain),
            182 => Some(Self::OnBlock),
            216 => Some(Self::Unnoticed),
            275 => Some(Self::LastStand),
            181 => Some(Self::StaminaAtOnce),
            202 => Some(Self::RecoveryBlock),
            203 => Some(Self::Noctenium),
            208 => Some(Self::SkillCooldown),
            209 => Some(Self::SkillUnlock),
            210 => Some(Self::Restraint),
            211 => Some(Self::Stun),
            212 => Some(Self::Petrify),
            221 => Some(Self::HpChange),
            223 => Some(Self::ApplyAbnormality),
            226 => Some(Self::PartyAura),
            227 => Some(Self::Shield),
            228 => Some(Self::ManaBarrier),
            229 => Some(Self::Rebirth),
            230 => Some(Self::SkillMpCost),
            232 => Some(Self::Fear),
            233 => Some(Self::DamageShared),
            234 => Some(Self::CategoryImmunity),
            235 => Some(Self::SkillAttackSpeed),
            236 => Some(Self::SkillChargeSpeed),
            237 => Some(Self::CrystalWard),
            239 => Some(Self::SkillStaminaCost),
            241 => Some(Self::Marker),
            245 => Some(Self::Immunity),
            246 => Some(Self::ForcedReaction),
            248 => Some(Self::StackTrigger),
            249 => Some(Self::CrystalImmunity),
            253 => Some(Self::Undivided),
            255 => Some(Self::LootChance),
            260 => Some(Self::HpAtOnce),
            261 => Some(Self::SkillCooldownReset),
            262 => Some(Self::StaminaOnEnd),
            264 => Some(Self::Companion),
            278 => Some(Self::FallImmunity),
            280 => Some(Self::StaminaGain),
            282 => Some(Self::FreeNoctenium),
            283 => Some(Self::BlocksWithSkills),
            289 => Some(Self::EpExp),
            290 => Some(Self::Cleanse),
            316 => Some(Self::StrikeFromBehind),
            317 => Some(Self::NocteniumVariation),
            340 => Some(Self::HeavyStun),
            351 => Some(Self::ThreeElements),
            352 => Some(Self::ForCaster),
            354 => Some(Self::ElementsReady),
            357 => Some(Self::WeakDirection),
            358 => Some(Self::FishingChance),
            359 => Some(Self::FishingTime),
            360 => Some(Self::BiteWait),
            361 => Some(Self::FishingGameLevel),
            362 => Some(Self::Bait),
            364 => Some(Self::GatheringTool),
            367 => Some(Self::FreeDungeonEntry),
            335 => Some(Self::AwakeningStat),
            1001 => Some(Self::PhysicalAttack),
            1002 => Some(Self::MagicalAttack),
            1003 => Some(Self::PhysicalDefence),
            1004 => Some(Self::MagicalDefence),
            1005 => Some(Self::PhysicalCritPower),
            1006 => Some(Self::MagicalCritPower),
            1007 => Some(Self::PhysicalPiercing),
            1008 => Some(Self::MagicalPiercing),
            1009 => Some(Self::PhysicalIgnoreDefence),
            1010 => Some(Self::MagicalIgnoreDefence),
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
            Self::WeakeningResist => "WeakeningResist",
            Self::PeriodicResist => "PeriodicResist",
            Self::StunResist => "StunResist",
            Self::DebuffResist => "DebuffResist",
            Self::CritPower => "CritPower",
            Self::Threat => "Threat",
            Self::HuntingExp => "HuntingExp",
            Self::AttackSpeed => "AttackSpeed",
            Self::CombatMoveSpeed => "CombatMoveSpeed",
            Self::CraftingTime => "CraftingTime",
            Self::MoveSpeedPercent => "MoveSpeedPercent",
            Self::SkillMoveRate => "SkillMoveRate",
            Self::ChargeBoost => "ChargeBoost",
            Self::Condition => "Condition",
            Self::GatheringSkill => "GatheringSkill",
            Self::StaminaRecovery => "StaminaRecovery",
            Self::GatheringTime => "GatheringTime",
            Self::MonsterCritPower => "MonsterCritPower",
            Self::MonsterGold => "MonsterGold",
            Self::QuestGold => "QuestGold",
            Self::Reputation => "Reputation",
            Self::FlightSpeed => "FlightSpeed",
            Self::AttackSpeedCut => "AttackSpeedCut",
            Self::PolishingExp => "PolishingExp",
            Self::PeriodicHpChange => "PeriodicHpChange",
            Self::PeriodicMpChange => "PeriodicMpChange",
            Self::PeriodicStaminaChange => "PeriodicStaminaChange",
            Self::PartyPulse => "PartyPulse",
            Self::AlliesPulse => "AlliesPulse",
            Self::GroupPulse => "GroupPulse",
            Self::ReactionTaken => "ReactionTaken",
            Self::DamageTaken => "DamageTaken",
            Self::HealReceived => "HealReceived",
            Self::PvpDefence => "PvpDefence",
            Self::BlockValue => "BlockValue",
            Self::HpOnHit => "HpOnHit",
            Self::DamageDealtMultiplier => "DamageDealtMultiplier",
            Self::HealingGiven => "HealingGiven",
            Self::CritChance => "CritChance",
            Self::PvpAttack => "PvpAttack",
            Self::LinkedCooldownReset => "LinkedCooldownReset",
            Self::HatredFactor => "HatredFactor",
            Self::OnBlock => "OnBlock",
            Self::ResourceOnHit => "ResourceOnHit",
            Self::BodyScale => "BodyScale",
            Self::GreatShield => "GreatShield",
            Self::CooldownCut => "CooldownCut",
            Self::PostponedDeath => "PostponedDeath",
            Self::RunemarkGain => "RunemarkGain",
            Self::Unnoticed => "Unnoticed",
            Self::LastStand => "LastStand",
            Self::StaminaAtOnce => "StaminaAtOnce",
            Self::RecoveryBlock => "RecoveryBlock",
            Self::Noctenium => "Noctenium",
            Self::SkillCooldown => "SkillCooldown",
            Self::SkillUnlock => "SkillUnlock",
            Self::Restraint => "Restraint",
            Self::Stun => "Stun",
            Self::Petrify => "Petrify",
            Self::HpChange => "HpChange",
            Self::ApplyAbnormality => "ApplyAbnormality",
            Self::PartyAura => "PartyAura",
            Self::Shield => "Shield",
            Self::ManaBarrier => "ManaBarrier",
            Self::Rebirth => "Rebirth",
            Self::SkillMpCost => "SkillMpCost",
            Self::Fear => "Fear",
            Self::DamageShared => "DamageShared",
            Self::CategoryImmunity => "CategoryImmunity",
            Self::SkillAttackSpeed => "SkillAttackSpeed",
            Self::SkillChargeSpeed => "SkillChargeSpeed",
            Self::CrystalWard => "CrystalWard",
            Self::SkillStaminaCost => "SkillStaminaCost",
            Self::Marker => "Marker",
            Self::Immunity => "Immunity",
            Self::ForcedReaction => "ForcedReaction",
            Self::StackTrigger => "StackTrigger",
            Self::CrystalImmunity => "CrystalImmunity",
            Self::Undivided => "Undivided",
            Self::LootChance => "LootChance",
            Self::HpAtOnce => "HpAtOnce",
            Self::SkillCooldownReset => "SkillCooldownReset",
            Self::StaminaOnEnd => "StaminaOnEnd",
            Self::Companion => "Companion",
            Self::FallImmunity => "FallImmunity",
            Self::StaminaGain => "StaminaGain",
            Self::FreeNoctenium => "FreeNoctenium",
            Self::BlocksWithSkills => "BlocksWithSkills",
            Self::EpExp => "EpExp",
            Self::Cleanse => "Cleanse",
            Self::StrikeFromBehind => "StrikeFromBehind",
            Self::NocteniumVariation => "NocteniumVariation",
            Self::HeavyStun => "HeavyStun",
            Self::ThreeElements => "ThreeElements",
            Self::ForCaster => "ForCaster",
            Self::ElementsReady => "ElementsReady",
            Self::WeakDirection => "WeakDirection",
            Self::FishingChance => "FishingChance",
            Self::FishingTime => "FishingTime",
            Self::BiteWait => "BiteWait",
            Self::FishingGameLevel => "FishingGameLevel",
            Self::Bait => "Bait",
            Self::GatheringTool => "GatheringTool",
            Self::FreeDungeonEntry => "FreeDungeonEntry",
            Self::AwakeningStat => "AwakeningStat",
            Self::PhysicalAttack => "PhysicalAttack",
            Self::MagicalAttack => "MagicalAttack",
            Self::PhysicalDefence => "PhysicalDefence",
            Self::MagicalDefence => "MagicalDefence",
            Self::PhysicalCritPower => "PhysicalCritPower",
            Self::MagicalCritPower => "MagicalCritPower",
            Self::PhysicalPiercing => "PhysicalPiercing",
            Self::MagicalPiercing => "MagicalPiercing",
            Self::PhysicalIgnoreDefence => "PhysicalIgnoreDefence",
            Self::MagicalIgnoreDefence => "MagicalIgnoreDefence",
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
                | Self::WeakeningResist
                | Self::PeriodicResist
                | Self::StunResist
                | Self::DebuffResist
                | Self::CritPower
                | Self::MonsterCritPower
                | Self::Threat
                | Self::AttackSpeed
                | Self::FlightSpeed
                | Self::FallImmunity
                | Self::AttackSpeedCut
                | Self::DamageTaken
                | Self::HealReceived
                | Self::RecoveryBlock
                | Self::BlockValue
                | Self::DamageDealtMultiplier
                | Self::CritChance
                | Self::Stun
                | Self::ApplyAbnormality
                | Self::Companion
                | Self::ThreeElements
                | Self::ForCaster
                | Self::ElementsReady
                | Self::WeakDirection
                | Self::FreeDungeonEntry
                | Self::HpChange
                | Self::Marker
                | Self::SkillCooldown
                | Self::SkillUnlock
                | Self::SkillMoveRate
                | Self::Restraint
                | Self::MoveSpeed
                | Self::CombatMoveSpeed
                | Self::MoveSpeedPercent
                | Self::PeriodicHpChange
                | Self::PeriodicMpChange
                | Self::PeriodicStaminaChange
                | Self::StaminaRecovery
                | Self::Shield
                | Self::PartyAura
                | Self::Rebirth
                | Self::SkillMpCost
                | Self::CategoryImmunity
                | Self::CrystalWard
                | Self::CrystalImmunity
                | Self::Undivided
                | Self::SkillAttackSpeed
                | Self::StackTrigger
                | Self::Immunity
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
                | Self::SkillChargeSpeed
                | Self::StaminaGain
                | Self::LinkedCooldownReset
                | Self::SkillCooldownReset
                | Self::ManaBarrier
                | Self::ChargeBoost
                | Self::HpOnHit
                | Self::HuntingExp
                | Self::CraftingTime
                | Self::MonsterGold
                | Self::QuestGold
                | Self::Reputation
                | Self::PolishingExp
                | Self::LootChance
                | Self::EpExp
                | Self::PartyPulse
                | Self::AlliesPulse
                | Self::GroupPulse
                | Self::ReactionTaken
                | Self::StaminaAtOnce
                | Self::SkillStaminaCost
                | Self::StaminaOnEnd
                | Self::BlocksWithSkills
                | Self::Cleanse
                | Self::StrikeFromBehind
                | Self::FishingChance
                | Self::FishingTime
                | Self::BiteWait
                | Self::FishingGameLevel
                | Self::Bait
                | Self::Petrify
                | Self::Fear
                | Self::ForcedReaction
                | Self::HeavyStun
                | Self::HealingGiven
                | Self::HpAtOnce
                | Self::GatheringTime
                | Self::GatheringTool
                | Self::DamageShared
                | Self::Noctenium
                | Self::FreeNoctenium
                | Self::NocteniumVariation
                | Self::PvpDefence
                | Self::PvpAttack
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
    /// Strength of own weakening debuffs.
    WeakeningChance = 10,
    /// Strength of own debuffs that hurt over time.
    PeriodicChance = 11,
    /// Strength of own stuns.
    StunChance = 12,
    /// Resistance to weakening effects.
    WeakeningResist = 14,
    /// Resistance to periodic damage.
    PeriodicResist = 15,
    /// Resistance to stuns.
    StunResist = 16,
    /// Run speed added in combat.
    CombatRunSpeed = 17,
    /// Run speed added out of combat (the class speed passives).
    PeaceRunSpeed = 18,
    CritPower = 19,
    Threat = 20,
    /// Flat MP recovered per heartbeat tick.
    MpRegen = 21,
    /// Attack speed bonus (shares the same stat as abnormality 24).
    AttackSpeed = 25,
    /// Added to the maximum of the class resource.
    MaxStamina = 26,
    /// Skill polishing experience.
    PolishingExpGain = 47,
    /// HP recovered every few seconds.
    HpRegeneration = 51,
    /// MP recovered every few seconds.
    MpRegeneration = 52,
    /// Multiplies the time gathering takes for the kind of node in its condition value.
    GatheringTalent = 65,
    /// Multiplies the time gathering takes.
    GatheringTime = 67,
    /// Multiplies what the boost of a flying mount costs.
    FlightBoostCost = 68,
    SkillCooldownScale = 71,
    SkillMpCostDelta = 72,
    SkillHpCostScale = 73,
    /// Resistance to reactions while a skill runs.
    SkillResistance = 74,
    /// Changes the damage taken while the skill runs.
    DamageWhileCasting = 75,
    SkillCooldownReset = 76,
    /// Multiplies skill reach/radius for matching skill categories.
    SkillRangeScale = 77,
    /// A skill of the category brings an abnormality on the party nearby.
    AbnormalityForParty = 80,
    SkillStaminaCostDelta = 82,
    /// Multiplies damage taken under the condition (frontal hits, HP above a share).
    IncomingDamageRate = 102,
    /// Chance that a hit staggers its holder or throws it down.
    ReactionTaken = 103,
    /// Chance to be struck critically.
    CritChanceTaken = 105,
    /// A hit the character takes brings an abnormality on itself.
    AbnormalityWhenHit = 106,
    DamageReduction = 109,
    /// Healing by skills it receives.
    HealingReceived = 110,
    /// Critical power it takes from attackers.
    CritPowerTaken = 111,
    PvpDamage = 113,
    /// A hit on the holder shortens another skill's cooldown.
    CooldownCutWhenHit = 115,
    /// Defence against monsters of one species.
    SpeciesPhysicalDefence = 116,
    SpeciesMagicalDefence = 117,
    /// Multiplies damage dealt to the targets the condition names.
    DamageBonus = 152,
    /// Changes the chance of staggers and knockdowns the skill causes.
    ReactionChance = 153,
    /// Changes the chance that the abnormalities of the skill land.
    AbnormalityChance = 154,
    SkillCritRateMultiplier = 155,
    /// Refers to another skill, passivity or abnormality by its value.
    LinkedEffect = 156,
    ApplyAbnormalityOnHit = 157,
    HpOnHit = 158,
    MpOnHit = 159,
    SkillPower = 161,
    /// Multiplies the effects of an abnormality kind a skill applies.
    AppliedStrength = 162,
    AppliedDuration = 163,
    /// Multiplies threat generated by matching skill categories.
    SkillThreatScale = 164,
    /// Multiplies heal output of matching skill categories.
    SkillHealScale = 165,
    /// MP that skills give.
    SkillMpGiven = 166,
    /// Flat critical power bonus under a condition (e.g. Focused/Bitter/Savage crystals).
    ConditionalCritPower = 167,
    HealPower = 168,
    /// Heal power of the skills it names.
    HealPowerScale = 169,
    /// More Edge for each hit of the skill.
    EdgeGain = 171,
    /// Raises the damage of an Edge explosion.
    EdgeDamage = 172,
    /// The shares of HP and MP whoever the holder resurrects gets up with.
    ResurrectionShare = 174,
    PvpAttack = 176,
    /// Raises the class resource the skill gives.
    SkillStaminaGiven = 177,
    /// Raises the damage to targets in the air.
    AirborneDamage = 178,
    AirTargetCritMultiplier = 179,
    /// Attack of EP perks, a share of the standard attack of the class.
    EpAttack = 181,
    /// Milliseconds each struck target takes off another skill's cooldown.
    CooldownCut = 182,
    StaminaRecoveryOnHit = 183,
    /// A landed hit brings an abnormality on the character, like 157.
    OwnAbnormalityOnHit = 184,
    /// Milliseconds a killed target takes off another skill's cooldown.
    CooldownCutOnKill = 185,
    /// HP a killed target gives on top.
    HpOnKill = 186,
    /// Raises the chance of a reaction and turns it into a knockdown.
    KnockdownChance = 190,
    /// A successful hit shortens the cooldown of another skill, once per use.
    CooldownCutOnHit = 192,
    RunemarkOrEdgeStack = 193,
    CritPowerScale = 194,
    /// The same as 192, with enough time to end the cooldown.
    CooldownResetOnHit = 195,
    /// The same as 182.
    CooldownCutOnEachHit = 196,
    /// Abnormality on the holder that a hit staggers or knocks down.
    AbnormalityOnReaction = 201,
    /// Share of the damage taken that goes back to the attacker.
    ReflectDamage = 203,
    /// Multiplies the crafting time of the profession in its condition value, or of all.
    CraftingTime = 204,
    /// Abnormality on the holder that gets up from the dead.
    AbnormalityOnRevival = 206,
    /// Abnormality on the holder that enters combat.
    AbnormalityOnCombat = 207,
    /// Abnormality on the holder whose hit staggers or knocks down.
    AbnormalityOnReactionCaused = 208,
    SkillAbnormalityTrigger = 209,
    /// MP or an abnormality for an attack the skill blocks.
    BlockTrigger = 210,
    FreeMpChance = 211,
    NoCooldownChance = 212,
    /// Raises the MP that hits of the skill restore.
    MpOnHitScale = 213,
    /// More targets to lock on; the client picks them.
    LockOnTargets = 216,
    /// Units added to the reach of the skill.
    SkillRangeAdded = 217,
    SkillSpeedScale = 218,
    /// The skill does not slow its caster while it charges.
    UnhinderedCharge = 219,
    /// Speeds up the charging of the skill.
    SkillChargeSpeed = 220,
    /// Changes the HP the skill costs.
    ChargeHpCost = 221,
    /// Abnormality on the holder whose hit is critical.
    AbnormalityOnCrit = 224,
    /// Abnormality on the target of a critical hit.
    TargetAbnormalityOnCrit = 225,
    /// HP for each use of a skill that strikes something.
    HpOnSkillHit = 226,
    /// Damage, defence and time of what a skill summons.
    SummonBonus = 227,
    ReceivedAbnormality = 228,
    /// The share of its damage that a skill keeps against several targets.
    SeveralTargets = 229,
    /// Raises the class resource that hits of the skill give.
    StaminaOnHitScale = 231,
    /// A share of the maximum MP for each use of a skill.
    MpOnSkillUse = 232,
    /// A skill of the category brings an abnormality, like 209.
    AbnormalityOnSkill = 236,
    /// Changes what own skills put on somebody: strength (method 1), milliseconds (2), stacks (3).
    OwnSkillAbnormality = 240,
    /// Abnormality on the holder that mounts.
    AbnormalityOnMount = 241,
    ComboHotkeyTrigger = 247,
    /// Brings an abnormality while a held skill runs.
    AbnormalityWhileCharging = 248,
    /// Added to the run speed of a mount.
    MountSpeed = 249,
    /// A perfect block brings an abnormality (method 4).
    AbnormalityOnPerfectBlock = 252,
    /// Brings an abnormality while enough of the class resource is left.
    AbnormalityByResource = 255,
    /// Time until a fish is caught without the minigame.
    AutomaticFishingTime = 257,
    /// Time until a fish bites.
    BiteTime = 258,
    /// Lengthens the time in which a block is perfect.
    PerfectBlockTime = 261,
    /// Abnormality on the holder whose hit kills.
    AbnormalityOnKill = 262,
    PhysicalAttack = 1001,
    MagicalAttack = 1002,
    PhysicalDefence = 1003,
    MagicalDefence = 1004,
    PhysicalCritPower = 1005,
    MagicalCritPower = 1006,
    PhysicalPiercing = 1007,
    MagicalPiercing = 1008,
    PhysicalIgnoreDefence = 1009,
    MagicalIgnoreDefence = 1010,
    /// Attack on monsters of one species.
    SpeciesPhysicalAttack = 1101,
    SpeciesMagicalAttack = 1102,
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
        Self::WeakeningChance,
        Self::PeriodicChance,
        Self::StunChance,
        Self::WeakeningResist,
        Self::PeriodicResist,
        Self::StunResist,
        Self::CombatRunSpeed,
        Self::PeaceRunSpeed,
        Self::CritPower,
        Self::Threat,
        Self::MpRegen,
        Self::AttackSpeed,
        Self::MaxStamina,
        Self::PolishingExpGain,
        Self::HpRegeneration,
        Self::MpRegeneration,
        Self::GatheringTalent,
        Self::GatheringTime,
        Self::FlightBoostCost,
        Self::SkillCooldownScale,
        Self::SkillMpCostDelta,
        Self::SkillHpCostScale,
        Self::SkillResistance,
        Self::DamageWhileCasting,
        Self::SkillCooldownReset,
        Self::SkillRangeScale,
        Self::AbnormalityForParty,
        Self::SkillStaminaCostDelta,
        Self::IncomingDamageRate,
        Self::ReactionTaken,
        Self::CritChanceTaken,
        Self::AbnormalityWhenHit,
        Self::DamageReduction,
        Self::HealingReceived,
        Self::CritPowerTaken,
        Self::PvpDamage,
        Self::CooldownCutWhenHit,
        Self::SpeciesPhysicalDefence,
        Self::SpeciesMagicalDefence,
        Self::DamageBonus,
        Self::ReactionChance,
        Self::AbnormalityChance,
        Self::SkillCritRateMultiplier,
        Self::LinkedEffect,
        Self::ApplyAbnormalityOnHit,
        Self::HpOnHit,
        Self::MpOnHit,
        Self::SkillPower,
        Self::AppliedStrength,
        Self::AppliedDuration,
        Self::SkillThreatScale,
        Self::SkillHealScale,
        Self::SkillMpGiven,
        Self::ConditionalCritPower,
        Self::HealPower,
        Self::HealPowerScale,
        Self::EdgeGain,
        Self::EdgeDamage,
        Self::ResurrectionShare,
        Self::PvpAttack,
        Self::SkillStaminaGiven,
        Self::AirborneDamage,
        Self::AirTargetCritMultiplier,
        Self::EpAttack,
        Self::CooldownCut,
        Self::StaminaRecoveryOnHit,
        Self::OwnAbnormalityOnHit,
        Self::CooldownCutOnKill,
        Self::HpOnKill,
        Self::KnockdownChance,
        Self::CooldownCutOnHit,
        Self::RunemarkOrEdgeStack,
        Self::CritPowerScale,
        Self::CooldownResetOnHit,
        Self::CooldownCutOnEachHit,
        Self::AbnormalityOnReaction,
        Self::ReflectDamage,
        Self::CraftingTime,
        Self::AbnormalityOnRevival,
        Self::AbnormalityOnCombat,
        Self::AbnormalityOnReactionCaused,
        Self::SkillAbnormalityTrigger,
        Self::BlockTrigger,
        Self::FreeMpChance,
        Self::NoCooldownChance,
        Self::MpOnHitScale,
        Self::LockOnTargets,
        Self::SkillRangeAdded,
        Self::SkillSpeedScale,
        Self::UnhinderedCharge,
        Self::SkillChargeSpeed,
        Self::ChargeHpCost,
        Self::AbnormalityOnCrit,
        Self::TargetAbnormalityOnCrit,
        Self::HpOnSkillHit,
        Self::SummonBonus,
        Self::ReceivedAbnormality,
        Self::SeveralTargets,
        Self::StaminaOnHitScale,
        Self::MpOnSkillUse,
        Self::AbnormalityOnSkill,
        Self::OwnSkillAbnormality,
        Self::AbnormalityOnMount,
        Self::ComboHotkeyTrigger,
        Self::AbnormalityWhileCharging,
        Self::MountSpeed,
        Self::AbnormalityOnPerfectBlock,
        Self::AbnormalityByResource,
        Self::AutomaticFishingTime,
        Self::BiteTime,
        Self::PerfectBlockTime,
        Self::AbnormalityOnKill,
        Self::PhysicalAttack,
        Self::MagicalAttack,
        Self::PhysicalDefence,
        Self::MagicalDefence,
        Self::PhysicalCritPower,
        Self::MagicalCritPower,
        Self::PhysicalPiercing,
        Self::MagicalPiercing,
        Self::PhysicalIgnoreDefence,
        Self::MagicalIgnoreDefence,
        Self::SpeciesPhysicalAttack,
        Self::SpeciesMagicalAttack,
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
            10 => Some(Self::WeakeningChance),
            11 => Some(Self::PeriodicChance),
            12 => Some(Self::StunChance),
            14 => Some(Self::WeakeningResist),
            15 => Some(Self::PeriodicResist),
            16 => Some(Self::StunResist),
            17 => Some(Self::CombatRunSpeed),
            18 => Some(Self::PeaceRunSpeed),
            19 => Some(Self::CritPower),
            20 => Some(Self::Threat),
            21 => Some(Self::MpRegen),
            25 => Some(Self::AttackSpeed),
            26 => Some(Self::MaxStamina),
            51 => Some(Self::HpRegeneration),
            52 => Some(Self::MpRegeneration),
            65 => Some(Self::GatheringTalent),
            67 => Some(Self::GatheringTime),
            68 => Some(Self::FlightBoostCost),
            71 => Some(Self::SkillCooldownScale),
            72 => Some(Self::SkillMpCostDelta),
            73 => Some(Self::SkillHpCostScale),
            74 => Some(Self::SkillResistance),
            75 => Some(Self::DamageWhileCasting),
            76 => Some(Self::SkillCooldownReset),
            77 => Some(Self::SkillRangeScale),
            80 => Some(Self::AbnormalityForParty),
            82 => Some(Self::SkillStaminaCostDelta),
            102 => Some(Self::IncomingDamageRate),
            103 => Some(Self::ReactionTaken),
            105 => Some(Self::CritChanceTaken),
            106 => Some(Self::AbnormalityWhenHit),
            109 => Some(Self::DamageReduction),
            110 => Some(Self::HealingReceived),
            111 => Some(Self::CritPowerTaken),
            113 => Some(Self::PvpDamage),
            115 => Some(Self::CooldownCutWhenHit),
            152 => Some(Self::DamageBonus),
            153 => Some(Self::ReactionChance),
            154 => Some(Self::AbnormalityChance),
            155 => Some(Self::SkillCritRateMultiplier),
            156 => Some(Self::LinkedEffect),
            157 => Some(Self::ApplyAbnormalityOnHit),
            158 => Some(Self::HpOnHit),
            159 => Some(Self::MpOnHit),
            47 => Some(Self::PolishingExpGain),
            116 => Some(Self::SpeciesPhysicalDefence),
            117 => Some(Self::SpeciesMagicalDefence),
            257 => Some(Self::AutomaticFishingTime),
            258 => Some(Self::BiteTime),
            1101 => Some(Self::SpeciesPhysicalAttack),
            1102 => Some(Self::SpeciesMagicalAttack),
            161 => Some(Self::SkillPower),
            162 => Some(Self::AppliedStrength),
            163 => Some(Self::AppliedDuration),
            164 => Some(Self::SkillThreatScale),
            165 => Some(Self::SkillHealScale),
            166 => Some(Self::SkillMpGiven),
            167 => Some(Self::ConditionalCritPower),
            168 => Some(Self::HealPower),
            169 => Some(Self::HealPowerScale),
            171 => Some(Self::EdgeGain),
            172 => Some(Self::EdgeDamage),
            174 => Some(Self::ResurrectionShare),
            176 => Some(Self::PvpAttack),
            177 => Some(Self::SkillStaminaGiven),
            178 => Some(Self::AirborneDamage),
            179 => Some(Self::AirTargetCritMultiplier),
            181 => Some(Self::EpAttack),
            182 => Some(Self::CooldownCut),
            183 => Some(Self::StaminaRecoveryOnHit),
            184 => Some(Self::OwnAbnormalityOnHit),
            185 => Some(Self::CooldownCutOnKill),
            186 => Some(Self::HpOnKill),
            190 => Some(Self::KnockdownChance),
            192 => Some(Self::CooldownCutOnHit),
            193 => Some(Self::RunemarkOrEdgeStack),
            194 => Some(Self::CritPowerScale),
            195 => Some(Self::CooldownResetOnHit),
            196 => Some(Self::CooldownCutOnEachHit),
            201 => Some(Self::AbnormalityOnReaction),
            203 => Some(Self::ReflectDamage),
            204 => Some(Self::CraftingTime),
            206 => Some(Self::AbnormalityOnRevival),
            207 => Some(Self::AbnormalityOnCombat),
            208 => Some(Self::AbnormalityOnReactionCaused),
            209 => Some(Self::SkillAbnormalityTrigger),
            210 => Some(Self::BlockTrigger),
            211 => Some(Self::FreeMpChance),
            212 => Some(Self::NoCooldownChance),
            213 => Some(Self::MpOnHitScale),
            216 => Some(Self::LockOnTargets),
            217 => Some(Self::SkillRangeAdded),
            218 => Some(Self::SkillSpeedScale),
            219 => Some(Self::UnhinderedCharge),
            220 => Some(Self::SkillChargeSpeed),
            221 => Some(Self::ChargeHpCost),
            224 => Some(Self::AbnormalityOnCrit),
            225 => Some(Self::TargetAbnormalityOnCrit),
            226 => Some(Self::HpOnSkillHit),
            227 => Some(Self::SummonBonus),
            228 => Some(Self::ReceivedAbnormality),
            229 => Some(Self::SeveralTargets),
            231 => Some(Self::StaminaOnHitScale),
            232 => Some(Self::MpOnSkillUse),
            236 => Some(Self::AbnormalityOnSkill),
            240 => Some(Self::OwnSkillAbnormality),
            241 => Some(Self::AbnormalityOnMount),
            247 => Some(Self::ComboHotkeyTrigger),
            248 => Some(Self::AbnormalityWhileCharging),
            249 => Some(Self::MountSpeed),
            252 => Some(Self::AbnormalityOnPerfectBlock),
            255 => Some(Self::AbnormalityByResource),
            261 => Some(Self::PerfectBlockTime),
            262 => Some(Self::AbnormalityOnKill),
            1001 => Some(Self::PhysicalAttack),
            1002 => Some(Self::MagicalAttack),
            1003 => Some(Self::PhysicalDefence),
            1004 => Some(Self::MagicalDefence),
            1005 => Some(Self::PhysicalCritPower),
            1006 => Some(Self::MagicalCritPower),
            1007 => Some(Self::PhysicalPiercing),
            1008 => Some(Self::MagicalPiercing),
            1009 => Some(Self::PhysicalIgnoreDefence),
            1010 => Some(Self::MagicalIgnoreDefence),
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
            Self::WeakeningChance => "WeakeningChance",
            Self::PeriodicChance => "PeriodicChance",
            Self::StunChance => "StunChance",
            Self::WeakeningResist => "WeakeningResist",
            Self::PeriodicResist => "PeriodicResist",
            Self::StunResist => "StunResist",
            Self::CombatRunSpeed => "CombatRunSpeed",
            Self::PeaceRunSpeed => "PeaceRunSpeed",
            Self::CritPower => "CritPower",
            Self::Threat => "Threat",
            Self::MpRegen => "MpRegen",
            Self::AttackSpeed => "AttackSpeed",
            Self::MaxStamina => "MaxStamina",
            Self::HpRegeneration => "HpRegeneration",
            Self::MpRegeneration => "MpRegeneration",
            Self::GatheringTalent => "GatheringTalent",
            Self::GatheringTime => "GatheringTime",
            Self::FlightBoostCost => "FlightBoostCost",
            Self::SkillCooldownScale => "SkillCooldownScale",
            Self::SkillMpCostDelta => "SkillMpCostDelta",
            Self::SkillHpCostScale => "SkillHpCostScale",
            Self::SkillResistance => "SkillResistance",
            Self::DamageWhileCasting => "DamageWhileCasting",
            Self::SkillCooldownReset => "SkillCooldownReset",
            Self::SkillRangeScale => "SkillRangeScale",
            Self::AbnormalityForParty => "AbnormalityForParty",
            Self::SkillStaminaCostDelta => "SkillStaminaCostDelta",
            Self::IncomingDamageRate => "IncomingDamageRate",
            Self::ReactionTaken => "ReactionTaken",
            Self::CritChanceTaken => "CritChanceTaken",
            Self::AbnormalityWhenHit => "AbnormalityWhenHit",
            Self::DamageReduction => "DamageReduction",
            Self::HealingReceived => "HealingReceived",
            Self::CritPowerTaken => "CritPowerTaken",
            Self::PvpDamage => "PvpDamage",
            Self::CooldownCutWhenHit => "CooldownCutWhenHit",
            Self::DamageBonus => "DamageBonus",
            Self::ReactionChance => "ReactionChance",
            Self::AbnormalityChance => "AbnormalityChance",
            Self::SkillCritRateMultiplier => "SkillCritRateMultiplier",
            Self::LinkedEffect => "LinkedEffect",
            Self::ApplyAbnormalityOnHit => "ApplyAbnormalityOnHit",
            Self::HpOnHit => "HpOnHit",
            Self::MpOnHit => "MpOnHit",
            Self::PolishingExpGain => "PolishingExpGain",
            Self::SpeciesPhysicalDefence => "SpeciesPhysicalDefence",
            Self::SpeciesMagicalDefence => "SpeciesMagicalDefence",
            Self::AutomaticFishingTime => "AutomaticFishingTime",
            Self::BiteTime => "BiteTime",
            Self::SpeciesPhysicalAttack => "SpeciesPhysicalAttack",
            Self::SpeciesMagicalAttack => "SpeciesMagicalAttack",
            Self::SkillPower => "SkillPower",
            Self::AppliedStrength => "AppliedStrength",
            Self::AppliedDuration => "AppliedDuration",
            Self::SkillThreatScale => "SkillThreatScale",
            Self::SkillHealScale => "SkillHealScale",
            Self::SkillMpGiven => "SkillMpGiven",
            Self::ConditionalCritPower => "ConditionalCritPower",
            Self::HealPower => "HealPower",
            Self::HealPowerScale => "HealPowerScale",
            Self::EdgeGain => "EdgeGain",
            Self::EdgeDamage => "EdgeDamage",
            Self::ResurrectionShare => "ResurrectionShare",
            Self::PvpAttack => "PvpAttack",
            Self::SkillStaminaGiven => "SkillStaminaGiven",
            Self::AirborneDamage => "AirborneDamage",
            Self::AirTargetCritMultiplier => "AirTargetCritMultiplier",
            Self::EpAttack => "EpAttack",
            Self::CooldownCut => "CooldownCut",
            Self::StaminaRecoveryOnHit => "StaminaRecoveryOnHit",
            Self::OwnAbnormalityOnHit => "OwnAbnormalityOnHit",
            Self::CooldownCutOnKill => "CooldownCutOnKill",
            Self::HpOnKill => "HpOnKill",
            Self::KnockdownChance => "KnockdownChance",
            Self::CooldownCutOnHit => "CooldownCutOnHit",
            Self::RunemarkOrEdgeStack => "RunemarkOrEdgeStack",
            Self::CritPowerScale => "CritPowerScale",
            Self::CooldownResetOnHit => "CooldownResetOnHit",
            Self::CooldownCutOnEachHit => "CooldownCutOnEachHit",
            Self::AbnormalityOnReaction => "AbnormalityOnReaction",
            Self::ReflectDamage => "ReflectDamage",
            Self::CraftingTime => "CraftingTime",
            Self::AbnormalityOnRevival => "AbnormalityOnRevival",
            Self::AbnormalityOnCombat => "AbnormalityOnCombat",
            Self::AbnormalityOnReactionCaused => "AbnormalityOnReactionCaused",
            Self::SkillAbnormalityTrigger => "SkillAbnormalityTrigger",
            Self::BlockTrigger => "BlockTrigger",
            Self::FreeMpChance => "FreeMpChance",
            Self::NoCooldownChance => "NoCooldownChance",
            Self::MpOnHitScale => "MpOnHitScale",
            Self::LockOnTargets => "LockOnTargets",
            Self::SkillRangeAdded => "SkillRangeAdded",
            Self::SkillSpeedScale => "SkillSpeedScale",
            Self::UnhinderedCharge => "UnhinderedCharge",
            Self::SkillChargeSpeed => "SkillChargeSpeed",
            Self::ChargeHpCost => "ChargeHpCost",
            Self::AbnormalityOnCrit => "AbnormalityOnCrit",
            Self::TargetAbnormalityOnCrit => "TargetAbnormalityOnCrit",
            Self::HpOnSkillHit => "HpOnSkillHit",
            Self::SummonBonus => "SummonBonus",
            Self::ReceivedAbnormality => "ReceivedAbnormality",
            Self::SeveralTargets => "SeveralTargets",
            Self::StaminaOnHitScale => "StaminaOnHitScale",
            Self::MpOnSkillUse => "MpOnSkillUse",
            Self::AbnormalityOnSkill => "AbnormalityOnSkill",
            Self::OwnSkillAbnormality => "OwnSkillAbnormality",
            Self::AbnormalityOnMount => "AbnormalityOnMount",
            Self::ComboHotkeyTrigger => "ComboHotkeyTrigger",
            Self::AbnormalityWhileCharging => "AbnormalityWhileCharging",
            Self::MountSpeed => "MountSpeed",
            Self::AbnormalityOnPerfectBlock => "AbnormalityOnPerfectBlock",
            Self::AbnormalityByResource => "AbnormalityByResource",
            Self::PerfectBlockTime => "PerfectBlockTime",
            Self::AbnormalityOnKill => "AbnormalityOnKill",
            Self::PhysicalAttack => "PhysicalAttack",
            Self::MagicalAttack => "MagicalAttack",
            Self::PhysicalDefence => "PhysicalDefence",
            Self::MagicalDefence => "MagicalDefence",
            Self::PhysicalCritPower => "PhysicalCritPower",
            Self::MagicalCritPower => "MagicalCritPower",
            Self::PhysicalPiercing => "PhysicalPiercing",
            Self::MagicalPiercing => "MagicalPiercing",
            Self::PhysicalIgnoreDefence => "PhysicalIgnoreDefence",
            Self::MagicalIgnoreDefence => "MagicalIgnoreDefence",
        }
    }

    /// Whether the runtime currently evaluates this passivity effect.
    pub const fn implemented(self) -> bool {
        matches!(
            self,
            Self::MaxHp
                | Self::PolishingExpGain
                | Self::SpeciesPhysicalDefence
                | Self::SpeciesMagicalDefence
                | Self::AutomaticFishingTime
                | Self::BiteTime
                | Self::SpeciesPhysicalAttack
                | Self::SpeciesMagicalAttack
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
                | Self::CritPower
                | Self::Threat
                | Self::MpRegen
                | Self::AttackSpeed
                | Self::IncomingDamageRate
                | Self::DamageReduction
                | Self::DamageBonus
                | Self::SkillPower
                | Self::PvpDamage
                | Self::AppliedDuration
                | Self::SkillThreatScale
                | Self::SkillMpGiven
                | Self::HealPowerScale
                | Self::SkillHealScale
                | Self::ConditionalCritPower
                | Self::HealPower
                | Self::ResurrectionShare
                | Self::PvpAttack
                | Self::FlightBoostCost
                | Self::SkillCooldownScale
                | Self::SkillMpCostDelta
                | Self::SkillHpCostScale
                | Self::SkillCooldownReset
                | Self::SkillRangeScale
                | Self::SkillStaminaCostDelta
                | Self::SkillCritRateMultiplier
                | Self::LinkedEffect
                | Self::ApplyAbnormalityOnHit
                | Self::HpOnHit
                | Self::MpOnHit
                | Self::AirTargetCritMultiplier
                | Self::StaminaRecoveryOnHit
                | Self::OwnAbnormalityOnHit
                | Self::CooldownCutOnHit
                | Self::RunemarkOrEdgeStack
                | Self::CritPowerScale
                | Self::CooldownResetOnHit
                | Self::AbnormalityWhileCharging
                | Self::MountSpeed
                | Self::AbnormalityOnPerfectBlock
                | Self::AbnormalityByResource
                | Self::SkillAbnormalityTrigger
                | Self::FreeMpChance
                | Self::NoCooldownChance
                | Self::SkillSpeedScale
                | Self::ReceivedAbnormality
                | Self::CritChanceTaken
                | Self::AbnormalityWhenHit
                | Self::CritPowerTaken
                | Self::AbnormalityOnReaction
                | Self::AbnormalityOnCombat
                | Self::AbnormalityOnReactionCaused
                | Self::AbnormalityOnCrit
                | Self::TargetAbnormalityOnCrit
                | Self::HpRegeneration
                | Self::MpRegeneration
                | Self::ReflectDamage
                | Self::HealingReceived
                | Self::AppliedStrength
                | Self::CooldownCut
                | Self::SummonBonus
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
                | Self::MaxStamina
                | Self::ReactionChance
                | Self::AbnormalityChance
                | Self::EdgeGain
                | Self::EdgeDamage
                | Self::SkillStaminaGiven
                | Self::AirborneDamage
                | Self::BlockTrigger
                | Self::MpOnHitScale
                | Self::LockOnTargets
                | Self::SkillRangeAdded
                | Self::SkillChargeSpeed
                | Self::ChargeHpCost
                | Self::StaminaOnHitScale
                | Self::DamageWhileCasting
                | Self::UnhinderedCharge
                | Self::CraftingTime
                | Self::AbnormalityForParty
                | Self::CooldownCutWhenHit
                | Self::EpAttack
                | Self::CooldownCutOnKill
                | Self::HpOnKill
                | Self::CooldownCutOnEachHit
                | Self::AbnormalityOnRevival
                | Self::AbnormalityOnSkill
                | Self::OwnSkillAbnormality
                | Self::AbnormalityOnKill
                | Self::HpOnSkillHit
                | Self::MpOnSkillUse
                | Self::WeakeningChance
                | Self::PeriodicChance
                | Self::StunChance
                | Self::WeakeningResist
                | Self::PeriodicResist
                | Self::StunResist
                | Self::SkillResistance
                | Self::ReactionTaken
                | Self::SeveralTargets
                | Self::PerfectBlockTime
                | Self::ComboHotkeyTrigger
                | Self::GatheringTalent
                | Self::GatheringTime
        )
    }
}
