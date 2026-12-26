//! What the pages ask Iris for and tell it to do.

use std::{sync::Arc, time::Instant};

use axum::{Json, extract::State, http::StatusCode};
use axum_extra::extract::{
    CookieJar,
    cookie::{Cookie, SameSite},
};
use qrcode::{QrCode, render::svg};
use serde::{Deserialize, Serialize};
use tokio::task;

use super::{
    AppState,
    access::{Controller, TOKEN_COOKIE, ThisComputer, Visitor},
    error::{Error, Result},
};
use crate::{
    browser::{PageAction, Session, VolumeChange},
    protocol::{Outcome, Page, Status, TvCommand},
};

const LONGEST_NAME: usize = 40;

#[derive(Serialize)]
pub struct PairingCode {
    code: String,
    /// A picture of the remote's address, which includes the code.
    qr: Option<String>,
}

pub async fn pairing_code(
    _: ThisComputer,
    State(state): State<Arc<AppState>>,
) -> Json<PairingCode> {
    let code = state.pairing.code(Instant::now());
    let qr = state
        .remote_urls()
        .last()
        .and_then(|url| QrCode::new(format!("{url}#{code}")).ok())
        .map(|qr| qr.render::<svg::Color>().build());
    Json(PairingCode { code, qr })
}

#[derive(Deserialize)]
pub struct PairRequest {
    code: String,
    name: String,
}

pub async fn pair(
    _: Visitor,
    State(state): State<Arc<AppState>>,
    cookies: CookieJar,
    Json(request): Json<PairRequest>,
) -> Result<(CookieJar, StatusCode)> {
    let name = request.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > LONGEST_NAME {
        return Err(Error::InvalidName);
    }
    // Saving the phone waits for the disk.
    let token = task::spawn_blocking(move || {
        let code = request.code.trim();
        state.pairing.pair(code, &name, Instant::now())
    })
    .await??;
    let cookie = Cookie::build((TOKEN_COOKIE, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::days(365));
    Ok((cookies.add(cookie), StatusCode::NO_CONTENT))
}

pub async fn page(_: Controller, State(state): State<Arc<AppState>>) -> Result<Json<Page>> {
    let page = session(&state)?.read_page().await.map_err(Error::Tv)?;
    Ok(Json(page))
}

pub async fn command(
    _: Controller,
    State(state): State<Arc<AppState>>,
    Json(command): Json<TvCommand>,
) -> Result<Json<Outcome>> {
    // A task of its own finishes even if the phone disconnects, so no command stops halfway.
    let status = task::spawn(async move { carry_out(&state, command).await }).await??;
    Ok(Json(Outcome { status }))
}

async fn carry_out(state: &AppState, command: TvCommand) -> Result<Status> {
    let session = session(state)?;
    let action = match command {
        TvCommand::Home => return session.home().await.map_err(Error::Tv),
        TvCommand::Back => return session.back().await.map_err(Error::Tv),
        TvCommand::VolumeUp => return change_volume(session, VolumeChange::Up).await,
        TvCommand::VolumeDown => return change_volume(session, VolumeChange::Down).await,
        TvCommand::Mute => return change_volume(session, VolumeChange::ToggleMute).await,
        TvCommand::Open { tile } => {
            let Some(tile) = state.config.tile(&tile) else {
                return Err(Error::NoTile(tile));
            };
            return session.open(tile.url.as_str()).await.map_err(Error::Tv);
        }
        TvCommand::ShowPairing => {
            // The home page always has the code on it.
            session.home().await.map_err(Error::Tv)?;
            return Ok(Status::PairingShown);
        }
        TvCommand::PlayPause => PageAction::Toggle,
        TvCommand::Select { card } => PageAction::Select(card),
        TvCommand::ScrollTo { card } => PageAction::ScrollTo(card),
        TvCommand::Search { query } => PageAction::Search(query),
        TvCommand::Seek { seconds } => PageAction::Seek(seconds),
        TvCommand::Skip { seconds } => PageAction::Skip(seconds),
        TvCommand::Point { x, y } => PageAction::Point { x, y },
        TvCommand::Tap => PageAction::Tap,
        TvCommand::Scroll { by } => PageAction::Wheel(by),
    };
    session.act(&action).await.map_err(Error::Tv)
}

async fn change_volume(session: &Session, change: VolumeChange) -> Result<Status> {
    session.change_volume(change).await.map_err(Error::Tv)
}

fn session(state: &AppState) -> Result<&Session> {
    state.session.get().ok_or(Error::Starting)
}
