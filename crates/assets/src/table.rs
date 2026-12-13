// SPDX-License-Identifier: AGPL-3.0-only

use crate::tables;
/// Rows of a TSV table without its header, split into trimmed cells.
pub(crate) fn rows(table: tables::Table) -> impl Iterator<Item = Row> {
    let tables::Table { path: name, text } = table;
    emu_assets::rows(name, text)
        .unwrap_or_else(|e| panic!("{e}"))
        .map(move |row| {
            let (line, cells) = row.unwrap_or_else(|e| panic!("{e}"));
            Row { name, line, cells }
        })
}

pub(crate) struct Row {
    pub(crate) name: &'static str,
    pub(crate) line: usize,
    cells: Vec<&'static str>,
}

impl Row {
    pub(crate) fn get<T: std::str::FromStr>(&self, column: usize) -> T {
        self.cells
            .get(column)
            .and_then(|cell| cell.parse().ok())
            .unwrap_or_else(|| panic!("{}:{}: invalid column {column}", self.name, self.line))
    }

    pub(crate) fn text(&self, column: usize) -> &'static str {
        self.cells
            .get(column)
            .copied()
            .unwrap_or_else(|| panic!("{}:{}: missing column {column}", self.name, self.line))
    }
}
