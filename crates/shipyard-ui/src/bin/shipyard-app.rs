//! Shipyard desktop app: starts the engine and API in-process on a free port, then opens the window.

use anyhow::{Context, Result};

fn main() -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("could not start the async runtime")?;
    // The runtime must outlive the window: it drives the server.
    let (_engine, port) = rt
        .block_on(crew::server::start_on_free_port(Some(
            shipyard_ui::app::desktop_hooks(),
        )))
        .context("could not start the Shipyard server")?;
    shipyard_ui::app::run(port);
    Ok(())
}
