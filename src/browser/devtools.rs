//! A small client for the [Chrome DevTools Protocol][1], covering only what Iris uses.
//!
//! [1]: https://chromedevtools.github.io/devtools-protocol/

use std::{collections::HashMap, fmt, net::Ipv4Addr, time::Duration};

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
    sync::{mpsc, oneshot},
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
        Connection::open(&version.socket_url, None).await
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
        Connection::open(&self.tab_url(id), None).await
    }

    /// Connects to one tab, and passes on what happens there.
    pub async fn tab_with_events(
        &self,
        id: &TargetId,
    ) -> Result<(Connection, mpsc::UnboundedReceiver<Event>)> {
        let (sender, events) = mpsc::unbounded_channel();
        let connection = Connection::open(&self.tab_url(id), Some(sender)).await?;
        Ok((connection, events))
    }

    fn tab_url(&self, id: &TargetId) -> String {
        let (host, port) = (Ipv4Addr::LOCALHOST, self.port);
        format!("ws://{host}:{port}/devtools/page/{id}")
    }

    pub async fn close_browser(&self) -> Result<()> {
        self.browser().await?.run("Browser.close", json!({})).await
    }
}

/// A `DevTools` WebSocket, for the browser or for a tab. Its clones share it, and their calls don't
/// wait for each other.
#[derive(Clone, Debug)]
pub struct Connection {
    calls: mpsc::UnboundedSender<Call>,
}

#[derive(Debug)]
struct Call {
    method: String,
    params: Value,
    reply: oneshot::Sender<Reply>,
}

/// Something that happened, rather than an answer to a call.
#[derive(Debug, Deserialize)]
pub struct Event {
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Connection {
    async fn open(url: &str, events: Option<mpsc::UnboundedSender<Event>>) -> Result<Self> {
        let (socket, _) = timeout(TIMEOUT, connect_async(url))
            .await
            .context("connecting to the TV browser timed out")??;
        let (calls, receiver) = mpsc::unbounded_channel();
        tokio::spawn(exchange(socket, receiver, events));
        Ok(Self { calls })
    }

    /// Whether the tab or the browser is gone.
    pub fn is_closed(&self) -> bool {
        self.calls.is_closed()
    }

    /// Calls a method and returns its result.
    pub async fn call<R: DeserializeOwned>(&self, method: &str, params: Value) -> Result<R> {
        self.call_within(TIMEOUT, method, params).await
    }

    /// Calls a method that can take longer than others.
    pub async fn call_within<R: DeserializeOwned>(
        &self,
        limit: Duration,
        method: &str,
        params: Value,
    ) -> Result<R> {
        const CLOSED: &str = "the browser closed the connection";
        let (sender, receiver) = oneshot::channel();
        let call = Call {
            method: method.to_owned(),
            params,
            reply: sender,
        };
        self.calls.send(call).ok().context(CLOSED)?;
        let reply = timeout(limit, receiver)
            .await
            .with_context(|| format!("{method} timed out"))?
            .context(CLOSED)?;
        if let Some(error) = reply.error {
            bail!("{method} failed: {}", error.message);
        }
        serde_json::from_value(reply.result)
            .with_context(|| format!("unexpected result of {method}"))
    }

    /// Calls a method without waiting for it. Later calls are carried out after it.
    pub fn send(&self, method: &str, params: Value) -> Result<()> {
        let (reply, _) = oneshot::channel();
        let method = method.to_owned();
        let call = Call {
            method,
            params,
            reply,
        };
        self.calls
            .send(call)
            .ok()
            .context("the browser closed the connection")
    }

    /// Calls a method whose result doesn't matter.
    pub async fn run(&self, method: &str, params: Value) -> Result<()> {
        self.call::<IgnoredAny>(method, params).await?;
        Ok(())
    }
}

/// Sends the calls and hands out the replies and events, until either side is gone. Calls that are still
/// waiting then fail.
async fn exchange(
    mut socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    mut calls: mpsc::UnboundedReceiver<Call>,
    events: Option<mpsc::UnboundedSender<Event>>,
) {
    let mut waiting = HashMap::new();
    let mut last_id = 0;
    loop {
        tokio::select! {
            call = calls.recv() => {
                let Some(Call { method, params, reply }) = call else {
                    return;
                };
                // Some have given up.
                waiting.retain(|_, reply: &mut oneshot::Sender<Reply>| !reply.is_closed());
                last_id += 1;
                waiting.insert(last_id, reply);
                let request = json!({ "id": last_id, "method": method, "params": params });
                if socket.send(Message::text(request.to_string())).await.is_err() {
                    return;
                }
            }
            message = socket.next() => {
                let Some(Ok(message)) = message else {
                    return;
                };
                let Message::Text(text) = message else {
                    continue;
                };
                let Ok(reply) = serde_json::from_str::<Reply>(&text) else {
                    return;
                };
                if let Some(id) = reply.id {
                    if let Some(sender) = waiting.remove(&id) {
                        let _ = sender.send(reply);
                    }
                } else if let Some(events) = &events
                    && let Ok(event) = serde_json::from_str(&text)
                {
                    let _ = events.send(event);
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct Reply {
    id: Option<u32>,
    #[serde(default)]
    result: Value,
    error: Option<ProtocolError>,
}

#[derive(Debug, Deserialize)]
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
    #[serde(default)]
    pub url: String,
    /// The tab that opened this one.
    pub opener_id: Option<TargetId>,
}

/// The result of `Target.createTarget`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedTarget {
    pub target_id: TargetId,
}

/// The result of `Browser.getWindowForTarget`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub window_id: i64,
    pub bounds: Bounds,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    pub window_state: Option<String>,
}

/// The result of `SystemInfo.getProcessInfo`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Processes {
    pub process_info: Vec<ProcessInfo>,
}

#[derive(Debug, Deserialize)]
pub struct ProcessInfo {
    pub id: u32,
    #[serde(rename = "type")]
    pub kind: String,
}

/// The result of `Page.navigate`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Navigated {
    error_text: Option<String>,
}

impl Navigated {
    pub fn check(self, url: &str) -> Result<()> {
        match self.error_text {
            Some(error) => bail!("could not open {url}: {error}"),
            None => Ok(()),
        }
    }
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
