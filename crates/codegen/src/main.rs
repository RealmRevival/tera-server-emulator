// SPDX-License-Identifier: AGPL-3.0-only

//! Repository code generation for the Rust implementation.
//!
//! `tera-codegen progress` writes the per-system protocol progress into `README.md` and
//! `docs/OPCODE_REGISTRY.md`. `--check` exits with an error when either file is stale.

mod commands;
mod datasheets;
mod gameplay;
mod protocol_report;
mod routes;
mod schema;
mod systems;

use commands::gm_summary;
use gameplay::{combat_registry, systems_summary};
use protocol_report::{registry, summary};
use routes::{Route, load_opcodes, rust_replies, rust_routes};

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

use schema::{FieldCount, Schemas};

const START: &str = "<!-- PROGRESS:START -->";
const END: &str = "<!-- PROGRESS:END -->";

struct Opcode {
    id: u16,
    name: String,
    request: bool,
    system: &'static str,
}

struct Row<'a> {
    opcode: &'a Opcode,
    implemented: bool,
    route: Option<Route>,
    fields: Option<FieldCount>,
}

#[derive(Default)]
struct Totals {
    total: usize,
    implemented: usize,
    known: usize,
    fields: usize,
}

impl Totals {
    fn add(&mut self, row: &Row) {
        self.total += 1;
        if row.implemented {
            self.implemented += 1;
            if let Some(fields) = &row.fields {
                self.known += fields.known;
                self.fields += fields.total;
            }
        }
    }

    fn opcode_share(&self) -> f64 {
        ratio(self.implemented, self.total)
    }

    fn field_share(&self) -> f64 {
        ratio(self.known, self.fields)
    }

    fn overall(&self) -> f64 {
        self.opcode_share() * self.field_share()
    }
}

fn ratio(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        1.0
    } else {
        part as f64 / whole as f64
    }
}

fn percent(share: f64) -> usize {
    (share * 100.0).floor() as usize
}

fn bar(share: f64) -> String {
    let filled = (share * 20.0).floor() as usize;
    format!("`{}{}`", "█".repeat(filled), "░".repeat(20 - filled))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(|dir| PathBuf::from(dir).join("../.."))
        .unwrap_or_else(|| PathBuf::from("."));
    let result = match args.first().map(String::as_str) {
        Some("progress") => progress(&root, args.iter().any(|arg| arg == "--check")),
        Some("datasheets") => {
            let input = args
                .iter()
                .position(|arg| arg == "--input")
                .and_then(|index| args.get(index + 1))
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("TERA_DATASHEETS_PATH").map(PathBuf::from));
            match input {
                Some(input) => {
                    datasheets::run(&root, &input, args.iter().any(|arg| arg == "--check"))
                }
                None => {
                    eprintln!(
                        "usage: tera-codegen datasheets --input <Datasheet directory> [--check]"
                    );
                    return ExitCode::from(2);
                }
            }
        }
        _ => {
            eprintln!(
                "usage: tera-codegen progress [--check] | datasheets --input <dir> [--check]"
            );
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("tera-codegen: {error}");
            ExitCode::FAILURE
        }
    }
}

fn progress(root: &Path, check: bool) -> io::Result<bool> {
    let opcodes = load_opcodes(&root.join("assets/protocol/opcodes.115.02.tsv"))?;
    let schemas = Schemas::load(&root.join("schemas"))?;
    let server = root.join("crates/server/src");
    let routes = rust_routes(&fs::read_to_string(server.join("handlers.rs"))?)?;
    let mut replies = BTreeSet::new();
    rust_replies(&server, &mut replies)?;

    let known: BTreeSet<&str> = opcodes.iter().map(|o| o.name.as_str()).collect();
    if let Some(route) = routes.keys().find(|route| !known.contains(route.as_str())) {
        return Err(io::Error::other(format!(
            "route {route} is not in the opcode map"
        )));
    }
    let rows: Vec<Row> = opcodes
        .iter()
        .map(|opcode| Row {
            opcode,
            route: routes.get(&opcode.name).copied(),
            implemented: if opcode.request {
                routes.get(&opcode.name).is_some_and(|r| r.counted())
            } else {
                replies.contains(&opcode.name)
            },
            fields: schemas.count(&opcode.name),
        })
        .collect();

    let gameplay = systems_summary(root)?;
    let summary = summary(&rows, &gameplay);
    let registry = registry(&rows, &summary);
    let combat_registry = combat_registry(root, &gameplay)?;
    let readme_path = root.join("README.md");
    let readme = fs::read_to_string(&readme_path)?;
    let updated_readme = replace_block(&readme, &summary)?;
    let registry_path = root.join("docs/OPCODE_REGISTRY.md");
    let current_registry = fs::read_to_string(&registry_path).unwrap_or_default();
    let combat_registry_path = root.join("docs/COMBAT_REGISTRY.md");
    let current_combat_registry = fs::read_to_string(&combat_registry_path).unwrap_or_default();

    let stale = normalize(&readme) != normalize(&updated_readme)
        || normalize(&current_registry) != normalize(&registry)
        || normalize(&current_combat_registry) != normalize(&combat_registry);
    if check {
        if stale {
            eprintln!(
                "README.md, docs/OPCODE_REGISTRY.md or docs/COMBAT_REGISTRY.md is stale; run `cargo run -p tera-codegen -- progress`."
            );
        }
        return Ok(!stale);
    }
    if stale {
        fs::write(&readme_path, with_newlines(&updated_readme, &readme))?;
        fs::write(&registry_path, &registry)?;
        fs::write(&combat_registry_path, &combat_registry)?;
    }
    let implemented = rows.iter().filter(|row| row.implemented).count();
    let requests = routes.values().filter(|r| r.counted()).count();
    println!(
        "[progress] {implemented} implemented opcodes ({} requests, {} replies)",
        requests,
        implemented - requests
    );
    Ok(true)
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn with_newlines(text: &str, original: &str) -> String {
    let text = normalize(text);
    if original.contains("\r\n") {
        text.replace('\n', "\r\n")
    } else {
        text
    }
}

fn replace_block(readme: &str, block: &str) -> io::Result<String> {
    let text = normalize(readme);
    let (Some(start), Some(end)) = (text.find(START), text.find(END)) else {
        return Err(io::Error::other("README.md has no progress markers"));
    };
    Ok(format!(
        "{}{START}\n{block}{END}{}",
        &text[..start],
        &text[end + END.len()..]
    ))
}
