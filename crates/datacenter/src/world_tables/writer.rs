// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Tables being written: rows in order, keyed by table name.
#[derive(Default)]
struct Writer {
    tables: BTreeMap<String, Vec<Row>>,
}

impl Writer {
    /// Adds `objects` to `table`, splitting lists of objects into child tables.
    fn add(&mut self, table: &str, objects: Vec<Row>) {
        let start = self.tables.get(table).map_or(0, Vec::len);
        let mut children: BTreeMap<String, Vec<Row>> = BTreeMap::new();
        let mut flat_rows = Vec::with_capacity(objects.len());
        for (index, object) in objects.into_iter().enumerate() {
            let mut flat = Row::new();
            spread(&mut flat, &mut children, "", object, start + index + 1);
            flat_rows.push(flat);
        }
        self.tables
            .entry(table.to_owned())
            .or_default()
            .extend(flat_rows);
        for (path, rows) in children {
            self.add(&child_name(table, &path), rows);
        }
    }
}

fn spread(
    flat: &mut Row,
    children: &mut BTreeMap<String, Vec<Row>>,
    prefix: &str,
    object: Row,
    row_number: usize,
) {
    for (key, value) in object {
        let path = format!("{prefix}{key}");
        match value {
            Value::Object(inner) if !inner.is_empty() => {
                spread(flat, children, &format!("{path}."), inner, row_number);
            }
            Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_object) => {
                flat.insert(format!("{path}{COUNT}"), Value::from(items.len()));
                let rows = children.entry(path).or_default();
                for item in items {
                    if let Value::Object(mut child) = item {
                        child.insert(PARENT.to_owned(), Value::from(row_number));
                        rows.push(child);
                    }
                }
            }
            other => {
                flat.insert(path, other);
            }
        }
    }
}

fn table_text(rows: &[Row]) -> io::Result<String> {
    let columns: BTreeSet<&str> = rows
        .iter()
        .flat_map(|row| row.keys().map(String::as_str))
        .collect();
    let columns: Vec<&str> = columns.into_iter().collect();
    let mut text = columns.join("\t");
    text.push('\n');
    for row in rows {
        let cells = columns
            .iter()
            .map(|column| {
                row.get(*column)
                    .map_or(Ok(String::new()), serde_json::to_string)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let line = cells.join("\t");
        if line.contains('\n') {
            return Err(invalid("a world-content value contains a line break"));
        }
        text.push_str(&line);
        text.push('\n');
    }
    Ok(text)
}

fn entries(document: &Value, section: &str) -> io::Result<Vec<Row>> {
    match document.get(section) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_object()
                    .cloned()
                    .ok_or_else(|| invalid(format!("{section} holds a non-object entry")))
            })
            .collect(),
        Some(_) => Err(invalid(format!("{section} is not an array"))),
    }
}

/// Writes `document` as tables into `directory`, replacing its existing tables, and returns
/// `(table, rows)` for each file.
pub fn write(document: &Value, directory: &Path) -> io::Result<Vec<(String, usize)>> {
    let known: BTreeSet<&str> = SECTIONS.iter().map(|(name, _)| *name).collect();
    if let Some(object) = document.as_object()
        && let Some(unknown) = object.keys().find(|key| !known.contains(key.as_str()))
    {
        return Err(invalid(format!(
            "unknown world-content section `{unknown}`"
        )));
    }
    let mut writer = Writer::default();
    for &(section, profiled) in SECTIONS {
        let rows = entries(document, section)?;
        if !profiled {
            writer.tables.entry(section.to_owned()).or_default();
            writer.add(section, rows);
            continue;
        }
        let (mapping, profiles) = profiles::split(rows)?;
        let profile_table = format!("{section}_profiles");
        writer.tables.entry(profile_table.clone()).or_default();
        writer.add(&profile_table, profiles);
        writer.tables.entry(section.to_owned()).or_default();
        writer.add(section, mapping);
    }
    fs::create_dir_all(directory)?;
    for (_, path) in layout::discover(directory)? {
        fs::remove_file(path)?;
    }
    let mut written = Vec::new();
    for (name, rows) in &writer.tables {
        let path = directory.join(layout::path(name)?);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, table_text(rows)?)?;
        written.push((name.clone(), rows.len()));
    }
    Ok(written)
}
