use std::{
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::Instant,
};

use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{HeaderName, Request, StatusCode, header},
    response::Response,
};
use iris::{
    browser::{DevTools, Session},
    pairing::Pairing,
    server::{self, AppState, Connection},
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

use crate::fake_browser::FakeBrowser;

pub const MAC: Connection = Connection {
    peer: IpAddr::V4(Ipv4Addr::LOCALHOST),
    local: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
};
pub const PHONE: Connection = Connection {
    peer: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)),
    local: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10))),
};
pub const LOCALHOST: &str = "localhost:7777";
pub const NETWORK_HOST: &str = "192.168.1.10:7777";
pub const HOME_URL: &str = "http://127.0.0.1:7777/tv";

pub type Headers<'a> = &'a [(HeaderName, &'a str)];

/// Iris with two tiles, and no TV unless it's given one.
pub struct Iris {
    pub state: Arc<AppState>,
    _folder: TempDir,
}

impl Iris {
    pub fn new() -> Self {
        Self::with_settings("server_port = 7777", |_| {})
    }

    pub fn with_settings(settings: &str, change: impl FnOnce(&mut AppState)) -> Self {
        let folder = TempDir::new().unwrap();
        let config = toml::from_str(&format!(
            r#"
            {settings}
            debug_port = 9333
            [[tiles]]
            name = "<b>Films</b>"
            url = "https://example.com/"
            [[tiles]]
            name = "Music"
            url = "https://music.example/"
            "#,
        ))
        .unwrap();
        let pairing = Pairing::load(folder.path().join("devices.toml")).unwrap();
        let mut state = AppState::new(config, pairing);
        state.host_name = Some("my-mac.local".into());
        change(&mut state);
        Self {
            state: Arc::new(state),
            _folder: folder,
        }
    }

    pub async fn with_tv(browser: &FakeBrowser) -> Self {
        let iris = Self::new();
        let devtools = DevTools::new(browser.port).unwrap();
        let session = Session::attach(devtools, HOME_URL.into()).await.unwrap();
        iris.state.session.set(session).unwrap();
        browser.take_calls();
        iris
    }

    async fn send(&self, from: Connection, mut request: Request<Body>) -> Response {
        request.extensions_mut().insert(ConnectInfo(from));
        server::router(self.state.clone())
            .oneshot(request)
            .await
            .unwrap()
    }

    pub async fn get(&self, from: Connection, host: &str, path: &str) -> Response {
        let request = Request::get(path).header(header::HOST, host);
        self.send(from, request.body(Body::empty()).unwrap()).await
    }

    pub async fn post(
        &self,
        from: Connection,
        path: &str,
        headers: Headers<'_>,
        body: impl ToString,
    ) -> Response {
        let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
        for (name, value) in headers {
            request = request.header(name, *value);
        }
        let body = Body::from(body.to_string());
        self.send(from, request.body(body).unwrap()).await
    }

    /// Tries a harmless command. Without a TV, one that's allowed gets as far as 503.
    pub async fn try_command(&self, from: Connection, headers: Headers<'_>) -> StatusCode {
        let body = json!({ "command": "home" });
        self.post(from, "/api/command", headers, body)
            .await
            .status()
    }

    /// Sends a command from this computer, and returns the status or the error message.
    pub async fn command(&self, command: Value) -> Result<Value, String> {
        let headers = [(header::HOST, LOCALHOST)];
        let response = self.post(MAC, "/api/command", &headers, command).await;
        let is_ok = response.status().is_success();
        let text = text(response).await;
        if is_ok {
            Ok(serde_json::from_str::<Value>(&text).unwrap()["status"].take())
        } else {
            Err(text)
        }
    }

    pub fn code(&self) -> String {
        self.state.pairing.code(Instant::now())
    }
}

pub async fn text(response: Response) -> String {
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(body.into()).unwrap()
}
