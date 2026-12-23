// SPDX-License-Identifier: AGPL-3.0-only
use emu_launcher_core::{config::JsonConfig, options::OptionValues};
use serde::{Deserialize, Serialize};
use std::{
    env, io,
    path::{Path, PathBuf},
};

pub const CONFIG_PATH: &str = "data/launcher_config.json";

#[derive(Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub client_exe_path: PathBuf,
    pub host: String,
    pub port: u16,
    pub language: String,
    pub account: String,
    pub client_count: usize,
    pub server_options: OptionValues,
    /// Build terrain, walls and NPC paths after the server starts; stopping it turns this off.
    pub build_geometry: bool,
    #[serde(skip)]
    pub root: PathBuf,
    #[serde(skip)]
    pub status_port: u16,
    /// Running from a source checkout (`cargo run`): no self-update, Git changelog.
    #[serde(skip)]
    pub development: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            client_exe_path: PathBuf::from("client/Binaries/TERA.exe"),
            host: "127.0.0.1".into(),
            port: 7801,
            language: "EUR".into(),
            account: "dev".into(),
            client_count: 1,
            server_options: OptionValues::new(),
            build_geometry: true,
            root: PathBuf::new(),
            status_port: 7802,
            development: false,
        }
    }
}

impl Settings {
    pub fn load() -> io::Result<Self> {
        // A source checkout keeps its data in the repository; an installed or portable copy
        // keeps it next to the executables, whatever the working directory is.
        let cwd = env::current_dir()?;
        let checkout = cwd
            .ancestors()
            .find(|p| p.join("crates/launcher/Cargo.toml").is_file())
            .map(Path::to_path_buf);
        let development = checkout.is_some();
        let root = match checkout {
            Some(root) => root,
            None => env::current_exe()?
                .parent()
                .map_or_else(|| cwd.clone(), Path::to_path_buf),
        };
        let mut settings: Self = JsonConfig::new(root.join(CONFIG_PATH)).load()?;
        settings.root = root;
        settings.development = development;
        settings.status_port = 7802;
        if let Ok(value) = env::var("TERA_STATUS_PORT") {
            settings.status_port = value.parse().ok().filter(|&p| p != 0).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Invalid TERA_STATUS_PORT")
            })?;
        }
        if let Some(path) = env::var_os("TERA_CLIENT_EXE") {
            settings.client_exe_path = path.into();
        }
        let mut args = env::args().skip(1);
        while let Some(flag) = args.next() {
            let invalid = || {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Invalid option or value: {flag}"),
                )
            };
            let value = args.next().ok_or_else(invalid)?;
            match flag.as_str() {
                "--client" => settings.client_exe_path = Path::new(&value).into(),
                "--account" => settings.account = value,
                "--host" => settings.host = value,
                "--port" => {
                    settings.port = value.parse().ok().filter(|&p| p != 0).ok_or_else(invalid)?
                }
                "--lang" => settings.language = value,
                "--clients" => {
                    settings.client_count = value
                        .parse()
                        .ok()
                        .filter(|&n| (1..=4).contains(&n))
                        .ok_or_else(invalid)?
                }
                _ => return Err(invalid()),
            }
        }
        settings.client_count = settings.client_count.clamp(1, 4);
        if settings.client_exe_path.is_relative() {
            settings.client_exe_path = settings.root.join(&settings.client_exe_path);
        }
        Ok(settings)
    }

    fn config(&self) -> JsonConfig {
        JsonConfig::new(self.root.join(CONFIG_PATH))
    }

    pub fn save(&self) -> io::Result<()> {
        self.config().save(self)
    }

    pub fn multibox_accounts(&self) -> Vec<String> {
        emu_launcher_core::multibox_accounts(&self.account, self.client_count.clamp(1, 4))
    }

    pub fn set_client(&mut self, client: PathBuf) -> io::Result<()> {
        let client = client.canonicalize()?;
        if !client.is_file()
            || !client
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select a Windows executable",
            ));
        }
        self.client_exe_path = client;
        Ok(())
    }
}
