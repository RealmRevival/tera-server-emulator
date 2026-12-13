// SPDX-License-Identifier: AGPL-3.0-only

//! Repository code generation for the Rust implementation.
//!
//! `tera-codegen progress` writes the per-system protocol progress into `README.md` and
//! `docs/OPCODE_REGISTRY.md`. `--check` exits with an error when either file is stale.

mod datasheets;
mod schema;
mod systems;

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

fn load_opcodes(path: &Path) -> io::Result<Vec<Opcode>> {
    let mut opcodes = Vec::new();
    for line in fs::read_to_string(path)?.lines().skip(1) {
        let fields: Vec<&str> = line.trim().split('\t').collect();
        if fields.len() < 3 || line.starts_with('#') {
            continue;
        }
        let Ok(id) = fields[0].parse() else { continue };
        opcodes.push(Opcode {
            id,
            name: fields[1].to_owned(),
            request: fields[2] == "C2S",
            system: systems::classify(fields[1]),
        });
    }
    Ok(opcodes)
}

/// Request routes registered in the Rust dispatcher (`C_NAME => Type => Handler,`).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Route {
    Ignored,
    Empty,
    Partial,
    Routed,
}

impl Route {
    fn counted(self) -> bool {
        matches!(self, Self::Routed | Self::Partial)
    }
}

fn rust_routes(source: &str) -> io::Result<BTreeMap<String, Route>> {
    let mut routes = BTreeMap::<String, Route>::new();
    for line in source.lines() {
        let (entry, comment) = line.split_once("//").unwrap_or((line, ""));
        let parts: Vec<_> = entry.trim().trim_end_matches(',').split(" => ").collect();
        if parts.len() != 3 || !parts[0].starts_with("C_") {
            continue;
        }
        let status = match (parts[2], comment.trim().strip_prefix("coverage: ")) {
            ("Ignore", _) => Route::Ignored,
            (_, Some("empty")) => Route::Empty,
            (_, Some("partial")) => Route::Partial,
            (_, None) => Route::Routed,
            (_, Some(value)) => return Err(io::Error::other(format!("unknown coverage {value}"))),
        };
        routes
            .entry(parts[0].to_owned())
            .and_modify(|r| *r = (*r).max(status))
            .or_insert(status);
    }
    Ok(routes)
}

/// Server-to-client packets the Rust server constructs outside its tests.
fn rust_replies(directory: &Path, replies: &mut BTreeSet<String>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if name != "tests" {
                rust_replies(&path, replies)?;
            }
            continue;
        }
        if name == "tests.rs" || path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let source = fs::read_to_string(&path)?;
        let source = &source[..inline_test_module(&source).unwrap_or(source.len())];
        let bytes = source.as_bytes();
        let mut index = 0;
        while let Some(offset) = source[index..].find("S_") {
            let start = index + offset;
            index = start + 2;
            if start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
                continue;
            }
            let end = start
                + source[start..]
                    .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                    .unwrap_or(source.len() - start);
            let packet = &source[start..end];
            let rest = source[end..].trim_start();
            let preceded = source[..start].ends_with("opcode::");
            if preceded || rest.starts_with('{') || rest.starts_with("::default(") {
                replies.insert(packet.to_owned());
            }
        }
    }
    Ok(())
}

/// Start of the first inline `#[cfg(test)] mod name { ... }`. A `mod tests;` declaration
/// points to another file and leaves the rest of this one in scope.
fn inline_test_module(source: &str) -> Option<usize> {
    source
        .match_indices("#[cfg(test)]")
        .find_map(|(start, attribute)| {
            let item = source[start + attribute.len()..].trim_start();
            let line = item.lines().next().unwrap_or("");
            (item.starts_with("mod ") && line.trim_end().ends_with('{')).then_some(start)
        })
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

fn systems<'a>(rows: &'a [Row<'a>]) -> BTreeMap<&'static str, Vec<&'a Row<'a>>> {
    let mut systems: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for row in rows {
        systems.entry(row.opcode.system).or_default().push(row);
    }
    systems
}

fn summary(rows: &[Row], gameplay: &str) -> String {
    let systems = systems(rows);
    let mut table: Vec<(&str, Totals)> = systems
        .iter()
        .filter(|(system, _)| **system != systems::OUT_OF_SCOPE)
        .map(|(system, rows)| {
            let mut totals = Totals::default();
            rows.iter().for_each(|row| totals.add(row));
            (*system, totals)
        })
        .collect();
    table.sort_by(|a, b| {
        b.1.overall()
            .total_cmp(&a.1.overall())
            .then_with(|| a.0.cmp(b.0))
    });
    let mut total = Totals::default();
    for (_, totals) in &table {
        total.total += totals.total;
        total.implemented += totals.implemented;
        total.known += totals.known;
        total.fields += totals.fields;
    }
    let excluded = systems.get(systems::OUT_OF_SCOPE).map_or(0, Vec::len);

    let mut out = String::new();
    out.push_str(
        "_Generated by `cargo run -p tera-codegen -- progress`; do not edit by hand._\n\n",
    );
    let _ = writeln!(
        out,
        "**Opcodes** counts the GF `115.02` x64 opcodes of each system that the Rust server implements: a routed request or a reply the server constructs. Ignored requests and explicitly marked empty responses are excluded from the implemented count. Partial routes count toward protocol coverage. Routing alone does not establish gameplay parity. **Missing** is the number of remaining opcodes in that system. **Fields** is the share of fields in implemented packets with a recovered meaning; `Unk*` fields and `pad<N>` gaps in `schemas/*.prot` count as unknown, and implemented packets without a shared schema are left out. **Overall** = opcodes × fields. Out of scope (excluded): {excluded} {}.\n",
        systems::OUT_OF_SCOPE
    );
    out.push_str(
        "| System | Opcodes | Missing | Fields | Overall |\n| :--- | ---: | ---: | ---: | :--- |\n",
    );
    let row = |out: &mut String, name: &str, totals: &Totals| {
        let _ = writeln!(
            out,
            "| {name} | {}/{} ({}%) | {} | {}/{} ({}%) | {} {}% |",
            totals.implemented,
            totals.total,
            percent(totals.opcode_share()),
            totals.total - totals.implemented,
            totals.known,
            totals.fields,
            percent(totals.field_share()),
            bar(totals.overall()),
            percent(totals.overall()),
        );
    };
    for (name, totals) in &table {
        row(&mut out, name, totals);
    }
    row(&mut out, "**Total**", &total);
    out.push_str("\nOpcode coverage measures Rust source, not gameplay fidelity. Desktop verification is tracked in [Status](docs/STATUS.md) and the [Roadmap](ROADMAP.md). Every unknown field and every missing opcode is listed in the [opcode registry](docs/OPCODE_REGISTRY.md).\n\n");

    out.push_str(&gm_summary());
    out.push_str(gameplay);

    let mut details = String::new();
    let mut count = 0;
    for (system, rows) in &systems {
        let mut names: Vec<String> = rows
            .iter()
            .filter(|row| row.implemented)
            .filter_map(|row| {
                let fields = row.fields.as_ref()?;
                (fields.known < fields.total)
                    .then(|| format!("`{}` ({})", row.opcode.name, fields.total - fields.known))
            })
            .collect();
        if names.is_empty() {
            continue;
        }
        names.sort();
        count += names.len();
        let _ = writeln!(
            details,
            "**{system}** ({})\n\n{}\n",
            names.len(),
            names.join(", ")
        );
    }
    let _ = writeln!(
        out,
        "<details><summary>Implemented packets that still contain unknown fields ({count})</summary>\n\n{details}</details>\n"
    );
    out
}

/// GM command coverage against the historical server's console, by category.
fn gm_summary() -> String {
    use tera_assets::gm::{self, Source};
    let mut out = String::from(
        "### GM commands\n\n**Commands** counts the keywords of the historical server's GM console (`assets/gm/commands.tsv`) that the Rust server runs, through in-game chat (`!command`) or the launcher bridge. Out of scope (excluded): ",
    );
    let historical = || {
        gm::commands()
            .iter()
            .filter(|command| command.source == Source::Historical)
    };
    let excluded = historical().filter(|command| !command.in_scope).count();
    let extras: Vec<String> = gm::commands()
        .iter()
        .filter(|command| command.source == Source::Emulator)
        .map(|command| format!("`!{}`", command.name))
        .collect();
    let _ = writeln!(
        out,
        "{excluded} diagnostics, anti-cheat and billing commands. Emulator additions (not counted): {}.\n",
        extras.join(", ")
    );
    out.push_str("| Category | Commands | Missing | Coverage |\n| :--- | ---: | ---: | :--- |\n");
    let mut rows: Vec<(&str, usize, usize)> = gm::categories()
        .iter()
        .map(|category| {
            let commands: Vec<_> = historical()
                .filter(|command| command.in_scope && command.category == category.id)
                .collect();
            let done = commands
                .iter()
                .filter(|command| gm::IMPLEMENTED.contains(&command.name))
                .count();
            (category.title, done, commands.len())
        })
        .filter(|(_, _, total)| *total > 0)
        .collect();
    rows.sort_by(|a, b| {
        ratio(b.1, b.2)
            .total_cmp(&ratio(a.1, a.2))
            .then_with(|| a.0.cmp(b.0))
    });
    let line = |out: &mut String, name: &str, done: usize, total: usize| {
        let share = ratio(done, total);
        let _ = writeln!(
            out,
            "| {name} | {done}/{total} ({}%) | {} | {} {}% |",
            percent(share),
            total - done,
            bar(share),
            percent(share)
        );
    };
    let (mut done, mut total) = (0, 0);
    for (name, category_done, category_total) in &rows {
        line(&mut out, name, *category_done, *category_total);
        done += category_done;
        total += category_total;
    }
    line(&mut out, "**Total**", done, total);
    out.push('\n');
    out
}

/// Quest task kinds the server runs, as named in the historical `QuestData` (`Task/Header/이름`).
/// The catalog maps these to task kinds (`runtime_extraction/quests.rs`); movie, teleport and
/// item-use tasks, which GF ships empty, come back through `import-world-content`. Condition
/// tasks count only for the conditions the server checks.
const SUPPORTED_QUEST_TASKS: &[&str] = &[
    "방문Task",
    "사냥Task",
    "그룹사냥Task",
    "사냥전달Task",
    "반복Task",
    "아이템전달Task",
    "찔러준아이템전달Task",
    "채집Task",
    "채집완료Task",
    "오브젝트동작Task",
    "PC이동Task",
    "분기Task",
    "동영상재생Task",
    "텔레포트Task",
    "아이템사용Task",
    "조건Task/아이템사용",
    "조건Task/스킬습득",
    "사냥수집Task",
    "던전이벤트Task",
    "이상상태Task",
];

/// Reads a `assets/game/coverage` usage table into `(key, weight)` rows; `column` picks the
/// weight column.
fn usage(root: &Path, name: &str, column: usize) -> io::Result<Vec<(String, usize)>> {
    let path = root.join("assets/game").join(name);
    let text = fs::read_to_string(&path)
        .map_err(|error| io::Error::other(format!("{}: {error}", path.display())))?;
    text.lines()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.trim_end().split('\t').collect();
            let weight = fields
                .get(column)
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| io::Error::other(format!("{}: bad row {line}", path.display())))?;
            Ok((fields[0].to_owned(), weight))
        })
        .collect()
}

/// Weighted coverage of gameplay systems against how often the historical datasheets author
/// each kind of rule.
fn systems_summary(root: &Path) -> io::Result<String> {
    use tera_assets::effects::{AbnormalityEffectType, PassivityEffectType};
    let abnormal = usage(root, tera_assets::tables::ABNORMALITY_EFFECTS.path, 2)?;
    let passive = usage(root, tera_assets::tables::PASSIVITY_EFFECTS.path, 1)?;
    let quests = usage(root, tera_assets::tables::QUEST_TASKS.path, 1)?;
    let done = |rows: &[(String, usize)], implemented: &dyn Fn(&str) -> bool| {
        let kinds = rows.iter().filter(|(key, _)| implemented(key)).count();
        let weight = rows
            .iter()
            .filter(|(key, _)| implemented(key))
            .map(|(_, weight)| weight)
            .sum::<usize>();
        let total = rows.iter().map(|(_, weight)| weight).sum::<usize>();
        (kinds, rows.len(), weight, total)
    };
    let effect = |id: &str, check: &dyn Fn(i32) -> bool| id.parse().is_ok_and(check);
    let areas = [
        (
            "Abnormality effects",
            "effect rows",
            done(&abnormal, &|id| {
                effect(id, &|id| {
                    AbnormalityEffectType::from_id(id).is_some_and(|kind| kind.implemented())
                })
            }),
        ),
        (
            "Passivity effects",
            "passivities",
            done(&passive, &|id| {
                effect(id, &|id| {
                    PassivityEffectType::from_id(id).is_some_and(|kind| kind.implemented())
                })
            }),
        ),
        (
            "Quest tasks",
            "tasks",
            done(&quests, &|kind| SUPPORTED_QUEST_TASKS.contains(&kind)),
        ),
    ];
    let mut out = String::from(
        "### Gameplay systems\n\nCoverage weighted by how often the historical datasheets author each kind: a common abnormality effect or quest task counts more than a rare one. **Kinds** counts distinct types the server runs; **Authored** counts the rule rows they cover (`assets/game/coverage`, regenerated by `tera-codegen datasheets`). Typed effect tables and the per-class skill checklist live in the [combat registry](docs/COMBAT_REGISTRY.md).\n\n| System | Kinds | Authored | Coverage |\n| :--- | ---: | ---: | :--- |\n",
    );
    for (name, unit, (kinds, all_kinds, weight, total)) in areas {
        let share = ratio(weight, total);
        let _ = writeln!(
            out,
            "| {name} | {kinds}/{all_kinds} | {weight}/{total} {unit} | {} {}% |",
            bar(share),
            percent(share)
        );
    }
    out.push('\n');
    Ok(out)
}

fn combat_registry(root: &Path, gameplay: &str) -> io::Result<String> {
    use tera_assets::effects::{
        ABNORMALITY_EFFECT_TYPES_TOTAL, AbnormalityEffectType, PASSIVITY_EFFECT_TYPES_TOTAL,
        PassivityEffectType,
    };
    let mut out = String::from(
        "# Combat Effects & Class Skill Registry\n\n_Generated by `cargo run -p tera-codegen -- progress`; do not edit by hand._\n\n",
    );
    out.push_str(&gameplay.replace("](docs/COMBAT_REGISTRY.md)", "](#abnormality-effect-types)"));

    let ab_done = AbnormalityEffectType::ALL
        .iter()
        .filter(|effect| effect.implemented())
        .count();
    let _ = writeln!(
        out,
        "## Abnormality effect types\n\nImplemented: **{ab_done}** / {ABNORMALITY_EFFECT_TYPES_TOTAL} total authored types ({} catalogued in `AbnormalityEffectType`).\n\n| ID | Variant | Status |\n| ---: | :--- | :--- |",
        AbnormalityEffectType::ALL.len()
    );
    for effect in AbnormalityEffectType::ALL {
        let status = if effect.implemented() {
            "Implemented"
        } else {
            "Missing"
        };
        let _ = writeln!(
            out,
            "| `{}` | `{}` | {status} |",
            effect.id(),
            effect.name()
        );
    }

    let pa_done = PassivityEffectType::ALL
        .iter()
        .filter(|effect| effect.implemented())
        .count();
    let _ = writeln!(
        out,
        "\n## Passivity effect types\n\nImplemented: **{pa_done}** / {PASSIVITY_EFFECT_TYPES_TOTAL} total authored types ({} catalogued in `PassivityEffectType`).\n\n| ID | Variant | Status |\n| ---: | :--- | :--- |",
        PassivityEffectType::ALL.len()
    );
    for effect in PassivityEffectType::ALL {
        let status = if effect.implemented() {
            "Implemented"
        } else {
            "Missing"
        };
        let _ = writeln!(
            out,
            "| `{}` | `{}` | {status} |",
            effect.id(),
            effect.name()
        );
    }

    let catalog_path = root
        .join("assets/game")
        .join(tera_assets::tables::CLASS_SKILLS_CATALOG.path);
    if let Ok(text) = fs::read_to_string(&catalog_path) {
        type ClassSkillEntry = (u64, bool, i32);
        let mut by_class: BTreeMap<(i32, String), Vec<ClassSkillEntry>> = BTreeMap::new();
        for line in text.lines().skip(1) {
            let parts: Vec<&str> = line.trim().split('\t').collect();
            if parts.len() < 5 {
                continue;
            }
            let (Ok(cid), Ok(sid), Ok(lvl)) = (
                parts[0].parse::<i32>(),
                parts[2].parse::<u64>(),
                parts[4].parse::<i32>(),
            ) else {
                continue;
            };
            by_class
                .entry((cid, parts[1].to_owned()))
                .or_default()
                .push((sid, parts[3] == "1", lvl));
        }
        out.push_str("\n## Class skills & passives checklist\n\nBase skill & passive IDs per class from `assets/game/combat/classes/skills.tsv` for systematic combat verification.\n\n| Class | Active skills | Passive skills | Total |\n| :--- | ---: | ---: | ---: |\n");
        let (mut total_active, mut total_passive) = (0usize, 0usize);
        for ((_, name), entries) in &by_class {
            let active = entries.iter().filter(|e| e.1).count();
            let passive = entries.len() - active;
            total_active += active;
            total_passive += passive;
            let _ = writeln!(out, "| {name} | {active} | {passive} | {} |", entries.len());
        }
        let _ = writeln!(
            out,
            "| **Total** | {total_active} | {total_passive} | {} |",
            total_active + total_passive
        );
        for ((_, name), entries) in &by_class {
            let active: Vec<String> = entries
                .iter()
                .filter(|e| e.1)
                .map(|(id, _, lvl)| format!("`{id}` (Lv.{lvl})"))
                .collect();
            let passive: Vec<String> = entries
                .iter()
                .filter(|e| !e.1)
                .map(|(id, _, lvl)| format!("`{id}` (Lv.{lvl})"))
                .collect();
            let _ = writeln!(
                out,
                "\n<details><summary>{name} ({} active, {} passive)</summary>\n\n**Active:** {}\n\n**Passive:** {}\n\n</details>",
                active.len(),
                passive.len(),
                active.join(", "),
                if passive.is_empty() {
                    "—".to_owned()
                } else {
                    passive.join(", ")
                }
            );
        }
    }
    Ok(out)
}

fn registry(rows: &[Row], summary: &str) -> String {
    let mut out = String::from("# GF 115.02 Opcode Registry\n\n");
    out.push_str(
        &summary
            .replace("](docs/STATUS.md)", "](STATUS.md)")
            .replace("](ROADMAP.md)", "](../ROADMAP.md)")
            .replace("](docs/OPCODE_REGISTRY.md)", "](#opcodes-by-system)")
            .replace("](docs/COMBAT_REGISTRY.md)", "](COMBAT_REGISTRY.md)"),
    );
    out.push_str(
        "## Unknown fields\n\n| Packet | System | Unknown fields |\n| :--- | :--- | :--- |\n",
    );
    let mut sorted: Vec<&Row> = rows.iter().collect();
    sorted
        .sort_by(|a, b| (a.opcode.system, &a.opcode.name).cmp(&(b.opcode.system, &b.opcode.name)));
    for row in sorted.iter().filter(|row| row.implemented) {
        if let Some(fields) = &row.fields
            && !fields.unknown.is_empty()
        {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} |",
                row.opcode.name,
                row.opcode.system,
                fields
                    .unknown
                    .iter()
                    .map(|field| format!("`{field}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    out.push_str("\n## Opcodes by system\n\nStatus is **Implemented** for a registered request route or a constructed reply. Fields shows recovered/total fields from the shared schema, or `—` without one.\n");
    let mut current = "";
    for row in sorted {
        if row.opcode.system != current {
            current = row.opcode.system;
            let _ = writeln!(
                out,
                "\n### {current}\n\n| Opcode | Name | Direction | Status | Fields |\n| ---: | :--- | :--- | :--- | ---: |"
            );
        }
        let status = if let Some(route) = row.route {
            match route {
                Route::Ignored => "Ignored",
                Route::Empty => "Empty reply",
                Route::Partial => "Partial",
                Route::Routed => "Routed",
            }
        } else if current == systems::OUT_OF_SCOPE {
            "Out of scope"
        } else if row.implemented {
            "Implemented"
        } else {
            "Missing"
        };
        let fields = row
            .fields
            .as_ref()
            .map_or_else(|| "—".to_owned(), |f| format!("{}/{}", f.known, f.total));
        let _ = writeln!(
            out,
            "| `{}` | `{}` | {} | {status} | {fields} |",
            row.opcode.id,
            row.opcode.name,
            if row.opcode.request { "C2S" } else { "S2C" },
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Route, inline_test_module, rust_routes};

    #[test]
    fn coverage_distinguishes_empty_ignored_and_shared_routes() {
        let routes = rust_routes(
            "C_A => P => Ignore,
            C_B => P => Services, // coverage: empty
            C_C => P => System, // coverage: partial
            C_D => P => Inventory,
            C_D => P => Ignore,",
        )
        .unwrap();
        assert_eq!(routes.len(), 4);
        assert_eq!(routes["C_D"], Route::Routed);
        assert_eq!(routes["C_C"], Route::Partial);
        assert_eq!(routes.values().filter(|r| r.counted()).count(), 2);
        assert!(rust_routes("C_A => P => System, // coverage: typo").is_err());
    }

    #[test]
    fn test_module_declarations_keep_the_file_in_scope() {
        let source =
            "#[cfg(test)]\nmod tests;\nfn f() { S_A {}; }\n#[cfg(test)]\r\nmod inline {\n}\n";
        assert_eq!(
            inline_test_module(source),
            source.find("#[cfg(test)]\r\nmod inline")
        );
        assert_eq!(inline_test_module("#[cfg(test)]\nuse x;\n"), None);
    }
}
