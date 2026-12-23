mod browser;
mod config;
mod pairing;
mod platform;
mod protocol;
mod server;

use std::{
    future::pending,
    io::{self, IsTerminal, Write},
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::{Parser, Subcommand};
use tokio::net::TcpListener;

use crate::{
    config::Config,
    pairing::Pairing,
    protocol::{Outcome, Status, TvCommand},
    server::{AppState, Connection},
};

#[derive(Parser)]
#[command(about = "A TV interface for a second display")]
struct Cli {
    #[arg(long, default_value = "iris.toml")]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Start Iris and open a TV session")]
    Run,
    #[command(about = "Open a tile on the TV")]
    Open { tile: String },
    #[command(about = "Play or pause the video on the TV")]
    PlayPause,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let config = Config::load(&cli.config)?;

    match cli.command {
        Command::Run => {
            let browser = match &config.browser {
                Some(browser) => browser.clone(),
                None => choose_browser()?,
            };
            run(config, &browser).await
        }
        Command::Open { tile } => send(&config, TvCommand::Open { tile }).await,
        Command::PlayPause => send(&config, TvCommand::PlayPause).await,
    }
}

fn choose_browser() -> Result<String> {
    let browsers = platform::installed_browsers();
    ensure!(
        !browsers.is_empty(),
        "no supported browser found; Iris needs a Chromium browser such as Chrome or Opera"
    );
    ensure!(
        io::stdin().is_terminal(),
        "set browser in the config file when running without a terminal"
    );

    println!("Open a TV session in which browser?");
    for (index, name) in browsers.iter().enumerate() {
        println!("  {}. {name}", index + 1);
    }
    loop {
        print!("Choose a number [1]: ");
        io::stdout().flush()?;
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer)? == 0 {
            bail!("no browser chosen");
        }
        let choice = match answer.trim() {
            "" => Some(1),
            text => text.parse::<usize>().ok(),
        };
        let browser = choice
            .and_then(|number| number.checked_sub(1))
            .and_then(|index| browsers.get(index));
        if let Some(browser) = browser {
            return Ok((*browser).to_owned());
        }
        println!("Enter a number from 1 to {}.", browsers.len());
    }
}

async fn run(config: Config, browser: &str) -> Result<()> {
    let port = config.server_port;
    let debug_port = config.debug_port;
    browser::ensure_port_is_free(port, "server_port").await?;
    browser::ensure_port_is_free(debug_port, "debug_port").await?;
    let pairing = Pairing::load(config.profile_dir()?.join("devices.toml"))?;
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .await
        .with_context(|| format!("could not listen on port {port}"))?;

    let state = AppState {
        config: Arc::new(config),
        session: Arc::new(OnceLock::new()),
        pairing: Arc::new(pairing),
        host_name: platform::local_host_name().await,
    };
    let app = server::router(state.clone()).into_make_service_with_connect_info::<Connection>();
    let open_tv = async {
        println!("Opening the TV session in {browser}...");
        let session = browser::open_session(&state.config, browser).await?;
        state
            .session
            .set(session)
            .map_err(|_| anyhow!("the TV session was already open"))?;
        println!("Ready. On your phone, on the same Wi-Fi, open:");
        println!("  {}", state.remote_urls().join("\n  or "));
        println!("Then enter the code shown on the TV page.");
        println!("On this computer, open http://localhost:{port}/rc (no code needed).");
        println!("Press Ctrl-C to stop Iris and close the TV session.");
        pending::<Result<()>>().await
    };

    let result = tokio::select! {
        result = axum::serve(listener, app) => result.context("server stopped unexpectedly"),
        result = open_tv => result,
        result = platform::shutdown_signal() => result,
    };
    if let Err(error) = browser::close(debug_port).await {
        eprintln!("could not close the TV browser: {error:#}");
    }
    result
}

async fn send(config: &Config, command: TvCommand) -> Result<()> {
    let url = format!("http://127.0.0.1:{}/api/command", config.server_port);
    let response = browser::http_client()?
        .post(url)
        .json(&command)
        .send()
        .await
        .context("could not reach Iris; is it running?")?;
    if !response.status().is_success() {
        bail!("{}", response.text().await?);
    }
    let outcome: Outcome = response.json().await?;
    println!(
        "{}",
        match outcome.status {
            Status::Opened => "Opened",
            Status::Playing => "Playing",
            Status::Paused => "Paused",
            Status::NoVideo => "No video on this page",
        }
    );
    Ok(())
}
