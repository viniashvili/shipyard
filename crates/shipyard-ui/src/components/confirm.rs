//! The one confirm dialog ("Discard changes?", "Delete x?", "Are you sure"): title, optional message,
//! right-aligned Cancel and confirm.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
};

use super::modal::{DialogSize, OnClose, Overlay, card, dialog_max_height, scrim};
use crate::app::ConfirmDefault;
use crate::theme::{Theme, with_alpha};
use crate::views::dialogs::btn_text;

use super::ui::BtnKind;

/// What the confirm button does to the user's data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConfirmTone {
    /// Harmless: accent button, Enter confirms.
    #[default]
    Safe,
    /// Destructive: solid red button, Enter does nothing (click or Tab to it).
    Danger,
}

impl ConfirmTone {
    /// Key context of the dialog. Only `Confirm` carries the Enter binding, so Danger never binds it.
    pub fn key_context(self) -> &'static str {
        match self {
            ConfirmTone::Safe => "Modal Confirm",
            ConfirmTone::Danger => "Modal",
        }
    }

    /// Look of the confirm button.
    pub fn button(self) -> BtnKind {
        match self {
            ConfirmTone::Safe => BtnKind::Light,
            ConfirmTone::Danger => BtnKind::DangerSolid,
        }
    }
}

/// Focus handle that lets Esc and Enter reach the dialog as soon as it opens.
struct ConfirmFocus {
    handle: FocusHandle,
    claimed: bool,
}

/// A confirm dialog. It does not close itself: `on_cancel` and `on_confirm` do that.
#[derive(IntoElement)]
pub struct ConfirmDialog {
    title: SharedString,
    message: Option<SharedString>,
    body: Vec<AnyElement>,
    cancel_label: SharedString,
    confirm_label: SharedString,
    confirm_enabled: bool,
    extra_buttons: Vec<AnyElement>,
    tone: ConfirmTone,
    nested: bool,
    on_cancel: OnClose,
    on_confirm: OnClose,
}

impl ConfirmDialog {
    /// A dialog titled `title`; Cancel runs `on_cancel`, the confirm button `on_confirm`.
    pub fn new(title: impl Into<SharedString>, on_cancel: OnClose, on_confirm: OnClose) -> Self {
        ConfirmDialog {
            title: title.into(),
            message: None,
            body: Vec::new(),
            cancel_label: "Cancel".into(),
            confirm_label: "Confirm".into(),
            confirm_enabled: true,
            extra_buttons: Vec::new(),
            tone: ConfirmTone::Safe,
            nested: false,
            on_cancel,
            on_confirm,
        }
    }

    /// The line under the title.
    pub fn message(mut self, message: impl Into<SharedString>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// More body content under the message (notes, details).
    pub fn body(mut self, el: impl IntoElement) -> Self {
        self.body.push(el.into_any_element());
        self
    }

    /// Label of the cancel button (default "Cancel").
    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel_label = label.into();
        self
    }

    /// Label of the confirm button.
    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.confirm_label = label.into();
        self
    }

    /// Grey the confirm button out (a request is running).
    pub fn confirm_enabled(mut self, enabled: bool) -> Self {
        self.confirm_enabled = enabled;
        self
    }

    /// A button between Cancel and the confirm button.
    pub fn extra_button(mut self, button: impl IntoElement) -> Self {
        self.extra_buttons.push(button.into_any_element());
        self
    }

    /// Safe (default) or Danger.
    pub fn tone(mut self, tone: ConfirmTone) -> Self {
        self.tone = tone;
        self
    }

    /// Drawn over an editor dialog: a lighter scrim so the two do not black out the window.
    pub fn nested(mut self, nested: bool) -> Self {
        self.nested = nested;
        self
    }
}

impl RenderOnce for ConfirmDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        let state = window.use_keyed_state("confirm-focus", cx, |_, cx| ConfirmFocus {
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
        let tone = self.tone;
        let (on_cancel, on_ok, on_enter) = (
            self.on_cancel.clone(),
            self.on_confirm.clone(),
            self.on_confirm.clone(),
        );
        let has_body = self.message.is_some() || !self.body.is_empty();
        let max_h = dialog_max_height(window);
        scrim(cx, self.on_cancel.clone())
            .when(self.nested, |d| d.bg(with_alpha(t.scrim, 0.5)))
            .key_context(tone.key_context())
            .track_focus(&handle)
            .when(tone == ConfirmTone::Safe, |d| {
                d.on_action(move |_: &ConfirmDefault, window, cx| on_enter(window, cx))
            })
            .child(
                card(cx, DialogSize::Sm.width(), max_h)
                    .child(
                        div()
                            .flex_none()
                            .px(px(20.0))
                            .pt(px(18.0))
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child(self.title),
                    )
                    .when(has_body, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.0))
                                .px(px(20.0))
                                .pt(px(6.0))
                                .text_size(px(13.0))
                                .text_color(t.text_dim)
                                .children(self.message)
                                .children(self.body),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_end()
                            .gap(px(10.0))
                            .px(px(20.0))
                            .pt(px(20.0))
                            .pb(px(16.0))
                            .child(
                                btn_text(
                                    "confirm-cancel",
                                    self.cancel_label,
                                    BtnKind::Plain,
                                    false,
                                    true,
                                    &t,
                                    move |_, window, cx| on_cancel(window, cx),
                                )
                                .tab_index(0),
                            )
                            .children(self.extra_buttons)
                            .child(
                                btn_text(
                                    "confirm-ok",
                                    self.confirm_label,
                                    tone.button(),
                                    false,
                                    self.confirm_enabled,
                                    &t,
                                    move |_, window, cx| on_ok(window, cx),
                                )
                                .tab_index(0),
                            ),
                    ),
            )
    }
}

/// Ask `question` in a dialog and run `on_confirm` if the user agrees. `confirm_label` names the confirm
/// button (default "Confirm").
pub fn confirm_dialog(
    cx: &mut App,
    question: impl Into<SharedString>,
    confirm_label: Option<SharedString>,
    danger: bool,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let question: SharedString = question.into();
    let label = confirm_label.unwrap_or_else(|| "Confirm".into());
    let on_confirm = Rc::new(on_confirm);
    let view = cx.new(|_| ConfirmHost {
        question,
        label,
        danger,
        on_confirm,
    });
    Overlay::open_modal(cx, view.into());
}

/// The view behind [`confirm_dialog`].
struct ConfirmHost {
    question: SharedString,
    label: SharedString,
    danger: bool,
    on_confirm: OnClose,
}

impl gpui::Render for ConfirmHost {
    fn render(&mut self, _w: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let run = self.on_confirm.clone();
        let cancel: OnClose = Rc::new(|_, cx| Overlay::close(cx));
        let ok: OnClose = Rc::new(move |window, cx| {
            Overlay::close(cx);
            run(window, cx);
        });
        ConfirmDialog::new(self.question.clone(), cancel, ok)
            .confirm_label(self.label.clone())
            .tone(if self.danger {
                ConfirmTone::Danger
            } else {
                ConfirmTone::Safe
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn danger_never_binds_enter() {
        assert!(ConfirmTone::Safe.key_context().contains("Confirm"));
        assert!(!ConfirmTone::Danger.key_context().contains("Confirm"));
        assert_eq!(ConfirmTone::Danger.button(), BtnKind::DangerSolid);
        assert_eq!(ConfirmTone::Safe.button(), BtnKind::Light);
    }
}
