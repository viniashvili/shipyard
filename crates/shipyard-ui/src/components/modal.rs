//! Dialog with Esc to close, and the [`Overlay`] global that hosts dialogs and the context menu.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, FocusHandle, FontWeight, Global,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point, Render, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point, px,
};

use super::badge::{ActionKind, Button, IconButton};
use super::icons::IconName;
use super::menu::MenuItem;
use crate::app::CloseDialog;
use crate::theme::{DIALOG_PAD_X, SCRIM_PAD_X, SCRIM_PAD_Y, Theme};

/// Callback that closes a dialog.
pub type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// Dialog width classes; views pick one instead of hard-coding a width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DialogSize {
    /// 440: confirm, discard, delete and single-field prompts.
    Sm,
    /// 640: short forms.
    #[default]
    Md,
    /// 920: editors, pickers, file and diff viewers.
    Lg,
}

impl DialogSize {
    /// Width in px (the dialog also has `max_w_full`).
    pub fn width(self) -> Pixels {
        px(match self {
            DialogSize::Sm => 440.0,
            DialogSize::Md => 640.0,
            DialogSize::Lg => 920.0,
        })
    }
}

/// A dialog: title, body children, optional footer. Never uses `window.prompt/confirm/alert`.
#[derive(IntoElement)]
pub struct Modal {
    /// Heading.
    pub title: SharedString,
    /// Width class.
    pub size: DialogSize,
    /// Fixed height (`min(86vh, 860px)`) so the dialog does not resize with its content.
    pub tall: bool,
    /// Footer buttons.
    pub footer: Option<AnyElement>,
    /// Body.
    pub children: Vec<AnyElement>,
    /// Called on Esc, the scrim and the close button.
    pub on_close: OnClose,
    /// Quiet label after the title (header of a flush dialog).
    pub tag: Option<SharedString>,
    /// Header buttons; they replace the stock close button, so include one.
    pub actions: Option<AnyElement>,
    /// Ruled header and footer and a body without padding or scrolling: the caller lays out the body.
    pub flush: bool,
}

impl Modal {
    /// A dialog titled `title`.
    pub fn new(title: impl Into<SharedString>, on_close: OnClose) -> Self {
        Modal {
            title: title.into(),
            size: DialogSize::Md,
            tall: false,
            footer: None,
            children: Vec::new(),
            on_close,
            tag: None,
            actions: None,
            flush: false,
        }
    }

    /// A quiet label after the title.
    pub fn tag(mut self, tag: impl Into<SharedString>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// Header buttons, shown instead of the stock close button.
    pub fn actions(mut self, actions: impl IntoElement) -> Self {
        self.actions = Some(actions.into_any_element());
        self
    }

    /// Ruled header and footer and a body that lays itself out (no padding, no scroll).
    pub fn flush(mut self, flush: bool) -> Self {
        self.flush = flush;
        self
    }

    /// The one builder for edit dialogs (agent, skill, prompt editors): large and tall, so they
    /// look identical and do not resize with their content.
    pub fn editor(title: impl Into<SharedString>, on_close: OnClose) -> Self {
        Self::new(title, on_close).size(DialogSize::Lg).tall(true)
    }

    /// Pick the width class (default [`DialogSize::Md`]).
    pub fn size(mut self, size: DialogSize) -> Self {
        self.size = size;
        self
    }

    /// Keep a fixed tall height whatever the content.
    pub fn tall(mut self, tall: bool) -> Self {
        self.tall = tall;
        self
    }

    /// Set the footer.
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
}

impl ParentElement for Modal {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

/// Focus handle that makes Esc reach the dialog even when nothing inside it has focus yet.
struct ModalFocus {
    handle: FocusHandle,
    claimed: bool,
}

/// Paint order of the overlay layers. GPUI paints every `deferred` element in one pass sorted by priority, nested
/// ones included, so a popup inside a dialog must sit above the dialog's layer or the scrim hides and blocks it.
pub const DIALOG_LAYER: usize = 100;
/// Dropdown lists and menus: above dialogs, since they open inside them.
pub const POPUP_LAYER: usize = 105;
/// The right-click menu: above everything.
pub const CONTEXT_MENU_LAYER: usize = 110;

/// Paint `child` in a top-priority layer pinned to the window's top-left and sized to the viewport, so it
/// covers everything and does not depend on where its parent sits in the layout.
pub fn layer(window: &Window, priority: usize, child: impl IntoElement) -> impl IntoElement {
    let vp = window.viewport_size();
    deferred(
        anchored()
            .anchor(gpui::Anchor::TopLeft)
            .position(point(px(0.0), px(0.0)))
            .child(div().w(vp.width).h(vp.height).child(child)),
    )
    .with_priority(priority)
}

/// The dimmed full-window layer dialogs sit in: swallows clicks, closes on a click outside and on Esc.
pub fn scrim(cx: &App, on_close: OnClose) -> gpui::Stateful<gpui::Div> {
    let t = Theme::get(cx);
    let on_esc = on_close.clone();
    div()
        .id("overlay")
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .px(px(SCRIM_PAD_X))
        .py(px(SCRIM_PAD_Y))
        .bg(t.scrim)
        .occlude()
        .key_context("Modal")
        .on_action(move |_: &CloseDialog, window, cx| on_esc(window, cx))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| on_close(window, cx))
}

/// The dialog card: bordered, rounded, shadowed; clicks on it do not reach the scrim.
pub fn card(cx: &App, width: Pixels, max_h: Pixels) -> gpui::Stateful<gpui::Div> {
    let t = Theme::get(cx);
    div()
        .id("dialog")
        .flex()
        .flex_col()
        .w(width)
        .max_w_full()
        .max_h(max_h)
        .overflow_hidden()
        .bg(t.surface)
        .border_1()
        .border_color(t.border)
        .rounded(t.radius + px(3.0))
        .shadow(vec![gpui::BoxShadow {
            color: t.shadow,
            offset: point(px(0.0), px(24.0)),
            blur_radius: px(64.0),
            spread_radius: px(-20.0),
            inset: false,
        }])
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Dialog height cap: `min(86vh, 860px)`.
pub fn dialog_max_height(window: &Window) -> Pixels {
    (window.viewport_size().height * 0.86).min(px(860.0))
}

/// Width of a dialog's card at the current window size: its class width, capped by the window less the
/// scrim padding (the card has `max_w_full`).
pub fn dialog_body_width(window: &Window, size: DialogSize) -> Pixels {
    size.width()
        .min(window.viewport_size().width - px(2.0 * SCRIM_PAD_X))
}

impl RenderOnce for Modal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let state = window.use_keyed_state("modal-focus", cx, |_, cx| ModalFocus {
            handle: cx.focus_handle(),
            claimed: false,
        });
        let handle = state.read(cx).handle.clone();
        if !state.read(cx).claimed {
            state.update(cx, |s, _| s.claimed = true);
            if !handle.contains_focused(window, cx) {
                window.focus(&handle, cx);
            }
        }
        let on_close = self.on_close.clone();
        let on_scrim = self.on_close.clone();
        let on_x = self.on_close.clone();
        let max_h = dialog_max_height(window);
        let tall = self.tall;
        let flush = self.flush;
        div()
            .id("overlay")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(SCRIM_PAD_X))
            .py(px(SCRIM_PAD_Y))
            .bg(t.scrim)
            .occlude()
            .key_context("Modal")
            .track_focus(&handle)
            .on_action(move |_: &CloseDialog, window, cx| on_close(window, cx))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| on_scrim(window, cx))
            .child(
                card(cx, self.size.width(), max_h)
                    .when(tall, |d| d.h(max_h))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(DIALOG_PAD_X))
                            .when(!flush, |d| d.pt(px(18.0)).pb(px(6.0)))
                            .when(flush, |d| {
                                d.py(px(14.0)).border_b_1().border_color(t.border)
                            })
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(flush, |d| d.text_color(t.text))
                                    .child(self.title),
                            )
                            .children(self.tag.map(|tag| {
                                div()
                                    .flex_none()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(t.text_dim)
                                    .child(tag)
                            }))
                            .child(match self.actions {
                                Some(a) => a,
                                None => IconButton::new("modal-close", IconName::X, "Close")
                                    .size(16.0)
                                    .on_click(move |window, cx| on_x(window, cx))
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        div()
                            .id("dialog-body")
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .when(!flush, |d| {
                                d.flex_col()
                                    .gap(px(DIALOG_PAD_X))
                                    .px(px(DIALOG_PAD_X))
                                    .pt(px(12.0))
                                    .pb(px(20.0))
                                    .overflow_y_scroll()
                            })
                            .when(flush, |d| d.flex_col().overflow_hidden())
                            .children(self.children),
                    )
                    .children(self.footer.map(|f| {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(DIALOG_PAD_X))
                            .when(!flush, |d| d.pt(px(14.0)).pb(px(18.0)))
                            .when(flush, |d| {
                                d.py(px(12.0)).border_t_1().border_color(t.border)
                            })
                            .bg(t.surface)
                            .child(div().flex_1().min_w_0().child(f))
                    })),
            )
    }
}

/// A right-click menu waiting to be drawn.
#[derive(Clone)]
pub struct OpenContext {
    /// Entries.
    pub items: Vec<MenuItem>,
    /// Window position of the click.
    pub position: Point<Pixels>,
}

/// The dialog and context menu currently shown above the app. Dialogs and the palette open through it.
#[derive(Default)]
pub struct Overlay {
    /// The open dialog.
    pub modal: Option<AnyView>,
    /// The open context menu.
    pub context: Option<OpenContext>,
}

impl Global for Overlay {}

impl Overlay {
    /// Show `view` as the open dialog.
    pub fn open_modal(cx: &mut App, view: AnyView) {
        let o = cx.default_global::<Overlay>();
        o.modal = Some(view);
        o.context = None;
        cx.refresh_windows();
    }

    /// Close the open dialog.
    pub fn close(cx: &mut App) {
        cx.default_global::<Overlay>().modal = None;
        cx.refresh_windows();
    }

    /// Whether a dialog is open.
    pub fn is_open(cx: &App) -> bool {
        cx.try_global::<Overlay>()
            .is_some_and(|o| o.modal.is_some())
    }

    /// Show a context menu at `position`.
    pub fn open_context(cx: &mut App, items: Vec<MenuItem>, position: Point<Pixels>) {
        cx.default_global::<Overlay>().context = Some(OpenContext { items, position });
        cx.refresh_windows();
    }

    /// Close the context menu.
    pub fn close_context(cx: &mut App) {
        cx.default_global::<Overlay>().context = None;
        cx.refresh_windows();
    }
}

/// The question dialog behind [`confirm_dialog`].
struct ConfirmView {
    question: SharedString,
    danger: bool,
    on_confirm: OnClose,
}

impl Render for ConfirmView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let on_confirm = self.on_confirm.clone();
        let close: OnClose = Rc::new(|_, cx| Overlay::close(cx));
        let cancel = close.clone();
        Modal::new("Are you sure?", close)
            .size(DialogSize::Sm)
            .footer(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(
                        Button::label("confirm-yes", "Confirm")
                            .kind(if self.danger {
                                ActionKind::Danger
                            } else {
                                ActionKind::Primary
                            })
                            .on_click(move |window, cx| {
                                Overlay::close(cx);
                                on_confirm(window, cx);
                            }),
                    )
                    .child(
                        Button::label("confirm-no", "Cancel")
                            .on_click(move |window, cx| cancel(window, cx)),
                    ),
            )
            .child(div().text_size(px(13.5)).child(self.question.clone()))
    }
}

/// Ask `question` in a dialog and run `on_confirm` if the user agrees.
pub fn confirm_dialog(
    cx: &mut App,
    question: impl Into<SharedString>,
    danger: bool,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let view = cx.new(|_| ConfirmView {
        question: question.into(),
        danger,
        on_confirm: Rc::new(on_confirm),
    });
    Overlay::open_modal(cx, view.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popups_paint_above_dialogs_and_below_the_context_menu() {
        // A dropdown inside a dialog is hidden under the dialog's scrim unless its layer is higher.
        const { assert!(DIALOG_LAYER < POPUP_LAYER && POPUP_LAYER < CONTEXT_MENU_LAYER) };
    }

    #[test]
    fn dialog_sizes_are_fixed_widths() {
        assert_eq!(DialogSize::Sm.width(), px(440.0));
        assert_eq!(DialogSize::default().width(), px(640.0));
        assert_eq!(DialogSize::Lg.width(), px(920.0));
    }

    #[test]
    fn editor_dialogs_share_one_size() {
        let close: OnClose = Rc::new(|_, _| {});
        let (a, b) = (
            Modal::editor("Edit agent", close.clone()),
            Modal::editor("New skill", close),
        );
        assert_eq!((a.size, a.tall), (b.size, b.tall));
        assert_eq!((a.size, a.tall), (DialogSize::Lg, true));
    }
}
