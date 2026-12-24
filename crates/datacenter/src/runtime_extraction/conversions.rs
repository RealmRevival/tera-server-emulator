// SPDX-License-Identifier: AGPL-3.0-only

use std::io;

use crate::{Conversion, Document};

use super::{fields, sheets};

pub(super) fn conversions(doc: &Document) -> io::Result<Vec<Conversion>> {
    let mut found: Vec<Conversion> = Vec::new();
    for sheet in sheets(doc, "EquipmentInheritanceData")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            let token = row.number("templateId");
            if token == 0 || found.iter().any(|known| known.token == token) {
                continue;
            }
            let mut conversion = Conversion {
                token,
                keeps_options: row.flag("masterpiece"),
                keeps_crystals: row.flag("artifact"),
                keeps_enchant: row.flag("enchant"),
                keeps_etching: row.flag("scroll"),
                ..Default::default()
            };
            for pair in doc.children(entry)? {
                let pair = fields(doc, Some(pair))?;
                let (from, to) = (
                    pair.number("targetTemplateId"),
                    pair.number("resultTemplateId"),
                );
                if from > 0 && to > 0 {
                    conversion.pairs.entry(from).or_insert(to);
                }
            }
            found.push(conversion);
        }
    }
    found.sort_unstable_by_key(|conversion| conversion.token);
    Ok(found)
}
