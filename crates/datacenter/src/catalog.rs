// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufWriter, Write},
    num::NonZeroUsize,
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{ItemCatalog, PlayerSkill, export, items::ITEM_METADATA_FILE, runtime_extraction};

pub(crate) mod binary;
mod coverage;
mod integrity;
pub(crate) mod references;

pub use binary::pack;
pub use coverage::coverage;
pub use integrity::{audit, validate};

const FORMAT_VERSION: u32 = 39;
const GENERATOR: &str = env!("TERA_CATALOG_GENERATOR");

/// Fails unless `directory` holds a catalog in the current format.
pub fn check_current(directory: &Path) -> io::Result<()> {
    require_current(directory)
}

pub(crate) fn require_current(directory: &Path) -> io::Result<()> {
    let manifest = integrity::read_manifest(directory).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "{}: no current runtime catalog ({error}). Generate one with `tera-datacenter extract` and `tera-datacenter catalog`",
                directory.display()
            ),
        )
    })?;
    if manifest.catalog_format_version != FORMAT_VERSION {
        return Err(integrity::invalid(format!(
            "{}: catalog format {} is outdated; regenerate it as format {FORMAT_VERSION}",
            directory.display(),
            manifest.catalog_format_version
        )));
    }
    Ok(())
}

pub(crate) fn check_runtime_encoding(directory: &Path) -> io::Result<()> {
    if binary::is_packed(directory)? {
        integrity::read_manifest(directory)?;
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(test, derive(Default))]
struct Manifest {
    catalog_format_version: u32,
    extraction_format_version: u32,
    datacenter_revision: u32,
    equipment_levels: usize,
    equipment_stats: usize,
    item_categories: usize,
    item_cooldowns: usize,
    class_skill_groups: usize,
    class_skill_grants: usize,
    player_skills: usize,
    player_template_skill_sets: usize,
    npc_skill_groups: usize,
    npc_attack_skills: usize,
    #[serde(flatten)]
    world_npcs: runtime_extraction::world_npcs::Counts,
    quests: usize,
    quest_tasks: usize,
    unsupported_quest_tasks: usize,
    work_objects: usize,
    work_object_locations: usize,
    quest_collections: usize,
    quest_collection_locations: usize,
    teleports: usize,
    shop_items: usize,
    item_use: usize,
    service_tables: BTreeMap<String, usize>,
    #[serde(default)]
    source_image_sha256: Option<String>,
    #[serde(default)]
    files: BTreeMap<String, integrity::FileIntegrity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generator: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    packed_from: BTreeMap<String, integrity::FileIntegrity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    packer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binary_format_version: Option<u32>,
}

fn write_template_skills(path: &Path, players: &[PlayerSkill]) -> io::Result<usize> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for skill in players.iter().filter(|skill| skill.skill_id % 100 == 0) {
        groups
            .entry(skill.template_id)
            .or_default()
            .push(skill.skill_id.to_string());
    }
    let mut out = BufWriter::new(fs::File::create_new(path)?);
    writeln!(out, "template_id\tskill_ids")?;
    for (template, ids) in &groups {
        writeln!(out, "{template}\t{}", ids.join(","))?;
    }
    out.flush()?;
    Ok(groups.len())
}

/// Projects the supported runtime tables from a full Rust extraction into a new directory.
pub fn generate(input: &Path, output: &Path) -> io::Result<()> {
    generate_with(input, output, GenerateOptions::default()).map(|_| ())
}

#[derive(Default)]
pub struct GenerateOptions<'a> {
    pub jobs: Option<NonZeroUsize>,
    pub reuse: Option<&'a Path>,
    pub binary: bool,
}

fn pool(jobs: Option<NonZeroUsize>) -> io::Result<rayon::ThreadPool> {
    let workers = jobs.map_or_else(
        || std::thread::available_parallelism().map_or(1, |count| count.get().min(4)),
        NonZeroUsize::get,
    );
    rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .map_err(io::Error::other)
}

/// Returns true when every table was reused from a previous catalog.
pub fn generate_with(
    input: &Path,
    output: &Path,
    options: GenerateOptions<'_>,
) -> io::Result<bool> {
    let (source, document) = export::read_image(input)?;
    let source_hash = integrity::sha256(&document.bytes);
    if let Some(previous) = options.reuse {
        let manifest = integrity::read_manifest(previous)?;
        let packed = binary::is_packed(previous)?;
        if manifest.catalog_format_version == FORMAT_VERSION
            && manifest.extraction_format_version == source.format_version
            && manifest.datacenter_revision == source.datacenter_revision
            && manifest.source_image_sha256.as_deref() == Some(&source_hash)
            && manifest.generator.as_deref() == Some(GENERATOR)
            && packed == options.binary
            && (!packed || manifest.packer.as_deref() == Some(GENERATOR))
        {
            fs::create_dir(output)?;
            for name in integrity::TABLE_FILES
                .iter()
                .copied()
                .chain(["catalog_manifest.json"])
            {
                fs::copy(
                    binary::path(previous, name, packed),
                    binary::path(output, name, packed),
                )?;
            }
            return Ok(true);
        }
    }

    pool(options.jobs)?.install(|| {
        if options.binary {
            let stage = tempfile::tempdir()?;
            let directory = stage.path().join("catalog");
            project(source, &document, source_hash, &directory)?;
            binary::pack_tables(&directory, output, options.reuse).map(|_| ())
        } else {
            project(source, &document, source_hash, output)
        }
    })?;
    Ok(false)
}

fn project(
    source: export::ImageMetadata,
    document: &crate::Document,
    source_hash: String,
    output: &Path,
) -> io::Result<()> {
    let (items, (combat_skills, (world_npcs, quest_tables))) = rayon::join(
        || {
            let mut items = ItemCatalog::default();
            runtime_extraction::item_data::ItemTables::read(document, &mut items)
                .map(|tables| (items, tables))
        },
        || {
            rayon::join(
                || runtime_extraction::combat_skills::read(document),
                || {
                    rayon::join(
                        || runtime_extraction::world_npcs::WorldNpcs::read(document),
                        || {
                            let collections =
                                runtime_extraction::quest_objects::collections(document)?;
                            let quests = runtime_extraction::quests::read(document, &collections)?;
                            let objects = runtime_extraction::quest_objects::QuestObjects::read(
                                document,
                                &quests,
                                collections,
                            )?;
                            Ok::<_, io::Error>((quests, objects))
                        },
                    )
                },
            )
        },
    );
    let (items, item_tables) = items?;
    let combat_skills = combat_skills?;
    let world_npcs = world_npcs?;
    let (quests, objects) = quest_tables?;
    let skills: BTreeMap<_, _> = runtime_extraction::skills(document)?.into_iter().collect();
    let (quest_tasks, unsupported_tasks) = runtime_extraction::quests::task_inventory(&quests);

    fs::create_dir(output)?;
    export::write_json(&output.join(ITEM_METADATA_FILE), &items)?;
    export::write_json(&output.join("equipment_stats.json"), &item_tables.equipment)?;
    export::write_json(&output.join("shop_items.json"), &item_tables.shop)?;
    export::write_json(&output.join("item_use.json"), &item_tables.item_use)?;
    export::write_json(&output.join("class_skills.json"), &skills)?;
    export::write_json(&output.join("player_skills.json"), &combat_skills.players)?;
    export::write_json(&output.join("npc_skills.json"), &combat_skills.npcs)?;
    let template_skill_sets =
        write_template_skills(&output.join("skills.tsv"), &combat_skills.players)?;
    let mut service_tables = BTreeMap::new();
    runtime_extraction::world_services::write(document, &world_npcs, output, &mut service_tables)?;
    runtime_extraction::character_services::write(document, output, &mut service_tables)?;
    let world_npcs = world_npcs.write(output)?;
    let quest_rows: Vec<_> = quests.values().collect();
    export::write_json(&output.join("quests.json"), &quest_rows)?;
    export::write_json(&output.join("unsupported_quests.json"), &unsupported_tasks)?;
    export::write_json(&output.join("work_objects.json"), &objects.work_objects)?;
    export::write_json(&output.join("quest_collections.json"), &objects.collections)?;
    export::write_json(&output.join("teleports.json"), &objects.teleports)?;
    export::write_json(
        &output.join("catalog_manifest.json"),
        &Manifest {
            catalog_format_version: FORMAT_VERSION,
            extraction_format_version: source.format_version,
            datacenter_revision: source.datacenter_revision,
            equipment_levels: items.equipment.len(),
            equipment_stats: item_tables.equipment.len(),
            item_categories: items.categories.len(),
            item_cooldowns: items.cooldowns.len(),
            class_skill_groups: skills.len(),
            class_skill_grants: skills.values().map(Vec::len).sum(),
            player_skills: combat_skills.players.len(),
            player_template_skill_sets: template_skill_sets,
            npc_skill_groups: combat_skills.npcs.len(),
            npc_attack_skills: combat_skills
                .npcs
                .iter()
                .map(|group| group.skills.len())
                .sum(),
            world_npcs,
            quests: quests.len(),
            quest_tasks,
            unsupported_quest_tasks: unsupported_tasks.len(),
            work_objects: objects.work_objects.len(),
            work_object_locations: objects.work_locations(),
            quest_collections: objects.collections.len(),
            quest_collection_locations: objects
                .collections
                .iter()
                .map(|row| row.locations.len())
                .sum(),
            teleports: objects.teleports.len(),
            shop_items: item_tables.shop.len(),
            item_use: item_tables.item_use.len(),
            service_tables: service_tables
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
            source_image_sha256: Some(source_hash),
            files: integrity::file_inventory(output, false)?,
            generator: Some(GENERATOR.to_owned()),
            packed_from: BTreeMap::new(),
            packer: None,
            binary_format_version: None,
        },
    )
}
