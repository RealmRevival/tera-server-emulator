// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufReader, Write},
    path::Path,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use super::{FORMAT_VERSION, Manifest, binary, references};
use crate::export;

pub(super) const TABLE_FILES: &[&str] = &[
    "abnormalities.json",
    "achievements.json",
    "adventure_coins.json",
    "reputations.json",
    "ambient_npcs.json",
    "boxes.json",
    "cards.json",
    "class_skills.json",
    "companions.json",
    "conversions.json",
    "crafting_recipes.json",
    "crest_max_points.json",
    "crests.json",
    "cubes.json",
    "decompositions.json",
    "dungeon_matching.json",
    "enchant_profiles.json",
    "ep.json",
    "equipment_sets.json",
    "equipment_stats.json",
    "flight_paths.json",
    "gm_names.json",
    "guild_perks.json",
    "guild_rules.json",
    "hunting_zones.json",
    "inventory_expansion.json",
    "item_metadata.json",
    "item_use.json",
    "npc_flights.json",
    "npc_interactions.json",
    "npc_skills.json",
    "npcs.tsv",
    "option_changes.json",
    "passivities.json",
    "passivity_pools.json",
    "pegasus_routes.json",
    "player_skills.json",
    "quest_collections.json",
    "quests.json",
    "reactions.json",
    "shop_items.json",
    "skill_polishing.json",
    "skills.tsv",
    "spawns.tsv",
    "teleport_destinations.json",
    "teleports.json",
    "trade_broker.json",
    "unsupported_quests.json",
    "vanguard.json",
    "villager_dialogues.json",
    "villager_services.json",
    "work_objects.json",
];

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct FileIntegrity {
    bytes: u64,
    sha256: String,
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn file_integrity(directory: &Path, file: &str, packed: bool) -> io::Result<FileIntegrity> {
    let mut digest = Sha256::new();
    let path = binary::path(directory, file, packed);
    let bytes = io::copy(&mut BufReader::new(File::open(path)?), &mut digest)?;
    Ok(FileIntegrity {
        bytes,
        sha256: format!("{:x}", digest.finalize()),
    })
}

pub(super) fn file_inventory(
    directory: &Path,
    packed: bool,
) -> io::Result<BTreeMap<String, FileIntegrity>> {
    TABLE_FILES
        .iter()
        .map(|&file| Ok((file.to_owned(), file_integrity(directory, file, packed)?)))
        .collect()
}

pub(super) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub(super) fn open(directory: &Path, file: &str) -> io::Result<File> {
    File::open(directory.join(file))
        .map_err(|error| io::Error::new(error.kind(), format!("{file}: {error}")))
}

pub(super) fn read_json<T: DeserializeOwned>(directory: &Path, file: &str) -> io::Result<T> {
    binary::read(&directory.join(file))
}

pub(super) fn read_manifest(directory: &Path) -> io::Result<Manifest> {
    let manifest: Manifest = read_json(directory, "catalog_manifest.json")?;
    let packed = binary::is_packed(directory)?;
    if packed && manifest.binary_format_version != Some(binary::VERSION) {
        return Err(invalid("Unsupported binary catalog encoding"));
    }
    if !matches!(manifest.catalog_format_version, 6 | FORMAT_VERSION) {
        return Err(invalid(format!(
            "Unsupported catalog format {}",
            manifest.catalog_format_version
        )));
    }
    if manifest.extraction_format_version != export::FORMAT_VERSION
        || manifest.datacenter_revision == 0
    {
        return Err(invalid(
            "Unsupported extraction format or invalid source revision",
        ));
    }
    if manifest.catalog_format_version == FORMAT_VERSION {
        if manifest.files.len() != TABLE_FILES.len()
            || manifest
                .source_image_sha256
                .as_deref()
                .is_none_or(|hash| hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(invalid("Incomplete catalog checksums"));
        }
        for &file in TABLE_FILES {
            let expected = manifest
                .files
                .get(file)
                .ok_or_else(|| invalid(format!("Missing checksum for {file}")))?;
            if &file_integrity(directory, file, packed)? != expected {
                return Err(invalid(format!(
                    "{file}: SHA-256 or file size differs from the manifest"
                )));
            }
        }
    } else if packed {
        return Err(invalid("Packed catalog requires table checksums"));
    } else {
        for &file in TABLE_FILES {
            open(directory, file)?;
        }
    }
    Ok(manifest)
}

#[derive(Serialize)]
struct Validation {
    catalog_format_version: u32,
    datacenter_revision: u32,
    tables_checked: usize,
    checksums_verified: usize,
    unresolved_references: usize,
}

impl Validation {
    fn new(manifest: &Manifest, unresolved_references: usize) -> Self {
        Self {
            catalog_format_version: manifest.catalog_format_version,
            datacenter_revision: manifest.datacenter_revision,
            tables_checked: TABLE_FILES.len(),
            checksums_verified: if manifest.catalog_format_version == FORMAT_VERSION {
                TABLE_FILES.len()
            } else {
                0
            },
            unresolved_references,
        }
    }
}

#[derive(Serialize)]
struct Audit {
    #[serde(flatten)]
    validation: Validation,
    source_checksum_verified: bool,
    references: Vec<references::MissingReference>,
}

fn write_report(out: &mut impl Write, report: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, report)?;
    writeln!(out)
}

/// Checks a generated catalog and writes a summary to the supplied stream.
pub fn validate(directory: &Path, out: &mut impl Write) -> io::Result<()> {
    let manifest = read_manifest(directory)?;
    let unresolved = references::inspect(directory, &manifest)?;
    write_report(out, &Validation::new(&manifest, unresolved.len()))
}

/// Checks the catalog against its extraction and writes unresolved reference details.
pub fn audit(input: &Path, directory: &Path, out: &mut impl Write) -> io::Result<()> {
    let manifest = read_manifest(directory)?;
    let (_, _, source_checksum_verified) = check_source(input, &manifest)?;
    let unresolved = references::inspect(directory, &manifest)?;
    write_report(
        out,
        &Audit {
            validation: Validation::new(&manifest, unresolved.len()),
            source_checksum_verified,
            references: unresolved,
        },
    )
}

pub(super) fn check_source(
    input: &Path,
    manifest: &Manifest,
) -> io::Result<(export::ImageMetadata, crate::Document, bool)> {
    let (source, document) = export::read_image(input)?;
    if source.datacenter_revision != manifest.datacenter_revision
        || source.format_version != manifest.extraction_format_version
    {
        return Err(invalid(
            "Extraction revision or format differs from the catalog manifest",
        ));
    }
    let source_checksum_verified = manifest.catalog_format_version == FORMAT_VERSION;
    if source_checksum_verified
        && manifest.source_image_sha256.as_deref() != Some(&sha256(&document.bytes))
    {
        return Err(invalid(
            "Extraction image SHA-256 differs from the catalog manifest",
        ));
    }
    Ok((source, document, source_checksum_verified))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn validates_a_complete_catalog_and_rejects_same_length_edits() {
        let directory =
            std::env::temp_dir().join(format!("tera-catalog-test-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let service_tables = [
            "abnormalities",
            "achievements",
            "boxes",
            "cards",
            "companions",
            "conversions",
            "crafting_recipes",
            "crest_max_points",
            "crests",
            "cubes",
            "decompositions",
            "dungeon_matching",
            "enchant_profiles",
            "ep",
            "equipment_sets",
            "flight_paths",
            "guild_perks",
            "guild_rules",
            "hunting_zones",
            "inventory_expansion",
            "npc_flights",
            "npc_interactions",
            "option_changes",
            "passivities",
            "passivity_pools",
            "pegasus_routes",
            "skill_polishing",
            "teleport_destinations",
            "adventure_coins",
            "reputations",
            "vanguard",
            "villager_dialogues",
            "villager_services",
        ]
        .into_iter()
        .map(|name| (name.to_owned(), 0))
        .collect();
        for &file in TABLE_FILES {
            let content = match file {
                "class_skills.json" | "crest_max_points.json" | "hunting_zones.json" => "{}\n",
                "cards.json" | "cubes.json" | "ep.json" => "{}\n",
                "companions.json" => r#"{"Storage":10,"Templates":[]}"#,
                "dungeon_matching.json" => r#"{"Dungeons":[],"Compositions":[],"ClassRoles":[]}"#,
                "option_changes.json" => r#"{"MaterialsPerLine":1,"Materials":[],"Tokens":[]}"#,
                "adventure_coins.json" => r#"{"Levels":[],"Prices":{}}"#,
                "vanguard.json" => {
                    r#"{"FromLevel":20,"Reputation":609,"ResetWeekday":2,"Limits":[],"WeeklyBonuses":[],"PayLetter":{"Sender":"","Title":"","Body":""},"BonusLetter":{"Sender":"","Title":"","Body":""},"Requests":[]}"#
                }
                "item_metadata.json" => r#"{"equipment":{},"categories":{},"cooldowns":{}}"#,
                "npcs.tsv" => crate::combat::NPC_TABLE_HEADER,
                "skills.tsv" => "template_id\tskill_ids\n",
                "spawns.tsv" => "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n",
                _ => "[]\n",
            };
            fs::write(directory.join(file), content).unwrap();
        }
        let manifest = Manifest {
            catalog_format_version: FORMAT_VERSION,
            extraction_format_version: export::FORMAT_VERSION,
            datacenter_revision: 1,
            source_image_sha256: Some(sha256(b"synthetic")),
            files: file_inventory(&directory, false).unwrap(),
            service_tables,
            ..Manifest::default()
        };
        export::write_json(&directory.join("catalog_manifest.json"), &manifest).unwrap();
        let mut report = Vec::new();
        let valid = validate(&directory, &mut report);
        fs::write(directory.join("quests.json"), b" []").unwrap();
        let modified = validate(&directory, &mut Vec::new());
        for file in TABLE_FILES.iter().copied().chain(["catalog_manifest.json"]) {
            fs::remove_file(directory.join(file)).unwrap();
        }
        fs::remove_dir(directory).unwrap();

        valid.unwrap();
        let report: serde_json::Value = serde_json::from_slice(&report).unwrap();
        assert_eq!(report["checksums_verified"], TABLE_FILES.len());
        let error = modified.unwrap_err();
        assert!(error.to_string().contains("quests.json: SHA-256"));
    }
}
