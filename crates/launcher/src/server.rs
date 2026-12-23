// SPDX-License-Identifier: AGPL-3.0-only
use crate::settings::Settings;
use emu_launcher_core::{
    gm_bridge::{GmBridgeClient, ServerStatus},
    process::ManagedProcess,
};
use serde::Deserialize;
use std::{env, io, path::PathBuf, process::Command, time::Duration};

/// TERA-specific online character entry reported by `GET /api/status`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct OnlinePlayer {
    pub name: String,
    #[serde(default)]
    pub zone: i32,
    #[serde(default)]
    pub level: i32,
}

pub type Status = ServerStatus<OnlinePlayer>;

pub const SERVER_LOG: &str = "data/rust_server.log";

pub fn start_local(settings: &Settings) -> io::Result<ManagedProcess> {
    let exe = env::var_os("TERA_SERVER_EXE")
        .map_or_else(
            || env::current_exe().map(|exe| exe.with_file_name("tera-server.exe")),
            |path| Ok(PathBuf::from(path)),
        )?
        .canonicalize()
        .map_err(|e| io::Error::new(e.kind(), format!("Could not find tera-server.exe: {e}")))?;
    let command = server_command(exe, settings);
    ManagedProcess::spawn(command, &settings.root.join(SERVER_LOG))
}

/// Why the server stopped by itself, if that is the last line of its log. Earlier runs are in the
/// same file.
pub fn stop_reason(log: &[String]) -> Option<&str> {
    let last = log.iter().rev().find(|line| !line.trim().is_empty())?;
    last.trim().strip_prefix("The server stopped: ")
}

pub fn status(port: u16) -> io::Result<Status> {
    GmBridgeClient::localhost(port)
        .timeout(Duration::from_secs(2))
        .status_as()
}

pub fn send_gm_command(port: u16, player: &str, command: &str) -> io::Result<String> {
    let reply = GmBridgeClient::localhost(port)
        .timeout(Duration::from_secs(3))
        .send_command(player, command)?;
    if reply.ok {
        Ok(reply.message)
    } else {
        Err(io::Error::other(reply.message))
    }
}

fn server_command(exe: PathBuf, settings: &Settings) -> Command {
    let mut command = Command::new(exe);
    command
        .current_dir(&settings.root)
        .arg("--managed")
        .env("TERA_PORT", settings.port.to_string())
        .env("TERA_STATUS_PORT", settings.status_port.to_string());
    for spec in crate::catalog::server_options() {
        if spec.is_active(&settings.server_options) {
            command.env(&spec.key, spec.value(&settings.server_options));
        } else {
            command.env_remove(&spec.key);
        }
    }

    command
}

/// The address the local server listens on, when other computers can reach it there.
pub fn open_address(settings: &Settings) -> Option<String> {
    let spec = crate::catalog::server_options()
        .into_iter()
        .find(|spec| spec.key == "TERA_BIND_ADDRESS")
        .filter(|spec| spec.is_active(&settings.server_options))?;
    let address = spec.value(&settings.server_options);
    let only_here = address.eq_ignore_ascii_case("localhost")
        || address
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.to_canonical().is_loopback());
    (!only_here).then(|| address.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_reason_in_the_log_is_told() {
        let log = |lines: &[&str]| {
            lines
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
        };
        let lines = log(&[
            "The server stopped: the port is taken",
            "INFO started",
            "The server stopped: The database data/tera.db was made by an older version",
        ]);
        assert_eq!(
            stop_reason(&lines),
            Some("The database data/tera.db was made by an older version")
        );
        let crashed = log(&["The server stopped: the port is taken", "INFO started"]);
        assert_eq!(stop_reason(&crashed), None, "that was an earlier run");
    }

    #[test]
    fn only_an_address_others_can_reach_is_open() {
        let mut settings = Settings::default();
        assert_eq!(open_address(&settings), None);
        for (address, open) in [
            ("127.0.0.1", false),
            ("localhost", false),
            ("::1", false),
            ("", false),
            ("0.0.0.0", true),
            ("::", true),
            ("192.168.1.20", true),
            ("my-pc", true),
        ] {
            let key = "TERA_BIND_ADDRESS".to_owned();
            settings.server_options.insert(key, address.into());
            assert_eq!(open_address(&settings).is_some(), open, "{address}");
        }
    }

    #[test]
    fn placeholders_stay_unset_and_overrides_reach_the_process() {
        let mut settings = Settings::default();
        settings
            .server_options
            .insert("TERA_TRACE_WORK_TRAVEL".into(), "1".into());
        settings
            .server_options
            .insert("TERA_SERVER_NAME".into(), " Example ".into());
        let command = server_command("test".into(), &settings);
        let vars: std::collections::BTreeMap<_, _> = command
            .get_envs()
            .map(|(key, value)| (key.to_str().unwrap(), value.map(|v| v.to_str().unwrap())))
            .collect();
        assert_eq!(vars["TERA_PORT"], Some("7801"));
        assert_eq!(vars["TERA_STATUS_PORT"], Some("7802"));
        assert_eq!(vars["TERA_SERVER_NAME"], Some("Example"));
        assert_eq!(vars["TERA_TRACE_WORK_TRAVEL"], Some("1"));
        assert_eq!(vars["TERA_DEBUG_PASSIVE_NPCS"], None);
        assert_eq!(vars["TERA_NPC_IMPACT_DEADLINES"], None);
        assert_eq!(vars["TERA_GAME_DATA_PATH"], None);
    }
}
