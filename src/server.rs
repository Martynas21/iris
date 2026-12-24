use std::{
    net::{IpAddr, Ipv4Addr, UdpSocket},
    sync::{Arc, OnceLock},
    time::Instant,
};

use askama::Template;
use axum::{
    Json, Router,
    extract::{ConnectInfo, State, connect_info::Connected},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    serve::IncomingStream,
};
use qrcode::{QrCode, render::svg};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::TcpListener;

use crate::{
    browser::{Session, VolumeChange},
    config::{Config, Tile},
    pairing::{PairError, Pairing},
    protocol::{Outcome, Page, Status, TvCommand},
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub session: Arc<OnceLock<Session>>,
    pub pairing: Arc<Pairing>,
    pub host_name: Option<String>,
    pub locale: Option<String>,
}

impl AppState {
    pub fn remote_urls(&self) -> Vec<String> {
        let address = network_address().map(|ip| ip.to_string());
        self.host_name
            .iter()
            .chain(&address)
            .map(|host| format!("http://{host}:{}/rc", self.config.server_port))
            .collect()
    }
}

fn network_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

#[derive(Clone, Copy)]
pub struct Connection {
    peer: IpAddr,
    local: Option<IpAddr>,
}

impl Connected<IncomingStream<'_, TcpListener>> for Connection {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        Self {
            peer: stream.remote_addr().ip(),
            local: stream.io().local_addr().ok().map(|address| address.ip()),
        }
    }
}

#[derive(Deserialize)]
struct PairRequest {
    code: String,
    name: String,
}

#[derive(Template)]
#[template(path = "tv.html")]
struct TvPage<'a> {
    tiles: &'a [Tile],
    theme: &'static str,
    locale: Option<&'a str>,
}

#[derive(Serialize)]
struct VisibleCode {
    code: String,
    qr: Option<String>,
}

#[derive(Template)]
#[template(path = "pair.html")]
struct PairPage;

#[derive(Template)]
#[template(path = "rc.html")]
struct RcPage<'a> {
    tiles: &'a [Tile],
}

const TOKEN_COOKIE: &str = "iris_token";

type Rejection = (StatusCode, &'static str);

const NOT_ALLOWED: Rejection = (StatusCode::FORBIDDEN, "request not allowed");

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/tv", get(tv))
        .route("/tv/pairing", get(tv_pairing))
        .route(
            "/tv/day.js",
            get(script(include_str!("../static/tv/day.js"))),
        )
        .route(
            "/tv/scene.js",
            get(script(include_str!("../static/tv/scene.js"))),
        )
        .route(
            "/tv/page.js",
            get(script(include_str!("../static/tv/page.js"))),
        )
        .route("/rc", get(rc))
        .route("/api/pair", post(pair))
        .route("/api/page", get(page))
        .route("/api/command", post(command))
        .with_state(state)
}

fn script(source: &'static str) -> impl IntoResponse + Clone {
    ([(header::CONTENT_TYPE, "text/javascript")], source)
}

async fn tv(
    State(state): State<AppState>,
    ConnectInfo(connection): ConnectInfo<Connection>,
    headers: HeaderMap,
) -> Response {
    if !is_this_computer(&state, connection, &headers) {
        return NOT_ALLOWED.into_response();
    }
    render(&TvPage {
        tiles: &state.config.tiles,
        theme: state.config.theme.name(),
        locale: state.locale.as_deref(),
    })
}

fn qr_svg(url: &str, code: &str) -> Option<String> {
    let qr = QrCode::new(format!("{url}#{code}")).ok()?;
    Some(qr.render::<svg::Color>().build())
}

async fn tv_pairing(
    State(state): State<AppState>,
    ConnectInfo(connection): ConnectInfo<Connection>,
    headers: HeaderMap,
) -> Result<Json<Option<VisibleCode>>, Rejection> {
    if !is_this_computer(&state, connection, &headers) {
        return Err(NOT_ALLOWED);
    }
    let visible = state.pairing.visible_code(Instant::now()).map(|code| {
        let qr = state
            .remote_urls()
            .last()
            .and_then(|url| qr_svg(url, &code));
        VisibleCode { code, qr }
    });
    Ok(Json(visible))
}

async fn rc(
    State(state): State<AppState>,
    ConnectInfo(connection): ConnectInfo<Connection>,
    headers: HeaderMap,
) -> Response {
    if !is_known_address(&state, connection, &headers) {
        return NOT_ALLOWED.into_response();
    }
    if !may_control(&state, connection, &headers) {
        return render(&PairPage);
    }
    render(&RcPage {
        tiles: &state.config.tiles,
    })
}

async fn pair(
    State(state): State<AppState>,
    ConnectInfo(connection): ConnectInfo<Connection>,
    headers: HeaderMap,
    Json(request): Json<PairRequest>,
) -> Response {
    if !is_known_address(&state, connection, &headers) {
        return NOT_ALLOWED.into_response();
    }
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        let message = "Enter a name of up to 40 characters.";
        return (StatusCode::BAD_REQUEST, message).into_response();
    }
    match state
        .pairing
        .pair(request.code.trim(), name, Instant::now())
    {
        Ok(token) => {
            let cookie =
                format!("{TOKEN_COOKIE}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=31536000");
            (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
        }
        Err(PairError::WrongCode) => (
            StatusCode::FORBIDDEN,
            "That code is wrong or has expired. Check the TV for the current one.",
        )
            .into_response(),
        Err(PairError::Locked) => (
            StatusCode::TOO_MANY_REQUESTS,
            "Too many wrong codes. Wait a minute, then enter the new code on the TV.",
        )
            .into_response(),
        Err(PairError::Storage(error)) => {
            eprintln!("could not pair {name:?}: {error:#}");
            let message = "Iris couldn't save this phone. See the terminal for details.";
            (StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
        }
    }
}

fn render(page: &impl Template) -> Response {
    match page.render() {
        Ok(html) => Html(html).into_response(),
        Err(error) => {
            eprintln!("could not render page: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn page(
    State(state): State<AppState>,
    ConnectInfo(connection): ConnectInfo<Connection>,
    headers: HeaderMap,
) -> Result<Json<Page>, (StatusCode, String)> {
    let session = controlled_session(&state, connection, &headers)?;
    session
        .read_page()
        .await
        .map(Json)
        .map_err(|error| (StatusCode::BAD_GATEWAY, format!("{error:#}")))
}

fn controlled_session<'a>(
    state: &'a AppState,
    connection: Connection,
    headers: &HeaderMap,
) -> Result<&'a Session, (StatusCode, String)> {
    if !is_known_address(state, connection, headers) {
        return Err((StatusCode::FORBIDDEN, "request not allowed".into()));
    }
    if !may_control(state, connection, headers) {
        return Err((StatusCode::UNAUTHORIZED, "this phone isn't paired".into()));
    }
    state.session.get().ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "the TV session is still starting".to_owned(),
    ))
}

async fn command(
    State(state): State<AppState>,
    ConnectInfo(connection): ConnectInfo<Connection>,
    headers: HeaderMap,
    Json(command): Json<TvCommand>,
) -> Result<Json<Outcome>, (StatusCode, String)> {
    let session = controlled_session(&state, connection, &headers)?;
    let result = match command {
        TvCommand::Home => session.home().await,
        TvCommand::PlayPause => session.act("toggle", "").await,
        TvCommand::VolumeUp => session.change_volume(VolumeChange::Up).await,
        TvCommand::VolumeDown => session.change_volume(VolumeChange::Down).await,
        TvCommand::Mute => session.change_volume(VolumeChange::ToggleMute).await,
        TvCommand::Back => session.back().await,
        TvCommand::ShowPairing => show_pairing(&state, session).await,
        TvCommand::Select { card } => session.act("select", &card).await,
        TvCommand::ScrollTo { card } => session.act("scroll", &card).await,
        TvCommand::Search { query } => session.act("search", &query).await,
        TvCommand::Seek { seconds } => session.act("seek", &seconds.to_string()).await,
        TvCommand::Skip { seconds } => session.act("skip", &seconds.to_string()).await,
        TvCommand::Point { x, y } => {
            let distance = json!({ "x": x, "y": y });
            session.act("point", &distance.to_string()).await
        }
        TvCommand::Tap => session.act("tap", "").await,
        TvCommand::Scroll { by } => session.act("wheel", &by.to_string()).await,
        TvCommand::Open { tile } => {
            let tile = state
                .config
                .tile(&tile)
                .ok_or_else(|| (StatusCode::NOT_FOUND, format!("no tile named {tile}")))?;
            session.open(tile.url.as_str()).await
        }
    };
    result
        .map(Json)
        .map_err(|error| (StatusCode::BAD_GATEWAY, format!("{error:#}")))
}

async fn show_pairing(state: &AppState, session: &Session) -> anyhow::Result<Outcome> {
    state.pairing.show(Instant::now());
    session.home().await?;
    Ok(Outcome {
        status: Status::PairingShown,
    })
}

fn is_known_address(state: &AppState, connection: Connection, headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let port = state.config.server_port;
    let local = connection.local.map(|ip| ip.to_string());
    let known_host = is_this_computer(state, connection, headers)
        || state
            .host_name
            .iter()
            .chain(&local)
            .any(|name| host == format!("{name}:{port}"));
    let same_origin = headers
        .get(header::ORIGIN)
        .is_none_or(|origin| origin.as_bytes() == format!("http://{host}").as_bytes());
    known_host && same_origin
}

fn is_this_computer(state: &AppState, connection: Connection, headers: &HeaderMap) -> bool {
    let port = state.config.server_port;
    connection.peer.is_loopback()
        && headers.get(header::HOST).is_some_and(|host| {
            host == format!("localhost:{port}").as_str()
                || host == format!("127.0.0.1:{port}").as_str()
        })
}

fn may_control(state: &AppState, connection: Connection, headers: &HeaderMap) -> bool {
    is_this_computer(state, connection, headers)
        || token(headers).is_some_and(|token| state.pairing.is_paired(token))
}

fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|cookies| cookies.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find_map(|(name, value)| (name == TOKEN_COOKIE).then_some(value))
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tempfile::TempDir;
    use tower::ServiceExt;

    use super::*;

    const HOME: &str = r#"{"command":"home"}"#;
    const BUTTONS: [&str; 6] = [
        "volume_up",
        "volume_down",
        "mute",
        "back",
        "home",
        "play_pause",
    ];
    const MAC: Connection = Connection {
        peer: IpAddr::V4(Ipv4Addr::LOCALHOST),
        local: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
    };
    const PHONE: Connection = Connection {
        peer: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)),
        local: Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10))),
    };

    const SCRIPTS: [&str; 3] = ["/tv/day.js", "/tv/scene.js", "/tv/page.js"];

    struct Iris {
        state: AppState,
        _folder: TempDir,
    }

    impl Iris {
        fn new() -> Self {
            Self::with_setting("")
        }

        fn with_setting(setting: &str) -> Self {
            let folder = TempDir::new().unwrap();
            let config = toml::from_str(&format!(
                r#"
                {setting}
                server_port = 7777
                debug_port = 9333
                [[tiles]]
                name = "<b>Films</b>"
                url = "https://example.com/"
                "#,
            ))
            .unwrap();
            let pairing = Pairing::load(folder.path().join("devices.toml")).unwrap();
            Self {
                state: AppState {
                    config: Arc::new(config),
                    session: Arc::default(),
                    pairing: Arc::new(pairing),
                    host_name: Some("my-mac.local".into()),
                    locale: None,
                },
                _folder: folder,
            }
        }

        async fn send(&self, from: Connection, mut request: Request<Body>) -> Response {
            request.extensions_mut().insert(ConnectInfo(from));
            router(self.state.clone()).oneshot(request).await.unwrap()
        }

        async fn get(&self, from: Connection, host: &str, path: &str) -> Response {
            let request = Request::get(path).header(header::HOST, host);
            self.send(from, request.body(Body::empty()).unwrap()).await
        }

        async fn post(
            &self,
            from: Connection,
            path: &str,
            headers: &[(header::HeaderName, &str)],
            body: String,
        ) -> Response {
            let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
            for (name, value) in headers {
                request = request.header(name, *value);
            }
            self.send(from, request.body(Body::from(body)).unwrap())
                .await
        }

        async fn command(
            &self,
            from: Connection,
            headers: &[(header::HeaderName, &str)],
        ) -> StatusCode {
            self.post(from, "/api/command", headers, HOME.into())
                .await
                .status()
        }
    }

    async fn text(response: Response) -> String {
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        String::from_utf8(body.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn pages_show_tiles_with_escaped_names() {
        let iris = Iris::new();
        for path in ["/tv", "/rc"] {
            let response = iris.get(MAC, "localhost:7777", path).await;
            assert_eq!(response.status(), StatusCode::OK);
            let html = text(response).await;
            assert!(html.contains("Films"));
            assert!(!html.contains("<b>Films"));
        }
    }

    #[tokio::test]
    async fn the_tv_can_read_the_code_and_qr() {
        let iris = Iris::new();
        let code = iris.state.pairing.code(Instant::now());
        let body = text(iris.get(MAC, "127.0.0.1:7777", "/tv/pairing").await).await;
        assert!(body.contains(&code));
        assert!(body.contains("<svg"));
        assert!(!body.contains(":7777/rc"));

        iris.state
            .pairing
            .pair(&code, "Phone", Instant::now())
            .unwrap();
        let body = text(iris.get(MAC, "127.0.0.1:7777", "/tv/pairing").await).await;
        assert_eq!(body, "null");
    }

    #[tokio::test]
    async fn tv_page_has_the_theme_and_its_scripts() {
        for (setting, theme) in [("", "hills"), (r#"theme = "sea""#, "sea")] {
            let iris = Iris::with_setting(setting);
            let html = text(iris.get(MAC, "127.0.0.1:7777", "/tv").await).await;
            assert!(html.contains(&format!(r#"data-theme="{theme}""#)));
            assert!(html.contains("/tv/page.js"));
        }
        let iris = Iris::new();
        for path in SCRIPTS {
            let response = iris.get(MAC, "127.0.0.1:7777", path).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers()[header::CONTENT_TYPE], "text/javascript");
        }
    }

    #[tokio::test]
    async fn tv_page_has_the_locale_only_when_it_is_known() {
        let mut iris = Iris::new();
        let html = text(iris.get(MAC, "127.0.0.1:7777", "/tv").await).await;
        assert!(!html.contains("data-locale"));
        iris.state.locale = Some("en-GB".into());
        let html = text(iris.get(MAC, "127.0.0.1:7777", "/tv").await).await;
        assert!(html.contains(r#"data-locale="en-GB""#));
    }

    #[tokio::test]
    async fn asking_for_the_code_needs_a_running_tv() {
        let iris = Iris::new();
        let code = iris.state.pairing.code(Instant::now());
        iris.state
            .pairing
            .pair(&code, "Phone", Instant::now())
            .unwrap();
        let headers = [(header::HOST, "localhost:7777")];
        let body = r#"{"command":"show_pairing"}"#.to_owned();
        let response = iris.post(MAC, "/api/command", &headers, body).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = text(iris.get(MAC, "localhost:7777", "/tv/pairing").await).await;
        assert_eq!(body, "null");
    }

    #[tokio::test]
    async fn other_devices_and_hosts_cannot_read_the_code() {
        let iris = Iris::new();
        for path in ["/tv", "/tv/pairing"] {
            for (from, host) in [
                (PHONE, "192.168.1.10:7777"),
                (PHONE, "localhost:7777"),
                (MAC, "evil.example:7777"),
            ] {
                let status = iris.get(from, host, path).await.status();
                assert_eq!(status, StatusCode::FORBIDDEN);
            }
        }
    }

    #[tokio::test]
    async fn rejects_cross_origin_and_unknown_hosts() {
        let iris = Iris::new();
        for (from, host, origin) in [
            (MAC, "localhost:7777", "https://evil.example"),
            (MAC, "localhost:7777", "null"),
            (MAC, "localhost:7777", "http://localhost:8000"),
            (MAC, "evil.example:7777", "http://evil.example:7777"),
            (PHONE, "192.168.1.10:7777", "https://evil.example"),
            (PHONE, "evil.example:7777", "http://evil.example:7777"),
            (PHONE, "localhost:7777", "http://localhost:7777"),
        ] {
            let headers = [(header::HOST, host), (header::ORIGIN, origin)];
            assert_eq!(iris.command(from, &headers).await, StatusCode::FORBIDDEN);
        }
        let headers = [(header::HOST, "evil.example:7777")];
        assert_eq!(iris.command(MAC, &headers).await, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn this_computer_needs_no_pairing() {
        let iris = Iris::new();
        for headers in [
            vec![
                (header::HOST, "localhost:7777"),
                (header::ORIGIN, "http://localhost:7777"),
            ],
            vec![(header::HOST, "127.0.0.1:7777")],
        ] {
            assert_eq!(
                iris.command(MAC, &headers).await,
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
    }

    #[tokio::test]
    async fn a_phone_can_send_commands_only_after_pairing() {
        let iris = Iris::new();
        for host in ["my-mac.local:7777", "192.168.1.10:7777"] {
            let html = text(iris.get(PHONE, host, "/rc").await).await;
            assert!(html.contains("Pair") && !html.contains("Films"));

            let origin = format!("http://{host}");
            let headers = [(header::HOST, host), (header::ORIGIN, origin.as_str())];
            assert_eq!(
                iris.command(PHONE, &headers).await,
                StatusCode::UNAUTHORIZED
            );

            let code = iris.state.pairing.code(Instant::now());
            let body = format!(r#"{{"code":"{code}","name":"Phone"}}"#);
            let response = iris.post(PHONE, "/api/pair", &headers, body).await;
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
            assert!(cookie.contains("HttpOnly"));
            let cookie = cookie.split(';').next().unwrap();

            let headers = [
                (header::HOST, host),
                (header::ORIGIN, origin.as_str()),
                (header::COOKIE, cookie),
            ];
            assert_eq!(
                iris.command(PHONE, &headers).await,
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
    }

    #[tokio::test]
    async fn remote_buttons_send_known_commands() {
        let iris = Iris::new();
        let html = text(iris.get(MAC, "localhost:7777", "/rc").await).await;
        for name in BUTTONS {
            assert!(
                html.contains(&format!(r#"data-command="{name}""#)),
                "{name}"
            );
            let command = format!(r#"{{"command":"{name}"}}"#);
            assert!(
                serde_json::from_str::<TvCommand>(&command).is_ok(),
                "{name}"
            );
        }
    }

    #[tokio::test]
    async fn unpaired_phones_cannot_use_any_button() {
        let iris = Iris::new();
        for name in BUTTONS.into_iter().chain(["show_pairing"]) {
            let headers = [(header::HOST, "192.168.1.10:7777")];
            let body = format!(r#"{{"command":"{name}"}}"#);
            let response = iris.post(PHONE, "/api/command", &headers, body).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{name}");
        }
    }

    #[tokio::test]
    async fn only_paired_phones_can_browse_and_search() {
        let iris = Iris::new();
        let host = "192.168.1.10:7777";
        let page = iris.get(PHONE, host, "/api/page").await;
        assert_eq!(page.status(), StatusCode::UNAUTHORIZED);
        let page = iris.get(MAC, "evil.example:7777", "/api/page").await;
        assert_eq!(page.status(), StatusCode::FORBIDDEN);
        for body in [
            r#"{"command":"search","query":"films"}"#,
            r#"{"command":"select","card":"title:1"}"#,
            r#"{"command":"scroll_to","card":"title:1"}"#,
            r#"{"command":"seek","seconds":10}"#,
            r#"{"command":"skip","seconds":-10}"#,
            r#"{"command":"point","x":0.1,"y":0.1}"#,
            r#"{"command":"tap"}"#,
            r#"{"command":"scroll","by":0.1}"#,
        ] {
            let unpaired = [(header::HOST, host)];
            let response = iris
                .post(PHONE, "/api/command", &unpaired, body.into())
                .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{body}");
            let cross_origin = [
                (header::HOST, "localhost:7777"),
                (header::ORIGIN, "https://evil.example"),
            ];
            let response = iris
                .post(MAC, "/api/command", &cross_origin, body.into())
                .await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{body}");
        }
    }
}
