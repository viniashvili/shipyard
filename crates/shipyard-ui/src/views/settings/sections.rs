//! Rendering of the Settings sections (rows, cards, connections).

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, FontWeight, IntoElement, SharedString, div, px};
use serde_json::json;

use crate::appearance::ACCENTS;
use crate::components::badge::{Badge, Tone};
use crate::components::icons::{IconName, icon};
use crate::components::tabs::{RadioSeg, Swatches};
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::models::{model_label, settings_chat_model};
use crate::theme::Theme;
use crate::types::{Accent, Density, FontSize, GithubSource, Settings, ThemeMode};

use super::logic::{SaveState, auth_label, patch};
use super::{Sec, SettingsView};
use crate::views::dialogs::{Select, btn, btn_text, note, switch, value_cb};

impl SettingsView {
    pub(super) fn save_status(&self, sec: Sec, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn section(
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

    pub(super) fn row(&self, t: &Theme, label: &str, control: impl IntoElement) -> AnyElement {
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

    pub(super) fn model_row(&self, t: &Theme, label: &str, sel: &Entity<Select>) -> AnyElement {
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

    pub(super) fn switch_row(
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

    pub(super) fn runs_section(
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

    pub(super) fn models_section(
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

    pub(super) fn behaviour_section(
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

    pub(super) fn appearance_section(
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

    pub(super) fn connections_section(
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

pub(super) fn skeletons(t: &Theme, n: usize) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children((0..n).map(|_| div().h(px(14.0)).rounded(px(4.0)).bg(t.tint)))
        .into_any_element()
}
