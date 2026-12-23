// SPDX-License-Identifier: AGPL-3.0-only
//! Telling a database file that this version cannot use from one it can. Files of the releases are
//! brought up to date (`upgrade`); one of a version between them may have to be reset, and the
//! error says so.

use rusqlite::{Connection, Result};
use std::{
    fmt,
    path::{Path, PathBuf},
};

pub(crate) const SCHEMA: &str = include_str!("../schema.sql");

/// Why a database file cannot be used.
#[derive(Debug)]
pub enum OpenError {
    /// A table lacks columns this version needs. The file is as it was.
    Outdated {
        path: PathBuf,
        table: String,
        columns: Vec<String>,
    },
    Sqlite(rusqlite::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outdated {
                path,
                table,
                columns,
            } => write!(
                f,
                "The database {} was made by an older version of the server and cannot be used: \
                 its table {table} lacks {}. Move the file away or delete it, together with the \
                 files of the same name ending in -wal and -shm, and start the server again. It \
                 then makes a new database; the characters in the old one are not carried over.",
                path.display(),
                columns.join(", ")
            ),
            Self::Sqlite(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<rusqlite::Error> for OpenError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

/// Fails when a table that `db` already has lacks a column of the current schema and cannot be
/// brought up to date. Only reads.
pub(crate) fn check(db: &Connection, path: &Path) -> Result<(), OpenError> {
    let current = Connection::open_in_memory()?;
    current.execute_batch(SCHEMA)?;
    let tables: Vec<String> = current
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_>>()?;
    for table in tables {
        let present = columns(db, &table)?;
        let mut missing = columns(&current, &table)?;
        missing.retain(|column| !present.contains(column));
        if !present.is_empty() && !missing.is_empty() && !crate::upgrade::is_former(db, &table)? {
            return Err(OpenError::Outdated {
                path: path.to_owned(),
                table,
                columns: missing,
            });
        }
    }
    Ok(())
}

fn columns(db: &Connection, table: &str) -> Result<Vec<String>> {
    db.prepare_cached("SELECT name FROM pragma_table_info(?1)")?
        .query_map([table], |row| row.get(0))?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn an_older_database_is_named_and_left_alone() {
        let path = std::env::temp_dir().join(format!("tera-outdated-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE character_coins (character_id INTEGER PRIMARY KEY, amount INTEGER);",
        )
        .unwrap();
        drop(old);
        let before = std::fs::read(&path).unwrap();
        let Err(error) = Store::open(&path) else {
            panic!("an outdated database was opened");
        };
        let text = error.to_string();
        assert!(text.contains(&path.display().to_string()), "{text}");
        let missing = "character_coins lacks coins, since, most";
        assert!(text.contains(missing), "{text}");
        assert!(!text.contains("CREATE"), "{text}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_file(&path).unwrap();

        // A current one opens again and again.
        drop(Store::open(&path).unwrap());
        drop(Store::open(&path).unwrap());
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{end}", path.display()));
        }
    }
}
