// SPDX-License-Identifier: AGPL-3.0-only
//! The TERA server switches and GM commands shown by the launcher.

use emu_launcher_core::{
    gm::{Delivery, GmCommand, GmParam},
    options::{OptionCategory, OptionSpec},
};
use tera_assets::gm::ParamKind;

pub const RUNTIME_CATALOG_ENV: &str = "TERA_GAME_DATA_PATH";

fn category(id: &str, title: &str) -> OptionCategory {
    OptionCategory {
        id: id.into(),
        title: title.into(),
    }
}

pub fn option_categories() -> Vec<OptionCategory> {
    vec![
        category("world", "World & Network (Server)"),
        category("test", "Desktop Test Switches (Server)"),
        category("diagnostic", "Diagnostics & Traces (Server)"),
        category("data", "Data Paths (Server)"),
    ]
}

/// Environment switches read by `tera-server`. The launcher passes them when
/// it starts the local server.
pub fn server_options() -> Vec<OptionSpec> {
    vec![
        OptionSpec::text(
            "TERA_SOLO_ZONES",
            "world",
            "Solo zones",
            "Comma-separated zone IDs where each player sees only their own actors and local chat.",
            "9828",
        ),
        OptionSpec::text(
            "TERA_BIND_ADDRESS",
            "world",
            "Bind address",
            "Address the game port listens on. Use 0.0.0.0 for LAN play; the default is 127.0.0.1.",
            "127.0.0.1",
        ),
        OptionSpec::text(
            "TERA_SERVER_NAME",
            "world",
            "Server name",
            "Name reported by the status endpoint.",
            "TeraEmu-115.02",
        ),
        OptionSpec::toggle(
            "TERA_NATIVE_ITEM_MIX_TEST",
            "test",
            "Native item mixing (contract 33)",
            "Routes mix items such as Needle and Thread through the candidate merge contract.",
            false,
        ),
        OptionSpec::toggle(
            "TERA_NPC_IMPACT_DEADLINES",
            "test",
            "NPC impact deadline scheduler",
            "Resolves authored NPC skill impacts on their own deadlines instead of the simulation tick.",
            false,
        ),
        OptionSpec::text(
            "TERA_DEBUG_PASSIVE_NPCS",
            "test",
            "Passive NPCs",
            "Comma-separated hunting zone:template keys that never enter combat, for example 828:5000.",
            "828:5000",
        ),
        OptionSpec::toggle(
            "TERA_TRACE_WORK_TRAVEL",
            "diagnostic",
            "Work-object travel trace",
            "Logs a [WorkTravel] line with the interval between a departure script and the topology load.",
            false,
        ),
        OptionSpec::text(
            "TERA_PACKET_TRACE_PATH",
            "diagnostic",
            "Packet trace file",
            "Writes decoded packets to this file.",
            "data/packets.jsonl",
        ),
        OptionSpec::text(
            "TERA_XP_TRACE_PATH",
            "diagnostic",
            "XP ledger file",
            "Records kill, quest and GM experience awards in TSV. Replaces the file at server startup.",
            "data/xp.tsv",
        ),
        OptionSpec::text(
            "TERA_TIMING_TRACE_PATH",
            "diagnostic",
            "Timing trace file",
            "Writes handler timing samples to this file.",
            "data/timing.json",
        ),
        OptionSpec::text(
            "TERA_PROFILE_PATH",
            "diagnostic",
            "Profiler report",
            "Enables named-scope profiling and writes the report to this file.",
            "data/profile.txt",
        ),
        OptionSpec::text(
            "TERA_DB_PATH",
            "data",
            "Database",
            "SQLite database path. The default is data/tera.db.",
            "data/tera.db",
        ),
        OptionSpec::text(
            RUNTIME_CATALOG_ENV,
            "data",
            "Runtime catalog",
            "Use an existing catalog or leave blank to let the launcher manage data/game_data.",
            "data/game_data",
        ),
        OptionSpec::text(
            "TERA_WORLD_CONTENT_PATH",
            "data",
            "World content overlay",
            "Replaces the embedded world tables and any local world import.",
            "data/world_content.local.json",
        ),
        OptionSpec::text(
            "TERA_GAMEPLAY_RULES_PATH",
            "data",
            "Gameplay rules",
            "Extra gameplay rules loaded after the catalog.",
            "",
        ),
    ]
}

/// Commands the server implements, grouped by catalog category. Every one runs through the
/// server GM bridge inside the target character's session, so the launcher sends them all.
pub fn gm_commands() -> Vec<GmCommand> {
    tera_assets::gm::implemented()
        .map(|command| {
            command.params.iter().fold(
                GmCommand::new(
                    &format!("!{}", command.name),
                    tera_assets::gm::category_title(command.category),
                    command.summary,
                    Delivery::Remote,
                ),
                |entry, param| {
                    let spec = match param.kind {
                        ParamKind::Integer { min, max } => GmParam::integer(
                            param.name,
                            &format!("{min} to {max}."),
                            min,
                            max,
                            param.default,
                        ),
                        ParamKind::Text => GmParam::text(param.name, "Free text.", param.default),
                    };
                    entry.param(if param.optional {
                        spec.optional()
                    } else {
                        spec
                    })
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_is_consistent() {
        let categories: HashSet<_> = option_categories().into_iter().map(|c| c.id).collect();
        let options = server_options();
        assert!(options.iter().all(|o| categories.contains(&o.category)));
        assert!(options.iter().all(|o| o.key.starts_with("TERA_")));
        let names: HashSet<_> = gm_commands().into_iter().map(|c| c.name).collect();
        assert_eq!(names.len(), gm_commands().len());
        let item = gm_commands()
            .into_iter()
            .find(|command| command.name == "!item_add")
            .unwrap();
        assert_eq!(item.compose(&[]), "!item_add 6552");
        assert_eq!(item.category, "Items & inventory");
    }
}
