//! The web server: the TV's home page, the phones' remote control, and the API behind both.

mod access;
mod api;
mod error;
mod pages;

use std::{
    io,
    net::{IpAddr, Ipv4Addr, UdpSocket},
    sync::{Arc, OnceLock},
};

use axum::{
    Router,
    http::{HeaderValue, header},
    routing::{get, post},
};
use tokio::net::TcpListener;
use tower_http::set_header::SetResponseHeaderLayer;

pub use access::Connection;

use crate::{browser::Session, config::Config, pairing::Pairing};

#[derive(Debug)]
pub struct AppState {
    pub config: Config,
    pub pairing: Pairing,
    /// Empty until the TV browser has started.
    pub session: OnceLock<Session>,
    pub host_name: Option<String>,
    pub locale: Option<String>,
}

impl AppState {
    pub fn new(config: Config, pairing: Pairing) -> Self {
        Self {
            config,
            pairing,
            session: OnceLock::new(),
            host_name: None,
            locale: None,
        }
    }

    /// Where phones can open the remote control. The last one works without looking up a name.
    pub fn remote_urls(&self) -> Vec<String> {
        let address = network_address().map(|ip| ip.to_string());
        self.host_name
            .iter()
            .chain(&address)
            .map(|host| format!("http://{host}:{}/rc", self.config.server_port))
            .collect()
    }
}

/// This computer's address on the network that leads to the internet.
fn network_address() -> Option<IpAddr> {
    // Connecting a UDP socket sends nothing. It only picks the network interface.
    const ANYWHERE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((ANYWHERE, 9)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/tv", get(pages::tv))
        .route("/tv/pairing", get(api::pairing_code))
        .route("/rc", get(pages::remote))
        .route("/api/pair", post(api::pair))
        .route("/api/page", get(api::page))
        .route("/api/tvs", get(api::tvs))
        .route("/api/command", post(api::command))
        .merge(pages::assets())
        // Other sites mustn't be able to show the remote and trick someone into pressing it.
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("frame-ancestors 'none'"),
        ))
        .with_state(state)
}

pub async fn serve(listener: TcpListener, state: Arc<AppState>) -> io::Result<()> {
    let app = router(state).into_make_service_with_connect_info::<Connection>();
    axum::serve(listener, app).await
}
