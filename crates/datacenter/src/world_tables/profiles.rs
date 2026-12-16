// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
pub(super) fn split(rows: Vec<Row>) -> io::Result<(Vec<Row>, Vec<Row>)> {
    let mut profiles: Vec<Row> = Vec::new();
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut mapping = Vec::with_capacity(rows.len());
    for row in rows {
        let (mut key, body): (Row, Row) = row
            .into_iter()
            .partition(|(field, _)| ROW_KEYS.contains(&field.as_str()));
        let id = match ids.entry(serde_json::to_string(&body)?) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                profiles.push(body);
                *entry.insert(profiles.len())
            }
        };
        key.insert(PROFILE.to_owned(), Value::from(id));
        mapping.push(key);
    }
    let profiles = profiles
        .into_iter()
        .enumerate()
        .map(|(index, mut body)| {
            body.insert(PROFILE.to_owned(), Value::from(index + 1));
            body
        })
        .collect();
    Ok((mapping, profiles))
}
pub(super) fn expand(section: &str, rows: Vec<Row>, profiles: Vec<Row>) -> io::Result<Vec<Value>> {
    let mut bodies = HashMap::new();
    let file = layout::path(&format!("{section}_profiles"))?;
    for (index, mut body) in profiles.into_iter().enumerate() {
        let id = body
            .remove(PROFILE)
            .and_then(|v| v.as_u64())
            .filter(|id| *id != 0)
            .ok_or_else(|| invalid(format!("{file}:{}:{PROFILE}: invalid ID", index + 2)))?;
        if bodies.insert(id, body).is_some() {
            return Err(invalid(format!(
                "{file}:{}:{PROFILE}: duplicate ID {id}",
                index + 2
            )));
        }
    }
    let file = layout::path(section)?;
    rows.into_iter()
        .enumerate()
        .map(|(index, mut row)| {
            let body = row
                .remove(PROFILE)
                .and_then(|id| id.as_u64())
                .and_then(|id| bodies.get(&id))
                .ok_or_else(|| {
                    invalid(format!("{file}:{}:{PROFILE}: unknown profile", index + 2))
                })?;
            row.extend(body.clone());
            Ok(Value::Object(row))
        })
        .collect::<io::Result<_>>()
}
