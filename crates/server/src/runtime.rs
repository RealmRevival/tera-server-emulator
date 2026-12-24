// SPDX-License-Identifier: AGPL-3.0-only

use crate::handlers::options;
use crate::{
    NPC_TICK_MS, ServerConfig, fallbacks, handlers, http, npcs, online, party,
    session::{ServerContext, serve},
    timing, vitals,
};
use std::{io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::watch,
    task::{JoinHandle, JoinSet},
};

pub struct RunningServer {
    pub game_addr: SocketAddr,
    pub status_addr: SocketAddr,
    stop: tokio::sync::oneshot::Sender<()>,
    task: JoinHandle<io::Result<()>>,
}

impl RunningServer {
    pub async fn shutdown(self) -> io::Result<()> {
        self.run_until(std::future::ready(())).await
    }

    pub async fn run_until(mut self, stop: impl Future<Output = ()>) -> io::Result<()> {
        tokio::select! {
            result = &mut self.task => result?,
            _ = stop => {
                let _ = self.stop.send(());
                self.task.await?
            }
        }
    }
}

/// Bind the game and status listeners and run the world until shutdown. A config with
/// `scenario_connections` finishes on its own once its scenario clients disconnect.
pub async fn spawn_server(config: ServerConfig) -> io::Result<RunningServer> {
    handlers::Registry::validate()?;
    tracing::info!(
        "Registered {} packet handler routes",
        handlers::Registry::route_count()
    );

    // Only catalogs made for tests lack stack sizes; their items stack without limit.
    if config.catalog.items.has_stack_sizes() {
        let catalog = config.catalog.clone();
        let store = config.db.lock();
        store
            .limit_stacks(move |item| catalog.items.max_stack(item))
            .map_err(io::Error::other)?;
    }
    let coins = config.catalog.clone();
    config
        .db
        .lock()
        .grow_coins(move |level| handlers::coins::rules(&coins, level))
        .map_err(io::Error::other)?;
    let binding = config.catalog.clone();
    config
        .db
        .lock()
        .bind_on_pickup(move |item| binding.items.binds_on_pickup(item))
        .map_err(io::Error::other)?;
    let categories = config.catalog.clone();
    config
        .db
        .lock()
        .sort_into_pockets(move |item| {
            let category = categories.items.category(item);
            category.map_or(0, tera_assets::pocket_filter)
        })
        .map_err(io::Error::other)?;
    let catalog = config.catalog.clone();
    config
        .db
        .lock()
        .roll_options(move |item, dropped| options::new(&catalog, item, dropped))
        .map_err(io::Error::other)?;
    let lifetimes = config.catalog.clone();
    let clock = {
        let store = config.db.lock();
        store
            .limit_lifetimes(move |item| lifetimes.items.lifetime(item))
            .and_then(|()| store.start_clock())
            .map_err(io::Error::other)?
    };
    warn_about(&clock);
    upgrade(&mut config.db.lock()).map_err(io::Error::other)?;
    // Gear that a former catalog or setting left unidentified would never be wearable.
    let identified = config
        .db
        .lock()
        .identify_items(None, |item| options::new(&config.catalog, item, false))
        .map_err(io::Error::other)?;
    if identified > 0 {
        tracing::info!("Identified {identified} item(s) whose kind is not unidentified any more");
    }

    let [listener, status_listener] = emu_runtime::bind_all([
        ("game", config.host.as_str(), config.game_port),
        ("status", "127.0.0.1", config.status_port),
    ])
    .await?;
    let game_addr = listener.local_addr()?;
    let status_addr = status_listener.local_addr()?;
    warn_about_address(game_addr);
    let (stop, shutdown) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(run(config, listener, status_listener, shutdown));
    Ok(RunningServer {
        game_addr,
        status_addr,
        stop,
        task,
    })
}

/// Moves what the database of an older release holds into the present tables, and tells the operator
/// where the copy of it is.
fn upgrade(store: &mut tera_database::Store) -> tera_database::StoreResult<()> {
    if let Some(copy) = store.saved_copy() {
        tracing::info!(
            "The database comes from an older version. A copy of it is kept as {}",
            copy.display()
        );
    }
    if let Some(moved) = store.finish_upgrade()? {
        tracing::info!(
            "Brought the database up to date: {} mail(s) moved, {} companion item(s) sent back by mail",
            moved.mails,
            moved.companions
        );
    }
    Ok(())
}

/// Forgets the runs in copies of dungeons that have ended.
async fn forget_runs(db: crate::persistence::Database, copies: Vec<u64>) {
    let forgotten = crate::persistence::with_database(db, move |store| {
        store.forget_copies(&copies).map_err(std::io::Error::other)
    });
    if let Err(error) = forgotten.await {
        tracing::warn!("Could not forget the runs of dungeons that have ended: {error}");
    }
}

/// Tells the operator who can reach the server, unless only this computer can.
fn warn_about_address(address: SocketAddr) {
    if !address.ip().to_canonical().is_loopback() {
        tracing::warn!(
            "The game port listens on {address}, so other computers can reach it. {}",
            tera_assets::OPEN_SERVER_WARNING
        );
    }
}

/// Tells the operator when the computer's clock is not what the server goes by.
fn warn_about(clock: &tera_database::ClockStart) {
    let days = |seconds: i64| seconds as f64 / 86_400.0;
    let trust = "If it is right, run the GM command /@trust_clock";
    if let Some(claimed) = clock.claimed {
        tracing::warn!(
            "This computer's clock is {:.1} days ahead of the last time the server knew. A wrong \
             clock would end timed items and skills, so they go on from that time. {trust}, or \
             start the server again at least six hours later.",
            days(claimed.max(clock.computer) - clock.used)
        );
    } else if clock.used > clock.computer {
        tracing::warn!(
            "This computer's clock is {:.1} days behind the last time the server knew. Timed items \
             and skills go on from that time. {trust}.",
            days(clock.used - clock.computer)
        );
    }
}

async fn run(
    config: ServerConfig,
    listener: TcpListener,
    status_listener: TcpListener,
    mut shutdown: tokio::sync::oneshot::Receiver<()>,
) -> io::Result<()> {
    let ServerConfig {
        name,
        db,
        catalog,
        opcodes,
        solo_zones,
        impact_deadlines,
        trace_work_travel,
        movement_checks,
        small_parties,
        full_battlegrounds,
        guild_emblems,
        timing_path,
        fallback_path,
        profile_path,
        scenario_connections: limit,
        login_deadline,
        ..
    } = config;
    let fallback_usage = Arc::new(fallbacks::Usage::default());
    let players = online::Players::default();
    let wars = crate::persistence::with_database(db.clone(), |store| {
        store.guilds_at_war().map_err(io::Error::other)
    });
    let wars = wars.await?;
    players.lock().guilds.load_wars(wars);
    let parties = party::Parties::default();
    let private = solo_zones.into_iter().chain(catalog.encounter_zones());
    parties.lock().make_private(private);
    let world_npcs = npcs::WorldNpcs::default();
    if impact_deadlines {
        world_npcs.lock().enable_impact_deadlines();
    }

    let timing = timing_path.as_ref().map(|_| Arc::new(timing::Trace::new()));
    world_npcs.lock().attach_catalog(catalog.clone());
    let router = http::router(http::HttpState {
        server: name.clone(),
        players: players.clone(),
        db: db.clone(),
        catalog: catalog.clone(),
    });
    let mut status_task = tokio::spawn(async move { axum::serve(status_listener, router).await });
    tracing::info!("Rust game server listening on {}", listener.local_addr()?);
    let (closing, _) = watch::channel(false);
    let seats = crate::seat::Seats::default();
    let sim_npcs = world_npcs.clone();
    let sim_players = players.clone();
    let sim_fallbacks = fallback_usage.clone();
    let sim_timing = timing.clone();
    let sim_parties = parties.clone();
    let sim_db = db.clone();
    let mut sim_close = closing.subscribe();
    let clock = {
        let mut store = db.lock();
        store.carry_runs_over().map_err(std::io::Error::other)?;
        store.clock()
    };
    // GF asks for one player of each team at least.
    let patience = (!full_battlegrounds)
        .then(|| Duration::from_secs_f64(tera_assets::constant("battleground_patience_sec")));
    let started = tokio::time::Instant::now();
    clock.count_by(move || started.elapsed());
    let sim_task = tokio::spawn(async move {
        // The accelerated scenario clock omits automatic regeneration.
        let tick_ms = if limit.is_some() { 80 } else { NPC_TICK_MS };
        let mut interval = tokio::time::interval(Duration::from_millis(tick_ms));
        let hp_regen_ticks =
            (tera_assets::constant("hp_recovery_interval_ms") as u64 / NPC_TICK_MS).max(1);
        let mut ticks: u64 = 0;
        let mut rings = crate::npcs::Rings::default();
        loop {
            let impact_at = if impact_deadlines {
                sim_npcs.lock().next_impact_deadline()
            } else {
                None
            };
            tokio::select! {
                _ = async {
                    if let Some(at) = impact_at {
                        tokio::time::sleep_until(at).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    let _impacts = emu_telemetry::scope!("npc.impacts");
                    let lock = emu_telemetry::scope!("npc.impacts.lock_npcs");
                    let mut npcs = sim_npcs.lock();
                    lock.stop();
                    npcs.dispatch_impacts(&sim_players, sim_timing.as_deref());
                }
                due = interval.tick() => {
                    ticks = ticks.wrapping_add(1);
                    let lock = emu_telemetry::scope!("npc.lock_npcs");
                    let mut npcs = sim_npcs.lock();
                    lock.stop();
                    let dispatch = sim_timing.as_ref().map(|_| tokio::time::Instant::now());
                    npcs.tick(&sim_players, &sim_fallbacks, sim_timing.as_deref());
                    let hp_regen = ticks.is_multiple_of(hp_regen_ticks);
                    let mp_regen = ticks.is_multiple_of(u64::from(vitals::USER_HEARTBEAT_MS) / NPC_TICK_MS);
                    if limit.is_none() && (hp_regen || mp_regen) {
                        let _regen = emu_telemetry::scope!("npc.regenerate_vitals");
                        npcs.regenerate_vitals(&sim_players, hp_regen, mp_regen);
                    }
                    let applied = dispatch.map(|_| tokio::time::Instant::now());
                    let pursuits = npcs.pursuits();
                    drop(npcs);
                    rings.update(&pursuits, &sim_parties, &sim_players);
                    {
                        let mut online = sim_players.lock();
                        let now = tokio::time::Instant::now();
                        let _ = online.tick_duels(now);
                        let _ = online.tick_group_duels(now);
                        let _ = online.tick_trades(now);
                        let _ = online.tick_haggling(now);
                        let _ = online.expire_foundings(now);
                        online.guilds.retry();
                    }
                    // Party invitations nobody answered, and dice rolls whose window closed;
                    // drops nobody won go back down.
                    if ticks.is_multiple_of((1000 / tick_ms).max(1)) {
                        let _ = handlers::group_duel::end_teams(&sim_parties, &sim_players);
                        let ended_copies;
                        let unclaimed = {
                            let mut parties = sim_parties.lock();
                            let now = tokio::time::Instant::now();
                            let _ = parties.expire_invites(now);
                            let _ = parties.expire_checks(now);
                            let _ = parties.expire_ballots(now);
                            let _ = parties.end_runs(now);
                            let online = sim_players.lock();
                            let inside = |copy| online.instances.values().any(|&(_, known)| known == copy);
                            ended_copies = parties.take_ended_copies(inside);
                            let out = parties.strangers(&online, now);
                            for player in out.iter().filter_map(|id| online.players.get(id)) {
                                let lost = online::WorkEvent::DungeonLost(player.zone);
                                let _ = player.work_mailbox.try_send(lost);
                            }
                            drop(online);
                            parties
                                .expire_rolls(&sim_players.lock(), now)
                                .unwrap_or_default()
                        };
                        let (doors, arrivals, ended_matches) = {
                            let mut parties = sim_parties.lock();
                            let mut online = sim_players.lock();
                            if online.battlegrounds.is_idle() {
                                Default::default()
                            } else {
                                let now = tokio::time::Instant::now();
                                if let Err(error) = online.tick_battlegrounds(&mut parties, patience, now) {
                                    tracing::warn!("Battlegrounds: {error}");
                                }
                                let doors = online.battlegrounds.take_doors();
                                let arrivals = online.battlegrounds.take_arrivals();
                                let inside: std::collections::HashSet<party::CopyId> =
                                    online.instances.values().map(|&(_, copy)| copy).collect();
                                let ended = online.battlegrounds.take_ended(|copy| inside.contains(&copy));
                                (doors, arrivals, ended)
                            }
                        };
                        if !doors.is_empty() || !arrivals.is_empty() || !ended_matches.is_empty() {
                            let mut npcs = sim_npcs.lock();
                            npcs.move_doors(&sim_players.lock(), &doors);
                            npcs.bring_monsters(&sim_players.lock(), &arrivals);
                            ended_matches.into_iter().for_each(|copy| npcs.forget_copy(copy));
                        }
                        if !ended_copies.is_empty() {
                            let numbers: Vec<u64> =
                                ended_copies.iter().map(|copy| copy.number).collect();
                            sim_players.lock().nodes.forget(&ended_copies);
                            let mut npcs = sim_npcs.lock();
                            ended_copies.into_iter().for_each(|copy| npcs.forget_copy(copy));
                            drop(npcs);
                            tokio::spawn(forget_runs(sim_db.clone(), numbers));
                        }
                        if !unclaimed.is_empty() {
                            let mut npcs = sim_npcs.lock();
                            for drop in unclaimed {
                                npcs.restore_drop(drop);
                            }
                        }
                    }
                    if let Some(((trace, dispatch), applied)) = sim_timing.as_ref().zip(dispatch).zip(applied) {
                        trace.record(timing::Sample { event: "npc_tick", space: None, due, dispatch, applied });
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
        let Some(report_path) = report_path else {
            return;
        };
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = report_close.changed() => break,
                _ = interval.tick() => fallbacks::save(report_path.clone(), report_usage.clone()).await,
            }
        }
    });
    let broker_task = tokio::spawn(handlers::broker::expiry::sweep(
        db.clone(),
        players.clone(),
        catalog.broker.days(),
        closing.subscribe(),
    ));
    let mail_task = tokio::spawn(handlers::mail::sweep(
        db.clone(),
        players.clone(),
        closing.subscribe(),
    ));
    let guild_task = tokio::spawn(handlers::guild::quests::sweep(
        db.clone(),
        players.clone(),
        catalog.clone(),
        closing.subscribe(),
    ));
    let mut sessions = JoinSet::new();
    let mut outcome = Ok(());
    let mut accepted = 0;
    let admission = crate::admission::Admission::default();
    loop {
        let full = limit == Some(accepted);
        if full && sessions.is_empty() {
            break;
        }
        let (stream, peer) = tokio::select! {
            result = listener.accept(), if !full => match result {
                Ok(pair) => pair,
                // The client was gone before the server took the connection.
                Err(error) if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                ) => continue,
                Err(error) => {outcome = Err(error); break;}
            },
            result = &mut status_task => {
                outcome=result.unwrap_or_else(|e|Err(e.into()));
                break;
            }
            _ = &mut shutdown => break,
            Some(result) = sessions.join_next() => {
                if let Err(e) = result {
                    if limit.is_some(){ outcome = Err(e.into()); break; }
                    tracing::warn!("Session task ended: {e}");
                }
                continue;
            }
        };
        let Some(admitted) = admission.admit(peer.ip()) else {
            continue;
        };
        accepted += 1;
        let ctx = ServerContext {
            name: Arc::clone(&name),
            db: Arc::clone(&db),
            clock: clock.clone(),
            players: players.clone(),
            parties: parties.clone(),
            seats: seats.clone(),
            npcs: world_npcs.clone(),
            opcodes: opcodes.clone(),
            catalog: catalog.clone(),
            fallback_usage: fallback_usage.clone(),
            trace_work_travel,
            movement_checks,
            small_parties,
            guild_emblems,
            timing: timing.clone(),
            login_deadline,
        };
        let mut signal = closing.subscribe();
        sessions.spawn(async move {
            let _admitted = admitted;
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
                assert!(limit.is_none(), "unexpected scenario error: {err}");
                tracing::info!("Session ended: {err}");
            }
        });
    }
    drop(listener);
    closing.send_replace(true);
    let _ = sim_task.await;
    let report = emu_runtime::drain(&mut sessions, std::time::Duration::from_secs(5)).await;
    if report.timed_out || report.failed > 0 {
        tracing::warn!(?report, "Session shutdown incomplete");
    }
    let _ = report_task.await;
    let _ = guild_task.await;
    let _ = mail_task.await;
    let _ = broker_task.await;
    if let Some(path) = fallback_path {
        fallbacks::save(path, fallback_usage).await;
    }
    if !status_task.is_finished() {
        status_task.abort();
        let _ = status_task.await;
    }
    if let Some(path) = profile_path {
        emu_telemetry::write_csv(&path)?;
        eprint!("{}", emu_telemetry::report());
    }
    if let Some((trace, path)) = timing.zip(timing_path) {
        trace.save(&path)?;
    }
    outcome
}
