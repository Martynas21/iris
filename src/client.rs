//! Sends commands to the Iris that's already running on this computer.

use std::time::Duration;

use anyhow::{Result, bail};
use reqwest::Client;

use crate::protocol::{Outcome, Status, TvCommand};

/// Every step of a command has a shorter limit of its own, so this is only for when Iris hangs.
const TIMEOUT: Duration = Duration::from_mins(1);

pub async fn send(server_port: u16, command: &TvCommand) -> Result<Status> {
    let response = Client::builder()
        .no_proxy()
        .timeout(TIMEOUT)
        .build()?
        .post(format!("http://127.0.0.1:{server_port}/api/command"))
        .json(command)
        .send()
        .await
        .map_err(|error| {
            let reason = if error.is_connect() {
                "could not reach Iris; is it running?"
            } else {
                "Iris did not answer"
            };
            anyhow::Error::new(error).context(reason)
        })?;
    if !response.status().is_success() {
        bail!("{}", response.text().await?);
    }
    let Outcome { status } = response.json().await?;
    Ok(status)
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use axum::{Json, Router, http::StatusCode, routing::post};
    use tokio::net::TcpListener;

    use super::*;

    /// Serves one answer to every command, and returns the port.
    async fn iris(status: StatusCode, body: &'static str) -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let answer = async move |Json(_): Json<TvCommand>| (status, body);
        let app = Router::new().route("/api/command", post(answer));
        tokio::spawn(async { axum::serve(listener, app).await });
        port
    }

    #[tokio::test]
    async fn returns_what_became_of_the_command() {
        let port = iris(StatusCode::OK, r#"{"status":{"volume":60}}"#).await;
        let status = send(port, &TvCommand::VolumeUp).await.unwrap();
        assert_eq!(status, Status::Volume(60));
        assert_eq!(status.to_string(), "Volume 60%");
    }

    #[tokio::test]
    async fn passes_on_why_a_command_failed() {
        let port = iris(StatusCode::NOT_FOUND, "no tile named Music").await;
        let error = send(port, &TvCommand::Home).await.unwrap_err();
        assert_eq!(error.to_string(), "no tile named Music");
    }

    #[tokio::test]
    async fn says_if_iris_is_not_running() {
        // A port that was free a moment ago.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let error = send(port, &TvCommand::Home).await.unwrap_err();
        assert_eq!(error.to_string(), "could not reach Iris; is it running?");
    }
}
