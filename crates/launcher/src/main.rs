// SPDX-License-Identifier: AGPL-3.0-only
// Release builds are window applications: no console behind the launcher.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod catalog;
mod geometry;
mod ipc;
mod release;
mod server;
mod settings;
mod views;

use emu_launcher_core::{
    Brand, ClientLauncher, LaunchRequest,
    changelog::{self, CommitEntry},
    probe,
    process::{ManagedProcess, tail_lines},
    update,
};
use emu_launcher_ui::{
    ActiveTheme, GmConsole, GmConsoleEvent, OptionsEvent, OptionsPanel, TextInput, TextInputEvent,
    Theme,
};
use gpui::{prelude::*, *};
use release::BuildProgress as StartupProgress;
use settings::Settings;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const CHANGELOG_LIMIT: usize = 300;
const COMMITS_PER_PAGE: usize = 15;
const PROBE_TIMEOUT: Duration = Duration::from_millis(600);

/// The TERA palette: Arborea night blues with a cyan accent.
fn tera_theme() -> Theme {
    Theme {
        bg_dark: 0x0C1018,
        bg_header: 0x111722,
        bg_card: 0x161E2E,
        bg_card_alt: 0x1C263B,
        bg_input: 0x212D45,
        bg_console: 0x0B0F17,
        border: 0x2A3954,
        border_hover: 0x3E547A,
        button: 0x212B40,
        button_hover: 0x2B3854,
        nav_active: 0x1B273D,
        nav_hover: 0x182235,
        accent: 0x0EA5E9,
        accent_hover: 0x38BDF8,
        on_accent: 0x07131E,
        gold: 0xE2B765,
        text_main: 0xEDF2FA,
        text_dim: 0x97A7C2,
        text_muted: 0x657694,
        link: 0x58C4FF,
        ..Theme::default()
    }
}

fn tera_brand() -> Brand {
    Brand {
        title: "TERA ONLINE".into(),
        subtitle: "OFFLINE SERVER EMULATOR  \u{2022}  CUSTOM LAUNCHER".into(),
        window_title: "TERA Online \u{2014} Custom Launcher".into(),
        play_label: "PLAY TERA".into(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    News,
    Options,
    Gm,
    Logs,
}

struct Inputs {
    host: Entity<TextInput>,
    port: Entity<TextInput>,
    account: Entity<TextInput>,
}

struct Launcher {
    brand: Brand,
    settings: Settings,
    inputs: Inputs,
    options: Entity<OptionsPanel>,
    gm: Entity<GmConsole>,
    tab: Tab,
    message: String,
    clients: ipc::Broker,
    local_server: Option<ManagedProcess>,
    game_latency: Option<Duration>,
    bridge_online: bool,
    server_name: String,
    players: Vec<server::OnlinePlayer>,
    branch: String,
    commits: Vec<CommitEntry>,
    page: usize,
    changelog_scroll: ScrollHandle,
    ipc_logs: Vec<String>,
    server_log_tail: Vec<String>,
    stopping: bool,
    running_clients: usize,
    /// Active catalog preparation or server boot progress, replacing the Start button.
    startup: Option<StartupProgress>,
    geometry: geometry::State,
    /// What an unfinished build keeps on the disk.
    geometry_kept: Option<String>,
    /// Whether the local server started with terrain and walls.
    server_has_geometry: bool,
    /// Ends the running geometry build.
    geometry_stop: Arc<AtomicBool>,
    /// A newer release, once the background check found one.
    update: Option<update::Release>,
    updating: bool,
    _subscriptions: Vec<Subscription>,
}

impl Launcher {
    fn new(settings: Settings, clients: ipc::Broker, cx: &mut Context<Self>) -> Self {
        let host = cx.new(|cx| {
            TextInput::new(cx, settings.host.clone())
                .placeholder("127.0.0.1")
                .max_len(253)
        });
        let port = cx.new(|cx| {
            TextInput::new(cx, settings.port.to_string())
                .accept(|c| c.is_ascii_digit())
                .max_len(5)
        });
        let account = cx.new(|cx| {
            TextInput::new(cx, settings.account.clone())
                .placeholder("dev")
                .max_len(32)
        });
        let options = cx.new(|cx| {
            OptionsPanel::new(
                cx,
                "SERVER OPTIONS  (TERA_* SWITCHES)",
                catalog::option_categories(),
                catalog::server_options(),
                settings.server_options.clone(),
            )
            .note("Applied when the launcher starts the local server. Restart a running server to apply changes.")
        });
        let gm = cx.new(|cx| {
            GmConsole::new(
                cx,
                catalog::gm_commands(),
                format!(
                    "Sent through the server GM bridge (http://127.0.0.1:{}/api/gm/command).",
                    settings.status_port
                ),
                settings.root.join("data/gm_pins.json"),
            )
        });
        let subscriptions = vec![
            cx.subscribe(&options, |view, panel, event, cx| {
                if matches!(event, OptionsEvent::Changed) {
                    view.settings.server_options = panel.read(cx).values();
                    cx.notify();
                }
            }),
            cx.subscribe(&gm, |view, _, event, cx| match event {
                GmConsoleEvent::Send { commands, target } => {
                    view.run_gm(commands.clone(), target.clone(), cx)
                }
                GmConsoleEvent::RefreshTargets => view.probe_now(cx),
            }),
            cx.subscribe(&host, |view, input, event, cx| {
                if matches!(event, TextInputEvent::Changed) {
                    view.settings.host = input.read(cx).text().trim().to_string();
                }
            }),
            cx.subscribe(&port, |view, input, event, cx| {
                if matches!(event, TextInputEvent::Changed)
                    && let Ok(port) = input.read(cx).text().parse::<u16>()
                    && port != 0
                {
                    view.settings.port = port;
                }
            }),
            cx.subscribe(&account, |view, input, event, cx| {
                if matches!(event, TextInputEvent::Changed) {
                    view.settings.account = input.read(cx).text().trim().to_string();
                }
            }),
        ];
        let mut view = Self {
            brand: tera_brand(),
            settings,
            inputs: Inputs {
                host,
                port,
                account,
            },
            options,
            gm,
            tab: Tab::News,
            message: String::new(),
            clients,
            local_server: None,
            game_latency: None,
            bridge_online: false,
            server_name: String::new(),
            players: Vec::new(),
            branch: String::new(),
            commits: Vec::new(),
            page: 0,
            changelog_scroll: ScrollHandle::new(),
            ipc_logs: Vec::new(),
            server_log_tail: Vec::new(),
            stopping: false,
            running_clients: 0,
            startup: None,
            geometry: geometry::State::default(),
            geometry_kept: None,
            server_has_geometry: false,
            geometry_stop: Arc::default(),
            update: None,
            updating: false,
            _subscriptions: subscriptions,
        };
        view.refresh_changelog(cx);
        view.load_gm_names(cx);
        view.look_for_geometry(cx);
        view.poll(cx);
        if !view.settings.development {
            update::remove_leftovers(&view.settings.root, release::PROTECTED);
            view.check_for_update(cx);
        }
        view
    }

    /// Turns the ID fields of the GM console into pick lists. Without a current catalog the
    /// fields stay plain; the lists load once it is built.
    fn load_gm_names(&mut self, cx: &mut Context<Self>) {
        let root = self.settings.root.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let lists = executor
                .spawn(async move { release::gm_names(&root).map(catalog::id_choices) })
                .await;
            let Ok(lists) = lists else { return };
            let _ = view.update(cx, |view, cx| {
                view.gm.update(cx, |gm, cx| {
                    for list in lists {
                        gm.set_param_choices(&list.command, &list.param, list.choices, cx);
                    }
                });
            });
        })
        .detach();
    }

    fn log_event(&mut self, entry: impl Into<String>) {
        self.ipc_logs.push(entry.into());
        if self.ipc_logs.len() > 80 {
            let drain = self.ipc_logs.len() - 80;
            self.ipc_logs.drain(..drain);
        }
    }

    /// Checks the edited fields before they are saved or used to launch.
    fn validate(&self, cx: &App) -> Result<(), String> {
        let port = self.inputs.port.read(cx).text();
        if port.parse::<u16>().ok().filter(|&p| p != 0).is_none() {
            return Err(format!("Invalid game port: {port:?}"));
        }
        if self.settings.host.is_empty() {
            return Err("Enter a server host.".into());
        }
        if self.settings.account.is_empty() {
            return Err("Enter an account name.".into());
        }
        Ok(())
    }

    fn save_config(&mut self, cx: &mut Context<Self>) {
        self.message = match self.validate(cx) {
            Ok(()) => match self.settings.save() {
                Ok(()) => "Configuration saved.".into(),
                Err(error) => error.to_string(),
            },
            Err(error) => error,
        };
        cx.notify();
    }

    fn launch(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.validate(cx) {
            self.message = error;
            cx.notify();
            return;
        }
        if let Err(error) = self.settings.save() {
            self.log_event(format!("[Config] Save failed: {error}"));
        }
        let request = LaunchRequest {
            client_exe: self.settings.client_exe_path.clone(),
            host: self.settings.host.clone(),
            port: self.settings.port,
            accounts: self.settings.multibox_accounts(),
            args: vec![format!("-LANGUAGEEXT={}", self.settings.language)],
        };
        self.message = match self.clients.launch(&request) {
            Ok(ids) => format!("Launched {} client(s): {ids:?}", ids.len()),
            Err(error) => error.to_string(),
        };
        self.running_clients = self.clients.running();
        self.log_event(format!("[IPC] {}", self.message));
        cx.notify();
    }

    fn stop_clients(&mut self, cx: &mut Context<Self>) {
        self.message = match self.clients.stop_all() {
            Ok(()) => "Sent stop to launched clients.".into(),
            Err(error) => error.to_string(),
        };
        self.log_event(format!("[IPC] {}", self.message));
        cx.notify();
    }

    fn toggle_local_server(&mut self, cx: &mut Context<Self>) {
        if let Some(process) = &mut self.local_server {
            if self.stopping {
                return;
            }
            process.request_stop();
            self.stopping = true;
            self.startup = None;
            self.log_event("[Server] Stopping local server...");
            cx.notify();
            return;
        }
        if self.startup.is_some() || self.updating {
            return;
        }
        if !release::uses_default_catalog(&self.settings) {
            self.server_has_geometry =
                geometry::present(&release::catalog_directory(&self.settings));
            self.startup = Some(StartupProgress {
                stage: "Starting server...".into(),
                percent: 50,
            });
            self.start_server(cx, 80);
            return;
        }
        // The server needs a catalog built from this client's DataCenter; make it first.
        let root = self.settings.root.clone();
        let install_root = root.clone();
        let datacenter = release::datacenter(&self.settings);
        let executor = cx.background_executor().clone();
        self.startup = Some(StartupProgress {
            stage: "Checking game data...".into(),
            percent: 2,
        });
        cx.spawn(async move |view, cx| {
            let check_root = root.clone();
            let ready = executor
                .spawn(async move { release::catalog_ready(&check_root) })
                .await;
            let built = if ready {
                Ok(false)
            } else {
                let Some(datacenter) = datacenter else {
                    let _ = view.update(cx, |view, cx| {
                        view.startup = None;
                        view.message = "Set the client (TERA.exe) first: the server's game \
                                        data is built from its DataCenter."
                            .into();
                        cx.notify();
                    });
                    return;
                };
                let _ = view.update(cx, |view, cx| {
                    view.startup = Some(StartupProgress {
                        stage: "Reading DataCenter...".into(),
                        percent: 5,
                    });
                    view.message = "Preparing game data from the client DataCenter...".into();
                    view.log_event(format!(
                        "[Setup] Building the catalog from {}",
                        datacenter.display()
                    ));
                    cx.notify();
                });
                let shared_progress = Arc::new(Mutex::new(StartupProgress {
                    stage: "Reading DataCenter...".into(),
                    percent: 5,
                }));
                let done = Arc::new(AtomicBool::new(false));
                Self::follow(
                    view.clone(),
                    cx,
                    Arc::clone(&shared_progress),
                    Arc::clone(&done),
                    |view, progress| view.startup = Some(progress),
                );
                let build_progress = Arc::clone(&shared_progress);
                let result = executor
                    .spawn(async move {
                        release::build_catalog(&root, &datacenter, &|update| {
                            *build_progress.lock().unwrap() = update;
                        })
                    })
                    .await
                    .map(|()| true);
                done.store(true, Ordering::Relaxed);
                result
            };
            if built.is_ok() {
                // No server runs yet, so a finished set can move in.
                let installed = executor
                    .spawn(async move {
                        let installed = geometry::install_finished(&install_root);
                        (
                            installed,
                            geometry::present(&install_root.join(release::CATALOG)),
                        )
                    })
                    .await;
                let _ = view.update(cx, |view, _| {
                    view.server_has_geometry = installed.1;
                    match installed {
                        (Ok(_), true) => {
                            view.geometry = geometry::State::Installed;
                            view.log_event("[Setup] The server runs with terrain and walls.");
                        }
                        (Ok(_), false) => {
                            view.log_event("[Setup] The server runs without terrain and walls.")
                        }
                        (Err(error), _) => view.log_event(format!(
                            "[Setup] Could not install terrain and walls: {error}"
                        )),
                    }
                });
            }
            let _ = view.update(cx, |view, cx| match built {
                Ok(true) => {
                    view.log_event("[Setup] Game data ready.");
                    view.load_gm_names(cx);
                    view.startup = Some(StartupProgress {
                        stage: "Starting server...".into(),
                        percent: 93,
                    });
                    view.start_server(cx, 96);
                    view.build_wanted_geometry(cx);
                }
                Ok(false) => {
                    view.startup = Some(StartupProgress {
                        stage: "Starting server...".into(),
                        percent: 50,
                    });
                    view.start_server(cx, 80);
                    view.build_wanted_geometry(cx);
                }
                Err(error) => {
                    view.startup = None;
                    view.message = format!("Could not prepare game data: {error}");
                    view.log_event(format!("[Setup] {}", view.message));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows the progress of a background build until it is done.
    fn follow(
        view: WeakEntity<Self>,
        cx: &mut AsyncApp,
        progress: Arc<Mutex<StartupProgress>>,
        done: Arc<AtomicBool>,
        show: fn(&mut Self, StartupProgress),
    ) {
        cx.spawn(async move |cx| {
            let mut shown = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if done.load(Ordering::Relaxed) {
                    break;
                }
                let snapshot = progress.lock().unwrap().clone();
                if shown.as_ref() == Some(&snapshot) {
                    continue;
                }
                shown = Some(snapshot.clone());
                let updated = view.update(cx, |view, cx| {
                    show(view, snapshot);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Deletes what an unfinished build keeps, and builds no more until the player asks.
    fn remove_kept_geometry(&mut self, cx: &mut Context<Self>) {
        if !self.geometry.abandoned() {
            return;
        }
        self.settings.build_geometry = false;
        if let Err(error) = self.settings.save() {
            self.log_event(format!("[Config] Save failed: {error}"));
        }
        let root = self.settings.root.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let removed = executor
                .spawn(async move { geometry::discard(&root) })
                .await;
            let _ = view.update(cx, |view, cx| {
                match removed {
                    Ok(()) => {
                        if !matches!(view.geometry, geometry::State::Installed) {
                            view.geometry = geometry::State::Missing;
                        }
                        view.message = "Removed the unfinished terrain and walls.".into();
                    }
                    Err(error) => {
                        view.message = format!("Could not remove the unfinished build: {error}")
                    }
                }
                view.log_event(format!("[Setup] {}", view.message));
                view.look_for_geometry(cx);
            });
        })
        .detach();
    }

    /// Shows whether the catalog holds terrain and walls, before the server starts, and what an
    /// unfinished build keeps.
    fn look_for_geometry(&mut self, cx: &mut Context<Self>) {
        let root = self.settings.root.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let (present, kept) = executor
                .spawn(async move {
                    (
                        geometry::present(&root.join(release::CATALOG)),
                        geometry::kept(&root),
                    )
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.geometry_kept = kept;
                if present && view.geometry == geometry::State::Missing {
                    view.geometry = geometry::State::Installed;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn build_wanted_geometry(&mut self, cx: &mut Context<Self>) {
        if self.settings.build_geometry {
            self.build_geometry(cx);
        }
    }

    /// The button beside the geometry: stops a build, or starts one and remembers the choice.
    fn toggle_geometry(&mut self, cx: &mut Context<Self>) {
        let building = matches!(self.geometry, geometry::State::Building(_));
        self.settings.build_geometry = !building;
        if let Err(error) = self.settings.save() {
            self.log_event(format!("[Config] Save failed: {error}"));
        }
        if building {
            self.geometry_stop.store(true, Ordering::Relaxed);
        } else {
            self.build_geometry(cx);
        }
        cx.notify();
    }

    /// Builds terrain, walls and NPC paths in the background, unless they are there already.
    fn build_geometry(&mut self, cx: &mut Context<Self>) {
        if matches!(self.geometry, geometry::State::Building(_))
            || !release::uses_default_catalog(&self.settings)
        {
            return;
        }
        let start = StartupProgress {
            stage: "Looking at the maps...".into(),
            percent: 0,
        };
        self.geometry = geometry::State::Building(start.clone());
        self.geometry_stop = Arc::default();
        let stop = Arc::clone(&self.geometry_stop);
        let root = self.settings.root.clone();
        let datacenter = release::datacenter(&self.settings);
        let progress = Arc::new(Mutex::new(start));
        let done = Arc::new(AtomicBool::new(false));
        cx.spawn(async move |view, cx| {
            Self::follow(
                view.clone(),
                cx,
                Arc::clone(&progress),
                Arc::clone(&done),
                |view, progress| view.geometry = geometry::State::Building(progress),
            );
            let result = cx
                .background_executor()
                .spawn(async move {
                    geometry::prepare(
                        &root,
                        datacenter.as_deref(),
                        &geometry::free_space,
                        &stop,
                        &|update| *progress.lock().unwrap() = update,
                    )
                })
                .await;
            done.store(true, Ordering::Relaxed);
            let _ = view.update(cx, |view, cx| {
                view.geometry = match result {
                    Ok(geometry::Outcome::Current) => geometry::State::Installed,
                    Ok(geometry::Outcome::Finished(skipped)) => {
                        view.message = "Terrain and walls are built. The local server uses \
                                        them from its next start."
                            .into();
                        view.log_event(format!("[Setup] {}", view.message));
                        if !skipped.is_empty() {
                            view.log_event(format!(
                                "[Setup] These map packages make no sense, so their walls \
                                 are missing: {}",
                                skipped.join(", ")
                            ));
                        }
                        geometry::State::Finished
                    }
                    Ok(geometry::Outcome::Stopped) => {
                        view.log_event("[Setup] Stopped building terrain and walls.");
                        geometry::State::Stopped
                    }
                    Err(error) => {
                        view.message = format!(
                            "Could not build terrain and walls: {error}. You can still play."
                        );
                        view.log_event(format!("[Setup] {}", view.message));
                        geometry::State::Failed(error)
                    }
                };
                view.look_for_geometry(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start_server(&mut self, cx: &mut Context<Self>, waiting_percent: u8) {
        match server::start_local(&self.settings) {
            Ok(process) => {
                self.local_server = Some(process);
                self.startup = Some(StartupProgress {
                    stage: "Waiting for server...".into(),
                    percent: waiting_percent,
                });
                self.message = "Starting local Rust server...".into();
                self.log_event("[Server] Started tera-server.exe");
            }
            Err(error) => {
                self.startup = None;
                self.message = error.to_string();
                self.log_event(format!("[Server] Start failed: {error}"));
            }
        }
        cx.notify();
    }

    fn check_for_update(&mut self, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let found = executor
                .spawn(
                    async move { update::latest(&release::update_source(), &release::version()) },
                )
                .await;
            let _ = view.update(cx, |view, cx| {
                match found {
                    Ok(Some(found)) => {
                        view.log_event(format!("[Update] {} is available.", found.tag));
                        view.update = Some(found);
                    }
                    Ok(None) => {}
                    Err(error) => view.log_event(format!("[Update] Check failed: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Downloads and installs the newer release, then hands over to it.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(found) = self.update.clone() else {
            return;
        };
        if self.updating {
            return;
        }
        if self.local_server.is_some() || self.startup.is_some() {
            self.message = "Stop the local server before updating.".into();
            cx.notify();
            return;
        }
        self.updating = true;
        self.message = format!("Downloading {}...", found.tag);
        let root = self.settings.root.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let result = executor
                .spawn(async move {
                    let source = release::update_source();
                    let kind = update::install_kind(&root);
                    let package = update::download_verified(
                        &source,
                        &found,
                        kind,
                        &root.join("data/updates"),
                        |_, _| {},
                    )?;
                    match kind {
                        update::InstallKind::Installer => update::run_installer(&package),
                        update::InstallKind::Portable => {
                            update::apply_portable(&package, &root, release::PROTECTED)?;
                            let _ = std::fs::remove_file(&package);
                            update::restart()
                        }
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| match result {
                Ok(()) => cx.quit(),
                Err(error) => {
                    view.updating = false;
                    view.message = format!("Update failed: {error}");
                    view.log_event(format!("[Update] {}", view.message));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select TERA.exe".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(result) = selection.await else { return };
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok(Some(paths)) => {
                        if let Some(client) = paths.into_iter().next() {
                            view.message = match view
                                .settings
                                .set_client(client)
                                .and_then(|()| view.settings.save())
                            {
                                Ok(()) => {
                                    let path = view.settings.client_exe_path.display();
                                    view.log_event(format!("[Config] Client set to {path}"));
                                    "Client path saved.".into()
                                }
                                Err(error) => error.to_string(),
                            };
                        }
                    }
                    Ok(None) => {}
                    Err(error) => view.message = error.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_changelog(&mut self, cx: &mut Context<Self>) {
        let root = self.settings.root.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let (branch, commits) = executor
                .spawn(async move { changelog::load_changelog(&root, CHANGELOG_LIMIT) })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.branch = branch;
                view.commits = commits;
                view.page = 0;
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_status(&mut self, status: std::io::Result<server::Status>) {
        match status {
            Ok(status) if !self.stopping => {
                self.bridge_online = true;
                self.players = status.players;
                self.server_name = status.server;
            }
            _ => {
                self.bridge_online = false;
                self.players.clear();
            }
        }
    }

    fn sync_gm_targets(&mut self, cx: &mut Context<Self>) {
        let names = self.players.iter().map(|p| p.name.clone()).collect();
        self.gm.update(cx, |gm, cx| gm.set_targets(names, cx));
    }

    fn probe_now(&mut self, cx: &mut Context<Self>) {
        let host = self.settings.host.clone();
        let game_port = self.settings.port;
        let status_port = self.settings.status_port;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let (latency, status) = executor
                .spawn(async move {
                    (
                        probe::tcp_latency(&host, game_port, PROBE_TIMEOUT),
                        server::status(status_port),
                    )
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.game_latency = latency;
                view.apply_status(status);
                view.sync_gm_targets(cx);
                view.message = format!("Probe complete: {}", view.probe_summary());
                view.log_event(format!("[Probe] {}", view.message));
                cx.notify();
            });
        })
        .detach();
    }

    fn probe_summary(&self) -> String {
        format!(
            "Game :{} {}  |  Status :{} {}",
            self.settings.port,
            probe::describe(self.game_latency),
            self.settings.status_port,
            if self.bridge_online {
                "Online"
            } else {
                "Offline"
            }
        )
    }

    /// Sends GM commands one after another and reports each reply.
    fn run_gm(&mut self, commands: Vec<String>, target: Option<String>, cx: &mut Context<Self>) {
        let port = self.settings.status_port;
        let player = target
            .or_else(|| self.players.first().map(|p| p.name.clone()))
            .unwrap_or_default();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            for command in commands {
                let player = player.clone();
                let reply = executor
                    .spawn(async move { server::send_gm_command(port, &player, &command) })
                    .await;
                let failed = reply.is_err();
                let Ok(()) = view.update(cx, |view, cx| {
                    let (line, ok) = match reply {
                        Ok(message) => (message, true),
                        Err(error) => (format!("GM request failed: {error}"), false),
                    };
                    view.message = line.clone();
                    view.gm.update(cx, |gm, cx| gm.push_output(line, ok, cx));
                    cx.notify();
                }) else {
                    return;
                };
                if failed {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll(&self, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            loop {
                let Ok((host, game_port, status_port, log, fast_poll)) =
                    view.read_with(cx, |view, _| {
                        let s = &view.settings;
                        (
                            s.host.clone(),
                            s.port,
                            s.status_port,
                            s.root.join(server::SERVER_LOG),
                            view.startup.is_some() && view.local_server.is_some(),
                        )
                    })
                else {
                    break;
                };
                let (latency, status, tail) = executor
                    .spawn(async move {
                        (
                            probe::tcp_latency(&host, game_port, PROBE_TIMEOUT),
                            server::status(status_port),
                            tail_lines(&log, 18),
                        )
                    })
                    .await;
                let updated = view.update(cx, |view, cx| {
                    view.running_clients = view.clients.running();
                    view.game_latency = latency;
                    view.server_log_tail = tail;
                    if let Some(process) = &mut view.local_server {
                        match process.exit_status() {
                            Ok(Some(exit)) => {
                                view.local_server = None;
                                view.stopping = false;
                                view.startup = None;
                                let msg = if exit.success() {
                                    "Local server stopped.".into()
                                } else {
                                    // It may have written its last words after the look above.
                                    let log = view.settings.root.join(server::SERVER_LOG);
                                    view.server_log_tail = tail_lines(&log, 18);
                                    // The status line has no room for a long reason.
                                    view.tab = Tab::Logs;
                                    server::stop_reason(&view.server_log_tail).map_or_else(
                                        || {
                                            format!(
                                                "Server exited with {exit}. See {}.",
                                                server::SERVER_LOG
                                            )
                                        },
                                        |reason| format!("The server stopped: {reason}"),
                                    )
                                };
                                view.message = msg.clone();
                                view.log_event(format!("[Server] {msg}"));
                            }
                            Ok(None) => {}
                            Err(error) => view.message = error.to_string(),
                        }
                    }
                    view.apply_status(status);
                    if view.startup.is_some()
                        && view.local_server.is_some()
                        && (view.game_latency.is_some() || view.bridge_online)
                    {
                        view.startup = None;
                        view.message = if view.server_has_geometry {
                            "Local server is online, with terrain and walls.".into()
                        } else {
                            "Local server is online, without terrain and walls.".into()
                        };
                    }
                    view.sync_gm_targets(cx);
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
                let delay = if fast_poll {
                    Duration::from_millis(300)
                } else {
                    Duration::from_secs(2)
                };
                executor.timer(delay).await;
            }
        })
        .detach();
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let settings = Settings::load()?;
    let clients = ipc::Broker::new()?;
    Application::new().run(move |cx: &mut App| {
        emu_launcher_ui::init(cx, tera_theme());
        let bounds = Bounds::centered(None, size(px(1060.), px(680.)), cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let title = tera_brand().window_title;
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(900.), px(600.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_, cx| cx.new(move |cx| Launcher::new(settings, clients, cx)),
        )
        .expect("open launcher window");
        cx.activate(true);
    });
    Ok(())
}
