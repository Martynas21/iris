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
    // This can change the TV as well, so like a command it finishes even if the phone disconnects.
    let page = task::spawn(async move { Ok::<_, Error>(session(&state)?.read_page().await?) });
    Ok(Json(page.await??))
}

/// The names of the TVs found so far. The first time, that's usually none yet.
pub async fn tvs(_: Controller, State(state): State<Arc<AppState>>) -> Result<Json<Vec<String>>> {
    Ok(Json(session(&state)?.tvs()))
}

pub async fn command(
    _: Controller,
    State(state): State<Arc<AppState>>,
    Json(command): Json<TvCommand>,
) -> Result<Json<Outcome>> {
    // A task of its own finishes even if the phone disconnects, so no command stops halfway.
    let outcome = task::spawn(async move { carry_out(&state, command).await }).await??;
    Ok(Json(outcome))
}

async fn carry_out(state: &AppState, command: TvCommand) -> Result<Outcome> {
    let session = session(state)?;
    let action = match command {
        TvCommand::Home => return Ok(session.home().await?.into()),
        TvCommand::Back => return Ok(session.back().await?.into()),
        TvCommand::VolumeUp => return Ok(session.change_volume(VolumeChange::Up).await?.into()),
        TvCommand::VolumeDown => {
            return Ok(session.change_volume(VolumeChange::Down).await?.into());
        }
        TvCommand::SetVolume { level } => {
            return Ok(session.change_volume(VolumeChange::To(level)).await?.into());
        }
        TvCommand::Mute => {
            return Ok(session
                .change_volume(VolumeChange::ToggleMute)
                .await?
                .into());
        }
        TvCommand::Open { tile } => {
            let Some(tile) = state.config.tile(&tile) else {
                return Err(Error::NoTile(tile));
            };
            return Ok(session.open(tile).await?.into());
        }
        TvCommand::ShowPairing => {
            // The home page always has the code on it.
            session.home().await?;
            return Ok(Status::PairingShown.into());
        }
        TvCommand::Fullscreen => return Ok(session.toggle_fullscreen().await?.into()),
        TvCommand::Cast { tv } => return Ok(session.cast(tv).await?.into()),
        TvCommand::StopCasting => return Ok(session.stop_casting().await?.into()),
        TvCommand::PlayPause => PageAction::Toggle,
        TvCommand::Select { card } => PageAction::Select(card),
        TvCommand::ScrollTo {
            card,
            next,
            progress,
        } => PageAction::ScrollTo {
            card,
            next,
            progress,
        },
        TvCommand::Search { query } => PageAction::Search(query),
        TvCommand::Seek { seconds } => PageAction::Seek(seconds),
        TvCommand::Skip { seconds } => PageAction::Skip(seconds),
        TvCommand::Point { x, y } => PageAction::Point { x, y },
        TvCommand::Tap => PageAction::Tap,
        TvCommand::Scroll { by } => PageAction::Wheel(by),
        TvCommand::Type { field, text } => PageAction::Type { field, text },
        TvCommand::Enter { field } => PageAction::Enter(field),
    };
    Ok(session.act(&action).await?)
}

fn session(state: &AppState) -> Result<&Session> {
    state.session.get().ok_or(Error::Starting)
}
