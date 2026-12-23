// SPDX-License-Identifier: AGPL-3.0-only
//! Terrain, collision and NPC paths for the launcher's own catalog, built from the client's map
//! packages in the background. The server runs without them and takes them up at its next start.

use std::{
    fs, io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::atomic::AtomicBool,
};

use tera_datacenter::{
    catalog::BuildProgress,
    terrain::{
        Control, client,
        geometry::{self, Installed},
    },
};

use crate::release::CATALOG;

/// What the launcher shows about the geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    /// Nothing built, and nobody at it.
    #[default]
    Missing,
    /// The catalog holds a set, checked against the client only when the server starts.
    Installed,
    Building(BuildProgress),
    /// Built, and installed when the local server starts again.
    Finished,
    /// The player stopped it.
    Stopped,
    Failed(String),
}

impl State {
    pub fn text(&self) -> String {
        let detail = match self {
            Self::Missing => "not built yet".into(),
            Self::Installed => "ready".into(),
            Self::Building(progress) => format!("{}%  {}", progress.percent, progress.stage),
            Self::Finished => "ready from the next server start".into(),
            Self::Stopped => "stopped".into(),
            Self::Failed(error) => error.clone(),
        };
        format!("Terrain and walls: {detail}")
    }

    /// Whether what a build has left beside the catalog is of no use as things are.
    pub fn abandoned(&self) -> bool {
        !matches!(self, Self::Building(_) | Self::Finished)
    }

    /// The label of the button beside the text, if there is something to do.
    pub fn action(&self) -> Option<&'static str> {
        match self {
            Self::Missing => Some("Build"),
            Self::Building(_) => Some("Stop"),
            Self::Stopped => Some("Continue"),
            Self::Failed(_) => Some("Try again"),
            Self::Installed | Self::Finished => None,
        }
    }
}

/// How a run ended well.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The catalog already holds the set of this client.
    Current,
    /// A set waits for the next server start. Lists the packages that make no sense.
    Finished(Vec<String>),
    Stopped,
}

/// Whether a server on this catalog finds geometry.
pub fn present(catalog: &Path) -> bool {
    geometry::installed(catalog, None) != Installed::Missing
}

/// Puts a finished set into the catalog; call it while no server runs. Returns whether there
/// was one.
pub fn install_finished(root: &Path) -> io::Result<bool> {
    let catalog = root.join(CATALOG);
    let staging = geometry::staging(&catalog);
    if !geometry::finished(&staging) {
        return Ok(false);
    }
    geometry::install(&staging, &catalog)?;
    Ok(true)
}

/// What an unfinished build keeps on the disk, as the player reads it; `None` for nothing.
pub fn kept(root: &Path) -> Option<String> {
    let bytes = geometry::staged_bytes(&geometry::staging(&root.join(CATALOG)));
    // The manifest alone is not worth a button.
    (bytes >= 1_000_000).then(|| gigabytes(bytes))
}

/// Deletes what an unfinished build keeps.
pub fn discard(root: &Path) -> io::Result<()> {
    geometry::discard(&geometry::staging(&root.join(CATALOG)))
}

/// Builds the set of this client unless the catalog holds it, going on where an earlier run
/// ended. `free_space` tells how many bytes the disk of a folder has left. The error is for the
/// player.
pub fn prepare(
    root: &Path,
    datacenter: Option<&Path>,
    free_space: &dyn Fn(&Path) -> io::Result<u64>,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(BuildProgress) + Sync),
) -> Result<Outcome, String> {
    let datacenter = datacenter.ok_or("set the client (TERA.exe) first")?;
    let run = || -> io::Result<Outcome> {
        let data = root.join("data");
        fs::create_dir_all(&data)?;
        let maps = client::maps_beside(datacenter);
        let fingerprint = client::fingerprint(&maps)?;
        let catalog = root.join(CATALOG);
        if geometry::installed(&catalog, Some(&fingerprint)) == Installed::Current {
            // What a crash during the installation left, or a build of another client.
            let _ = discard(root);
            return Ok(Outcome::Current);
        }
        let staging = geometry::staging(&catalog);
        let needed = geometry::DISK_SPACE.saturating_sub(geometry::staged_bytes(&staging));
        let free = free_space(&data)?;
        if !geometry::finished(&staging) && free < needed {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                format!(
                    "the disk needs {} of free space and has {}",
                    gigabytes(needed),
                    gigabytes(free)
                ),
            ));
        }
        let control = Control {
            jobs: background_jobs(),
            cancel,
            on_thread: &yield_to_the_game,
        };
        geometry::build(datacenter, &maps, &staging, &control, on_progress).map(Outcome::Finished)
    };
    // A package this code cannot cope with must not take the launcher down.
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(outcome)) => Ok(outcome),
        Ok(Err(error)) if error.kind() == io::ErrorKind::Interrupted => Ok(Outcome::Stopped),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("the build failed unexpectedly".into()),
    }
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// Half of the processor stays free for the game and the server.
fn background_jobs() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| (cores.get() / 2).max(1))
}

fn yield_to_the_game() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: the pseudo handle of the current thread is always valid.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

/// The bytes the user may still write on the disk of `directory`.
pub fn free_space(directory: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: the path ends with a zero, and the unused results may be null.
    let found = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if found == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(free)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// An install folder and a client with one map package, which no test gets to read.
    fn setup() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let game = directory.path().join("client/S1Game");
        let maps = game.join("CookedPC/Art_Data/Maps");
        fs::create_dir_all(&maps).unwrap();
        fs::create_dir_all(game.join("S1Data")).unwrap();
        fs::write(maps.join("AEN_P.gmp"), "package").unwrap();
        let datacenter = game.join("S1Data/DataCenter_Final_EUR.dat");
        fs::write(&datacenter, "data").unwrap();
        (directory, datacenter)
    }

    fn write_set(directory: &Path, datacenter: &Path, format: &str) {
        fs::create_dir_all(directory.join("terrain")).unwrap();
        fs::write(directory.join("terrain/5.bin"), format).unwrap();
        let client = client::fingerprint(&client::maps_beside(datacenter)).unwrap();
        fs::write(
            directory.join(geometry::MANIFEST),
            format!(
                r#"{{"format":"{format}","client":"{client}","complete":true,"maps":{{}},"skipped":[]}}"#
            ),
        )
        .unwrap();
    }

    fn run(
        root: &Path,
        datacenter: Option<&Path>,
        free: u64,
        stop: bool,
    ) -> Result<Outcome, String> {
        prepare(
            root,
            datacenter,
            &|_| Ok(free),
            &AtomicBool::new(stop),
            &|_| {},
        )
    }

    #[test]
    fn a_missing_client_or_a_full_disk_is_explained() {
        let (directory, datacenter) = setup();
        let root = directory.path();
        let without = run(root, None, u64::MAX, false).unwrap_err();
        assert!(without.contains("TERA.exe"), "{without}");
        let full = run(root, Some(&datacenter), 1_500_000_000, false).unwrap_err();
        assert!(full.contains("3.0 GB") && full.contains("1.5 GB"), "{full}");
        // The DataCenter alone is no client.
        fs::remove_dir_all(root.join("client/S1Game/CookedPC")).unwrap();
        let maps = run(root, Some(&datacenter), u64::MAX, false).unwrap_err();
        assert!(maps.contains("map packages are missing"), "{maps}");
        assert!(!present(&root.join(CATALOG)));
    }

    #[test]
    fn stopping_is_no_failure() {
        let (directory, datacenter) = setup();
        let stopped = run(directory.path(), Some(&datacenter), u64::MAX, true);
        assert_eq!(stopped, Ok(Outcome::Stopped));
    }

    #[test]
    fn a_second_launcher_does_not_build_too() {
        let (directory, datacenter) = setup();
        fs::create_dir_all(directory.path().join("data")).unwrap();
        let lock = directory.path().join("data/game_data.geometry.lock");
        let lock = fs::File::create(lock).unwrap();
        lock.lock().unwrap();
        let busy = run(directory.path(), Some(&datacenter), u64::MAX, false).unwrap_err();
        assert!(busy.contains("another launcher"), "{busy}");
    }

    #[test]
    fn a_finished_set_is_installed_once_and_kept_until_format_or_client_change() {
        let (directory, datacenter) = setup();
        let root = directory.path();
        let catalog = root.join(CATALOG);
        assert!(!install_finished(root).unwrap());
        write_set(
            &geometry::staging(&catalog),
            &datacenter,
            &geometry::format(),
        );
        // A finished set needs no more space.
        let waiting = run(root, Some(&datacenter), 0, false);
        assert_eq!(waiting, Ok(Outcome::Finished(Vec::new())));
        assert!(!present(&catalog));
        assert!(install_finished(root).unwrap() && present(&catalog));
        assert!(!install_finished(root).unwrap());
        assert_eq!(run(root, Some(&datacenter), 0, false), Ok(Outcome::Current));

        // An old format stays in use while the next one is built, here without the space for it.
        write_set(&catalog, &datacenter, "0-old");
        let full = run(root, Some(&datacenter), 0, false).unwrap_err();
        assert!(full.contains("free space"), "{full}");
        assert!(present(&catalog));

        write_set(&catalog, &datacenter, &geometry::format());
        assert_eq!(run(root, Some(&datacenter), 0, false), Ok(Outcome::Current));
        let maps = client::maps_beside(&datacenter);
        fs::write(maps.join("AEN_P.gmp"), "a newer package").unwrap();
        assert!(run(root, Some(&datacenter), 0, false).is_err());
    }

    #[test]
    fn an_abandoned_build_can_be_removed() {
        let (directory, _) = setup();
        let root = directory.path();
        let staging = geometry::staging(&root.join(CATALOG));
        assert_eq!(kept(root), None);
        fs::create_dir_all(staging.join("paths")).unwrap();
        fs::write(staging.join(geometry::MANIFEST), "{}").unwrap();
        assert_eq!(kept(root), None);
        fs::write(staging.join("paths/5.bin"), vec![0; 200_000_000]).unwrap();
        assert_eq!(kept(root).as_deref(), Some("0.2 GB"));
        discard(root).unwrap();
        assert!(!staging.exists() && kept(root).is_none());
        assert!(State::Stopped.abandoned() && State::Installed.abandoned());
        assert!(!State::Finished.abandoned());
    }

    #[test]
    fn a_server_that_runs_keeps_its_geometry() {
        let (directory, datacenter) = setup();
        let root = directory.path();
        let catalog = root.join(CATALOG);
        write_set(
            &geometry::staging(&catalog),
            &datacenter,
            &geometry::format(),
        );
        let server = geometry::hold(&catalog).unwrap();
        let busy = install_finished(root).unwrap_err().to_string();
        assert!(busy.contains("a server is using"), "{busy}");
        drop(server);
        assert!(install_finished(root).unwrap());
    }

    #[test]
    fn the_disk_of_a_folder_tells_its_free_space() {
        let directory = tempfile::tempdir().unwrap();
        assert!(free_space(directory.path()).unwrap() > 0);
        assert!(free_space(&directory.path().join("missing")).is_err());
    }

    #[test]
    fn every_state_says_what_the_player_can_do() {
        let building = State::Building(BuildProgress {
            stage: "Map 12 of 290".into(),
            percent: 43,
        });
        assert_eq!(building.text(), "Terrain and walls: 43%  Map 12 of 290");
        assert_eq!(building.action(), Some("Stop"));
        assert_eq!(State::Stopped.action(), Some("Continue"));
        assert_eq!(State::Failed("no".into()).action(), Some("Try again"));
        assert_eq!(State::Installed.action(), None);
    }
}
