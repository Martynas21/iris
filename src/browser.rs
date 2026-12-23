use std::{path::Path, time::Duration};

use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    sync::Mutex,
    time::{sleep, timeout},
};
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::{
    config::Config,
    platform,
    protocol::{Outcome, Status},
};

const TOGGLE_PLAYBACK: &str = r#"
(async () => {
  const video = document.querySelector("video");
  if (!video) return "no_video";
  if (video.paused) {
    await video.play();
    return "playing";
  }
  video.pause();
  return "paused";
})()
"#;

#[derive(Deserialize)]
struct Version {
    #[serde(rename = "webSocketDebuggerUrl")]
    socket_url: String,
}

pub struct Session {
    debug_port: u16,
    tv_url: String,
    target_id: Mutex<String>,
}

impl Session {
    pub async fn navigate(&self, url: &str) -> Result<Outcome> {
        let result = self.call("Page.navigate", json!({ "url": url })).await?;
        if let Some(error) = result["errorText"].as_str() {
            bail!("could not open {url}: {error}");
        }
        Ok(Outcome {
            status: Status::Opened,
        })
    }

    pub async fn toggle_playback(&self) -> Result<Outcome> {
        let params = json!({
            "expression": TOGGLE_PLAYBACK,
            "awaitPromise": true,
            "returnByValue": true,
            "userGesture": true,
        });
        let mut result = self.call("Runtime.evaluate", params).await?;
        if let Some(details) = result.get("exceptionDetails") {
            bail!("the page refused play/pause: {details}");
        }
        let status = serde_json::from_value(result["result"]["value"].take())
            .context("unexpected play/pause result")?;
        Ok(Outcome { status })
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let target_id = self.open_tab().await?;
        let url = format!(
            "ws://127.0.0.1:{}/devtools/page/{target_id}",
            self.debug_port
        );
        call(&url, method, params).await
    }

    async fn open_tab(&self) -> Result<String> {
        let mut target_id = self.target_id.lock().await;
        let socket_url = browser_socket_url(self.debug_port)
            .await
            .context("could not reach the TV browser; restart Iris")?;
        if !tabs(&socket_url).await?.contains(&target_id) {
            *target_id = create_tab(&socket_url, &self.tv_url).await?;
        }
        Ok(target_id.clone())
    }
}

pub async fn ensure_port_is_free(port: u16, setting: &str) -> Result<()> {
    ensure!(
        TcpStream::connect(("127.0.0.1", port)).await.is_err(),
        "port {port} is already in use; close the previous Iris or its browser, or change {setting}"
    );
    Ok(())
}

pub async fn open_session(config: &Config, browser: &str) -> Result<Session> {
    let profiles = config.profile_dir()?;
    let name = Path::new(browser)
        .file_stem()
        .context("browser must be an app name or path")?;
    let args = [
        format!("--remote-debugging-port={}", config.debug_port),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        "--no-startup-window".to_owned(),
    ];
    platform::launch_in_background(browser, &profiles.join(name), &args).await?;

    let wait_for_browser = async {
        loop {
            if let Ok(url) = browser_socket_url(config.debug_port).await {
                return url;
            }
            sleep(Duration::from_millis(100)).await;
        }
    };
    let socket_url = timeout(Duration::from_secs(30), wait_for_browser)
        .await
        .with_context(|| format!("{browser} did not start within 30 seconds"))?;
    let tv_url = config.tv_url();
    let target_id = create_tab(&socket_url, &tv_url).await?;
    for restored in tabs(&socket_url).await? {
        if restored != target_id {
            let params = json!({ "targetId": restored });
            if let Err(error) = call(&socket_url, "Target.closeTarget", params).await {
                eprintln!("could not close a restored tab: {error:#}");
            }
        }
    }
    Ok(Session {
        debug_port: config.debug_port,
        tv_url,
        target_id: Mutex::new(target_id),
    })
}

async fn create_tab(socket_url: &str, url: &str) -> Result<String> {
    let params = json!({ "url": url, "newWindow": true, "background": true });
    let created = call(socket_url, "Target.createTarget", params).await?;
    let target_id = created["targetId"]
        .as_str()
        .context("the browser did not return a tab ID")?;
    Ok(target_id.to_owned())
}

async fn tabs(socket_url: &str) -> Result<Vec<String>> {
    let targets = call(socket_url, "Target.getTargets", json!({})).await?;
    let targets = targets["targetInfos"]
        .as_array()
        .context("the browser did not list its tabs")?;
    Ok(targets
        .iter()
        .filter(|target| target["type"] == "page")
        .filter_map(|target| target["targetId"].as_str().map(str::to_owned))
        .collect())
}

pub async fn close(debug_port: u16) -> Result<()> {
    let socket_url = browser_socket_url(debug_port).await?;
    call(&socket_url, "Browser.close", json!({})).await?;
    Ok(())
}

async fn browser_socket_url(debug_port: u16) -> Result<String> {
    let url = format!("http://127.0.0.1:{debug_port}/json/version");
    let version: Version = http_client()?
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(version.socket_url)
}

pub fn http_client() -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()?)
}

async fn call(url: &str, method: &str, params: Value) -> Result<Value> {
    let exchange = async {
        let (mut socket, _) = connect_async(url)
            .await
            .context("could not reach the TV browser; was the tab closed?")?;
        let request = json!({ "id": 1, "method": method, "params": params });
        socket.send(Message::text(request.to_string())).await?;
        while let Some(message) = socket.next().await {
            let Message::Text(text) = message? else {
                continue;
            };
            let mut reply: Value = serde_json::from_str(&text)?;
            if reply["id"] != 1 {
                continue;
            }
            if let Some(error) = reply.get("error") {
                bail!("{method} failed: {error}");
            }
            return Ok(reply["result"].take());
        }
        Err(anyhow!("the browser closed the connection"))
    };
    timeout(Duration::from_secs(15), exchange)
        .await
        .with_context(|| format!("{method} timed out"))?
}
