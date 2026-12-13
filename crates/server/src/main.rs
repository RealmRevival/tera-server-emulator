// SPDX-License-Identifier: AGPL-3.0-only
mod achievements;
mod actors;
mod combat;
mod companions;
mod consumables;
mod damage;
mod dialog;
mod enchanting;
mod fallbacks;
mod gathering;
mod gm;
mod handlers;
mod http;
mod inventory;
mod item_sections;
mod lobby;
mod logging;
mod merchant;
mod npcs;
mod online;
mod packet_trace;
mod party;
mod passive_conditions;
mod peers;
mod persistence;
mod progression;
mod quests;
mod services;
mod session;
mod social;
mod stat_sheet;
mod stats;
mod territory;
#[cfg(test)]
mod tests;
mod timing;
mod vitals;
mod work_objects;
mod world;
use session::{ServerContext, serve};
use std::{env, io, sync::Arc, time::Duration};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::OpcodeMap;
use tokio::{net::TcpListener, sync::watch, task::JoinSet};
async fn shutdown(managed: bool) {
    if managed {
        // A pipe owned by the launcher closes on Stop or when the launcher exits.
        let (sender, receiver) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            let _ = sender.send(());
        });
        tokio::select! { _ = receiver => {}, _ = tokio::signal::ctrl_c() => {} }
    } else {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// NPC simulation period.
const NPC_TICK_MS: u64 = 200;
#[tokio::main]
async fn main() -> io::Result<()> {
    logging::init();
    handlers::Registry::validate()?;
    tracing::info!(
        "Registered {} packet handler routes",
        handlers::Registry::route_count()
    );
    let host = env::var("TERA_BIND_ADDRESS").unwrap_or_else(|_| "127.0.0.1".into());
    let port = env::var("TERA_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(7801);
    let name: Arc<str> = env::var("TERA_SERVER_NAME")
        .unwrap_or_else(|_| "TeraEmu-115.02".into())
        .into();
    let listener = TcpListener::bind((host.as_str(), port)).await?;
    let status_port = env::var("TERA_STATUS_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(7802);
    let status_listener = TcpListener::bind(("127.0.0.1", status_port)).await?;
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
    let players = online::Players::default();
    players.lock().solo_zones = env::var("TERA_SOLO_ZONES")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|zone| !zone.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let parties = party::Parties::default();
    let world_npcs = npcs::WorldNpcs::default();
    let impact_deadlines = env::var("TERA_NPC_IMPACT_DEADLINES").is_ok_and(|value| value == "1");
    if impact_deadlines {
        world_npcs.lock().enable_impact_deadlines();
    }
    let fallback_usage = Arc::new(fallbacks::Usage::default());
    let trace_work_travel = env::var("TERA_TRACE_WORK_TRAVEL").is_ok_and(|value| value == "1");
    let profile_path = tera_profile::enable_from_env("TERA_PROFILE_PATH");
    if let Some(path) = packet_trace::enable_from_env("TERA_PACKET_TRACE_PATH")? {
        tracing::info!("Packet trace: {}", path.display());
    }
    progression::enable_ledger()?;
    let timing_path = env::var_os("TERA_TIMING_TRACE_PATH").map(std::path::PathBuf::from);
    let timing = timing_path.as_ref().map(|_| Arc::new(timing::Trace::new()));
    let fallback_path = std::path::PathBuf::from(
        env::var_os("TERA_FALLBACK_USAGE_PATH")
            .unwrap_or_else(|| "data/fallback_usage.json".into()),
    );
    let cache_path = env::var_os("TERA_GAME_DATA_PATH").unwrap_or_else(|| "data/game_data".into());
    let mut catalog = RuntimeCatalog::load(std::path::Path::new(&cache_path))?;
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
    players.lock().solo_zones.extend(catalog.encounter_zones());
    let catalog = Arc::new(catalog);
    world_npcs.lock().attach_catalog(catalog.clone());
    let router = http::router(http::HttpState {
        server: name.clone(),
        players: players.clone(),
        db: db.clone(),
        catalog: catalog.clone(),
    });
    let status_task = tokio::spawn(async move { axum::serve(status_listener, router).await });
    tracing::info!("Rust game server listening on {}", listener.local_addr()?);
    let (closing, _) = watch::channel(false);
    let sim_npcs = world_npcs.clone();
    let sim_players = players.clone();
    let sim_fallbacks = fallback_usage.clone();
    let sim_timing = timing.clone();
    let mut sim_close = closing.subscribe();
    let sim_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(NPC_TICK_MS));
        let hp_regen_ticks =
            (tera_assets::constant("hp_recovery_interval_ms") as u64 / NPC_TICK_MS).max(1);
        let mut ticks: u64 = 0;
        loop {
            let impact_at = if impact_deadlines {
                sim_npcs.lock().next_impact_deadline()
            } else {
                None
            };
            tokio::select! {
                _ = async {
                    if let Some(at) = impact_at {
                        tokio::time::sleep_until(at.into()).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    let _impacts = tera_profile::scope!("npc.impacts");
                    let lock = tera_profile::scope!("npc.impacts.lock_npcs");
                    let mut npcs = sim_npcs.lock();
                    lock.stop();
                    npcs.dispatch_impacts(&sim_players, sim_timing.as_deref());
                }
                due = interval.tick() => {
                    ticks = ticks.wrapping_add(1);
                    let lock = tera_profile::scope!("npc.lock_npcs");
                    let mut npcs = sim_npcs.lock();
                    lock.stop();
                    let dispatch = sim_timing.as_ref().map(|_| std::time::Instant::now());
                    npcs.tick(&sim_players, &sim_fallbacks, sim_timing.as_deref());
                    let hp_regen = ticks.is_multiple_of(hp_regen_ticks);
                    let mp_regen = ticks.is_multiple_of(u64::from(vitals::USER_HEARTBEAT_MS) / NPC_TICK_MS);
                    if hp_regen || mp_regen {
                        let _regen = tera_profile::scope!("npc.regenerate_vitals");
                        npcs.regenerate_vitals(&sim_players, hp_regen, mp_regen);
                    }
                    let applied = dispatch.map(|_| std::time::Instant::now());
                    drop(npcs);
                    if let Some(((trace, dispatch), applied)) = sim_timing.as_ref().zip(dispatch).zip(applied) {
                        trace.record(timing::Sample { event: "npc_tick", space: None, due: due.into_std(), dispatch, applied });
                    }
                }
                _ = sim_close.changed() => break,
            }
        }
    });
    let report_path = fallback_path.clone();
    let report_usage = fallback_usage.clone();
    let mut report_close = closing.subscribe();
    let report_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = report_close.changed() => break,
                _ = interval.tick() => fallbacks::save(report_path.clone(), report_usage.clone()).await,
            }
        }
    });
    let shutdown = shutdown(env::args_os().any(|arg| arg == "--managed"));
    tokio::pin!(shutdown);
    let mut sessions = JoinSet::new();
    loop {
        let (stream, _) = tokio::select! {
            result = listener.accept() => result?,
            _ = &mut shutdown => break,
            Some(result) = sessions.join_next() => {
                if let Err(e) = result { tracing::warn!("Session task ended: {e}"); }
                continue;
            }
        };
        let ctx = ServerContext {
            name: Arc::clone(&name),
            db: Arc::clone(&db),
            players: players.clone(),
            parties: parties.clone(),
            npcs: world_npcs.clone(),
            opcodes: opcodes.clone(),
            catalog: catalog.clone(),
            fallback_usage: fallback_usage.clone(),
            trace_work_travel,
            timing: timing.clone(),
            status_port,
        };
        let mut signal = closing.subscribe();
        sessions.spawn(async move {
            let result = tokio::select! {
                result = serve(stream, ctx) => result,
                _ = signal.changed() => Ok(()),
            };
            if let Err(err) = result
                && !matches!(
                    err.kind(),
                    io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                )
            {
                tracing::info!("Session ended: {err}");
            }
        });
    }
    closing.send_replace(true);
    let _ = sim_task.await;
    while sessions.join_next().await.is_some() {}
    let _ = report_task.await;
    fallbacks::save(fallback_path, fallback_usage).await;
    status_task.abort();
    if let Some(path) = profile_path {
        tera_profile::write_csv(&path)?;
        eprint!("{}", tera_profile::report());
    }
    if let Some((trace, path)) = timing.zip(timing_path) {
        trace.save(&path)?;
    }
    Ok(())
}
