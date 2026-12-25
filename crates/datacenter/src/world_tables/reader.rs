// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn parse_table(name: &str, text: &str) -> io::Result<Vec<Row>> {
    let mut lines = text.lines();
    let header: Vec<_> = lines.next().unwrap_or_default().split('\t').collect();
    if text == "\n" || text == "\r\n" {
        return Ok(Vec::new());
    }
    let mut seen = BTreeSet::new();
    for (i, column) in header.iter().enumerate() {
        if column.trim().is_empty() || !seen.insert(column) {
            return Err(invalid(format!(
                "{name}:1:{}: empty or duplicate column {column:?}",
                i + 1
            )));
        }
    }
    lines
        .enumerate()
        .filter(|(_, line)| !line.is_empty())
        .map(|(index, line)| {
            let cells: Vec<&str> = line.split('\t').collect();
            if cells.len() != header.len() {
                return Err(invalid(format!(
                    "{name}:{}: {} cells for {} columns",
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
                    .map_err(|error| invalid(format!("{name}:{}:{column}: {error}", index + 2)))?;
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
    decode(source, table, &text)
}

fn decode(source: Source, table: &str, text: &str) -> io::Result<Vec<Row>> {
    let rows = parse_table(layout::path(table)?, text)?;
    let lists: BTreeSet<String> = rows
        .iter()
        .flat_map(|row| row.keys())
        .filter_map(|column| column.strip_suffix(COUNT).map(str::to_owned))
        .collect();
    let mut children: HashMap<String, HashMap<usize, Vec<Row>>> = HashMap::new();
    for path in &lists {
        let name = child_name(table, path);
        let mut grouped: HashMap<usize, Vec<Row>> = HashMap::new();
        let file = layout::path(&name)?;
        for (index, mut child) in load(source, &name)?.into_iter().enumerate() {
            let parent = child
                .remove(PARENT)
                .and_then(|parent| parent.as_u64())
                .and_then(|parent| usize::try_from(parent).ok())
                .filter(|&id| {
                    id > 0
                        && rows
                            .get(id - 1)
                            .is_some_and(|row| row.contains_key(&format!("{path}{COUNT}")))
                })
                .ok_or_else(|| {
                    invalid(format!(
                        "{file}:{}:{PARENT}: missing or invalid parent",
                        index + 2
                    ))
                })?;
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
                            "{}:{}: {path} expects {value} child rows, found {}",
                            layout::path(table)?,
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

/// Rebuilds one section of the document, or `None` where it has no table.
fn read_section(source: Source, section: &str, profiled: bool) -> io::Result<Option<Items>> {
    let Some(text) = source(section)? else {
        return Ok(None);
    };
    let rows = decode(source, section, &text)?;
    Ok(Some(if profiled {
        let profiles = load(source, &format!("{section}_profiles"))?;
        profiles::expand(section, rows, profiles)?
    } else {
        Items(Box::new(rows.into_iter().map(Value::Object)))
    }))
}

/// Rebuilds the world-content document from tables that `source` returns by name.
pub fn read(source: impl Fn(&str) -> io::Result<Option<String>>) -> io::Result<Value> {
    let mut document = Row::new();
    for &(section, profiled) in SECTIONS {
        if let Some(items) = read_section(&source, section, profiled)? {
            document.insert(section.to_owned(), items.0.collect());
        }
    }
    Ok(Value::Object(document))
}

/// Reads the tables from a directory.
pub fn read_dir(directory: &Path) -> io::Result<Value> {
    let files: BTreeMap<_, _> = layout::discover(directory)?.into_iter().collect();
    read_checked(files.keys().copied(), |id| {
        files.get(id).map(fs::read_to_string).transpose()
    })
}

// Every discovered child table must be reached through its parent's list column.
fn read_checked<'a>(
    ids: impl Iterator<Item = &'a str>,
    source: impl Fn(&str) -> io::Result<Option<String>>,
) -> io::Result<Value> {
    let unused = std::cell::RefCell::new(ids.collect::<BTreeSet<_>>());
    let document = read(|name| {
        unused.borrow_mut().remove(name);
        source(name)
    })?;
    if let Some(id) = unused.into_inner().first() {
        return Err(invalid(format!("unreferenced table {}", layout::path(id)?)));
    }
    Ok(document)
}

fn embedded_table(name: &str) -> io::Result<Option<String>> {
    let table = EMBEDDED.iter().find(|(table, _)| *table == name);
    Ok(table.map(|(_, text)| (*text).to_owned()))
}

/// The tables tracked in `assets/world`, compiled into the binary.
pub fn embedded() -> io::Result<Value> {
    read_checked(EMBEDDED.iter().map(|(name, _)| *name), embedded_table)
}

/// The sections of [`embedded`], each read when it is asked for: the whole document takes
/// several hundred megabytes.
pub(crate) fn embedded_sections() -> impl Iterator<Item = io::Result<(&'static str, Items)>> {
    SECTIONS.iter().filter_map(|&(section, profiled)| {
        let items = read_section(&embedded_table, section, profiled).transpose()?;
        Some(items.map(|items| (section, items)))
    })
}
