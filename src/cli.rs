//! The command line.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::{app, browser_choice, client, config::Config, protocol::TvCommand};

/// A TV interface for a second display
#[derive(Debug, Parser)]
pub struct Cli {
    #[arg(long, default_value = "iris.toml")]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start Iris and open a TV session
    Run {
        /// Ask which browser to use, even if one is saved
        #[arg(long)]
        choose_browser: bool,
    },
    /// Open a tile on the TV
    Open { tile: String },
    /// Play or pause the video on the TV
    PlayPause,
    /// Show the pairing code on the TV
    Pair,
}

impl Cli {
    pub async fn run(self) -> Result<()> {
        let config = Config::load(&self.config)?;
        let command = match self.command {
            Command::Run { choose_browser } => {
                let browser = browser_choice::select(&config, choose_browser)?;
                return app::run(config, &browser).await;
            }
            Command::Open { tile } => TvCommand::Open { tile },
            Command::PlayPause => TvCommand::PlayPause,
            Command::Pair => TvCommand::ShowPairing,
        };
        println!("{}", client::send(config.server_port, &command).await?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn arguments_are_defined_consistently() {
        Cli::command().debug_assert();
    }
}
