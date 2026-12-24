// SPDX-License-Identifier: AGPL-3.0-only
//! What players write for others to read: names, single lines, and lists that carry such texts.

use std::io;

use unicode_script::{Script, UnicodeScript};

/// Letters and marks that show nothing (Default_Ignorable_Code_Point), or turn the direction of
/// what follows.
pub(crate) fn is_invisible(letter: char) -> bool {
    matches!(
        letter,
        '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFFB}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// Whether `name` is made of letters and digits that can be seen, of one script. The East Asian
/// scripts are written together and count as one.
pub(crate) fn is_plain_name(name: &str) -> bool {
    let mut scripts = name.chars().filter_map(|letter| match letter.script() {
        Script::Common | Script::Inherited => None,
        Script::Hiragana | Script::Katakana | Script::Hangul | Script::Bopomofo => {
            Some(Script::Han)
        }
        script => Some(script),
    });
    let first = scripts.next();
    let seen = |letter: char| letter.is_alphanumeric() && !is_invisible(letter);
    name.chars().all(seen) && scripts.all(|script| Some(script) == first)
}

/// `text` as one line that clients cannot take for markup, for a line break or for text that runs
/// the other way.
pub(crate) fn plain_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    let mut letters = text
        .chars()
        .filter(|&letter| !is_invisible(letter) && !"<>".contains(letter))
        .peekable();
    while let Some(letter) = letters.next() {
        // `&lt;` and its like would become markup in the client.
        let entity = |next: &char| next.is_ascii_alphanumeric() || "#&".contains(*next);
        if letter == '&' && letters.peek().is_some_and(entity) {
            continue;
        }
        let breaks = letter.is_control() || matches!(letter, '\u{2028}' | '\u{2029}');
        line.push(if breaks { ' ' } else { letter });
    }
    line.trim().to_owned()
}

/// The first `most` UTF-16 units of `text`. Packets count so, and an emoji takes two.
pub(crate) fn shortened(text: &str, most: usize) -> String {
    let mut left = most;
    let fits = |letter: &char| {
        let units = letter.len_utf16();
        let fits = units <= left;
        left = left.saturating_sub(units);
        fits
    };
    text.trim().chars().take_while(fits).collect()
}

/// A list as a packet, which holds 65,535 bytes. One that is too long loses the rest of its texts
/// (`cut`) and then its last rows: a database may hold more than anybody can write today, and no
/// list may keep a player out of the world.
pub(crate) fn fitted<T: Clone>(
    mut rows: Vec<T>,
    cut: impl FnMut(&mut T),
    encode: impl Fn(Vec<T>) -> io::Result<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    if let Ok(frame) = encode(rows.clone()) {
        return Ok(frame);
    }
    rows.iter_mut().for_each(cut);
    loop {
        match encode(rows.clone()) {
            Err(_) if !rows.is_empty() => rows.truncate(rows.len() * 3 / 4),
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An unknown name ends the session of whoever should read it.
    #[test]
    fn the_client_knows_every_message_the_server_names() {
        fn search(folder: &std::path::Path, unknown: &mut Vec<String>) -> usize {
            let mut found = 0;
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    found += search(&path, unknown);
                } else if path.extension().is_some_and(|kind| kind == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let names = text.split('"').filter(|part| {
                        let letter =
                            |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
                        part.len() > 4 && part.starts_with("SMT_") && part.chars().all(letter)
                    });
                    for name in names {
                        found += 1;
                        if tera_protocol::sysmsg::id(name).is_none() {
                            unknown.push(format!("{}: {name}", path.display()));
                        }
                    }
                }
            }
            found
        }
        let mut unknown = Vec::new();
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert!(search(&source, &mut unknown) > 300);
        assert!(unknown.is_empty(), "{unknown:#?}");
    }

    /// Players read the client's own messages, in the language of their client. A line that the
    /// server writes itself is English for everybody: only the credit line, what a GM or the
    /// operator writes, and the answers to GM commands are.
    #[test]
    fn nobody_but_a_gm_reads_lines_the_server_has_written() {
        fn search(folder: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    search(&path, found);
                } else if path.extension().is_some_and(|kind| kind == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let calls = text.matches("system_chat(").count()
                        + text.matches("system_chat_frame(").count();
                    let name = path.to_string_lossy().replace('\\', "/");
                    let name = name.split("/src/").last().unwrap().to_owned();
                    if calls > 0 && !name.ends_with("handlers/text.rs") {
                        found.push(format!("{name} {calls}"));
                    }
                }
            }
        }
        let mut found = Vec::new();
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        search(&source, &mut found);
        found.sort();
        assert_eq!(
            found,
            [
                "frontend/http/gm.rs 1",
                "frontend/http/shop.rs 1",
                "frontend/session/dispatch.rs 1",
                "frontend/session/routes/mod.rs 1",
                "frontend/session/routes/system.rs 1",
                // The client has no text for whoever has to reset a dungeon first.
                "handlers/ace.rs 1",
                "handlers/gm/world.rs 1",
                // Where both are written.
                "handlers/social.rs 3",
            ],
            "write new lines with `system_message`"
        );
    }

    #[test]
    fn names_can_be_seen_and_mix_no_scripts() {
        for good in ["Luna", "Mr2", "Ñandú", "すずめ", "鈴木さん", "김철수"] {
            assert!(is_plain_name(good), "{good}");
        }
        for bad in [
            "Two words",
            "a&b",
            "<b>",
            "Lunа",
            "\u{3164}\u{3164}",
            "\u{115F}\u{115F}",
            "\u{FFA0}a",
            "Lu\u{200B}na",
            "Lu\u{202E}na",
        ] {
            assert!(!is_plain_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_line_stays_one_line_without_markup() {
        for (written, read) in [
            (" DPS & healer, 2x ", "DPS & healer, 2x"),
            ("a\nb\u{2028}c\td", "a b c d"),
            ("<img src='x'>free", "img src='x'free"),
            ("&lt;b&gt;", "lt;bgt;"),
            ("&&lt;b", "lt;b"),
            ("<&<lt;", "lt;"),
            ("\u{202E}dlog", "dlog"),
            ("<>\u{3164}\n", ""),
        ] {
            assert_eq!(plain_line(written), read, "{written:?}");
        }
    }

    #[test]
    fn a_text_is_counted_as_packets_count_it() {
        assert_eq!(shortened("  abc  ", 2), "ab");
        assert_eq!(shortened("🦀🦀🦀", 5), "🦀🦀");
        assert_eq!(shortened("a🦀b", 2), "a");
    }

    #[test]
    fn a_list_that_is_too_long_is_cut_and_never_fails() {
        let encode = |rows: Vec<String>| {
            let bytes: usize = rows.iter().map(|row| row.len() + 1).sum();
            if bytes > 100 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(vec![
                rows.len() as u8,
                rows.first().map_or(0, String::len) as u8,
            ])
        };
        let cut = |row: &mut String| row.truncate(3);
        let list = |rows: usize, letters: usize| {
            fitted(vec!["a".repeat(letters); rows], cut, encode).unwrap()
        };
        assert_eq!(list(2, 40), [2, 40]);
        assert_eq!(list(20, 40), [20, 3]);
        let many = list(1_000, 40);
        assert!((10..=25).contains(&many[0]) && many[1] == 3, "{many:?}");
        assert_eq!(list(0, 0), [0, 0]);
    }
}
