// SPDX-License-Identifier: AGPL-3.0-only

//! World content as normalized TSV tables (`assets/world`).
//!
//! Each section of the world-content document becomes a table with one column per field:
//!
//! - nested objects spread into dotted columns (`npc.huntingZoneId`, `flee.distance`);
//! - a list of objects becomes a child table with logical ID `<table>_<field>`, whose `@parent` column
//!   holds the 1-based row of the parent, while the parent keeps the count in `<field>[]`;
//! - a list of plain values (`socials`) and an empty list or object stay as a JSON cell.
//!
//! Each cell holds the field's JSON value and an empty cell is an absent field, so the tables
//! convert back to exactly the same document. The profiled NPC sections repeat a few hundred
//! profiles across thousands of NPCs: their profiles are stored once in
//! `profiles.tsv`, and `mappings.tsv` maps each NPC to its profile.

mod profiles;
mod reader;
mod writer;

pub(crate) use reader::embedded_sections;
pub use reader::{embedded, read, read_dir};
pub use writer::write;

#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, hash_map::Entry},
    fs, io,
    path::Path,
};

use serde::de::{DeserializeSeed, Deserializer, IntoDeserializer, SeqAccess, Visitor};
use serde_json::{Map, Value};

pub mod layout;

/// Every section, in document order, and whether its rows share profiles.
pub const SECTIONS: &[(&str, bool)] = &[
    ("openingQuests", false),
    ("instanceQuests", false),
    ("npcPhases", false),
    ("npcPlacements", false),
    ("npcPatrols", false),
    ("npcPerceptions", true),
    ("npcAggro", true),
    ("npcRandomMoves", true),
    ("npcBalloons", true),
    ("lootBags", false),
    ("npcLoot", true),
    ("npcCombatAi", true),
    ("npcAiRelatives", false),
    ("npcParties", false),
    ("dungeonEvents", false),
    ("eventTerritories", false),
    ("fieldMissions", false),
    ("geoDoors", false),
    ("geoShuttles", false),
    ("teleports", false),
    ("workVisuals", false),
    ("workEffects", false),
    ("workHeadings", false),
];

/// Fields that identify the NPC of a profiled row rather than its profile.
const ROW_KEYS: &[&str] = &["npc", "shapeId"];
const PROFILE: &str = "profile";
const PARENT: &str = "@parent";
const COUNT: &str = "[]";

/// Every `assets/world/**/*.tsv`, listed by the build script.
const EMBEDDED: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/world_tables.rs"));

type Row = Map<String, Value>;
type Source<'a> = &'a dyn Fn(&str) -> io::Result<Option<String>>;

/// The objects of a section, each made when it is asked for.
pub(crate) struct Items(Box<dyn Iterator<Item = Value>>);

impl<'de> SeqAccess<'de> for Items {
    type Error = serde_json::Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        self.0.next().map(|item| seed.deserialize(item)).transpose()
    }
}

impl<'de> Deserializer<'de> for Items {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_seq(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier
        ignored_any
    }
}

impl<'de> IntoDeserializer<'de, serde_json::Error> for Items {
    type Deserializer = Self;

    fn into_deserializer(self) -> Self {
        self
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn child_name(table: &str, path: &str) -> String {
    format!("{table}_{}", path.replace('.', "_"))
}
