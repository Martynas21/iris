use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{
        Path, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Value, json};
use tokio::{
    net::TcpListener,
    sync::mpsc,
    time::{Instant, interval, sleep},
};

/// A command that the browser received, and its parameters.
pub type Call = (String, Value);

/// Speaks just enough of the `DevTools` protocol for Iris, and records what it's told.
pub struct FakeBrowser {
    pub port: u16,
    state: Arc<Mutex<Browser>>,
}

struct Browser {
    port: u16,
    tabs: Vec<String>,
    /// Which tab opened another, by the ID of the other.
    openers: HashMap<String, String>,
    urls: HashMap<String, String>,
    opened: usize,
    /// How many times a tab has been connected to.
    connections: usize,
    last_used_tab: String,
    calls: Vec<Call>,
    /// The method or action of each call to a tab, after the tab's ID.
    tab_calls: Vec<(String, String)>,
    answers: HashMap<&'static str, Answer>,
    /// Answers that only one tab gives.
    tab_answers: HashMap<(String, &'static str), Answer>,
    /// The TVs on the network: how each is found, and its name.
    tvs: Vec<(&'static str, String)>,
    /// The tab that's being cast, and the TV it's on.
    cast: Option<(String, String)>,
    /// When a cast that was told to stop is over. TVs take a moment.
    cast_ends: Option<Instant>,
    /// How many connections use the `Cast` domain. A real browser can crash if that's two.
    casters: usize,
}

/// What a method, or an action of the page's script, results in.
enum Answer {
    Result(Value),
    Error(&'static str),
    Late(Value, Duration),
}

type Shared = Arc<Mutex<Browser>>;

impl FakeBrowser {
    /// Starts with a tab that the browser restored from its last session.
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(Browser {
            port,
            tabs: vec!["restored".into()],
            openers: HashMap::new(),
            urls: HashMap::new(),
            opened: 0,
            connections: 0,
            last_used_tab: String::new(),
            calls: Vec::new(),
            tab_calls: Vec::new(),
            answers: HashMap::new(),
            tab_answers: HashMap::new(),
            tvs: Vec::new(),
            cast: None,
            cast_ends: None,
            casters: 0,
        }));
        let app = Router::new()
            .route("/json/version", get(version))
            .route("/devtools/browser", get(browser_socket))
            .route("/devtools/page/{id}", get(tab_socket))
            .with_state(state.clone());
        tokio::spawn(async { axum::serve(listener, app).await });
        Self { port, state }
    }

    /// Sets the result of a method such as `Page.navigate`, or of an action such as `toggle`.
    pub fn answer(&self, to: &'static str, result: Value) {
        self.set(to, Answer::Result(result));
    }

    pub fn answer_late(&self, to: &'static str, result: Value, delay: Duration) {
        self.set(to, Answer::Late(result, delay));
    }

    pub fn fail(&self, method: &'static str, message: &'static str) {
        self.set(method, Answer::Error(message));
    }

    /// Has one tab answer differently from the others.
    pub fn answer_late_from(&self, tab: &str, to: &'static str, result: Value, delay: Duration) {
        let mut browser = self.state.lock().unwrap();
        let answer = Answer::Late(result, delay);
        browser.tab_answers.insert((tab.to_owned(), to), answer);
    }

    fn set(&self, to: &'static str, answer: Answer) {
        self.state.lock().unwrap().answers.insert(to, answer);
    }

    pub fn tabs(&self) -> Vec<String> {
        self.state.lock().unwrap().tabs.clone()
    }

    /// Opens a tab as a page would, and returns its ID.
    pub fn open_tab_from(&self, opener: &str) -> String {
        let mut browser = self.state.lock().unwrap();
        let id = browser.add_tab();
        browser.openers.insert(id.clone(), opener.to_owned());
        id
    }

    pub async fn close_tab(&self, id: &str) {
        self.state.lock().unwrap().tabs.retain(|tab| tab != id);
        // Iris hears of it a moment later.
        sleep(Duration::from_millis(100)).await;
    }

    pub async fn close_tabs(&self) {
        self.state.lock().unwrap().tabs.clear();
        // Iris hears of it a moment later.
        sleep(Duration::from_millis(100)).await;
    }

    /// Puts TVs on the network, by how they're found (`cast` or `dial`) and their names.
    pub fn set_tvs(&self, tvs: &[(&'static str, &str)]) {
        let tvs = tvs.iter().map(|(kind, name)| (*kind, (*name).to_owned()));
        self.state.lock().unwrap().tvs = tvs.collect();
    }

    /// The tab that's being cast, and the TV it's on.
    pub fn cast(&self) -> Option<(String, String)> {
        let mut browser = self.state.lock().unwrap();
        browser.end_stopped_cast();
        browser.cast.clone()
    }

    /// Ends the cast from the TV's side.
    pub fn end_cast(&self) {
        self.state.lock().unwrap().cast = None;
    }

    pub fn set_url(&self, tab: &str, url: &str) {
        let mut browser = self.state.lock().unwrap();
        browser.urls.insert(tab.to_owned(), url.to_owned());
    }

    pub fn open_tab(&self) -> String {
        self.state.lock().unwrap().add_tab()
    }

    /// The tab that the last call to any tab was for.
    pub fn last_used_tab(&self) -> String {
        self.state.lock().unwrap().last_used_tab.clone()
    }

    pub fn connections(&self) -> usize {
        self.state.lock().unwrap().connections
    }

    pub fn take_calls(&self) -> Vec<Call> {
        let mut browser = self.state.lock().unwrap();
        browser.tab_calls.clear();
        std::mem::take(&mut browser.calls)
    }

    /// The methods and actions that one tab was asked for since the last look.
    pub fn calls_to(&self, tab: &str) -> Vec<String> {
        let browser = self.state.lock().unwrap();
        let calls = browser.tab_calls.iter().filter(|(id, _)| id == tab);
        calls.map(|(_, name)| name.clone()).collect()
    }

    /// The parameters of each call of one method since the last look.
    pub fn take(&self, method: &str) -> Vec<Value> {
        self.take_calls()
            .into_iter()
            .filter(|(name, _)| name == method)
            .map(|(_, params)| params)
            .collect()
    }
}

async fn version(State(state): State<Shared>) -> Json<Value> {
    let port = state.lock().unwrap().port;
    let url = format!("ws://127.0.0.1:{port}/devtools/browser");
    Json(json!({ "webSocketDebuggerUrl": url }))
}

async fn browser_socket(State(state): State<Shared>, socket: WebSocketUpgrade) -> Response {
    socket.on_upgrade(|socket| serve(socket, state, None))
}

async fn tab_socket(
    State(state): State<Shared>,
    Path(id): Path<String>,
    socket: WebSocketUpgrade,
) -> Response {
    if !state.lock().unwrap().tabs.contains(&id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    state.lock().unwrap().connections += 1;
    socket.on_upgrade(|socket| serve(socket, state, Some(id)))
}

/// Serves until the client leaves or the tab is closed. A late answer doesn't hold up the others.
async fn serve(mut socket: WebSocket, state: Shared, tab: Option<String>) {
    let (replies, mut ready) = mpsc::unbounded_channel::<Value>();
    let mut look = interval(Duration::from_millis(5));
    let mut sinks = SinkList {
        state: state.clone(),
        sent: None,
    };
    loop {
        let message = tokio::select! {
            message = socket.recv() => message,
            Some(reply) = ready.recv() => {
                // Real browsers mix events in with the replies.
                let event = json!({ "method": "Inspector.event", "params": {} });
                for message in [event, reply] {
                    if socket.send(message.to_string().into()).await.is_err() {
                        return;
                    }
                }
                continue;
            }
            _ = look.tick() => {
                if tab.as_ref().is_some_and(|tab| !state.lock().unwrap().tabs.contains(tab)) {
                    return;
                }
                if let Some(event) = sinks.changed()
                    && socket.send(event.to_string().into()).await.is_err()
                {
                    return;
                }
                continue;
            }
        };
        let Some(Ok(message)) = message else {
            return;
        };
        let Message::Text(text) = message else {
            continue;
        };
        let request: Value = serde_json::from_str(&text).unwrap();
        let method = request["method"].as_str().unwrap();
        if method == "Cast.enable" {
            sinks.start();
        }
        if let Some(tab) = &tab {
            state.lock().unwrap().last_used_tab.clone_from(tab);
        }
        let (mut reply, delay) =
            state
                .lock()
                .unwrap()
                .carry_out(tab.as_deref(), method, &request["params"]);
        reply["id"] = request["id"].clone();
        let replies = replies.clone();
        tokio::spawn(async move {
            sleep(delay).await;
            let _ = replies.send(reply);
        });
    }
}

/// Tells a connection that has enabled the `Cast` domain about the TVs.
struct SinkList {
    state: Shared,
    sent: Option<Value>,
}

impl SinkList {
    fn start(&mut self) {
        let mut browser = self.state.lock().unwrap();
        browser.casters += 1;
        let casters = browser.casters;
        drop(browser);
        assert_eq!(casters, 1, "this can crash a real browser");
        self.sent = Some(Value::Null);
    }

    /// The event for a list that differs from the last one. The first is empty, as in real browsers.
    fn changed(&mut self) -> Option<Value> {
        let sent = self.sent.as_ref()?;
        let sinks = if sent.is_null() {
            json!([])
        } else {
            self.state.lock().unwrap().sinks()
        };
        if *sent == sinks {
            return None;
        }
        self.sent = Some(sinks.clone());
        Some(json!({ "method": "Cast.sinksUpdated", "params": { "sinks": sinks } }))
    }
}

impl Drop for SinkList {
    fn drop(&mut self) {
        if self.sent.is_some()
            && let Ok(mut browser) = self.state.lock()
        {
            browser.casters -= 1;
        }
    }
}

impl Browser {
    fn end_stopped_cast(&mut self) {
        if self.cast_ends.is_some_and(|end| end <= Instant::now()) {
            self.cast = None;
            self.cast_ends = None;
        }
    }

    fn sinks(&mut self) -> Value {
        self.end_stopped_cast();
        let sinks = self.tvs.iter().map(|(kind, name)| {
            let mut sink = json!({ "id": format!("{kind}:{name}"), "name": name });
            let is_cast = self.cast.as_ref().is_some_and(|(_, tv)| tv == name);
            if *kind == "cast" && is_cast {
                sink["session"] = "Casting tab".into();
            }
            sink
        });
        sinks.collect()
    }

    fn add_tab(&mut self) -> String {
        self.opened += 1;
        let id = format!("tab-{}", self.opened);
        self.tabs.push(id.clone());
        id
    }

    /// Returns the reply, and how long to wait before sending it.
    fn carry_out(&mut self, tab: Option<&str>, method: &str, params: &Value) -> (Value, Duration) {
        self.calls.push((method.to_owned(), params.clone()));
        let action = params["expression"].as_str().map(action_in);
        let name = action.as_deref().unwrap_or(method);
        let own = tab.and_then(|tab| {
            self.tab_calls.push((tab.to_owned(), name.to_owned()));
            let mut answers = self.tab_answers.iter();
            answers.find(|((id, to), _)| id == tab && *to == name)
        });
        let answer = own.map(|(_, answer)| answer);
        let (result, delay) = match answer.or_else(|| self.answers.get(name)) {
            Some(Answer::Error(message)) => {
                let reply = json!({ "error": { "message": message } });
                return (reply, Duration::ZERO);
            }
            Some(Answer::Result(result)) => (result.clone(), Duration::ZERO),
            Some(Answer::Late(result, delay)) => (result.clone(), *delay),
            None => (
                self.usual_result(method, action.as_deref(), params),
                Duration::ZERO,
            ),
        };
        match (method, tab) {
            ("Cast.startTabMirroring", Some(tab)) => {
                self.end_stopped_cast();
                self.cast_ends = None;
                let tv = params["sinkName"].as_str().unwrap();
                // Two casts to one TV can share its session. The old one then ends it for both.
                self.cast = match self.cast {
                    Some(_) => None,
                    None => Some((tab.to_owned(), tv.to_owned())),
                };
            }
            ("Cast.stopCasting", _) => {
                self.cast_ends = Some(Instant::now() + Duration::from_millis(150));
            }
            _ => {}
        }
        let result = match action {
            // An answer that isn't a whole result is the value of the script.
            Some(_) if result.get("exceptionDetails").is_none() => {
                json!({ "result": { "value": result } })
            }
            _ => result,
        };
        (json!({ "result": result }), delay)
    }

    fn usual_result(&mut self, method: &str, action: Option<&str>, params: &Value) -> Value {
        match method {
            "Target.createTarget" => {
                json!({ "targetId": self.add_tab() })
            }
            "Target.closeTarget" => {
                self.tabs.retain(|tab| params["targetId"] != **tab);
                json!({ "success": true })
            }
            "Target.getTargets" => {
                let info = |id: &String| {
                    let mut info = json!({ "targetId": id, "type": "page", "url": "" });
                    if let Some(url) = self.urls.get(id) {
                        info["url"] = json!(url);
                    }
                    if let Some(opener) = self.openers.get(id) {
                        info["openerId"] = json!(opener);
                    }
                    info
                };
                let mut targets: Vec<_> = self.tabs.iter().map(info).collect();
                targets.push(json!({ "targetId": "worker", "type": "service_worker" }));
                json!({ "targetInfos": targets })
            }
            "Browser.getWindowForTarget" => json!({ "windowId": 7, "bounds": {} }),
            // Without a process, Iris can't bring a real app to the front during the tests.
            "SystemInfo.getProcessInfo" => json!({ "processInfo": [] }),
            "Runtime.evaluate" if action == Some("ping") => json!(true),
            "Runtime.evaluate" => Value::Null,
            _ => json!({}),
        }
    }
}

/// The name of the action in the page's script, or of the home page's function that's called.
fn action_in(expression: &str) -> String {
    for function in ["closeIris", "reopenIris"] {
        if expression.starts_with("location.href") && expression.contains(function) {
            return function.to_owned();
        }
    }
    if expression.contains("chrome-error:") {
        return "ping".to_owned();
    }
    if expression.starts_with("location.href") && expression.ends_with("&& true") {
        return "home_check".to_owned();
    }
    if expression.contains("availWidth") {
        return "screen".to_owned();
    }
    if expression.contains("readyState") {
        return "loaded".to_owned();
    }
    if expression.contains("irisQuiet") {
        let is_quiet = expression.ends_with("(true)");
        return if is_quiet { "quiet" } else { "unquiet" }.to_owned();
    }
    let (_, action) = expression.rsplit_once(r#"({"action":""#).unwrap();
    action.split('"').next().unwrap().to_owned()
}
