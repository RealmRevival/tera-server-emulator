// SPDX-License-Identifier: AGPL-3.0-only
use parking_lot::Mutex;

use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const MAX_ENTRIES: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerReason {
    MissingDefinition,
    MissingStageDurations,
    MissingAttackRange,
    EstimatedDamage,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[expect(clippy::enum_variant_names, reason = "the names appear in the report")]
pub enum NpcReason {
    MissingAttackDefinition,
    MissingHitDelay,
    MissingAttackRange,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TravelReason {
    MissingDestination,
    RetainedHeading,
    /// The departure script has no `playingTime`, so travel waits the default length.
    MissingScriptLength,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "area", rename_all = "snake_case")]
pub enum Fallback {
    PlayerSkill {
        template_id: u32,
        skill_id: u32,
        reason: PlayerReason,
    },
    NpcAttack {
        hunting_zone_id: u16,
        template_id: u32,
        skill_id: u32,
        reason: NpcReason,
    },
    QuestTeleport {
        quest_id: i32,
        task_id: i32,
        reason: TravelReason,
    },
    WorkObjectTeleport {
        quest_id: i32,
        work_object_id: i32,
        teleport_id: i32,
        reason: TravelReason,
    },
}

#[derive(Default)]
struct Counts {
    entries: BTreeMap<Fallback, u64>,
    events_without_entry: u64,
}

#[derive(Default)]
pub struct Usage(Mutex<Counts>);

#[derive(Serialize)]
struct Entry {
    #[serde(flatten)]
    fallback: Fallback,
    uses: u64,
}

#[derive(Serialize)]
struct Report {
    format_version: u32,
    events_without_entry: u64,
    entries: Vec<Entry>,
}

impl Usage {
    pub fn record(&self, fallback: Fallback) {
        let mut counts = self.0.lock();
        if let Some(uses) = counts.entries.get_mut(&fallback) {
            *uses = uses.saturating_add(1);
        } else if counts.entries.len() < MAX_ENTRIES {
            counts.entries.insert(fallback, 1);
        } else {
            counts.events_without_entry = counts.events_without_entry.saturating_add(1);
        }
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let report = {
            let counts = self.0.lock();
            Report {
                format_version: 1,
                events_without_entry: counts.events_without_entry,
                entries: counts
                    .entries
                    .iter()
                    .map(|(&fallback, &uses)| Entry { fallback, uses })
                    .collect(),
            }
        };
        let parent = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        {
            let mut out = BufWriter::new(file.as_file_mut());
            serde_json::to_writer_pretty(&mut out, &report)?;
            writeln!(out)?;
            out.flush()?;
        }
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    }
}

pub async fn save(path: PathBuf, usage: Arc<Usage>) {
    match tokio::task::spawn_blocking(move || usage.write(&path)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::error!("Failed to write fallback usage report: {error}"),
        Err(error) => tracing::error!("Fallback report task failed: {error}"),
    }
}
