// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn parse_table(name: &str, text: &str) -> io::Result<Vec<Row>> {
    let mut lines = text.lines();
    let header: Vec<&str> = lines
        .next()
        .unwrap_or_default()
        .split('\t')
        .filter(|column| !column.is_empty())
        .collect();
    lines
        .enumerate()
        .filter(|(_, line)| !line.is_empty())
        .map(|(index, line)| {
            let cells: Vec<&str> = line.split('\t').collect();
            if cells.len() != header.len() {
                return Err(invalid(format!(
                    "{name}.tsv:{}: {} cells for {} columns",
                    index + 2,
                    cells.len(),
                    header.len()
                )));
            }
            let mut row = Row::new();
            for (column, cell) in header.iter().zip(cells) {
                if cell.is_empty() {
                    continue;
                }
                let value = serde_json::from_str(cell)
                    .map_err(|error| invalid(format!("{name}.tsv:{}: {error}", index + 2)))?;
                row.insert((*column).to_owned(), value);
            }
            Ok(row)
        })
        .collect()
}

/// Inserts `value` at the dotted `path` of `object`.
fn insert_path(object: &mut Row, path: &str, value: Value) {
    match path.split_once('.') {
        None => {
            object.insert(path.to_owned(), value);
        }
        Some((key, rest)) => {
            let entry = object
                .entry(key.to_owned())
                .or_insert_with(|| Value::Object(Row::new()));
            if let Value::Object(inner) = entry {
                insert_path(inner, rest, value);
            }
        }
    }
}

/// Reads `table` and its child tables back into objects.
fn load(source: Source, table: &str) -> io::Result<Vec<Row>> {
    let Some(text) = source(table)? else {
        return Ok(Vec::new());
    };
    let rows = parse_table(table, &text)?;
    let lists: BTreeSet<String> = rows
        .iter()
        .flat_map(|row| row.keys())
        .filter_map(|column| column.strip_suffix(COUNT).map(str::to_owned))
        .collect();
    let mut children: HashMap<String, HashMap<usize, Vec<Row>>> = HashMap::new();
    for path in &lists {
        let name = child_name(table, path);
        let mut grouped: HashMap<usize, Vec<Row>> = HashMap::new();
        for mut child in load(source, &name)? {
            let parent = child
                .remove(PARENT)
                .and_then(|parent| parent.as_u64())
                .and_then(|parent| usize::try_from(parent).ok())
                .ok_or_else(|| invalid(format!("{name}.tsv: row without {PARENT}")))?;
            grouped.entry(parent).or_default().push(child);
        }
        children.insert(path.clone(), grouped);
    }
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            let mut object = Row::new();
            for (column, value) in row {
                if let Some(path) = column.strip_suffix(COUNT) {
                    let items = children
                        .get_mut(path)
                        .and_then(|grouped| grouped.remove(&(index + 1)))
                        .unwrap_or_default();
                    if Some(items.len() as u64) != value.as_u64() {
                        return Err(invalid(format!(
                            "{table}.tsv:{}: {path} expects {value} child rows, found {}",
                            index + 2,
                            items.len()
                        )));
                    }
                    let items = items.into_iter().map(Value::Object).collect();
                    insert_path(&mut object, path, Value::Array(items));
                } else {
                    insert_path(&mut object, &column, value);
                }
            }
            Ok(object)
        })
        .collect()
}

/// Rebuilds the world-content document from tables that `source` returns by name.
pub fn read(source: impl Fn(&str) -> io::Result<Option<String>>) -> io::Result<Value> {
    let source: Source = &source;
    let mut document = Row::new();
    for &(section, profiled) in SECTIONS {
        if source(section)?.is_none() {
            continue;
        }
        let rows = load(source, section)?;
        let items: Vec<Value> = if profiled {
            let profiles = load(source, &format!("{section}_profiles"))?;
            profiles::expand(section, rows, profiles)?
        } else {
            rows.into_iter().map(Value::Object).collect()
        };
        document.insert(section.to_owned(), Value::Array(items));
    }
    Ok(Value::Object(document))
}

/// Reads the tables from a directory.
pub fn read_dir(directory: &Path) -> io::Result<Value> {
    read(
        |name| match fs::read_to_string(directory.join(layout::path(name)?)) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        },
    )
}

/// The tables tracked in `assets/world`, compiled into the binary.
pub fn embedded() -> io::Result<Value> {
    read(|name| {
        Ok(EMBEDDED
            .iter()
            .find(|(table, _)| *table == name)
            .map(|(_, text)| (*text).to_owned()))
    })
}

/// Curated inputs for regeneration only. The server uses the complete world tables.
pub(crate) fn corrections() -> io::Result<Value> {
    const TABLES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/world_corrections.rs"));
    read(|name| {
        Ok(TABLES
            .iter()
            .find(|(table, _)| *table == name)
            .map(|(_, text)| (*text).to_owned()))
    })
}
