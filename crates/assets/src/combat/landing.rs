// SPDX-License-Identifier: AGPL-3.0-only
//! Whether an abnormality lands on its target: rates of the skills, strength and resistance of
//! creatures, and what running skills protect from. The client data has none of this.

use super::skills::rows_of;
use crate::table::{Row, rows};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::OnceLock;

/// How surely a skill puts one of its abnormalities on a target, and for how long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AbnormalityLanding {
    /// Multiplied with the strength and resistance; no probability of its own.
    pub rate: f32,
    /// It lands without a roll and whatever the target is immune to.
    pub forced: bool,
    /// Multiplier of the duration on small, medium and large monsters and on players; it never
    /// lands where this is zero.
    pub time: [f32; 4],
}

/// An abnormality without a row lands at rate 1.
impl Default for AbnormalityLanding {
    fn default() -> Self {
        Self {
            rate: 1.0,
            forced: false,
            time: [1.0; 4],
        }
    }
}

/// Reads the rate, force and four time columns that start at `column`.
fn landing(row: &Row, column: usize) -> AbnormalityLanding {
    AbnormalityLanding {
        rate: row.get(column),
        forced: row.get::<u8>(column + 1) != 0,
        time: std::array::from_fn(|size| row.get(column + 2 + size)),
    }
}

/// `1,2,3`.
fn list<T: std::str::FromStr>(row: &Row, text: &str) -> Vec<T> {
    text.split(',')
        .map(|part| {
            part.parse()
                .unwrap_or_else(|_| panic!("{}:{}: invalid list {text}", row.name, row.line))
        })
        .collect()
}

/// NPC templates as `zone:template,template;zone:...`.
pub(super) fn npcs(row: &Row, column: usize) -> Vec<(u16, u32)> {
    let mut keys = Vec::new();
    for entry in row.text(column).split(';') {
        let (zone, templates) = entry
            .split_once(':')
            .unwrap_or_else(|| panic!("{}:{}: invalid NPCs {entry}", row.name, row.line));
        let zone = list(row, zone)[0];
        keys.extend(
            list(row, templates)
                .into_iter()
                .map(|template| (zone, template)),
        );
    }
    keys
}

/// NPC skills as `zone:template,template:skill,skill;zone:...`.
pub(super) fn npc_skills(row: &Row, column: usize) -> Vec<(u16, u32, u32)> {
    let mut keys = Vec::new();
    for entry in row.text(column).split(';') {
        let (templates, skills) = entry
            .rsplit_once(':')
            .unwrap_or_else(|| panic!("{}:{}: invalid skills {entry}", row.name, row.line));
        let (zone, templates) = templates
            .split_once(':')
            .unwrap_or_else(|| panic!("{}:{}: invalid skills {entry}", row.name, row.line));
        let zone = list(row, zone)[0];
        let skills: Vec<u32> = list(row, skills);
        for template in list(row, templates) {
            keys.extend(skills.iter().map(|&skill| (zone, template, skill)));
        }
    }
    keys
}

/// A row for one player template, else the one for its class (the template's last two digits).
pub(super) fn of_class<T>(template_id: u32, find: impl Fn(u32) -> Option<T>) -> Option<T> {
    find(template_id).or_else(|| find(template_id % 100))
}

/// How abnormality `id` of a player skill lands (`combat/skills/abnormality_landing.tsv`).
pub fn skill_abnormality_landing(template_id: u32, skill_id: u32, id: u32) -> AbnormalityLanding {
    static TABLE: OnceLock<HashMap<(u32, u32, u32), AbnormalityLanding>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::SKILL_ABNORMALITY_LANDING)
            .flat_map(|row| {
                let (class, id) = (row.get(0), row.get(1));
                let landing = landing(&row, 2);
                list(&row, row.text(8))
                    .into_iter()
                    .map(move |skill| ((class, skill, id), landing))
                    .collect::<Vec<_>>()
            })
            .collect()
    });
    let skill_id = rows_of(template_id, skill_id);
    of_class(template_id, |class| {
        table.get(&(class, skill_id, id)).copied()
    })
    .unwrap_or_default()
}

/// How abnormality `id` of an NPC skill lands (`combat/npc/abnormality_landing.tsv`).
pub fn npc_abnormality_landing(
    hunting_zone_id: u16,
    template_id: u32,
    skill_id: u32,
    id: u32,
) -> AbnormalityLanding {
    type Skill = (u16, u32, u32);
    static TABLE: OnceLock<HashMap<(Skill, u32), AbnormalityLanding>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::NPC_ABNORMALITY_LANDING)
                .flat_map(|row| {
                    let id = row.get(0);
                    let landing = landing(&row, 1);
                    npc_skills(&row, 7)
                        .into_iter()
                        .map(move |skill| ((skill, id), landing))
                })
                .collect()
        })
        .get(&((hunting_zone_id, template_id, skill_id), id))
        .copied()
        .unwrap_or_default()
}

/// Factor on the landing chance of the abnormalities of a player skill that strikes `targets`
/// creatures at once (`combat/skills/multi_hit_landing.tsv`, `combat/multi_hit_landing.tsv`).
pub fn multi_hit_landing(template_id: u32, skill_id: u32, targets: u32) -> f64 {
    static SKILLS: OnceLock<HashMap<(u32, u32), u32>> = OnceLock::new();
    static ROWS: OnceLock<HashMap<u32, [f64; 5]>> = OnceLock::new();
    let skills = SKILLS.get_or_init(|| {
        rows(crate::tables::SKILL_MULTI_HIT_LANDING)
            .flat_map(|row| {
                let (class, kind) = (row.get(0), row.get(1));
                list(&row, row.text(2))
                    .into_iter()
                    .map(move |skill| ((class, skill), kind))
                    .collect::<Vec<_>>()
            })
            .collect()
    });
    let kinds = ROWS.get_or_init(|| {
        rows(crate::tables::MULTI_HIT_LANDING)
            .map(|row| (row.get(0), std::array::from_fn(|index| row.get(index + 1))))
            .collect()
    });
    // Nearly every skill has row 1, so only the others are listed.
    let skill_id = rows_of(template_id, skill_id);
    let kind = of_class(template_id, |class| skills.get(&(class, skill_id)).copied()).unwrap_or(1);
    let Some(&[first, near, near_share, far, beyond]) = kinds.get(&kind) else {
        return 1.0;
    };
    let count = f64::from(targets);
    if targets <= 1 {
        first
    } else if count <= near {
        first - (first - near_share) / near * count
    } else if count <= far {
        // This scales by all targets, not by those past the first bound.
        near_share - (near_share - beyond) / (far - near) * count
    } else {
        beyond
    }
}

/// Categories of a debuff and whether it cannot begin during a knockdown
/// (`combat/abnormality_categories.tsv`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AbnormalityTraits {
    pub categories: Vec<i32>,
    pub skipped_in_reaction: bool,
}

pub fn abnormality_traits(id: u32) -> &'static AbnormalityTraits {
    static TABLE: OnceLock<(Vec<AbnormalityTraits>, HashMap<u32, usize>)> = OnceLock::new();
    static NONE: AbnormalityTraits = AbnormalityTraits {
        categories: Vec::new(),
        skipped_in_reaction: false,
    };
    let (traits, ids) = TABLE.get_or_init(|| {
        let (mut traits, mut ids) = (Vec::new(), HashMap::new());
        for row in rows(crate::tables::ABNORMALITY_CATEGORIES) {
            ids.extend(
                list(&row, row.text(2))
                    .into_iter()
                    .map(|id: u32| (id, traits.len())),
            );
            traits.push(AbnormalityTraits {
                categories: optional_list(&row, 0),
                skipped_in_reaction: row.get::<u8>(1) != 0,
            });
        }
        (traits, ids)
    });
    ids.get(&id).map_or(&NONE, |&index| &traits[index])
}

/// A list that is `-` when empty.
fn optional_list<T: std::str::FromStr>(row: &Row, column: usize) -> Vec<T> {
    match row.text(column) {
        "-" => Vec::new(),
        text => list(row, text),
    }
}

/// What decides whether abnormalities and reactions work on an NPC, and how strong its own are
/// (`combat/npc/reaction_stats.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct NpcReactionStats {
    pub strength: f64,
    pub resistance: f64,
    /// Divisors of the stagger and knockdown rates; 100 is normal.
    pub mini_resistance: f64,
    pub basic_resistance: f64,
    /// Points each hit adds less to the gauge that forces a knockdown when it is full.
    pub gauge_resistance: u32,
    pub gauge_max: u32,
    pub gauge_reset_ms: u32,
    /// Nothing staggers or knocks it down.
    pub immune: bool,
    /// Strength of its weakening effects, periodic damage, stuns and other abnormalities.
    pub abnormality_strength: [f64; 4],
    pub abnormality_resistance: [f64; 4],
    /// Abnormalities of these categories never land.
    pub immune_categories: Vec<i32>,
    /// Time after the last landing in which it forgets what it has grown resistant to.
    pub forget_ms: u32,
}

/// The stats of an NPC template, or those of the most common monster. The last row holds the
/// client's bosses that the older data does not know, with the values its bosses share.
pub fn npc_reaction_stats(hunting_zone_id: u16, template_id: u32) -> &'static NpcReactionStats {
    type Table = (Vec<NpcReactionStats>, HashMap<(u16, u32), usize>);
    static TABLE: OnceLock<Table> = OnceLock::new();
    let (stats, templates) = TABLE.get_or_init(|| {
        let (mut stats, mut templates) = (Vec::new(), HashMap::new());
        for row in rows(crate::tables::NPC_REACTION_STATS) {
            let four = |column| {
                let values = list(&row, row.text(column));
                values
                    .try_into()
                    .unwrap_or_else(|_| panic!("{}:{}: four values", row.name, row.line))
            };
            if row.text(12) == "*" {
                assert!(stats.is_empty(), "npc/reaction_stats.tsv starts with `*`");
            } else {
                templates.extend(npcs(&row, 12).into_iter().map(|npc| (npc, stats.len())));
            }
            stats.push(NpcReactionStats {
                strength: row.get(0),
                resistance: row.get(1),
                mini_resistance: row.get(2),
                basic_resistance: row.get(3),
                gauge_resistance: row.get(4),
                gauge_max: row.get(5),
                gauge_reset_ms: row.get(6),
                immune: row.get::<u8>(7) != 0,
                abnormality_strength: four(8),
                abnormality_resistance: four(9),
                immune_categories: optional_list(&row, 10),
                forget_ms: row.get(11),
            });
        }
        (stats, templates)
    });
    &stats[templates
        .get(&(hunting_zone_id, template_id))
        .copied()
        .unwrap_or(0)]
}

/// How much less likely an abnormality of `kind` lands on an NPC again: after the first landing,
/// and more with each further one (`combat/npc/repeat_resistance.tsv` and
/// `repeat_resistance_steps.tsv`).
pub fn repeat_resistance(hunting_zone_id: u16, template_id: u32, kind: i32) -> (f64, f64) {
    type Npc = (u16, u32);
    static KINDS: OnceLock<HashMap<i32, (f64, f64)>> = OnceLock::new();
    static STEPS: OnceLock<HashMap<(Npc, i32), f64>> = OnceLock::new();
    let kinds = KINDS.get_or_init(|| {
        rows(crate::tables::NPC_REPEAT_RESISTANCE)
            .map(|row| (row.get(0), (row.get(1), row.get(2))))
            .collect()
    });
    let steps = STEPS.get_or_init(|| {
        rows(crate::tables::NPC_REPEAT_RESISTANCE_STEPS)
            .flat_map(|row| {
                let (kind, step) = (row.get(0), row.get(1));
                npcs(&row, 2)
                    .into_iter()
                    .map(move |npc| ((npc, kind), step))
            })
            .collect()
    });
    let (first, step) = kinds.get(&kind).copied().unwrap_or_default();
    let own = steps.get(&((hunting_zone_id, template_id), kind)).copied();
    (first, own.unwrap_or(step))
}

/// Strength and resistance of a class for reactions and abnormalities
/// (`combat/classes/reactions.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassReactions {
    pub strength: f64,
    pub resistance: f64,
    /// Added against and from other players.
    pub pvp_strength: f64,
    pub pvp_resistance: f64,
    /// Strength of its abnormalities of every kind.
    pub abnormality_strength: f64,
    /// Factor on the chance of a reaction when a monster strikes from the front, side and back.
    pub pve_direction: [f64; 3],
    pub pvp_direction: [f64; 3],
}

/// The values of a GF class ID; unknown classes use the Warrior row.
pub fn class_reactions(class: i32) -> ClassReactions {
    static TABLE: OnceLock<Vec<ClassReactions>> = OnceLock::new();
    let classes = TABLE.get_or_init(|| {
        rows(crate::tables::CLASS_REACTIONS)
            .enumerate()
            .map(|(index, row)| {
                assert_eq!(row.get::<usize>(0), index, "classes/reactions.tsv order");
                ClassReactions {
                    strength: row.get(1),
                    resistance: row.get(2),
                    pvp_strength: row.get(3),
                    pvp_resistance: row.get(4),
                    abnormality_strength: row.get(5),
                    pve_direction: [row.get(6), row.get(7), row.get(8)],
                    pvp_direction: [row.get(9), row.get(10), row.get(11)],
                }
            })
            .collect()
    });
    let known = usize::try_from(class)
        .ok()
        .and_then(|index| classes.get(index));
    *known.unwrap_or(&classes[0])
}

/// What a running skill protects its caster from (`combat/skills/reaction_guards.tsv`,
/// `combat/npc/reaction_guards.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct ReactionGuard {
    /// Milliseconds of the skill, at its speed, in which nothing pushes the caster.
    pub no_reaction: Range<u32>,
    /// When the resistances below replace those of the caster; `None` for the whole skill.
    pub resistance_window: Option<(i32, i32)>,
    pub basic_resistance: f64,
    pub mini_resistance: f64,
    pub gauge_resistance: u32,
    /// Added to the resistance against each property of abnormalities.
    pub abnormality_resistance: [f64; 4],
}

impl ReactionGuard {
    /// Whether the resistances hold `elapsed_ms` after the skill began.
    pub fn resists_at(&self, elapsed_ms: i64) -> bool {
        self.resistance_window
            .is_none_or(|(from, until)| (i64::from(from)..=i64::from(until)).contains(&elapsed_ms))
    }
}

/// Columns: the window without reactions, that of the resistances, basic, mini, gauge and
/// abnormality resistance.
fn guard(row: &Row, column: usize) -> ReactionGuard {
    let window = (row.get(column + 2), row.get(column + 3));
    let added: Vec<f64> = optional_list(row, column + 7);
    ReactionGuard {
        no_reaction: row.get(column)..row.get(column + 1),
        resistance_window: Some(window).filter(|&window| window != (0, 0)),
        basic_resistance: row.get(column + 4),
        mini_resistance: row.get(column + 5),
        gauge_resistance: row.get(column + 6),
        abnormality_resistance: added.try_into().unwrap_or_default(),
    }
}

/// A skill without a row resists like a standing creature.
const fn plain_guard(gauge_resistance: u32) -> ReactionGuard {
    ReactionGuard {
        no_reaction: 0..0,
        resistance_window: None,
        basic_resistance: 100.0,
        mini_resistance: 100.0,
        gauge_resistance,
        abnormality_resistance: [0.0; 4],
    }
}

pub fn skill_reaction_guard(template_id: u32, skill_id: u32) -> &'static ReactionGuard {
    static TABLE: OnceLock<HashMap<(u32, u32), ReactionGuard>> = OnceLock::new();
    static PLAIN: ReactionGuard = plain_guard(1);
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::SKILL_REACTION_GUARDS)
            .flat_map(|row| {
                let (class, guard) = (row.get(0), guard(&row, 1));
                list(&row, row.text(9))
                    .into_iter()
                    .map(|skill| ((class, skill), guard.clone()))
                    .collect::<Vec<_>>()
            })
            .collect()
    });
    let skill_id = rows_of(template_id, skill_id);
    of_class(template_id, |class| table.get(&(class, skill_id))).unwrap_or(&PLAIN)
}

pub fn npc_reaction_guard(
    hunting_zone_id: u16,
    template_id: u32,
    skill_id: u32,
) -> &'static ReactionGuard {
    type Table = (Vec<ReactionGuard>, HashMap<(u16, u32, u32), usize>);
    static TABLE: OnceLock<Table> = OnceLock::new();
    static PLAIN: ReactionGuard = plain_guard(0);
    let (guards, skills) = TABLE.get_or_init(|| {
        let (mut guards, mut skills) = (Vec::new(), HashMap::new());
        for row in rows(crate::tables::NPC_REACTION_GUARDS) {
            skills.extend(
                npc_skills(&row, 8)
                    .into_iter()
                    .map(|skill| (skill, guards.len())),
            );
            guards.push(guard(&row, 0));
        }
        (guards, skills)
    });
    skills
        .get(&(hunting_zone_id, template_id, skill_id))
        .map_or(&PLAIN, |&index| &guards[index])
}

/// Whether abnormality `id` belongs to one of `categories`.
pub fn abnormality_in_categories(id: u32, categories: &[i32]) -> bool {
    let own: HashSet<_> = abnormality_traits(id).categories.iter().collect();
    categories.iter().any(|category| own.contains(category))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landing_rates_follow_the_skill_and_default_to_one() {
        // Combo Attack of the Warrior, and a skill of the same class without a row.
        let stun = skill_abnormality_landing(10101, 80100, 100100);
        assert_eq!((stun.rate, stun.forced), (0.951, false));
        assert_eq!(
            skill_abnormality_landing(10101, 80100, 1),
            Default::default()
        );
        assert_eq!(npc_abnormality_landing(412, 2005, 1110, 10).rate, 0.0);
        assert!(npc_abnormality_landing(118, 5000, 3101, 2064).forced);
        assert_eq!(npc_abnormality_landing(1, 1, 1, 1), Default::default());
    }

    #[test]
    fn more_targets_make_landing_less_likely_with_the_authored_jump() {
        let share = |targets| (multi_hit_landing(10101, 10100, targets) * 1e4).round() / 1e4;
        assert_eq!(
            [1, 2, 3, 4, 5, 6, 7].map(share),
            [1.0, 0.9, 0.85, 0.3833, 0.2667, 0.15, 0.5]
        );
        // Row 0 is no factor at all.
        assert_eq!(multi_hit_landing(10101, 300100, 5), 1.0);
    }

    #[test]
    fn unlisted_npcs_are_ordinary_monsters() {
        let ordinary = npc_reaction_stats(1, 999_999);
        assert_eq!((ordinary.strength, ordinary.resistance), (40.0, 150.0));
        assert_eq!(ordinary.abnormality_resistance, [40.0; 4]);
        assert_eq!(npc_reaction_stats(2, 3).resistance, 50.0);
        assert_eq!(repeat_resistance(2, 3, 22411), (0.3, 0.3));
        assert_eq!(repeat_resistance(425, 1000, 22401), (0.3, 100.0));
        assert_eq!(repeat_resistance(2, 3, 1), (0.0, 0.0));
    }

    #[test]
    fn bosses_the_older_data_lacks_resist_like_its_bosses() {
        // A boss of the older data.
        let listed = npc_reaction_stats(720, 3002);
        for (zone, template) in [
            (3041, 2000),
            (3044, 2000),
            (3047, 1000),
            (3104, 1000),
            (3105, 1000),
            (3106, 1000),
            (3107, 1000),
            (3109, 2000),
        ] {
            let boss = npc_reaction_stats(zone, template);
            assert_eq!(
                (boss.strength, boss.resistance, boss.basic_resistance),
                (80.0, 74_999_248.0, 9_999_900.0),
                "{zone}:{template}"
            );
            assert_eq!(boss.abnormality_resistance, listed.abnormality_resistance);
            assert_eq!(boss.immune_categories, listed.immune_categories);
        }
        assert_eq!(listed.abnormality_resistance, [50.0, 50.0, 99_999.0, 50.0]);
        // An unlisted monster that is no boss.
        assert_eq!(npc_reaction_stats(3041, 1001).resistance, 150.0);
    }

    #[test]
    fn guards_hold_in_their_window() {
        let shield = npc_reaction_guard(466, 46602, 1203);
        assert_eq!(shield.abnormality_resistance, [1e9; 4]);
        assert!(shield.resists_at(4700) && !shield.resists_at(4701));
        let dash = skill_reaction_guard(10101, 40100);
        assert_eq!(dash.no_reaction, 0..2000);
        assert!(dash.resists_at(100_000));
        assert_eq!(*npc_reaction_guard(1, 1, 1), plain_guard(0));
    }

    #[test]
    fn debuffs_have_categories() {
        assert!(abnormality_in_categories(101_200, &[1, 5]));
        assert!(!abnormality_in_categories(101_200, &[2]));
        assert!(abnormality_traits(105_309).skipped_in_reaction);
        assert!(abnormality_traits(0).categories.is_empty());
    }
}
