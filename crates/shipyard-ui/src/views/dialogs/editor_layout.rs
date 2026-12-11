//! The editor dialog pattern shared by the agent and skill editors: header actions (AI button, "..."
//! menu, close), a two-column body (settings left, big editor right) and a footer with a hint slot.
//! See "Editor dialog pattern" in `docs/gpui-design-standards.md`.

use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, Pixels, Window, div, px};

use super::{btn, btn_text, field_error};
use crate::components::badge::IconButton;
use crate::components::icons::{IconName, icon};
use crate::components::modal::OnClose;
use crate::components::ui::{BtnKind, field_label};
use crate::theme::Theme;

/// Below this dialog width the two columns stack into one scrolling column.
const STACK_BELOW: f32 = 680.0;
/// Below this dialog width the header AI button shows only its icon.
const ICON_ONLY_BELOW: f32 = 520.0;
/// Width of the left (settings) column.
const LEFT_W: f32 = 300.0;

/// Whether an editor dialog of this body width stacks its columns.
pub(crate) fn stacked(width: Pixels) -> bool {
    width < px(STACK_BELOW)
}

/// Whether the header AI button drops its text at this body width.
pub(crate) fn icon_only(width: Pixels) -> bool {
    width < px(ICON_ONLY_BELOW)
}

/// "Fix 2 fields to save" / "Fix 1 field to save".
pub(crate) fn fix_text(count: usize) -> String {
    format!(
        "Fix {count} {} to save",
        if count == 1 { "field" } else { "fields" }
    )
}

/// What the footer's left slot says. The first match wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FootHint {
    /// The server refused the save.
    ServerError(String),
    /// Fields fail validation after a save attempt.
    Fix(usize),
    /// Edits not saved yet.
    Unsaved,
    /// Customising a built-in agent.
    Customize,
    /// Nothing to say.
    Empty,
}

/// Pick the footer's left slot: server error, then field errors, then unsaved changes, then the
/// customize hint.
pub(crate) fn footer_hint(
    server_error: Option<&str>,
    submitted: bool,
    error_count: usize,
    dirty: bool,
    customize: bool,
) -> FootHint {
    if let Some(e) = server_error {
        FootHint::ServerError(e.to_string())
    } else if submitted && error_count > 0 {
        FootHint::Fix(error_count)
    } else if dirty {
        FootHint::Unsaved
    } else if customize {
        FootHint::Customize
    } else {
        FootHint::Empty
    }
}

/// The footer's left slot.
pub(crate) fn foot_hint(t: &Theme, hint: FootHint) -> gpui::Div {
    let quiet = |text: &'static str| div().text_size(px(12.5)).text_color(t.text_dim).child(text);
    match hint {
        FootHint::ServerError(e) => div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.5))
            .text_color(t.err_fg)
            .child(icon(IconName::AlertTriangle, 13.0).flex_none())
            .child(div().min_w_0().line_clamp(2).text_ellipsis().child(e)),
        FootHint::Fix(n) => div().child(field_error(t, fix_text(n))),
        FootHint::Unsaved => quiet("Unsaved changes"),
        FootHint::Customize => quiet("Saving creates your own version"),
        FootHint::Empty => div(),
    }
}

/// The header's button row: put the AI button, the "..." menu and [`close_button`] in it.
pub(crate) fn header_actions() -> gpui::Div {
    div().flex().flex_none().items_center().gap(px(6.0))
}

/// The outlined header button (Edit with AI, Generate with AI, Edit manually).
pub(crate) fn header_button(
    id: &'static str,
    label: &'static str,
    lead: Option<IconName>,
    icon_only: bool,
    t: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    btn(id, BtnKind::Plain, true, true, t)
        .h(px(28.0))
        .on_click(on_click)
        .children(lead.map(|i| icon(i, 13.0)))
        .when(!(icon_only && lead.is_some()), |b| b.child(label))
}

/// The header close "x"; inert while `busy`.
pub(crate) fn close_button(busy: bool, on_close: OnClose) -> IconButton {
    let b = IconButton::new("modal-close", IconName::X, "Close").size(16.0);
    if busy {
        b
    } else {
        b.on_click(move |w, cx| on_close(w, cx))
    }
}

/// Everything the two-column body needs besides its left column.
pub(crate) struct EditorBody {
    /// Caption over the editor ("Prompt", "Instructions").
    pub label: &'static str,
    /// Live count shown right of the caption.
    pub meta: String,
    /// The editor control.
    pub editor: AnyElement,
    /// Validation error under the editor.
    pub error: Option<String>,
    /// Stack the columns ([`stacked`]).
    pub stacked: bool,
    /// Fill the dialog body (a flush modal) instead of sizing to content (an inline page).
    pub fill: bool,
}

/// Narrow left column and big right editor split by a vertical rule; stacked below the breakpoint.
pub(crate) fn editor_columns(
    t: &Theme,
    id: &'static str,
    left: impl IntoElement,
    body: EditorBody,
) -> AnyElement {
    let EditorBody {
        label,
        meta,
        editor,
        error,
        stacked,
        fill,
    } = body;
    let left = div()
        .flex()
        .flex_none()
        .flex_col()
        .gap(px(16.0))
        .px(px(20.0))
        .py(px(16.0))
        .child(left);
    let editor_box = div()
        .flex()
        .flex_col()
        .when(stacked, |d| d.flex_none().h(px(320.0)))
        .when(!stacked, |d| d.flex_1().min_h(px(160.0)))
        .child(editor);
    let right = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .px(px(20.0))
        .py(px(16.0))
        .when(stacked, |d| d.flex_none().w_full())
        .when(!stacked, |d| d.flex_1().min_w_0().h_full())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .child(div().flex_1().child(field_label(t, label)))
                .child(div().text_size(px(12.5)).text_color(t.text_dim).child(meta)),
        )
        .child(editor_box)
        .children(error.map(|e| field_error(t, e)));
    if stacked {
        div()
            .id(id)
            .flex()
            .flex_col()
            .w_full()
            .when(fill, |d| d.size_full().overflow_y_scroll())
            .child(left)
            .child(div().flex_none().h(px(1.0)).w_full().bg(t.border))
            .child(right)
            .into_any_element()
    } else {
        div()
            .flex()
            .size_full()
            .child(
                div()
                    .id((id, 1usize))
                    .flex_none()
                    .w(px(LEFT_W))
                    .h_full()
                    .overflow_y_scroll()
                    .child(left),
            )
            .child(div().flex_none().w(px(1.0)).h_full().bg(t.border))
            .child(right)
            .into_any_element()
    }
}

/// The footer row: hint slot, extra buttons (a danger action), Cancel and the primary Save.
pub(crate) struct EditorFooter<C, S> {
    /// Left slot, from [`foot_hint`].
    pub hint: gpui::Div,
    /// Buttons between the hint and Cancel.
    pub extra: Vec<AnyElement>,
    /// Cancel is disabled while busy.
    pub cancel_enabled: bool,
    /// Primary label ("Save", "Saving…").
    pub save_label: &'static str,
    /// Primary is clickable.
    pub save_enabled: bool,
    /// Cancel handler.
    pub on_cancel: C,
    /// Save handler.
    pub on_save: S,
}

impl<C, S> EditorFooter<C, S>
where
    C: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    S: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    /// Lay the footer out.
    pub fn render(self, t: &Theme) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_1().min_w_0().child(self.hint))
            .children(self.extra)
            .child(btn_text(
                "cancel",
                "Cancel",
                BtnKind::Plain,
                false,
                self.cancel_enabled,
                t,
                self.on_cancel,
            ))
            .child(btn_text(
                "save",
                self.save_label,
                BtnKind::Light,
                false,
                self.save_enabled,
                t,
                self.on_save,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use FootHint::*;

    #[test]
    fn footer_hint_priority() {
        assert_eq!(
            footer_hint(Some("boom"), true, 2, true, true),
            ServerError("boom".into())
        );
        assert_eq!(footer_hint(None, true, 2, true, true), Fix(2));
        assert_eq!(
            footer_hint(None, false, 2, true, true),
            Unsaved,
            "errors show only after a save attempt"
        );
        assert_eq!(footer_hint(None, true, 0, true, true), Unsaved);
        assert_eq!(footer_hint(None, false, 0, false, true), Customize);
        assert_eq!(footer_hint(None, false, 0, false, false), Empty);
        assert_eq!(fix_text(1), "Fix 1 field to save");
        assert_eq!(fix_text(2), "Fix 2 fields to save");
    }

    #[test]
    fn unsaved_hint_only_when_dirty() {
        assert_eq!(footer_hint(None, false, 0, false, false), Empty);
        assert_eq!(footer_hint(None, false, 0, true, false), Unsaved);
    }

    #[test]
    fn breakpoints() {
        assert!(stacked(px(679.0)));
        assert!(!stacked(px(680.0)));
        assert!(icon_only(px(519.0)));
        assert!(!icon_only(px(520.0)));
    }
}
