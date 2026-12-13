// SPDX-License-Identifier: AGPL-3.0-only

use std::{env, io};
use tera_server::{ServerConfig, logging, spawn_server};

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

#[tokio::main]
async fn main() -> io::Result<()> {
    logging::init();
    let managed = env::args_os().any(|arg| arg == "--managed");
    let server = spawn_server(ServerConfig::from_env()?).await?;
    server.run_until(shutdown(managed)).await
}
