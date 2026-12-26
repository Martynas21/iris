//! Runs Iris: the server and the TV browser, until either stops or the user quits.

use std::{future::pending, net::Ipv4Addr, sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
use tokio::net::{TcpListener, TcpStream};

use crate::{
    browser::{DevTools, Session},
    config::Config,
    pairing::Pairing,
    platform,
    server::{self, AppState},
};

/// How long a browser that's still starting gets, once the user has quit.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn run(config: Config, browser: &str) -> Result<()> {
    let port = config.server_port;
    ensure_port_is_free(port, "server_port").await?;
    ensure_port_is_free(config.debug_port, "debug_port").await?;
    let pairing = Pairing::load(config.profile_dir()?.join("devices.toml"))?;
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .await
        .with_context(|| format!("could not listen on port {port}"))?;

    let devtools = DevTools::new(config.debug_port)?;
    let state = Arc::new(AppState {
        host_name: platform::local_host_name().await,
        locale: platform::locale().await,
        ..AppState::new(config, pairing)
    });
    let result = tokio::select! {
        result = server::serve(listener, state.clone()) => result.context("server stopped unexpectedly"),
        result = open_tv(&state, devtools.clone(), browser) => result,
        result = platform::shutdown_signal() => result,
    };
    let is_starting = result.is_ok() && state.session.get().is_none();
    tokio::select! {
        closed = close_tv(&devtools, is_starting) => if let Err(error) = closed {
            eprintln!("could not close the TV browser: {error:#}");
        },
        // Asking again quits at once.
        _ = platform::shutdown_signal() => {}
    }
    result
}

/// Opens the TV session and says how to use it. Returns only if that fails.
async fn open_tv(state: &AppState, devtools: DevTools, browser: &str) -> Result<()> {
    println!("Opening the TV session in {browser}...");
    let session = Session::launch(devtools, &state.config, browser).await?;
    state
        .session
        .set(session)
        .map_err(|_| anyhow!("the TV session was already open"))?;
    println!("Ready. On your phone, on the same Wi-Fi, open:");
    println!("  {}", state.remote_urls().join("\n  or "));
    println!("Then enter the code shown on the TV.");
    println!(
        "On this computer, open http://localhost:{}/rc (no code needed).",
        state.config.server_port
    );
    println!("Press Ctrl-C to stop Iris and close the TV session.");
    pending().await
}

/// Closes the browser, first waiting for it if it's still on its way.
async fn close_tv(devtools: &DevTools, is_starting: bool) -> Result<()> {
    if is_starting {
        devtools.wait_until_started(CLOSE_TIMEOUT).await?;
    }
    devtools.close_browser().await
}

async fn ensure_port_is_free(port: u16, setting: &str) -> Result<()> {
    ensure!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err(),
        "port {port} is already in use; close the previous Iris or its browser, or change {setting}"
    );
    Ok(())
}
