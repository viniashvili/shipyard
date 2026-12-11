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
    /// Solid red for the confirm button of a destructive dialog (the tinted `Danger` reads as disabled
    /// next to `Plain` there).
    DangerSolid,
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
        BtnKind::DangerSolid => {
            let fg = readable_on(t.err, &[gpui::white(), t.accent_fg]);
            (t.err, fg, t.err, with_alpha(t.err, 0.88), fg, t.err)
        }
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

/// WCAG relative luminance of an opaque colour.
fn luminance(c: Hsla) -> f32 {
    let c = c.to_rgb();
    let lin = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio between two colours (1 to 21).
pub fn contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The candidate text colour with the best contrast on `bg`.
pub fn readable_on(bg: Hsla, candidates: &[Hsla]) -> Hsla {
    candidates
        .iter()
        .copied()
        .max_by(|a, b| contrast_ratio(*a, bg).total_cmp(&contrast_ratio(*b, bg)))
        .unwrap_or_else(gpui::white)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::{Accent, Appearance, Density, FontSize, ThemeMode};

    fn theme(mode: ThemeMode) -> Theme {
        Theme::build(
            &Appearance {
                theme: mode,
                accent: Accent::Silver,
                density: Density::Comfortable,
                font_size: FontSize::Medium,
                reduced_motion: false,
            },
            true,
        )
    }

    #[test]
    fn solid_danger_text_is_readable_in_both_themes() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let t = theme(mode);
            let p = btn_palette(&t, BtnKind::DangerSolid);
            assert!(contrast_ratio(p.fg, p.bg) >= 4.5, "{mode:?}");
        }
    }

    #[test]
    fn contrast_ratio_extremes() {
        let r = contrast_ratio(gpui::white(), gpui::black());
        assert!((r - 21.0).abs() < 0.1);
    }
}
