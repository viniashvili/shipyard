//! Add project dialog (`Dialogs.tsx`) and the small form kit the config views share: buttons, notes,
//! hints, fields, switches, checkboxes and a dropdown select. Every colour comes from [`Theme`].

use gpui::prelude::*;
use gpui::{App, SharedString};

use crate::api::ApiError;
use crate::components::toast::{ToastInput, ToastKind, toast};

mod add_project;
mod editor_layout;
mod form;
mod select;

pub use add_project::AddProjectDialog;
pub(crate) use editor_layout::{
    EditorBody, EditorFooter, close_button, editor_columns, foot_hint, footer_hint, header_actions,
    header_button, icon_only, stacked,
};
pub(crate) use form::{
    AppCb, NameCb, btn, btn_text, checkbox, field, field_error, note, run_cb, settings_row,
    soft_group, switch, value_cb,
};
pub(crate) use select::{Select, SelectEvent, SelectOption};

/// Fire a request from outside a view (toast actions) and run `then` with the result.
pub(crate) fn call_app(
    cx: &mut App,
    method: &'static str,
    route: String,
    body: Option<serde_json::Value>,
    then: impl FnOnce(Result<serde_json::Value, ApiError>, &mut App) + 'static,
) {
    let client = cx.global::<crate::api::Client>().clone();
    cx.spawn(async move |cx| {
        let res = cx
            .background_spawn(async move { client.send::<serde_json::Value>(method, &route, body) })
            .await;
        cx.update(|cx| then(res, cx));
    })
    .detach();
}

/// A plain toast.
pub(crate) fn say(cx: &mut App, text: impl Into<SharedString>) {
    toast(
        cx,
        ToastInput {
            text: text.into(),
            kind: ToastKind::Info,
            action: None,
        },
    );
}

/// An error toast.
pub(crate) fn say_err(cx: &mut App, text: impl Into<SharedString>) {
    toast(
        cx,
        ToastInput {
            text: text.into(),
            kind: ToastKind::Error,
            action: None,
        },
    );
}
