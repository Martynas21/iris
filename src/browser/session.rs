use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde::{Deserialize, Serialize};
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
    protocol::{Outcome, Page, Status},
};

const PAGE: &str = concat!(
    "(action, text) => (",
    include_str!("page.js"),
    ")(action, text, [",
    include_str!("sites/youtube.js"),
    ",",
    include_str!("sites/netflix.js"),
    "],",
    include_str!("screen.js"),
    ")"
);

const VOLUME_STEP: u8 = 10;
// How long the home page's scripts get. Its closing animation takes 900 ms.
const HOME_SCRIPT_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy)]
pub enum VolumeChange {
    Up,
    Down,
    ToggleMute,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct Audio {
    level: u8,
    muted: bool,
}

impl Audio {
    fn after(self, change: VolumeChange) -> Self {
        match change {
            VolumeChange::Up => Self {
                level: self.level.saturating_add(VOLUME_STEP).min(100),
                muted: false,
            },
            VolumeChange::Down => Self {
                level: self.level.saturating_sub(VOLUME_STEP),
                ..self
            },
            VolumeChange::ToggleMute => Self {
                muted: !self.muted,
                ..self
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reaction {
    Done(Status),
    Navigate(String),
    Mouse {
        x: f64,
        y: f64,
        action: MouseAction,
        by: f64,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum MouseAction {
    Move,
    Click,
    Scroll,
}

#[derive(Deserialize)]
struct Version {
    #[serde(rename = "webSocketDebuggerUrl")]
    socket_url: String,
}

pub struct Session {
    debug_port: u16,
    tv_url: String,
    target_id: Mutex<String>,
    // How many times a page has been asked for, so that a waiting `open` can tell it's out of date.
    navigations: AtomicU64,
    audio: Mutex<Option<Audio>>,
}

impl Session {
    pub async fn navigate(&self, url: &str) -> Result<Outcome> {
        self.start_navigation();
        self.load(url).await
    }

    // Like `navigate`, but the home page first plays its closing animation.
    pub async fn open(&self, url: &str) -> Result<Outcome> {
        let navigation = self.start_navigation();
        // The app opens even if the animation fails.
        let _ = self.run_on_home("closeIris()").await;
        if self.navigations.load(Ordering::Relaxed) != navigation {
            return Ok(Outcome {
                status: Status::Done,
            });
        }
        self.load(url).await
    }

    // Shows the home page. One that's already there isn't reloaded, so its picture carries on.
    pub async fn home(&self) -> Result<Outcome> {
        self.start_navigation();
        if self.reopen_home().await {
            return Ok(Outcome {
                status: Status::Opened,
            });
        }
        self.load(&self.tv_url).await
    }

    // False if the tab isn't on the home page, or the page's scripts can't reopen it.
    async fn reopen_home(&self) -> bool {
        let reopened = self.run_on_home("(reopenIris(), true)").await;
        matches!(reopened, Ok(Value::Bool(true)))
    }

    // Runs the script only if the tab is on the home page, and returns false if it isn't.
    async fn run_on_home(&self, script: &str) -> Result<Value> {
        let script = format!("location.href === {} && {script}", json!(self.tv_url));
        timeout(HOME_SCRIPT_TIMEOUT, self.evaluate(&script))
            .await
            .context("the home page took too long")?
    }

    fn start_navigation(&self) -> u64 {
        self.navigations.fetch_add(1, Ordering::Relaxed) + 1
    }

    async fn load(&self, url: &str) -> Result<Outcome> {
        let result = self.call("Page.navigate", json!({ "url": url })).await?;
        if let Some(error) = result["errorText"].as_str() {
            bail!("could not open {url}: {error}");
        }
        Ok(Outcome {
            status: Status::Opened,
        })
    }

    pub async fn change_volume(&self, change: VolumeChange) -> Result<Outcome> {
        let mut remembered = self.audio.lock().await;
        let current: Option<Audio> =
            serde_json::from_value(self.evaluate(&page_script("audio", "")).await?)
                .context("unexpected volume result")?;
        let Some(current) = current else {
            return Ok(Outcome {
                status: Status::NoVideo,
            });
        };
        let audio = current.after(change);
        let text = serde_json::to_string(&audio)?;
        // Chrome pauses a video that's unmuted without the user.
        self.evaluate_as_user(&page_script("set_audio", &text))
            .await?;
        *remembered = Some(audio);
        let status = if audio.muted {
            Status::Muted
        } else {
            Status::Volume(audio.level)
        };
        Ok(Outcome { status })
    }

    pub async fn read_page(&self) -> Result<Page> {
        let remembered = *self.audio.lock().await;
        let text = serde_json::to_string(&remembered)?;
        let script = page_script("read", &text);
        // Reading also restores the remembered volume, which can unmute a video.
        let page = if remembered.is_some() {
            self.evaluate_as_user(&script).await?
        } else {
            self.evaluate(&script).await?
        };
        let mut page: Page = serde_json::from_value(page).context("unexpected page contents")?;
        page.home = page.url == self.tv_url;
        Ok(page)
    }

    pub async fn act(&self, action: &str, text: &str) -> Result<Outcome> {
        let script = page_script(action, text);
        // These can start a video, which a page may only do on behalf of the user.
        let reaction = if matches!(action, "toggle" | "select" | "seek" | "skip") {
            self.evaluate_as_user(&script).await?
        } else {
            self.evaluate(&script).await?
        };
        let status = match serde_json::from_value(reaction).context("unexpected page result")? {
            Reaction::Done(status) => status,
            Reaction::Navigate(url) => return self.navigate(&url).await,
            Reaction::Mouse { x, y, action, by } => {
                self.mouse(x, y, action, by).await?;
                Status::Done
            }
        };
        Ok(Outcome { status })
    }

    async fn mouse(&self, x: f64, y: f64, action: MouseAction, by: f64) -> Result<()> {
        let events: &[&str] = match action {
            MouseAction::Move => &["mouseMoved"],
            MouseAction::Click => &["mouseMoved", "mousePressed", "mouseReleased"],
            MouseAction::Scroll => &["mouseWheel"],
        };
        for event in events {
            let mut params = json!({ "type": event, "x": x, "y": y });
            match *event {
                "mousePressed" | "mouseReleased" => {
                    params["button"] = "left".into();
                    params["clickCount"] = 1.into();
                }
                "mouseWheel" => {
                    params["deltaX"] = 0.into();
                    params["deltaY"] = by.into();
                }
                _ => {}
            }
            self.call("Input.dispatchMouseEvent", params).await?;
        }
        Ok(())
    }

    pub async fn back(&self) -> Result<Outcome> {
        self.start_navigation();
        let history = self.call("Page.getNavigationHistory", json!({})).await?;
        if let Some(entry) = previous_entry(&history, &self.tv_url) {
            let params = json!({ "entryId": entry });
            self.call("Page.navigateToHistoryEntry", params).await?;
        } else {
            // An app may have been about to open, leaving the home page closing.
            self.reopen_home().await;
        }
        Ok(Outcome {
            status: Status::Done,
        })
    }

    async fn evaluate(&self, expression: &str) -> Result<Value> {
        self.run_script(expression, false).await
    }

    // The page counts this as the user's own action from then on, so it may also ask them to
    // confirm before they leave it.
    async fn evaluate_as_user(&self, expression: &str) -> Result<Value> {
        self.run_script(expression, true).await
    }

    async fn run_script(&self, expression: &str, user_gesture: bool) -> Result<Value> {
        let params = json!({
            "expression": expression,
            "awaitPromise": true,
            "returnByValue": true,
            "userGesture": user_gesture,
        });
        let mut result = self.call("Runtime.evaluate", params).await?;
        if let Some(details) = result.get("exceptionDetails") {
            bail!("the page refused the command: {details}");
        }
        Ok(result["result"]["value"].take())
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

fn page_script(action: &str, text: &str) -> String {
    format!("({PAGE})({}, {})", json!(action), json!(text))
}

fn previous_entry(history: &Value, tv_url: &str) -> Option<i64> {
    let current = usize::try_from(history["currentIndex"].as_u64()?).ok()?;
    let entries = history["entries"].as_array()?;
    if entries.get(current)?["url"] == tv_url {
        return None;
    }
    entries.get(current.checked_sub(1)?)?["id"].as_i64()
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
        "--disable-backgrounding-occluded-windows".to_owned(),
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
        navigations: AtomicU64::new(0),
        audio: Mutex::new(None),
    })
}

async fn create_tab(socket_url: &str, url: &str) -> Result<String> {
    let params = json!({ "url": url, "newWindow": true, "background": true });
    let created = call(socket_url, "Target.createTarget", params).await?;
    let target_id = created["targetId"]
        .as_str()
        .context("the browser did not return a tab ID")?;
    // Opera GX adds its own pinned tab to new windows and selects that instead.
    let params = json!({ "targetId": target_id });
    call(socket_url, "Target.activateTarget", params).await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_reaches_the_page_only_as_text() {
        for text in [
            r#"x"); document.title = "changed"; (""#,
            r#"back\slash 'quotes' `${1}`"#,
            "two\nlines\u{2028}ąž 🎬",
        ] {
            let script = page_script("search", text);
            let argument = script
                .strip_prefix(&format!("({PAGE})(\"search\", "))
                .and_then(|rest| rest.strip_suffix(')'))
                .unwrap();
            assert_eq!(serde_json::from_str::<String>(argument).unwrap(), text);
        }
    }

    #[test]
    fn volume_stays_between_0_and_100() {
        let audio = |level| Audio {
            level,
            muted: false,
        };
        assert_eq!(audio(50).after(VolumeChange::Up), audio(60));
        assert_eq!(audio(50).after(VolumeChange::Down), audio(40));
        assert_eq!(audio(95).after(VolumeChange::Up), audio(100));
        assert_eq!(audio(100).after(VolumeChange::Up), audio(100));
        assert_eq!(audio(5).after(VolumeChange::Down), audio(0));
        assert_eq!(audio(0).after(VolumeChange::Down), audio(0));
    }

    #[test]
    fn unmuting_restores_the_previous_level() {
        let audio = Audio {
            level: 70,
            muted: false,
        };
        let muted = audio.after(VolumeChange::ToggleMute);
        assert!(muted.muted);
        assert_eq!(muted.after(VolumeChange::ToggleMute), audio);
        assert!(!muted.after(VolumeChange::Up).muted);
        assert!(muted.after(VolumeChange::Down).muted);
    }

    #[test]
    fn back_goes_to_the_previous_page_but_never_leaves_the_home_page() {
        let tv = "http://127.0.0.1:7777/tv";
        let history = |current: usize| {
            json!({
                "currentIndex": current,
                "entries": [
                    { "id": 10, "url": "https://example.com/first" },
                    { "id": 11, "url": tv },
                    { "id": 12, "url": "https://example.com/browse" },
                    { "id": 13, "url": "https://example.com/watch" },
                ],
            })
        };
        assert_eq!(previous_entry(&history(3), tv), Some(12));
        assert_eq!(previous_entry(&history(2), tv), Some(11));
        assert_eq!(previous_entry(&history(1), tv), None);
        assert_eq!(previous_entry(&history(0), tv), None);
    }
}
