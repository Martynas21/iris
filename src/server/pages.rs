//! The HTML pages, and the scripts and styles they load.

use std::sync::Arc;

use askama::Template;
use axum::{
    Router,
    extract::State,
    http::header,
    response::{Html, IntoResponse},
    routing::get,
};

use super::{
    AppState,
    access::{ThisComputer, Visitor},
    error::Result,
};
use crate::config::{Theme, Tile};

#[derive(Template)]
#[template(path = "tv.html")]
struct TvPage<'a> {
    tiles: &'a [Tile],
    theme: Theme,
    locale: Option<&'a str>,
}

#[derive(Template)]
#[template(path = "pair.html")]
struct PairPage {
    theme: Theme,
}

#[derive(Template)]
#[template(path = "rc.html")]
struct RemotePage<'a> {
    tiles: &'a [Tile],
    theme: Theme,
}

pub async fn tv(_: ThisComputer, State(state): State<Arc<AppState>>) -> Result<Html<String>> {
    let page = TvPage {
        tiles: &state.config.tiles,
        theme: state.config.theme,
        locale: state.locale.as_deref(),
    };
    Ok(Html(page.render()?))
}

/// The remote control, or the form to pair a phone that isn't yet.
pub async fn remote(visitor: Visitor, State(state): State<Arc<AppState>>) -> Result<Html<String>> {
    let theme = state.config.theme;
    let html = if visitor.is_trusted {
        let tiles = &state.config.tiles;
        RemotePage { tiles, theme }.render()?
    } else {
        PairPage { theme }.render()?
    };
    Ok(Html(html))
}

macro_rules! asset {
    ($path:literal, $type:literal) => {
        (
            concat!("/", $path),
            $type,
            include_str!(concat!("../../static/", $path)),
        )
    };
}

/// The files in `static`, with nothing secret in them.
const ASSETS: &[(&str, &str, &str)] = &[
    asset!("remote/api.js", "text/javascript"),
    asset!("remote/cards.js", "text/javascript"),
    asset!("remote/landscape.js", "text/javascript"),
    asset!("remote/opening.js", "text/javascript"),
    asset!("remote/remote.css", "text/css"),
    asset!("remote/remote.js", "text/javascript"),
    asset!("remote/scene.js", "text/javascript"),
    asset!("remote/touchpad.js", "text/javascript"),
    asset!("remote/tvs.js", "text/javascript"),
    asset!("remote/typing.js", "text/javascript"),
    asset!("remote/view.js", "text/javascript"),
    asset!("tv/day.js", "text/javascript"),
    asset!("tv/page.js", "text/javascript"),
    asset!("tv/scene.js", "text/javascript"),
];

pub fn assets() -> Router<Arc<AppState>> {
    ASSETS
        .iter()
        .fold(Router::new(), |router, &(path, kind, body)| {
            let response = ([(header::CONTENT_TYPE, kind)], body);
            router.route(path, get(async move || response.into_response()))
        })
}
