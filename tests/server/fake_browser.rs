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
use tokio::{net::TcpListener, time::sleep};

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
    opened: usize,
    calls: Vec<Call>,
    answers: HashMap<&'static str, Answer>,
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
            opened: 0,
            calls: Vec::new(),
            answers: HashMap::new(),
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

    fn set(&self, to: &'static str, answer: Answer) {
        self.state.lock().unwrap().answers.insert(to, answer);
    }

    pub fn tabs(&self) -> Vec<String> {
        self.state.lock().unwrap().tabs.clone()
    }

    pub fn close_tabs(&self) {
        self.state.lock().unwrap().tabs.clear();
    }

    pub fn take_calls(&self) -> Vec<Call> {
        std::mem::take(&mut self.state.lock().unwrap().calls)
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
    socket.on_upgrade(|socket| serve(socket, state))
}

async fn tab_socket(
    State(state): State<Shared>,
    Path(id): Path<String>,
    socket: WebSocketUpgrade,
) -> Response {
    if !state.lock().unwrap().tabs.contains(&id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    socket.on_upgrade(|socket| serve(socket, state))
}

async fn serve(mut socket: WebSocket, state: Shared) {
    while let Some(Ok(message)) = socket.recv().await {
        let Message::Text(text) = message else {
            continue;
        };
        let request: Value = serde_json::from_str(&text).unwrap();
        let method = request["method"].as_str().unwrap();
        let (answer, delay) = state.lock().unwrap().carry_out(method, &request["params"]);
        sleep(delay).await;
        // Real browsers mix events in with the replies.
        let event = json!({ "method": "Inspector.event", "params": {} });
        let mut reply = answer;
        reply["id"] = request["id"].clone();
        for message in [event, reply] {
            if socket.send(message.to_string().into()).await.is_err() {
                return;
            }
        }
    }
}

impl Browser {
    /// Returns the reply, and how long to wait before sending it.
    fn carry_out(&mut self, method: &str, params: &Value) -> (Value, Duration) {
        self.calls.push((method.to_owned(), params.clone()));
        let action = params["expression"].as_str().map(action_in);
        let name = action.as_deref().unwrap_or(method);
        let (result, delay) = match self.answers.get(name) {
            Some(Answer::Error(message)) => {
                let reply = json!({ "error": { "message": message } });
                return (reply, Duration::ZERO);
            }
            Some(Answer::Result(result)) => (result.clone(), Duration::ZERO),
            Some(Answer::Late(result, delay)) => (result.clone(), *delay),
            None => (self.usual_result(method, params), Duration::ZERO),
        };
        let result = match action {
            // An answer that isn't a whole result is the value of the script.
            Some(_) if result.get("exceptionDetails").is_none() => {
                json!({ "result": { "value": result } })
            }
            _ => result,
        };
        (json!({ "result": result }), delay)
    }

    fn usual_result(&mut self, method: &str, params: &Value) -> Value {
        match method {
            "Target.createTarget" => {
                self.opened += 1;
                let id = format!("tab-{}", self.opened);
                self.tabs.push(id.clone());
                json!({ "targetId": id })
            }
            "Target.closeTarget" => {
                self.tabs.retain(|tab| params["targetId"] != **tab);
                json!({ "success": true })
            }
            "Target.getTargets" => {
                let info = |id: &String| json!({ "targetId": id, "type": "page" });
                let mut targets: Vec<_> = self.tabs.iter().map(info).collect();
                targets.push(json!({ "targetId": "worker", "type": "service_worker" }));
                json!({ "targetInfos": targets })
            }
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
    let (_, action) = expression.rsplit_once(r#"({"action":""#).unwrap();
    action.split('"').next().unwrap().to_owned()
}
