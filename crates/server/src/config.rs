// SPDX-License-Identifier: AGPL-3.0-only

use crate::{Database, packet_trace, progression};
use std::{collections::BTreeSet, env, io, path::PathBuf, sync::Arc, time::Duration};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::OpcodeMap;

/// Inputs for one world. Embedders supply their own database and catalog.
pub struct ServerConfig {
    pub host: String,
    pub game_port: u16,
    pub status_port: u16,
    pub name: Arc<str>,
    pub db: Database,
    pub catalog: Arc<RuntimeCatalog>,
    pub opcodes: Arc<OpcodeMap>,
    pub solo_zones: BTreeSet<i32>,
    pub impact_deadlines: bool,
    pub trace_work_travel: bool,
    /// Run the movement speed check and position-gap logging
    /// (`TERA_MOVEMENT_CHECKS=0` turns them off).
    pub movement_checks: bool,
    /// Let parties that are not full, and lone players, enter the dungeons of the matching
    /// window at once and with any roles (`TERA_SMALL_PARTIES=1`). Off by default.
    pub small_parties: bool,
    /// Begin battleground matches with full teams only (`TERA_FULL_BATTLEGROUNDS=1`). Off by
    /// default: after a minute smaller teams of the same size will do, down to one against one.
    pub full_battlegrounds: bool,
    /// Let guild masters upload an emblem (`TERA_NO_GUILD_EMBLEMS=1` turns uploads off). Emblems
    /// that are there stay until somebody takes them away.
    pub guild_emblems: bool,
    pub fallback_path: Option<PathBuf>,
    pub timing_path: Option<PathBuf>,
    pub(crate) profile_path: Option<PathBuf>,
    /// Scenario host: accept exactly this many game connections and finish once all of them
    /// disconnect. Scenario hosts run the accelerated 80 ms simulation clock without passive
    /// regeneration and treat unexpected session errors as failures.
    pub scenario_connections: Option<usize>,
    /// How long a connection may take to log in.
    pub login_deadline: Duration,
}

/// A client logs in as soon as it is connected.
const LOGIN_DEADLINE: Duration = Duration::from_secs(30);

impl ServerConfig {
    /// Isolated loopback defaults with ephemeral game and status ports.
    pub fn new(db: Database, catalog: Arc<RuntimeCatalog>) -> io::Result<Self> {
        Ok(Self {
            host: "127.0.0.1".into(),
            game_port: 0,
            status_port: 0,
            name: "TeraEmu-115.02".into(),
            db,
            catalog,
            opcodes: Arc::new(OpcodeMap::load(None)?),
            solo_zones: BTreeSet::new(),
            impact_deadlines: false,
            trace_work_travel: false,
            movement_checks: true,
            small_parties: false,
            full_battlegrounds: false,
            guild_emblems: true,
            fallback_path: None,
            timing_path: None,
            profile_path: None,
            scenario_connections: None,
            login_deadline: LOGIN_DEADLINE,
        })
    }

    /// Load launcher settings, local catalog and process-wide diagnostics.
    pub fn from_env() -> io::Result<Self> {
        let host = env::var("TERA_BIND_ADDRESS").unwrap_or_else(|_| "127.0.0.1".into());
        let port = env::var("TERA_PORT")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(7801);
        let name: Arc<str> = env::var("TERA_SERVER_NAME")
            .unwrap_or_else(|_| "TeraEmu-115.02".into())
            .into();
        let status_port = env::var("TERA_STATUS_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(7802);
        let path = std::path::PathBuf::from(
            env::var_os("TERA_DB_PATH").unwrap_or_else(|| "data/tera.db".into()),
        );
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let db = Arc::new(parking_lot::Mutex::new(
            tera_database::Store::open(&path).map_err(io::Error::other)?,
        ));
        let path = env::var_os("TERA_OPCODE_MAP").map(std::path::PathBuf::from);
        let opcodes = Arc::new(OpcodeMap::load(path.as_deref())?);
        let solo_zones = env::var("TERA_SOLO_ZONES")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|zone| !zone.is_empty())
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        let impact_deadlines =
            env::var("TERA_NPC_IMPACT_DEADLINES").is_ok_and(|value| value == "1");
        let trace_work_travel = env::var("TERA_TRACE_WORK_TRAVEL").is_ok_and(|value| value == "1");
        let movement_checks = env::var("TERA_MOVEMENT_CHECKS").map_or(true, |value| value != "0");
        let small_parties = env::var("TERA_SMALL_PARTIES").is_ok_and(|value| value == "1");
        let full_battlegrounds =
            env::var("TERA_FULL_BATTLEGROUNDS").is_ok_and(|value| value == "1");
        let guild_emblems = env::var("TERA_NO_GUILD_EMBLEMS").map_or(true, |value| value != "1");
        let profile_path = emu_telemetry::enable_from_env("TERA_PROFILE_PATH");
        if let Some(path) = packet_trace::enable_from_env("TERA_PACKET_TRACE_PATH")? {
            tracing::info!("Packet trace: {}", path.display());
        }
        progression::enable_ledger()?;
        let timing_path = env::var_os("TERA_TIMING_TRACE_PATH").map(std::path::PathBuf::from);
        let fallback_path = std::path::PathBuf::from(
            env::var_os("TERA_FALLBACK_USAGE_PATH")
                .unwrap_or_else(|| "data/fallback_usage.json".into()),
        );
        let cache_path =
            env::var_os("TERA_GAME_DATA_PATH").unwrap_or_else(|| "data/game_data".into());
        // Nobody replaces the geometry while this process runs. Without the lock, as in a folder
        // that cannot be written, the server runs all the same.
        static GEOMETRY_IN_USE: std::sync::OnceLock<io::Result<std::fs::File>> =
            std::sync::OnceLock::new();
        let directory = std::path::Path::new(&cache_path);
        GEOMETRY_IN_USE.get_or_init(|| {
            tera_datacenter::terrain::geometry::hold(directory).inspect_err(
                |error| tracing::warn!(%error, "Geometry: cannot lock it against changes"),
            )
        });
        let mut catalog = RuntimeCatalog::load(directory)?;
        match crate::game::terrain::install(directory)? {
            (0, 0, _) => tracing::warn!(
                "Geometry: none, so nothing stops at walls (the launcher builds it, or run `tera-datacenter geometry`)"
            ),
            (terrain, collision, paths) => {
                tracing::info!(
                    "Geometry: terrain for {terrain} continents, collision for {collision}, path graphs for {paths}"
                );
                use tera_datacenter::terrain::geometry::{Installed, installed};
                match installed(directory, None) {
                    Installed::Damaged => tracing::warn!("Geometry: files are missing or damaged"),
                    Installed::Outdated => tracing::warn!("Geometry: made in an older format"),
                    Installed::Unlisted => tracing::warn!(
                        "Geometry: not made as one set, so parts may be missing; run `tera-datacenter geometry` for all of it"
                    ),
                    Installed::Missing | Installed::Current => {}
                }
            }
        }
        if let Some(path) = env::var_os("TERA_WORLD_CONTENT_PATH") {
            catalog.load_world_content(std::path::Path::new(&path))?;
        } else {
            let local = std::path::Path::new("data/world_content.local.json");
            if local.exists() {
                catalog.load_world_content(local)?;
                tracing::info!("World content: {} (instead of the tables)", local.display());
            } else {
                catalog.load_embedded_world_content()?;
                tracing::info!("World content: compiled assets/world tables");
            }
        }
        if let Some(path) = env::var_os("TERA_GAMEPLAY_RULES_PATH") {
            catalog.load_gameplay_rules(std::path::Path::new(&path))?;
        }

        if env::var("TERA_IDENTIFY_GEAR").is_ok_and(|value| value == "1") {
            catalog.identify_all_gear();
        }

        Ok(Self {
            host,
            game_port: port,
            status_port,
            name,
            db,
            opcodes,
            solo_zones,
            impact_deadlines,
            trace_work_travel,
            movement_checks,
            small_parties,
            full_battlegrounds,
            guild_emblems,
            profile_path,
            timing_path,
            fallback_path: Some(fallback_path),
            catalog: Arc::new(catalog),
            scenario_connections: None,
            login_deadline: LOGIN_DEADLINE,
        })
    }
}
