// SPDX-License-Identifier: AGPL-3.0-only

use std::io;

use crate::{Cube, Cubes, Document, Element, Refiner};

use super::{Attributes, fields, sheets};

/// All rows of the name `wanted` below `parent`, however deep.
fn below(doc: &Document, parent: Element<'_>, wanted: &str) -> io::Result<Vec<Attributes>> {
    let mut found = Vec::new();
    for child in doc.children(parent)? {
        if doc.name(child)? == wanted {
            found.push(fields(doc, Some(child))?);
        }
        found.extend(below(doc, child, wanted)?);
    }
    Ok(found)
}

pub(super) fn cubes(doc: &Document) -> io::Result<Cubes> {
    let mut found = Cubes::default();
    for sheet in sheets(doc, "PremiumComposeGroup")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            match doc.name(entry)?.as_str() {
                "PremiumComposeTime" => found.duration_ms = u64::from(row.number("time")),
                "PremiumCompose" => {
                    let id = row.number("itemTemplateId");
                    if id == 0 || found.cube(id).is_some() {
                        continue;
                    }
                    let slots = row.number("composeSlot");
                    found.cubes.push(cube(doc, entry, id, slots)?);
                }
                _ => {}
            }
        }
    }
    for sheet in sheets(doc, "Synthesizers")? {
        for entry in doc.children(sheet)? {
            let id = fields(doc, Some(entry))?.number("id");
            if id == 0 || found.refiner(id).is_some() {
                continue;
            }
            let takes = below(doc, entry, "TargetItem")?;
            let gives = below(doc, entry, "SynthesizeItem")?;
            let first = gives
                .first()
                .map_or(0, |good| good.number("itemTemplateId"));
            found.refiners.push(Refiner {
                id,
                materials: takes
                    .iter()
                    .map(|one| (one.number("itemTemplateId"), one.number("amount")))
                    .collect(),
                result: first,
            });
        }
    }
    found.cubes.sort_unstable_by_key(|cube| cube.id);
    found.refiners.sort_unstable_by_key(|refiner| refiner.id);
    Ok(found)
}

fn cube(doc: &Document, entry: Element<'_>, id: u32, slots: u32) -> io::Result<Cube> {
    let groups = below(doc, entry, "Material")?;
    let lists = below(doc, entry, "Reward")?;
    let materials = below(doc, entry, "MaterialData")?;
    let materials = materials.iter().map(|one| one.number("itemTemplateId"));
    let results = below(doc, entry, "RewardData")?;
    let results = results.iter().map(|one| {
        let (item, amount) = (one.number("itemTemplateId"), one.number("amount"));
        (item, amount, one.precise("prob"))
    });
    // How often each of several lists comes is not in the client data.
    let plain = groups.len() == 1
        && lists.len() == 1
        && groups[0].text("materialType") == "All"
        && lists[0].text("rewardComposeType") == "All";
    let results: Vec<_> = results.filter(|_| plain).collect();
    let sum: f64 = results.iter().map(|result| result.2).sum();
    let whole = (sum - 1.0).abs() < 0.01 && results.iter().all(|one| one.0 > 0 && one.1 > 0);
    Ok(Cube {
        id,
        slots,
        materials: materials.collect(),
        results: if whole { results } else { Vec::new() },
    })
}
