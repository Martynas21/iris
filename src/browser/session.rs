use std::{
    ffi::OsString,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use futures_util::future::join_all;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    sync::Mutex,
    time::{sleep, timeout},
};

use super::{
    audio::{Audio, VolumeChange},
    cast::Caster,
    devtools::{
        Connection, CreatedTarget, DevTools, Evaluated, Navigated, NavigationHistory, Processes,
        TargetId, TargetInfo, Targets, Window,
    },
    glide::Glide,
    script::{FullscreenChange, PageAction, Reaction},
    tabs::{App, Tab, Tabs},
};
use crate::{
    config::{Config, Tile},
    platform,
    protocol::{CastState, Field, Outcome, Page, Status},
};

/// How long the home page's scripts get. Its closing animation takes 900 ms.
const HOME_SCRIPT_TIMEOUT: Duration = Duration::from_millis(1500);

/// How long a tap or a resumed video waits for the page to fill the screen.
const FILL_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a tap waits to hear which field it led to. A page that's still loading can't say.
const FIELD_TIMEOUT: Duration = Duration::from_secs(1);

/// How many apps are loaded before anyone asks for them. Each takes memory.
const APPS_AT_START: usize = 5;

/// How long the next app waits for the one before it.
const APP_LOAD_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a page gets to fall silent. One that's stuck mustn't hold up whatever comes next.
const QUIET_TIMEOUT: Duration = Duration::from_millis(500);

/// How long the TV's browser gets to leave full screen, which macOS animates.
const WINDOW_TIMEOUT: Duration = Duration::from_secs(3);

const REOPEN_HOME: &str = "(reopenIris(), true)";

const QUIET_SCRIPT: &str = include_str!("scripts/quiet.js");

/// The TV's browser: the home page and the apps, one of which is shown.
#[derive(Debug)]
pub struct Session {
    devtools: DevTools,
    home_url: String,
    tabs: Mutex<Tabs>,
    glide: Glide,
    /// How many times a page has been asked for, so that a waiting `open` can tell it's out of date.
    navigations: AtomicU64,
    /// The volume last set from a phone, to carry over to other pages.
    audio: Mutex<Option<Audio>>,
    fullscreen: Mutex<Fullscreen>,
    /// Held from finding a field until its text is in, so that two texts don't mix.
    typing: Mutex<()>,
    caster: Caster,
}

#[derive(Debug, Default)]
struct Fullscreen {
    /// Whether pages should fill the screen. Loading another page ends that, so it's done again.
    wanted: bool,
    /// Whether Iris has put the whole window in full screen. Unlike a page's, that lasts when
    /// another tab is shown, so the desktop isn't seen in between.
    window: bool,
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
                // On macOS, browsers otherwise don't look for TVs until someone opens their menu.
                "--disable-features=DelayMediaSinkDiscovery".into(),
                // How far a TV plays behind, in milliseconds. The pointer is part of the picture, so more
                // than this makes the touchpad hard to use, and less hides fewer network hiccups.
                "--cast-mirroring-target-playout-delay=200".into(),
                // The usual limit of 5 Mbps looks poor on a big TV. Browsers send less if the network, or
                // the TV, can't take this much.
                "--enable-features=CastStreamingMaxVideoBitrate:max_bitrate_mbps/20".into(),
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
        for restored in all_tabs(&browser).await? {
            if restored.target_id != tab {
                close_tab(&browser, &restored.target_id).await;
            }
        }
        let caster = Caster::new(devtools.clone(), tab.clone());
        Ok(Self {
            devtools,
            home_url,
            tabs: Mutex::new(Tabs::new(tab)),
            glide: Glide::default(),
            navigations: AtomicU64::new(0),
            audio: Mutex::new(None),
            fullscreen: Mutex::new(Fullscreen::default()),
            typing: Mutex::new(()),
            caster,
        })
    }

    /// Shows an app as it was left, or loads it first. The home page then plays its closing animation.
    pub async fn open(&self, tile: &Tile) -> Result<Status> {
        let navigation = self.start_navigation();
        self.close_new_home_tabs().await?;
        if !self.is_ready(&tile.name).await {
            self.forget_loaded(&tile.name).await?;
            if self.tabs.lock().await.shown.is_none() {
                // The app opens even if the animation fails.
                let _ = self.run_on_home("closeIris()").await;
            }
            if !self.is_latest(navigation) {
                return Ok(Status::Done);
            }
            let loaded = self.load_app(tile).await;
            if !self.is_latest(navigation) {
                // Another page's request stops this one, which counts as an error.
                return Ok(Status::Done);
            }
            if let Err(error) = loaded {
                self.reopen_home().await;
                return Err(error);
            }
        }
        self.show_filled(Some(&tile.name), navigation).await
    }

    /// Shows the home page. One that's still there isn't reloaded, so its picture carries on.
    pub async fn home(&self) -> Result<Status> {
        let navigation = self.start_navigation();
        self.go_home(navigation).await
    }

    async fn go_home(&self, navigation: u64) -> Result<Status> {
        self.close_new_home_tabs().await?;
        let tab = self.connect_home().await?;
        tab.run("Page.stopLoading", json!({})).await?;
        // Before it's shown, or it could be seen black.
        if !self.reopen_home().await {
            let status = self.load(&tab, &self.home_url, navigation).await?;
            if status != Status::Opened {
                return Ok(status);
            }
        }
        self.show_filled(None, navigation).await
    }

    /// Goes back a page, and from an app's first page to the home page, but never past that.
    pub async fn back(&self) -> Result<Status> {
        let navigation = self.start_navigation();
        let tab = self.connect().await?;
        // Until a page appears, the one before it is still there, and going back is staying on it.
        tab.run("Page.stopLoading", json!({})).await?;
        let history = tab.call("Page.getNavigationHistory", json!({})).await?;
        if let Some(entry) = previous_entry(&history, &self.home_url) {
            let params = json!({ "entryId": entry });
            tab.run("Page.navigateToHistoryEntry", params).await?;
        } else if !self.close_newest_tab().await? {
            if self.tabs.lock().await.shown.is_some() {
                self.go_home(navigation).await?;
            } else {
                // An app may have been about to open, leaving the home page closing.
                self.reopen_home().await;
            }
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
        page.ready = self.ready_apps().await;
        page.cast = self.caster.cast();
        // If it's changing right now, there's nothing to correct. While the page isn't on the TV,
        // it would fill the computer's screen instead.
        if !self.caster.is_missing()
            && let Ok(mut fullscreen) = self.fullscreen.try_lock()
        {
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
                let changed = self.change_fullscreen(&mut fullscreen, change).await;
                if changed.is_err() {
                    return Ok(page);
                }
                page.fullscreen = fullscreen.wanted;
            }
            // One that was interrupted can have left it full.
            self.restore_window(&mut fullscreen).await;
            fullscreen.note(&page);
        }
        Ok(page)
    }

    pub async fn toggle_fullscreen(&self) -> Result<Status> {
        self.decide_fullscreen(FullscreenChange::Toggle).await
    }

    /// The names of the TVs on the network that can show the tab.
    pub fn tvs(&self) -> Vec<String> {
        self.caster.tvs()
    }

    /// Starts showing the tab on a TV over the network. How it goes is part of the page.
    pub async fn cast(&self, tv: String) -> Result<Status> {
        let mut fullscreen = self.fullscreen.lock().await;
        if !self.caster.is(CastState::On) {
            // A page that already fills the screen would go on filling the computer's.
            if fullscreen.wanted {
                let leave = PageAction::Fullscreen(FullscreenChange::Leave);
                let _: Reaction = self.run_action(&leave).await?;
            }
            if fullscreen.window {
                self.fill_window(false).await?;
                fullscreen.window = false;
            }
            // Only the TV's black bars depend on this.
            if let Err(error) = self.shape_window().await {
                eprintln!("could not give the window the shape of a TV: {error:#}");
            }
        }
        self.caster.start(tv);
        Ok(Status::Done)
    }

    pub async fn stop_casting(&self) -> Result<Status> {
        let mut fullscreen = self.fullscreen.lock().await;
        // The sound would go on from the computer. The TV is let go even if the page is stuck.
        let quiet = async {
            let _ = self.run_action::<Reaction>(&PageAction::Pause).await;
            if fullscreen.wanted {
                let leave = PageAction::Fullscreen(FullscreenChange::Leave);
                let _ = self.run_action::<Reaction>(&leave).await;
            }
        };
        let _ = timeout(FILL_TIMEOUT, quiet).await;
        // Or the next page would fill the computer's screen.
        fullscreen.wanted = false;
        self.caster.stop();
        Ok(Status::Done)
    }

    /// Makes the page the largest 16:9 that fits on the screen, so that it covers the whole TV.
    async fn shape_window(&self) -> Result<()> {
        #[derive(Deserialize)]
        struct Screen {
            width: i64,
            height: i64,
            /// What the browser takes up above the page.
            around: i64,
        }
        const SCREEN: &str = "({ width: screen.availWidth, height: screen.availHeight, \
             around: outerHeight - innerHeight })";
        let id = self.shown_tab().await?;
        let browser = self.devtools.browser().await?;
        let of_tab = json!({ "targetId": id });
        let windowed = async {
            loop {
                let window: Window = browser
                    .call("Browser.getWindowForTarget", of_tab.clone())
                    .await?;
                if window.bounds.window_state.as_deref() != Some("fullscreen") {
                    return Ok::<_, anyhow::Error>(window);
                }
                sleep(Duration::from_millis(100)).await;
            }
        };
        let window = timeout(WINDOW_TIMEOUT, windowed)
            .await
            .context("it's still in full screen")??;
        let screen: Screen = evaluate(&self.connect().await?, SCREEN, false).await?;
        let width = screen.width.min((screen.height - screen.around) * 16 / 9);
        // Rounded to the nearest pixel.
        let height = (width * 9 + 8) / 16 + screen.around;
        let params = json!({
            "windowId": window.window_id,
            "bounds": { "width": width, "height": height },
        });
        browser.run("Browser.setWindowBounds", params).await
    }

    async fn decide_fullscreen(&self, change: FullscreenChange) -> Result<Status> {
        let mut fullscreen = self.fullscreen.lock().await;
        let status = self.change_fullscreen(&mut fullscreen, change).await?;
        fullscreen.decided = true;
        Ok(status)
    }

    /// Fills the screen again after another tab was shown, without waiting for a phone to look.
    async fn restore_fullscreen(&self) {
        let restore = async {
            let mut fullscreen = self.fullscreen.lock().await;
            if fullscreen.wanted {
                self.caster.settled().await;
                if self.caster.is_missing() {
                    return;
                }
                // If it fails, there's another chance when the page is read.
                let _ = self
                    .change_fullscreen(&mut fullscreen, FullscreenChange::Restore)
                    .await;
            }
        };
        let _ = timeout(FILL_TIMEOUT, restore).await;
    }

    /// Changes the page and the window together. The window goes first, or the page would leave
    /// full screen again as the window changes.
    async fn change_fullscreen(
        &self,
        fullscreen: &mut Fullscreen,
        change: FullscreenChange,
    ) -> Result<Status> {
        // A page that isn't on the TV yet would fill the computer's screen.
        timeout(FILL_TIMEOUT, self.caster.settled())
            .await
            .context("the TV is still connecting")?;
        let is_leaving = change == FullscreenChange::Toggle && fullscreen.wanted;
        // A page that's cast fills only the TV, and leaves the window alone.
        if !is_leaving && !fullscreen.window && !self.caster.is(CastState::On) {
            // Noted first, because this can be interrupted. The next look at the page then sees that
            // the window has to be restored.
            fullscreen.window = true;
            if let Err(error) = self.fill_window(true).await {
                fullscreen.window = false;
                eprintln!("could not fill the screen with the window: {error:#}");
            }
        }
        let result = self.change_page_fullscreen(change).await;
        if let Ok(status) = &result {
            fullscreen.wanted = *status == Status::Fullscreen;
        }
        self.restore_window(fullscreen).await;
        result
    }

    /// Ends the window's full screen once pages shouldn't fill the screen any more.
    async fn restore_window(&self, fullscreen: &mut Fullscreen) {
        if !fullscreen.window || fullscreen.wanted {
            return;
        }
        match self.fill_window(false).await {
            Ok(()) => fullscreen.window = false,
            Err(error) => eprintln!("could not restore the window: {error:#}"),
        }
    }

    async fn fill_window(&self, is_full: bool) -> Result<()> {
        let id = self.shown_tab().await?;
        let browser = self.devtools.browser().await?;
        let params = json!({ "targetId": id });
        let window: Window = browser.call("Browser.getWindowForTarget", params).await?;
        let state = if is_full { "fullscreen" } else { "normal" };
        let params = json!({ "windowId": window.window_id, "bounds": { "windowState": state } });
        browser.run("Browser.setWindowBounds", params).await
    }

    async fn shown_tab(&self) -> Result<TargetId> {
        let tabs = self.tabs.lock().await;
        let tab = tabs.current().last().context("there is no tab")?;
        Ok(tab.id.clone())
    }

    /// On macOS, only the app in front may fill the screen. Iris starts the browser behind the
    /// others, so it's brought to the front, but only if it turns out to be needed.
    async fn change_page_fullscreen(&self, change: FullscreenChange) -> Result<Status> {
        let mut before = None;
        let result = self.try_page_fullscreen(change, &mut before).await;
        // While a page is cast, someone may be using the computer for something else.
        if let Some(app) = before
            && self.caster.is(CastState::On)
            && let Err(error) = platform::bring_to_front(app).await
        {
            eprintln!("could not return to the app that was in front: {error:#}");
        }
        result
    }

    /// Also notes which app was in front, if the browser took its place.
    async fn try_page_fullscreen(
        &self,
        change: FullscreenChange,
        before: &mut Option<u32>,
    ) -> Result<Status> {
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
            if attempt == 0 {
                match self.bring_to_front().await {
                    Ok(app) => *before = app,
                    Err(error) => eprintln!("{error:#}"),
                }
            }
            sleep(PAUSE).await;
        }
        Ok(Status::Refused)
    }

    /// Returns the app that was in front before, if it's another one.
    async fn bring_to_front(&self) -> Result<Option<u32>> {
        let id = self.shown_tab().await?;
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
        let before = platform::app_in_front().await;
        platform::bring_to_front(main.id).await?;
        Ok(before.filter(|app| *app != main.id))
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
                    Ok(_) => {
                        let tab = self.connect().await?;
                        self.load(&tab, &url, next).await.map(Outcome::from)
                    }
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
                    let retry = self.change_page_fullscreen(FullscreenChange::Retry);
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

    /// Whether nothing else has been asked for since the given navigation.
    fn is_latest(&self, navigation: u64) -> bool {
        self.navigations.load(Ordering::Relaxed) == navigation
    }

    /// Loads a page, unless another has been asked for since the given navigation.
    async fn load(&self, tab: &Connection, url: &str, navigation: u64) -> Result<Status> {
        if !self.is_latest(navigation) {
            return Ok(Status::Done);
        }
        let navigated: Navigated = tab.call("Page.navigate", json!({ "url": url })).await?;
        if !self.is_latest(navigation) {
            // Stopping a page from loading counts as an error.
            return Ok(Status::Done);
        }
        navigated.check(url)?;
        Ok(Status::Opened)
    }

    /// Loads an app in a tab of its own, without showing it. If that fails, the tab is used for the
    /// next attempt.
    async fn load_app(&self, tile: &Tile) -> Result<()> {
        let (id, tab) = {
            let mut tabs = self.tabs.lock().await;
            let app = tabs.apps.entry(tile.name.clone()).or_insert_with(|| App {
                tabs: Vec::new(),
                is_loaded: false,
            });
            if self.connect_last(&mut app.tabs).await?.is_none() {
                let browser = self.devtools.browser().await?;
                let id = create_hidden_tab(&browser).await?;
                app.tabs.push(Tab::new(id));
            }
            self.set_quiet(&mut app.tabs, true).await;
            let connection = self.connect_last(&mut app.tabs).await?;
            let tab = app.tabs.last().context("the app's tab was closed")?;
            (
                tab.id.clone(),
                connection.context("the app's tab was closed")?,
            )
        };
        let url = tile.url.as_str();
        let navigated: Navigated = tab.call("Page.navigate", json!({ "url": url })).await?;
        navigated.check(url)?;
        let mut tabs = self.tabs.lock().await;
        if let Some(app) = tabs.apps.get_mut(&tile.name)
            && app.tabs.iter().any(|tab| tab.id == id)
        {
            app.is_loaded = true;
        }
        Ok(())
    }

    /// Loads the first apps behind the home page, one after another, so that they're there once
    /// someone wants them. One that fails is loaded when it's opened.
    pub async fn load_apps(&self, tiles: &[Tile]) {
        const LOADED: &str = "document.readyState === 'complete' || \
             new Promise((resolve) => addEventListener('load', () => resolve(true), { once: true }))";
        for tile in tiles.iter().take(APPS_AT_START) {
            // Someone was faster.
            if self.tabs.lock().await.apps.contains_key(&tile.name) {
                continue;
            }
            let navigation = self.navigations.load(Ordering::Relaxed);
            if let Err(error) = self.load_app(tile).await {
                // Opening the app in the meantime stops this, and says itself if it fails.
                if self.is_latest(navigation) {
                    eprintln!("could not load {} yet: {error:#}", tile.name);
                }
                continue;
            }
            let connection = {
                let mut tabs = self.tabs.lock().await;
                let tab = tabs.apps.get_mut(&tile.name);
                let tab = tab.and_then(|app| app.tabs.first_mut());
                tab.and_then(|tab| tab.connection.clone())
            };
            if let Some(tab) = connection {
                let loaded = evaluate::<Value>(&tab, LOADED, false);
                let _ = timeout(APP_LOAD_TIMEOUT, loaded).await;
            }
        }
    }

    async fn ready_apps(&self) -> Vec<String> {
        let tabs = self.tabs.lock().await;
        let ready = tabs.apps.iter().filter(|(_, app)| app.is_loaded);
        ready.map(|(name, _)| name.clone()).collect()
    }

    /// Whether the app has been loaded, still answers, and isn't an error page of the browser's.
    async fn is_ready(&self, name: &str) -> bool {
        const ANSWERS: &str = "location.protocol !== 'chrome-error:'";
        let tab = {
            let mut tabs = self.tabs.lock().await;
            let Some(app) = tabs.apps.get_mut(name).filter(|app| app.is_loaded) else {
                return false;
            };
            self.connect_last(&mut app.tabs).await
        };
        let Ok(Some(tab)) = tab else {
            return false;
        };
        let answer = timeout(HOME_SCRIPT_TIMEOUT, evaluate::<bool>(&tab, ANSWERS, false));
        matches!(answer.await, Ok(Ok(true)))
    }

    /// Closes an app that was loaded but no longer answers. One that never loaded keeps its tab.
    async fn forget_loaded(&self, name: &str) -> Result<()> {
        let mut tabs = self.tabs.lock().await;
        if !tabs.apps.get(name).is_some_and(|app| app.is_loaded) {
            return Ok(());
        }
        let browser = self.devtools.browser().await?;
        if tabs.shown.as_deref() == Some(name) {
            tabs.shown = None;
            self.present_home(&mut tabs, &browser).await;
        }
        if let Some(app) = tabs.apps.remove(name) {
            for tab in app.tabs {
                close_tab(&browser, &tab.id).await;
            }
        }
        Ok(())
    }

    /// Puts an app or the home page on the TV, in full screen if the last one was.
    async fn show_filled(&self, app: Option<&str>, navigation: u64) -> Result<Status> {
        if !self.show(app, navigation).await? {
            return Ok(Status::Done);
        }
        self.restore_fullscreen().await;
        Ok(Status::Opened)
    }

    /// Puts an app or the home page on the TV, and silences what was there. False, changing nothing,
    /// if something else has been asked for since the given navigation.
    async fn show(&self, app: Option<&str>, navigation: u64) -> Result<bool> {
        // Held throughout, so that two phones don't end up with two apps playing.
        let mut tabs = self.tabs.lock().await;
        if !self.is_latest(navigation) {
            return Ok(false);
        }
        if tabs.shown.as_deref() == app {
            return Ok(true);
        }
        let browser = self.devtools.browser().await?;
        self.set_quiet(tabs.current_mut(), true).await;
        let left = std::mem::replace(&mut tabs.shown, app.map(str::to_owned));
        self.present(&mut tabs, &browser).await;
        self.freeze(&mut tabs, left.as_deref()).await;
        Ok(true)
    }

    /// Freezes what has just left the TV. This stops the sound that `quiet.js` can't reach, such as
    /// that of other sites' players inside a page. It also hides a page, so another has to be shown
    /// first.
    async fn freeze(&self, tabs: &mut Tabs, left: Option<&str>) {
        let left = match left {
            Some(name) => tabs.apps.get(name).map(|app| &app.tabs),
            // The home page's clock and pairing code have to stay up to date.
            None if self.is_home_in(&mut tabs.home).await => None,
            None => Some(&tabs.home),
        };
        if let Some(tabs) = left {
            set_frozen(tabs, true);
        }
    }

    /// Whether the home page's tab is still on the home page.
    async fn is_home_in(&self, tabs: &mut [Tab]) -> bool {
        let Some(tab) = tabs.first_mut() else {
            return false;
        };
        let Ok(tab) = self.connect_to(tab).await else {
            return false;
        };
        let answer = timeout(QUIET_TIMEOUT, self.run_if_home(&tab, "true")).await;
        matches!(answer, Ok(Ok(answer)) if answer == true)
    }

    /// Brings the home page forward after an app went away. It may still be closed from when that
    /// was opened.
    async fn present_home(&self, tabs: &mut Tabs, browser: &Connection) {
        if let Ok(home) = self.connect_home_in(tabs).await {
            let reopened = self.run_if_home(&home, REOPEN_HOME);
            let _ = timeout(QUIET_TIMEOUT, reopened).await;
        }
        self.present(tabs, browser).await;
    }

    /// Brings forward what's meant to be on the TV, and lets it play.
    async fn present(&self, tabs: &mut Tabs, browser: &Connection) {
        set_frozen(tabs.current(), false);
        if let Some(tab) = tabs.current().last() {
            activate_tab(browser, &tab.id).await;
        }
        self.follow(tabs);
        self.set_quiet(tabs.current_mut(), false).await;
    }

    /// Has the TV show whatever is the current tab by now.
    fn follow(&self, tabs: &Tabs) {
        if let Some(tab) = tabs.current().last() {
            self.caster.follow(&tab.id);
        }
    }

    /// Keeps tabs silent, together with whatever they load, or lets them play again. They stay
    /// paused then.
    async fn set_quiet(&self, tabs: &mut [Tab], is_quiet: bool) {
        let script = format!("({})({is_quiet})", QUIET_SCRIPT.trim_end());
        let each = tabs.iter_mut().map(|tab| async {
            let change = async {
                let connection = self.connect_to(tab).await?;
                // All sent at once. A page that's busy gets to them later, but in this order.
                if is_quiet {
                    connection.send("Page.enable", json!({}))?;
                    let params = json!({ "source": script });
                    connection.send("Page.addScriptToEvaluateOnNewDocument", params)?;
                } else {
                    // This also drops the script for new pages.
                    connection.send("Page.disable", json!({}))?;
                }
                evaluate::<Value>(&connection, &script, false).await
            };
            // Whatever comes next doesn't wait for a tab that's stuck.
            let _ = timeout(QUIET_TIMEOUT, change).await;
        });
        join_all(each).await;
    }

    /// False if the home page isn't in its tab, or its scripts can't reopen it.
    async fn reopen_home(&self) -> bool {
        self.run_on_home(REOPEN_HOME)
            .await
            .is_ok_and(|reopened| reopened == true)
    }

    /// Runs the script only if the home page is in its tab, and returns false if it isn't.
    async fn run_on_home(&self, script: &str) -> Result<Value> {
        let tab = self.connect_home().await?;
        timeout(HOME_SCRIPT_TIMEOUT, self.run_if_home(&tab, script))
            .await
            .context("the home page took too long")?
    }

    async fn run_if_home(&self, tab: &Connection, script: &str) -> Result<Value> {
        let script = format!("location.href === {} && {script}", json!(self.home_url));
        evaluate(tab, &script, false).await
    }

    async fn run_action<T: DeserializeOwned>(&self, action: &PageAction) -> Result<T> {
        let tab = self.connect().await?;
        evaluate(&tab, &action.to_string(), action.needs_user()).await
    }

    /// Moves on to a tab that was opened by the one on the TV.
    async fn follow_new_tab(&self) -> Result<()> {
        // Held throughout, so that no tab is followed twice.
        let mut tabs = self.tabs.lock().await;
        let browser = self.devtools.browser().await?;
        let all = all_tabs(&browser).await?;
        let mut new = tabs.new_tabs(&all);
        if let Some(next) = tabs.take_next(&mut new, &all) {
            self.glide.stop();
            tabs.current_mut().push(Tab::new(next.target_id.clone()));
            self.follow(&tabs);
        }
        // Otherwise, going back would lead to these, or they'd cover the one on the TV.
        if !new.is_empty() {
            for other in new {
                close_tab(&browser, &other.target_id).await;
            }
            if let Some(tab) = tabs.current().last() {
                activate_tab(&browser, &tab.id).await;
            }
        }
        Ok(())
    }

    /// Returns to the tab that opened the one on the TV. False if none did.
    async fn close_newest_tab(&self) -> Result<bool> {
        let mut tabs = self.tabs.lock().await;
        if tabs.current().len() < 2 {
            return Ok(false);
        }
        let left = tabs.current().len() - 1;
        self.keep_tabs(&mut tabs, left).await?;
        Ok(true)
    }

    /// Leaves only the home page's own tab, if that's what is on the TV.
    async fn close_new_home_tabs(&self) -> Result<()> {
        let mut tabs = self.tabs.lock().await;
        if tabs.shown.is_none() {
            self.keep_tabs(&mut tabs, 1).await?;
        }
        Ok(())
    }

    /// Of what's on the TV, closes all but this many of the oldest tabs, and any that weren't
    /// followed. Shows the last one that's left.
    async fn keep_tabs(&self, tabs: &mut Tabs, count: usize) -> Result<()> {
        let browser = self.devtools.browser().await?;
        let all = all_tabs(&browser).await?;
        let new = tabs.new_tabs(&all).into_iter();
        let mut closing: Vec<_> = new.map(|tab| tab.target_id.clone()).collect();
        let current = tabs.current_mut();
        let count = count.min(current.len());
        closing.extend(current.drain(count..).map(|tab| tab.id));
        for id in &closing {
            close_tab(&browser, id).await;
        }
        if !closing.is_empty()
            && let Some(tab) = current.last()
        {
            activate_tab(&browser, &tab.id).await;
        }
        self.follow(tabs);
        Ok(())
    }

    /// Connects to the tab on the TV. If it was closed, that's the one that opened it, or else the
    /// home page.
    async fn connect(&self) -> Result<Connection> {
        // Held until there's a connection, so that only one tab is opened.
        let mut tabs = self.tabs.lock().await;
        let last = tabs.current().last().map(|tab| tab.id.clone());
        if let Some(connection) = self.connect_last(tabs.current_mut()).await? {
            if tabs.current().last().map(|tab| &tab.id) != last.as_ref()
                && let Some(tab) = tabs.current().last()
            {
                activate_tab(&self.devtools.browser().await?, &tab.id).await;
            }
            self.follow(&tabs);
            return Ok(connection);
        }
        if let Some(name) = tabs.shown.take() {
            tabs.apps.remove(&name);
        }
        let connection = self.connect_home_in(&mut tabs).await?;
        let browser = self.devtools.browser().await?;
        self.present_home(&mut tabs, &browser).await;
        Ok(connection)
    }

    async fn connect_home(&self) -> Result<Connection> {
        let mut tabs = self.tabs.lock().await;
        self.connect_home_in(&mut tabs).await
    }

    /// Connects to the home page's tab, or to a new one if it was closed.
    async fn connect_home_in(&self, tabs: &mut Tabs) -> Result<Connection> {
        if let Some(connection) = self.connect_last(&mut tabs.home).await? {
            return Ok(connection);
        }
        let browser = self.devtools.browser().await?;
        let id = create_tab(&browser, &self.home_url).await?;
        tabs.home.push(Tab::new(id));
        let tab = tabs.home.last_mut().context("there is no tab")?;
        self.connect_to(tab).await
    }

    /// Connects to the last of these tabs that's still open. None, leaving no tabs, if all are gone.
    async fn connect_last(&self, tabs: &mut Vec<Tab>) -> Result<Option<Connection>> {
        let Some(tab) = tabs.last_mut() else {
            return Ok(None);
        };
        if let Ok(connection) = self.connect_to(tab).await {
            return Ok(Some(connection));
        }
        let browser = self
            .devtools
            .browser()
            .await
            .context("could not reach the TV browser; restart Iris")?;
        let left = all_tabs(&browser).await?;
        tabs.retain(|tab| left.iter().any(|other| other.target_id == tab.id));
        match tabs.last_mut() {
            Some(tab) => self.connect_to(tab).await.map(Some),
            None => Ok(None),
        }
    }

    async fn connect_to(&self, tab: &mut Tab) -> Result<Connection> {
        if let Some(connection) = &tab.connection
            && !connection.is_closed()
        {
            return Ok(connection.clone());
        }
        let connection = self.devtools.tab(&tab.id).await?;
        // Lets the page's script send the sound to the TV. It lasts as long as the connection.
        let params = json!({ "permission": { "name": "speaker-selection" }, "setting": "granted" });
        if let Err(error) = connection.run("Browser.setPermission", params).await {
            eprintln!("could not choose where the sound plays: {error:#}");
        }
        tab.connection = Some(connection.clone());
        Ok(connection)
    }
}

fn set_frozen(tabs: &[Tab], is_frozen: bool) {
    let state = if is_frozen { "frozen" } else { "active" };
    for connection in tabs.iter().filter_map(|tab| tab.connection.as_ref()) {
        // If the tab is gone, there's nothing left to do.
        let _ = connection.send("Page.setWebLifecycleState", json!({ "state": state }));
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
    let previous = history.entries.get(previous)?;
    // Where a new tab starts, before its first page.
    (previous.url != "about:blank").then_some(previous.id)
}

async fn create_tab(browser: &Connection, url: &str) -> Result<TargetId> {
    let params = json!({ "url": url, "newWindow": true, "background": true });
    let created: CreatedTarget = browser.call("Target.createTarget", params).await?;
    // Opera GX adds its own pinned tab to new windows and selects that instead.
    activate_tab(browser, &created.target_id).await;
    Ok(created.target_id)
}

/// Opens an empty tab behind the one on the TV, in the same window.
async fn create_hidden_tab(browser: &Connection) -> Result<TargetId> {
    let params = json!({ "url": "about:blank", "newWindow": false, "background": true });
    let created: CreatedTarget = browser.call("Target.createTarget", params).await?;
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

async fn all_tabs(browser: &Connection) -> Result<Vec<TargetInfo>> {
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
                (14, "about:blank"),
                (15, "https://example.com/new-tab"),
            ]
            .map(|(id, url)| NavigationEntry {
                id,
                url: url.to_owned(),
            })
            .into(),
        };
        assert_eq!(previous_entry(&history(5), home), None);
        assert_eq!(previous_entry(&history(3), home), Some(12));
        assert_eq!(previous_entry(&history(2), home), Some(11));
        assert_eq!(previous_entry(&history(1), home), None);
        assert_eq!(previous_entry(&history(0), home), None);
    }
}
