//! Root view, window setup and the entry point used by `shipyard-app`: sidebar, page host, dialogs, toasts,
//! the Cmd/Ctrl+K palette, actions and key bindings, window title, "Open on" landing and status notices.

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use anyhow::Result;
use crew::api::DesktopHooks;
use gpui::{
    AnyView, App, AppContext, AssetSource, Bounds, Context, ElementId, Entity, FocusHandle,
    FontWeight, InteractiveElement, IntoElement, KeyBinding, MouseButton, ParentElement,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled, Subscription,
    TaskExt, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions, actions, div,
    point, px, size,
};
use thiserror::Error;

use crate::api::{Client, Msg};
use crate::appearance::{apply_appearance, normalize_appearance, to_json};
use crate::components::badge::IconButton;
use crate::components::context_menu::ContextMenu;
use crate::components::drydock::DryDock;
use crate::components::icons::{IconName, icon, status_badge_icon};
use crate::components::logo::Logo;
use crate::components::modal::{Overlay, layer};
use crate::components::palette::PaletteView;
use crate::components::toast::{self, ToastInput, ToastKind, toast};
use crate::route::{Route, navigate};
use crate::state::{AppEvent, AppState};
use crate::theme::{Theme, with_alpha};
use crate::types::{InvocationStatus, Run, RunStatus};
use crate::util::{first_line, landing_target, ui_state};
use crate::views::board::BoardView;
use crate::views::crew::CrewView;
use crate::views::library::LibraryView;
use crate::views::project::ProjectView;
use crate::views::run::RunView;
use crate::views::settings::SettingsView;

actions!(
    shipyard,
    [
        OpenPalette,
        Quit,
        Hide,
        CloseDialog,
        CloseMenu,
        FocusNext,
        FocusPrev
    ]
);

/// Below this window width the sidebar becomes a drawer opened by the topbar menu button.
pub const NARROW: f32 = 760.0;
/// Sidebar width.
pub const SIDEBAR_W: f32 = 248.0;

/// Faults while starting the shell.
#[derive(Debug, Error)]
pub enum ShellError {
    /// An embedded font could not be registered.
    #[error("could not load the bundled fonts: {0}")]
    Fonts(String),
}

mod embedded {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/embedded.rs"));
}

/// Serves the bundled fonts and icons (compiled into the binary).
#[derive(Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(embedded::FILES
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        Ok(embedded::FILES
            .iter()
            .filter(|(p, _)| p.starts_with(&prefix))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

fn register_fonts(cx: &mut App) -> Result<(), ShellError> {
    let fonts: Vec<Cow<'static, [u8]>> = embedded::FILES
        .iter()
        .filter(|(p, _)| p.starts_with("fonts/"))
        .map(|(_, b)| Cow::Borrowed(*b))
        .collect();
    cx.text_system()
        .add_fonts(fonts)
        .map_err(|e| ShellError::Fonts(e.to_string()))
}

type PickReply = std::sync::mpsc::Sender<Option<String>>;

fn picker() -> &'static (
    async_channel::Sender<PickReply>,
    async_channel::Receiver<PickReply>,
) {
    static PICKER: OnceLock<(
        async_channel::Sender<PickReply>,
        async_channel::Receiver<PickReply>,
    )> = OnceLock::new();
    PICKER.get_or_init(async_channel::unbounded)
}

/// Native folder picker and link opener for the API's desktop hooks. The picker runs on the UI thread
/// (macOS requires it); the server thread waits for the answer.
pub fn desktop_hooks() -> Arc<DesktopHooks> {
    Arc::new(DesktopHooks {
        pick_folder: Box::new(|| {
            let (reply, answer) = std::sync::mpsc::channel();
            picker().0.send_blocking(reply).ok()?;
            answer
                .recv_timeout(std::time::Duration::from_secs(600))
                .ok()
                .flatten()
        }),
        open_url: Box::new(|url| {
            if let Err(e) = open::that(url) {
                eprintln!("[ui] could not open {url}: {e}");
            }
        }),
    })
}

/// Serve folder-picker requests from the server thread on the UI thread.
fn serve_pick_requests(cx: &mut App) {
    let requests = picker().1.clone();
    cx.spawn(async move |cx| {
        while let Ok(reply) = requests.recv().await {
            let asked = cx.update(|cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: None,
                })
            });
            let chosen = match asked.await {
                Ok(Ok(Some(paths))) => paths.first().map(|p| p.display().to_string()),
                _ => None,
            };
            reply.send(chosen).ok();
        }
    })
    .detach();
}

/// Run statuses worth telling the user about, with the notice text.
pub fn status_notice(status: RunStatus) -> Option<&'static str> {
    match status {
        RunStatus::AwaitingApproval => Some("Needs you"),
        RunStatus::Completed => Some("Ready to merge"),
        RunStatus::Failed => Some("Stopped with a problem"),
        _ => None,
    }
}

/// Window title with the number of runs waiting for the user.
pub fn window_title(waiting: usize) -> String {
    if waiting > 0 {
        format!("({waiting}) Shipyard")
    } else {
        "Shipyard".into()
    }
}

/// Invocations currently running across all runs (the Crew badge).
pub fn working_count(runs: &[Run]) -> usize {
    runs.iter()
        .flat_map(|r| &r.invocations)
        .filter(|i| i.status == InvocationStatus::Running)
        .count()
}

/// Whether a project's run list starts open: the active project, or one with a running or waiting run.
pub fn project_open(collapsed: Option<bool>, is_active: bool, runs: &[&Run]) -> bool {
    match collapsed {
        Some(c) => !c,
        None => {
            is_active
                || runs
                    .iter()
                    .any(|r| matches!(r.status, RunStatus::Running | RunStatus::AwaitingApproval))
        }
    }
}

/// The root of the window.
pub struct AppView {
    state: Entity<AppState>,
    focus: FocusHandle,
    page: Option<AnyView>,
    collapsed: HashMap<String, bool>,
    last_status: HashMap<String, RunStatus>,
    loads: usize,
    landed: bool,
    title: String,
    settings_error_shown: bool,
    _subs: Vec<Subscription>,
}

impl AppView {
    /// The root view over the global state.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::global(cx);
        let mut subs = vec![cx.subscribe_in(&state, window, Self::on_event)];
        subs.push(cx.observe_window_appearance(window, |this, _, cx| {
            let a = this.state.read(cx).appearance();
            apply_appearance(&a, cx);
        }));
        let mut view = AppView {
            state,
            focus: cx.focus_handle(),
            page: None,
            collapsed: HashMap::new(),
            last_status: HashMap::new(),
            loads: 0,
            landed: false,
            title: String::new(),
            settings_error_shown: false,
            _subs: subs,
        };
        view.build_page(window, cx);
        window.focus(&view.focus, cx);
        view
    }

    fn on_event(
        &mut self,
        _: &Entity<AppState>,
        ev: &AppEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            AppEvent::PathChanged => {
                self.build_page(window, cx);
                let path = self.state.read(cx).path.clone();
                if path.split('?').next() != Some("/") {
                    let mut saved = ui_state::load();
                    saved.last_path = Some(path);
                    ui_state::save(&saved).ok();
                }
                self.state.update(cx, |s, cx| s.reload_runs(cx));
            }
            AppEvent::SettingsChanged => {
                let s = self.state.read(cx);
                let a = s.appearance();
                let failed = s.settings_error.is_some() && s.settings.is_none();
                let loaded = s.settings.is_some();
                apply_appearance(&a, cx);
                if loaded {
                    let mut saved = ui_state::load();
                    saved.appearance = Some(to_json(&a));
                    ui_state::save(&saved).ok();
                }
                if failed && !self.settings_error_shown {
                    self.settings_error_shown = true;
                    toast(
                        cx,
                        ToastInput {
                            text: "Couldn't load settings".into(),
                            kind: ToastKind::Error,
                            action: None,
                        },
                    );
                }
                self.maybe_land(cx);
            }
            AppEvent::ProjectsChanged => {
                self.loads += 1;
                let runs: Vec<(String, RunStatus)> = self
                    .state
                    .read(cx)
                    .runs
                    .iter()
                    .map(|r| (r.id.clone(), r.status))
                    .collect();
                for (id, status) in runs {
                    self.last_status.entry(id).or_insert(status);
                }
                self.maybe_land(cx);
            }
            AppEvent::Msg(Msg::Run(run)) => {
                let before = self.last_status.insert(run.id.clone(), run.status);
                let notice = before
                    .filter(|b| *b != run.status)
                    .and_then(|_| status_notice(run.status));
                let here = self.state.read(cx).path == format!("/runs/{}", run.id);
                if let (Some(notice), false) = (notice, here) {
                    let title: String = first_line(&run.prompt).chars().take(60).collect();
                    let id = run.id.clone();
                    toast(
                        cx,
                        ToastInput {
                            text: format!("{notice}: {title}").into(),
                            kind: if run.status == RunStatus::Failed {
                                ToastKind::Error
                            } else {
                                ToastKind::Info
                            },
                            action: Some((
                                "Open".into(),
                                Rc::new(move |cx| navigate(&format!("/runs/{id}"), cx)),
                            )),
                        },
                    );
                }
            }
            AppEvent::Msg(_) | AppEvent::ConnectedChanged => {}
        }
        cx.notify();
    }

    /// Once, when the app opens on the board and everything has loaded: honour the "Open on" setting.
    fn maybe_land(&mut self, cx: &mut Context<Self>) {
        if self.landed {
            return;
        }
        let s = self.state.read(cx);
        let Some(settings) = &s.settings else { return };
        if self.loads < 2 {
            return;
        }
        self.landed = true;
        if s.path != "/" {
            return;
        }
        let last = ui_state::load().last_path;
        if let Some(to) =
            landing_target(settings.landing_page, &s.projects, &s.runs, last.as_deref())
        {
            navigate(&to, cx);
        }
    }

    fn build_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.state.read(cx).path.clone();
        let view: AnyView = match Route::parse(&path) {
            Route::Board => cx.new(|cx| BoardView::new(window, cx)).into(),
            Route::Project { id, tab, sub } => cx
                .new(|cx| ProjectView::new(id, tab, sub, window, cx))
                .into(),
            Route::Chat {
                project_id,
                chat_id,
            } => cx
                .new(|cx| {
                    ProjectView::new(project_id, Some("chat".into()), Some(chat_id), window, cx)
                })
                .into(),
            Route::Run { id } => cx.new(|cx| RunView::new(id, window, cx)).into(),
            Route::Crew { run } => cx.new(|cx| CrewView::new(run, window, cx)).into(),
            Route::Library { tab, generate } => cx
                .new(|cx| LibraryView::new(tab, generate, window, cx))
                .into(),
            Route::Settings { group } => cx.new(|cx| SettingsView::new(group, window, cx)).into(),
        };
        self.page = Some(view);
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PaletteView::new(window, cx));
        Overlay::open_modal(cx, view.into());
    }
}

/// A sidebar row: icon, label, optional trailing element. `active` shows the accent bar.
fn eid(prefix: &str, id: &str) -> ElementId {
    ElementId::from((SharedString::from(format!("{prefix}-{id}")), 0usize))
}

fn side_item(
    id: impl Into<ElementId>,
    lead: impl IntoElement,
    label: impl Into<SharedString>,
    active: bool,
    sub: bool,
    t: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let (hover_bg, text) = (t.tint_sm, t.text);
    let mut row = div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(9.0))
        .w_full()
        .py(t.pad_y)
        .pr(t.pad_x)
        .pl(if sub { px(28.0) } else { t.pad_x })
        .rounded(t.radius)
        .text_size(if sub { px(13.0) } else { t.font_size })
        .text_color(if active { t.text } else { t.text_dim })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(text));
    if active {
        row = row.bg(t.accent_soft).child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(2.0))
                .bg(t.accent),
        );
    }
    row.child(
        div()
            .flex_none()
            .text_color(if active { t.accent } else { t.text_faint })
            .child(lead),
    )
    .child(div().flex_1().min_w_0().truncate().child(label.into()))
}

impl AppView {
    fn sidebar(&mut self, route: &Route, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = Theme::get(cx).clone();
        let s = self.state.read(cx);
        let runs = s.runs.clone();
        let projects = s.projects.clone();
        let working = working_count(&runs);
        let active_project: Option<String> = match route {
            Route::Project { id, .. } => Some(id.clone()),
            Route::Chat { project_id, .. } => Some(project_id.clone()),
            Route::Run { id } => runs
                .iter()
                .find(|r| &r.id == id)
                .map(|r| r.project_id.clone()),
            _ => None,
        };
        let active_run = match route {
            Route::Run { id } => Some(id.clone()),
            _ => None,
        };
        let go = |path: String| {
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| navigate(&path, cx)
        };
        let kbd = if cfg!(target_os = "macos") {
            "\u{2318}K"
        } else {
            "Ctrl K"
        };
        let (hover_bg, line) = (t.tint_hover, t.border);

        let mut list = div().flex().flex_col().gap(px(4.0));
        list = list
            .child(
                div()
                    .id("side-search")
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .w_full()
                    .mb(px(6.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(t.radius)
                    .border_1()
                    .border_color(line)
                    .bg(t.tint_sm)
                    .text_color(t.text_dim)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)))
                    .child(icon(IconName::Search, 15.0))
                    .child("Search")
                    .child(
                        div()
                            .ml_auto()
                            .text_size(px(11.0))
                            .text_color(t.text_faint)
                            .child(kbd),
                    ),
            )
            .child(
                side_item(
                    "nav-board",
                    icon(IconName::LayoutGrid, 15.0),
                    "Board",
                    *route == Route::Board,
                    false,
                    &t,
                )
                .on_click(go("/".into())),
            )
            .child(
                side_item(
                    "nav-crew",
                    icon(IconName::Orbit, 15.0),
                    "Crew",
                    matches!(route, Route::Crew { .. }),
                    false,
                    &t,
                )
                .when_count(working, &t)
                .on_click(go("/crew".into())),
            )
            .child(
                side_item(
                    "nav-library",
                    icon(IconName::Library, 15.0),
                    "Library",
                    matches!(route, Route::Library { .. }),
                    false,
                    &t,
                )
                .on_click(go("/library".into())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(14.0))
                    .pb(px(4.0))
                    .pl(px(10.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text_faint)
                    .child("PROJECTS")
                    .child(
                        IconButton::new("add-project", IconName::Plus, "Add project")
                            .on_click(crate::views::dialogs::AddProjectDialog::open),
                    ),
            );
        for p in &projects {
            let mine: Vec<&Run> = runs
                .iter()
                .filter(|r| r.project_id == p.id)
                .take(6)
                .collect();
            let is_active = active_project.as_deref() == Some(p.id.as_str());
            let open = project_open(self.collapsed.get(&p.id).copied(), is_active, &mine);
            let pid = p.id.clone();
            let toggle_id = p.id.clone();
            let mut head = div().flex().items_center().child(
                div().flex_1().min_w_0().child(
                    side_item(
                        eid("project", &p.id),
                        icon(
                            if open {
                                IconName::FolderOpen
                            } else {
                                IconName::Folder
                            },
                            15.0,
                        ),
                        p.name.clone(),
                        is_active && matches!(route, Route::Project { .. } | Route::Chat { .. }),
                        false,
                        &t,
                    )
                    .on_click(go(format!("/projects/{pid}"))),
                ),
            );
            if !mine.is_empty() {
                head = head.child(
                    IconButton::new(
                        eid("fold", &p.id),
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        if open { "Collapse" } else { "Expand" },
                    )
                    .size(14.0)
                    .on_click({
                        let this = cx.entity();
                        move |_, cx| {
                            this.update(cx, |v, cx| {
                                v.collapsed.insert(toggle_id.clone(), open);
                                cx.notify();
                            })
                        }
                    }),
                );
            }
            list = list.child(head);
            if open {
                for r in mine {
                    let rid = r.id.clone();
                    let status = r.status;
                    let row = side_item(
                        eid("run", &r.id),
                        status_badge_icon(eid("run-st", &r.id), status, 14.0, &t),
                        first_line(&r.prompt),
                        active_run.as_deref() == Some(r.id.as_str()),
                        true,
                        &t,
                    )
                    .on_click(go(format!("/runs/{rid}")));
                    list = list.child(row);
                }
            }
        }
        if projects.is_empty() {
            list = list
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .py(px(8.0))
                        .child(DryDock { small: true }),
                )
                .child(
                    side_item(
                        "add-first",
                        icon(IconName::Plus, 15.0),
                        "Add your first project",
                        false,
                        false,
                        &t,
                    )
                    .on_click(|_, window, cx| {
                        crate::views::dialogs::AddProjectDialog::open(window, cx)
                    }),
                );
        }
        let pad_top = if cfg!(target_os = "macos") {
            34.0
        } else {
            14.0
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(SIDEBAR_W))
            .h_full()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.border)
            .pt(px(pad_top))
            .pb(px(10.0))
            .px(px(10.0))
            .gap(px(4.0))
            .child(
                div()
                    .id("side-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                side_item(
                    "nav-settings",
                    icon(IconName::Settings, 15.0),
                    "Settings",
                    matches!(route, Route::Settings { .. }),
                    false,
                    &t,
                )
                .on_click(go("/settings".into())),
            )
            .into_any_element()
    }
}

/// Trailing count pill for the Crew row.
trait CountPill: Sized {
    fn when_count(self, n: usize, t: &Theme) -> Self;
}

impl CountPill for gpui::Stateful<gpui::Div> {
    fn when_count(self, n: usize, t: &Theme) -> Self {
        if n == 0 {
            return self;
        }
        self.child(
            div()
                .ml_auto()
                .px(px(7.0))
                .py(px(1.0))
                .rounded_full()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.info)
                .bg(with_alpha(t.info, 0.14))
                .child(n.to_string()),
        )
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let s = self.state.read(cx);
        let title = window_title(s.waiting_count());
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let root = div()
            .id("app")
            .key_context("App")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(t.window)
            .text_color(t.text)
            .font_family(t.font_ui.clone())
            .text_size(t.font_size)
            .line_height(gpui::relative(1.5))
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)),
            )
            .on_action(cx.listener(|_, _: &CloseDialog, _, cx| Overlay::close(cx)))
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrev, window, cx| window.focus_prev(cx));
        let loading = s.settings.is_none() && s.settings_error.is_none();
        if loading {
            return root.child(toast::host(window, cx));
        }
        let route = Route::parse(&s.path);
        let narrow = window.viewport_size().width < px(NARROW);
        let nav_open = s.nav_open;
        let mut sidebar = (!narrow || nav_open).then(|| self.sidebar(&route, cx));
        let page = self.page.clone();
        let state = self.state.clone();
        let (modal, ctx) = cx
            .try_global::<Overlay>()
            .map(|o| (o.modal.clone(), o.context.clone()))
            .unwrap_or((None, None));
        let mut shell = div().flex().size_full();
        if !narrow {
            shell = shell.children(sidebar.take());
        }
        shell = shell.child(
            div()
                .id("main")
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .when_narrow_open(narrow && nav_open, {
                    let state = state.clone();
                    move |cx: &mut App| {
                        state.update(cx, |s, cx| {
                            s.nav_open = false;
                            cx.notify();
                        })
                    }
                })
                .children(page),
        );
        let mut root = root.child(shell);
        if narrow && nav_open {
            root = root
                .child(
                    div()
                        .id("nav-scrim")
                        .absolute()
                        .inset_0()
                        .bg(with_alpha(t.scrim, t.scrim.a * 0.45))
                        .on_mouse_down(MouseButton::Left, {
                            let state = state.clone();
                            move |_, _, cx| {
                                state.update(cx, |s, cx| {
                                    s.nav_open = false;
                                    cx.notify();
                                })
                            }
                        }),
                )
                .children(sidebar.map(|sb| div().absolute().top_0().left_0().bottom_0().child(sb)));
        }
        root.children(modal.map(|m| layer(window, 100, m)))
            .children(ctx.map(|c| layer(window, 110, ContextMenu::new(c.items, c.position))))
            .child(toast::host(window, cx))
    }
}

/// Click-on-main handling for the narrow drawer.
trait NarrowClose: Sized {
    fn when_narrow_open(self, open: bool, close: impl Fn(&mut App) + 'static) -> Self;
}

impl NarrowClose for gpui::Stateful<gpui::Div> {
    fn when_narrow_open(self, open: bool, close: impl Fn(&mut App) + 'static) -> Self {
        if open {
            self.on_click(move |_, _, cx| close(cx))
        } else {
            self
        }
    }
}

/// Page header inside the window: optional icon, title, sub line, action buttons, and the logo at the far right.
#[derive(gpui::IntoElement)]
pub struct Topbar {
    icon: Option<gpui::AnyElement>,
    title: SharedString,
    sub: Option<SharedString>,
    actions: Vec<gpui::AnyElement>,
}

impl Topbar {
    /// A header titled `title`.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Topbar {
            icon: None,
            title: title.into(),
            sub: None,
            actions: Vec::new(),
        }
    }

    /// Icon before the title.
    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    /// Grey text after the title.
    pub fn subtitle(mut self, sub: impl Into<SharedString>) -> Self {
        self.sub = Some(sub.into());
        self
    }

    /// Buttons on the right.
    pub fn actions(mut self, actions: impl IntoIterator<Item = gpui::AnyElement>) -> Self {
        self.actions.extend(actions);
        self
    }

    /// One more button on the right.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl gpui::RenderOnce for Topbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let narrow = window.viewport_size().width < px(NARROW);
        let state = AppState::global(cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .min_h(px(58.0))
            .px(px(18.0))
            .py(px(10.0))
            .pl(px(if narrow && cfg!(target_os = "macos") {
                78.0
            } else {
                18.0
            }))
            .border_b_1()
            .border_color(t.border)
            .window_control_area(WindowControlArea::Drag)
            .when_narrow_menu(narrow, state)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(10.0))
                    .children(self.icon.map(|i| div().flex_none().child(i)))
                    .child(
                        div()
                            .flex_none()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title),
                    )
                    .children(self.sub.map(|s| {
                        div()
                            .min_w(px(40.0))
                            .max_w(gpui::relative(0.4))
                            .truncate()
                            .text_color(t.text_faint)
                            .child(s)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.0))
                    .children(self.actions),
            )
            .child(
                div()
                    .id("topbar-logo")
                    .flex()
                    .flex_none()
                    .items_center()
                    .ml(px(6.0))
                    .cursor_pointer()
                    .on_click(|_, _, cx| navigate("/", cx))
                    .child(Logo::new(24.0)),
            )
    }
}

/// The hamburger button of narrow windows.
trait NarrowMenu: Sized {
    fn when_narrow_menu(self, narrow: bool, state: Entity<AppState>) -> Self;
}

impl NarrowMenu for gpui::Div {
    fn when_narrow_menu(self, narrow: bool, state: Entity<AppState>) -> Self {
        if !narrow {
            return self;
        }
        self.child(
            IconButton::new("topbar-menu", IconName::Menu, "Menu")
                .size(17.0)
                .on_click(move |_, cx| {
                    state.update(cx, |s, cx| {
                        s.nav_open = !s.nav_open;
                        cx.notify();
                    })
                }),
        )
    }
}

/// Bind the app-wide keys. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-k", OpenPalette, None),
        KeyBinding::new("ctrl-k", OpenPalette, None),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-q"
            } else {
                "ctrl-q"
            },
            Quit,
            None,
        ),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrev, None),
        KeyBinding::new("escape", CloseDialog, Some("Modal")),
        KeyBinding::new("escape", CloseMenu, Some("Menu")),
        KeyBinding::new("tab", CloseMenu, Some("Menu")),
        KeyBinding::new("escape", CloseMenu, Some("ContextMenu")),
        KeyBinding::new("tab", CloseMenu, Some("ContextMenu")),
    ]);
    crate::components::input::bind_keys(cx);
}

fn set_menus(cx: &mut App) {
    use crate::components::input::{Copy, Cut, Paste, SelectAll};
    use gpui::{Menu, MenuItem, OsAction};
    cx.set_menus([
        Menu {
            name: "Shipyard".into(),
            items: vec![
                MenuItem::action("Hide Shipyard", Hide),
                MenuItem::separator(),
                MenuItem::action("Quit Shipyard", Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            ],
            disabled: false,
        },
    ]);
}

/// Register fonts, the client, appearance, state, key bindings and menus (everything but the window).
pub fn init(cx: &mut App, port: u16) {
    if let Err(e) = register_fonts(cx) {
        eprintln!("[ui] {e}");
    }
    cx.set_global(Client::new(port));
    let cached = ui_state::load()
        .appearance
        .map(|v| normalize_appearance(&v))
        .unwrap_or_default();
    apply_appearance(&cached, cx);
    AppState::init(cx);
    bind_keys(cx);
    set_menus(cx);
}

/// Open the window against the server on `port` and run the GPUI event loop until the app quits.
pub fn run(port: u16) {
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            init(cx, port);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.on_action(|_: &Hide, cx| cx.hide());
            serve_pick_requests(cx);
            let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(480.0), px(360.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Shipyard".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(point(px(14.0), px(14.0))),
                }),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| cx.new(|cx| AppView::new(window, cx)))
                .detach_and_log_err(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn run(status: &str, invs: &[&str]) -> Run {
        serde_json::from_value(json!({
            "id": "r", "projectId": "p", "prompt": "x", "status": status, "createdAt": "a", "updatedAt": "b",
            "baseBranch": "main", "baseCommit": "c", "branch": "b", "worktree": "w", "artifactsDir": "d",
            "invocations": invs.iter().enumerate().map(|(i, s)| json!({
                "id": format!("a-{i}"), "agent": "a", "model": "m", "label": "l", "status": s, "startedAt": "t"
            })).collect::<Vec<_>>()
        }))
        .expect("run")
    }

    #[test]
    fn notices_only_for_needs_you_ready_and_failed() {
        assert_eq!(
            status_notice(RunStatus::AwaitingApproval),
            Some("Needs you")
        );
        assert_eq!(status_notice(RunStatus::Completed), Some("Ready to merge"));
        assert_eq!(
            status_notice(RunStatus::Failed),
            Some("Stopped with a problem")
        );
        assert_eq!(status_notice(RunStatus::Running), None);
        assert_eq!(status_notice(RunStatus::Cancelled), None);
    }

    #[test]
    fn title_shows_the_waiting_count() {
        assert_eq!(window_title(0), "Shipyard");
        assert_eq!(window_title(3), "(3) Shipyard");
    }

    #[test]
    fn working_counts_running_invocations() {
        let runs = vec![
            run("running", &["running", "done"]),
            run("running", &["running"]),
        ];
        assert_eq!(working_count(&runs), 2);
    }

    #[test]
    fn project_open_defaults_follow_activity_and_user_choice() {
        let busy = run("running", &[]);
        let idle = run("completed", &[]);
        assert!(project_open(None, true, &[]));
        assert!(project_open(None, false, &[&busy]));
        assert!(!project_open(None, false, &[&idle]));
        assert!(!project_open(Some(true), true, &[&busy]));
        assert!(project_open(Some(false), false, &[]));
    }

    #[test]
    fn embedded_assets_cover_the_directory() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let mut count = 0;
        let mut stack = vec![dir.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).expect("read assets").flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if matches!(
                    p.extension().and_then(|x| x.to_str()),
                    Some("svg" | "ttf" | "otf")
                ) {
                    count += 1;
                    let rel = p
                        .strip_prefix(&dir)
                        .expect("prefix")
                        .to_string_lossy()
                        .replace('\\', "/");
                    assert!(
                        embedded::FILES.iter().any(|(f, _)| *f == rel),
                        "{rel} missing from assets/embedded.rs: run assets/gen_embedded.py"
                    );
                }
            }
        }
        assert_eq!(count, embedded::FILES.len());
    }

    #[test]
    fn bundled_icons_resolve_through_the_asset_source() {
        let a = Assets;
        assert!(a.load("icons/menu.svg").expect("load").is_some());
        assert!(a.load("icons/nope.svg").expect("load").is_none());
        assert!(!a.list("fonts").expect("list").is_empty());
    }
}
