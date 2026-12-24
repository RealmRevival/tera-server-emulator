// SPDX-License-Identifier: AGPL-3.0-only
use parking_lot::Mutex;

use std::{
    io::{self, BufWriter, Write},
    path::Path,
};
use tokio::time::Instant;

use crate::{npcs::WorldSpace, party::CopyKind};

const CAPACITY: usize = 65_536;

pub(crate) struct Trace {
    epoch: Instant,
    samples: Mutex<(Vec<Sample>, usize)>,
}

pub(crate) struct Sample {
    pub event: &'static str,
    pub space: Option<WorldSpace>,
    pub due: Instant,
    pub dispatch: Instant,
    pub applied: Instant,
}

impl Trace {
    pub fn new() -> Self {
        Self {
            epoch: Instant::now(),
            samples: Mutex::new((Vec::with_capacity(CAPACITY), 0)),
        }
    }

    pub fn record(&self, sample: Sample) {
        let mut state = self.samples.lock();
        if state.0.len() < CAPACITY {
            state.0.push(sample);
        } else {
            state.1 = state.1.saturating_add(1);
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let (samples, dropped) = &*self.samples.lock();
        let directory = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        {
            let mut out = BufWriter::new(file.as_file_mut());
            writeln!(out, "event,scope,zone,due_us,dispatch_us,applied_us")?;
            let elapsed = |at: Instant| at.saturating_duration_since(self.epoch).as_micros();
            for sample in samples {
                let (scope, zone) = match sample.space {
                    Some(WorldSpace::Shared(zone)) => ("shared", zone),
                    Some(WorldSpace::Copy(zone, copy)) => match copy.kind {
                        CopyKind::Private => ("solo", zone),
                        CopyKind::Party | CopyKind::Matched => ("party", zone),
                        CopyKind::Battleground => ("battleground", zone),
                    },
                    None => ("global", 0),
                };
                writeln!(
                    out,
                    "{},{scope},{zone},{},{},{}",
                    sample.event,
                    elapsed(sample.due),
                    elapsed(sample.dispatch),
                    elapsed(sample.applied)
                )?;
            }
            writeln!(out, "dropped,global,0,0,0,{dropped}")?;
            out.flush()?;
        }
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    }
}
