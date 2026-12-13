// SPDX-License-Identifier: AGPL-3.0-only

//! Curated gameplay tables from `assets/game`, embedded at compile time.
//!
//! `tera-codegen datasheets` regenerates the balance tables. Each table is parsed once on first use;
//! a malformed table is a build defect, so parsing panics with the file and line.

use std::{collections::HashMap, sync::OnceLock};

pub mod effects;
pub mod gm;

macro_rules! table {
    ($path:literal) => {
        (
            $path,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/game/",
                $path
            )),
        )
    };
}

/// Rows of a TSV table without its header, split into trimmed cells.
fn rows((name, text): (&'static str, &'static str)) -> impl Iterator<Item = Row> {
    text.lines()
        .enumerate()
        .skip(1)
        .filter(|(_, line)| !line.trim().is_empty())
        .map(move |(index, line)| Row {
            name,
            line: index + 1,
            cells: line.split('\t').map(str::trim).collect(),
        })
}

struct Row {
    name: &'static str,
    line: usize,
    cells: Vec<&'static str>,
}

impl Row {
    fn get<T: std::str::FromStr>(&self, column: usize) -> T {
        self.cells
            .get(column)
            .and_then(|cell| cell.parse().ok())
            .unwrap_or_else(|| panic!("{}:{}: invalid column {column}", self.name, self.line))
    }

    fn text(&self, column: usize) -> &'static str {
        self.cells
            .get(column)
            .copied()
            .unwrap_or_else(|| panic!("{}:{}: missing column {column}", self.name, self.line))
    }
}

/// Per-class base stats (`combat/class_stats.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassStats {
    pub power: f64,
    pub endurance: f64,
    pub attack_speed: f64,
    pub critical_factor: f64,
    pub critical_resist: f64,
    pub critical_power: f64,
    pub physical_critical_power: f64,
    pub magical_critical_power: f64,
    /// Critical chance multiplier when hit from the front, side and back.
    pub direction_adjust: [f64; 3],
}

fn classes() -> &'static [ClassStats] {
    static TABLE: OnceLock<Vec<ClassStats>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut classes = Vec::new();
        for row in rows(table!("combat/class_stats.tsv")) {
            assert_eq!(row.get::<usize>(0), classes.len(), "class_stats.tsv order");
            classes.push(ClassStats {
                power: row.get(2),
                endurance: row.get(3),
                attack_speed: row.get(4),
                critical_factor: row.get(5),
                critical_resist: row.get(6),
                critical_power: row.get(7),
                physical_critical_power: row.get(8),
                magical_critical_power: row.get(9),
                direction_adjust: [row.get(10), row.get(11), row.get(12)],
            });
        }
        classes
    })
}

/// Base stats of a GF class ID; unknown classes use the Warrior row.
pub fn class_stats(class: i32) -> ClassStats {
    let classes = classes();
    usize::try_from(class)
        .ok()
        .and_then(|index| classes.get(index))
        .copied()
        .unwrap_or(classes[0])
}

/// Maximum HP and MP by class and level (`progression/class_levels.tsv`).
pub fn class_vitals(class: i32, level: i32) -> Option<(i64, i32)> {
    static TABLE: OnceLock<HashMap<(i32, i32), (i64, i32)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(table!("progression/class_levels.tsv"))
            .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
            .collect()
    });
    table.get(&(class, level)).copied()
}

/// StatByLevel.expNeeded is cumulative. Index zero is the starting XP at level one.
fn xp_thresholds() -> &'static [i64] {
    static TABLE: OnceLock<Vec<i64>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut totals = vec![0];
        for row in rows(table!("progression/levels.tsv")) {
            let level = row.get::<usize>(0);
            let threshold = row.get::<i64>(1);
            assert_eq!(level, totals.len(), "nonconsecutive XP level {level}");
            assert!(
                threshold > totals[level - 1],
                "invalid XP threshold at level {level}"
            );
            totals.push(threshold);
        }
        totals
    })
}

/// Size of this level's XP bar. The capped level has no next level.
pub fn exp_to_next(level: i32) -> Option<i64> {
    if !(1..max_level()).contains(&level) {
        return None;
    }
    let totals = xp_thresholds();
    let i = level as usize;
    Some(totals[i] - totals[i - 1])
}

/// Cumulative experience for a character at `level` with `level_exp` progress into that level.
pub fn cumulative_exp(level: i32, level_exp: i64) -> i64 {
    let clamped = level.clamp(1, max_level());
    xp_thresholds()[(clamped - 1) as usize].saturating_add(level_exp.max(0))
}

/// Highest level in `progression/levels.tsv`.
pub fn max_level() -> i32 {
    (xp_thresholds().len() - 1) as i32
}

/// Named combat constant (`combat/constants.tsv`).
pub fn constant(key: &str) -> f64 {
    static TABLE: OnceLock<HashMap<&'static str, f64>> = OnceLock::new();
    *TABLE
        .get_or_init(|| {
            rows(table!("combat/constants.tsv"))
                .map(|row| (row.text(0), row.get(1)))
                .collect()
        })
        .get(key)
        .unwrap_or_else(|| panic!("combat/constants.tsv lacks {key}"))
}

/// Historical base kill XP. Both level and shape must still match the GF template.
/// A recorded zero is distinct from an absent reward.
pub fn monster_exp(zone: u16, template: u32, shape: u32, level: i32) -> Option<i64> {
    type Key = (u16, u32, u32, i32);
    static XP: OnceLock<HashMap<Key, i64>> = OnceLock::new();
    XP.get_or_init(|| {
        rows(table!("progression/monster_exp.tsv"))
            .map(|r| ((r.get(0), r.get(1), r.get(2), r.get(3)), r.get(4)))
            .collect()
    })
    .get(&(zone, template, shape, level))
    .copied()
}

/// NPC critical stats (`combat/npc_critical.tsv`).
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
        rows(table!("combat/npc_critical.tsv"))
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
        .unwrap_or_else(|| panic!("combat/npc_critical.tsv lacks the default row"))
}

/// Authored `(walk_speed, run_speed)` for an NPC template (`combat/npc_speeds.tsv`), or the
/// common default when the template shares it or is absent.
pub fn npc_speeds(hunting_zone_id: u16, template_id: u32) -> (i16, i16) {
    static TABLE: OnceLock<HashMap<(u16, u32), (i16, i16)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(table!("combat/npc_speeds.tsv"))
            .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
            .collect()
    });
    table
        .get(&(hunting_zone_id, template_id))
        .or_else(|| table.get(&(0, 0)))
        .copied()
        .unwrap_or_else(|| panic!("combat/npc_speeds.tsv lacks the default row"))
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

/// Aggro effects of `skill_id` for the class of `template_id` (`combat/skill_aggro.tsv`).
pub fn skill_aggro(template_id: u32, skill_id: u32) -> Option<SkillAggro> {
    let class_id = (template_id % 100) as i32 - 1;
    static TABLE: OnceLock<HashMap<(i32, u32), SkillAggro>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("combat/skill_aggro.tsv"))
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
        .get(&(class_id, skill_id))
        .copied()
}

/// Authored anger mode of an NPC template (`NpcData/Template/Anger`), apart from the gauge size
/// that the GF client DataCenter keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NpcAnger {
    /// How long anger mode lasts once the gauge fills (`time`).
    pub time_ms: u32,
    /// Run speed multiplier while in anger mode (`moveSpeedUpRate`).
    pub move_speed_up_rate: f32,
    /// Death ends anger mode (`clearAngerModeWhenDied`).
    pub clear_when_died: bool,
}

/// Anger mode for an NPC template (`combat/npc_anger.tsv`), or the common default.
pub fn npc_anger(hunting_zone_id: u16, template_id: u32) -> NpcAnger {
    static TABLE: OnceLock<HashMap<(u16, u32), NpcAnger>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(table!("combat/npc_anger.tsv"))
            .map(|row| {
                (
                    (row.get(0), row.get(1)),
                    NpcAnger {
                        time_ms: row.get(2),
                        move_speed_up_rate: row.get(3),
                        clear_when_died: row.get::<u8>(4) != 0,
                    },
                )
            })
            .collect()
    });
    table
        .get(&(hunting_zone_id, template_id))
        .or_else(|| table.get(&(0, 0)))
        .copied()
        .unwrap_or_else(|| panic!("combat/npc_anger.tsv lacks the default row"))
}

/// Milliseconds after `skill_id` spends stamina before the class pool regenerates again
/// (`combat/stamina_recovery_delays.tsv`); 0 when the pool recovers at its next tick.
pub fn stamina_recovery_delay(template_id: u32, skill_id: u32) -> u32 {
    let class_id = (template_id % 100) as i32 - 1;
    static TABLE: OnceLock<HashMap<(i32, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("combat/stamina_recovery_delays.tsv"))
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(class_id, skill_id))
        .copied()
        .unwrap_or(0)
}

/// Authored flying `userslug` projectile launched by a player skill (`combat/user_projectiles.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UserProjectile {
    pub slug_skill_id: u32,
    pub launch_delay_ms: i32,
    pub speed: f32,
    pub range: f32,
    pub radius: f32,
    pub detach_distance: f32,
    pub detach_height: f32,
    pub piercing: bool,
}

/// Server-spawned flying projectile launched by `skill_id` for `class`, when authored.
pub fn user_projectile(class: i32, skill_id: u32) -> Option<UserProjectile> {
    static TABLE: OnceLock<HashMap<(i32, u32), UserProjectile>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(table!("combat/user_projectiles.tsv"))
            .map(|row| {
                (
                    (row.get(0), row.get(1)),
                    UserProjectile {
                        slug_skill_id: row.get(2),
                        launch_delay_ms: row.get(3),
                        speed: row.get(4),
                        range: row.get(5),
                        radius: row.get(6),
                        detach_distance: row.get(7),
                        detach_height: row.get(8),
                        piercing: row.get::<u8>(9) != 0,
                    },
                )
            })
            .collect()
    });
    table.get(&(class, skill_id)).copied()
}

/// Chance in percent that a kill of the NPC grants the item of a hunt-and-deliver objective
/// (`quest/hunt_credit.tsv`); every kill counts when the table has no row.
pub fn hunt_credit_percent(
    quest_id: i32,
    task_id: i32,
    objective: i32,
    hunting_zone_id: u16,
    template_id: u32,
) -> u32 {
    type Key = (i32, i32, i32, u16, u32);
    static TABLE: OnceLock<HashMap<Key, u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("quest/hunt_credit.tsv"))
                .map(|row| {
                    (
                        (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4)),
                        row.get(5),
                    )
                })
                .collect()
        })
        .get(&(quest_id, task_id, objective, hunting_zone_id, template_id))
        .copied()
        .unwrap_or(100)
}

pub struct QuestBranchOption {
    pub automatic: bool,
    pub next_task: i32,
    pub percent: u32,
    pub label_id: i32,
}

/// Authored branch choices keyed by quest, task and contact NPC.
pub fn quest_branches(
    quest: i32,
    task: i32,
    hunting_zone: u16,
    template: u32,
) -> &'static [QuestBranchOption] {
    type Key = (i32, i32, u16, u32);
    static TABLE: OnceLock<HashMap<Key, Vec<QuestBranchOption>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut entries = HashMap::<_, Vec<_>>::new();
            for row in rows(table!("quest/branches.tsv")) {
                entries
                    .entry((row.get(0), row.get(1), row.get(2), row.get(3)))
                    .or_default()
                    .push(QuestBranchOption {
                        automatic: row.get::<u8>(4) != 0,
                        next_task: row.get(5),
                        percent: row.get(6),
                        label_id: row.get(7),
                    });
            }
            entries
        })
        .get(&(quest, task, hunting_zone, template))
        .map_or(&[], Vec::as_slice)
}

/// Whether an achievement is accomplished by any one of its conditions
/// (`progression/achievement_any_condition.tsv`); all of them are needed otherwise.
pub fn achievement_any_condition(id: i32) -> bool {
    static TABLE: OnceLock<std::collections::HashSet<i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("progression/achievement_any_condition.tsv"))
                .map(|row| row.get(0))
                .collect()
        })
        .contains(&id)
}

/// `StrSheet_Quest` string of the button that completes a quest task in its conversation
/// (`quest/complete_buttons.tsv`, the historical `완료버튼Text`).
pub fn quest_complete_button(quest: i32, task: i32) -> Option<i32> {
    static TABLE: OnceLock<HashMap<(i32, i32), i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("quest/complete_buttons.tsv"))
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(quest, task))
        .copied()
}

/// An area section with item rules (`area/item_sections.tsv`, from the historical area data).
#[derive(Clone, Debug, PartialEq)]
pub struct ItemSection {
    pub area: i32,
    pub section: i32,
    min_z: f32,
    max_z: f32,
    fence: Vec<[f32; 2]>,
    /// Territory-only items usable here.
    pub enabled: Vec<u32>,
    /// Items that cannot be used here.
    pub disabled: Vec<u32>,
    /// Items that can be sold here.
    pub sellable: Vec<u32>,
}

impl ItemSection {
    /// Whether `xyz` lies inside the section's fence and height bounds.
    pub fn contains(&self, [x, y, z]: [f32; 3]) -> bool {
        if z < self.min_z || z > self.max_z {
            return false;
        }
        // Even-odd ray cast over the fence polygon.
        let mut inside = false;
        let mut previous = self.fence[self.fence.len() - 1];
        for &point in &self.fence {
            if (point[1] > y) != (previous[1] > y)
                && x < (previous[0] - point[0]) * (y - point[1]) / (previous[1] - point[1])
                    + point[0]
            {
                inside = !inside;
            }
            previous = point;
        }
        inside
    }
}

/// Sections with item rules on `continent`.
pub fn item_sections(continent: i32) -> &'static [ItemSection] {
    static TABLE: OnceLock<HashMap<i32, Vec<ItemSection>>> = OnceLock::new();
    fn ids(row: &Row, column: usize) -> Vec<u32> {
        match row.text(column) {
            "-" => Vec::new(),
            text => text
                .split(',')
                .map(|id| {
                    id.parse()
                        .unwrap_or_else(|_| panic!("{}:{}: invalid id {id}", row.name, row.line))
                })
                .collect(),
        }
    }
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<_>> = HashMap::new();
            for row in rows(table!("area/item_sections.tsv")) {
                let fence = row
                    .text(8)
                    .split(',')
                    .map(|point| {
                        point
                            .split_once(':')
                            .and_then(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]))
                            .unwrap_or_else(|| {
                                panic!("{}:{}: invalid point {point}", row.name, row.line)
                            })
                    })
                    .collect();
                table.entry(row.get(0)).or_default().push(ItemSection {
                    area: row.get(1),
                    section: row.get(2),
                    min_z: row.get(3),
                    max_z: row.get(4),
                    enabled: ids(&row, 5),
                    disabled: ids(&row, 6),
                    sellable: ids(&row, 7),
                    fence,
                });
            }
            table
        })
        .get(&continent)
        .map_or(&[], Vec::as_slice)
}

/// Whether some section enables `item`: such an item is usable only inside those sections.
pub fn territory_item(item: u32) -> bool {
    static ITEMS: OnceLock<std::collections::HashSet<u32>> = OnceLock::new();
    ITEMS
        .get_or_init(|| {
            rows(table!("area/item_sections.tsv"))
                .flat_map(|row| {
                    match row.text(5) {
                        "-" => "",
                        text => text,
                    }
                    .split(',')
                    .filter_map(|id| id.parse().ok())
                    .collect::<Vec<u32>>()
                })
                .collect()
        })
        .contains(&item)
}

/// Items a quest task inserts into or deletes from the bag on completion (`quest/task_items.tsv`,
/// the historical `완료시삽입아이템` and `완료시삭제아이템`), which GF strips from its quest data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestTaskItems {
    pub task: i32,
    pub granted: Vec<(u32, i32)>,
    pub consumed: Vec<(u32, i32)>,
}

/// Completion items of the tasks of `quest`.
pub fn quest_task_items(quest: i32) -> &'static [QuestTaskItems] {
    static TABLE: OnceLock<HashMap<i32, Vec<QuestTaskItems>>> = OnceLock::new();
    fn items(row: &Row, column: usize) -> Vec<(u32, i32)> {
        let text = row.text(column);
        if text == "-" {
            return Vec::new();
        }
        text.split(',')
            .map(|entry| {
                entry
                    .split_once(':')
                    .and_then(|(id, amount)| Some((id.parse().ok()?, amount.parse().ok()?)))
                    .unwrap_or_else(|| panic!("{}:{}: invalid item {entry}", row.name, row.line))
            })
            .collect()
    }
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<_>> = HashMap::new();
            for row in rows(table!("quest/task_items.tsv")) {
                table.entry(row.get(0)).or_default().push(QuestTaskItems {
                    task: row.get(1),
                    granted: items(&row, 2),
                    consumed: items(&row, 3),
                });
            }
            table
        })
        .get(&quest)
        .map_or(&[], Vec::as_slice)
}

/// HP bar count of a boss gauge (`combat/boss_gauge_layers.tsv`), when it has more than one.
pub fn boss_gauge_layers(hunting_zone: u16, template: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(u16, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("combat/boss_gauge_layers.tsv"))
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(hunting_zone, template))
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
            rows(table!("combat/skill_connections.tsv"))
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

/// A guaranteed on-shot effect used by another skill's connection rule.
pub fn skill_connection_effect(template: u32, skill: u32, next: u32) -> Option<(u32, u32)> {
    type Key = (u32, u32, u32);
    static TABLE: OnceLock<HashMap<Key, (u32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("combat/skill_connection_effects.tsv"))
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
            rows(table!("combat/skill_hit_invincibility.tsv"))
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
        .get(&(template, skill, category))
}

/// Effect 248 requires this many stacks before its linked abnormality is invoked.
pub fn abnormality_stack_trigger(id: u32, target: u32) -> Option<(u32, bool)> {
    static TABLE: OnceLock<HashMap<(u32, u32), (u32, bool)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("combat/abnormality_stack_triggers.tsv"))
                .map(|row| {
                    (
                        (row.get(0), row.get(1)),
                        (row.get(2), row.get::<u8>(3) != 0),
                    )
                })
                .collect()
        })
        .get(&(id, target))
        .copied()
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
            rows(table!("combat/skill_air_reactions.tsv"))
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
        .get(&(class_id, skill_id, targeting))
        .copied()
}

/// Motion-1 air-reaction ID for a normal/minion NPC `(hunting_zone_id, template_id)`.
pub fn npc_air_reaction_id(hunting_zone_id: u16, template_id: u32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(u16, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("combat/npc_air_reactions.tsv"))
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(hunting_zone_id, template_id))
        .copied()
}

/// Level-gap adjustment (`combat/level_adjust.tsv`): per-level PvE rate and cap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelAdjust {
    pub pve: f64,
    pub pve_max: f64,
}

/// `kind` is `damage` or `critical`; `enemy` is `strong`, `strong_light_party`,
/// `strong_solo` or `weak`.
pub fn level_adjust(kind: &str, enemy: &str) -> LevelAdjust {
    static TABLE: OnceLock<HashMap<(&'static str, &'static str), LevelAdjust>> = OnceLock::new();
    *TABLE
        .get_or_init(|| {
            rows(table!("combat/level_adjust.tsv"))
                .map(|row| {
                    (
                        (row.text(0), row.text(1)),
                        LevelAdjust {
                            pve: row.get(2),
                            pve_max: row.get(3),
                        },
                    )
                })
                .collect()
        })
        .get(&(kind, enemy))
        .unwrap_or_else(|| panic!("combat/level_adjust.tsv lacks {kind}/{enemy}"))
}

/// Class resource pool (`combat/stamina.tsv`): Warrior and Lancer RE, Archer focus, and the
/// resources other classes build in combat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassResource {
    pub max: i32,
    /// Recovery tick in milliseconds.
    pub tick_ms: u64,
    /// Fraction of `max` recovered per tick; negative rates decay a resource built by skills.
    pub recovery_normal: f64,
    pub recovery_low: f64,
}

impl ClassResource {
    /// Amount restored per tick; zero for resources that skills generate.
    pub fn recovery_per_tick(&self) -> i32 {
        if self.recovery_normal > 0.0 {
            (f64::from(self.max) * self.recovery_normal).round_ties_even() as i32
        } else {
            0
        }
    }

    /// Value of a fresh pool: full for regenerating resources, empty for generated ones.
    pub fn initial(&self) -> i32 {
        if self.recovery_normal > 0.0 {
            self.max
        } else {
            0
        }
    }
}

/// Resource pool of a class at a level. Classes without a `Stamina` entry, or below the level
/// that unlocks a dynamic maximum, have none.
pub fn class_resource(class: i32, level: i32) -> Option<ClassResource> {
    static TABLE: OnceLock<HashMap<i32, Vec<(i32, ClassResource)>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<i32, Vec<(i32, ClassResource)>> = HashMap::new();
        for row in rows(table!("combat/stamina.tsv")) {
            table.entry(row.get(0)).or_default().push((
                row.get(2),
                ClassResource {
                    max: row.get(3),
                    tick_ms: row.get(4),
                    recovery_normal: row.get(5),
                    recovery_low: row.get(6),
                },
            ));
        }
        for rows in table.values_mut() {
            rows.sort_by_key(|(from, _)| *from);
        }
        table
    });
    table
        .get(&class)?
        .iter()
        .rev()
        .find(|(from, _)| *from <= level)
        .map(|(_, resource)| *resource)
        .filter(|resource| resource.max > 0)
}

#[derive(Clone, Copy)]
pub struct ManaProfile {
    pub decays: bool,
    pub tick_cycle: u32,
    pub effect: i32,
    pub decay_ms: u32,
    pub decay_full_ms: u32,
}

pub fn mana_profile(class: i32) -> Option<ManaProfile> {
    static TABLE: OnceLock<HashMap<i32, ManaProfile>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(table!("combat/mana.tsv"))
                .map(|row| {
                    let decays = match row.text(2) {
                        "TypeA" => false,
                        "TypeB" => true,
                        value => {
                            panic!("{}:{}: unknown management type {value}", row.name, row.line)
                        }
                    };
                    (
                        row.get(0),
                        ManaProfile {
                            decays,
                            tick_cycle: row.get::<u32>(3).max(1),
                            effect: row.get(4),
                            decay_ms: row.get(5),
                            decay_full_ms: row.get(6),
                        },
                    )
                })
                .collect()
        })
        .get(&class)
        .copied()
}

/// Scene actors whose base model supplies the pose, without ambient actions.
pub fn fixed_pose(zone: u16, template: u32, shape: u32) -> bool {
    static RULES: OnceLock<Vec<(u16, u32, u32)>> = OnceLock::new();
    RULES
        .get_or_init(|| {
            rows(table!("quest/fixed_poses.tsv"))
                .map(|r| (r.get(0), r.get(1), r.get(2)))
                .collect()
        })
        .contains(&(zone, template, shape))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_bars_span_adjacent_cumulative_thresholds() {
        assert_eq!(exp_to_next(0), None);
        assert_eq!(exp_to_next(1), Some(840));
        assert_eq!(exp_to_next(2), Some(1846));
        assert_eq!(cumulative_exp(3, 0), 2686);
        assert_eq!(cumulative_exp(5, 0), 8300);
        assert_eq!(cumulative_exp(7, 0), 18600);
        assert_eq!(exp_to_next(51), Some(27_707_107));
        assert_eq!(cumulative_exp(70, 0), 77_306_794_231);
        assert_eq!(exp_to_next(max_level()), None);
        for level in 1..max_level() {
            assert_eq!(
                cumulative_exp(level, exp_to_next(level).unwrap()),
                cumulative_exp(level + 1, 0)
            );
        }
    }

    #[test]
    fn tables_parse_and_cover_every_class_and_level() {
        assert_eq!(classes().len(), 13);
        assert_eq!(class_stats(0).power, 58.0);
        assert_eq!(class_stats(99), class_stats(0));
        for class in 0..13 {
            for level in 1..=max_level() {
                assert!(
                    class_vitals(class, level).is_some(),
                    "class {class} level {level}"
                );
            }
        }
        assert!(exp_to_next(1).is_some_and(|exp| exp > 0));
        let l1 = exp_to_next(1).unwrap();
        let l2 = exp_to_next(2).unwrap();
        assert_eq!(cumulative_exp(1, 120), 120);
        assert_eq!(cumulative_exp(2, 60), l1 + 60);
        assert_eq!(cumulative_exp(3, 15), l1 + l2 + 15);
        assert_eq!(constant("type_attack_const"), 100_000.0);
        assert_eq!(npc_critical(0, 0).critical_resist, 180.0);
        assert_eq!(npc_speeds(0, 0), (60, 110));
        let leap = skill_air_reaction(10813, 60100, 0).expect("Valkyrie Leaping Slash knockup");
        assert!(leap.can_start);
        assert_eq!(leap.first_duration_ms, 822);
        let slam = skill_air_reaction(10813, 60100, 1).expect("Valkyrie Leaping Slash slam");
        assert!(!slam.can_start);
        assert_eq!(npc_air_reaction_id(599, 5000), Some(3_002_201));
        assert_eq!(npc_speeds(599, 118), (60, 110));
        assert_eq!(npc_speeds(827, 5019), (45, 108));
        assert_eq!(npc_speeds(828, 5000), (0, 190));
        assert_eq!(npc_anger(0, 0).time_ms, 16_633);
        // Lancer (template 10102) Challenging Shout: flat aggro and a 5 s forced top.
        let shout = skill_aggro(10102, 40100).expect("Challenging Shout");
        assert_eq!(shout.top_aggro_ms, 5_000);
        assert!(shout.aggro > 10_000.0);
        let predator = npc_anger(828, 5000);
        assert_eq!(
            (predator.time_ms, predator.move_speed_up_rate),
            (8_906, 2.0)
        );
        assert_eq!(constant("aggro_new_target_bonus"), 100.0);
        assert_eq!(monster_exp(828, 5000, 300722, 5), Some(820));
        assert_eq!(monster_exp(828, 5000, 300722, 6), None);
        assert_eq!(monster_exp(828, 5000, 300723, 5), None);
        assert_eq!(monster_exp(827, 5019, 300933, 2), Some(149));
        assert_eq!(monster_exp(599, 124, 301600, 1), Some(0));
        let pulse = user_projectile(4, 40110).unwrap();
        assert_eq!(
            (
                pulse.slug_skill_id,
                pulse.speed as i32,
                pulse.range as i32,
                pulse.piercing
            ),
            (40120, 700, 525, true)
        );
        assert!(level_adjust("critical", "weak").pve > 0.0);
    }

    #[test]
    fn class_resources_follow_level_and_class() {
        let warrior = class_resource(0, 1).unwrap();
        assert_eq!((warrior.max, warrior.initial()), (1500, 1500));
        assert_eq!(warrior.recovery_per_tick(), 150);
        assert!(class_resource(4, 65).is_none(), "sorcerer has no pool");
        assert!(class_resource(9, 9).is_none(), "gunner unlocks at level 10");
        let gunner = class_resource(9, 20).unwrap();
        assert_eq!((gunner.max, gunner.initial()), (1220, 0));
        assert_eq!(class_resource(9, 65).unwrap().max, 1500);
    }
}
