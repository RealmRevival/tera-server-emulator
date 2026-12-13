// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn load_opcodes(path: &Path) -> io::Result<Vec<Opcode>> {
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
pub(super) enum Route {
    Ignored,
    Empty,
    Partial,
    Routed,
}

impl Route {
    pub(super) fn counted(self) -> bool {
        matches!(self, Self::Routed | Self::Partial)
    }
}

pub(super) fn rust_routes(source: &str) -> io::Result<BTreeMap<String, Route>> {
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
pub(super) fn rust_replies(directory: &Path, replies: &mut BTreeSet<String>) -> io::Result<()> {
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
