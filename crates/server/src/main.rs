// SPDX-License-Identifier: AGPL-3.0-only

use std::{env, io, process::ExitCode};
use tera_server::{ServerConfig, logging, spawn_server};

#[tokio::main]
async fn main() -> ExitCode {
    logging::init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        // As text for the person who started the server, not in its debug form.
        Err(error) => {
            eprintln!("The server stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> io::Result<()> {
    let managed = env::args_os().any(|arg| arg == "--managed");
    let server = spawn_server(ServerConfig::from_env()?).await?;
    server.run_until(emu_runtime::shutdown(managed)).await
}
