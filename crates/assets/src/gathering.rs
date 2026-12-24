// SPDX-License-Identifier: AGPL-3.0-only
//! Plants, ores and essences that everybody can gather (`gathering/*.tsv`). Nodes that only
//! quests need are not among them.

use crate::table::rows;
use std::{collections::HashMap, sync::OnceLock};

/// A place where a node may stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodePlace {
    pub xyz: [f32; 3],
    pub heading: i16,
}

/// Nodes of one kind that share their places (`gathering/nodes.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct NodeSet {
    pub collection: i32,
    pub gift: u32,
    /// How many stand at a time.
    pub alive: usize,
    /// A gathered one comes back after this many seconds, up to `spread_s` sooner or later.
    pub respawn_s: u32,
    pub spread_s: u32,
    pub places: Vec<NodePlace>,
}

/// The nodes of a continent.
pub fn node_sets(continent: i32) -> &'static [NodeSet] {
    static TABLE: OnceLock<HashMap<i32, Vec<NodeSet>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<i32, Vec<NodeSet>> = HashMap::new();
        for row in rows(crate::tables::GATHERING_NODES) {
            let places = row.text(6).split(' ').map(|place| {
                let mut numbers = place
                    .split(',')
                    .map(|number| number.parse::<i32>().expect("a place is four numbers"));
                let mut next = || numbers.next().expect("a place is four numbers");
                let xyz = [next(), next(), next()].map(|value| value as f32);
                let heading = next() as i16;
                NodePlace { xyz, heading }
            });
            table.entry(row.get(0)).or_default().push(NodeSet {
                collection: row.get(1),
                gift: row.get(2),
                alive: row.get(3),
                respawn_s: row.get(4),
                spread_s: row.get(5),
                places: places.collect(),
            });
        }
        table
    });
    table.get(&continent).map_or(&[], Vec::as_slice)
}

/// What a pick of a kind of node takes, and how often it gives another gift
/// (`gathering/kinds.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeKind {
    pub gather_ms: u32,
    /// Production points.
    pub points: i32,
    pub plentiful_gift: u32,
    pub plentiful_chance: f64,
    /// The skill it takes: 1 for plants, 2 for ore, 4 for essences.
    pub skill: i32,
}

/// `None` for nodes that only quests need.
pub fn node_kind(collection: i32) -> Option<&'static NodeKind> {
    static TABLE: OnceLock<HashMap<i32, NodeKind>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::GATHERING_KINDS)
            .map(|row| {
                let kind = NodeKind {
                    gather_ms: row.get(1),
                    points: row.get(2),
                    plentiful_gift: row.get(3),
                    plentiful_chance: row.get(4),
                    skill: row.get(5),
                };
                (row.get(0), kind)
            })
            .collect()
    });
    table.get(&collection)
}

/// The gathering skills that abnormality `id`, a tool in use, makes faster
/// (`gathering/tools.tsv`). The client data has how much, but not for which.
pub fn gathering_tool(id: u32) -> &'static [i32] {
    static TABLE: OnceLock<HashMap<u32, Vec<i32>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<u32, Vec<i32>> = HashMap::new();
        for row in rows(crate::tables::GATHERING_TOOLS) {
            table.entry(row.get(0)).or_default().push(row.get(1));
        }
        table
    });
    table.get(&id).map_or(&[], Vec::as_slice)
}

/// A part of a gift that comes by its own chance, and then as one of its items.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GiftBag {
    pub chance: f64,
    pub items: Vec<GiftItem>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GiftItem {
    pub item: u32,
    pub chance: f64,
    pub min: i32,
    pub max: i32,
}

/// What a node may give (`gathering/gifts.tsv`).
pub fn gift_bags(gift: u32) -> &'static [GiftBag] {
    static TABLE: OnceLock<HashMap<u32, Vec<GiftBag>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<u32, Vec<GiftBag>> = HashMap::new();
        for row in rows(crate::tables::GATHERING_GIFTS) {
            let bags = table.entry(row.get(0)).or_default();
            // The bags of a gift are numbered from 1.
            let bag: usize = row.get(1);
            if bags.len() < bag {
                bags.resize_with(bag, GiftBag::default);
            }
            let bag = &mut bags[bag - 1];
            bag.chance = row.get(2);
            bag.items.push(GiftItem {
                item: row.get(3),
                chance: row.get(4),
                min: row.get(5),
                max: row.get(6),
            });
        }
        table
    });
    table.get(&gift).map_or(&[], Vec::as_slice)
}
