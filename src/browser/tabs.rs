//! Which of the browser's tabs are Iris's, and which one is on the TV.

use std::collections::BTreeMap;

use url::Url;

use super::devtools::{Connection, TargetId, TargetInfo};

#[derive(Debug)]
pub struct Tab {
    pub id: TargetId,
    /// Kept open, because connecting for each command would slow down the pointer and scrolling.
    pub connection: Option<Connection>,
}

impl Tab {
    pub fn new(id: TargetId) -> Self {
        Self {
            id,
            connection: None,
        }
    }
}

#[derive(Debug)]
pub struct App {
    /// The app's own tab, and then those that pages opened, each from the one before. The last one
    /// is what's shown.
    pub tabs: Vec<Tab>,
    /// Whether the app has been there, so that it needn't be loaded to be shown.
    pub is_loaded: bool,
}

#[derive(Debug)]
pub struct Tabs {
    /// The home page's tab, and then any that it led to, like those of an app.
    pub home: Vec<Tab>,
    /// By the names of their tiles.
    pub apps: BTreeMap<String, App>,
    /// The app that's on the TV, or none if that's the home page.
    pub shown: Option<String>,
}

impl Tabs {
    pub fn new(home: TargetId) -> Self {
        Self {
            home: vec![Tab::new(home)],
            apps: BTreeMap::new(),
            shown: None,
        }
    }

    /// The tabs of whatever is on the TV.
    pub fn current(&self) -> &Vec<Tab> {
        let app = self.shown.as_ref().and_then(|name| self.apps.get(name));
        app.map_or(&self.home, |app| &app.tabs)
    }

    pub fn current_mut(&mut self) -> &mut Vec<Tab> {
        let app = self.shown.as_ref().and_then(|name| self.apps.get_mut(name));
        app.map_or(&mut self.home, |app| &mut app.tabs)
    }

    /// The tabs that were opened by any of Iris's, but aren't among them.
    pub fn new_tabs<'a>(&self, all: &'a [TargetInfo]) -> Vec<&'a TargetInfo> {
        let is_own = |id: &TargetId| {
            let apps = self.apps.values().flat_map(|app| &app.tabs);
            self.home.iter().chain(apps).any(|tab| tab.id == *id)
        };
        all.iter()
            .filter(|tab| !is_own(&tab.target_id) && tab.opener_id.as_ref().is_some_and(is_own))
            .collect()
    }

    /// Splits off the new tab that the one on the TV led to. Of several, the others are mostly
    /// adverts.
    pub fn take_next<'a>(
        &self,
        new: &mut Vec<&'a TargetInfo>,
        all: &[TargetInfo],
    ) -> Option<&'a TargetInfo> {
        let current = self.current().last().map(|tab| &tab.id);
        let site = all
            .iter()
            .find(|tab| Some(&tab.target_id) == current)
            .and_then(site_of);
        let is_next = |tab: &&TargetInfo| tab.opener_id.as_ref() == current;
        let index = new
            .iter()
            .position(|tab| is_next(tab) && site.is_some() && site_of(tab) == site)
            .or_else(|| new.iter().position(is_next))?;
        Some(new.remove(index))
    }
}

/// The end of the host's name, which is usually the same all over a site.
fn site_of(tab: &TargetInfo) -> Option<String> {
    let url = Url::parse(&tab.url).ok()?;
    let mut parts: Vec<_> = url.host_str()?.rsplit('.').take(2).collect();
    parts.reverse();
    Some(parts.join("."))
}
