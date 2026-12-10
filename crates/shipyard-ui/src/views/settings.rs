//! Settings page (`Settings.tsx` + `settings.css`): General, Workspace and Connections. The shell has a
//! fixed geometry from [`crate::settings_layout`]; sections save on change with a Saving/Saved status.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, IntoElement, Render, SharedString, Subscription, Window, div,
    px,
};
use serde_json::{Map, Value, json};

use crate::api::{ApiError, call, fetch};
use crate::appearance::{Appearance, apply_appearance};
use crate::components::icons::{IconName, icon};
use crate::components::ui::{BtnKind, NoteTone};
use crate::route::navigate;
use crate::settings_layout::{SettingsLayout, settings_layout};
use crate::state::{AppEvent, AppState};
use crate::theme::Theme;
use crate::types::{ClaudeTest, Connections, Library, Settings};

use super::dialogs::{Select, SelectEvent, SelectOption, btn_text, note, say_err};

mod logic;
mod sections;

use logic::{
    GROUPS, Group, LANDING, SaveTracker, all_cheap, chat_choices, default_settings, group_from,
    landing_from, landing_id, merged, model_choices, models_of, patch, test_result_text,
    with_model,
};
use sections::skeletons;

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
