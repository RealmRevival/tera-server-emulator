// SPDX-License-Identifier: AGPL-3.0-only

//! GM command catalog (`assets/gm`): command keywords for the in-game GM console and
//! operator console, plus the emulator's own commands, grouped into categories.

use std::sync::OnceLock;

const COMMANDS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/gm/commands.tsv"
));
const CATEGORIES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/gm/categories.tsv"
));

/// Where a command comes from.
/// Commands the server implements, in catalog order of their categories. The server, the
/// launcher and `tera-codegen progress` all read this list.
pub const IMPLEMENTED: &[&str] = &[
    // Character & stats
    "level",
    "set_pc_level",
    "set_exp",
    "add_exp",
    "add_skill_polishing_exp",
    "perfect_skillPolishing",
    "add_ep",
    "add_epexp",
    "reset_daily_epexp",
    "learn_epperk",
    "reset_ep",
    "reset_epperk",
    "add_hp",
    "add_mp",
    "mpfull",
    "invincible",
    "itisagooddaytodie",
    "nodie",
    "killme",
    "killme2",
    "resurrection",
    "show_user_status",
    // Movement & teleport
    "gopos",
    "iwanttomove",
    "teleport",
    "move_to_village",
    "summonParty",
    "accept_revival",
    "cancelaction",
    "dropitem",
    "passive_on",
    "passive_off",
    "passive_show",
    "perfect_level",
    "speed",
    "iamtheflashman",
    "atk_speed",
    "add_st",
    "add_actpoint",
    "stfull",
    "nonrecovery_st",
    "nonrecovery_hp",
    "nonrecovery_mp",
    "lootitem",
    "makeitem_range",
    "makeitems",
    "set_achievement_accomplished",
    "set_all_achievement_accomplished",
    "accomplish_achievement_rate",
    "clear_achievement",
    "clear_all_achievement",
    "set_achievement_cond_value",
    "set_npcguild_point",
    "social",
    "recalc_stat",
    "invisible",
    "msg_dungeon",
    "view_channel",
    "show_items",
    "ware_list",
    "clearware",
    "despawnallnpc",
    "spawnallnpc",
    "startfieldevent",
    "endfieldevent",
    "dungeon_flag",
    "leave_dungeon",
    "reset_dungeon_enter_count",
    "reset_dungeonhistory",
    "fail_quest",
    "damage",
    "crest",
    "clear_all_crest",
    "crest_all",
    "parcel_send",
    "parcel_recv",
    "recv_all_parcel",
    "jumpto",
    "force_load_topo",
    "set_pc_loc",
    "make_party",
    "make_party2",
    "leave_party",
    "kick_party",
    "change_party_manager",
    "goto",
    "whereis",
    "showpos",
    // Items & money
    "item_add",
    "insert_item",
    "makeitem",
    "makemoney",
    "setmoney",
    "set_money",
    "list_ended",
    "return_ended",
    // Quests
    "start_quest",
    "next_task",
    "jump_task",
    "clear_quest",
    "complete_all_quest",
    "refresh_quest",
    "reset_daily_event_quest",
    "get_quest",
    // Skills
    "learn_skill",
    "forget_skill",
    "clear_all_skill",
    "clearcool",
    "nocool",
    // Abnormalities
    "abnormality",
    "abnormality_time",
    "abnormality_off",
    "clearallabnormality",
    "clearbuff",
    "abnormality_show",
    "item_list",
    "showinven",
    "item_del",
    "identify_items",
    "increaseinvensize",
    // NPCs
    "spawnnpc",
    "kill",
    "angry",
    "calmdown",
    "clear_aggro",
    "pausenpc",
    "resumenpc",
    "vaporize",
    "spawn_territory",
    "despawn_territory",
    // Guilds
    "remove_guildlogo",
    // Pets & mounts
    // Server
    "notify",
    "msg_system",
    "list",
    "show_time",
    "trust_clock",
    // Diagnostics
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A standard GM console command keyword.
    Standard,
    /// Only this emulator has it.
    Own,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParamKind {
    Integer {
        min: i64,
        max: i64,
    },
    /// Free text; in the last position it may contain spaces.
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: &'static str,
    pub kind: ParamKind,
    pub default: &'static str,
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    /// Keyword without the `!` prefix.
    pub name: &'static str,
    pub source: Source,
    pub category: &'static str,
    /// False for diagnostics, anti-cheat and billing commands the emulator will not implement.
    pub in_scope: bool,
    pub params: Vec<Param>,
    /// Documented argument syntax for the GM command, when available.
    pub documented_usage: &'static str,
    pub summary: &'static str,
}

impl Command {
    /// Usage line such as `/@jump_task <quest_id> <task>`. Commands without structured
    /// parameters fall back to the documented syntax.
    pub fn usage(&self) -> String {
        if self.params.is_empty() && !self.documented_usage.is_empty() {
            return format!("/@{} {}", self.name, self.documented_usage);
        }
        let mut usage = format!("/@{}", self.name);
        for param in &self.params {
            if param.optional {
                usage.push_str(&format!(" [{}]", param.name));
            } else {
                usage.push_str(&format!(" <{}>", param.name));
            }
        }
        usage
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    pub id: &'static str,
    pub title: &'static str,
}

fn lines(text: &'static str) -> impl Iterator<Item = (usize, Vec<&'static str>)> {
    text.lines()
        .enumerate()
        .skip(1)
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| (index + 1, line.split('\t').collect()))
}

fn invalid<T>(spec: &str, line: usize) -> T {
    panic!("gm/commands.tsv:{line}: invalid parameter `{spec}`")
}

fn param(spec: &'static str, line: usize) -> Param {
    let fields: Vec<&str> = spec.split(':').collect();
    let (name, optional) = match fields[0] {
        name if name.ends_with('?') => (&name[..name.len() - 1], true),
        name => (name, false),
    };
    let default = fields.get(4).copied().unwrap_or("");
    let kind = match fields.get(1).copied() {
        Some("int") => {
            let bound = |index: usize| -> i64 {
                fields
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .unwrap_or_else(|| invalid(spec, line))
            };
            ParamKind::Integer {
                min: bound(2),
                max: bound(3),
            }
        }
        Some("text") => ParamKind::Text,
        _ => invalid(spec, line),
    };
    // A text default may itself contain colons (`828:5000`).
    let default = if kind == ParamKind::Text {
        let prefix = fields[..4.min(fields.len())].join(":").len() + 1;
        spec.get(prefix..).unwrap_or("")
    } else {
        default
    };
    Param {
        name,
        kind,
        default,
        optional,
    }
}

/// Every catalogued command, in category order.
pub fn commands() -> &'static [Command] {
    static TABLE: OnceLock<Vec<Command>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let known: Vec<&str> = categories().iter().map(|category| category.id).collect();
        lines(COMMANDS)
            .map(|(line, cells)| {
                let cell = |index: usize| {
                    cells
                        .get(index)
                        .copied()
                        .unwrap_or_else(|| panic!("gm/commands.tsv:{line}: missing column {index}"))
                };
                let category = cell(2);
                assert!(
                    known.contains(&category),
                    "gm/commands.tsv:{line}: unknown category `{category}`"
                );
                Command {
                    name: cell(0),
                    source: match cell(1) {
                        "std" => Source::Standard,
                        "own" => Source::Own,
                        other => panic!("gm/commands.tsv:{line}: unknown source `{other}`"),
                    },
                    category,
                    in_scope: match cell(3) {
                        "in" => true,
                        "out" => false,
                        other => panic!("gm/commands.tsv:{line}: unknown scope `{other}`"),
                    },
                    params: cell(4)
                        .split(';')
                        .filter(|spec| !spec.is_empty())
                        .map(|spec| param(spec, line))
                        .collect(),
                    documented_usage: cell(5),
                    summary: cell(6),
                }
            })
            .collect()
    })
}

pub fn categories() -> &'static [Category] {
    static TABLE: OnceLock<Vec<Category>> = OnceLock::new();
    TABLE.get_or_init(|| {
        lines(CATEGORIES)
            .map(|(_, cells)| Category {
                id: cells[0],
                title: cells[1],
            })
            .collect()
    })
}

/// The command named `name`, ignoring case and a leading `!`.
pub fn command(name: &str) -> Option<&'static Command> {
    // Standard GM console syntax: `/@command` or `@command`.
    let name = name
        .strip_prefix("/@")
        .or_else(|| name.strip_prefix('@'))
        .unwrap_or(name);
    commands()
        .iter()
        .find(|command| command.name.eq_ignore_ascii_case(name))
}

/// Implemented commands in catalog order.
pub fn implemented() -> impl Iterator<Item = &'static Command> {
    commands()
        .iter()
        .filter(|command| IMPLEMENTED.contains(&command.name))
}

pub fn category_title(id: &str) -> &'static str {
    categories()
        .iter()
        .find(|category| category.id == id)
        .map_or("Other", |category| category.title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_parses_with_unique_names() {
        let names: HashSet<_> = commands()
            .iter()
            .map(|command| command.name.to_ascii_lowercase())
            .collect();
        assert_eq!(names.len(), commands().len());
        assert!(
            commands()
                .iter()
                .filter(|command| command.source == Source::Standard)
                .count()
                > 500
        );
        let jump = command("/@JUMP_TASK").unwrap();
        assert_eq!(jump.usage(), "/@jump_task <quest_id> <task>");
        assert_eq!(jump.category, "quests");
        let spawn = command("@spawnnpc").unwrap();
        assert_eq!(spawn.params[0].default, "827:5017");
        assert_eq!(
            command("item_add").unwrap().params[1],
            Param {
                name: "count",
                kind: ParamKind::Integer { min: 1, max: 9999 },
                default: "1",
                optional: true,
            }
        );
        assert_eq!(category_title("quests"), "Quests");
        assert_eq!(implemented().count(), IMPLEMENTED.len());
    }
}
