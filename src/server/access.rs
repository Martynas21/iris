//! Who may do what. Each extractor lets a request through only if its sender may make it.
//!
//! The browser on this computer is trusted. Phones have to pair first. Checking the `Host` and
//! `Origin` headers keeps other websites from using either one's access.

use std::{net::IpAddr, sync::Arc};

use axum::{
    extract::{ConnectInfo, FromRequestParts, connect_info::Connected},
    http::{
        HeaderMap, header,
        request::Parts,
        uri::{Authority, Scheme, Uri},
    },
    serve::IncomingStream,
};
use axum_extra::extract::CookieJar;
use tokio::net::TcpListener;

use super::{AppState, error::Error};

pub const TOKEN_COOKIE: &str = "iris_token";

/// The two ends of a request's connection.
#[derive(Clone, Copy, Debug)]
pub struct Connection {
    pub peer: IpAddr,
    pub local: Option<IpAddr>,
}

impl Connected<IncomingStream<'_, TcpListener>> for Connection {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        Self {
            peer: stream.remote_addr().ip(),
            local: stream.io().local_addr().ok().map(|address| address.ip()),
        }
    }
}

/// A request from this computer's own browser.
pub struct ThisComputer;

impl FromRequestParts<Arc<AppState>> for ThisComputer {
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let connection = connection(parts, state).await?;
        let host = host(&parts.headers).ok_or(Error::NotAllowed)?;
        if is_this_computer(state, connection, &host) {
            Ok(Self)
        } else {
            Err(Error::NotAllowed)
        }
    }
}

/// A request to one of this computer's own addresses, that no other website made.
pub struct Visitor {
    /// Whether they may control the TV, because they're on this computer or a paired phone.
    pub is_trusted: bool,
}

impl FromRequestParts<Arc<AppState>> for Visitor {
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let connection = connection(parts, state).await?;
        let host = host(&parts.headers).ok_or(Error::NotAllowed)?;
        let is_this_computer = is_this_computer(state, connection, &host);
        let is_own_address = is_this_computer || is_network_address(state, connection, &host);
        if !is_own_address || !is_same_origin(&parts.headers, &host) {
            return Err(Error::NotAllowed);
        }
        let is_paired = || {
            CookieJar::from_headers(&parts.headers)
                .get(TOKEN_COOKIE)
                .is_some_and(|token| state.pairing.is_paired(token.value()))
        };
        Ok(Self {
            is_trusted: is_this_computer || is_paired(),
        })
    }
}

/// A request from someone who may control the TV.
pub struct Controller;

impl FromRequestParts<Arc<AppState>> for Controller {
    type Rejection = Error;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let visitor = Visitor::from_request_parts(parts, state).await?;
        if visitor.is_trusted {
            Ok(Self)
        } else {
            Err(Error::NotPaired)
        }
    }
}

async fn connection(parts: &mut Parts, state: &Arc<AppState>) -> Result<Connection, Error> {
    let ConnectInfo(connection) = ConnectInfo::from_request_parts(parts, state)
        .await
        .map_err(|_| Error::NotAllowed)?;
    Ok(connection)
}

fn host(headers: &HeaderMap) -> Option<Authority> {
    Authority::try_from(headers.get(header::HOST)?.as_bytes()).ok()
}

fn is_this_computer(state: &AppState, connection: Connection, host: &Authority) -> bool {
    connection.peer.is_loopback()
        && ["localhost", "127.0.0.1"]
            .iter()
            .any(|name| is_at(host, name, state.config.server_port))
}

fn is_network_address(state: &AppState, connection: Connection, host: &Authority) -> bool {
    let local = connection.local.map(|ip| ip.to_string());
    state
        .host_name
        .iter()
        .chain(&local)
        .any(|name| is_at(host, name, state.config.server_port))
}

fn is_at(authority: &Authority, name: &str, port: u16) -> bool {
    authority.host().eq_ignore_ascii_case(name) && port_of(authority) == port
}

/// Browsers leave out the port if it's the usual one.
fn port_of(authority: &Authority) -> u16 {
    authority.port_u16().unwrap_or(80)
}

/// Whether the page that made the request, if any, came from the same address.
fn is_same_origin(headers: &HeaderMap, host: &Authority) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(origin) = Uri::try_from(origin.as_bytes()) else {
        return false;
    };
    origin.scheme() == Some(&Scheme::HTTP)
        && origin
            .authority()
            .is_some_and(|origin| is_at(origin, host.host(), port_of(host)))
}
