// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// GM command coverage against the historical server's console, by category.
pub(super) fn gm_summary() -> String {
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
