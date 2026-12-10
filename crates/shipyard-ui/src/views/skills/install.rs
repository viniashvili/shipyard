//! Install skills from a GitHub repo or URL.

use std::collections::HashSet;

use gpui::prelude::*;
use gpui::{App, Context, Entity, FontWeight, IntoElement, Render, Window, div, px};
use serde::Deserialize;
use serde_json::json;

use super::logic::{matches_query, skill_body, toggle_in};
use super::{NamesCb, set_text};
use crate::api::call;
use crate::components::icons::{IconName, icon};
use crate::components::input::TextInput;
use crate::components::markdown::Markdown;
use crate::components::modal::{Modal, Overlay};
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::theme::Theme;
use crate::types::SkillPreview;
use crate::views::dialogs::{btn, btn_text, checkbox, field, note, run_cb};

/// Result of `POST /library/skills/install`.
#[derive(Deserialize)]
struct Installed {
    installed: Vec<String>,
}

/// Install skills from a GitHub URL: look it up, then tick what to install.
pub struct InstallSkillDialog {
    url: Entity<TextInput>,
    filter: Entity<TextInput>,
    preview: Option<SkillPreview>,
    picked: Vec<String>,
    open_docs: HashSet<String>,
    busy: bool,
    error: Option<String>,
    on_installed: NamesCb,
}

impl InstallSkillDialog {
    /// Build the dialog; `on_installed` gets the installed names.
    pub(crate) fn new(on_installed: NamesCb, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        let url = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("https://github.com/owner/repo")
                .on_submit(move |_, _, cx| {
                    this.update(cx, |d, cx| d.look(cx)).ok();
                })
        });
        let filter =
            cx.new(|cx| TextInput::new(window, cx).placeholder("Search by name or description"));
        InstallSkillDialog {
            url,
            filter,
            preview: None,
            picked: Vec::new(),
            open_docs: HashSet::new(),
            busy: false,
            error: None,
            on_installed,
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let url = self.url.read(cx).value().trim().to_string();
        if url.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        call::<SkillPreview, _, _>(
            cx,
            "POST",
            "/library/skills/preview".into(),
            Some(json!({ "source": url })),
            |this, res, cx| {
                this.busy = false;
                match res {
                    Ok(p) if p.skills.is_empty() => {
                        this.error = Some("No skills found there.".into())
                    }
                    Ok(p) => {
                        this.preview = Some(p);
                        this.picked.clear();
                        set_text(&this.filter, "", cx);
                    }
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.preview else {
            return;
        };
        self.busy = true;
        self.error = None;
        let body = json!({ "previewId": p.id, "names": self.picked, "replace": false });
        call::<Installed, _, _>(
            cx,
            "POST",
            "/library/skills/install".into(),
            Some(body),
            |this, res, cx| match res {
                Ok(r) => {
                    Overlay::close(cx);
                    (this.on_installed)(r.installed, cx);
                }
                Err(e) => {
                    this.error = Some(e.message);
                    this.busy = false;
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    fn visible(&self, cx: &App) -> Vec<usize> {
        let q = self.filter.read(cx).value().to_string();
        self.preview.as_ref().map_or_else(Vec::new, |p| {
            p.skills
                .iter()
                .enumerate()
                .filter(|(_, s)| matches_query(&s.name, &s.description, &q))
                .map(|(i, _)| i)
                .collect()
        })
    }

    fn toggle(&mut self, name: &str, cx: &mut Context<Self>) {
        toggle_in(&mut self.picked, name);
        cx.notify();
    }
}

impl Render for InstallSkillDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let mut modal = Modal::new(
            "Install from GitHub",
            run_cb(cx, |_, _, cx| Overlay::close(cx)),
        );
        let busy = self.busy;
        let footer = {
            let mut f = div().flex().items_center().gap(px(10.0));
            if self.preview.is_some() {
                f = f.child(btn_text(
                    "back",
                    "Back",
                    BtnKind::Ghost,
                    false,
                    !busy,
                    &t,
                    cx.listener(|this, _, _, cx| {
                        this.preview = None;
                        this.error = None;
                        cx.notify();
                    }),
                ));
            }
            f = f.child(btn_text(
                "cancel",
                "Cancel",
                BtnKind::Plain,
                false,
                true,
                &t,
                |_, _, cx| Overlay::close(cx),
            ));
            if self.preview.is_some() {
                let n = self.picked.len();
                f.child(btn_text(
                    "install",
                    if busy {
                        "Installing…".to_string()
                    } else {
                        format!("Install {n} {}", if n == 1 { "skill" } else { "skills" })
                    },
                    BtnKind::Light,
                    false,
                    !busy && n > 0,
                    &t,
                    cx.listener(|this, _, _, cx| this.install(cx)),
                ))
            } else {
                let has_url = !self.url.read(cx).value().trim().is_empty();
                f.child(btn_text(
                    "preview",
                    if busy { "Fetching…" } else { "Preview" },
                    BtnKind::Light,
                    false,
                    !busy && has_url,
                    &t,
                    cx.listener(|this, _, _, cx| this.look(cx)),
                ))
            }
        };
        modal = modal.footer(footer);

        match &self.preview {
            None => {
                modal = modal
                    .child(field(&t, "GitHub URL", self.url.clone(), None))
                    .child(hint(&t, "Nothing is installed until you confirm."));
            }
            Some(p) => {
                let visible = self.visible(cx);
                let installable: Vec<String> = visible
                    .iter()
                    .map(|&i| &p.skills[i])
                    .filter(|s| !s.exists)
                    .map(|s| s.name.clone())
                    .collect();
                let all_picked =
                    !installable.is_empty() && installable.iter().all(|n| self.picked.contains(n));
                let inst2 = installable.clone();
                let toggle_all = cx.listener(move |this, _, _, cx| {
                    if all_picked {
                        this.picked.retain(|n| !inst2.contains(n));
                    } else {
                        for n in &inst2 {
                            if !this.picked.contains(n) {
                                this.picked.push(n.clone());
                            }
                        }
                    }
                    cx.notify();
                });
                let from = format!(
                    "From {}{}",
                    p.resolved,
                    p.sha
                        .as_ref()
                        .map(|s| format!(" at {}", s.chars().take(7).collect::<String>()))
                        .unwrap_or_default()
                );
                modal = modal
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().flex_1().child(hint(&t, from)))
                            .child(
                                div()
                                    .text_color(t.text_dim)
                                    .child(format!("{} selected", self.picked.len())),
                            )
                            .child(btn_text(
                                "all",
                                if all_picked { "Uncheck all" } else { "Check all" },
                                BtnKind::Ghost,
                                false,
                                !busy && !installable.is_empty(),
                                &t,
                                toggle_all,
                            )),
                    )
                    .child(note(
                        &t,
                        NoteTone::Warn,
                        "Skills are instructions your agents will follow. Read them before you install.",
                    ))
                    .child(self.filter.clone());
                if visible.is_empty() {
                    modal = modal.child(hint(&t, "No skills match your search."));
                }
                for i in visible {
                    let s = &p.skills[i];
                    let name = s.name.clone();
                    let name2 = s.name.clone();
                    let on = self.picked.contains(&s.name);
                    let docs_open = self.open_docs.contains(&s.name);
                    let enabled = !s.exists && !busy;
                    modal = modal.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .p(px(12.0))
                            .rounded(t.radius)
                            .border_1()
                            .border_color(t.border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(checkbox(("pick", i), on, enabled, &t).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            if enabled {
                                                this.toggle(&name, cx);
                                            }
                                        }),
                                    ))
                                    .child(
                                        div().font_weight(FontWeight(600.0)).child(s.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .truncate()
                                            .text_color(t.text_dim)
                                            .child(s.description.clone()),
                                    )
                                    .children(
                                        s.exists.then(|| hint(&t, "Already in your library")),
                                    ),
                            )
                            .children((!s.scripts.is_empty()).then(|| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_size(px(12.0))
                                    .text_color(t.warn_fg)
                                    .child(icon(IconName::AlertTriangle, 12.0))
                                    .child(format!("Has scripts: {}", s.scripts.join(", ")))
                            }))
                            .child(
                                btn(("docs", i), BtnKind::Ghost, true, true, &t)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.open_docs.remove(&name2) {
                                            this.open_docs.insert(name2.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon(
                                        if docs_open {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        },
                                        12.0,
                                    ))
                                    .child("Show instructions"),
                            )
                            .children(docs_open.then(|| Markdown::new(skill_body(&s.skill_md)))),
                    );
                }
            }
        }
        modal.children(self.error.clone().map(|e| note(&t, NoteTone::Bad, e)))
    }
}
