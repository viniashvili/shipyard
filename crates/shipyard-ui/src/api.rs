//! HTTP client for the in-process server and its WebSocket live feed.
//! `Client` calls block: run them on the background executor (see [`fetch`] and [`call`]).

use std::time::Duration;

use gpui::{AppContext, Context, Global};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use thiserror::Error;

use crate::types::{CatalogItem, ChatEvent, ClaudeTest, Connections, LogEvent, Run, Settings};

/// Reconnect delay of the live feed.
pub const RECONNECT: Duration = Duration::from_millis(1500);

/// A failed API call; `code` is the machine-readable code (e.g. `NEEDS_GIT`) when the server sent one.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
#[error("{message}")]
pub struct ApiError {
    /// Human-readable message.
    pub message: String,
    /// Machine-readable code.
    pub code: Option<String>,
}

impl ApiError {
    /// An error without a code.
    pub fn new(message: impl Into<String>) -> Self {
        ApiError {
            message: message.into(),
            code: None,
        }
    }
}

/// Handle to the API of one server. Cheap to clone.
#[derive(Clone)]
pub struct Client {
    origin: String,
    agent: ureq::Agent,
}

impl Global for Client {}

/// Whether to opt library agents in or out of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnableOp {
    /// Opt in.
    Add,
    /// Opt out.
    Remove,
}

/// Reply of [`Client::set_enabled`].
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Enabled {
    /// Always true on success.
    pub ok: bool,
    /// The agents now enabled.
    pub enabled: Vec<String>,
}

impl Client {
    /// A client for `http://127.0.0.1:<port>`.
    pub fn new(port: u16) -> Self {
        Self::with_origin(format!("http://{}:{port}", crew::server::HOST))
    }

    /// A client for an explicit origin (no trailing slash), used by tests.
    pub fn with_origin(origin: String) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .build();
        Client { origin, agent }
    }

    /// `http://127.0.0.1:<port>`.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// `ws://127.0.0.1:<port>/ws`.
    pub fn ws_url(&self) -> String {
        format!("{}/ws", self.origin.replacen("http", "ws", 1))
    }

    /// GET `route` (e.g. `/projects`) and parse the JSON reply.
    pub fn get<T: DeserializeOwned>(&self, route: &str) -> Result<T, ApiError> {
        self.send("GET", route, None)
    }

    /// Send `method` `route` with an optional JSON body and parse the JSON reply.
    pub fn send<T: DeserializeOwned>(
        &self,
        method: &str,
        route: &str,
        body: Option<Value>,
    ) -> Result<T, ApiError> {
        parse_json(&self.raw(method, route, body)?)
    }

    /// GET `route` and return the body as text (plain-text endpoints).
    pub fn text(&self, route: &str) -> Result<String, ApiError> {
        self.raw("GET", route, None)
    }

    fn raw(&self, method: &str, route: &str, body: Option<Value>) -> Result<String, ApiError> {
        let req = self
            .agent
            .request(method, &format!("{}/api{route}", self.origin));
        let res = match body {
            Some(b) => req.send_json(b),
            None => req.call(),
        };
        match res {
            Ok(r) => r
                .into_string()
                .map_err(|e| ApiError::new(format!("could not read the reply: {e}"))),
            Err(ureq::Error::Status(code, r)) => {
                let status = r.status_text().to_string();
                let text = r.into_string().unwrap_or_default();
                Err(error_from_body(
                    &text,
                    &if status.is_empty() {
                        code.to_string()
                    } else {
                        status
                    },
                ))
            }
            Err(e) => Err(ApiError::new(e.to_string())),
        }
    }

    /// Add (opt in) or remove (opt out) library agents for a project. Idempotent.
    pub fn set_enabled(
        &self,
        project_id: &str,
        op: EnableOp,
        names: &[String],
    ) -> Result<Enabled, ApiError> {
        let op = match op {
            EnableOp::Add => "add",
            EnableOp::Remove => "remove",
        };
        self.send(
            "POST",
            &format!("/projects/{project_id}/library/agents/{op}"),
            Some(json!({ "names": names })),
        )
    }

    /// Library agents offered to a project.
    pub fn fetch_catalog(&self, project_id: &str) -> Result<Vec<CatalogItem>, ApiError> {
        #[derive(Deserialize)]
        struct Catalog {
            items: Vec<CatalogItem>,
        }
        Ok(self
            .get::<Catalog>(&format!("/projects/{project_id}/library/catalog"))?
            .items)
    }

    /// Global settings.
    pub fn fetch_settings(&self) -> Result<Settings, ApiError> {
        self.get("/settings")
    }

    /// Save a partial settings object (camelCase keys) and return the result.
    pub fn save_settings(&self, patch: Value) -> Result<Settings, ApiError> {
        self.send("PUT", "/settings", Some(patch))
    }

    /// Claude and GitHub status.
    pub fn fetch_connections(&self) -> Result<Connections, ApiError> {
        self.get("/connections")
    }

    /// Run the minimal Claude sign-in test.
    pub fn test_claude(&self) -> Result<ClaudeTest, ApiError> {
        self.send("POST", "/connections/claude/test", None)
    }
}

fn parse_json<T: DeserializeOwned>(text: &str) -> Result<T, ApiError> {
    let t = if text.trim().is_empty() { "null" } else { text };
    serde_json::from_str(t).map_err(|e| ApiError::new(format!("unexpected reply: {e}")))
}

/// `{ error, code }` body of a failed call; plain text bodies fall back to `fallback`.
fn error_from_body(text: &str, fallback: &str) -> ApiError {
    let data: Option<Value> = serde_json::from_str(text).ok();
    let field = |k: &str| {
        data.as_ref()
            .and_then(|d| d.get(k))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    ApiError {
        message: field("error").unwrap_or_else(|| fallback.to_string()),
        code: field("code"),
    }
}

/// Run a call on the background executor and hand the result to `on` on the view (stale if the view is gone).
pub fn call<T, V, F>(
    cx: &mut Context<V>,
    method: &'static str,
    route: String,
    body: Option<Value>,
    on: F,
) where
    T: DeserializeOwned + Send + 'static,
    V: 'static,
    F: FnOnce(&mut V, Result<T, ApiError>, &mut Context<V>) + 'static,
{
    let client = cx.global::<Client>().clone();
    cx.spawn(async move |this, cx| {
        let res = cx
            .background_spawn(async move { client.send::<T>(method, &route, body) })
            .await;
        this.update(cx, move |view, cx| on(view, res, cx)).ok();
    })
    .detach();
}

/// GET `route` in the background and hand the result to `on` (`useFetch`).
pub fn fetch<T, V, F>(cx: &mut Context<V>, route: String, on: F)
where
    T: DeserializeOwned + Send + 'static,
    V: 'static,
    F: FnOnce(&mut V, Result<T, ApiError>, &mut Context<V>) + 'static,
{
    call(cx, "GET", route, None, on);
}

/// A live update pushed over `/ws`.
// Msg::Run carries a whole run by design (plan contract); boxing it would break every consumer match.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum Msg {
    /// A run changed.
    Run(Run),
    /// A run log line.
    Log {
        /// Run id.
        run_id: String,
        /// The line.
        event: LogEvent,
    },
    /// A chat event.
    Chat {
        /// Chat id.
        chat_id: String,
        /// Project id.
        project_id: String,
        /// The event.
        event: ChatEvent,
    },
}

#[allow(clippy::large_enum_variant)]
#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Wire {
    Run {
        run: Run,
    },
    Log {
        run_id: String,
        event: LogEvent,
    },
    Chat {
        chat_id: String,
        project_id: String,
        event: ChatEvent,
    },
}

impl From<Wire> for Msg {
    fn from(w: Wire) -> Msg {
        match w {
            Wire::Run { run } => Msg::Run(run),
            Wire::Log { run_id, event } => Msg::Log { run_id, event },
            Wire::Chat {
                chat_id,
                project_id,
                event,
            } => Msg::Chat {
                chat_id,
                project_id,
                event,
            },
        }
    }
}

/// Parse one WebSocket text frame; `None` for messages this UI does not know.
pub fn parse_msg(text: &str) -> Option<Msg> {
    serde_json::from_str::<Wire>(text).ok().map(Msg::from)
}

/// What the live feed thread reports.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum Feed {
    /// The socket opened (`true`) or closed (`false`).
    Connected(bool),
    /// A server message.
    Msg(Msg),
}

/// Start the live feed on one std thread: connects, forwards messages, and reconnects every 1.5 s.
/// The thread stops once the receiver is dropped (noticed on the next event).
pub fn start_live_feed(client: &Client) -> async_channel::Receiver<Feed> {
    let (tx, rx) = async_channel::unbounded();
    let url = client.ws_url();
    let spawned = std::thread::Builder::new()
        .name("live-feed".into())
        .spawn(move || {
            loop {
                if let Ok((mut ws, _)) = tungstenite::connect(url.as_str()) {
                    if tx.send_blocking(Feed::Connected(true)).is_err() {
                        return;
                    }
                    loop {
                        match ws.read() {
                            Ok(tungstenite::Message::Text(t)) => {
                                if let Some(m) = parse_msg(t.as_str())
                                    && tx.send_blocking(Feed::Msg(m)).is_err()
                                {
                                    return;
                                }
                            }
                            Ok(tungstenite::Message::Close(_)) | Err(_) => break,
                            Ok(_) => {}
                        }
                    }
                    if tx.send_blocking(Feed::Connected(false)).is_err() {
                        return;
                    }
                }
                std::thread::sleep(RECONNECT);
            }
        });
    if let Err(e) = spawned {
        eprintln!("[ui] could not start the live feed: {e}");
    }
    rx
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// Serve one canned HTTP reply and return the origin.
    fn once(status: &str, body: &str) -> String {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let origin = format!("http://{}", l.local_addr().expect("addr"));
        let reply = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = s.write_all(reply.as_bytes());
            }
        });
        origin
    }

    #[test]
    fn parses_live_messages() {
        let run = json!({
            "id": "r1", "projectId": "p", "prompt": "x", "status": "running", "createdAt": "a", "updatedAt": "b",
            "baseBranch": "main", "baseCommit": "c", "branch": "b", "worktree": "w", "artifactsDir": "d"
        });
        let m = parse_msg(&json!({"type": "run", "run": run}).to_string()).expect("run");
        assert!(matches!(m, Msg::Run(r) if r.id == "r1"));
        let m = parse_msg(r#"{"type":"log","runId":"r1","event":{"ts":"t","kind":"tool","text":"Edit: a","invocationId":"i1"}}"#).expect("log");
        assert!(
            matches!(m, Msg::Log { run_id, event } if run_id == "r1" && event.invocation_id.as_deref() == Some("i1"))
        );
        let m = parse_msg(r#"{"type":"chat","chatId":"c","projectId":"p","event":{"kind":"start","messageId":"m"}}"#).expect("chat");
        assert!(matches!(m, Msg::Chat { chat_id, .. } if chat_id == "c"));
        assert!(parse_msg(r#"{"type":"other"}"#).is_none());
        assert!(parse_msg("nope").is_none());
    }

    #[test]
    fn builds_urls() {
        let c = Client::new(4399);
        assert_eq!(c.origin(), "http://127.0.0.1:4399");
        assert_eq!(c.ws_url(), "ws://127.0.0.1:4399/ws");
    }

    #[test]
    fn error_bodies_carry_message_and_code() {
        let e = error_from_body(r#"{"error":"needs git","code":"NEEDS_GIT"}"#, "Bad Request");
        assert_eq!(
            (e.message.as_str(), e.code.as_deref()),
            ("needs git", Some("NEEDS_GIT"))
        );
        let e = error_from_body("plain", "Bad Request");
        assert_eq!((e.message.as_str(), e.code), ("Bad Request", None));
    }

    #[test]
    fn get_parses_json_and_surfaces_errors() {
        let c = Client::with_origin(once("200 OK", r#"{"items":[]}"#));
        assert!(matches!(c.get::<Value>("/x"), Ok(v) if v["items"].is_array()));
        let c = Client::with_origin(once(
            "409 Conflict",
            r#"{"error":"taken","code":"CONFLICT"}"#,
        ));
        let e = c.get::<Value>("/x").expect_err("error");
        assert_eq!(
            (e.message.as_str(), e.code.as_deref()),
            ("taken", Some("CONFLICT"))
        );
        let c = Client::with_origin(once("200 OK", "hello"));
        assert_eq!(c.text("/t").as_deref(), Ok("hello"));
    }

    #[test]
    fn unreachable_server_is_an_error_not_a_panic() {
        let c = Client::with_origin("http://127.0.0.1:1".into());
        assert!(c.get::<Value>("/x").is_err());
    }
}
