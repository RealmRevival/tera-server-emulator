// SPDX-License-Identifier: AGPL-3.0-only
//! How much memory the runtime catalog takes: `memory [catalog directory]`.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

use tera_datacenter::{CombatCatalog, RuntimeCatalog, terrain::WorldTerrain};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(size: usize) {
    PEAK.fetch_max(LIVE.fetch_add(size, Relaxed) + size, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grow(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(block, layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        grow(size);
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.realloc(block, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn measure<T>(name: &str, load: impl FnOnce() -> T) -> T {
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let started = Instant::now();
    let value = load();
    let mib = |bytes: usize| bytes.saturating_sub(before) as f64 / f64::from(1 << 20);
    println!(
        "{name}: {:.1} MiB kept, {:.1} MiB at most, {} ms",
        mib(LIVE.load(Relaxed)),
        mib(PEAK.load(Relaxed)),
        started.elapsed().as_millis()
    );
    value
}

fn main() -> std::io::Result<()> {
    let directory = std::env::args_os().nth(1);
    let directory = directory.map_or_else(|| "data/game_data".into(), PathBuf::from);
    drop(measure("combat", || CombatCatalog::from_cache(&directory))?);
    let mut catalog = measure("catalog", || RuntimeCatalog::load(&directory))?;
    measure("world content", || catalog.load_embedded_world_content())?;
    drop(measure("terrain", || WorldTerrain::load(&directory))?);
    Ok(())
}
