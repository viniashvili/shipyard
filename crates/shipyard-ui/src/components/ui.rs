//! Small styling helpers shared by the views: button and note palettes, hint and field caption.
//! Each view used to carry its own copy; the output is unchanged.

use gpui::{Div, FontWeight, Hsla, ParentElement, SharedString, Styled, div, px};

use crate::theme::{Theme, with_alpha};

/// Look of a `.btn`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnKind {
    /// `.btn`: tinted, bordered.
    Plain,
    /// `.btn.light`: the primary action (accent fill).
    Light,
    /// `.btn.ghost`: transparent until hovered.
    Ghost,
    /// `.btn.danger`: red.
    Danger,
}

/// Colours of a button: normal and hover state.
#[derive(Clone, Copy, Debug)]
pub struct BtnPalette {
    /// Background.
    pub bg: Hsla,
    /// Text colour.
    pub fg: Hsla,
    /// Border colour.
    pub border: Hsla,
    /// Hover background.
    pub hover_bg: Hsla,
    /// Hover text colour.
    pub hover_fg: Hsla,
    /// Hover border colour.
    pub hover_border: Hsla,
}

/// Colours for a [`BtnKind`].
pub fn btn_palette(t: &Theme, kind: BtnKind) -> BtnPalette {
    let clear = gpui::transparent_black();
    let (bg, fg, border, hover_bg, hover_fg, hover_border) = match kind {
        BtnKind::Plain => (t.tint, t.text, t.border2, t.tint_hover, t.text, t.border2),
        BtnKind::Light => (
            t.accent,
            t.accent_fg,
            t.accent,
            t.accent_hover,
            t.accent_fg,
            t.accent_hover,
        ),
        BtnKind::Ghost => (clear, t.text_dim, clear, t.tint, t.text, clear),
        BtnKind::Danger => (
            with_alpha(t.err, 0.08),
            t.err_fg,
            with_alpha(t.err, 0.4),
            t.err,
            gpui::white(),
            t.err,
        ),
    };
    BtnPalette {
        bg,
        fg,
        border,
        hover_bg,
        hover_fg,
        hover_border,
    }
}

/// Tone of a `.note`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteTone {
    /// Red.
    Bad,
    /// Amber.
    Warn,
    /// Blue.
    Info,
}

/// Colours of a note: base colour, text colour, background alpha and border alpha.
pub fn note_palette(t: &Theme, tone: NoteTone) -> (Hsla, Hsla, f32, f32) {
    match tone {
        NoteTone::Bad => (t.err, t.err_fg, 0.08, 0.3),
        NoteTone::Warn => (t.warn, t.warn_fg, 0.08, 0.3),
        NoteTone::Info => (t.info, t.info_fg, 0.08, 0.25),
    }
}

/// `.hint`: small faint help text.
pub fn hint(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(t.text_faint)
        .child(text.into())
}

/// `.field > span`: caption above a control.
pub fn field_label(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.5))
        .font_weight(FontWeight(550.0))
        .text_color(t.text_dim)
        .child(text.into())
}
