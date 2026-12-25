// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::{Row, rows};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
/// The skill whose curated rows count for `skill_id`: itself, or the button that turns into it
/// (`combat/skills/button_rows.tsv`). GF has split some buttons in two since these tables were
/// made; what the played skill does is the same as before. Every lookup by class and skill goes
/// through here.
pub(super) fn rows_of(template_id: u32, skill_id: u32) -> u32 {
    static TABLE: OnceLock<HashMap<(i32, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_BUTTON_ROWS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(class_of(template_id), skill_id))
        .copied()
        .unwrap_or(skill_id)
}

/// The class and the skill by which a table is asked for `skill_id`.
fn key_of(template_id: u32, skill_id: u32) -> (i32, u32) {
    (class_of(template_id), rows_of(template_id, skill_id))
}

/// Aggro effects of a player skill's hit areas (`Area/Effect`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkillAggro {
    /// Flat aggro added per hit (`AggroDiff`).
    pub aggro: f64,
    /// Flat anger added per hit (`AngerDiff`).
    pub anger: f64,
    /// Highest NPC level the taunt works on (`TauntAggro@levelLimit`); 0 without a taunt.
    pub taunt_level: i32,
    /// How long the caster is forced to the top of the hate list (`TopAggro@duration`).
    pub top_aggro_ms: u32,
}

/// Aggro effects of `skill_id` for the class of `template_id` (`combat/skills/aggro.tsv`).
pub fn skill_aggro(template_id: u32, skill_id: u32) -> Option<SkillAggro> {
    static TABLE: OnceLock<HashMap<(i32, u32), SkillAggro>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_AGGRO)
                .map(|row| {
                    (
                        (row.get(0), row.get(1)),
                        SkillAggro {
                            aggro: row.get(2),
                            anger: row.get(3),
                            taunt_level: row.get::<f64>(4) as i32,
                            top_aggro_ms: row.get::<f64>(5) as u32,
                        },
                    )
                })
                .collect()
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// What a landed targeting gives its caster (`combat/skills/on_hit_gains.tsv`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OnHitGain {
    pub hp: f64,
    pub mp: f64,
    /// Class resource (stamina, rage, chi, ragnarok, willpower).
    pub stamina: f64,
    /// Fractions of the maximum, added to `hp` and `mp`.
    pub hp_rate: f64,
    pub mp_rate: f64,
    /// The gain counts once however many targets were struck (`...OnlyOne`).
    pub flat_hp: bool,
    pub flat_mp: bool,
    pub flat_stamina: bool,
    /// Abnormality the caster gets with this chance; zero for none.
    pub abnormality: u32,
    pub chance: f64,
}

/// Key of a per-targeting table: class, skill and place in `TargetingList`.
type TargetingKey = (i32, u32, u32);

fn by_targeting<T: Clone>(
    table: crate::tables::Table,
    read: impl Fn(&crate::table::Row) -> T,
) -> HashMap<TargetingKey, Vec<T>> {
    let mut found = HashMap::<_, Vec<T>>::new();
    for row in rows(table) {
        let value = read(&row);
        for place in row.text(2).split(',') {
            let place = place
                .parse()
                .unwrap_or_else(|_| panic!("{}:{}: invalid targeting", row.name, row.line));
            found
                .entry((row.get(0), row.get(1), place))
                .or_default()
                .push(value.clone());
        }
    }
    found
}

fn targeting_key(template_id: u32, skill_id: u32, targeting: i32) -> Option<TargetingKey> {
    Some((
        (template_id % 100) as i32 - 1,
        rows_of(template_id, skill_id),
        u32::try_from(targeting).ok()?,
    ))
}

/// The gains of one targeting of `skill_id` for the class of `template_id`.
pub fn on_hit_gains(template_id: u32, skill_id: u32, targeting: i32) -> &'static [OnHitGain] {
    static TABLE: OnceLock<HashMap<TargetingKey, Vec<OnHitGain>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        by_targeting(crate::tables::SKILL_ON_HIT_GAINS, |row| {
            let flat = row.text(8);
            OnHitGain {
                hp: row.get(3),
                mp: row.get(4),
                stamina: row.get(5),
                hp_rate: row.get(6),
                mp_rate: row.get(7),
                flat_hp: flat.contains('h'),
                flat_mp: flat.contains('m'),
                flat_stamina: flat.contains('s'),
                abnormality: row.get(9),
                chance: row.get(10),
            }
        })
    });
    targeting_key(template_id, skill_id, targeting)
        .and_then(|key| table.get(&key))
        .map_or(&[], Vec::as_slice)
}

/// The share of the maximum class resource that `skill_id` gives its caster by itself, whether or
/// not it strikes anybody (`combat/skills/own_resource.tsv`).
pub fn own_resource(template_id: u32, skill_id: u32) -> Option<f64> {
    static TABLE: OnceLock<HashMap<(i32, u32), f64>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::SKILL_OWN_RESOURCE) {
                let given = ids::<u32>(&row, 2);
                table.extend(given.map(|skill| ((row.get(0), skill), row.get(1))));
            }
            table
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// What a skill makes of the damage its caster takes while it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct DamageTaken {
    pub share: f64,
    /// Milliseconds of the skill at normal speed; `None` for all of it.
    pub window: Option<std::ops::Range<u32>>,
}

/// The share of the damage that the caster of `skill_id` takes meanwhile
/// (`combat/skills/damage_taken.tsv`).
pub fn skill_damage_taken(template_id: u32, skill_id: u32) -> Option<&'static DamageTaken> {
    static TABLE: OnceLock<HashMap<(i32, u32), DamageTaken>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::SKILL_DAMAGE_TAKEN) {
                let taken = DamageTaken {
                    share: row.get(1),
                    window: Some(row.get(2)..row.get(3)).filter(|window| !window.is_empty()),
                };
                let skills = ids::<u32>(&row, 4);
                table.extend(skills.map(|skill| ((row.get(0), skill), taken.clone())));
            }
            table
        })
        .get(&key_of(template_id, skill_id))
}

/// The abnormality that the charge `skill_id` puts on its caster as long as it is held
/// (`combat/skills/charge_abnormalities.tsv`).
pub fn charge_abnormality(template_id: u32, skill_id: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(i32, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::SKILL_CHARGE_ABNORMALITIES) {
                let charges = ids::<u32>(&row, 2);
                table.extend(charges.map(|skill| ((row.get(0), skill), row.get(1))));
            }
            table
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// Factor on the critical chance of one targeting: its own
/// (`combat/skills/targeting_critical_rates.tsv`), else that of the skill
/// (`combat/skills/critical_rates.tsv`), else 1.
pub fn targeting_critical_rate(template_id: u32, skill_id: u32, targeting: i32) -> f64 {
    static TARGETINGS: OnceLock<HashMap<TargetingKey, Vec<f64>>> = OnceLock::new();
    static SKILLS: OnceLock<HashMap<(i32, u32), f64>> = OnceLock::new();
    let targetings = TARGETINGS
        .get_or_init(|| by_targeting(crate::tables::TARGETING_CRITICAL_RATES, |row| row.get(3)));
    let skills = SKILLS.get_or_init(|| {
        rows(crate::tables::SKILL_CRITICAL_RATES)
            .map(|row| ((row.get(0), row.get(1)), row.get(2)))
            .collect()
    });
    targeting_key(template_id, skill_id, targeting)
        .and_then(|key| targetings.get(&key)?.first())
        .or_else(|| skills.get(&key_of(template_id, skill_id)))
        .copied()
        .unwrap_or(1.0)
}

/// Active skills reserved for Class Enhancement. Skill IDs can belong to other classes too.
pub fn class_enhancement_skill(class: i32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| class_skills(crate::tables::CLASS_ENHANCEMENT))
        .contains(&(class, skill_id))
}

/// Whether the second hit of `skill_id` needs its target in a certain hit reaction
/// (`combat/skills/second_hit_reactions.tsv`).
pub fn second_hit_needs_reaction(template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| class_skills(crate::tables::SECOND_HIT_REACTIONS))
        .contains(&key_of(template_id, skill_id))
}

/// Whether the cooldown of `skill_id` starts with its first landed hit instead of the cast
/// (`combat/skills/cooldown_on_hit.tsv`).
pub fn cooldown_starts_on_hit(template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| class_skills(crate::tables::SKILL_COOLDOWN_ON_HIT))
        .contains(&key_of(template_id, skill_id))
}

/// Whether a block stops the player skill `skill_id` from every side, not only from the front
/// (`combat/skills/blockable_all_around.tsv`).
pub fn blockable_all_around(template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| class_skills(crate::tables::SKILL_BLOCKABLE_ALL_AROUND))
        .contains(&key_of(template_id, skill_id))
}

/// The abnormality left on the blocker when an attack that ignores blocks ends `skill_id`, a
/// block that lets no damage through (Shield Wall, `combat/skills/shield_walls.tsv`); `None`
/// for ordinary blocks.
pub fn shield_wall(template_id: u32, skill_id: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(i32, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SHIELD_WALLS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// Whether the projectile `skill_id` ends with its first hit
/// (`combat/skills/vanishing_projectiles.tsv`).
pub fn projectile_vanishes(template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| class_skills(crate::tables::VANISHING_PROJECTILES))
        .contains(&key_of(template_id, skill_id))
}

/// What a targeting of a player skill asks of whom it strikes.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillTargetCondition {
    /// The target carries an abnormality of one of these kinds; an empty list asks for none.
    pub kinds: Vec<i32>,
    /// It carries none of these.
    pub not_kinds: Vec<i32>,
    /// An earlier targeting of the same cast has struck it.
    pub struck: bool,
}

/// What the targeting at `targeting` of `skill_id` asks of its targets
/// (`combat/skills/target_conditions.tsv`). Others do not notice it.
pub fn skill_target_condition(
    template_id: u32,
    skill_id: u32,
    targeting: i32,
) -> Option<&'static SkillTargetCondition> {
    type Conditions = HashMap<((i32, u32), i32), &'static SkillTargetCondition>;
    static ROWS: OnceLock<Vec<SkillTargetCondition>> = OnceLock::new();
    static TABLE: OnceLock<Conditions> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let kinds = |row: &Row, column| match row.text(column) {
                "" => Vec::new(),
                _ => ids(row, column).collect(),
            };
            let table = || rows(crate::tables::SKILL_TARGET_CONDITIONS);
            let conditions = ROWS.get_or_init(|| {
                let condition = |row: Row| SkillTargetCondition {
                    kinds: kinds(&row, 2),
                    not_kinds: kinds(&row, 3),
                    struck: row.get::<u8>(4) != 0,
                };
                table().map(condition).collect()
            });
            let mut found = HashMap::new();
            for (row, condition) in table().zip(conditions) {
                let (class, targeting) = (row.get(0), row.get(1));
                let skills = ids(&row, 5).map(|skill| (((class, skill), targeting), condition));
                found.extend(skills);
            }
            found
        })
        .get(&(key_of(template_id, skill_id), targeting))
        .copied()
}

/// Whether `skill_id` only lets its caster aim, so the skill that follows takes the price of both
/// (`combat/skills/aiming.tsv`).
pub fn only_aims(template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| class_skills(crate::tables::SKILL_AIMING))
        .contains(&key_of(template_id, skill_id))
}

/// Whether `skill_id` carries its caster to the place it has picked, in its first stage
/// (`combat/skills/leaps.tsv`).
pub fn leaps_to_its_place(template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| class_skills(crate::tables::SKILL_LEAPS))
        .contains(&key_of(template_id, skill_id))
}

/// Skills that let monsters forget their caster (`combat/skills/aggro_resets.tsv`): the highest
/// level of such a monster, and when, from the start of the skill.
pub fn aggro_reset(template_id: u32, skill_id: u32) -> Option<&'static (i32, Vec<u32>)> {
    type Resets = HashMap<(i32, u32), (i32, Vec<u32>)>;
    static TABLE: OnceLock<Resets> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut found = HashMap::new();
            for row in rows(crate::tables::SKILL_AGGRO_RESETS) {
                let (class, reset) = (row.get(0), (row.get(1), ids(&row, 2).collect::<Vec<_>>()));
                found.extend(ids(&row, 3).map(|skill| ((class, skill), reset.clone())));
            }
            found
        })
        .get(&key_of(template_id, skill_id))
}

/// What each step of overcharging the charge `skill_id` adds to the damage of its shot, as a share
/// (`combat/skills/overcharges.tsv`).
pub fn overcharge_gain(template_id: u32, skill_id: u32) -> f64 {
    static TABLE: OnceLock<Vec<(i32, u32, u32, f64)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::SKILL_OVERCHARGES)
            .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3)))
            .collect()
    });
    let (class, skill) = key_of(template_id, skill_id);
    let found = table
        .iter()
        .find(|&&(of, first, last, _)| of == class && (first..=last).contains(&skill));
    found.map_or(0.0, |&(.., gain)| gain)
}

/// When `skill_id` offers the party a teleport to its caster, from its start in milliseconds
/// (`combat/skills/party_summons.tsv`).
pub fn party_summon(template_id: u32, skill_id: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(i32, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut found = HashMap::new();
            for row in rows(crate::tables::SKILL_PARTY_SUMMONS) {
                let (class, delay) = (row.get(0), row.get(1));
                found.extend(ids(&row, 2).map(|skill| ((class, skill), delay)));
            }
            found
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// A skill with which a Valkyrie takes its runemarks back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunemarkReturn {
    /// The abnormality of the skill that they come with.
    pub comes_with: u32,
    /// Another one of the skill, which only the full number of marks brings.
    pub full_only: u32,
}

/// Whether `skill_id` takes runemarks back (`combat/skills/runemark_returns.tsv`).
pub fn runemark_return(template_id: u32, skill_id: u32) -> Option<RunemarkReturn> {
    static TABLE: OnceLock<HashMap<(i32, u32), RunemarkReturn>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut found = HashMap::new();
            for row in rows(crate::tables::SKILL_RUNEMARK_RETURNS) {
                let class = row.get(0);
                let back = RunemarkReturn {
                    comes_with: row.get(1),
                    full_only: row.get(2),
                };
                found.extend(ids(&row, 3).map(|skill| ((class, skill), back)));
            }
            found
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// A projectile that chains whom it strikes and pulls them to itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capture {
    /// When it pulls, from its own beginning.
    pub pull_ms: i32,
    /// How far ahead of it they end.
    pub ahead: f32,
}

/// Whether the projectile `skill_id` pulls whom it struck (`combat/skills/captures.tsv`).
pub fn capture(template_id: u32, skill_id: u32) -> Option<Capture> {
    static TABLE: OnceLock<HashMap<(i32, u32), Capture>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut found = HashMap::new();
            for row in rows(crate::tables::SKILL_CAPTURES) {
                let class = row.get(0);
                let capture = Capture {
                    pull_ms: row.get(1),
                    ahead: row.get(2),
                };
                found.extend(ids(&row, 3).map(|skill| ((class, skill), capture)));
            }
            found
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// A skill whose caster switches places with whom its cable holds.
#[derive(Debug)]
pub struct PlaceSwap {
    /// The abnormality of the cable, and its end.
    pub cable: u32,
    pub gone: super::Removal,
    /// What lets the caster switch places, or appear behind one that does not give way.
    pub ready: u32,
    pub ready_behind: u32,
    /// What the target gets when it has moved.
    pub stun: u32,
    /// The skills that appear behind the target.
    pub behind: Vec<u32>,
}

/// The [`PlaceSwap`] of the class of `template_id` (`combat/skills/place_swaps.tsv`).
pub fn place_swap(template_id: u32) -> Option<&'static PlaceSwap> {
    static TABLE: OnceLock<HashMap<i32, PlaceSwap>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::SKILL_PLACE_SWAPS)
            .map(|row| {
                let cable = row.get(1);
                let swap = PlaceSwap {
                    cable,
                    gone: super::Removal::Whole(cable),
                    ready: row.get(2),
                    ready_behind: row.get(3),
                    stun: row.get(4),
                    behind: ids(&row, 5).collect(),
                };
                (row.get(0), swap)
            })
            .collect()
    });
    table.get(&key_of(template_id, 0).0)
}

/// What a skill does with whom its strike has caught on a hook.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hook {
    /// From the start of the skill.
    pub at_ms: i32,
    pub kind: HookKind,
    /// How far ahead of the caster the targets end.
    pub ahead: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HookKind {
    /// It drags whom its strike has caught.
    Drag,
    /// It fetches the ally on whom the caster has locked.
    Fetch,
    /// The caster flies to its target.
    Fly,
    /// The caster switches places with whom it has marked ([`place_swap`]).
    Swap,
}

/// The hook of `skill_id` (`combat/skills/hooks.tsv`).
pub fn skill_hook(template_id: u32, skill_id: u32) -> Option<Hook> {
    static TABLE: OnceLock<HashMap<(i32, u32), Hook>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut found = HashMap::new();
            for row in rows(crate::tables::SKILL_HOOKS) {
                let class = row.get(0);
                let hook = Hook {
                    at_ms: row.get(1),
                    kind: match row.text(2) {
                        "drag" => HookKind::Drag,
                        "fetch" => HookKind::Fetch,
                        "fly" => HookKind::Fly,
                        "swap" => HookKind::Swap,
                        other => panic!("hooks.tsv: {other}"),
                    },
                    ahead: row.get(3),
                };
                found.extend(ids(&row, 4).map(|skill| ((class, skill), hook)));
            }
            found
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// How long the second hits of `skill_id` wait after the hit they follow, besides their own time
/// (`combat/skills/second_hit_delays.tsv`).
pub fn second_hit_delay_ms(template_id: u32, skill_id: u32) -> u64 {
    static TABLE: OnceLock<HashMap<(i32, u32), u64>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SECOND_HIT_DELAYS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&key_of(template_id, skill_id))
        .copied()
        .unwrap_or(0)
}

/// What the client data does not tell about the flight of a projectile
/// (`combat/skills/projectile_flights.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileFlight {
    /// It turns around when its second targeting begins and flies back to its caster, through
    /// everybody again.
    pub returns: bool,
    /// Speed, range and radius of one flight straight to the crosshair, in place of the authored
    /// launch.
    pub course: Option<[f32; 3]>,
    /// It goes off at the first it meets and strikes everybody in the area of that strike,
    /// instead of flying through them.
    pub bursts: bool,
    /// What a shot of its caster sets off goes off at the end of its way at the latest.
    pub ends_in_blast: bool,
}

/// The rules for the flight of the projectile `skill_id`, if it has any of its own.
pub fn projectile_flight(template_id: u32, skill_id: u32) -> Option<ProjectileFlight> {
    static TABLE: OnceLock<HashMap<(i32, u32), ProjectileFlight>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::PROJECTILE_FLIGHTS)
                .map(|row| {
                    let flight = ProjectileFlight {
                        returns: row.get::<u8>(2) == 1,
                        course: (row.text(3) != "-").then(|| [row.get(3), row.get(4), row.get(5)]),
                        bursts: row.get::<u8>(6) == 1,
                        ends_in_blast: row.get::<u8>(7) == 1,
                    };
                    ((row.get(0), row.get(1)), flight)
                })
                .collect()
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// The glyph that turns `skill_id` into another skill, and that skill
/// (`combat/skills/crest_connections.tsv`).
pub fn crest_connection(template_id: u32, skill_id: u32) -> Option<(i32, u32)> {
    static TABLE: OnceLock<HashMap<(i32, u32), (i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_CREST_CONNECTIONS)
                .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
                .collect()
        })
        .get(&(class_of(template_id), skill_id))
        .copied()
}

/// What monsters that hate somebody feel for a caster who helps them with `skill_id`, whatever
/// the help was worth (`combat/skills/support_aggro.tsv`).
pub fn support_aggro(template_id: u32, skill_id: u32) -> Option<f64> {
    static TABLE: OnceLock<HashMap<(i32, u32), f64>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::SKILL_SUPPORT_AGGRO) {
                let (class, amount) = (row.get(0), row.get(1));
                table.extend(ids(&row, 2).map(|skill| ((class, skill), amount)));
            }
            table
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// What an area of a skill has to do with runemarks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunemarkRule {
    /// Its place in the skill.
    pub targeting: u32,
    pub area: u32,
    /// It is meant for the marks the Valkyrie holds itself after their enemy died.
    pub own: bool,
    /// Marks its hit adds, or takes when negative.
    pub count: i32,
    /// How many marks it needs.
    pub marks: std::ops::RangeInclusive<u32>,
}

/// The runemark rules of `skill_id` (`combat/skills/runemarks.tsv`).
pub fn runemark_rules(template_id: u32, skill_id: u32) -> &'static [RunemarkRule] {
    static TABLE: OnceLock<HashMap<(i32, u32), Vec<RunemarkRule>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::<_, Vec<RunemarkRule>>::new();
            for row in rows(crate::tables::SKILL_RUNEMARKS) {
                let class: i32 = row.get(0);
                let rule = RunemarkRule {
                    targeting: row.get(1),
                    area: row.get(2),
                    own: row.get::<u8>(3) != 0,
                    count: row.get(4),
                    marks: row.get(5)..=row.get(6),
                };
                for skill in ids::<u32>(&row, 7) {
                    table.entry((class, skill)).or_default().push(rule.clone());
                }
            }
            table
        })
        .get(&key_of(template_id, skill_id))
        .map_or(&[], Vec::as_slice)
}

/// How the power of a skill follows the HP of somebody.
struct PowerByHp {
    /// The HP of its caster count, not those of its target.
    own: bool,
    /// The share of the power in equal steps from full HP down.
    shares: Vec<f64>,
}

/// The share of its power that `skill_id` strikes with, given which part of their HP its caster
/// and its target have left (`combat/skills/power_by_hp.tsv`). A step includes its lower end.
pub fn power_by_hp(template_id: u32, skill_id: u32, own_hp: f64, target_hp: f64) -> f64 {
    static TABLE: OnceLock<HashMap<(i32, u32), std::sync::Arc<PowerByHp>>> = OnceLock::new();
    let rule = TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::SKILL_POWER_BY_HP) {
                let class: i32 = row.get(0);
                let rule = std::sync::Arc::new(PowerByHp {
                    own: match row.text(1) {
                        "own" => true,
                        "target" => false,
                        other => panic!("unknown HP {other}"),
                    },
                    shares: ids(&row, 2).collect(),
                });
                for skill in ids::<u32>(&row, 3) {
                    table.insert((class, skill), rule.clone());
                }
            }
            table
        })
        .get(&key_of(template_id, skill_id));
    rule.map_or(1.0, |rule| {
        let hp = if rule.own { own_hp } else { target_hp };
        let steps = rule.shares.len();
        let above = (hp.clamp(0.0, 1.0) * steps as f64) as usize;
        rule.shares[(steps - 1).saturating_sub(above)]
    })
}

/// The abnormality of a Valkyrie from the runemark with this number on, and the one it gets when
/// the marked enemy dies with so many (`combat/skills/runemark_gifts.tsv`); `0` for none.
pub fn runemark_gifts(marks: u32) -> (u32, u32) {
    all_runemark_gifts()
        .get(&marks)
        .copied()
        .unwrap_or_default()
}

/// Whether an abnormality comes with runemarks and means nothing without them.
pub fn comes_with_runemarks(abnormality: u32) -> bool {
    all_runemark_gifts()
        .values()
        .any(|&(held, left)| abnormality == held || abnormality == left)
}

fn all_runemark_gifts() -> &'static HashMap<u32, (u32, u32)> {
    static TABLE: OnceLock<HashMap<u32, (u32, u32)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::RUNEMARK_GIFTS)
            .map(|row| (row.get(0), (row.get(1), row.get(2))))
            .collect()
    })
}

/// The place of an element of the Sorcerer on the gauge of the client.
fn element(row: &Row, column: usize) -> Option<usize> {
    match row.text(column) {
        "fire" => Some(0),
        "ice" => Some(1),
        "arcane" => Some(2),
        "-" => None,
        other => panic!("unknown element {other}"),
    }
}

/// The element that a hit of `skill_id` charges (`combat/skills/elements.tsv`): fire (0), ice (1)
/// or arcane (2).
pub fn skill_element(template_id: u32, skill_id: u32) -> Option<usize> {
    static TABLE: OnceLock<HashMap<(i32, u32), usize>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::SKILL_ELEMENTS) {
                let class: i32 = row.get(0);
                let charged = element(&row, 1).expect("a skill charges an element");
                for skill in ids::<u32>(&row, 2) {
                    table.insert((class, skill), charged);
                }
            }
            table
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// What charged elements open for a Sorcerer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fusion {
    pub class: i32,
    /// The element that is not charged; `None` when all of them are.
    pub lacks: Option<usize>,
    /// It lasts as long as the Fusion is open.
    pub abnormality: u32,
    /// The skill it opens, whose start uses up all elements.
    pub skill: u32,
}

/// The Fusion skills (`combat/skills/fusions.tsv`).
pub fn fusions() -> &'static [Fusion] {
    static TABLE: OnceLock<Vec<Fusion>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::SKILL_FUSIONS)
            .map(|row| Fusion {
                class: row.get(0),
                lacks: element(&row, 1),
                abnormality: row.get(2),
                skill: row.get(3),
            })
            .collect()
    })
}

/// How a block with a skill can be perfect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerfectBlock {
    /// How long after its start; `0` for as long as it is held.
    pub window_ms: u32,
    /// What it brings its holder; `0` for nothing.
    pub abnormality: u32,
}

/// How skills of a class block, besides what the catalog says.
#[derive(Default)]
struct Blocks {
    perfect: HashMap<u32, PerfectBlock>,
    /// The perfect block of all others.
    usual: Option<PerfectBlock>,
}

/// The perfect block of `skill_id`, if it has one (`combat/skills/perfect_blocks.tsv`).
pub fn perfect_block(template_id: u32, skill_id: u32) -> Option<PerfectBlock> {
    static TABLE: OnceLock<HashMap<i32, Blocks>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<i32, Blocks> = HashMap::new();
        for row in rows(crate::tables::SKILL_PERFECT_BLOCKS) {
            let blocks = table.entry(row.get(0)).or_default();
            let block = PerfectBlock {
                window_ms: row.get(1),
                abnormality: row.get(2),
            };
            if row.text(3) == "*" {
                blocks.usual = Some(block);
            } else {
                let skills = ids::<u32>(&row, 3);
                blocks.perfect.extend(skills.map(|skill| (skill, block)));
            }
        }
        table
    });
    let blocks = table.get(&class_of(template_id))?;
    blocks.perfect.get(&skill_id).copied().or(blocks.usual)
}

/// Whether a block with `skill_id` stops monsters alone and no players
/// (`combat/skills/blocks_monsters_only.tsv`).
pub fn blocks_monsters_only(template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(i32, u32)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::SKILL_BLOCKS_MONSTERS_ONLY)
            .flat_map(|row| {
                let class = row.get(0);
                let skills: Vec<_> = ids::<u32>(&row, 1).collect();
                skills.into_iter().map(move |skill| (class, skill))
            })
            .collect()
    });
    table.contains(&(class_of(template_id), skill_id))
}

/// The shares of its maximum HP and MP a dead player gets up with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resurrection {
    pub hp: f64,
    pub mp: f64,
}

/// What `skill_id` offers a dead player (`combat/skills/resurrections.tsv`). The skills of
/// scrolls belong to no class.
pub fn resurrection(template_id: u32, skill_id: u32) -> Option<Resurrection> {
    static TABLE: OnceLock<HashMap<(i32, u32), Resurrection>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::SKILL_RESURRECTIONS) {
                let class = match row.text(0) {
                    "common" => class_of(COMMON_TEMPLATE),
                    _ => row.get(0),
                };
                let offer = Resurrection {
                    hp: row.get(1),
                    mp: row.get(2),
                };
                table.extend(ids(&row, 3).map(|skill| ((class, skill), offer)));
            }
            table
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// What a skill takes off its targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cleanse {
    /// The kinds of abnormalities it takes off, buffs too: a stance or an aura that is switched
    /// off or makes room for another. Without any it takes off all debuffs.
    pub kinds: Vec<i32>,
    /// The highest level it takes off, if it takes any.
    pub level: Option<i32>,
    /// It ends staggers and knockdowns.
    pub reactions: bool,
}

/// What `skill_id` of a player takes off the enemies it strikes (`combat/skills/dispels.tsv`).
pub fn skill_dispel(template_id: u32, skill_id: u32) -> Option<&'static super::Removal> {
    static TABLE: OnceLock<HashMap<(i32, u32), super::Removal>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut found = HashMap::new();
            for row in rows(crate::tables::SKILL_DISPELS) {
                let (class, level) = (row.get(0), row.get(1));
                let buffs = super::Removal::Buffs { level };
                found.extend(ids(&row, 2).map(|skill| ((class, skill), buffs)));
            }
            found
        })
        .get(&key_of(template_id, skill_id))
}

/// Whether no skill takes abnormality `id` off, although its level would allow it
/// (`combat/skills/uncleansable.tsv`).
pub fn uncleansable(id: u32) -> bool {
    static TABLE: OnceLock<HashSet<u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::UNCLEANSABLE)
                .map(|row| row.get(0))
                .collect()
        })
        .contains(&id)
}

/// What the targeting `targeting_id` of `skill_id` takes off (`combat/skills/cleanses.tsv`).
pub fn cleanse(template_id: u32, skill_id: u32, targeting_id: i32) -> Option<&'static Cleanse> {
    static TABLE: OnceLock<HashMap<(i32, u32, i32), Cleanse>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::SKILL_CLEANSES) {
                let class: i32 = row.get(0);
                let kinds = match row.text(1) {
                    "-" => Vec::new(),
                    _ => ids(&row, 1).collect(),
                };
                let cleanse = Cleanse {
                    kinds,
                    level: (row.text(2) != "-").then(|| row.get(2)),
                    reactions: row.get::<u8>(3) != 0,
                };
                for skill in ids(&row, 5) {
                    for targeting in ids(&row, 4) {
                        table.insert((class, skill, targeting), cleanse.clone());
                    }
                }
            }
            table
        })
        .get(&(
            class_of(template_id),
            rows_of(template_id, skill_id),
            targeting_id,
        ))
}

/// The IDs a cell lists.
fn ids<T: std::str::FromStr>(row: &Row, column: usize) -> impl Iterator<Item = T> {
    row.text(column).split(',').map(|id| {
        id.parse()
            .unwrap_or_else(|_| panic!("{}:{}: invalid ID", row.name, row.line))
    })
}

/// The template of the skills of items and other common ones.
pub const COMMON_TEMPLATE: u32 = 9_999;

/// The skill that turns off what the common skill `skill_id` turned on: the catalog holds no
/// common skills, and a skill book teaches only the first of the two.
pub fn common_switch(skill_id: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<u32, u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::COMMON_SWITCHES)
                .map(|row| (row.get(0), row.get(1)))
                .collect()
        })
        .get(&skill_id)
        .copied()
}

fn class_of(template_id: u32) -> i32 {
    (template_id % 100) as i32 - 1
}

/// The `(class_id, skill_id)` pairs a table starts with.
fn class_skills(table: crate::tables::Table) -> HashSet<(i32, u32)> {
    rows(table).map(|row| (row.get(0), row.get(1))).collect()
}

/// Whom an area for the caster's side takes first when more stand in it than it may reach.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FriendlyOrder {
    /// The nearest.
    #[default]
    Distance,
    /// Those straight ahead of the caster.
    Direction,
    /// Those with the fewest HP.
    LowestHp,
}

/// How the areas of a player skill for its caster's side find their targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FriendlyRule {
    pub order: FriendlyOrder,
    pub through_walls: bool,
    /// The height counts from the ground under each target.
    pub on_ground: bool,
}

/// The rule of `skill_id` for the class of `template_id` (`combat/skills/friendly_areas.tsv`).
pub fn friendly_rule(template_id: u32, skill_id: u32) -> FriendlyRule {
    static TABLE: OnceLock<HashMap<(i32, u32), FriendlyRule>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for row in rows(crate::tables::SKILL_FRIENDLY_AREAS) {
            let rule = FriendlyRule {
                order: match row.text(1) {
                    "distance" => FriendlyOrder::Distance,
                    "direction" => FriendlyOrder::Direction,
                    "lowest_hp" => FriendlyOrder::LowestHp,
                    other => panic!("{}:{}: unknown order {other}", row.name, row.line),
                },
                through_walls: row.get::<u8>(2) != 0,
                on_ground: row.get::<u8>(3) != 0,
            };
            for skill in row.text(4).split(',') {
                let skill = skill
                    .parse()
                    .unwrap_or_else(|_| panic!("{}:{}: invalid skill", row.name, row.line));
                table.insert((row.get(0), skill), rule);
            }
        }
        table
    });
    let class = (template_id % 100) as i32 - 1;
    table
        .get(&(class, rows_of(template_id, skill_id)))
        .copied()
        .unwrap_or_default()
}

/// A drop a skill puts on the ground (`combat/skills/motes.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mote {
    pub item_id: u32,
    pub delay_ms: u32,
    /// How far ahead of the caster a full charge puts it.
    pub distance: f32,
}

/// The mote `skill_id` makes.
pub fn mote(template_id: u32, skill_id: u32) -> Option<Mote> {
    static TABLE: OnceLock<HashMap<(i32, u32), Mote>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_MOTES)
                .map(|row| {
                    let mote = Mote {
                        item_id: row.get(2),
                        delay_ms: row.get(3),
                        distance: row.get(4),
                    };
                    ((row.get(0), row.get(1)), mote)
                })
                .collect()
        })
        .get(&key_of(template_id, skill_id))
        .copied()
}

/// An NPC a player skill summons (`combat/skills/player_summons.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerSummon {
    pub delay_ms: u32,
    pub hunting_zone_id: u16,
    pub template_id: u32,
    pub distance: f32,
    /// HP per HP the owner sacrificed for the cast.
    pub hp_ratio: f32,
    /// HP per maximum HP of the owner.
    pub bonus_hp_rate: f32,
    /// Attack per weapon attack of the owner.
    pub atk_ratio: f32,
    /// Defence per gear defence of the owner.
    pub def_ratio: f32,
    pub aggro_rate: f32,
    pub lifetime_ms: u32,
    pub owner_abnormality_id: u32,
}

/// The NPC `skill_id` summons for the player template `template_id`.
pub fn player_summon(template_id: u32, skill_id: u32) -> Option<PlayerSummon> {
    static TABLE: OnceLock<HashMap<(u32, u32), PlayerSummon>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::PLAYER_SUMMONS)
                .map(|row| {
                    (
                        (row.get(0), row.get(1)),
                        PlayerSummon {
                            delay_ms: row.get(2),
                            hunting_zone_id: row.get(3),
                            template_id: row.get(4),
                            distance: row.get(5),
                            hp_ratio: row.get(6),
                            atk_ratio: row.get(7),
                            def_ratio: row.get(8),
                            aggro_rate: row.get(9),
                            lifetime_ms: row.get(10),
                            owner_abnormality_id: row.get(11),
                            bonus_hp_rate: row.get(12),
                        },
                    )
                })
                .collect()
        })
        .get(&(template_id, rows_of(template_id, skill_id)))
        .copied()
}

/// Edge one targeting of `skill_id` gives the class of `template_id` when it lands (Warrior,
/// `combat/skills/edge_gain.tsv`).
pub fn skill_edge_gain(template_id: u32, skill_id: u32, targeting: i32) -> u32 {
    static TABLE: OnceLock<HashMap<TargetingKey, Vec<u32>>> = OnceLock::new();
    let table =
        TABLE.get_or_init(|| by_targeting(crate::tables::SKILL_EDGE_GAIN, |row| row.get(3)));
    targeting_key(template_id, skill_id, targeting)
        .and_then(|key| table.get(&key)?.first())
        .copied()
        .unwrap_or(0)
}

/// What Edge adds to a hit that spends it, each at the least Edge that explodes and at the most.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeExplosion {
    /// Shares of `totalAtk` added to the power of the hit.
    pub power: [f64; 2],
    /// Factors on the critical chance.
    pub critical: [f64; 2],
}

/// The explosion of one targeting of `skill_id` (`combat/skills/edge_explosions.tsv`).
pub fn edge_explosion(template_id: u32, skill_id: u32, targeting: i32) -> Option<EdgeExplosion> {
    static TABLE: OnceLock<HashMap<TargetingKey, Vec<EdgeExplosion>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        by_targeting(crate::tables::SKILL_EDGE_EXPLOSIONS, |row| EdgeExplosion {
            power: [row.get(3), row.get(4)],
            critical: [row.get(5), row.get(6)],
        })
    });
    targeting_key(template_id, skill_id, targeting)
        .and_then(|key| table.get(&key)?.first())
        .copied()
}

/// Category predicates stripped from the client. The key includes the ordered rule and destination.
pub fn skill_connection_categories(
    template: u32,
    skill: u32,
    abnormality_rule: bool,
    index: usize,
    redirect: u32,
) -> &'static [i32] {
    type Key = (u32, u32, bool, usize, u32);
    static TABLE: OnceLock<HashMap<Key, Vec<i32>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_CONNECTIONS)
                .filter_map(|row| {
                    let categories = row
                        .text(5)
                        .split(',')
                        .map(|value| value.trim().parse().ok())
                        .collect::<Option<Vec<_>>>()?;
                    Some((
                        (
                            row.get(0),
                            row.get(1),
                            row.get::<u8>(2) != 0,
                            row.get(3),
                            row.get(4),
                        ),
                        categories,
                    ))
                })
                .collect()
        })
        .get(&(template, skill, abnormality_rule, index, redirect))
        .map_or(&[], Vec::as_slice)
}

/// The abnormalities that `skill_id` puts on its caster when it starts, with their delays in
/// milliseconds before its own speed (`combat/skills/start_abnormalities.tsv`).
pub fn start_abnormalities(template_id: u32, skill_id: u32) -> &'static [(u32, u32)] {
    type Given = HashMap<(i32, u32), Vec<(u32, u32)>>;
    static TABLE: OnceLock<Given> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = Given::new();
            for row in rows(crate::tables::SKILL_START_ABNORMALITIES) {
                let class: i32 = row.get(0);
                for skill in ids::<u32>(&row, 3) {
                    let given = (row.get(1), row.get(2));
                    table.entry((class, skill)).or_default().push(given);
                }
            }
            table
        })
        .get(&(class_of(template_id), skill_id))
        .map_or(&[], Vec::as_slice)
}

/// A guaranteed on-shot effect used by another skill's connection rule.
pub fn skill_connection_effect(template: u32, skill: u32, next: u32) -> Option<(u32, u32)> {
    type Key = (u32, u32, u32);
    static TABLE: OnceLock<HashMap<Key, (u32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_CONNECTION_EFFECTS)
                .map(|row| {
                    (
                        (row.get(0), row.get(1), row.get(2)),
                        (row.get(3), row.get(4)),
                    )
                })
                .collect()
        })
        .get(&(template, skill, next))
        .copied()
}

/// Evade follow-up redirect (`<Evade abnormalityId="..." redirectSkill="..."/>`) stripped from the
/// client DataCenter. Returns `(abnormality_id, redirect_skill_id)`.
pub fn skill_evade_redirect(template: u32, skill: u32) -> Option<(u32, u32)> {
    type Key = (u32, u32);
    static TABLE: OnceLock<HashMap<Key, (u32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_EVADE_REDIRECTS)
                .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
                .collect()
        })
        .get(&(template, skill))
        .copied()
}

/// The skill with which the counter `skill_id` strikes back (`combat/skills/counter_hits.tsv`).
pub fn counter_hit(template_id: u32, skill_id: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(i32, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::COUNTER_HITS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(class_of(template_id), skill_id))
        .copied()
}

pub struct SkillHitWindow {
    pub start_ms: u32,
    pub end_ms: u32,
    pub exception_categories: Vec<i32>,
}

pub fn skill_hit_window(
    template: u32,
    skill: u32,
    category: i32,
) -> Option<&'static SkillHitWindow> {
    type Key = (u32, u32, i32);
    static TABLE: OnceLock<HashMap<Key, SkillHitWindow>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_HIT_INVINCIBILITY)
                .map(|row| {
                    (
                        (row.get(0), row.get(1), row.get(2)),
                        SkillHitWindow {
                            start_ms: row.get(3),
                            end_ms: row.get(4),
                            exception_categories: row
                                .text(5)
                                .split(',')
                                .filter_map(|s| s.parse().ok())
                                .filter(|&id| id > 0)
                                .collect(),
                        },
                    )
                })
                .collect()
        })
        .get(&(template, rows_of(template, skill), category))
}

/// Creatures the hit-time effects of abnormality `id` are limited to, as `Abnormal@mobSize`
/// names them (`combat/abnormality_targets.tsv`); `None` for everyone.
pub fn abnormality_target(id: u32) -> Option<&'static str> {
    static TABLE: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ABNORMALITY_TARGETS)
                .map(|row| (row.get(0), row.text(1)))
                .collect()
        })
        .get(&id)
        .copied()
}

/// `min` and `max` of the effect `kind` of abnormality `id` (`combat/abnormality_ranges.tsv`).
pub fn abnormality_range(id: u32, kind: i32) -> Option<[f32; 2]> {
    static TABLE: OnceLock<HashMap<(u32, i32), [f32; 2]>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ABNORMALITY_RANGES)
                .map(|row| ((row.get(0), row.get(1)), [row.get(2), row.get(3)]))
                .collect()
        })
        .get(&(id, kind))
        .copied()
}

/// The caster's stat type and the share of it that the effect `kind` of abnormality `id` takes
/// or gives (`combat/abnormality_stat_links.tsv`).
pub fn abnormality_stat_link(id: u32, kind: i32) -> Option<(u16, f32)> {
    static TABLE: OnceLock<HashMap<(u32, i32), (u16, f32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ABNORMALITY_STAT_LINKS)
                .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
                .collect()
        })
        .get(&(id, kind))
        .copied()
}

/// Skill categories nobody may use unless an abnormality unlocks them
/// (`combat/skills/locked_categories.tsv`).
pub fn locked_skill_categories() -> &'static [i32] {
    static TABLE: OnceLock<Vec<i32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::LOCKED_SKILL_CATEGORIES)
            .map(|row| row.get(0))
            .collect()
    })
}

/// Authored air-reaction (knockup / aerial chain) rule for a player skill targeting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkillAirReaction {
    pub can_start: bool,
    pub first_duration_ms: u32,
    pub duration_ms: u32,
    pub distance: i32,
}

/// Looks up the authored air-reaction rule for a player `(template_id, skill_id, targeting)`.
pub fn skill_air_reaction(
    template_id: u32,
    skill_id: u32,
    targeting: usize,
) -> Option<SkillAirReaction> {
    let class_id = (template_id % 100) as i32 - 1;
    static TABLE: OnceLock<HashMap<(i32, u32, usize), SkillAirReaction>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_AIR_REACTIONS)
                .map(|row| {
                    (
                        (row.get(0), row.get(1), row.get(2)),
                        SkillAirReaction {
                            can_start: row.get::<u8>(3) != 0,
                            first_duration_ms: row.get(4),
                            duration_ms: row.get(5),
                            distance: row.get(6),
                        },
                    )
                })
                .collect()
        })
        .get(&(class_id, rows_of(template_id, skill_id), targeting))
        .copied()
}
