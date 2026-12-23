// SPDX-License-Identifier: AGPL-3.0-only
//! Boxes and what is in them, from `Gacha`, `ItemConversion` and `OptionalRewardGacha`.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
};

use crate::{BoxKind, Document, ItemBox, Recipients};

use super::{Attributes, class_index, fields, gender_index, race_index, rows, sheets};

fn whom(row: &Attributes) -> Recipients {
    let set = |name: &str, index: fn(&str) -> Option<i32>| {
        let names = row.text(name).split(';');
        let bits = names.filter_map(|name| index(name.trim()));
        bits.fold(0, |set, bit| set | 1 << bit)
    };
    Recipients {
        classes: set("class", class_index),
        races: set("race", race_index),
        genders: set("gender", gender_index),
    }
}

fn add<T>(lists: &mut Vec<(Recipients, Vec<T>)>, whom: Recipients, good: T) {
    match lists.iter_mut().find(|(known, _)| *known == whom) {
        Some((_, goods)) => goods.push(good),
        None => lists.push((whom, vec![good])),
    }
}

fn new_box(id: u32, kind: BoxKind) -> ItemBox {
    ItemBox {
        id,
        kind,
        fixed: Vec::new(),
        random: Vec::new(),
        sets: Vec::new(),
        keys: Vec::new(),
    }
}

pub(crate) fn boxes(doc: &Document) -> io::Result<Vec<ItemBox>> {
    // A few boxes are in both sheets; how the client uses them decides.
    let mut kinds = HashMap::new();
    rows(doc, "ItemData", |row| {
        let kind = match row.text("combatItemType") {
            "GACHA" => BoxKind::Window,
            "LOCKBOX" => BoxKind::Locked,
            "OPTIONAL_GACHA" => BoxKind::Choice,
            "DISPOSAL" => BoxKind::Direct,
            _ => return,
        };
        kinds.insert(row.number("id"), kind);
    })?;
    let mut boxes = BTreeMap::new();
    let mut keys: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for sheet in sheets(doc, "Gacha")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            let id = row.number("itemTemplateId");
            if doc.name(entry)? == "LockboxKey" {
                for locked in item_ids(&row, "lockboxTemplateId") {
                    keys.entry(locked).or_default().insert(id);
                }
                continue;
            }
            let Some(&kind @ (BoxKind::Window | BoxKind::Locked)) = kinds.get(&id) else {
                continue;
            };
            let mut known = new_box(id, kind);
            for list in doc.children(entry)? {
                let random = doc.name(list)? == "RandomReward";
                let list_for = whom(&fields(doc, Some(list))?);
                for good in doc.children(list)? {
                    let good = fields(doc, Some(good))?;
                    let item = good.number("itemTemplateId");
                    if item == 0 {
                        continue;
                    }
                    if random {
                        let range = (good.number("min").max(1), good.number("max").max(1));
                        add(&mut known.random, list_for, (item, range.0, range.1));
                    } else {
                        let amount = good.number("count").max(1);
                        add(&mut known.fixed, whom(&good), (item, amount));
                    }
                }
            }
            boxes.insert(id, known);
        }
    }
    for sheet in sheets(doc, "ItemConversion")? {
        for entry in doc.children(sheet)? {
            let id = fields(doc, Some(entry))?.number("itemTemplateId");
            if kinds.get(&id) != Some(&BoxKind::Direct) {
                continue;
            }
            let mut known = new_box(id, BoxKind::Direct);
            for part in doc.children(entry)? {
                if doc.name(part)? == "FixedItem" {
                    let good = fields(doc, Some(part))?;
                    let item = good.number("templateId");
                    if item > 0 {
                        add(&mut known.fixed, whom(&good), (item, 0));
                    }
                } else {
                    known.sets.push(doc.children(part)?.count());
                }
            }
            boxes.insert(id, known);
        }
    }
    for sheet in sheets(doc, "OptionalRewardGacha")? {
        for entry in doc.children(sheet)? {
            let id = fields(doc, Some(entry))?.number("itemTemplateId");
            if id > 0 {
                boxes.insert(id, new_box(id, BoxKind::Choice));
            }
        }
    }
    for (id, opened_by) in keys {
        if let Some(known) = boxes.get_mut(&id) {
            known.keys = opened_by.into_iter().collect();
        }
    }
    Ok(boxes.into_values().collect())
}

/// Item IDs separated by commas; a single one is stored as a number.
fn item_ids(row: &Attributes, name: &str) -> Vec<u32> {
    match row.number(name) {
        0 => {
            let ids = row.text(name).split(',');
            ids.filter_map(|id| id.trim().parse().ok()).collect()
        }
        single => vec![single],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Value::{Integer, Text},
        runtime_extraction::vanguard::tests::{Row, document},
    };

    #[test]
    fn boxes_of_all_sheets_with_whom_their_goods_are_for() {
        let text = |value: &str| Text(value.into());
        let item = |id, kind| {
            let attrs = vec![("id", Integer(id)), ("combatItemType", text(kind))];
            Row("Item", attrs, vec![])
        };
        let reward = |id, mut more: Vec<_>| {
            more.push(("itemTemplateId", Integer(id)));
            Row("Reward", more, vec![])
        };
        let count = |amount| vec![("count", Integer(amount))];
        let range = |min, max| vec![("min", Integer(min)), ("max", Integer(max))];
        let gacha = |id, lists| Row("GachaItem", vec![("itemTemplateId", Integer(id))], lists);
        let mut for_lancers = count(1);
        for_lancers.push(("class", text("LANCER;fighter")));
        let sheets = vec![
            Row(
                "ItemData",
                vec![],
                vec![
                    item(1, "GACHA"),
                    item(2, "LOCKBOX"),
                    item(3, "DISPOSAL"),
                    item(4, "OPTIONAL_GACHA"),
                ],
            ),
            Row(
                "Gacha",
                vec![],
                vec![
                    gacha(
                        1,
                        vec![
                            Row(
                                "FixedReward",
                                vec![],
                                vec![reward(10, count(2)), reward(11, for_lancers)],
                            ),
                            Row(
                                "RandomReward",
                                vec![("class", text("priest"))],
                                vec![reward(12, range(1, 3)), reward(13, range(1, 1))],
                            ),
                        ],
                    ),
                    gacha(2, vec![]),
                    // It opens without the window, as `ItemConversion` has it.
                    gacha(3, vec![]),
                    Row(
                        "LockboxKey",
                        vec![
                            ("itemTemplateId", Integer(20)),
                            ("lockboxTemplateId", text("2,5")),
                        ],
                        vec![],
                    ),
                ],
            ),
            Row(
                "ItemConversion",
                vec![],
                vec![Row(
                    "SeedItem",
                    vec![("itemTemplateId", Integer(3))],
                    vec![
                        Row(
                            "FixedItem",
                            vec![
                                ("templateId", Integer(14)),
                                ("race", text("popori")),
                                ("gender", text("female")),
                            ],
                            vec![],
                        ),
                        Row(
                            "ResultItemSet",
                            vec![],
                            vec![
                                Row("ResultItem", vec![], vec![]),
                                Row("ResultItem", vec![], vec![]),
                            ],
                        ),
                    ],
                )],
            ),
            Row(
                "OptionalRewardGacha",
                vec![],
                vec![Row(
                    "OptionalRewardGachaItem",
                    vec![("itemTemplateId", Integer(4))],
                    vec![],
                )],
            ),
        ];
        let doc = document(Row("DataCenter", vec![], sheets));
        let boxes = boxes(&doc).unwrap();
        let everybody = Recipients::default();
        assert_eq!(boxes.len(), 4);
        assert_eq!(
            boxes[0].fixed,
            [
                (everybody, vec![(10, 2)]),
                ([1 << 1 | 1 << 10, 0, 0].into(), vec![(11, 1)]),
            ]
        );
        assert_eq!(
            boxes[0].random,
            [([1 << 6, 0, 0].into(), vec![(12, 1, 3), (13, 1, 1)])]
        );
        assert_eq!(
            (boxes[1].kind, &boxes[1].keys[..]),
            (BoxKind::Locked, &[20][..])
        );
        assert_eq!(boxes[2].kind, BoxKind::Direct);
        assert_eq!(
            boxes[2].fixed,
            [([0, 1 << 4, 1 << 1].into(), vec![(14, 0)])]
        );
        assert_eq!(boxes[2].sets, [2]);
        assert_eq!(boxes[3].kind, BoxKind::Choice);
    }
}
