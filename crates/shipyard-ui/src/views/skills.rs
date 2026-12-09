//! Library > Skills (`Skills.tsx`): the skill cards, the create/edit dialog, install from GitHub, and the
//! picker agents use to attach skills.

use std::collections::HashSet;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FontWeight, IntoElement, Render, SharedString, Window, div,
    px,
};
use serde::Deserialize;
use serde_json::json;

use crate::api::{ApiError, call, fetch};
use crate::components::badge::ErrorNote;
use crate::components::icons::{IconName, icon};
use crate::components::input::{TextArea, TextInput};
use crate::components::markdown::Markdown;
use crate::components::modal::{DialogSize, Modal, Overlay, layer};
use crate::components::tabs::Tabs;
use crate::route::navigate;
use crate::theme::Theme;
use crate::types::{SkillDetail, SkillDraft, SkillPreview, SkillSummary};

use super::dialogs::{
    BtnKind, NoteTone, btn, btn_text, checkbox, field, field_error, hint, note, run_cb, say,
    soft_group, value_cb,
};
use super::library::{def_grid, group_section};

/// Skill names: lowercase letters, digits and dashes, 2 to 60 characters.
pub(crate) fn valid_skill_name(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=60).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// `Release Checklist` to `release-checklist`.
pub(crate) fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    out
}

/// SKILL.md without its `---` frontmatter: the editable instructions.
pub(crate) fn skill_body(md: &str) -> String {
    let rest = md
        .strip_prefix("---\n")
        .or_else(|| md.strip_prefix("---\r\n"));
    let Some(rest) = rest else {
        return md.trim_start_matches('\n').to_string();
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return rest[offset + line.len()..]
                .trim_start_matches('\n')
                .to_string();
        }
        offset += line.len();
    }
    md.trim_start_matches('\n').to_string()
}

/// Where a skill came from, as a card tag.
pub(crate) fn source_tag(s: &SkillSummary) -> &'static str {
    if s.source.is_some() {
        "From GitHub"
    } else {
        "Created by you"
    }
}

/// `https://github.com/a/b.git` to `github.com/a/b`.
pub(crate) fn host_of(url: &str) -> String {
    let u = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    u.strip_suffix(".git").unwrap_or(u).to_string()
}

/// Card meta line: origin host and how many agents use the skill.
pub(crate) fn card_meta(s: &SkillSummary) -> String {
    let n = s.attached_to.len();
    let uses = if n == 0 {
        "Not used yet".to_string()
    } else {
        format!("In use by {n} {}", if n == 1 { "agent" } else { "agents" })
    };
    match &s.source {
        Some(src) => format!("{} · {uses}", host_of(src)),
        None => uses,
    }
}

/// Validation of the skill form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SkillErrors {
    /// Name problem.
    pub name: Option<String>,
    /// Description problem.
    pub description: Option<String>,
    /// Instructions problem.
    pub body: Option<String>,
}

impl SkillErrors {
    /// How many fields fail.
    pub fn count(&self) -> usize {
        [&self.name, &self.description, &self.body]
            .iter()
            .filter(|e| e.is_some())
            .count()
    }
}

/// Check the skill form fields.
pub(crate) fn skill_errors(
    name: &str,
    description: &str,
    body: &str,
    saved: bool,
    taken: &[String],
) -> SkillErrors {
    let t = name.trim();
    SkillErrors {
        name: if t.is_empty() {
            Some("Name is required".into())
        } else if !valid_skill_name(t) {
            Some(
                "Skill names use lowercase letters, numbers and dashes (e.g. release-checklist)"
                    .into(),
            )
        } else if !saved && taken.iter().any(|n| n == t) {
            Some(format!("A skill named “{t}” already exists"))
        } else {
            None
        },
        description: description
            .trim()
            .is_empty()
            .then(|| "Add what the skill should teach so agents know when to use it".to_string()),
        body: body
            .trim()
            .is_empty()
            .then(|| "Add instructions for the skill".to_string()),
    }
}

/// Attached skills after the picker's Done: ones gone from the library stay until their row is removed.
pub(crate) fn apply_picked(value: &[String], staged: &[String]) -> Vec<String> {
    value
        .iter()
        .filter(|n| staged.contains(n))
        .chain(staged.iter().filter(|n| !value.contains(n)))
        .cloned()
        .collect()
}

/// Picker order: attached skills first, then by name.
pub(crate) fn picker_order(skills: &[SkillSummary], value: &[String]) -> Vec<SkillSummary> {
    let mut v = skills.to_vec();
    v.sort_by(|a, b| {
        value
            .contains(&b.name)
            .cmp(&value.contains(&a.name))
            .then_with(|| a.name.cmp(&b.name))
    });
    v
}

/// Whether `s` matches a search `q` (name or description, case-insensitive).
pub(crate) fn matches_query(name: &str, description: &str, q: &str) -> bool {
    let q = q.trim().to_lowercase();
    q.is_empty() || format!("{name} {description}").to_lowercase().contains(&q)
}

/// What a skill dialog did, so the grid can reload and toast.
#[derive(Clone, Debug)]
pub(crate) enum SkillOutcome {
    /// Saved (created or updated).
    Saved(String),
    /// Deleted.
    Deleted(String),
}

type OnOutcome = Rc<dyn Fn(SkillOutcome, &mut App)>;

/// Callback with the names that were installed.
type NamesCb = Rc<dyn Fn(Vec<String>, &mut App)>;

#[derive(Deserialize)]
struct SkillList {
    skills: Vec<SkillSummary>,
}

fn set_text(input: &Entity<TextInput>, v: &str, cx: &mut App) {
    let v = v.to_string();
    input.update(cx, |i, cx| i.set_value(v, cx));
}

/// Library > Skills: cards grouped by origin, with Create and Install.
pub struct SkillsView {
    list: Option<Result<Vec<SkillSummary>, ApiError>>,
}

impl SkillsView {
    /// Create / install buttons; the page puts them on the tab row.
    pub fn toolbar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = Theme::get(cx).clone();
        let create = cx.listener(|this, _, w, cx| this.open_dialog(None, w, cx));
        let install = cx.listener(|this, _, w, cx| this.open_install(w, cx));
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_1())
            .child(
                btn("install", BtnKind::Plain, false, true, &t)
                    .on_click(install)
                    .child(icon(IconName::Download, 14.0))
                    .child("Install from GitHub"),
            )
            .child(
                btn("create", BtnKind::Light, false, true, &t)
                    .on_click(create)
                    .child(icon(IconName::Plus, 14.0))
                    .child("Create"),
            )
            .into_any_element()
    }

    /// Build the view and load the skills.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut v = SkillsView { list: None };
        v.reload(cx);
        v
    }

    /// Reload the list.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        fetch::<SkillList, _, _>(cx, "/library/skills".into(), |this, res, cx| {
            this.list = Some(res.map(|l| l.skills));
            cx.notify();
        });
    }

    fn outcome(&self, cx: &Context<Self>) -> OnOutcome {
        let this = cx.weak_entity();
        Rc::new(move |o, cx| {
            this.update(cx, |v, cx| v.reload(cx)).ok();
            match o {
                SkillOutcome::Saved(n) => say(cx, format!("Saved {n}")),
                SkillOutcome::Deleted(n) => say(cx, format!("Deleted {n}")),
            }
        })
    }

    fn open_dialog(&self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let taken = self
            .list
            .as_ref()
            .and_then(|l| l.as_ref().ok())
            .map(|l| l.iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        let on = self.outcome(cx);
        let view = cx.new(|cx| SkillDialog::new(name, taken, on, window, cx));
        Overlay::open_modal(cx, view.into());
    }

    fn open_install(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let view = cx.new(|cx| {
            InstallSkillDialog::new(
                Rc::new(move |names, cx| {
                    this.update(cx, |v, cx| v.reload(cx)).ok();
                    say(cx, format!("Installed {}", names.join(", ")));
                }),
                window,
                cx,
            )
        });
        Overlay::open_modal(cx, view.into());
    }
}

/// One skill as a card.
fn skill_card(
    t: &Theme,
    id: usize,
    s: &SkillSummary,
    on_open: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let t = t.clone();
    let hover = t.clone();
    div()
        .id(("skill", id))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(14.0))
        .min_h(px(150.0))
        .cursor_pointer()
        .rounded(t.radius)
        .border_1()
        .border_color(t.border)
        .bg(crate::theme::with_alpha(t.surface, 0.55))
        .hover(move |d| {
            d.border_color(hover.border2)
                .bg(crate::theme::with_alpha(hover.surface2, 0.7))
        })
        .on_click(move |_, w, cx| on_open(w, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .mb(px(4.0))
                .text_size(px(11.5))
                .text_color(t.text_faint)
                .child(icon(IconName::Sparkles, 20.0).text_color(t.text_dim))
                .child(div().flex_1())
                .child(source_tag(s)),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight(600.0))
                .child(s.name.clone()),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(t.text_dim)
                .text_ellipsis()
                .line_clamp(2)
                .child(if s.description.is_empty() {
                    "No description.".to_string()
                } else {
                    s.description.clone()
                }),
        )
        .child(
            div()
                .mt_auto()
                .pt(px(6.0))
                .text_size(px(11.5))
                .text_color(t.text_faint)
                .truncate()
                .child(card_meta(s)),
        )
}

impl Render for SkillsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let create2 = cx.listener(|this, _, w, cx| this.open_dialog(None, w, cx));
        let install2 = cx.listener(|this, _, w, cx| this.open_install(w, cx));
        let retry = cx.listener(|this, _, _, cx| {
            this.list = None;
            this.reload(cx);
        });
        let body = match &self.list {
            Some(Err(e)) => div()
                .child(
                    note(&t, NoteTone::Bad, e.message.clone()).child(btn_text(
                        "retry",
                        "Retry",
                        BtnKind::Plain,
                        true,
                        true,
                        &t,
                        retry,
                    )),
                )
                .into_any_element(),
            None => hint(&t, "Loading…").into_any_element(),
            Some(Ok(skills)) if skills.is_empty() => div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .min_h(px(96.0))
                .p(px(14.0))
                .rounded(t.radius)
                .border_1()
                .border_dashed()
                .border_color(t.border2)
                .text_color(t.text_dim)
                .child(
                    div()
                        .font_weight(FontWeight(600.0))
                        .text_color(t.text)
                        .child("No skills yet"),
                )
                .child(hint(
                    &t,
                    "A skill teaches agents how to do something well: a release checklist, a design system.",
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .child(
                            btn("create2", BtnKind::Light, false, true, &t)
                                .on_click(create2)
                                .child(icon(IconName::Plus, 14.0))
                                .child("Create"),
                        )
                        .child(
                            btn("install2", BtnKind::Plain, false, true, &t)
                                .on_click(install2)
                                .child(icon(IconName::Download, 14.0))
                                .child("Install from GitHub"),
                        ),
                )
                .into_any_element(),
            Some(Ok(skills)) => {
                let mut sections = div().flex().flex_col().gap(px(10.0));
                let mut next = 0usize;
                for (title, own) in [("Created by you", false), ("From GitHub", true)] {
                    let items: Vec<&SkillSummary> =
                        skills.iter().filter(|s| s.source.is_some() == own).collect();
                    if items.is_empty() {
                        continue;
                    }
                    let cards: Vec<_> = items
                        .iter()
                        .map(|s| {
                            let name = s.name.clone();
                            let this = cx.weak_entity();
                            next += 1;
                            skill_card(&t, next, s, move |w, cx| {
                                this.update(cx, |v, cx| v.open_dialog(Some(name.clone()), w, cx))
                                    .ok();
                            })
                            .into_any_element()
                        })
                        .collect();
                    sections = sections.child(group_section(
                        &t,
                        title,
                        items.len(),
                        None,
                        def_grid(&t, window, cards),
                    ));
                }
                sections.into_any_element()
            }
        };
        div().flex().flex_col().gap(t.gap).child(body)
    }
}

/// Create or edit one skill. Writing it by hand or generating a draft with AI.
pub struct SkillDialog {
    name: Option<String>,
    taken: Vec<String>,
    detail: Option<Result<SkillDetail, ApiError>>,
    mode: SkillMode,
    draft: bool,
    name_in: Entity<TextInput>,
    desc_in: Entity<TextInput>,
    body_in: Entity<TextArea>,
    gen_in: Entity<TextArea>,
    initial: String,
    submitted: bool,
    busy: bool,
    gen_busy: bool,
    gen_error: Option<String>,
    server_error: Option<String>,
    discard: bool,
    deleting: bool,
    delete_busy: bool,
    delete_error: Option<String>,
    on_outcome: OnOutcome,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SkillMode {
    Write,
    Generate,
}

impl SkillDialog {
    /// `name` edits that skill; `None` creates one.
    pub(crate) fn new(
        name: Option<String>,
        taken: Vec<String>,
        on_outcome: OnOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_in = cx.new(|cx| TextInput::new(window, cx).placeholder("release-checklist"));
        let desc_in = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("How we release: version, changelog, tag. Use for any release.")
        });
        let body_in = cx.new(|cx| {
            TextArea::new(window, cx)
                .rows(crate::theme::EDITOR_ROWS)
                .placeholder("Steps, conventions, how to check, common mistakes.")
        });
        let gen_in = cx.new(|cx| {
            TextArea::new(window, cx).rows(6).placeholder(
                "Our release checklist: bump the version, update the changelog, tag, and publish.",
            )
        });
        let mut d = SkillDialog {
            name,
            taken,
            detail: None,
            mode: SkillMode::Write,
            draft: false,
            name_in,
            desc_in,
            body_in,
            gen_in,
            initial: String::new(),
            submitted: false,
            busy: false,
            gen_busy: false,
            gen_error: None,
            server_error: None,
            discard: false,
            deleting: false,
            delete_busy: false,
            delete_error: None,
            on_outcome,
        };
        d.initial = d.snapshot(cx);
        d.load(cx);
        d
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.name.clone() else {
            return;
        };
        self.detail = None;
        fetch::<SkillDetail, _, _>(cx, format!("/library/skills/{name}"), |this, res, cx| {
            if let Ok(d) = &res {
                set_text(&this.name_in, &d.summary.name, cx);
                set_text(&this.desc_in, &d.summary.description, cx);
                let body = skill_body(&d.skill_md);
                this.body_in.update(cx, |b, cx| b.set_value(body, cx));
                this.initial = this.snapshot(cx);
            }
            this.detail = Some(res);
            cx.notify();
        });
    }

    fn snapshot(&self, cx: &App) -> String {
        format!(
            "{}\u{1}{}\u{1}{}",
            self.name_in.read(cx).value(),
            self.desc_in.read(cx).value(),
            self.body_in.read(cx).value()
        )
    }

    fn dirty(&self, cx: &App) -> bool {
        self.draft || self.snapshot(cx) != self.initial
    }

    fn saved(&self) -> bool {
        self.name.is_some()
    }

    fn errors(&self, cx: &App) -> SkillErrors {
        skill_errors(
            self.name_in.read(cx).value(),
            self.desc_in.read(cx).value(),
            self.body_in.read(cx).value(),
            self.saved(),
            &self.taken,
        )
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.dirty(cx) {
            self.discard = true;
            cx.notify();
        } else {
            Overlay::close(cx);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.submitted = true;
        self.server_error = None;
        if self.errors(cx).count() > 0 || self.busy {
            cx.notify();
            return;
        }
        self.busy = true;
        let name = self.name_in.read(cx).value().trim().to_string();
        let description = self.desc_in.read(cx).value().trim().to_string();
        let body = self.body_in.read(cx).value().to_string();
        let (method, route, payload) = match &self.name {
            Some(n) => (
                "PUT",
                format!("/library/skills/{n}"),
                json!({ "description": description, "body": body }),
            ),
            None => (
                "POST",
                "/library/skills".to_string(),
                json!({ "name": name, "description": description, "body": body }),
            ),
        };
        let saved_name = self.name.clone().unwrap_or(name);
        call::<serde_json::Value, _, _>(cx, method, route, Some(payload), move |this, res, cx| {
            match res {
                Ok(_) => {
                    Overlay::close(cx);
                    (this.on_outcome)(SkillOutcome::Saved(saved_name), cx);
                }
                Err(e) => {
                    this.server_error = Some(e.message);
                    this.busy = false;
                    cx.notify();
                }
            }
        });
        cx.notify();
    }

    fn generate(&mut self, cx: &mut Context<Self>) {
        let text = self.gen_in.read(cx).value().trim().to_string();
        if text.is_empty() || self.gen_busy {
            return;
        }
        self.gen_busy = true;
        self.gen_error = None;
        call::<SkillDraft, _, _>(
            cx,
            "POST",
            "/library/skills/generate".into(),
            Some(json!({ "description": text })),
            |this, res, cx| {
                this.gen_busy = false;
                match res {
                    Ok(d) => {
                        set_text(&this.name_in, &d.name, cx);
                        set_text(&this.desc_in, &d.description, cx);
                        this.body_in.update(cx, |b, cx| b.set_value(d.body, cx));
                        this.draft = true;
                        this.mode = SkillMode::Write;
                    }
                    Err(e) => this.gen_error = Some(e.message),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.name.clone() else {
            return;
        };
        self.delete_busy = true;
        call::<serde_json::Value, _, _>(
            cx,
            "DELETE",
            format!("/library/skills/{name}?force=true"),
            None,
            move |this, res, cx| match res {
                Ok(_) => {
                    Overlay::close(cx);
                    (this.on_outcome)(SkillOutcome::Deleted(name), cx);
                }
                Err(e) => {
                    this.delete_error = Some(e.message);
                    this.delete_busy = false;
                    cx.notify();
                }
            },
        );
        cx.notify();
    }
}

impl Render for SkillDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let title = self.name.clone().unwrap_or_else(|| "New skill".into());
        let close = run_cb(cx, |this, _, cx| this.close(cx));
        let mut modal = Modal::editor(title, close);

        match (&self.name, &self.detail) {
            (Some(_), Some(Err(e))) => {
                modal = modal.child(note(&t, NoteTone::Bad, e.message.clone()).child(btn_text(
                    "retry",
                    "Retry",
                    BtnKind::Plain,
                    true,
                    true,
                    &t,
                    cx.listener(|this, _, _, cx| this.load(cx)),
                )));
            }
            (Some(_), None) => modal = modal.child(hint(&t, "Loading…")),
            _ => {
                let (form, foot) = self.body(&t, cx);
                modal = modal.child(form);
                if let Some(foot) = foot {
                    modal = modal.footer(foot);
                }
            }
        }

        let discard = self.discard.then(|| {
            Modal::new(
                "Discard changes?",
                run_cb(cx, |this, _, cx| {
                    this.discard = false;
                    cx.notify();
                }),
            )
            .size(DialogSize::Sm)
            .footer(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(btn_text(
                        "keep",
                        "Keep editing",
                        BtnKind::Plain,
                        false,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.discard = false;
                            cx.notify();
                        }),
                    ))
                    .child(btn_text(
                        "discard",
                        "Discard",
                        BtnKind::Danger,
                        false,
                        true,
                        &t,
                        |_, _, cx| Overlay::close(cx),
                    )),
            )
            .child("Your unsaved changes to this skill will be lost.")
        });
        let delete = self.deleting.then(|| {
            let agents = match &self.detail {
                Some(Ok(d)) => d.summary.attached_to.clone(),
                _ => Vec::new(),
            };
            let name = self.name.clone().unwrap_or_default();
            let text = if agents.is_empty() {
                format!("“{name}” will be removed. Nothing uses it.")
            } else {
                format!(
                    "“{name}” will be removed. It's used by {} {} ({}); they will lose it and keep working without it.",
                    agents.len(),
                    if agents.len() == 1 { "agent" } else { "agents" },
                    agents.join(", ")
                )
            };
            Modal::new(
                "Delete skill?",
                run_cb(cx, |this, _, cx| {
                    this.deleting = false;
                    cx.notify();
                }),
            )
.size(DialogSize::Sm)
            .footer(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(btn_text(
                        "cancel-del",
                        "Cancel",
                        BtnKind::Plain,
                        false,
                        true,
                        &t,
                        cx.listener(|this, _, _, cx| {
                            this.deleting = false;
                            cx.notify();
                        }),
                    ))
                    .child(btn_text(
                        "do-del",
                        if self.delete_busy {
                            "Deleting…"
                        } else {
                            "Delete skill"
                        },
                        BtnKind::Danger,
                        false,
                        !self.delete_busy,
                        &t,
                        cx.listener(|this, _, _, cx| this.delete(cx)),
                    )),
            )
            .child(text)
            .children(
                self.delete_error
                    .clone()
                    .map(|e| note(&t, NoteTone::Bad, e)),
            )
        });
        div()
            .size_full()
            .child(modal)
            .children(discard.map(|m| layer(window, 120, m)))
            .children(delete.map(|m| layer(window, 120, m)))
    }
}

impl SkillDialog {
    /// The form, and its Cancel / Save row (kept out of the scrolling body so the dialog can pin it).
    fn body(&self, t: &Theme, cx: &mut Context<Self>) -> (gpui::AnyElement, Option<gpui::Div>) {
        let new = self.name.is_none();
        let errors = self.errors(cx);
        let submitted = self.submitted;
        let name_v = self.name_in.read(cx).value().to_string();
        let show_name = submitted || (!name_v.is_empty() && !self.saved());
        let suggestion = slug(&name_v);
        let mut col = div().flex().flex_col().gap(px(12.0));
        if new {
            col = col.child(Tabs::new(
                vec![
                    (SkillMode::Write, "Write it".into()),
                    (SkillMode::Generate, "Generate with AI".into()),
                ],
                self.mode,
                value_cb(cx, |this: &mut Self, m, _, cx| {
                    this.mode = m;
                    cx.notify();
                }),
            ));
        }
        if self.mode == SkillMode::Generate && new {
            let can = !self.gen_busy && !self.gen_in.read(cx).value().trim().is_empty();
            return (col
                .child(field(
                    t,
                    "Describe what the skill should teach",
                    self.gen_in.clone(),
                    None,
                ))
                .child(hint(
                    t,
                    format!(
                        "Uses the chat model and costs one model call. Nothing is saved until you press Save on the draft.{}",
                        if self.gen_busy { " Usually under a minute." } else { "" }
                    ),
                ))
                .children(self.gen_error.clone().map(|e| note(t, NoteTone::Bad, e)))
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .justify_end()
                        .child(btn_text(
                            "gen-cancel",
                            "Cancel",
                            BtnKind::Plain,
                            false,
                            true,
                            t,
                            cx.listener(|this, _, _, cx| this.close(cx)),
                        ))
                        .child(btn_text(
                            "gen-go",
                            if self.gen_busy {
                                "Writing…"
                            } else if self.gen_error.is_some() {
                                "Retry"
                            } else {
                                "Generate"
                            },
                            BtnKind::Light,
                            false,
                            can,
                            t,
                            cx.listener(|this, _, _, cx| this.generate(cx)),
                        )),
                )
                .into_any_element(), None);
        }

        let used_by = match &self.detail {
            Some(Ok(d)) if !d.summary.attached_to.is_empty() => div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(hint(t, "Used by:"))
                .children(d.summary.attached_to.iter().map(|a| {
                    div()
                        .px(px(9.0))
                        .py(px(3.0))
                        .rounded(t.radius)
                        .border_1()
                        .border_color(t.border2)
                        .bg(t.tint_sm)
                        .text_size(px(12.0))
                        .child(a.clone())
                }))
                .into_any_element(),
            Some(Ok(_)) => hint(t, "Not used by any agent yet.").into_any_element(),
            _ => div().into_any_element(),
        };
        let origin = match &self.detail {
            Some(Ok(d)) => match &d.summary.source {
                Some(s) => format!("From GitHub · {}", host_of(s)),
                None => "Created by you".into(),
            },
            _ => "Created by you".into(),
        };
        let count = errors.count();
        let basics = soft_group(t, Some("Basics"))
            .child(field(
                t,
                "Name",
                div().w_full().child(self.name_in.clone()),
                show_name.then(|| errors.name.clone()).flatten(),
            ))
            .children(
                (show_name
                    && !suggestion.is_empty()
                    && suggestion != name_v.trim()
                    && !self.saved())
                .then(|| {
                    let s = suggestion.clone();
                    btn_text(
                        "suggest",
                        format!("Use “{suggestion}”"),
                        BtnKind::Plain,
                        true,
                        true,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            let s = s.clone();
                            this.name_in.update(cx, |i, cx| i.set_value(s, cx));
                            cx.notify();
                        }),
                    )
                }),
            )
            .child(field(
                t,
                "When to use it",
                self.desc_in.clone(),
                submitted.then(|| errors.description.clone()).flatten(),
            ))
            .child(used_by)
            .child(hint(t, origin));
        let chars = self.body_in.read(cx).value().chars().count();
        let instructions = soft_group(t, None)
            .child(field_label_only(t, "Instructions"))
            .child(self.body_in.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div().children(
                            submitted
                                .then(|| errors.body.clone())
                                .flatten()
                                .map(|e| field_error(t, e)),
                        ),
                    )
                    .child(div().flex_1())
                    .child(hint(t, format!("{chars} chars"))),
            );
        let foot = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .children(self.name.is_some().then(|| {
                btn("delete", BtnKind::Danger, false, true, t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.deleting = true;
                        cx.notify();
                    }))
                    .child(icon(IconName::Trash, 14.0))
                    .child("Delete skill")
            }))
            .children((submitted && count > 0).then(|| {
                field_error(
                    t,
                    format!(
                        "Fix {count} {} to save",
                        if count == 1 { "field" } else { "fields" }
                    ),
                )
            }))
            .child(div().flex_1())
            .child(btn_text(
                "cancel",
                "Cancel",
                BtnKind::Plain,
                false,
                true,
                t,
                cx.listener(|this, _, _, cx| this.close(cx)),
            ))
            .child(btn_text(
                "save",
                if self.busy { "Saving…" } else { "Save" },
                BtnKind::Light,
                false,
                !self.busy,
                t,
                cx.listener(|this, _, _, cx| this.save(cx)),
            ));
        let form = col
            .child(basics)
            .child(instructions)
            .child(ErrorNote::new(
                self.server_error.clone().map(SharedString::from),
            ))
            .into_any_element();
        (form, Some(foot))
    }
}

fn field_label_only(t: &Theme, text: &str) -> gpui::Div {
    super::dialogs::field_label(t, text.to_string())
}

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

/// Add `name` to `list`, or remove it if present.
pub(crate) fn toggle_in(list: &mut Vec<String>, name: &str) {
    if let Some(i) = list.iter().position(|n| n == name) {
        list.remove(i);
    } else {
        list.push(name.to_string());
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

/// Events of the [`SkillPicker`].
#[derive(Clone, Debug)]
pub(crate) enum SkillPickerEvent {
    /// The attached list changed.
    Changed,
}

/// The agent form's Skills group: attached rows plus an "Add skills" picker.
pub struct SkillPicker {
    value: Vec<String>,
    skills: Option<Result<Vec<SkillSummary>, ApiError>>,
    open: Option<SkillPickerModal>,
}

struct SkillPickerModal {
    staged: Vec<String>,
    order: Vec<SkillSummary>,
    query: Entity<TextInput>,
}

impl EventEmitter<SkillPickerEvent> for SkillPicker {}

impl SkillPicker {
    /// Start with `value` attached and load the library.
    pub fn new(value: Vec<String>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut p = SkillPicker {
            value,
            skills: None,
            open: None,
        };
        p.reload(cx);
        p
    }

    /// Attached skill names.
    pub fn value(&self) -> &[String] {
        &self.value
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.skills = None;
        fetch::<SkillList, _, _>(cx, "/library/skills".into(), |this, res, cx| {
            this.skills = Some(res.map(|l| l.skills));
            cx.notify();
        });
    }

    fn remove(&mut self, name: &str, cx: &mut Context<Self>) {
        self.value.retain(|n| n != name);
        cx.emit(SkillPickerEvent::Changed);
        cx.notify();
    }

    fn open_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(skills)) = &self.skills else {
            return;
        };
        let order = picker_order(skills, &self.value);
        let query = cx.new(|cx| TextInput::new(window, cx).placeholder("Search skills"));
        self.open = Some(SkillPickerModal {
            staged: self.value.clone(),
            order,
            query,
        });
        cx.notify();
    }
}

impl Render for SkillPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let loaded = matches!(self.skills, Some(Ok(_)));
        let list: &[SkillSummary] = match &self.skills {
            Some(Ok(l)) => l,
            _ => &[],
        };
        let n = self.value.len();
        let add = btn("add-skills", BtnKind::Plain, true, loaded, &t)
            .when(loaded, |b| {
                b.on_click(cx.listener(|this, _, w, cx| this.open_modal(w, cx)))
            })
            .child(icon(IconName::Plus, 13.0))
            .child("Add skills");
        let no_library = loaded
            && list.is_empty()
            && self
                .value
                .iter()
                .all(|n| !list.iter().any(|s| &s.name == n));
        let mut g = soft_group(
            &t,
            Some(&if n > 0 {
                format!("Skills · {n}")
            } else {
                "Skills".to_string()
            }),
        )
        .child(hint(
            &t,
            "Attached skills are available to this agent in every run.",
        ));
        if let Some(Err(_)) = &self.skills {
            g = g.child(
                note(&t, NoteTone::Warn, "Couldn't load skills.").child(btn_text(
                    "skills-retry",
                    "Retry",
                    BtnKind::Plain,
                    true,
                    true,
                    &t,
                    cx.listener(|this, _, _, cx| this.reload(cx)),
                )),
            );
        }
        if n > 0 {
            g = g.child(div().flex().child(div().flex_1()).child(add));
            let rows = self.value.iter().enumerate().map(|(i, name)| {
                let s = list.iter().find(|s| &s.name == name);
                let gone = loaded && s.is_none();
                let nm = name.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(t.tint_xs)
                    .children(
                        gone.then(|| icon(IconName::AlertTriangle, 13.0).text_color(t.warn_fg)),
                    )
                    .child(
                        div()
                            .font_family(t.font_mono.clone())
                            .text_size(px(12.0))
                            .child(name.clone()),
                    )
                    .children(s.map(|s| {
                        div()
                            .text_size(px(11.5))
                            .text_color(t.text_faint)
                            .child(source_tag(s))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(t.text_dim)
                            .child(if gone {
                                "not in your library".to_string()
                            } else if let Some(s) = s {
                                s.description.clone()
                            } else if loaded {
                                String::new()
                            } else {
                                "Loading…".to_string()
                            }),
                    )
                    .child(
                        btn(("rm-skill", i), BtnKind::Ghost, true, true, &t)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove(&nm, cx)))
                            .child(if gone {
                                div().child("Remove").into_any_element()
                            } else {
                                icon(IconName::X, 14.0).into_any_element()
                            }),
                    )
            });
            g = g.child(div().flex().flex_col().gap(px(4.0)).children(rows));
        } else if no_library {
            g = g.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(hint(
                        &t,
                        "No skills yet. Skills are reusable instructions you write once.",
                    ))
                    .child(btn_text(
                        "create-skill",
                        "Create a skill",
                        BtnKind::Plain,
                        true,
                        true,
                        &t,
                        |_, _, cx| {
                            Overlay::close(cx);
                            navigate("/library?tab=skills", cx);
                        },
                    )),
            );
        } else {
            g = g.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_color(t.text_dim)
                            .child("This agent doesn't use skills."),
                    )
                    .child(add)
                    .children(loaded.then(|| {
                        div()
                            .text_color(t.text_faint)
                            .child(format!("{} available.", list.len()))
                    })),
            );
        }
        let modal = self
            .open
            .as_ref()
            .map(|m| self.picker_modal(m, &t, window, cx));
        div()
            .child(g)
            .children(modal.map(|m| layer(window, 130, m)))
    }
}

impl SkillPicker {
    fn picker_modal(
        &self,
        m: &SkillPickerModal,
        t: &Theme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Modal {
        let q = m.query.read(cx).value().to_string();
        let shown: Vec<&SkillSummary> = m
            .order
            .iter()
            .filter(|s| matches_query(&s.name, &s.description, &q))
            .collect();
        let close = run_cb(cx, |this, _, cx| {
            this.open = None;
            cx.notify();
        });
        let footer = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .child(btn_text(
                "new-skill",
                "Create a new skill",
                BtnKind::Ghost,
                true,
                true,
                t,
                |_, _, cx| {
                    Overlay::close(cx);
                    navigate("/library?tab=skills", cx);
                },
            ))
            .child(div().flex_1())
            .child(
                div()
                    .text_color(t.text_dim)
                    .child(format!("{} selected", m.staged.len())),
            )
            .child(btn_text(
                "picker-cancel",
                "Cancel",
                BtnKind::Plain,
                false,
                true,
                t,
                cx.listener(|this, _, _, cx| {
                    this.open = None;
                    cx.notify();
                }),
            ))
            .child(btn_text(
                "picker-done",
                "Done",
                BtnKind::Light,
                false,
                true,
                t,
                cx.listener(|this, _, _, cx| {
                    if let Some(m) = this.open.take() {
                        this.value = apply_picked(&this.value, &m.staged);
                        cx.emit(SkillPickerEvent::Changed);
                    }
                    cx.notify();
                }),
            ));
        let mut modal = Modal::new("Add skills", close)
            .size(DialogSize::Lg)
            .footer(footer)
            .child(m.query.clone());
        if shown.is_empty() {
            modal = modal.child(hint(t, format!("No skills match \"{q}\".")));
        }
        for (i, s) in shown.iter().enumerate() {
            let on = m.staged.contains(&s.name);
            let name = s.name.clone();
            modal = modal.child(
                div()
                    .id(("pick-skill", i))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .p(px(8.0))
                    .rounded(t.radius)
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.accent_soft))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(m) = &mut this.open {
                            toggle_in(&mut m.staged, &name);
                        }
                        cx.notify();
                    }))
                    .child(checkbox(("pick-box", i), on, true, t))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .font_family(t.font_mono.clone())
                                            .font_weight(FontWeight(600.0))
                                            .child(s.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(t.text_faint)
                                            .child(source_tag(s)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(t.text_dim)
                                    .child(s.description.clone()),
                            ),
                    ),
            );
        }
        modal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(name: &str, source: Option<&str>, attached: usize) -> SkillSummary {
        SkillSummary {
            name: name.into(),
            description: format!("{name} desc"),
            scripts: vec![],
            source: source.map(str::to_string),
            attached_to: (0..attached).map(|i| format!("a{i}")).collect(),
        }
    }

    #[test]
    fn names_follow_the_backend_rule() {
        assert!(valid_skill_name("release-checklist"));
        assert!(valid_skill_name("a1"));
        assert!(!valid_skill_name("a"));
        assert!(!valid_skill_name("-ab"));
        assert!(!valid_skill_name("Ab"));
        assert!(!valid_skill_name(&"a".repeat(61)));
    }

    #[test]
    fn slug_collapses_and_trims() {
        assert_eq!(slug("  Release Checklist! "), "release-checklist");
        assert_eq!(slug("--a__b--"), "a-b");
        assert_eq!(slug("***"), "");
    }

    #[test]
    fn body_drops_frontmatter() {
        assert_eq!(skill_body("---\nname: x\n---\n\nDo it.\n"), "Do it.\n");
        assert_eq!(skill_body("---\r\nname: x\r\n---\r\nDo it."), "Do it.");
        assert_eq!(skill_body("\n\nplain"), "plain");
        assert_eq!(skill_body("---\nunterminated"), "---\nunterminated");
    }

    #[test]
    fn card_meta_counts_agents_and_shows_host() {
        assert_eq!(card_meta(&sum("a", None, 0)), "Not used yet");
        assert_eq!(card_meta(&sum("a", None, 1)), "In use by 1 agent");
        assert_eq!(
            card_meta(&sum("a", Some("https://github.com/o/r.git"), 2)),
            "github.com/o/r · In use by 2 agents"
        );
        assert_eq!(source_tag(&sum("a", Some("x"), 0)), "From GitHub");
    }

    #[test]
    fn form_errors() {
        let taken = vec!["dup".to_string()];
        let e = skill_errors("", "", "", false, &taken);
        assert_eq!(e.count(), 3);
        let e = skill_errors("dup", "d", "b", false, &taken);
        assert!(e.name.as_deref().unwrap_or("").contains("already exists"));
        assert_eq!(skill_errors("dup", "d", "b", true, &taken).count(), 0);
        assert!(
            skill_errors("Bad Name", "d", "b", false, &[])
                .name
                .is_some()
        );
    }

    #[test]
    fn picker_keeps_gone_skills_until_removed() {
        let value = vec!["gone".to_string(), "a".to_string()];
        let staged = vec!["a".to_string(), "b".to_string(), "gone".to_string()];
        assert_eq!(apply_picked(&value, &staged), ["gone", "a", "b"]);
        let staged = vec!["b".to_string()];
        assert_eq!(apply_picked(&value, &staged), ["b"]);
    }

    #[test]
    fn picker_lists_attached_first_then_by_name() {
        let all = vec![sum("c", None, 0), sum("a", None, 0), sum("b", None, 0)];
        let order = picker_order(&all, &["c".to_string()]);
        let names: Vec<_> = order.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["c", "a", "b"]);
    }

    #[test]
    fn search_matches_name_or_description() {
        assert!(matches_query("deploy", "ship it", "SHIP"));
        assert!(matches_query("deploy", "x", ""));
        assert!(!matches_query("deploy", "ship", "zzz"));
        let mut l = vec!["a".to_string()];
        toggle_in(&mut l, "b");
        toggle_in(&mut l, "a");
        assert_eq!(l, ["b"]);
    }
}
