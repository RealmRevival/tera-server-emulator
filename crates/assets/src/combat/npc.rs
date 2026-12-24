// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
/// NPC critical stats (`combat/npc/critical.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NpcCritical {
    pub critical_factor: f64,
    pub critical_resist: f64,
    pub critical_power: f64,
    pub direction_adjust: [f64; 3],
}

/// Critical stats for an NPC template, or the common default.
pub fn npc_critical(hunting_zone_id: u16, template_id: u32) -> NpcCritical {
    static TABLE: OnceLock<HashMap<(u16, u32), NpcCritical>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::NPC_CRITICAL)
            .map(|row| {
                (
                    (row.get(0), row.get(1)),
                    NpcCritical {
                        critical_factor: row.get(2),
                        critical_resist: row.get(3),
                        critical_power: row.get(4),
                        direction_adjust: [row.get(5), row.get(6), row.get(7)],
                    },
                )
            })
            .collect()
    });
    table
        .get(&(hunting_zone_id, template_id))
        .or_else(|| table.get(&(0, 0)))
        .copied()
        .unwrap_or_else(|| panic!("combat/npc/critical.tsv lacks the default row"))
}

/// Physical and magical attack and defence of an NPC (`combat/npc/type_stats.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NpcTypeStats {
    pub physical_attack: f64,
    pub magical_attack: f64,
    pub physical_defence: f64,
    pub magical_defence: f64,
    /// Multiplier of its physical or magical attack in a critical hit.
    pub critical_power: f64,
}

impl Default for NpcTypeStats {
    fn default() -> Self {
        Self {
            physical_attack: 0.0,
            magical_attack: 0.0,
            physical_defence: 0.0,
            magical_defence: 0.0,
            critical_power: 1.0,
        }
    }
}

/// The physical and magical stats of an NPC template; an unlisted one has none.
pub fn npc_type_stats(hunting_zone_id: u16, template_id: u32) -> NpcTypeStats {
    static TABLE: OnceLock<HashMap<(u16, u32), NpcTypeStats>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::NPC_TYPE_STATS)
                .flat_map(|row| {
                    let stats = NpcTypeStats {
                        physical_attack: row.get(0),
                        magical_attack: row.get(1),
                        physical_defence: row.get(2),
                        magical_defence: row.get(3),
                        critical_power: row.get(4),
                    };
                    super::landing::npcs(&row, 5)
                        .into_iter()
                        .map(move |npc| (npc, stats))
                })
                .collect()
        })
        .get(&(hunting_zone_id, template_id))
        .copied()
        .unwrap_or_default()
}

/// The lender of each `(hunting_zone_id, template_id)` that borrows its skills.
fn skill_lenders() -> &'static HashMap<(u16, u32), u32> {
    static TABLE: OnceLock<HashMap<(u16, u32), u32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let rows = rows(crate::tables::NPC_BORROWED_SKILLS);
        rows.flat_map(|row| {
            let borrowers = row.text(2).split(',').map(|id| {
                id.parse()
                    .unwrap_or_else(|_| panic!("{}:{}: invalid ID", row.name, row.line))
            });
            let borrowers: Vec<u32> = borrowers.collect();
            let (zone, lender) = (row.get(0), row.get(1));
            borrowers.into_iter().map(move |id| ((zone, id), lender))
        })
        .collect()
    })
}

/// How much farther than others NPC `template` of hunting zone `zone` may stand from a perfect
/// block that strikes back at it (`combat/npc/strike_back_allowance.tsv`).
pub fn strike_back_allowance(zone: u16, template: u32) -> f32 {
    static TABLE: OnceLock<HashMap<(u16, u32), f32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::NPC_STRIKE_BACK_ALLOWANCE)
            .map(|row| ((row.get(0), row.get(1)), row.get(2)))
            .collect()
    });
    let allowance = table.get(&(zone, template));
    allowance.copied().unwrap_or_default()
}

/// The template of the same zone whose skills an NPC template uses, itself unless
/// `combat/npc/borrowed_skills.tsv` names another. Tables of skills go by this one.
pub fn npc_skill_lender(hunting_zone_id: u16, template_id: u32) -> u32 {
    let lender = skill_lenders().get(&(hunting_zone_id, template_id));
    lender.copied().unwrap_or(template_id)
}

/// Every NPC template that borrows skills, as `(hunting_zone_id, template_id)`.
pub fn npc_skill_borrowers() -> impl Iterator<Item = (u16, u32)> {
    skill_lenders().keys().copied()
}

/// When an NPC that stands in the dungeon `continent` by itself comes back after its death, as
/// `(after_ms, spread_ms)` (`combat/npc/dungeon_respawns.tsv`); `None` for one that does not.
pub fn dungeon_respawn(
    continent: i32,
    hunting_zone_id: u16,
    template_id: u32,
) -> Option<(u32, u32)> {
    type Respawns = HashMap<(i32, u16, u32), (u32, u32)>;
    static TABLE: OnceLock<Respawns> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::NPC_DUNGEON_RESPAWNS)
            .map(|row| {
                let npc = (row.get(0), row.get(1), row.get(2));
                (npc, (row.get(3), row.get(4)))
            })
            .collect()
    });
    table
        .get(&(continent, hunting_zone_id, template_id))
        .copied()
}

/// Authored `(walk_speed, run_speed)` for an NPC template (`combat/npc/speeds.tsv`), or the
/// common default when the template shares it or is absent.
pub fn npc_speeds(hunting_zone_id: u16, template_id: u32) -> (i16, i16) {
    static TABLE: OnceLock<HashMap<(u16, u32), (i16, i16)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::NPC_SPEEDS)
            .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
            .collect()
    });
    table
        .get(&(hunting_zone_id, template_id))
        .or_else(|| table.get(&(0, 0)))
        .copied()
        .unwrap_or_else(|| panic!("combat/npc/speeds.tsv lacks the default row"))
}

/// Authored anger mode of an NPC template (`NpcData/Template/Anger`), apart from the gauge size
/// that the GF client DataCenter keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NpcAnger {
    /// How long anger mode lasts once the gauge fills (`time`).
    pub time_ms: u32,
    /// Run speed multiplier while in anger mode (`moveSpeedUpRate`).
    pub move_speed_up_rate: f32,
    /// Chance to enter anger mode when a party member dies
    /// (`modeOnProbabilityWhenPartyMemberDead`).
    pub party_death_probability: f32,
    /// Skill the NPC casts on entering anger mode (`NpcOnly@onChangeAngerMode`), 0 for none.
    pub change_skill: u32,
}

/// Anger mode for an NPC template (`combat/npc/anger.tsv`), or the common default.
pub fn npc_anger(hunting_zone_id: u16, template_id: u32) -> NpcAnger {
    static TABLE: OnceLock<HashMap<(u16, u32), NpcAnger>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::NPC_ANGER)
            .map(|row| {
                (
                    (row.get(0), row.get(1)),
                    NpcAnger {
                        time_ms: row.get(2),
                        move_speed_up_rate: row.get(3),
                        party_death_probability: row.get(4),
                        change_skill: row.get(5),
                    },
                )
            })
            .collect()
    });
    table
        .get(&(hunting_zone_id, template_id))
        .or_else(|| table.get(&(0, 0)))
        .copied()
        .unwrap_or_else(|| panic!("combat/npc/anger.tsv lacks the default row"))
}

/// How fast an NPC template gathers anger with its HP low, medium and high
/// (`combat/npc/anger_rates.tsv`); templates not listed gather it at their damage taken, and
/// those with zeros never do.
pub fn npc_anger_rates(hunting_zone_id: u16, template_id: u32) -> [f64; 3] {
    static TABLE: OnceLock<HashMap<(u16, u32), [f64; 3]>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::NPC_ANGER_RATES)
                .map(|row| {
                    (
                        (row.get(0), row.get(1)),
                        [row.get(2), row.get(3), row.get(4)],
                    )
                })
                .collect()
        })
        .get(&(hunting_zone_id, template_id))
        .copied()
        .unwrap_or([1.0; 3])
}

/// Whether a block stops the attack `skill_id` of an NPC template from every side, not only from
/// the front (`combat/npc/blockable_all_around.tsv`).
pub fn npc_blockable_all_around(hunting_zone_id: u16, template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(u16, u32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| skills_by_template(crate::tables::NPC_BLOCKABLE_ALL_AROUND))
        .contains(&(hunting_zone_id, template_id, skill_id))
}

/// Whom or what a place or a direction of a called monster refers to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallPlace {
    /// Who calls.
    #[default]
    Caller,
    /// Whom the caller hates most.
    Target,
    /// Whom the calling skill aims at.
    Aim,
}

/// Where a called monster looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallFacing {
    /// Where its caller looks.
    #[default]
    AsCaller,
    Toward(CallPlace),
    /// An angle of the map, 65,536 to a full turn.
    Fixed(i16),
}

/// A member of its party that a skill of a monster calls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CalledMember {
    pub template_id: u32,
    pub place: CallPlace,
    /// Before that place, beside it, and above it if it flies.
    pub offset: [f32; 3],
    pub delay_ms: u32,
    pub facing: CallFacing,
    /// `despawnByOwnerDeath`: leaves when its caller dies.
    pub leaves_with_caller: bool,
    /// `despawnByCombatReset` is off: stays when its own fight ends.
    pub stays: bool,
    /// `despawnByOwnerCombatReset`: leaves as soon as its caller does not fight.
    pub leaves_with_fight: bool,
    /// `extraAggro`: beside the target of its caller it hates that one alone.
    pub hates_one: bool,
    pub flies: bool,
}

/// One call of a skill, `at_ms` after the skill began at its own pace.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillCall {
    pub at_ms: u32,
    pub members: Vec<CalledMember>,
    /// Event territories of its dungeon whose NPCs come.
    pub territories: Vec<u32>,
}

/// Whom a skill of an NPC calls (`DynamicSpawn`, `combat/npc/skill_calls.tsv`), in the order of
/// time.
pub fn npc_skill_calls(
    hunting_zone_id: u16,
    template_id: u32,
    skill_id: u32,
) -> &'static [SkillCall] {
    type Calls = HashMap<(u16, u32, u32), Vec<SkillCall>>;
    static TABLE: OnceLock<Calls> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let place = |text: &str| match text {
            "me" | "owner" => CallPlace::Caller,
            "target" => CallPlace::Target,
            "aim" => CallPlace::Aim,
            other => panic!("combat/npc/skill_calls.tsv: unknown place {other}"),
        };
        let mut table = Calls::new();
        let mut last = None;
        for row in rows(crate::tables::NPC_SKILL_CALLS) {
            let key = (row.get(0), row.get(1), row.get(2));
            let calls = table.entry(key).or_default();
            let call: u32 = row.get(4);
            if last.replace((key, call)) != Some((key, call)) {
                calls.push(SkillCall {
                    at_ms: row.get(3),
                    members: Vec::new(),
                    territories: Vec::new(),
                });
            }
            let call = calls.last_mut().unwrap();
            if row.text(13) != "-" {
                call.territories.push(row.get(13));
                continue;
            }
            let flags: HashSet<&str> = row.text(12).split(',').collect();
            let facing = match row.text(11) {
                "-" => CallFacing::AsCaller,
                angle if angle.parse::<f32>().is_ok() => {
                    let turn = angle.parse::<f32>().unwrap() / 360.0 * 65_536.0;
                    CallFacing::Fixed(turn as i32 as i16)
                }
                other => CallFacing::Toward(place(other)),
            };
            call.members.push(CalledMember {
                template_id: row.get(5),
                place: place(row.text(6)),
                offset: [row.get(7), row.get(8), row.get(9)],
                delay_ms: row.get(10),
                facing,
                leaves_with_caller: flags.contains("dies"),
                stays: flags.contains("stays"),
                leaves_with_fight: flags.contains("owner"),
                hates_one: flags.contains("alone"),
                flies: flags.contains("flies"),
            });
        }
        table
    });
    let calls = table.get(&(hunting_zone_id, template_id, skill_id));
    calls.map_or(&[], Vec::as_slice)
}

/// The event territories that skills bring, with the hunting zone of the caster.
pub fn npc_called_territories() -> impl Iterator<Item = (u16, u32)> {
    let rows = rows(crate::tables::NPC_SKILL_CALLS);
    rows.filter(|row| row.text(13) != "-")
        .map(|row| (row.get(0), row.get(13)))
}

/// The skill an object NPC repeats on its own, and the milliseconds from one start to the next
/// (`combat/npc/repeated_skills.tsv`).
pub fn npc_repeated_skill(hunting_zone_id: u16, template_id: u32) -> Option<(u32, u32)> {
    static TABLE: OnceLock<HashMap<(u16, u32), (u32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::NPC_REPEATED_SKILLS)
                .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
                .collect()
        })
        .get(&(hunting_zone_id, template_id))
        .copied()
}

/// The skill an object NPC casts when it dies (`combat/npc/death_skills.tsv`).
pub fn npc_death_skill(hunting_zone_id: u16, template_id: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(u16, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::NPC_DEATH_SKILLS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(hunting_zone_id, template_id))
        .copied()
}

/// Whether an NPC skill keeps its pace whatever the attack speed of the NPC
/// (`combat/npc/fixed_speed_skills.tsv`).
pub fn npc_skill_keeps_pace(hunting_zone_id: u16, template_id: u32, skill_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(u16, u32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| skills_by_template(crate::tables::NPC_FIXED_SPEED_SKILLS))
        .contains(&(hunting_zone_id, template_id, skill_id))
}

/// The NPCs of a table with a hunting zone and its template IDs in each row.
fn npcs_by_zone(table: crate::tables::Table) -> HashSet<(u16, u32)> {
    let npcs = rows(table).flat_map(|row| {
        let zone = row.get(0);
        let templates = row.text(1).split(',').map(|template| {
            let template = template.parse();
            let place = (row.name, row.line);
            (
                zone,
                template.unwrap_or_else(|_| panic!("{place:?}: invalid NPC")),
            )
        });
        templates.collect::<Vec<_>>()
    });
    npcs.collect()
}

/// The bodies of an NPC that belong to a part, by their place in the client's list.
#[derive(Clone, Debug, PartialEq)]
pub enum PartBodies {
    /// While the part is open the NPC has no other body.
    All,
    Only(Vec<usize>),
}

impl PartBodies {
    pub fn holds(&self, body: usize) -> bool {
        match self {
            Self::All => true,
            Self::Only(bodies) => bodies.contains(&body),
        }
    }
}

/// A breakable part and the HP of its stages.
#[derive(Clone, Debug, PartialEq)]
pub struct NpcPart {
    pub bodies: PartBodies,
    pub stages: BTreeMap<u32, i64>,
}

/// The breakable parts of an NPC by their ID (`combat/npc/parts.tsv`).
pub fn npc_parts(
    hunting_zone_id: u16,
    template_id: u32,
) -> Option<&'static BTreeMap<u32, NpcPart>> {
    static TABLE: OnceLock<HashMap<(u16, u32), BTreeMap<u32, NpcPart>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<_, BTreeMap<u32, NpcPart>> = HashMap::new();
        for row in rows(crate::tables::NPC_PARTS) {
            let bodies = match row.text(5) {
                "*" => PartBodies::All,
                "-" => PartBodies::Only(Vec::new()),
                list => {
                    let bodies = list.split(',').map(|body| {
                        let body = body.parse();
                        body.unwrap_or_else(|_| panic!("{}:{}: invalid body", row.name, row.line))
                    });
                    PartBodies::Only(bodies.collect())
                }
            };
            let parts = table.entry((row.get(0), row.get(1))).or_default();
            let part = parts.entry(row.get(2)).or_insert_with(|| NpcPart {
                bodies,
                stages: BTreeMap::new(),
            });
            part.stages.insert(row.get(3), row.get(4));
        }
        table
    });
    table.get(&(hunting_zone_id, template_id))
}

/// How a skill of an NPC shows whom it is about (`combat/npc/target_marks.tsv`).
#[derive(Clone, Debug, Default)]
pub struct TargetMarks {
    /// The stages that mark their target when they begin.
    pub stages: Vec<u32>,
    /// A mark follows the target from the start until the blast.
    pub follows: bool,
}

pub fn npc_target_marks(
    hunting_zone_id: u16,
    template_id: u32,
    skill_id: u32,
) -> Option<&'static TargetMarks> {
    static TABLE: OnceLock<HashMap<(u16, u32, u32), TargetMarks>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let marks = rows(crate::tables::NPC_TARGET_MARKS).flat_map(|row| {
            let stages = row.text(3).split(',').filter(|stage| !stage.is_empty());
            let stages = stages.map(|stage| {
                let stage = stage.parse();
                stage.unwrap_or_else(|_| panic!("{}:{}: invalid stage", row.name, row.line))
            });
            let marks = TargetMarks {
                stages: stages.collect(),
                follows: row.text(4) == "1",
            };
            let skills = skills_of(&row, 2).into_iter();
            skills
                .map(move |skill| (skill, marks.clone()))
                .collect::<Vec<_>>()
        });
        marks.collect()
    });
    table.get(&(hunting_zone_id, template_id, skill_id))
}

/// Whether nobody sees whom a short-term trigger of an NPC picks (`combat/npc/hidden_picks.tsv`).
pub fn npc_hides_pick(hunting_zone_id: u16, template_id: u32, trigger: u32) -> bool {
    static TABLE: OnceLock<HashSet<(u16, u32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| skills_by_template(crate::tables::NPC_HIDDEN_PICKS))
        .contains(&(hunting_zone_id, template_id, trigger))
}

/// Whether an NPC keeps the HP it has lost when a fight is over
/// (`combat/npc/keeps_wounds.tsv`); all others are whole again at once.
pub fn npc_keeps_wounds(hunting_zone_id: u16, template_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(u16, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| npcs_by_zone(crate::tables::NPC_KEEPS_WOUNDS))
        .contains(&(hunting_zone_id, template_id))
}

/// Whether an NPC goes back to where it came into the world when a fight is over
/// (`combat/npc/returns_to_spawn.tsv`); all others go back to where the fight began.
pub fn npc_returns_to_spawn(hunting_zone_id: u16, template_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<(u16, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| npcs_by_zone(crate::tables::NPC_RETURNS_TO_SPAWN))
        .contains(&(hunting_zone_id, template_id))
}

/// The share of its HP an NPC gains, or loses, every so many seconds, in a fight and out of it
/// (`combat/npc/hp_recovery.tsv`).
pub fn npc_hp_recovery(hunting_zone_id: u16, template_id: u32) -> Option<(f64, u64)> {
    static TABLE: OnceLock<HashMap<(u16, u32), (f64, u64)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::NPC_HP_RECOVERY)
            .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
            .collect()
    });
    table.get(&(hunting_zone_id, template_id)).copied()
}

/// How near a target may be for the AI of an NPC of ordinary size to use a skill
/// (`combat/npc/nearest_reach.tsv`).
pub fn npc_nearest_reach(hunting_zone_id: u16, template_id: u32, skill_id: u32) -> f32 {
    static TABLE: OnceLock<HashMap<(u16, u32, u32), f32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let reaches = rows(crate::tables::NPC_NEAREST_REACH);
        let skills = reaches.flat_map(|row| {
            let nearest = row.get(2);
            skills_of(&row, 3)
                .into_iter()
                .map(move |key| (key, nearest))
        });
        skills.collect()
    });
    let nearest = table.get(&(hunting_zone_id, template_id, skill_id));
    nearest.copied().unwrap_or(0.0)
}

/// The `(zone, template, skill)` keys of a table that lists skills per template.
fn skills_by_template(table: crate::tables::Table) -> HashSet<(u16, u32, u32)> {
    let rows = rows(table);
    rows.flat_map(|row| skills_of(&row, 2)).collect()
}

/// The `(zone, template, skill)` keys of a row whose `column` lists skills.
fn skills_of(row: &crate::table::Row, column: usize) -> Vec<(u16, u32, u32)> {
    let (zone, template) = (row.get(0), row.get(1));
    let skills = row.text(column).split(',').map(|skill| {
        let skill = skill.parse();
        let skill = skill.unwrap_or_else(|_| panic!("{}:{}: invalid skill", row.name, row.line));
        (zone, template, skill)
    });
    skills.collect()
}

/// HP bar count of a boss gauge (`combat/boss_gauge_layers.tsv`), when it has more than one.
pub fn boss_gauge_layers(hunting_zone: u16, template: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(u16, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::BOSS_GAUGE_LAYERS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(hunting_zone, template))
        .copied()
}

/// Motion-1 air reaction of a normal/minion NPC: its reaction skill ID and the landing/stand-up
/// (`DownEnd`) duration from `NpcReactionData`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NpcAirReaction {
    pub reaction_id: u32,
    pub stand_up_ms: u32,
}

/// Motion-1 air reaction for a normal/minion NPC `(hunting_zone_id, template_id)`.
pub fn npc_air_reaction(hunting_zone_id: u16, template_id: u32) -> Option<NpcAirReaction> {
    static TABLE: OnceLock<HashMap<(u16, u32), NpcAirReaction>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::NPC_AIR_REACTIONS)
                .map(|row| {
                    (
                        (row.get(0), row.get(1)),
                        NpcAirReaction {
                            reaction_id: row.get(2),
                            stand_up_ms: row.get(3),
                        },
                    )
                })
                .collect()
        })
        .get(&(hunting_zone_id, template_id))
        .copied()
}

/// Motion-1 air-reaction ID for a normal/minion NPC `(hunting_zone_id, template_id)`.
pub fn npc_air_reaction_id(hunting_zone_id: u16, template_id: u32) -> Option<u32> {
    npc_air_reaction(hunting_zone_id, template_id).map(|entry| entry.reaction_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_lends_skills_that_it_borrows() {
        // The Red Crabber of Exodor, its lender, and a monster with skills of its own.
        assert_eq!(npc_skill_lender(2_000, 1_000), 104);
        assert_eq!(npc_skill_lender(2_000, 104), 104);
        assert_eq!(npc_skill_lender(9, 502), 502);
        let mut borrowers = HashSet::new();
        for row in rows(crate::tables::NPC_BORROWED_SKILLS) {
            let (zone, lender) = (row.get(0), row.get(1));
            assert_eq!(npc_skill_lender(zone, lender), lender, "{zone}:{lender}");
            for id in row.text(2).split(',') {
                let new = borrowers.insert((zone, id.parse::<u32>().unwrap()));
                assert!(new, "{zone}:{id} borrows twice");
            }
        }
        assert_eq!(borrowers.len(), 918);
    }
}
