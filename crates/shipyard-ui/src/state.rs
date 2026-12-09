//! The shared app state: projects, runs, settings, connection status and the current path.
//! One entity held as a global; views subscribe to its [`AppEvent`]s (the web `useLive`/`useFetch`).

use std::collections::HashMap;

use gpui::{App, AppContext, Context, Entity, EventEmitter, Global};

use crate::api::{self, Client, Feed, Msg};
use crate::appearance::Appearance;
use crate::types::{LogKind, ProjectRow, Run, Settings};
use crate::util::upsert;

/// Everything the shell and the views share.
#[derive(Default)]
pub struct AppState {
    /// Current route as a path string (see [`crate::route::Route`]).
    pub path: String,
    /// Registered projects.
    pub projects: Vec<ProjectRow>,
    /// All runs, newest first.
    pub runs: Vec<Run>,
    /// Global settings once loaded.
    pub settings: Option<Settings>,
    /// The live feed is connected.
    pub connected: bool,
    /// Latest tool action per invocation id, kept for the session.
    pub last_actions: HashMap<String, String>,
    /// The sidebar drawer is open (narrow windows).
    pub nav_open: bool,
    /// Message of the last failed settings load, if any.
    pub settings_error: Option<String>,
}

/// What changed in [`AppState`].
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum AppEvent {
    /// A live message arrived (runs are already upserted when this fires).
    Msg(Msg),
    /// The path changed.
    PathChanged,
    /// Projects or runs were (re)loaded.
    ProjectsChanged,
    /// Settings were loaded or saved.
    SettingsChanged,
    /// The live feed connected or dropped.
    ConnectedChanged,
}

impl EventEmitter<AppEvent> for AppState {}

struct GlobalState(Entity<AppState>);

impl Global for GlobalState {}

impl AppState {
    /// Create the state, register it as a global, load projects, runs and settings, and follow the live feed.
    /// Needs a [`Client`] global.
    pub fn init(cx: &mut App) -> Entity<AppState> {
        let rx = api::start_live_feed(cx.global::<Client>());
        let state = cx.new(|_| AppState {
            path: "/".into(),
            ..AppState::default()
        });
        cx.set_global(GlobalState(state.clone()));
        state.update(cx, |s, cx| {
            s.reload_projects(cx);
            s.reload_runs(cx);
            s.reload_settings(cx);
            cx.spawn(async move |this, cx| {
                while let Ok(ev) = rx.recv().await {
                    if this.update(cx, |s, cx| s.on_feed(ev, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        });
        state
    }

    /// The global state entity.
    pub fn global(cx: &App) -> Entity<AppState> {
        cx.global::<GlobalState>().0.clone()
    }

    /// Refetch `/projects`.
    pub fn reload_projects(&mut self, cx: &mut Context<Self>) {
        api::fetch::<Vec<ProjectRow>, _, _>(cx, "/projects".into(), |s, res, cx| {
            if let Ok(p) = res {
                s.projects = p;
                cx.emit(AppEvent::ProjectsChanged);
                cx.notify();
            }
        });
    }

    /// Refetch `/runs`.
    pub fn reload_runs(&mut self, cx: &mut Context<Self>) {
        api::fetch::<Vec<Run>, _, _>(cx, "/runs".into(), |s, res, cx| {
            if let Ok(r) = res {
                s.runs = r;
                cx.emit(AppEvent::ProjectsChanged);
                cx.notify();
            }
        });
    }

    /// Refetch `/settings`.
    pub fn reload_settings(&mut self, cx: &mut Context<Self>) {
        api::fetch::<Settings, _, _>(cx, "/settings".into(), |s, res, cx| match res {
            Ok(v) => s.set_settings(v, cx),
            Err(e) => {
                s.settings_error = Some(e.message);
                cx.emit(AppEvent::SettingsChanged);
                cx.notify();
            }
        });
    }

    /// Store new settings (after a load or a save) and tell subscribers.
    pub fn set_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        self.settings_error = None;
        self.settings = Some(settings);
        cx.emit(AppEvent::SettingsChanged);
        cx.notify();
    }

    /// The appearance in the current settings, or the default before they load.
    pub fn appearance(&self) -> Appearance {
        self.settings
            .as_ref()
            .map(Appearance::from)
            .unwrap_or_default()
    }

    /// Go to `path`: closes the drawer and emits [`AppEvent::PathChanged`] if it changed.
    pub fn set_path(&mut self, path: String, cx: &mut Context<Self>) {
        self.nav_open = false;
        if self.path != path {
            self.path = path;
            cx.emit(AppEvent::PathChanged);
        }
        cx.notify();
    }

    /// Runs waiting for the user.
    pub fn waiting_count(&self) -> usize {
        self.runs
            .iter()
            .filter(|r| r.status == crate::types::RunStatus::AwaitingApproval)
            .count()
    }

    /// Fold a live message into the state. Runs are upserted first so subscribers see them.
    pub fn apply_msg(&mut self, msg: &Msg) {
        match msg {
            Msg::Run(run) => upsert(&mut self.runs, run.clone()),
            Msg::Log { event, .. } if event.kind == LogKind::Tool => {
                if let Some(id) = &event.invocation_id {
                    self.last_actions.insert(id.clone(), event.text.clone());
                }
            }
            Msg::Log { .. } | Msg::Chat { .. } => {}
        }
    }

    fn on_feed(&mut self, feed: Feed, cx: &mut Context<Self>) {
        match feed {
            Feed::Connected(c) => {
                if self.connected != c {
                    self.connected = c;
                    cx.emit(AppEvent::ConnectedChanged);
                    cx.notify();
                }
            }
            Feed::Msg(m) => {
                self.apply_msg(&m);
                cx.emit(AppEvent::Msg(m));
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::types::LogEvent;

    fn run(id: &str, status: &str) -> Run {
        serde_json::from_value(json!({
            "id": id, "projectId": "p", "prompt": "x", "status": status, "createdAt": "a", "updatedAt": "b",
            "baseBranch": "main", "baseCommit": "c", "branch": "b", "worktree": "w", "artifactsDir": "d"
        }))
        .expect("run")
    }

    fn log(kind: &str, inv: Option<&str>, text: &str) -> LogEvent {
        serde_json::from_value(
            json!({ "ts": "t", "kind": kind, "text": text, "invocationId": inv }),
        )
        .expect("log")
    }

    #[test]
    fn live_runs_are_upserted_newest_first() {
        let mut s = AppState::default();
        s.apply_msg(&Msg::Run(run("a", "running")));
        s.apply_msg(&Msg::Run(run("b", "queued")));
        s.apply_msg(&Msg::Run(run("a", "awaiting_approval")));
        assert_eq!(
            s.runs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert_eq!(s.waiting_count(), 1);
    }

    #[test]
    fn tool_logs_set_the_last_action() {
        let mut s = AppState::default();
        let msg = |e| Msg::Log {
            run_id: "r".into(),
            event: e,
        };
        s.apply_msg(&msg(log("tool", Some("i1"), "Edit: a.rs")));
        s.apply_msg(&msg(log("text", Some("i1"), "thinking")));
        s.apply_msg(&msg(log("tool", None, "Read: b")));
        s.apply_msg(&msg(log("tool", Some("i1"), "Edit: b.rs")));
        assert_eq!(s.last_actions.len(), 1);
        assert_eq!(s.last_actions["i1"], "Edit: b.rs");
    }

    #[test]
    fn appearance_comes_from_settings() {
        let mut s = AppState::default();
        assert_eq!(s.appearance(), Appearance::default());
        s.settings = Some(Settings {
            accent: crate::appearance::Accent::Rose,
            ..Settings::default()
        });
        assert_eq!(s.appearance().accent, crate::appearance::Accent::Rose);
    }
}
