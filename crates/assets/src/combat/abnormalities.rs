// SPDX-License-Identifier: AGPL-3.0-only
//! What the client data leaves out about abnormalities: how they stack, refresh and end, and
//! the parameter of some effects. Unlisted abnormalities follow the defaults.

use crate::table::rows;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::OnceLock;

/// An event that ends the abnormalities listing it (`cancelCondition`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CancelCondition {
    /// A skill of the listed category strikes the holder and costs it HP.
    Struck = 1,
    /// The holder reacts to a hit; the listed value is the sort of the reaction ([`STAGGER`],
    /// [`KNOCKDOWN`], [`AIRBORNE`], [`PUSHED`]).
    Reaction = 2,
    /// The holder starts a skill of the listed category.
    SkillStarted = 3,
    /// The holder enters combat.
    CombatStarted = 4,
    /// A skill of the listed category strikes somebody; the strike itself still has the
    /// abnormality.
    SkillStruck = 5,
    /// The holder has no MP left.
    MpEmpty = 6,
    /// The holder's mana barrier (effect 228) is used up, or no MP are left to pay for it.
    BarrierEmpty = 7,
    /// The holder's shield (effect 227) is used up.
    ShieldEmpty = 9,
    /// The holder is teleported, to another zone or within one.
    Teleported = 10,
    /// A skill of the listed category ends.
    SkillEnded = 13,
    /// The holder takes periodic damage.
    PeriodicDamage = 14,
    /// Like [`Self::CombatStarted`], but it always ends the abnormality whole.
    CombatStartedForced = 20,
    /// The holder has no class resource left.
    ResourceEmpty = 22,
    /// Like [`Self::SkillEnded`], one second later.
    SkillEndedLater = 27,
    /// The holder leaves combat.
    CombatEnded = 28,
    /// The character enters the game.
    LoggedIn = 32,
    /// The holder's runemarks are gone.
    RunemarksGone = 33,
    /// The holder's great shield (effect 337) is used up.
    GreatShieldEmpty = 37,
}

/// Sorts of [`CancelCondition::Reaction`]. A stun is one too, but nothing asks for it alone.
pub const STAGGER: i32 = 1;
pub const KNOCKDOWN: i32 = 2;
pub const AIRBORNE: i32 = 5;
/// A push or a pull in place of any other reaction.
pub const PUSHED: i32 = 6;

/// Whether abnormality `id` changes the HP of its holder with the hits of a skill (effect 151), and
/// then whether each target counts once for a use of the skill
/// (`combat/abnormality_hp_on_hit.tsv`).
pub fn abnormality_hp_on_hit(id: u32) -> Option<bool> {
    static TABLE: OnceLock<HashMap<u32, bool>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ABNORMALITY_HP_ON_HIT)
                .map(|row| (row.get(0), row.get::<u8>(1) != 0))
                .collect()
        })
        .get(&id)
        .copied()
}

/// When an abnormality changes the cooldown of skills (effect 261).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CooldownMoment {
    Begun,
    /// It ran out by itself.
    Expired,
    /// It ended, for whatever reason.
    Ended,
}

/// What an abnormality does with the cooldown of skills (`combat/abnormality_cooldowns.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CooldownChange {
    pub skill_category: i32,
    pub when: CooldownMoment,
    /// It starts the cooldown; otherwise it takes it away.
    pub starts: bool,
    /// It starts only the cooldown of skills that are ready.
    pub only_ready: bool,
}

/// What abnormality `id` does with the cooldown of skills.
pub fn abnormality_cooldowns(id: u32) -> &'static [CooldownChange] {
    static TABLE: OnceLock<HashMap<u32, Vec<CooldownChange>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::<_, Vec<CooldownChange>>::new();
            for row in rows(crate::tables::ABNORMALITY_COOLDOWNS) {
                let (does, when) = row.text(2).split_once('_').expect("what and when");
                table.entry(row.get(0)).or_default().push(CooldownChange {
                    skill_category: row.get(1),
                    when: match when {
                        "begun" => CooldownMoment::Begun,
                        "expired" => CooldownMoment::Expired,
                        "ended" => CooldownMoment::Ended,
                        other => panic!("unknown moment {other}"),
                    },
                    starts: match does {
                        "start" => true,
                        "reset" => false,
                        other => panic!("unknown cooldown change {other}"),
                    },
                    only_ready: row.get::<u8>(3) != 0,
                });
            }
            table
        })
        .get(&id)
        .map_or(&[], Vec::as_slice)
}

/// How an abnormality stacks, refreshes and ends (`combat/abnormality_rules.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct AbnormalityRule {
    /// Most stacks it holds at once (at least 1).
    pub max_stacks: u32,
    /// Stacks it begins with.
    pub start_stacks: u32,
    /// Levels of the holders it works on.
    pub levels: RangeInclusive<i32>,
    /// Another abnormality the holder must carry.
    pub needs: Option<u32>,
    /// Applying it again while it runs does nothing.
    pub no_refresh: bool,
    /// No abnormality of its kind replaces or refreshes it.
    pub no_overwrite: bool,
    /// A refresh keeps the time that is left.
    pub maintain_time: bool,
    /// A cancel takes one stack instead of ending it.
    pub clear_stack: bool,
    /// It can be refreshed although it has no time limit.
    pub infinity_stack: bool,
    /// Its time runs while the character is offline.
    pub real_time: bool,
    /// It does not begin in combat.
    pub peace_only: bool,
    /// It never begins: it does lasting harm, and what would end it is not modelled.
    pub held_back: bool,
    /// Share of the maximum HP the holder loses before it ends (condition 15).
    ends_at_share: Option<f64>,
    /// HP the holder loses before it ends (condition 21).
    ends_at_damage: Option<f64>,
    /// Condition and skill category; a zero category stands for any.
    cancelled_by: Vec<(u8, i32)>,
}

impl CancelCondition {
    /// It ends abnormalities whole that otherwise lose a stack.
    pub fn is_forced(self) -> bool {
        matches!(self, Self::CombatStartedForced | Self::CombatEnded)
    }
}

impl Default for AbnormalityRule {
    fn default() -> Self {
        Self {
            max_stacks: 1,
            start_stacks: 1,
            levels: 1..=127,
            needs: None,
            no_refresh: false,
            no_overwrite: false,
            maintain_time: false,
            clear_stack: false,
            infinity_stack: false,
            real_time: false,
            peace_only: false,
            held_back: false,
            ends_at_share: None,
            ends_at_damage: None,
            cancelled_by: Vec::new(),
        }
    }
}

impl AbnormalityRule {
    /// Whether `condition` ends the abnormality; `categories` are those of the skill that
    /// caused it, if any.
    pub fn cancelled_by(&self, condition: CancelCondition, categories: &[i32]) -> bool {
        self.cancelled_by.iter().any(|&(code, category)| {
            code == condition as u8 && (category == 0 || categories.contains(&category))
        })
    }
}

impl AbnormalityRule {
    /// Whether damage to its holder can end the abnormality.
    pub fn counts_damage(&self) -> bool {
        self.ends_at_share.is_some() || self.ends_at_damage.is_some()
    }

    /// Whether `damage` since it began ends it on a holder with `max_hp`.
    pub fn ended_by_damage(&self, damage: i64, max_hp: i64) -> bool {
        let damage = damage as f64;
        self.ends_at_share
            .is_some_and(|share| damage / max_hp.max(1) as f64 >= share)
            || self.ends_at_damage.is_some_and(|most| damage >= most)
    }
}

/// The rule of abnormality `id`.
pub fn abnormality_rule(id: u32) -> &'static AbnormalityRule {
    static TABLE: OnceLock<HashMap<u32, AbnormalityRule>> = OnceLock::new();
    static UNLISTED: OnceLock<AbnormalityRule> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ABNORMALITY_RULES)
                .map(|row| {
                    let flags = row.text(6);
                    let has = |name| flags.split(',').any(|flag| flag == name);
                    let limit = |code: &str| {
                        row.text(7)
                            .split(',')
                            .filter_map(|condition| condition.split_once(':'))
                            .find(|&(known, _)| known == code)
                            .and_then(|(_, value)| value.parse().ok())
                    };
                    let rule = AbnormalityRule {
                        max_stacks: row.get::<u32>(1).max(1),
                        start_stacks: row.get(2),
                        levels: row.get(3)..=row.get(4),
                        needs: Some(row.get(5)).filter(|&id| id != 0),
                        no_refresh: has("no_refresh"),
                        no_overwrite: has("no_overwrite"),
                        maintain_time: has("maintain_time"),
                        clear_stack: has("clear_stack"),
                        infinity_stack: has("infinity_stack"),
                        real_time: has("real_time"),
                        peace_only: has("peace_only"),
                        held_back: has("held_back"),
                        ends_at_share: limit("15"),
                        ends_at_damage: limit("21"),
                        // Fractional values belong to conditions that are not modelled.
                        cancelled_by: row
                            .text(7)
                            .split(',')
                            .filter_map(|condition| {
                                let (code, category) =
                                    condition.split_once(':').unwrap_or((condition, "0"));
                                Some((code.parse().ok()?, category.parse().ok()?))
                            })
                            .collect(),
                    };
                    (row.get(0), rule)
                })
                .collect()
        })
        .get(&id)
        .unwrap_or_else(|| UNLISTED.get_or_init(AbnormalityRule::default))
}

/// Most stacks abnormality `id` holds at once.
pub fn abnormality_max_stacks(id: u32) -> u32 {
    abnormality_rule(id).max_stacks
}

/// Parameters of one abnormality effect (`combat/abnormality_effect_rules.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AbnormalityEffectRule {
    /// What it selects depends on the effect: when a follow-up begins (223), whether a companion
    /// ends with its owner (264), what a final HP share refers to (221).
    pub variation: f64,
    /// Bounds of one periodic change per stack (51, 52, 53).
    pub limits: [f64; 2],
}

/// Parameters of the effect of type `effect` with `value` on abnormality `id`; `None` when they
/// are unknown because only the current client data has the effect.
pub fn abnormality_effect_rule(id: u32, effect: i32, value: f64) -> Option<AbnormalityEffectRule> {
    type Rules = HashMap<(u32, i32), Vec<(f64, AbnormalityEffectRule)>>;
    static TABLE: OnceLock<Rules> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut rules = Rules::new();
            for row in rows(crate::tables::ABNORMALITY_EFFECT_RULES) {
                rules.entry((row.get(0), row.get(1))).or_default().push((
                    row.get(2),
                    AbnormalityEffectRule {
                        variation: row.get(3),
                        limits: [row.get(4), row.get(5)],
                    },
                ));
            }
            rules
        })
        .get(&(id, effect))?
        .iter()
        // Shares reach this as single precision; IDs are whole and must match exactly.
        .find(|(known, _)| {
            *known == value || (value.fract() != 0.0 && *known as f32 == value as f32)
        })
        .map(|&(_, rule)| rule)
}

/// Stacks abnormality `id` needs before its effect 248 puts `target` on the holder.
pub fn abnormality_stack_trigger(id: u32, target: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(u32, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ABNORMALITY_STACK_TRIGGERS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(id, target))
        .copied()
}
