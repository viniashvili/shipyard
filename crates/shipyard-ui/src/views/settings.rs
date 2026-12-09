//! Settings page (`Settings.tsx` + `settings.css`): General, Workspace and Connections. The shell has a
//! fixed geometry from [`crate::settings_layout`]; sections save on change with a Saving/Saved status.

use std::collections::BTreeMap;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, Render, SharedString, Subscription,
    Window, div, px,
};
use serde_json::{Map, Value, json};

use crate::api::{ApiError, call, fetch};
use crate::appearance::{ACCENTS, Appearance, apply_appearance};
use crate::components::badge::{Badge, Tone};
use crate::components::icons::{IconName, icon};
use crate::components::tabs::{RadioSeg, Swatches};
use crate::models::{CHAT_MODELS, MODELS, model_label, settings_chat_model};
use crate::route::navigate;
use crate::settings_layout::{SettingsLayout, settings_layout};
use crate::state::{AppEvent, AppState};
use crate::theme::Theme;
use crate::types::{
    Accent, AuthMethod, ClaudeTest, Connections, Density, FontSize, GithubSource, LandingPage,
    Library, Settings, ThemeMode,
};

use super::dialogs::{
    BtnKind, NoteTone, Select, SelectEvent, SelectOption, btn, btn_text, hint, note, say_err,
    switch, value_cb,
};

/// A settings group (a nav tab).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Appearance and behaviour.
    General,
    /// Runs and models.
    Workspace,
    /// Claude and GitHub status.
    Connections,
}

/// Groups in nav order with label and tooltip hint.
pub const GROUPS: [(Group, &str, &str, &str); 3] = [
    (
        Group::General,
        "general",
        "General",
        "Appearance and how the app behaves",
    ),
    (
        Group::Workspace,
        "workspace",
        "Workspace",
        "Agents, runs and models",
    ),
    (
        Group::Connections,
        "connections",
        "Connections",
        "Claude and GitHub status",
    ),
];

/// `/settings/<group>`; anything else opens General.
pub fn group_from(param: Option<&str>) -> Group {
    GROUPS
        .iter()
        .find(|(_, id, _, _)| Some(*id) == param)
        .map_or(Group::General, |(g, _, _, _)| *g)
}

/// Where a section is in its save cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SaveState {
    /// Nothing to show.
    #[default]
    Idle,
    /// Request in flight.
    Saving,
    /// Saved a moment ago.
    Saved,
    /// Failed; see the error.
    Error,
}

/// Saving… to Saved to idle, or error with Retry. The latest request wins the status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveTracker {
    seq: u64,
    /// Current state.
    pub state: SaveState,
    /// Message of the last failure.
    pub error: Option<String>,
}

impl SaveTracker {
    /// A request starts; returns its number.
    pub fn begin(&mut self) -> u64 {
        self.seq += 1;
        self.state = SaveState::Saving;
        self.error = None;
        self.seq
    }

    /// Request `n` succeeded. True if it was the latest.
    pub fn ok(&mut self, n: u64) -> bool {
        let latest = n == self.seq;
        if latest {
            self.state = SaveState::Saved;
        }
        latest
    }

    /// Request `n` failed. True if it was the latest.
    pub fn fail(&mut self, n: u64, message: &str) -> bool {
        let latest = n == self.seq;
        if latest {
            self.state = SaveState::Error;
            self.error = Some(if message.is_empty() {
                "Unknown error".into()
            } else {
                message.to_string()
            });
        }
        latest
    }

    /// The "Saved" label times out after request `n`.
    pub fn expire(&mut self, n: u64) {
        if n == self.seq && self.state == SaveState::Saved {
            self.state = SaveState::Idle;
        }
    }
}

/// Settings with the not yet confirmed `pending` fields laid over them.
pub fn merged(settings: &Settings, pending: &Map<String, Value>) -> Settings {
    if pending.is_empty() {
        return settings.clone();
    }
    let mut v = serde_json::to_value(settings).unwrap_or(Value::Null);
    if let Some(obj) = v.as_object_mut() {
        for (k, val) in pending {
            obj.insert(k.clone(), val.clone());
        }
    }
    serde_json::from_value(v).unwrap_or_else(|_| settings.clone())
}

/// Options of a model select: cheap Haiku first, the listed models, and the current value if unknown.
pub(crate) fn model_choices(cur: &str) -> Vec<SelectOption> {
    let known = cur.is_empty()
        || MODELS.iter().any(|m| m.id == cur)
        || ["opus", "sonnet", "haiku"].contains(&cur);
    std::iter::once(SelectOption::new("haiku", "Haiku (cheap)"))
        .chain(MODELS.iter().map(|m| SelectOption::new(m.id, m.label)))
        .chain((!known).then(|| SelectOption::new(cur, model_label(cur))))
        .collect()
}

/// Options of the chat model select.
pub(crate) fn chat_choices() -> Vec<SelectOption> {
    std::iter::once(SelectOption::new("", "Default (follows fallback model)"))
        .chain(CHAT_MODELS.iter().map(|m| {
            let label = if *m == "haiku" {
                "Haiku (cheap)".to_string()
            } else {
                m[..1].to_uppercase() + &m[1..]
            };
            SelectOption::new(*m, label)
        }))
        .collect()
}

/// The models map after setting (or, with an empty value, clearing) one agent's model.
pub fn with_model(models: &Models, agent: &str, value: &str) -> Models {
    let mut next = models.clone();
    if value.is_empty() {
        next.remove(agent);
    } else {
        next.insert(agent.to_string(), value.to_string());
    }
    next
}

/// The models map with every listed agent set to Haiku.
pub fn all_cheap(models: &Models, agents: &[String]) -> Models {
    let mut next = models.clone();
    for a in agents {
        next.insert(a.clone(), "haiku".to_string());
    }
    next
}

/// Agent name to model, as the settings save it.
pub type Models = BTreeMap<String, String>;

/// The models map of `s`.
pub fn models_of(s: &Settings) -> Models {
    s.models
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn landing_id(l: LandingPage) -> &'static str {
    match l {
        LandingPage::Runs => "runs",
        LandingPage::Chat => "chat",
        LandingPage::Last => "last",
    }
}

fn landing_from(id: &str) -> LandingPage {
    match id {
        "chat" => LandingPage::Chat,
        "last" => LandingPage::Last,
        _ => LandingPage::Runs,
    }
}

const LANDING: [(&str, &str); 3] = [
    ("runs", "Runs"),
    ("chat", "Chat"),
    ("last", "Last visited page"),
];

fn auth_label(a: AuthMethod) -> &'static str {
    match a {
        AuthMethod::CliLogin => "Claude subscription (CLI sign-in)",
        AuthMethod::None => "None",
    }
}

/// Text of the Test connection result.
pub fn test_result_text(r: &ClaudeTest) -> (bool, String) {
    if r.ok {
        (
            true,
            format!(
                "{} ({:.1} s, Claude subscription)",
                r.message,
                r.duration_ms as f64 / 1000.0
            ),
        )
    } else {
        (false, r.message.clone())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sec {
    Runs = 0,
    Models = 1,
    Behaviour = 2,
    Appearance = 3,
}

struct Conn {
    data: Option<Result<Connections, ApiError>>,
    loading: bool,
    testing: bool,
    result: Option<(bool, String)>,
}

/// The Settings page.
pub struct SettingsView {
    /// Open group id (`general`, `workspace`, `connections`).
    pub group: Option<String>,
    state: Entity<AppState>,
    trackers: [SaveTracker; 4],
    inflight: [bool; 4],
    queued: [Option<Map<String, Value>>; 4],
    last: [Option<Map<String, Value>>; 4],
    pending: Map<String, Value>,
    lib: Option<Result<Library, ApiError>>,
    conn: Conn,
    load_busy: bool,
    load_error: Option<String>,
    max_sel: Entity<Select>,
    chat_sel: Entity<Select>,
    fallback_sel: Entity<Select>,
    landing_sel: Entity<Select>,
    agent_sels: Vec<(String, Entity<Select>)>,
    _subs: Vec<Subscription>,
    agent_subs: Vec<Subscription>,
}

impl SettingsView {
    /// Build the page; loads the library (model rows) and the connections.
    pub fn new(group: Option<String>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::global(cx);
        let cur = state
            .read(cx)
            .settings
            .clone()
            .unwrap_or_else(default_settings);
        let max_sel = cx.new(|_| {
            Select::new(
                "max-runs",
                (1..=16)
                    .map(|n| SelectOption::new(n.to_string(), n.to_string()))
                    .collect(),
                &cur.max_parallel_runs.to_string(),
            )
            .width(260.0)
        });
        let chat_sel = cx.new(|_| {
            Select::new(
                "chat-model",
                chat_choices(),
                cur.chat_model.as_deref().unwrap_or(""),
            )
            .width(220.0)
        });
        let fb = cur.default_model.clone().unwrap_or_default();
        let fallback_sel = cx.new(|_| {
            let mut o = vec![SelectOption::new("", "Sonnet (built-in)")];
            o.extend(model_choices(&fb));
            Select::new("fallback-model", o, &fb).width(220.0)
        });
        let landing_sel = cx.new(|_| {
            Select::new(
                "landing",
                LANDING
                    .iter()
                    .map(|(v, l)| SelectOption::new(*v, *l))
                    .collect(),
                landing_id(cur.landing_page),
            )
            .width(260.0)
        });
        let mut subs = Vec::new();
        subs.push(cx.subscribe(&max_sel, |this, _, ev: &SelectEvent, cx| {
            let SelectEvent::Change(v) = ev;
            if let Ok(n) = v.parse::<u32>() {
                this.save(Sec::Runs, patch([("maxParallelRuns", json!(n))]), cx);
            }
        }));
        subs.push(cx.subscribe(&chat_sel, |this, _, ev: &SelectEvent, cx| {
            let SelectEvent::Change(v) = ev;
            let val = if v.is_empty() { Value::Null } else { json!(v) };
            this.save(Sec::Models, patch([("chatModel", val)]), cx);
        }));
        subs.push(
            cx.subscribe(&fallback_sel, |this, _, ev: &SelectEvent, cx| {
                let SelectEvent::Change(v) = ev;
                let val = if v.is_empty() { Value::Null } else { json!(v) };
                this.save(Sec::Models, patch([("defaultModel", val)]), cx);
            }),
        );
        subs.push(cx.subscribe(&landing_sel, |this, _, ev: &SelectEvent, cx| {
            let SelectEvent::Change(v) = ev;
            this.save(
                Sec::Behaviour,
                patch([("landingPage", json!(landing_id(landing_from(v))))]),
                cx,
            );
        }));
        subs.push(cx.observe(&state, |this, _, cx| {
            this.sync_selects(cx);
            cx.notify();
        }));
        subs.push(cx.subscribe(&state, |this, _, ev: &AppEvent, cx| {
            if matches!(ev, AppEvent::SettingsChanged) {
                this.load_error = None;
                this.sync_selects(cx);
            }
        }));
        let mut v = SettingsView {
            group,
            state,
            trackers: Default::default(),
            inflight: [false; 4],
            queued: Default::default(),
            last: Default::default(),
            pending: Map::new(),
            lib: None,
            conn: Conn {
                data: None,
                loading: false,
                testing: false,
                result: None,
            },
            load_busy: false,
            load_error: None,
            max_sel,
            chat_sel,
            fallback_sel,
            landing_sel,
            agent_sels: Vec::new(),
            _subs: subs,
            agent_subs: Vec::new(),
        };
        v.load_library(cx);
        v.load_connections(cx);
        v
    }

    fn settings(&self, cx: &App) -> Option<Settings> {
        self.state
            .read(cx)
            .settings
            .as_ref()
            .map(|s| merged(s, &self.pending))
    }

    fn load_library(&mut self, cx: &mut Context<Self>) {
        fetch::<Library, _, _>(cx, "/library".into(), |this, res, cx| {
            this.lib = Some(res);
            this.rebuild_agent_selects(cx);
            cx.notify();
        });
    }

    fn rebuild_agent_selects(&mut self, cx: &mut Context<Self>) {
        self.agent_subs.clear();
        self.agent_sels.clear();
        let Some(Ok(lib)) = &self.lib else {
            return;
        };
        let models = self.settings(cx).map(|s| s.models).unwrap_or_default();
        let names: Vec<String> = lib.agents.iter().map(|a| a.name.clone()).collect();
        for name in names {
            let cur = models.get(&name).cloned().unwrap_or_default();
            let sel = cx.new(|_| {
                let mut o = vec![SelectOption::new("", "Agent default")];
                o.extend(model_choices(&cur));
                Select::new(SharedString::from(format!("m-{name}")), o, &cur).width(220.0)
            });
            let agent = name.clone();
            self.agent_subs
                .push(cx.subscribe(&sel, move |this, _, ev: &SelectEvent, cx| {
                    let SelectEvent::Change(v) = ev;
                    this.set_model(&agent, v, cx);
                }));
            self.agent_sels.push((name, sel));
        }
    }

    fn sync_selects(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.settings(cx) else {
            return;
        };
        let fb = s.default_model.clone().unwrap_or_default();
        self.max_sel.update(cx, |x, cx| {
            x.set_value(&s.max_parallel_runs.to_string(), cx)
        });
        self.chat_sel.update(cx, |x, cx| {
            x.set_value(s.chat_model.as_deref().unwrap_or(""), cx)
        });
        self.fallback_sel.update(cx, |x, cx| {
            let mut o = vec![SelectOption::new("", "Sonnet (built-in)")];
            o.extend(model_choices(&fb));
            x.set_options(o, cx);
            x.set_value(&fb, cx);
        });
        self.landing_sel
            .update(cx, |x, cx| x.set_value(landing_id(s.landing_page), cx));
        for (name, sel) in &self.agent_sels {
            let cur = s.models.get(name).cloned().unwrap_or_default();
            sel.update(cx, |x, cx| x.set_value(&cur, cx));
        }
    }

    fn load_connections(&mut self, cx: &mut Context<Self>) {
        self.conn.loading = true;
        self.conn.result = None;
        fetch::<Connections, _, _>(cx, "/connections".into(), |this, res, cx| {
            this.conn.loading = false;
            this.conn.data = Some(res);
            cx.notify();
        });
        cx.notify();
    }

    fn run_test(&mut self, cx: &mut Context<Self>) {
        self.conn.testing = true;
        self.conn.result = None;
        call::<ClaudeTest, _, _>(
            cx,
            "POST",
            "/connections/claude/test".into(),
            None,
            |this, res, cx| {
                this.conn.testing = false;
                this.conn.result = Some(match res {
                    Ok(r) => test_result_text(&r),
                    Err(e) => (false, format!("Couldn't run the test: {}", e.message)),
                });
                cx.notify();
            },
        );
        cx.notify();
    }

    fn retry_load(&mut self, cx: &mut Context<Self>) {
        self.load_busy = true;
        self.load_error = None;
        fetch::<Settings, _, _>(cx, "/settings".into(), |this, res, cx| {
            this.load_busy = false;
            match res {
                Ok(s) => this.state.update(cx, |st, cx| st.set_settings(s, cx)),
                Err(e) => this.load_error = Some(e.message),
            }
            cx.notify();
        });
        cx.notify();
    }

    fn set_model(&mut self, agent: &str, value: &str, cx: &mut Context<Self>) {
        let Some(s) = self.settings(cx) else {
            return;
        };
        let next = with_model(&models_of(&s), agent, value);
        self.save(Sec::Models, patch([("models", json!(next))]), cx);
    }

    fn use_cheap(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.settings(cx) else {
            return;
        };
        let Some(Ok(lib)) = &self.lib else {
            return;
        };
        let names: Vec<String> = lib.agents.iter().map(|a| a.name.clone()).collect();
        let next = all_cheap(&models_of(&s), &names);
        self.save(Sec::Models, patch([("models", json!(next))]), cx);
        for (name, sel) in &self.agent_sels {
            let _ = name;
            sel.update(cx, |x, cx| x.set_value("haiku", cx));
        }
    }

    fn change_appearance(&mut self, p: Map<String, Value>, cx: &mut Context<Self>) {
        self.save(Sec::Appearance, p, cx);
        if let Some(s) = self.settings(cx) {
            apply_appearance(&Appearance::from(&s), cx);
        }
    }

    /// Save `patch` for `sec`. One request per section at a time; changes made meanwhile are sent next.
    fn save(&mut self, sec: Sec, patch: Map<String, Value>, cx: &mut Context<Self>) {
        for (k, v) in &patch {
            self.pending.insert(k.clone(), v.clone());
        }
        let i = sec as usize;
        if self.inflight[i] {
            self.queued[i].get_or_insert_with(Map::new).extend(patch);
            cx.notify();
            return;
        }
        self.send(sec, patch, cx);
    }

    fn send(&mut self, sec: Sec, patch: Map<String, Value>, cx: &mut Context<Self>) {
        let i = sec as usize;
        let n = self.trackers[i].begin();
        self.inflight[i] = true;
        self.last[i] = Some(patch.clone());
        let keys: Vec<String> = patch.keys().cloned().collect();
        call::<Settings, _, _>(
            cx,
            "PUT",
            "/settings".into(),
            Some(Value::Object(patch)),
            move |this, res, cx| {
                this.inflight[i] = false;
                let next = this.queued[i].take();
                match res {
                    Ok(s) => {
                        this.state.update(cx, |st, cx| st.set_settings(s, cx));
                        if next.is_none() {
                            for k in &keys {
                                this.pending.remove(k);
                            }
                        }
                        if this.trackers[i].ok(n) {
                            this.expire_later(i, n, cx);
                        }
                    }
                    Err(e) => {
                        for k in &keys {
                            this.pending.remove(k);
                        }
                        this.trackers[i].fail(n, &e.message);
                        this.sync_selects(cx);
                        if sec == Sec::Appearance {
                            if let Some(s) = this.settings(cx) {
                                apply_appearance(&Appearance::from(&s), cx);
                            }
                            say_err(cx, "Couldn't save appearance");
                        }
                    }
                }
                if let Some(next) = next {
                    this.send(sec, next, cx);
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn expire_later(&mut self, i: usize, n: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2500))
                .await;
            this.update(cx, |v, cx| {
                v.trackers[i].expire(n);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn retry(&mut self, sec: Sec, cx: &mut Context<Self>) {
        if let Some(p) = self.last[sec as usize].clone() {
            self.save(sec, p, cx);
        }
    }
}

fn patch<const N: usize>(pairs: [(&str, Value); N]) -> Map<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn default_settings() -> Settings {
    serde_json::from_value(json!({})).unwrap_or_else(|_| Settings::default())
}

impl SettingsView {
    fn save_status(&self, sec: Sec, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let tr = &self.trackers[sec as usize];
        let base = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_h(px(20.0))
            .text_size(px(12.5));
        match tr.state {
            SaveState::Idle => base.text_color(t.text_faint).into_any_element(),
            SaveState::Saving => base
                .text_color(t.text_faint)
                .child(icon(IconName::Loader, 13.0))
                .child("Saving…")
                .into_any_element(),
            SaveState::Saved => base
                .text_color(t.ok_fg)
                .child(icon(IconName::Check, 13.0))
                .child("Saved")
                .into_any_element(),
            SaveState::Error => base
                .text_color(t.err_fg)
                .child(format!(
                    "Couldn't save: {}",
                    tr.error.clone().unwrap_or_default()
                ))
                .child(btn_text(
                    SharedString::from(format!("retry-{}", sec as usize)),
                    "Retry",
                    BtnKind::Plain,
                    true,
                    true,
                    t,
                    cx.listener(move |this, _, _, cx| this.retry(sec, cx)),
                ))
                .into_any_element(),
        }
    }

    fn section(
        &self,
        t: &Theme,
        title: &str,
        status: AnyElement,
        pad: f32,
        gap: f32,
        body: Vec<AnyElement>,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(gap))
            .p(px(pad))
            .rounded(t.radius)
            .border_1()
            .border_color(t.border)
            .bg(t.surface)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .font_weight(FontWeight(600.0))
                            .text_color(t.text_faint)
                            .child(title.to_uppercase()),
                    )
                    .child(status),
            )
            .children(body)
    }

    fn row(&self, t: &Theme, label: &str, control: impl IntoElement) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(20.0))
            .child(
                div()
                    .w(px(140.0))
                    .flex_none()
                    .text_size(px(13.0))
                    .text_color(t.text_dim)
                    .child(label.to_string()),
            )
            .child(div().flex_1().child(control))
            .into_any_element()
    }

    fn model_row(&self, t: &Theme, label: &str, sel: &Entity<Select>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(t.text_dim)
                    .child(label.to_string()),
            )
            .child(sel.clone())
            .into_any_element()
    }

    fn switch_row(
        &self,
        t: &Theme,
        id: &'static str,
        on: bool,
        label: &str,
        f: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(switch(id, on, t).on_click(cx.listener(move |this, _, _, cx| f(this, !on, cx))))
            .child(label.to_string())
            .into_any_element()
    }

    fn runs_section(
        &self,
        t: &Theme,
        s: &Settings,
        pad: f32,
        gap: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = s;
        let status = self.save_status(Sec::Runs, t, cx);
        self.section(
            t,
            "Runs",
            status,
            pad,
            gap,
            vec![self.row(t, "Runs working at once", self.max_sel.clone())],
        )
        .into_any_element()
    }

    fn models_section(
        &self,
        t: &Theme,
        s: &Settings,
        pad: f32,
        gap: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = self.save_status(Sec::Models, t, cx);
        let chat_val = s.chat_model.clone().unwrap_or_default();
        let chat_for_hint = Settings {
            chat_model: (!chat_val.is_empty()).then(|| chat_val.clone()),
            ..s.clone()
        };
        let agents: Vec<String> = match &self.lib {
            Some(Ok(l)) => l.agents.iter().map(|a| a.name.clone()).collect(),
            _ => Vec::new(),
        };
        let all_cheap_now = !agents.is_empty()
            && agents
                .iter()
                .all(|a| s.models.get(a).is_some_and(|m| m == "haiku"));
        let mut body: Vec<AnyElement> = vec![
            self.model_row(t, "Chat model", &self.chat_sel),
            hint(
                t,
                format!(
                    "Chat will use {}.",
                    model_label(&settings_chat_model(&chat_for_hint))
                ),
            )
            .into_any_element(),
            self.model_row(t, "Fallback model", &self.fallback_sel),
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.0))
                        .font_weight(FontWeight(600.0))
                        .child("Model per role"),
                )
                .child(
                    btn(
                        "cheap",
                        BtnKind::Plain,
                        true,
                        !agents.is_empty() && !all_cheap_now,
                        t,
                    )
                    .when(!agents.is_empty() && !all_cheap_now, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.use_cheap(cx)))
                    })
                    .child(icon(IconName::Zap, 13.0))
                    .child("Use cheap models"),
                )
                .into_any_element(),
        ];
        if matches!(&self.lib, Some(Ok(_))) && agents.is_empty() {
            body.push(hint(t, "No agents available.").into_any_element());
        }
        for (name, sel) in &self.agent_sels {
            body.push(self.model_row(t, name, sel));
        }
        self.section(t, "Models", status, pad, gap, body)
            .into_any_element()
    }

    fn behaviour_section(
        &self,
        t: &Theme,
        s: &Settings,
        pad: f32,
        gap: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = self.save_status(Sec::Behaviour, t, cx);
        let confirm = self.switch_row(
            t,
            "confirm-destructive",
            s.confirm_destructive,
            "Confirm before deleting or stopping a run",
            |this, on, cx| {
                this.save(
                    Sec::Behaviour,
                    patch([("confirmDestructive", json!(on))]),
                    cx,
                )
            },
            cx,
        );
        self.section(
            t,
            "Behaviour",
            status,
            pad,
            gap,
            vec![self.row(t, "Open on", self.landing_sel.clone()), confirm],
        )
        .into_any_element()
    }

    fn appearance_section(
        &self,
        t: &Theme,
        s: &Settings,
        pad: f32,
        gap: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = self.save_status(Sec::Appearance, t, cx);
        let theme_seg = RadioSeg::new(
            vec![
                (ThemeMode::Light, SharedString::from("Light")),
                (ThemeMode::Dark, SharedString::from("Dark")),
                (ThemeMode::System, SharedString::from("System")),
            ],
            s.theme,
            value_cb(cx, |this: &mut Self, v: ThemeMode, _, cx| {
                this.change_appearance(patch([("theme", json!(v))]), cx)
            }),
        );
        let swatches = Swatches::new(
            ACCENTS
                .iter()
                .map(|a| {
                    let name = format!("{a:?}");
                    (*a, SharedString::from(name), t.swatch(*a))
                })
                .collect(),
            s.accent,
            value_cb(cx, |this: &mut Self, v: Accent, _, cx| {
                this.change_appearance(patch([("accent", json!(v))]), cx)
            }),
        );
        let density = RadioSeg::new(
            vec![
                (Density::Comfortable, SharedString::from("Comfortable")),
                (Density::Compact, SharedString::from("Compact")),
            ],
            s.density,
            value_cb(cx, |this: &mut Self, v: Density, _, cx| {
                this.change_appearance(patch([("density", json!(v))]), cx)
            }),
        );
        let font = RadioSeg::new(
            vec![
                (FontSize::Small, SharedString::from("Small")),
                (FontSize::Medium, SharedString::from("Medium")),
                (FontSize::Large, SharedString::from("Large")),
            ],
            s.font_size,
            value_cb(cx, |this: &mut Self, v: FontSize, _, cx| {
                this.change_appearance(patch([("fontSize", json!(v))]), cx)
            }),
        );
        let motion = self.switch_row(
            t,
            "reduced-motion",
            s.reduced_motion,
            "Reduce motion",
            |this, on, cx| this.change_appearance(patch([("reducedMotion", json!(on))]), cx),
            cx,
        );
        self.section(
            t,
            "Appearance",
            status,
            pad,
            gap,
            vec![
                self.row(t, "Theme", div().flex().child(theme_seg)),
                self.row(t, "Accent", swatches),
                self.row(t, "Density", div().flex().child(density)),
                self.row(t, "Font size", div().flex().child(font)),
                motion,
            ],
        )
        .into_any_element()
    }

    fn connections_section(
        &self,
        t: &Theme,
        pad: f32,
        gap: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loading = self.conn.loading;
        let refresh = btn("refresh", BtnKind::Ghost, true, !loading, t)
            .when(!loading, |b| {
                b.on_click(cx.listener(|this, _, _, cx| this.load_connections(cx)))
            })
            .child(icon(IconName::RefreshCw, 14.0))
            .into_any_element();
        let mut body: Vec<AnyElement> = Vec::new();
        match &self.conn.data {
            Some(Err(e)) => body.push(
                note(
                    t,
                    NoteTone::Bad,
                    format!("Couldn't check connections: {}", e.message),
                )
                .child(btn_text(
                    "conn-retry",
                    "Retry",
                    BtnKind::Plain,
                    true,
                    true,
                    t,
                    cx.listener(|this, _, _, cx| this.load_connections(cx)),
                ))
                .into_any_element(),
            ),
            None => body.push(skeletons(t, 2)),
            Some(Ok(c)) => {
                let cl = &c.claude;
                let badge = if !cl.installed {
                    Badge::new("Not installed", Tone::Bad)
                } else if cl.authenticated {
                    Badge::new("Connected", Tone::Ok)
                } else {
                    Badge::new("Not signed in", Tone::Warn)
                };
                let test_enabled = !self.conn.testing && cl.installed;
                let claude = conn_card(t)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight(600.0))
                                    .child("Claude"),
                            )
                            .child(badge),
                    )
                    .child(
                        div()
                            .grid()
                            .grid_cols(2)
                            .gap_x(px(12.0))
                            .gap_y(px(4.0))
                            .text_size(px(13.0))
                            .child(div().text_color(t.text_faint).child("Auth method"))
                            .child(auth_label(cl.auth_method))
                            .child(div().text_color(t.text_faint).child("Version"))
                            .child(cl.version.clone().unwrap_or_else(|| "—".to_string())),
                    )
                    .children(
                        (!cl.installed)
                            .then(|| hint(t, "Install the Claude CLI, then reopen Shipyard.")),
                    )
                    .children((cl.installed && !cl.authenticated).then(|| {
                        hint(
                            t,
                            "Run `claude auth login` in a terminal to sign in, then press Refresh.",
                        )
                    }))
                    .children(cl.warning.clone().map(|w| note(t, NoteTone::Warn, w)))
                    .child(
                        div().flex().child(
                            btn("test-claude", BtnKind::Plain, true, test_enabled, t)
                                .when(test_enabled, |b| {
                                    b.on_click(cx.listener(|this, _, _, cx| this.run_test(cx)))
                                })
                                .when(self.conn.testing, |b| b.child(icon(IconName::Loader, 13.0)))
                                .child(if self.conn.testing {
                                    "Testing…"
                                } else {
                                    "Test connection"
                                }),
                        ),
                    )
                    .children(self.conn.result.clone().map(|(ok, text)| {
                        note(t, if ok { NoteTone::Info } else { NoteTone::Bad }, text)
                    }));
                let g = &c.github;
                let gbadge = match g.source {
                    GithubSource::Gh => Badge::new("Connected via gh", Tone::Ok),
                    GithubSource::Token => Badge::new("Connected via token", Tone::Ok),
                    GithubSource::None => Badge::new("Not connected", Tone::Muted),
                };
                let github = conn_card(t)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight(600.0))
                                    .child("GitHub"),
                            )
                            .child(gbadge),
                    )
                    .children(
                        g.account
                            .clone()
                            .map(|a| hint(t, format!("Signed in as {a}"))),
                    )
                    .children(
                        (!g.gh_installed && g.source == GithubSource::None)
                            .then(|| hint(t, "GitHub CLI (gh) not found.")),
                    );
                body.push(claude.into_any_element());
                body.push(github.into_any_element());
            }
        }
        self.section(
            t,
            "Claude and GitHub",
            refresh,
            pad,
            gap,
            vec![
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .min_h(px(420.0))
                    .children(body)
                    .into_any_element(),
            ],
        )
        .into_any_element()
    }
}

fn conn_card(t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .px(px(14.0))
        .py(px(12.0))
        .rounded(t.radius)
        .border_1()
        .border_color(t.border2)
}

fn skeletons(t: &Theme, n: usize) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children((0..n).map(|_| div().h(px(14.0)).rounded(px(4.0)).bg(t.tint)))
        .into_any_element()
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let width: f32 = window.viewport_size().width.into();
        let layout = settings_layout(width);
        let group = group_from(self.group.as_deref());
        let (_, section_pad) = match layout {
            SettingsLayout::Wide {
                section_gap,
                section_pad,
                ..
            }
            | SettingsLayout::Narrow {
                section_gap,
                section_pad,
                ..
            } => (section_gap, section_pad),
        };

        let body: Vec<AnyElement> = match self.settings(cx) {
            None => {
                if let Some(e) = self
                    .load_error
                    .clone()
                    .or_else(|| self.state.read(cx).settings_error.clone())
                {
                    vec![
                        note(&t, NoteTone::Bad, format!("Couldn't load settings: {e}"))
                            .child(btn_text(
                                "load-retry",
                                "Retry",
                                BtnKind::Plain,
                                true,
                                true,
                                &t,
                                cx.listener(|this, _, _, cx| this.retry_load(cx)),
                            ))
                            .into_any_element(),
                    ]
                } else {
                    vec![
                        note(&t, NoteTone::Info, "Settings aren't loaded yet.")
                            .child(btn_text(
                                "load-retry",
                                "Retry",
                                BtnKind::Plain,
                                true,
                                !self.load_busy,
                                &t,
                                cx.listener(|this, _, _, cx| this.retry_load(cx)),
                            ))
                            .into_any_element(),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(16.0))
                            .children((0..3).map(|_| {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .p(px(16.0))
                                    .rounded(t.radius)
                                    .border_1()
                                    .border_color(t.border)
                                    .bg(t.surface)
                                    .child(
                                        div().w(px(120.0)).h(px(18.0)).rounded(px(4.0)).bg(t.tint),
                                    )
                                    .child(skeletons(&t, 3))
                            }))
                            .into_any_element(),
                    ]
                }
            }
            Some(s) => match group {
                Group::General => vec![
                    self.appearance_section(&t, &s, section_pad, 24.0, cx),
                    self.behaviour_section(&t, &s, section_pad, 24.0, cx),
                ],
                Group::Workspace => vec![
                    self.runs_section(&t, &s, section_pad, 24.0, cx),
                    self.models_section(&t, &s, section_pad, 24.0, cx),
                ],
                Group::Connections => vec![self.connections_section(&t, section_pad, 24.0, cx)],
            },
        };

        let tabs: Vec<AnyElement> = GROUPS
            .iter()
            .map(|(g, id, label, _hint)| {
                let active = *g == group;
                let path = format!("/settings/{id}");
                let t2 = t.clone();
                div()
                    .id(*id)
                    .flex_none()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(t.radius)
                    .whitespace_nowrap()
                    .text_size(t.font_size)
                    .cursor_pointer()
                    .text_color(if active { t.text } else { t.text_dim })
                    .when(active, |d| {
                        d.bg(t.accent_soft).border_l_2().border_color(t.accent)
                    })
                    .when(!active, |d| {
                        d.hover(move |s| s.bg(t2.tint_sm).text_color(t2.text))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.group = path.rsplit('/').next().map(str::to_string);
                        navigate(&path, cx);
                        cx.notify();
                    }))
                    .child(label.to_string())
                    .into_any_element()
            })
            .collect();

        let page = match layout {
            SettingsLayout::Wide {
                nav_w,
                body_w,
                gap,
                pad_top,
                pad_x,
                nav_pad_right,
                body_pad,
                section_gap,
                ..
            } => div()
                .size_full()
                .flex()
                .flex_row()
                .justify_center()
                .gap(px(gap))
                .pt(px(pad_top))
                .px(px(pad_x))
                .child(
                    div()
                        .w(px(nav_w))
                        .h_full()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .pr(px(nav_pad_right))
                        .pb(px(24.0))
                        .border_r_1()
                        .border_color(t.border2)
                        .children(tabs),
                )
                .child(
                    div()
                        .id("settings-body")
                        .w(px(body_w))
                        .h_full()
                        .flex_none()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(section_gap))
                        .pr(px(body_pad.0))
                        .pb(px(body_pad.1))
                        .children(body),
                ),
            SettingsLayout::Narrow {
                nav_h,
                pad_top,
                pad_x,
                row_gap,
                section_gap,
                ..
            } => div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(row_gap))
                .pt(px(pad_top))
                .px(px(pad_x))
                .child(
                    div()
                        .h(px(nav_h))
                        .flex_none()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .pb(px(8.0))
                        .border_b_1()
                        .border_color(t.border2)
                        .children(tabs),
                )
                .child(
                    div()
                        .id("settings-body")
                        .flex_1()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(section_gap))
                        .pb(px(40.0))
                        .children(body),
                ),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                crate::app::Topbar::new("Settings")
                    .icon(icon(IconName::Settings, 17.0).text_color(t.text_faint)),
            )
            .child(div().flex_1().min_h_0().child(page))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_groups_open_general() {
        assert_eq!(group_from(Some("workspace")), Group::Workspace);
        assert_eq!(group_from(Some("connections")), Group::Connections);
        assert_eq!(group_from(Some("nope")), Group::General);
        assert_eq!(group_from(None), Group::General);
    }

    #[test]
    fn the_latest_request_wins_the_status() {
        let mut t = SaveTracker::default();
        let a = t.begin();
        let b = t.begin();
        assert!(!t.ok(a), "an older reply does not change the status");
        assert_eq!(t.state, SaveState::Saving);
        assert!(t.ok(b));
        assert_eq!(t.state, SaveState::Saved);
        t.expire(a);
        assert_eq!(t.state, SaveState::Saved, "stale timer");
        t.expire(b);
        assert_eq!(t.state, SaveState::Idle);
    }

    #[test]
    fn failures_keep_the_message_and_retry_clears_it() {
        let mut t = SaveTracker::default();
        let a = t.begin();
        assert!(t.fail(a, ""));
        assert_eq!(t.error.as_deref(), Some("Unknown error"));
        assert_eq!(t.state, SaveState::Error);
        t.begin();
        assert_eq!((t.state, t.error.clone()), (SaveState::Saving, None));
        let b = t.begin();
        let c = t.begin();
        assert!(!t.fail(b, "late"));
        assert_ne!(t.state, SaveState::Error);
        let _ = c;
    }

    #[test]
    fn pending_fields_lie_over_settings() {
        let s = default_settings();
        let mut p = Map::new();
        p.insert("maxParallelRuns".into(), json!(9));
        p.insert("theme".into(), json!("light"));
        p.insert("bogus".into(), json!(1));
        let m = merged(&s, &p);
        assert_eq!((m.max_parallel_runs, m.theme), (9, ThemeMode::Light));
        assert_eq!(merged(&s, &Map::new()), s);
        let mut bad = Map::new();
        bad.insert("maxParallelRuns".into(), json!("x"));
        assert_eq!(merged(&s, &bad), s, "an unreadable overlay is ignored");
    }

    #[test]
    fn model_edits() {
        let mut m = Models::new();
        m.insert("pm".into(), "opus".into());
        let m2 = with_model(&m, "tester", "haiku");
        assert_eq!(m2.get("tester").map(String::as_str), Some("haiku"));
        let m3 = with_model(&m2, "pm", "");
        assert!(!m3.contains_key("pm"));
        let cheap = all_cheap(&m, &["pm".into(), "x".into()]);
        assert!(cheap.values().all(|v| v == "haiku") && cheap.len() == 2);
    }

    #[test]
    fn model_options() {
        let o = model_choices("");
        assert_eq!(o[0].value, "haiku");
        assert_eq!(o.len(), MODELS.len() + 1);
        let o = model_choices("claude-old-1");
        assert_eq!(o.last().map(|x| x.value.as_str()), Some("claude-old-1"));
        assert_eq!(model_choices("opus").len(), MODELS.len() + 1);
        let c = chat_choices();
        assert_eq!(c.len(), 4);
        assert_eq!(c[2].label, "Sonnet");
        assert_eq!(c[3].label, "Haiku (cheap)");
    }

    #[test]
    fn test_result_formats_seconds() {
        let r = ClaudeTest {
            ok: true,
            message: "Works".into(),
            auth_method: AuthMethod::CliLogin,
            duration_ms: 1234,
        };
        assert_eq!(
            test_result_text(&r),
            (true, "Works (1.2 s, Claude subscription)".to_string())
        );
        let bad = ClaudeTest { ok: false, ..r };
        assert_eq!(test_result_text(&bad), (false, "Works".to_string()));
    }

    #[test]
    fn landing_ids_round_trip() {
        for (id, _) in LANDING {
            assert_eq!(landing_id(landing_from(id)), id);
        }
    }
}
