//! A small client for the [Chrome DevTools Protocol][1], covering only what Iris uses.
//!
//! [1]: https://chromedevtools.github.io/devtools-protocol/

use std::{fmt, net::Ipv4Addr, time::Duration};

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, IgnoredAny},
};
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    time::{sleep, timeout},
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

const TIMEOUT: Duration = Duration::from_secs(15);
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// A browser that was started with its remote debugging port open.
#[derive(Clone, Debug)]
pub struct DevTools {
    http: Client,
    port: u16,
}

impl DevTools {
    pub fn new(port: u16) -> Result<Self> {
        let http = Client::builder().no_proxy().timeout(TIMEOUT).build()?;
        Ok(Self { http, port })
    }

    /// Connects to the browser as a whole. Fails if it isn't running.
    pub async fn browser(&self) -> Result<Connection> {
        #[derive(Deserialize)]
        struct Version {
            #[serde(rename = "webSocketDebuggerUrl")]
            socket_url: String,
        }

        let url = format!("http://{}:{}/json/version", Ipv4Addr::LOCALHOST, self.port);
        let version: Version = self
            .http
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Connection::open(&version.socket_url).await
    }

    /// Waits for a browser that was just launched.
    pub async fn wait_until_started(&self) -> Result<()> {
        const POLL: Duration = Duration::from_millis(100);
        let started = async {
            while self.browser().await.is_err() {
                sleep(POLL).await;
            }
        };
        timeout(START_TIMEOUT, started).await.with_context(|| {
            format!(
                "it did not start within {} seconds",
                START_TIMEOUT.as_secs()
            )
        })
    }

    /// Connects to one tab. Fails if it was closed.
    pub async fn tab(&self, id: &TargetId) -> Result<Connection> {
        let (host, port) = (Ipv4Addr::LOCALHOST, self.port);
        Connection::open(&format!("ws://{host}:{port}/devtools/page/{id}")).await
    }

    pub async fn close_browser(&self) -> Result<()> {
        self.browser().await?.run("Browser.close", json!({})).await
    }
}

/// A `DevTools` WebSocket, for the browser or for a tab.
#[derive(Debug)]
pub struct Connection {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    last_id: u32,
}

impl Connection {
    async fn open(url: &str) -> Result<Self> {
        let (socket, _) = timeout(TIMEOUT, connect_async(url))
            .await
            .context("connecting to the TV browser timed out")??;
        Ok(Self { socket, last_id: 0 })
    }

    /// Calls a method and returns its result.
    pub async fn call<R: DeserializeOwned>(&mut self, method: &str, params: Value) -> Result<R> {
        timeout(TIMEOUT, self.exchange(method, params))
            .await
            .with_context(|| format!("{method} timed out"))?
    }

    /// Calls a method whose result doesn't matter.
    pub async fn run(&mut self, method: &str, params: Value) -> Result<()> {
        self.call::<IgnoredAny>(method, params).await?;
        Ok(())
    }

    async fn exchange<R: DeserializeOwned>(&mut self, method: &str, params: Value) -> Result<R> {
        self.last_id += 1;
        let request = json!({ "id": self.last_id, "method": method, "params": params });
        self.socket.send(Message::text(request.to_string())).await?;
        while let Some(message) = self.socket.next().await {
            let Message::Text(text) = message? else {
                continue;
            };
            let reply: Reply = serde_json::from_str(&text)?;
            // The rest are events.
            if reply.id != Some(self.last_id) {
                continue;
            }
            if let Some(error) = reply.error {
                bail!("{method} failed: {}", error.message);
            }
            return serde_json::from_value(reply.result)
                .with_context(|| format!("unexpected result of {method}"));
        }
        bail!("the browser closed the connection")
    }
}

#[derive(Deserialize)]
struct Reply {
    id: Option<u32>,
    #[serde(default)]
    result: Value,
    error: Option<ProtocolError>,
}

#[derive(Deserialize)]
struct ProtocolError {
    message: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TargetId(String);

impl fmt::Display for TargetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The result of `Target.getTargets`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Targets {
    pub target_infos: Vec<TargetInfo>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetInfo {
    pub target_id: TargetId,
    #[serde(rename = "type")]
    pub kind: String,
}

/// The result of `Target.createTarget`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedTarget {
    pub target_id: TargetId,
}

/// The result of `Page.navigate`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Navigated {
    pub error_text: Option<String>,
}

/// The result of `Page.getNavigationHistory`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationHistory {
    pub current_index: usize,
    pub entries: Vec<NavigationEntry>,
}

#[derive(Debug, Deserialize)]
pub struct NavigationEntry {
    pub id: i64,
    pub url: String,
}

/// The result of `Runtime.evaluate`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Evaluated {
    pub result: RemoteObject,
    pub exception_details: Option<ExceptionDetails>,
}

#[derive(Debug, Deserialize)]
pub struct RemoteObject {
    /// Null for `undefined` too.
    #[serde(default)]
    pub value: Value,
}

#[derive(Debug, Deserialize)]
pub struct ExceptionDetails {
    text: String,
    exception: Option<Exception>,
}

#[derive(Debug, Deserialize)]
struct Exception {
    description: Option<String>,
}

/// The error's message, without its stack trace.
impl fmt::Display for ExceptionDetails {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let description = self
            .exception
            .as_ref()
            .and_then(|exception| exception.description.as_deref())
            .and_then(|description| description.lines().next());
        f.write_str(description.unwrap_or(&self.text))
    }
}
