// SPDX-License-Identifier: AGPL-3.0-only
//! Terrain, collision and path graphs of every map as one set.
//!
//! [`build`] makes them map by map in a folder beside the catalog ([`staging`]). A map counts
//! once its files are whole and listed in the manifest, so a run that ended early goes on with
//! the next map. [`install`] moves the finished set into the catalog, or changes nothing. Until
//! then the catalog keeps what it had, and a server never sees half of a set.
//!
//! Two lock files beside the catalog keep processes apart: one is held by whoever builds or
//! installs, the other by every server that uses the catalog ([`hold`]).

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    ContinentGeometry, Control,
    client::{self, ClientMaps},
    ground::Ground,
    paths::PathGraph,
    read_continent,
};
use crate::catalog::BuildProgress;

/// Raise it when the same packages give other files, without a new file format.
const REVISION: u32 = 1;
/// The folders of a set, with one file per continent.
pub const PARTS: [&str; 3] = ["terrain", "collision", "paths"];
/// Lists the files of a set.
pub const MANIFEST: &str = "geometry.json";
/// Holds the set that [`install`] replaces until the new one is in place.
const ASIDE: &str = "geometry.old";
/// What the set of GF 115.02 takes on the disk, with some room to spare.
pub const DISK_SPACE: u64 = 3_000_000_000;

/// The format of the files this build writes and reads. The format of the catalog is another
/// one: changing it keeps the geometry.
pub fn format() -> String {
    let magic = |bytes: &[u8; 4]| String::from_utf8_lossy(bytes).into_owned();
    format!(
        "{REVISION}-{}-{}-{}",
        magic(super::MAGIC),
        magic(super::collision::MAGIC),
        magic(super::paths::MAGIC)
    )
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
struct Manifest {
    format: String,
    /// [`client::fingerprint`] of the packages it was made from.
    client: String,
    complete: bool,
    /// The finished continents with their files by part; none for one without ground.
    maps: BTreeMap<i32, BTreeMap<String, FileRecord>>,
    /// Packages that are no packages this code understands, by file name.
    skipped: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
struct FileRecord {
    bytes: u64,
    sha256: String,
}

impl Manifest {
    fn read(directory: &Path) -> io::Result<Self> {
        serde_json::from_slice(&fs::read(directory.join(MANIFEST))?).map_err(io::Error::other)
    }

    fn write(&self, directory: &Path) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        super::write_whole(&directory.join(MANIFEST), &text)
    }

    /// The listed files, with the continents they belong to.
    fn files(&self) -> impl Iterator<Item = (i32, PathBuf, &FileRecord)> {
        self.maps.iter().flat_map(|(&continent, parts)| {
            parts
                .iter()
                .map(move |(part, record)| (continent, relative(part, continent), record))
        })
    }

    fn matches(&self, client: &str) -> bool {
        self.format == format() && self.client == client
    }
}

fn relative(part: &str, continent: i32) -> PathBuf {
    Path::new(part).join(format!("{continent}.bin"))
}

/// What a catalog holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    /// No geometry.
    Missing,
    /// Files without a manifest, from the commands `terrain` and `paths`.
    Unlisted,
    /// Made in another format or from another client.
    Outdated,
    /// Files are missing or have another size than they were written with.
    Damaged,
    Current,
}

/// Looks at the geometry of a catalog without reading the files. `client` is the
/// [`client::fingerprint`] it has to come from, when known.
pub fn installed(catalog: &Path, client: Option<&str>) -> Installed {
    if !catalog.join(MANIFEST).exists() {
        return if PARTS.iter().any(|part| catalog.join(part).is_dir()) {
            Installed::Unlisted
        } else {
            Installed::Missing
        };
    }
    let Ok(manifest) = Manifest::read(catalog) else {
        return Installed::Damaged;
    };
    if manifest.format != format() || client.is_some_and(|client| client != manifest.client) {
        return Installed::Outdated;
    }
    let whole = manifest.files().all(|(_, file, record)| {
        fs::metadata(catalog.join(file)).is_ok_and(|found| found.len() == record.bytes)
    });
    if whole {
        Installed::Current
    } else {
        Installed::Damaged
    }
}

/// Where the set for `catalog` is built: a folder beside it, which a catalog build leaves alone.
pub fn staging(catalog: &Path) -> PathBuf {
    beside(catalog, ".geometry")
}

/// Whether `staging` holds a finished set in the current format that waits for [`install`].
pub fn finished(staging: &Path) -> bool {
    Manifest::read(staging).is_ok_and(|manifest| manifest.complete && manifest.format == format())
}

/// What the files in `staging` take on the disk.
pub fn staged_bytes(staging: &Path) -> u64 {
    fn sum(directory: &Path) -> u64 {
        let entries = fs::read_dir(directory).into_iter().flatten().flatten();
        entries
            .map(|entry| match entry.metadata() {
                Ok(found) if found.is_dir() => sum(&entry.path()),
                Ok(found) => found.len(),
                Err(_) => 0,
            })
            .sum()
    }
    if is_staging(staging).unwrap_or(false) {
        sum(staging)
    } else {
        0
    }
}

/// Whether a folder is empty or one that [`build`] made: it holds nothing else, and one of the
/// files that only a build writes.
fn is_staging(directory: &Path) -> io::Result<bool> {
    let temporary = Path::new(MANIFEST).with_extension("tmp");
    let marks = [MANIFEST, ASIDE, &temporary.to_string_lossy()].map(str::to_owned);
    let (mut empty, mut marked) = (true, false);
    for entry in fs::read_dir(directory)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        empty = false;
        if marks.contains(&name) {
            marked = true;
        } else if !PARTS.contains(&name.as_str()) {
            return Ok(false);
        }
    }
    Ok(empty || marked)
}

/// Deletes `staging`, unless somebody else keeps something there.
fn clear(staging: &Path) -> io::Result<()> {
    if !staging.exists() {
        return Ok(());
    }
    if !is_staging(staging)? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "{} holds other files; move them away, it is needed for the build",
                staging.display()
            ),
        ));
    }
    fs::remove_dir_all(staging)
}

/// Gives up an unfinished or finished set that is not installed.
pub fn discard(staging: &Path) -> io::Result<()> {
    let _lock = lock_build(staging)?;
    clear(staging)
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

fn open_lock(path: &Path) -> io::Result<fs::File> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

fn try_lock(path: &Path, busy: &str) -> io::Result<fs::File> {
    let lock = open_lock(path)?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(fs::TryLockError::WouldBlock) => Err(io::Error::new(io::ErrorKind::ResourceBusy, busy)),
        Err(fs::TryLockError::Error(error)) => Err(error),
    }
}

/// Only one process builds or installs a set at a time.
fn lock_build(staging: &Path) -> io::Result<fs::File> {
    try_lock(
        &beside(staging, ".lock"),
        "another launcher or command is building it",
    )
}

/// A server holds the returned file while it uses the geometry of `catalog`, so that nobody
/// installs another set meanwhile. Waits for an installation under way.
pub fn hold(catalog: &Path) -> io::Result<fs::File> {
    let lock = open_lock(&beside(catalog, ".server.lock"))?;
    lock.lock_shared()?;
    Ok(lock)
}

/// Tries again for a second, for files that a virus scanner or a backup holds for a moment.
pub(super) fn patiently<T>(work: impl Fn() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..5 {
        match work() {
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy
                ) || error.raw_os_error() == Some(SHARING_VIOLATION) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            result => return result,
        }
    }
    work()
}

/// Windows: another program has the file open.
const SHARING_VIOLATION: i32 = 32;

/// Reads an unfinished set and keeps the maps whose files are still what was written. A set of
/// another format or client is deleted.
fn resume(staging: &Path, client: &str) -> io::Result<Manifest> {
    let fresh = Manifest {
        format: format(),
        client: client.to_owned(),
        ..Default::default()
    };
    if !staging.exists() {
        return Ok(fresh);
    }
    let Some(mut manifest) = Manifest::read(staging)
        .ok()
        .filter(|manifest| manifest.matches(client))
    else {
        clear(staging)?;
        return Ok(fresh);
    };
    let broken: Vec<i32> = manifest
        .files()
        .filter(|(_, file, record)| {
            !fs::read(staging.join(file)).is_ok_and(|bytes| record_of(&bytes) == **record)
        })
        .map(|(continent, _, _)| continent)
        .collect();
    for continent in broken {
        manifest.maps.remove(&continent);
        manifest.complete = false;
    }
    Ok(manifest)
}

fn record_of(bytes: &[u8]) -> FileRecord {
    FileRecord {
        bytes: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    }
}

/// Builds the set of the client with this DataCenter and these map packages in `staging`, going
/// on from an earlier run that ended early. A package that cannot be read ends the run; one
/// whose contents make no sense is left out. Returns the names of the latter.
pub fn build(
    datacenter: &Path,
    maps: &Path,
    staging: &Path,
    control: &Control<'_>,
    on_progress: &(dyn Fn(BuildProgress) + Sync),
) -> io::Result<Vec<String>> {
    let run = || {
        let _lock = lock_build(staging)?;
        build_set(datacenter, maps, staging, control, on_progress)
    };
    run().map_err(|error| {
        if error.kind() == io::ErrorKind::StorageFull {
            io::Error::new(error.kind(), "the disk is full")
        } else {
            error
        }
    })
}

fn build_set(
    datacenter: &Path,
    maps: &Path,
    staging: &Path,
    control: &Control<'_>,
    on_progress: &(dyn Fn(BuildProgress) + Sync),
) -> io::Result<Vec<String>> {
    on_progress(BuildProgress::new("Looking at the maps...", 0));
    let packages = client::packages_in(maps)?;
    let manifest = resume(staging, &client::fingerprint_of(&packages)?)?;
    if manifest.complete {
        return Ok(manifest.skipped);
    }
    control.check()?;
    let client = ClientMaps::open(datacenter, packages)?;
    // A map takes about as long as its packages are large.
    let mut todo = Vec::new();
    for continent in client.continents() {
        control.check()?;
        let areas = client.areas(continent)?;
        let packages = areas.iter().flat_map(|(_, packages)| packages);
        let bytes = packages.map(|package| fs::metadata(package).map_or(0, |found| found.len()));
        todo.push((continent, bytes.sum(), areas));
    }
    let read = |areas: &Areas, on_package: &(dyn Fn(usize) + Sync)| {
        read_continent(areas, client.zones(), control, on_package)
    };
    let same = || client::fingerprint(maps);
    build_maps(
        manifest,
        todo,
        staging,
        (&read, &same),
        control,
        on_progress,
    )
}

/// The packages of each area of a map.
type Areas = Vec<(String, Vec<PathBuf>)>;
/// Reads the geometry of a map and tells how many of its packages are done.
type ReadMap<'a> = dyn Fn(&Areas, &(dyn Fn(usize) + Sync)) -> io::Result<ContinentGeometry> + 'a;

/// Builds the maps (with their weights in the progress) that `manifest` does not list yet. At
/// the end `fingerprint` has to be the one of the start: a client that is moved, updated or
/// still copied meanwhile gives no set.
fn build_maps(
    mut manifest: Manifest,
    maps: Vec<(i32, u64, Areas)>,
    staging: &Path,
    (read, fingerprint): (&ReadMap<'_>, &dyn Fn() -> io::Result<String>),
    control: &Control<'_>,
    on_progress: &(dyn Fn(BuildProgress) + Sync),
) -> io::Result<Vec<String>> {
    // The manifest comes first: it marks the folder as one of a build.
    fs::create_dir_all(staging)?;
    manifest.write(staging)?;
    for part in PARTS {
        fs::create_dir_all(staging.join(part))?;
    }
    let count = maps.len();
    let total = maps.iter().map(|(_, weight, _)| weight).sum::<u64>().max(1);
    let (known, todo): (Vec<_>, Vec<_>) = maps
        .into_iter()
        .partition(|(continent, ..)| manifest.maps.contains_key(continent));
    let mut done: u64 = known.iter().map(|(_, weight, _)| weight).sum();
    for (continent, weight, areas) in todo {
        let stage = format!("Map {} of {count}", manifest.maps.len() + 1);
        // Of a thousand steps, reading the packages takes a quarter and the path graph the rest.
        let shown = AtomicU64::new(0);
        let report = |step: usize| {
            let step = shown
                .fetch_max(step as u64, Ordering::Relaxed)
                .max(step as u64);
            let percent = (done + weight * step / 1_000) * 100 / total;
            on_progress(BuildProgress::new(stage.clone(), percent.min(99) as u8));
        };
        let packages: usize = areas.iter().map(|(_, packages)| packages.len()).sum();
        let geometry = read(&areas, &|read| report(read * 250 / packages.max(1)))?;
        let graph = PathGraph::build(
            Ground {
                terrain: (!geometry.terrain.tiles().is_empty()).then_some(&geometry.terrain),
                collision: geometry.collision.as_ref(),
            },
            control,
            &|chunk, chunks| report(250 + chunk * 750 / chunks.max(1)),
        )?;
        let mut files = BTreeMap::new();
        let mut keep = |part: &str, bytes: Option<Vec<u8>>| -> io::Result<()> {
            let file = staging.join(relative(part, continent));
            let Some(bytes) = bytes else {
                return match fs::remove_file(file) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                    _ => Ok(()),
                };
            };
            super::write_whole(&file, &bytes)?;
            files.insert(part.to_owned(), record_of(&bytes));
            Ok(())
        };
        let terrain = &geometry.terrain;
        keep(
            "terrain",
            (!terrain.tiles().is_empty()).then(|| terrain.encode()),
        )?;
        keep(
            "collision",
            geometry.collision.as_ref().map(|found| found.encode()),
        )?;
        keep("paths", (!graph.is_empty()).then(|| graph.encode()))?;
        manifest.maps.insert(continent, files);
        for package in geometry.skipped {
            let name = package.file_name().unwrap_or_default().to_string_lossy();
            if !manifest.skipped.iter().any(|known| *known == name) {
                manifest.skipped.push(name.into_owned());
            }
        }
        manifest.write(staging)?;
        done += weight;
    }
    if fingerprint()? != manifest.client {
        return Err(io::Error::other(
            "the client's map packages changed during the build",
        ));
    }
    manifest.complete = true;
    manifest.write(staging)?;
    on_progress(BuildProgress::new("Finished", 100));
    Ok(manifest.skipped)
}

/// Moves a finished set into the catalog in place of what it had, which comes back if anything
/// fails. No server may use the catalog ([`hold`]). Ended early by a crash, it goes on where it
/// was at the next call.
pub fn install(staging: &Path, catalog: &Path) -> io::Result<()> {
    let _build = lock_build(staging)?;
    let _server = try_lock(
        &beside(catalog, ".server.lock"),
        "a server is using the geometry; stop it first",
    )?;
    if !finished(staging) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "there is no finished geometry to install",
        ));
    }
    fs::create_dir_all(catalog)?;
    for part in PARTS {
        only_geometry(&catalog.join(part))?;
    }
    let aside = staging.join(ASIDE);
    fs::create_dir_all(&aside)?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    if let Err(error) = exchange(staging, catalog, &aside, &mut moved) {
        for (from, to) in moved.iter().rev() {
            patiently(|| fs::rename(to, from)).map_err(|back| {
                io::Error::other(format!(
                    "{error}. Could not move {} back: {back}",
                    from.display()
                ))
            })?;
        }
        return Err(error);
    }
    clear(staging)
}

/// The moves of [`install`], each noted in `moved`: the old set aside with its manifest first,
/// the new one in with its manifest last. What an earlier call moved is no longer in `staging`.
fn exchange(
    staging: &Path,
    catalog: &Path,
    aside: &Path,
    moved: &mut Vec<(PathBuf, PathBuf)>,
) -> io::Result<()> {
    let mut step = |from: PathBuf, to: PathBuf| -> io::Result<()> {
        patiently(|| fs::rename(&from, &to)).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("cannot move {}: {error}", from.display()),
            )
        })?;
        moved.push((from, to));
        Ok(())
    };
    for name in [MANIFEST].iter().chain(&PARTS) {
        if staging.join(name).exists() && catalog.join(name).exists() {
            step(catalog.join(name), aside.join(name))?;
        }
    }
    for name in PARTS.iter().chain(&[MANIFEST]) {
        if staging.join(name).exists() {
            step(staging.join(name), catalog.join(name))?;
        }
    }
    Ok(())
}

/// Refuses a folder with anything but continents in it: it is not one of a catalog.
fn only_geometry(part: &Path) -> io::Result<()> {
    if !part.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(part)? {
        let path = entry?.path();
        let ours = path
            .extension()
            .is_some_and(|extension| extension == "bin" || extension == "tmp");
        if !ours {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} is no geometry; move it away", path.display()),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::{ContinentTerrain, ground::tests::fixture};
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    /// Builds two maps, 5 with a floor and 6 without anything; returns how many were read.
    fn run(staging: &Path, client: &str, stop_at: usize) -> (io::Result<Vec<String>>, usize) {
        let (reads, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
        let control = Control {
            jobs: 2,
            cancel: &stop,
            on_thread: &|| {},
        };
        let maps = [5, 6].map(|id| (id, 10, vec![(id.to_string(), Vec::new())]));
        let read = |areas: &Areas, _: &(dyn Fn(usize) + Sync)| {
            if reads.fetch_add(1, Ordering::Relaxed) + 1 == stop_at {
                stop.store(true, Ordering::Relaxed);
            }
            control.check()?;
            let floor = areas[0].0 == "5";
            Ok(ContinentGeometry {
                terrain: ContinentTerrain::default(),
                collision: floor.then(fixture),
                skipped: if floor {
                    vec!["maps/Torn.gmp".into()]
                } else {
                    Vec::new()
                },
            })
        };
        let manifest = resume(staging, client).unwrap();
        let same = || Ok(client.to_owned());
        let result = build_maps(
            manifest,
            maps.into(),
            staging,
            (&read, &same),
            &control,
            &|_| {},
        );
        (result, reads.into_inner())
    }

    #[test]
    fn a_stopped_build_goes_on_with_the_next_map() {
        let directory = tempfile::tempdir().unwrap();
        let catalog = directory.path().join("game_data");
        let staging = staging(&catalog);
        let (stopped, _) = run(&staging, "client", 2);
        assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(!finished(&staging) && staged_bytes(&staging) > 0);
        assert!(install(&staging, &catalog).is_err() && !catalog.exists());

        let (skipped, reads) = run(&staging, "client", 0);
        assert_eq!((skipped.unwrap(), reads), (vec!["Torn.gmp".into()], 1));
        assert!(finished(&staging));

        // It replaces what the catalog has, and only the geometry.
        fs::create_dir_all(catalog.join("terrain")).unwrap();
        fs::write(catalog.join("terrain/9.bin"), "old").unwrap();
        fs::write(catalog.join("npcs.tsv"), "npcs").unwrap();
        assert_eq!(installed(&catalog, None), Installed::Unlisted);
        // As if a crash had ended an earlier call after its first folder.
        fs::create_dir(staging.join(ASIDE)).unwrap();
        fs::rename(catalog.join("terrain"), staging.join(ASIDE).join("terrain")).unwrap();
        fs::rename(staging.join("terrain"), catalog.join("terrain")).unwrap();
        install(&staging, &catalog).unwrap();
        assert!(!staging.exists() && catalog.join("npcs.tsv").exists());
        assert_eq!(installed(&catalog, Some("client")), Installed::Current);
        assert!(PathGraph::read(&catalog.join("paths/5.bin")).is_ok());

        assert_eq!(installed(&catalog, Some("newer")), Installed::Outdated);
        fs::write(catalog.join("paths/5.bin"), "torn").unwrap();
        assert_eq!(installed(&catalog, Some("client")), Installed::Damaged);
    }

    #[test]
    fn a_broken_file_builds_only_its_map_again() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(run(directory.path(), "client", 0).1, 2);
        assert_eq!(run(directory.path(), "client", 0).1, 0);
        // The same size with other content, as after a power failure.
        let file = directory.path().join("paths/5.bin");
        let whole = fs::read(&file).unwrap();
        fs::write(&file, vec![0; whole.len()]).unwrap();
        assert_eq!(run(directory.path(), "client", 0).1, 1);
        assert_eq!(fs::read(&file).unwrap(), whole);
    }

    #[test]
    fn another_client_or_format_starts_over() {
        let directory = tempfile::tempdir().unwrap();
        run(directory.path(), "client", 0).0.unwrap();
        assert_eq!(run(directory.path(), "newer client", 0).1, 2);
        let mut manifest = Manifest::read(directory.path()).unwrap();
        manifest.format = "0-old".into();
        manifest.write(directory.path()).unwrap();
        assert!(!finished(directory.path()));
        assert_eq!(installed(directory.path(), None), Installed::Outdated);
        assert_eq!(run(directory.path(), "newer client", 0).1, 2);
        fs::write(directory.path().join(MANIFEST), "{").unwrap();
        assert_eq!(run(directory.path(), "newer client", 0).1, 2);
    }

    #[test]
    fn a_folder_without_packages_is_no_client() {
        let directory = tempfile::tempdir().unwrap();
        for maps in [
            directory.path().to_owned(),
            directory.path().join("missing"),
        ] {
            let error = client::fingerprint(&maps).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
        }
        let package = directory.path().join("A_P.gmp");
        fs::write(&package, "one").unwrap();
        let before = client::fingerprint(directory.path()).unwrap();
        assert_eq!(client::fingerprint(directory.path()).unwrap(), before);
        fs::write(&package, "other").unwrap();
        assert_ne!(client::fingerprint(directory.path()).unwrap(), before);
    }

    /// Everything below a folder, by its path from there.
    fn contents(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut pending = vec![directory.to_owned()];
        while let Some(next) = pending.pop() {
            for entry in fs::read_dir(next).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let name = path.strip_prefix(directory).unwrap().to_owned();
                    found.insert(name, fs::read(path).unwrap());
                }
            }
        }
        found
    }

    #[test]
    fn an_install_that_fails_changes_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let catalog = directory.path().join("game_data");
        let staging = staging(&catalog);
        run(&staging, "old client", 0).0.unwrap();
        install(&staging, &catalog).unwrap();
        run(&staging, "client", 0).0.unwrap();
        let before = contents(&catalog);

        // The last folder cannot be moved aside after the others were.
        let obstacle = staging.join(ASIDE).join("paths");
        fs::create_dir_all(obstacle.join("full")).unwrap();
        assert!(install(&staging, &catalog).is_err());
        assert_eq!(contents(&catalog), before);
        assert_eq!(installed(&catalog, Some("old client")), Installed::Current);

        // A server that runs keeps its set, and a second build stays out.
        fs::remove_dir_all(staging.join(ASIDE)).unwrap();
        let server = hold(&catalog).unwrap();
        let busy = install(&staging, &catalog).unwrap_err();
        assert_eq!(busy.kind(), io::ErrorKind::ResourceBusy);
        drop(server);
        let build = lock_build(&staging).unwrap();
        for busy in [install(&staging, &catalog), discard(&staging)] {
            assert_eq!(busy.unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        }
        drop(build);
        assert_eq!(contents(&catalog), before);
        install(&staging, &catalog).unwrap();
        assert_eq!(installed(&catalog, Some("client")), Installed::Current);
        assert!(!staging.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_program_holds_keeps_the_old_set() {
        let directory = tempfile::tempdir().unwrap();
        let catalog = directory.path().join("game_data");
        let staging = staging(&catalog);
        run(&staging, "old client", 0).0.unwrap();
        install(&staging, &catalog).unwrap();
        run(&staging, "client", 0).0.unwrap();
        let held = fs::File::open(catalog.join("paths/5.bin")).unwrap();
        assert!(install(&staging, &catalog).is_err());
        assert_eq!(installed(&catalog, Some("old client")), Installed::Current);
        drop(held);
        install(&staging, &catalog).unwrap();
    }

    #[test]
    fn folders_of_others_are_left_alone() {
        let directory = tempfile::tempdir().unwrap();
        let foreign = directory.path().join("notes.geometry");
        for name in ["paths", "photos"] {
            fs::create_dir_all(foreign.join(name)).unwrap();
        }
        fs::write(foreign.join("geometry.json"), "mine").unwrap();
        assert_eq!(staged_bytes(&foreign), 0);
        assert!(discard(&foreign).is_err() && resume(&foreign, "client").is_err());
        fs::remove_dir(foreign.join("photos")).unwrap();
        fs::remove_file(foreign.join("geometry.json")).unwrap();
        assert!(discard(&foreign).is_err() && foreign.join("paths").exists());

        // A catalog folder with other files is not replaced either.
        let catalog = directory.path().join("game_data");
        let staging = staging(&catalog);
        run(&staging, "client", 0).0.unwrap();
        fs::create_dir_all(catalog.join("paths")).unwrap();
        fs::write(catalog.join("paths/diary.txt"), "mine").unwrap();
        assert!(install(&staging, &catalog).is_err());
        assert!(catalog.join("paths/diary.txt").exists());
        assert!(staged_bytes(&staging) > 0);
        discard(&staging).unwrap();
        assert!(!staging.exists());
        discard(&staging).unwrap();
    }

    #[test]
    fn a_client_that_disappears_ends_the_build() {
        let directory = tempfile::tempdir().unwrap();
        let maps = directory.path().join("maps");
        fs::create_dir(&maps).unwrap();
        let package = maps.join("A_P.gmp");
        fs::write(&package, "no package").unwrap();
        let (stop, staging) = (AtomicBool::new(false), directory.path().join("staging"));
        let control = Control {
            jobs: 2,
            cancel: &stop,
            on_thread: &|| {},
        };
        let zones = crate::terrain::AreaZones::default();
        let areas = vec![("A_P".to_owned(), vec![package.clone()])];
        let read = |areas: &Areas, on_package: &(dyn Fn(usize) + Sync)| {
            read_continent(areas, &zones, &control, on_package)
        };
        let before = client::fingerprint(&maps).unwrap();
        let build = |areas: &Areas| {
            let manifest = resume(&staging, &before).unwrap();
            let same = || client::fingerprint(&maps);
            let maps = vec![(5, 1, areas.clone())];
            build_maps(manifest, maps, &staging, (&read, &same), &control, &|_| {})
        };
        // A package that is gone is not an empty one.
        let mut more = areas.clone();
        more[0].1.push(maps.join("B_P.gmp"));
        assert_eq!(build(&more).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(Manifest::read(&staging).unwrap().maps.is_empty());
        // One that is there but makes no sense is left out; a client that changed meanwhile
        // gives no finished set.
        fs::write(maps.join("C_P.gmp"), "new").unwrap();
        assert!(build(&areas).is_err() && !finished(&staging));
        fs::remove_file(maps.join("C_P.gmp")).unwrap();
        assert_eq!(build(&areas).unwrap(), ["A_P.gmp"]);
        assert!(finished(&staging));
    }
}
