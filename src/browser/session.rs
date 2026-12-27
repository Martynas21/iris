use std::{
    ffi::OsString,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::{sync::Mutex, time::timeout};

use super::{
    audio::{Audio, VolumeChange},
    devtools::{
        Connection, CreatedTarget, DevTools, Evaluated, Navigated, NavigationHistory, TargetId,
        Targets,
    },
    glide::Glide,
    script::{PageAction, Reaction},
};
use crate::{
    config::Config,
    platform,
    protocol::{Page, Status},
};

/// How long the home page's scripts get. Its closing animation takes 900 ms.
const HOME_SCRIPT_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug)]
struct Tab {
    id: TargetId,
    /// Kept open, because connecting for each command would slow down the pointer and scrolling.
    connection: Option<Connection>,
}

/// The browser tab that's shown on the TV.
#[derive(Debug)]
pub struct Session {
    devtools: DevTools,
    home_url: String,
    tab: Mutex<Tab>,
    glide: Glide,
    /// How many times a page has been asked for, so that a waiting `open` can tell it's out of date.
    navigations: AtomicU64,
    /// The volume last set from a phone, to carry over to other pages.
    audio: Mutex<Option<Audio>>,
}

impl Session {
    /// Starts the browser and shows the home page in it.
    pub async fn launch(devtools: DevTools, config: &Config, browser: &str) -> Result<Self> {
        let name = Path::new(browser)
            .file_stem()
            .context("browser must be an app name or path")?;
        let mut profile = OsString::from("--user-data-dir=");
        profile.push(config.profile_dir()?.join(name));
        let debug_port = format!("--remote-debugging-port={}", config.debug_port);
        platform::launch_in_background(
            browser,
            [
                profile,
                debug_port.into(),
                "--no-first-run".into(),
                "--no-default-browser-check".into(),
                "--no-startup-window".into(),
                "--disable-backgrounding-occluded-windows".into(),
            ],
        )
        .await?;

        devtools
            .wait_until_started()
            .await
            .with_context(|| format!("could not start {browser}"))?;
        Self::attach(devtools, config.home_url()).await
    }

    /// Shows the home page in a browser that's already running, and closes its other tabs.
    pub async fn attach(devtools: DevTools, home_url: String) -> Result<Self> {
        let browser = devtools.browser().await?;
        let tab = create_tab(&browser, &home_url).await?;
        for restored in tabs(&browser).await? {
            if restored == tab {
                continue;
            }
            let params = json!({ "targetId": restored });
            if let Err(error) = browser.run("Target.closeTarget", params).await {
                eprintln!("could not close a restored tab: {error:#}");
            }
        }
        Ok(Self {
            devtools,
            home_url,
            tab: Mutex::new(Tab {
                id: tab,
                connection: None,
            }),
            glide: Glide::default(),
            navigations: AtomicU64::new(0),
            audio: Mutex::new(None),
        })
    }

    /// Opens an app. The home page first plays its closing animation.
    pub async fn open(&self, url: &str) -> Result<Status> {
        let navigation = self.start_navigation();
        // The app opens even if the animation fails.
        let _ = self.run_on_home("closeIris()").await;
        self.load(url, navigation).await
    }

    /// Shows the home page. One that's already there isn't reloaded, so its picture carries on.
    pub async fn home(&self) -> Result<Status> {
        let navigation = self.start_navigation();
        self.connect()
            .await?
            .run("Page.stopLoading", json!({}))
            .await?;
        if self.reopen_home().await {
            return Ok(Status::Opened);
        }
        self.load(&self.home_url, navigation).await
    }

    /// Goes back a page, but never past the home page.
    pub async fn back(&self) -> Result<Status> {
        self.start_navigation();
        let tab = self.connect().await?;
        // Until an app appears, the home page is still there, and going back is staying on it.
        tab.run("Page.stopLoading", json!({})).await?;
        let history = tab.call("Page.getNavigationHistory", json!({})).await?;
        if let Some(entry) = previous_entry(&history, &self.home_url) {
            let params = json!({ "entryId": entry });
            tab.run("Page.navigateToHistoryEntry", params).await?;
        } else {
            // An app may have been about to open, leaving the home page closing.
            self.reopen_home().await;
        }
        Ok(Status::Done)
    }

    pub async fn change_volume(&self, change: VolumeChange) -> Result<Status> {
        // Held throughout, so that two phones' changes add up.
        let mut remembered = self.audio.lock().await;
        let current: Option<Audio> = self.run_action(&PageAction::GetAudio).await?;
        let Some(current) = current else {
            return Ok(Status::NoVideo);
        };
        let audio = current.after(change);
        let () = self.run_action(&PageAction::SetAudio(audio)).await?;
        *remembered = Some(audio);
        Ok(audio.into())
    }

    /// Describes the page for the phones. Also restores the remembered volume on a new page.
    pub async fn read_page(&self) -> Result<Page> {
        let remembered = *self.audio.lock().await;
        let mut page: Page = self.run_action(&PageAction::Read(remembered)).await?;
        page.home = page.url == self.home_url;
        Ok(page)
    }

    /// Has the page do something, and does what the page leaves to Iris.
    pub async fn act(&self, action: &PageAction) -> Result<Status> {
        let navigation = self.navigations.load(Ordering::Relaxed);
        match self.run_action(action).await? {
            Reaction::Done(status) => return Ok(status),
            Reaction::Navigate(url) => {
                self.glide.stop();
                // Not if another page has been asked for while the script ran.
                let next = navigation + 1;
                let is_latest = self.navigations.compare_exchange(
                    navigation,
                    next,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                );
                return match is_latest {
                    Ok(_) => self.load(&url, next).await,
                    Err(_) => Ok(Status::Done),
                };
            }
            Reaction::MoveTo { x, y } => {
                self.send_mouse([json!({ "type": "mouseMoved", "x": x, "y": y })])
                    .await?;
            }
            Reaction::Click { x, y } => {
                // Or the page would move away under the pointer.
                self.glide.stop();
                let button = |kind| json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 });
                self.send_mouse([
                    json!({ "type": "mouseMoved", "x": x, "y": y }),
                    button("mousePressed"),
                    button("mouseReleased"),
                ])
                .await?;
            }
            Reaction::Wheel { x, y, by } => {
                self.glide.push(self.connect().await?, x, y, by);
            }
        }
        Ok(Status::Done)
    }

    async fn send_mouse(&self, events: impl IntoIterator<Item = Value>) -> Result<()> {
        let tab = self.connect().await?;
        for event in events {
            tab.run("Input.dispatchMouseEvent", event).await?;
        }
        Ok(())
    }

    fn start_navigation(&self) -> u64 {
        self.glide.stop();
        self.navigations.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Loads a page, unless another has been asked for since the given navigation.
    async fn load(&self, url: &str, navigation: u64) -> Result<Status> {
        let tab = self.connect().await?;
        let is_latest = || self.navigations.load(Ordering::Relaxed) == navigation;
        if !is_latest() {
            return Ok(Status::Done);
        }
        let navigated: Navigated = tab.call("Page.navigate", json!({ "url": url })).await?;
        if !is_latest() {
            // Stopping a page from loading counts as an error.
            return Ok(Status::Done);
        }
        if let Some(error) = navigated.error_text {
            bail!("could not open {url}: {error}");
        }
        Ok(Status::Opened)
    }

    /// False if the tab isn't on the home page, or the page's scripts can't reopen it.
    async fn reopen_home(&self) -> bool {
        self.run_on_home("(reopenIris(), true)")
            .await
            .is_ok_and(|reopened| reopened == true)
    }

    /// Runs the script only if the tab is on the home page, and returns false if it isn't.
    async fn run_on_home(&self, script: &str) -> Result<Value> {
        let script = format!("location.href === {} && {script}", json!(self.home_url));
        let tab = self.connect().await?;
        timeout(HOME_SCRIPT_TIMEOUT, evaluate(&tab, &script, false))
            .await
            .context("the home page took too long")?
    }

    async fn run_action<T: DeserializeOwned>(&self, action: &PageAction) -> Result<T> {
        let tab = self.connect().await?;
        evaluate(&tab, &action.to_string(), action.needs_user()).await
    }

    /// Connects to the TV's tab, or to a new one if it was closed.
    async fn connect(&self) -> Result<Connection> {
        // Held until there's a connection, so that only one tab is opened.
        let mut tab = self.tab.lock().await;
        if let Some(connection) = &tab.connection
            && !connection.is_closed()
        {
            return Ok(connection.clone());
        }
        let connection = if let Ok(connection) = self.devtools.tab(&tab.id).await {
            connection
        } else {
            let browser = self
                .devtools
                .browser()
                .await
                .context("could not reach the TV browser; restart Iris")?;
            if !tabs(&browser).await?.contains(&tab.id) {
                tab.id = create_tab(&browser, &self.home_url).await?;
            }
            self.devtools.tab(&tab.id).await?
        };
        tab.connection = Some(connection.clone());
        Ok(connection)
    }
}

/// With `as_user`, the page counts this as the user's own action from then on, so it may also ask
/// them to confirm before they leave it.
async fn evaluate<T: DeserializeOwned>(
    tab: &Connection,
    expression: &str,
    as_user: bool,
) -> Result<T> {
    let params = json!({
        "expression": expression,
        "awaitPromise": true,
        "returnByValue": true,
        "userGesture": as_user,
    });
    let evaluated: Evaluated = tab.call("Runtime.evaluate", params).await?;
    if let Some(details) = evaluated.exception_details {
        bail!("the page refused the command: {details}");
    }
    serde_json::from_value(evaluated.result.value).context("unexpected answer from the page")
}

fn previous_entry(history: &NavigationHistory, home_url: &str) -> Option<i64> {
    let current = history.entries.get(history.current_index)?;
    if current.url == home_url {
        return None;
    }
    let previous = history.current_index.checked_sub(1)?;
    Some(history.entries.get(previous)?.id)
}

async fn create_tab(browser: &Connection, url: &str) -> Result<TargetId> {
    let params = json!({ "url": url, "newWindow": true, "background": true });
    let created: CreatedTarget = browser.call("Target.createTarget", params).await?;
    // Opera GX adds its own pinned tab to new windows and selects that instead. A failure here
    // mustn't lose track of the tab, or each attempt would open another.
    let params = json!({ "targetId": created.target_id });
    if let Err(error) = browser.run("Target.activateTarget", params).await {
        eprintln!("could not bring the TV's tab to the front: {error:#}");
    }
    Ok(created.target_id)
}

async fn tabs(browser: &Connection) -> Result<Vec<TargetId>> {
    let targets: Targets = browser.call("Target.getTargets", json!({})).await?;
    Ok(targets
        .target_infos
        .into_iter()
        .filter(|target| target.kind == "page")
        .map(|target| target.target_id)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::devtools::NavigationEntry;

    #[test]
    fn back_goes_to_the_previous_page_but_never_leaves_the_home_page() {
        let home = "http://127.0.0.1:7777/tv";
        let history = |current_index| NavigationHistory {
            current_index,
            entries: [
                (10, "https://example.com/first"),
                (11, home),
                (12, "https://example.com/browse"),
                (13, "https://example.com/watch"),
            ]
            .map(|(id, url)| NavigationEntry {
                id,
                url: url.to_owned(),
            })
            .into(),
        };
        assert_eq!(previous_entry(&history(3), home), Some(12));
        assert_eq!(previous_entry(&history(2), home), Some(11));
        assert_eq!(previous_entry(&history(1), home), None);
        assert_eq!(previous_entry(&history(0), home), None);
    }
}
