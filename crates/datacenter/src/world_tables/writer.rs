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
    let mut expected = document
        .as_object()
        .cloned()
        .ok_or_else(|| invalid("world must be an object"))?;
    for &(id, _) in SECTIONS {
        expected
            .entry(id)
            .or_insert_with(|| Value::Array(Vec::new()));
    }
    fs::create_dir_all(directory)?;
    let previous = layout::discover(directory)?;
    let stage = tempfile::tempdir_in(directory)?;
    let mut written = Vec::new();
    for (name, rows) in &writer.tables {
        let path = stage.path().join(layout::path(name)?);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, table_text(rows)?)?;
        written.push((name.clone(), rows.len()));
    }
    if read_dir(stage.path())? != Value::Object(expected) {
        return Err(invalid("staged world tables differ from input"));
    }
    let mut updates = Vec::new();
    for name in writer.tables.keys() {
        let relative = layout::path(name)?;
        let target = directory.join(relative);
        let new = stage.path().join(relative);
        if target.try_exists()?
            && fs::read_to_string(&target)?.replace("\r\n", "\n") == fs::read_to_string(&new)?
        {
            continue;
        }
        fs::create_dir_all(target.parent().unwrap())?;
        updates.push((target, Some(new)));
    }
    for (id, path) in previous {
        if !writer.tables.contains_key(id) {
            updates.push((path, None));
        }
    }
    publish(directory, updates)?;
    Ok(written)
}

use std::path::PathBuf;

// Keep the old files until every replacement and stale-table removal succeeds.
fn publish(directory: &Path, updates: Vec<(PathBuf, Option<PathBuf>)>) -> io::Result<()> {
    let backup = tempfile::tempdir_in(directory)?;
    let mut undo = Vec::new();
    let result =
        updates
            .into_iter()
            .enumerate()
            .try_for_each(|(index, (target, new))| -> io::Result<()> {
                let old = if target.try_exists()? {
                    let path = backup.path().join(index.to_string());
                    fs::rename(&target, &path)?;
                    Some(path)
                } else {
                    None
                };
                undo.push((target.clone(), old));
                if let Some(new) = new {
                    fs::rename(new, target)?;
                }
                Ok(())
            });
    if let Err(error) = result {
        for (target, old) in undo.into_iter().rev() {
            let restore = match old {
                Some(path) => fs::rename(path, &target),
                None => match fs::remove_file(&target) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                    result => result,
                },
            };
            if let Err(e) = restore {
                return Err(io::Error::other(format!(
                    "{error}, restoring {} failed ({e}), backups in {}",
                    target.display(),
                    backup.keep().display()
                )));
            }
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_replacement_restores_previous_tables() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let new = dir.path().join("new");
        fs::write(&a, "first").unwrap();
        fs::write(&b, "second").unwrap();
        fs::write(&new, "changed").unwrap();
        assert!(
            publish(
                dir.path(),
                vec![(a.clone(), Some(new.clone())), (b.clone(), Some(new))]
            )
            .is_err()
        );
        assert_eq!(fs::read_to_string(a).unwrap(), "first");
        assert_eq!(fs::read_to_string(b).unwrap(), "second");
    }
}
