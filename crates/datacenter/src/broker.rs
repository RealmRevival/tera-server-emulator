// SPDX-License-Identifier: AGPL-3.0-only
//! What the trade broker has to know of items: which it takes, and what a search asks for.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{ItemCatalog, cache::read_json};

pub(crate) const FILE: &str = "trade_broker.json";
/// The days an offer runs when the catalog does not say (`WorldData.TradeBroker@expireDays`).
const DAYS: u32 = 7;

/// An item the trade broker takes: one players can pass on (`ItemData@tradable`), unless
/// `ItemData@tradeBrokerTradable` says otherwise, that has a name.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct BrokerItem {
    pub template_id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rank: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub required_level: i32,
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Table {
    pub days: u32,
    pub items: Vec<BrokerItem>,
}

/// The table in memory.
#[derive(Default)]
pub struct Broker {
    days: u32,
    items: BTreeMap<u32, Entry>,
}

struct Entry {
    item: BrokerItem,
    /// The name in small letters, for searching.
    key: String,
}

impl Broker {
    pub(crate) fn from_cache(directory: &Path) -> io::Result<Self> {
        let table: Table = read_json(&directory.join(FILE))?;
        let entry = |item: BrokerItem| {
            let key = item.name.to_lowercase();
            (item.template_id, Entry { item, key })
        };
        Ok(Self {
            days: table.days,
            items: table.items.into_iter().map(entry).collect(),
        })
    }

    /// `None` for an item the broker does not take.
    pub fn item(&self, template: u32) -> Option<&BrokerItem> {
        self.items.get(&template).map(|entry| &entry.item)
    }

    /// How many days an offer runs.
    pub fn days(&self) -> i64 {
        i64::from(if self.days == 0 { DAYS } else { self.days })
    }
}

/// Limits of a number, both inclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits(pub i32, pub Option<i32>);

impl Limits {
    /// A negative upper limit is none.
    pub fn or_open(least: i32, most: i32) -> Self {
        Self(least, Some(most).filter(|&most| most >= 0))
    }

    pub fn hold(self, value: i32) -> bool {
        value >= self.0 && self.1.is_none_or(|most| value <= most)
    }

    /// The same for an item level, which has a fraction.
    pub fn holds_level(self, level: f32) -> bool {
        const MARGIN: f32 = 0.01;
        level + MARGIN >= self.0 as f32 && self.1.is_none_or(|most| level - MARGIN <= most as f32)
    }
}

/// Which kinds of items a player looks for.
#[derive(Clone, Debug, Default)]
pub struct ItemQuery {
    /// Words that must all be in the name; with `exact` the whole name.
    pub text: String,
    pub exact: bool,
    /// Also the other items of the equipment sets that are found.
    pub with_sets: bool,
    /// `ItemData@category` names; none for all.
    pub categories: BTreeSet<String>,
    /// Item IDs; none for all.
    pub items: BTreeSet<u32>,
    /// Required levels. Items without one always pass.
    pub level: Limits,
    pub rank: Limits,
    pub min_grade: i32,
    pub enchantable: bool,
    /// Only what this class can use.
    pub class: Option<i32>,
}

/// Words of a name that count. More make no search better.
const MOST_WORDS: usize = 8;

impl Broker {
    /// The items a query asks for.
    pub fn find(&self, items: &ItemCatalog, query: &ItemQuery) -> BTreeSet<u32> {
        let text = query.text.trim().to_lowercase();
        let words: Vec<&str> = text.split_whitespace().take(MOST_WORDS).collect();
        let named = |entry: &&Entry| {
            if query.exact {
                text.is_empty() || entry.key == text
            } else {
                words.iter().all(|word| entry.key.contains(word))
            }
        };
        let mut found: BTreeSet<u32> = self
            .items
            .values()
            .filter(named)
            .map(|entry| entry.item.template_id)
            .collect();
        if query.with_sets && !text.is_empty() {
            let sets: BTreeSet<i32> = found
                .iter()
                .filter_map(|&item| items.equipment_set(item))
                .collect();
            let of_set = |item: &u32| {
                items
                    .equipment_set(*item)
                    .is_some_and(|set| sets.contains(&set))
            };
            found.extend(self.items.keys().copied().filter(of_set));
        }
        found.retain(|&id| {
            let item = &self.items[&id].item;
            let category = items.category(id);
            (query.categories.is_empty()
                || category.is_some_and(|own| query.categories.contains(own)))
                && (query.items.is_empty() || query.items.contains(&id))
                && (item.required_level == 0 || query.level.hold(item.required_level))
                && query.rank.hold(item.rank)
                && i32::from(items.rare_grade(id)) >= query.min_grade
                && (!query.enchantable || items.enchant_profile(id).is_some())
                && query.class.is_none_or(|class| items.fits_class(id, class))
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> (Broker, ItemCatalog) {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join(FILE),
            r#"{"Days":5,"Items":[
                {"TemplateId":1,"Name":"Twin Swords of Ruin","Rank":13,"RequiredLevel":60},
                {"TemplateId":2,"Name":"Ruined Robe","Rank":12,"RequiredLevel":58},
                {"TemplateId":3,"Name":"Ruin"},
                {"TemplateId":4,"Name":"Epée d'Élite","RequiredLevel":60}]}"#,
        )
        .unwrap();
        std::fs::write(
            temp.path().join("item_metadata.json"),
            r#"{"equipment":{},"cooldowns":{},
                "categories":{"1":"dual","2":"bodyRobe","3":"etc"},
                "equipment_sets":{"1":7,"2":7},"rare_grades":{"1":3,"2":2},
                "enchant_profiles":{"1":1000},"class_masks":{"1":1,"2":16}}"#,
        )
        .unwrap();
        (
            Broker::from_cache(temp.path()).unwrap(),
            ItemCatalog::from_cache(temp.path()).unwrap(),
        )
    }

    #[test]
    fn a_query_finds_kinds_by_name_and_properties() {
        let (broker, items) = table();
        assert_eq!(broker.days(), 5);
        assert_eq!(Broker::default().days(), 7);
        let any = ItemQuery {
            level: Limits(0, None),
            rank: Limits(i32::MIN, None),
            ..Default::default()
        };
        let find = |change: &dyn Fn(&mut ItemQuery)| {
            let mut query = any.clone();
            change(&mut query);
            Vec::from_iter(broker.find(&items, &query))
        };
        assert_eq!(find(&|_| ()), [1, 2, 3, 4]);
        // Every word, in any order and case, also a part of one.
        assert_eq!(find(&|q| q.text = " RUIN ".into()), [1, 2, 3]);
        assert_eq!(find(&|q| q.text = "ruin twin".into()), [1]);
        assert_eq!(find(&|q| q.text = "élite".into()), [4]);
        let exact = |q: &mut ItemQuery| (q.text, q.exact) = ("ruin".into(), true);
        assert_eq!(find(&exact), [3]);
        // The robe belongs to the set of the swords.
        let set = |q: &mut ItemQuery| (q.text, q.with_sets) = ("twin".into(), true);
        assert_eq!(find(&set), [1, 2]);
        assert_eq!(
            find(&|q| q.categories = ["etc".into(), "dual".into()].into()),
            [1, 3]
        );
        assert_eq!(find(&|q| q.items = [2, 99].into()), [2]);
        // An item without a level is for everybody.
        assert_eq!(find(&|q| q.level = Limits(59, Some(60))), [1, 3, 4]);
        assert_eq!(find(&|q| q.rank = Limits(12, Some(12))), [2]);
        assert_eq!(find(&|q| q.min_grade = 3), [1]);
        assert_eq!(find(&|q| q.enchantable = true), [1]);
        assert_eq!(find(&|q| q.class = Some(4)), [2, 3, 4]);
    }

    #[test]
    fn a_negative_upper_limit_is_none() {
        assert!(Limits::or_open(-1, -1).hold(500));
        assert!(Limits::or_open(3, -1).hold(3) && !Limits::or_open(3, -1).hold(2));
        assert!(Limits::or_open(0, 0).hold(0) && !Limits::or_open(0, 0).hold(1));
    }
}
