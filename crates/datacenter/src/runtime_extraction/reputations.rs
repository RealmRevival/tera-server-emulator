// SPDX-License-Identifier: AGPL-3.0-only
//! Reputations from `ReputationSystem`, and what their points buy from `ReputationItem` and
//! `StyleShopItemList`.

use std::{
    collections::{HashMap, HashSet},
    io,
};

use crate::{Document, Reputation, ReputationGood};

use super::{fields, first_child, rows, sheets};

pub(crate) fn reputations(doc: &Document) -> io::Result<Vec<Reputation>> {
    let mut shown = HashSet::new();
    rows(doc, "StyleShopItemList", |row| {
        if row.flag("display") {
            shown.insert(row.integer("id", 0));
        }
    })?;
    let mut goods = HashMap::new();
    for sheet in sheets(doc, "ReputationItem")? {
        let Some(sold) = first_child(doc, Some(sheet), "SellItem")? else {
            continue;
        };
        for reputation in doc.children(sold)? {
            let id = fields(doc, Some(reputation))?.integer("id", 0);
            let of: &mut std::collections::BTreeMap<_, _> = goods.entry(id).or_default();
            for item in doc.children(reputation)? {
                let item = fields(doc, Some(item))?;
                let id = item.integer("id", 0);
                let good = ReputationGood {
                    price: item.integer("reputationPoint", 0),
                    grade: item.integer("grade", 0),
                    dressing_room: shown.contains(&id),
                };
                // An item without a price is not for sale.
                if good.price > 0
                    && let Ok(id) = u32::try_from(id)
                {
                    of.insert(id, good);
                }
            }
        }
    }
    let mut known = Vec::new();
    for sheet in sheets(doc, "ReputationSystem")? {
        let Some(list) = first_child(doc, Some(sheet), "NpcGuildList")? else {
            continue;
        };
        for reputation in doc.children(list)? {
            let reputation = fields(doc, Some(reputation))?;
            let id = reputation.integer("id", 0);
            known.push(Reputation {
                id,
                group: reputation.integer("groupId", 0),
                grade: reputation.integer("startGrade", 0),
                most_points: reputation.integer("maxPoint", 0),
                goods: goods.remove(&id).unwrap_or_default(),
            });
        }
    }
    known.sort_by_key(|reputation| reputation.id);
    Ok(known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Value::{Bool, Integer},
        runtime_extraction::vanguard::tests::{Row, document},
    };

    #[test]
    fn reputations_with_their_goods() {
        let reputation = |id, group| {
            let attrs = vec![
                ("id", Integer(id)),
                ("groupId", Integer(group)),
                ("startGrade", Integer(6)),
                ("maxPoint", Integer(20_000)),
            ];
            Row("NPCGuild", attrs, vec![])
        };
        let item = |id, price| {
            let attrs = vec![
                ("id", Integer(id)),
                ("grade", Integer(5)),
                ("reputationPoint", Integer(price)),
            ];
            Row("Item", attrs, vec![])
        };
        let sold = Row(
            "NpcGuild",
            vec![("id", Integer(609))],
            vec![
                item(8626, 400),
                item(208, 0),
                item(200530, 1_200),
                item(200531, 9),
            ],
        );
        let doc = document(Row(
            "",
            vec![],
            vec![
                Row(
                    "ReputationSystem",
                    vec![],
                    vec![
                        Row("NpcGuildGroupList", vec![], vec![reputation(1, 1)]),
                        Row(
                            "NpcGuildList",
                            vec![],
                            vec![reputation(616, 13), reputation(609, 3)],
                        ),
                    ],
                ),
                Row(
                    "StyleShopItemList",
                    vec![],
                    [(200530, true), (200531, false)]
                        .map(|(id, display)| {
                            let attrs = vec![("id", Integer(id)), ("display", Bool(display))];
                            Row("ItemData", attrs, vec![])
                        })
                        .into(),
                ),
                Row(
                    "ReputationItem",
                    vec![],
                    vec![
                        Row("SellItem", vec![], vec![sold]),
                        Row("UseItem", vec![], vec![]),
                    ],
                ),
            ],
        ));
        let known = reputations(&doc).unwrap();
        let ids: Vec<_> = known.iter().map(|known| (known.id, known.group)).collect();
        assert_eq!(ids, [(609, 3), (616, 13)]);
        assert_eq!((known[0].grade, known[0].most_points), (6, 20_000));
        let good = |price, dressing_room| ReputationGood {
            price,
            grade: 5,
            dressing_room,
        };
        let goods: Vec<_> = known[0].goods.clone().into_iter().collect();
        assert_eq!(
            goods,
            [
                (8626, good(400, false)),
                (200530, good(1_200, true)),
                (200531, good(9, false))
            ]
        );
        assert!(known[1].goods.is_empty());
    }
}
