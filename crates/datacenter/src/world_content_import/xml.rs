// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Trimmed, non-empty text of the first `name` element under `parent`.
pub(super) fn descendant_text<'a>(parent: Option<Node<'a, '_>>, name: &str) -> Option<&'a str> {
    parent?
        .descendants()
        .find(|child| child.has_tag_name(name))?
        .text()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

pub(super) fn files(directory: &Path, prefix: &str) -> io::Result<Vec<(i32, PathBuf)>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let Some(zone) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(prefix))
            .and_then(|name| name.strip_suffix(".xml"))
            .and_then(|id| id.parse().ok())
        else {
            continue;
        };
        paths.push((zone, path));
    }
    paths.sort_by(|(_, a), (_, b)| a.cmp(b));
    Ok(paths)
}

pub(super) fn xml_text(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    let text = if let Some(data) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]))
    {
        if !data.len().is_multiple_of(2) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Incomplete UTF-16 in {}", path.display()),
            ));
        }
        let decode = if bytes[0] == 0xff {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let units: Vec<_> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| decode(pair))
            .collect();
        String::from_utf16(&units).map_err(io::Error::other)?
    } else {
        let data = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        String::from_utf8(data.to_vec()).map_err(io::Error::other)?
    };
    Ok(text)
}

pub(super) fn xml<'a>(text: &'a str, path: &Path) -> io::Result<Document<'a>> {
    Document::parse(text).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })
}

pub(super) fn children<'a, 'input>(
    node: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(move |child| child.has_tag_name(name))
}

pub(super) fn integer(row: Node, name: &str) -> i32 {
    row.attribute(name)
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

pub(super) fn number(text: Option<&str>) -> Option<f32> {
    text?.trim().parse::<f32>().ok().filter(|n| n.is_finite())
}
