use std::{
    ffi::OsString,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::{
    sync::Mutex,
    time::{sleep, timeout},
};
use url::Url;

use super::{
    audio::{Audio, VolumeChange},
    devtools::{
        Connection, CreatedTarget, DevTools, Evaluated, Navigated, NavigationHistory, Processes,
        TargetId, TargetInfo, Targets,
    },
    glide::Glide,
    script::{FullscreenChange, PageAction, Reaction},
};
use crate::{
    config::Config,
    platform,
    protocol::{Field, Outcome, Page, Status},
};

/// How long the home page's scripts get. Its closing animation takes 900 ms.
const HOME_SCRIPT_TIMEOUT: Duration = Duration::from_millis(1500);

/// How long a tap or a resumed video waits for the page to fill the screen.
const FILL_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a tap waits to hear which field it led to. A page that's still loading can't say.
const FIELD_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug)]
struct Tab {
    id: TargetId,
    /// Kept open, because connecting for each command would slow down the pointer and scrolling.
    connection: Option<Connection>,
}

impl Tab {
    fn new(id: TargetId) -> Self {
        Self {
            id,
            connection: None,
        }
    }
}

/// The browser tab that's shown on the TV.
#[derive(Debug)]
pub struct Session {
    devtools: DevTools,
    home_url: String,
    /// Iris's own tab, and then those that pages opened, each from the one before. The last one is
    /// on the TV. There's always at least one.
    tabs: Mutex<Vec<Tab>>,
    glide: Glide,
    /// How many times a page has been asked for, so that a waiting `open` can tell it's out of date.
    navigations: AtomicU64,
    /// The volume last set from a phone, to carry over to other pages.
    audio: Mutex<Option<Audio>>,
    fullscreen: Mutex<Fullscreen>,
    /// Held from finding a field until its text is in, so that two texts don't mix.
    typing: Mutex<()>,
}

#[derive(Debug, Default)]
struct Fullscreen {
    /// Whether pages should fill the screen. Loading another page ends that, so it's done again.
    wanted: bool,
    /// The address of the page whose video was last seen playing, until it's seen paused or gone.
    playing: Option<String>,
    /// Whether a phone has just decided this for the current video, so it doesn't count as starting.
    decided: bool,
}

impl Fullscreen {
    /// Whether the page's video has started or resumed since the last look.
    fn has_started(&self, page: &Page) -> bool {
        !self.decided && is_playing(page) && self.playing.as_ref() != Some(&page.url)
    }

    fn note(&mut self, page: &Page) {
        self.playing = is_playing(page).then(|| page.url.clone());
        self.decided = false;
    }
}

fn is_playing(page: &Page) -> bool {
    page.player.as_ref().is_some_and(|player| !player.paused)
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
            if restored.target_id != tab {
                close_tab(&browser, &restored.target_id).await;
            }
        }
        Ok(Self {
            devtools,
            home_url,
            tabs: Mutex::new(vec![Tab::new(tab)]),
            glide: Glide::default(),
            navigations: AtomicU64::new(0),
            audio: Mutex::new(None),
            fullscreen: Mutex::new(Fullscreen::default()),
            typing: Mutex::new(()),
        })
    }

    /// Opens an app. The home page first plays its closing animation.
    pub async fn open(&self, url: &str) -> Result<Status> {
        let navigation = self.start_navigation();
        self.close_new_tabs().await?;
        // The app opens even if the animation fails.
        let _ = self.run_on_home("closeIris()").await;
        self.load(url, navigation).await
    }

    /// Shows the home page. One that's already there isn't reloaded, so its picture carries on.
    pub async fn home(&self) -> Result<Status> {
        let navigation = self.start_navigation();
        self.close_new_tabs().await?;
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
        } else if !self.close_newest_tab().await? {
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
        // If the browser can't be reached, reading the page fails too, and says why.
        let _ = self.follow_new_tab().await;
        let remembered = *self.audio.lock().await;
        let mut page: Page = self.run_action(&PageAction::Read(remembered)).await?;
        page.home = page.url == self.home_url;
        // If it's changing right now, there's nothing to correct.
        if let Ok(mut fullscreen) = self.fullscreen.try_lock() {
            let change = if page.fullscreen {
                fullscreen.wanted = true;
                None
            } else if fullscreen.has_started(&page) {
                Some(FullscreenChange::Fill)
            } else {
                fullscreen.wanted.then_some(FullscreenChange::Restore)
            };
            if let Some(change) = change {
                // A page that's still loading can fail to answer, and gets another chance later.
                let Ok(status) = self.change_fullscreen(change).await else {
                    return Ok(page);
                };
                fullscreen.wanted = status == Status::Fullscreen;
                page.fullscreen = fullscreen.wanted;
            }
            fullscreen.note(&page);
        }
        Ok(page)
    }

    pub async fn toggle_fullscreen(&self) -> Result<Status> {
        self.decide_fullscreen(FullscreenChange::Toggle).await
    }

    async fn decide_fullscreen(&self, change: FullscreenChange) -> Result<Status> {
        let mut fullscreen = self.fullscreen.lock().await;
        let status = self.change_fullscreen(change).await?;
        fullscreen.wanted = status == Status::Fullscreen;
        fullscreen.decided = true;
        Ok(status)
    }

    /// On macOS, only the app in front may fill the screen. Iris starts the browser behind the
    /// others, so it's brought to the front, but only if it turns out to be needed.
    async fn change_fullscreen(&self, change: FullscreenChange) -> Result<Status> {
        const ATTEMPTS: usize = 12;
        const PAUSE: Duration = Duration::from_millis(120);
        for attempt in 0..ATTEMPTS {
            let reaction = self.run_action(&PageAction::Fullscreen(change)).await?;
            let Reaction::Done(status) = reaction else {
                bail!("unexpected answer from the page");
            };
            if status != Status::Refused {
                return Ok(status);
            }
            if attempt == 0
                && let Err(error) = self.bring_to_front().await
            {
                eprintln!("{error:#}");
            }
            sleep(PAUSE).await;
        }
        Ok(Status::Refused)
    }

    async fn bring_to_front(&self) -> Result<()> {
        let id = {
            let tabs = self.tabs.lock().await;
            tabs.last().context("there is no tab")?.id.clone()
        };
        let browser = self.devtools.browser().await?;
        let params = json!({ "targetId": id });
        browser.run("Target.activateTarget", params).await?;
        // That chooses the tab, but Opera ignores it as a way to become the active app.
        let processes: Processes = browser.call("SystemInfo.getProcessInfo", json!({})).await?;
        let main = processes
            .process_info
            .iter()
            .find(|it| it.kind == "browser");
        let main = main.context("could not find the TV browser's process")?;
        platform::bring_to_front(main.id).await
    }

    /// Has the page do something, and does what the page leaves to Iris.
    pub async fn act(&self, action: &PageAction) -> Result<Outcome> {
        let mut outcome = self.carry_out(action).await?;
        if matches!(
            action,
            PageAction::Tap | PageAction::Select(_) | PageAction::Enter(_)
        ) {
            // One that's missed now is found when the page is next read.
            let _ = self.follow_new_tab().await;
        }
        if *action == PageAction::Tap && outcome.menus.is_empty() {
            let focused = self.run_action::<Option<Field>>(&PageAction::GetField);
            // The tap itself has worked, even if the page is leaving and can't answer.
            outcome.field = timeout(FIELD_TIMEOUT, focused)
                .await
                .ok()
                .and_then(Result::ok)
                .flatten();
        }
        Ok(outcome)
    }

    async fn carry_out(&self, action: &PageAction) -> Result<Outcome> {
        let _typing = match action {
            PageAction::Type { .. } | PageAction::Enter(_) => Some(self.typing.lock().await),
            _ => None,
        };
        let navigation = self.navigations.load(Ordering::Relaxed);
        match self.run_action(action).await? {
            Reaction::Done(status) => {
                if *action == PageAction::Toggle && status == Status::Playing {
                    // The video plays even if it can't fill the screen.
                    let fill = self.decide_fullscreen(FullscreenChange::Fill);
                    let _ = timeout(FILL_TIMEOUT, fill).await;
                }
                return Ok(status.into());
            }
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
                    Ok(_) => self.load(&url, next).await.map(Outcome::from),
                    Err(_) => Ok(Status::Done.into()),
                };
            }
            Reaction::MoveTo { x, y, field } => {
                self.send_mouse([json!({ "type": "mouseMoved", "x": x, "y": y })])
                    .await?;
                return Ok(Outcome {
                    field,
                    ..Status::Done.into()
                });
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
                if *action == PageAction::Tap {
                    // The tap itself has worked, even if it led to a page that can't answer yet.
                    let retry = self.change_fullscreen(FullscreenChange::Retry);
                    let _ = timeout(FILL_TIMEOUT, retry).await;
                }
            }
            Reaction::Wheel { x, y, by } => {
                self.glide.push(self.connect().await?, x, y, by);
            }
            Reaction::Choose(menus) => {
                return Ok(Outcome {
                    menus,
                    ..Status::Done.into()
                });
            }
            Reaction::Insert(text) => self.replace_text(&text).await?,
            Reaction::PressEnter => {
                let key = |kind| json!({ "type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13 });
                let mut down = key("keyDown");
                // Without this, forms aren't sent.
                down["text"] = "\r".into();
                let tab = self.connect().await?;
                for event in [down, key("keyUp")] {
                    tab.run("Input.dispatchKeyEvent", event).await?;
                }
            }
        }
        Ok(Status::Done.into())
    }

    /// Replaces the text of whatever is focused, even inside another site's frame.
    async fn replace_text(&self, text: &str) -> Result<()> {
        let tab = self.connect().await?;
        let edit = |command| json!({ "type": "rawKeyDown", "commands": [command] });
        tab.run("Input.dispatchKeyEvent", edit("selectAll")).await?;
        if text.is_empty() {
            // Inserting nothing would leave the old text.
            tab.run("Input.dispatchKeyEvent", edit("deleteBackward"))
                .await
        } else {
            tab.run("Input.insertText", json!({ "text": text })).await
        }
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

    /// Moves on to a tab that was opened by the one on the TV.
    async fn follow_new_tab(&self) -> Result<()> {
        // Held throughout, so that no tab is followed twice.
        let mut open = self.tabs.lock().await;
        let browser = self.devtools.browser().await?;
        let all = tabs(&browser).await?;
        let mut new = opened_by(&open, &all);
        let current = open.last().map(|tab| &tab.id);
        let site = all
            .iter()
            .find(|tab| Some(&tab.target_id) == current)
            .and_then(site_of);
        let is_next = |tab: &&TargetInfo| tab.opener_id.as_ref() == current;
        // Of several, the others are mostly adverts.
        let followed = new
            .iter()
            .position(|tab| is_next(tab) && site.is_some() && site_of(tab) == site)
            .or_else(|| new.iter().position(is_next))
            .map(|index| new.remove(index));
        if let Some(followed) = followed {
            self.glide.stop();
            open.push(Tab::new(followed.target_id.clone()));
        }
        // Otherwise, going back would lead to these, or they'd cover the one on the TV.
        if !new.is_empty() {
            for other in new {
                close_tab(&browser, &other.target_id).await;
            }
            if let Some(tab) = open.last() {
                activate_tab(&browser, &tab.id).await;
            }
        }
        Ok(())
    }

    /// Returns to the tab that opened the one on the TV. False if that's Iris's own.
    async fn close_newest_tab(&self) -> Result<bool> {
        let mut open = self.tabs.lock().await;
        if open.len() < 2 {
            return Ok(false);
        }
        let left = open.len() - 1;
        self.keep_tabs(&mut open, left).await?;
        Ok(true)
    }

    /// Leaves only Iris's own tab.
    async fn close_new_tabs(&self) -> Result<()> {
        let mut open = self.tabs.lock().await;
        self.keep_tabs(&mut open, 1).await
    }

    /// Closes all but this many of the oldest tabs, and any that weren't followed. Shows the last one
    /// that's left.
    async fn keep_tabs(&self, open: &mut Vec<Tab>, count: usize) -> Result<()> {
        let browser = self.devtools.browser().await?;
        let all = tabs(&browser).await?;
        let mut closing: Vec<_> = opened_by(open, &all)
            .into_iter()
            .map(|tab| tab.target_id.clone())
            .collect();
        closing.extend(open.drain(count..).map(|tab| tab.id));
        for id in &closing {
            close_tab(&browser, id).await;
        }
        if !closing.is_empty()
            && let Some(tab) = open.last()
        {
            activate_tab(&browser, &tab.id).await;
        }
        Ok(())
    }

    /// Connects to the tab on the TV. If it was closed, that's the one that opened it, or a new one.
    async fn connect(&self) -> Result<Connection> {
        // Held until there's a connection, so that only one tab is opened.
        let mut open = self.tabs.lock().await;
        let tab = open.last_mut().context("there is no tab")?;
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
            let left = tabs(&browser).await?;
            let newest = open.last().map(|tab| tab.id.clone());
            open.retain(|tab| left.iter().any(|other| other.target_id == tab.id));
            if open.is_empty() {
                open.push(Tab::new(create_tab(&browser, &self.home_url).await?));
            } else if open.last().map(|tab| &tab.id) != newest.as_ref()
                && let Some(tab) = open.last()
            {
                activate_tab(&browser, &tab.id).await;
            }
            let tab = open.last().context("there is no tab")?;
            self.devtools.tab(&tab.id).await?
        };
        // Lets the page's script send the sound to the TV. It lasts as long as the connection.
        let params = json!({ "permission": { "name": "speaker-selection" }, "setting": "granted" });
        if let Err(error) = connection.run("Browser.setPermission", params).await {
            eprintln!("could not choose where the sound plays: {error:#}");
        }
        let tab = open.last_mut().context("there is no tab")?;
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
    // Opera GX adds its own pinned tab to new windows and selects that instead.
    activate_tab(browser, &created.target_id).await;
    Ok(created.target_id)
}

/// A failure here mustn't lose track of the tab, or each attempt would open another.
async fn activate_tab(browser: &Connection, id: &TargetId) {
    let params = json!({ "targetId": id });
    if let Err(error) = browser.run("Target.activateTarget", params).await {
        eprintln!("could not bring the TV's tab to the front: {error:#}");
    }
}

async fn close_tab(browser: &Connection, id: &TargetId) {
    let params = json!({ "targetId": id });
    if let Err(error) = browser.run("Target.closeTarget", params).await {
        eprintln!("could not close a tab: {error:#}");
    }
}

/// The tabs that were opened by these, but aren't among them.
fn opened_by<'a>(open: &[Tab], all: &'a [TargetInfo]) -> Vec<&'a TargetInfo> {
    let is_open = |id: &TargetId| open.iter().any(|tab| tab.id == *id);
    all.iter()
        .filter(|tab| !is_open(&tab.target_id) && tab.opener_id.as_ref().is_some_and(is_open))
        .collect()
}

/// The end of the host's name, which is usually the same all over a site.
fn site_of(tab: &TargetInfo) -> Option<String> {
    let url = Url::parse(&tab.url).ok()?;
    let mut parts: Vec<_> = url.host_str()?.rsplit('.').take(2).collect();
    parts.reverse();
    Some(parts.join("."))
}

async fn tabs(browser: &Connection) -> Result<Vec<TargetInfo>> {
    let targets: Targets = browser.call("Target.getTargets", json!({})).await?;
    let mut tabs = targets.target_infos;
    tabs.retain(|target| target.kind == "page");
    Ok(tabs)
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
