//! Design tokens: every value comes from the former web stylesheet (`:root`, `[data-theme]`,
//! `[data-accent]`, `[data-density]`, `[data-font-size]`). Dark is the base, light overrides it.

use gpui::{App, Global, Hsla, Pixels, Rgba, SharedString, px};

use crate::appearance::{Accent, Appearance, Density, FontSize, ThemeMode};

/// Opaque colour from `0xRRGGBB`.
pub fn hex(v: u32) -> Hsla {
    gpui::rgb(v).into()
}

/// Colour from 8-bit channels and an alpha in `0.0..=1.0` (`rgba(r, g, b, a)` in CSS).
pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    }
    .into()
}

/// `color` at `alpha` of its own opacity (CSS `color-mix(in srgb, c N%, transparent)`).
pub fn with_alpha(color: Hsla, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..color }
}

/// Accent colour names with the swatch shown in the Settings picker (same in both themes).
pub const SWATCHES: [(Accent, u32); 6] = [
    (Accent::Silver, 0xc7cad1),
    (Accent::Blue, 0x3b82f6),
    (Accent::Violet, 0x8b5cf6),
    (Accent::Green, 0x22b45e),
    (Accent::Orange, 0xf08a24),
    (Accent::Rose, 0xf0507a),
];

/// The resolved look of the app. Stored as a gpui global; read with [`Theme::get`].
#[derive(Clone, Debug)]
pub struct Theme {
    /// True for the dark palette.
    pub dark: bool,
    /// Page ground (`--ground`).
    pub bg: Hsla,
    /// Window body (`--window`).
    pub window: Hsla,
    /// Sidebar (`--sidebar`).
    pub sidebar: Hsla,
    /// Card surface (`--card`).
    pub surface: Hsla,
    /// Hovered card (`--card-hover`).
    pub surface2: Hsla,
    /// Input background (`--field`).
    pub field: Hsla,
    /// Surface border (`--line`).
    pub border: Hsla,
    /// Control border (`--line-2`).
    pub border2: Hsla,
    /// Primary text.
    pub text: Hsla,
    /// Secondary text (`--text-2`).
    pub text_dim: Hsla,
    /// Tertiary text (`--text-3`).
    pub text_faint: Hsla,
    /// Accent.
    pub accent: Hsla,
    /// Accent at 16% (dark) / 12% (light) alpha.
    pub accent_soft: Hsla,
    /// Accent on hover.
    pub accent_hover: Hsla,
    /// Text on an accent fill (`--on-accent`).
    pub accent_fg: Hsla,
    /// Green (`--green`).
    pub ok: Hsla,
    /// Amber (`--amber`).
    pub warn: Hsla,
    /// Red (`--red`).
    pub err: Hsla,
    /// Running blue (`--run`, = `--blue`).
    pub info: Hsla,
    /// Violet (`--violet`).
    pub violet: Hsla,
    /// Foreground variants for log, diff and note text.
    pub ok_fg: Hsla,
    /// See [`Theme::ok_fg`].
    pub warn_fg: Hsla,
    /// See [`Theme::ok_fg`].
    pub err_fg: Hsla,
    /// See [`Theme::ok_fg`].
    pub info_fg: Hsla,
    /// See [`Theme::ok_fg`].
    pub violet_fg: Hsla,
    /// Muted status set for board and run badges.
    pub st_run: Hsla,
    /// See [`Theme::st_run`].
    pub st_bad: Hsla,
    /// See [`Theme::st_run`].
    pub st_warn: Hsla,
    /// See [`Theme::st_run`].
    pub st_ok: Hsla,
    /// See [`Theme::st_run`].
    pub st_done: Hsla,
    /// See [`Theme::st_run`] (= `text_faint`).
    pub st_idle: Hsla,
    /// Ink tints (`--tint-xs`, `-sm`, plain, `-hover`).
    pub tint_xs: Hsla,
    /// See [`Theme::tint_xs`].
    pub tint_sm: Hsla,
    /// See [`Theme::tint_xs`].
    pub tint: Hsla,
    /// See [`Theme::tint_xs`].
    pub tint_hover: Hsla,
    /// Text selection background.
    pub select: Hsla,
    /// Log background (`--sunken`).
    pub sunken: Hsla,
    /// Code blocks (`--sunken-2`).
    pub sunken2: Hsla,
    /// `--sunken-3`.
    pub sunken3: Hsla,
    /// Scrollbar thumb.
    pub scroll_thumb: Hsla,
    /// Dialog backdrop.
    pub scrim: Hsla,
    /// Shadow colour.
    pub shadow: Hsla,
    /// Switch track when off.
    pub switch_off: Hsla,
    /// Switch knob.
    pub switch_knob: Hsla,
    /// Logo fills: `a`, `b`, `c`, `hull`.
    pub logo: [Hsla; 4],
    /// Agent colours, in the order lead, pm, designer, architect, backend, frontend, engineer, tester, reviewer.
    pub agents: [Hsla; 9],
    /// Fallback agent colours `f1..f7`.
    pub agent_fallback: [Hsla; 7],
    /// Corner radius (`--radius`, 7px).
    pub radius: Pixels,
    /// Density scale: 1.0 comfortable, 0.75 compact (the `--gap` ratio 12/16).
    pub space: f32,
    /// Vertical padding of rows and menu items (`--pad-y`).
    pub pad_y: Pixels,
    /// Horizontal padding (`--pad-x`).
    pub pad_x: Pixels,
    /// Gap between page sections (`--gap`).
    pub gap: Pixels,
    /// Page padding (`--pad-page`).
    pub pad_page: Pixels,
    /// List row padding (`--pad-row`).
    pub pad_row: Pixels,
    /// Button vertical padding (`--pad-btn-y`).
    pub pad_btn_y: Pixels,
    /// Card padding (`--pad-card`).
    pub pad_card: Pixels,
    /// UI font family.
    pub font_ui: SharedString,
    /// Monospace font family.
    pub font_mono: SharedString,
    /// Base font size (`--fs-base`).
    pub font_size: Pixels,
    /// Honour `prefers-reduced-motion`: no animations or hover lift.
    pub reduced_motion: bool,
}

impl Global for Theme {}

/// Horizontal padding of dialog head, body and foot, and the gap between body sections.
pub const DIALOG_PAD_X: f32 = 20.0;
/// Scrim padding around a dialog.
pub const SCRIM_PAD_X: f32 = 16.0;
/// See [`SCRIM_PAD_X`].
pub const SCRIM_PAD_Y: f32 = 24.0;
/// Composer card padding.
pub const COMPOSER_PAD_X: f32 = 14.0;
/// See [`COMPOSER_PAD_X`].
pub const COMPOSER_PAD_Y: f32 = 10.0;
/// Composer input wrapper heights.
pub const COMPOSER_MIN_H: f32 = 44.0;
/// See [`COMPOSER_MIN_H`].
pub const COMPOSER_MAX_H: f32 = 200.0;
/// Composer and chat/run content max width.
pub const CONTENT_MAX_W: f32 = 920.0;
/// Height of the chat pane sub-header (the app topbar is 58).
pub const PANE_HEADER_H: f32 = 36.0;
/// Rows of a prompt, body or skill editor.
pub const EDITOR_ROWS: usize = 20;

/// Agent names with a fixed colour slot (index into [`Theme::agents`] or [`Theme::agent_fallback`]).
enum Slot {
    Main(usize),
    Fallback(usize),
}

fn agent_slot(name: &str) -> Option<Slot> {
    use Slot::{Fallback as F, Main as M};
    Some(match name {
        "orchestrator" => M(0),
        "product-manager" => M(1),
        "designer" => M(2),
        "architect" => M(3),
        "backend-engineer" => M(4),
        "frontend-engineer" => M(5),
        "engineer" => M(6),
        "tester" => M(7),
        "reviewer" => M(8),
        "devops-engineer" | "seo-specialist" => F(5),
        "ux-writer" | "cmo" => F(1),
        "security-reviewer" | "growth-marketer" => F(6),
        "tech-lead" | "cto" => F(0),
        "engineering-manager" | "cfo" => F(2),
        "ceo" => F(3),
        "copywriter" => F(4),
        _ => return None,
    })
}

impl Theme {
    /// Resolve an appearance. `system_dark` decides [`ThemeMode::System`].
    pub fn build(a: &Appearance, system_dark: bool) -> Theme {
        let dark = match a.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_dark,
        };
        let (accent, accent_hover, accent_rgb, on_accent, soft_alpha) =
            accent_colors(a.accent, dark);
        let (compact, ink) = (
            a.density == Density::Compact,
            if dark { (200, 200, 205) } else { (20, 20, 25) },
        );
        let tint = |alpha: f32| rgba(ink.0, ink.1, ink.2, alpha);
        let pad =
            |comfortable: f32, compact_v: f32| px(if compact { compact_v } else { comfortable });
        let mut t = if dark { dark_base() } else { light_base() };
        t.dark = dark;
        t.accent = accent;
        t.accent_hover = accent_hover;
        t.accent_soft = rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, soft_alpha);
        t.accent_fg = on_accent;
        t.tint_xs = tint(0.03);
        t.tint_sm = tint(0.05);
        t.tint = tint(0.07);
        t.tint_hover = tint(0.12);
        t.space = if compact { 0.75 } else { 1.0 };
        t.pad_y = pad(6.0, 4.0);
        t.pad_x = pad(10.0, 8.0);
        t.gap = pad(16.0, 12.0);
        t.pad_page = pad(22.0, 17.0);
        t.pad_row = pad(11.0, 8.0);
        t.pad_btn_y = pad(6.0, 4.0);
        t.pad_card = pad(16.0, 12.0);
        t.font_size = px(match a.font_size {
            FontSize::Small => 12.5,
            FontSize::Medium => 13.5,
            FontSize::Large => 15.0,
        });
        t.reduced_motion = a.reduced_motion;
        t
    }

    /// The current theme global.
    pub fn get(cx: &App) -> &Theme {
        cx.global::<Theme>()
    }

    /// Colour of an agent's icon and badge: fixed for the known agents, else hashed over `f1..f7`.
    pub fn agent_color(&self, name: &str) -> Hsla {
        match agent_slot(name) {
            Some(Slot::Main(i)) => self.agents[i],
            Some(Slot::Fallback(i)) => self.agent_fallback[i],
            None => self.agent_fallback[agent_hash(name) % self.agent_fallback.len()],
        }
    }

    /// Settings accent-picker swatch for `accent`.
    pub fn swatch(&self, accent: Accent) -> Hsla {
        let v = SWATCHES
            .iter()
            .find(|(a, _)| *a == accent)
            .map_or(0xc7cad1, |(_, v)| *v);
        hex(v)
    }
}

/// `h = h * 31 + char` over UTF-16 code units, wrapping at 32 bits (as `icons.tsx` does).
pub fn agent_hash(name: &str) -> usize {
    name.encode_utf16()
        .fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(u32::from(c))) as usize
}

fn accent_colors(a: Accent, dark: bool) -> (Hsla, Hsla, (u8, u8, u8), Hsla, f32) {
    // (accent, hover, rgb of accent for the soft tint)
    let ((c, h), rgb) = if dark {
        match a {
            Accent::Silver => ((0xc7cad1, 0xe1e3e8), (199, 202, 209)),
            Accent::Blue => ((0x6ea8ff, 0x9cc3ff), (110, 168, 255)),
            Accent::Violet => ((0xa78bfa, 0xc4b5fd), (167, 139, 250)),
            Accent::Green => ((0x45d27c, 0x7be3a4), (69, 210, 124)),
            Accent::Orange => ((0xff9f4a, 0xffbd80), (255, 159, 74)),
            Accent::Rose => ((0xff7a9c, 0xffa3ba), (255, 122, 156)),
        }
    } else {
        match a {
            Accent::Silver => ((0x565b66, 0x3f434c), (86, 91, 102)),
            Accent::Blue => ((0x1f5fd6, 0x174fb3), (31, 95, 214)),
            Accent::Violet => ((0x6d3fd9, 0x5a2fc0), (109, 63, 217)),
            Accent::Green => ((0x137a3e, 0x0f6633), (19, 122, 62)),
            Accent::Orange => ((0xb84a00, 0x9c3d00), (184, 74, 0)),
            Accent::Rose => ((0xc71f55, 0xa8143f), (199, 31, 85)),
        }
    };
    let (on, soft) = if dark {
        (0x0b0b0c, 0.16)
    } else {
        (0xffffff, 0.12)
    };
    (hex(c), hex(h), rgb, hex(on), soft)
}

fn dark_base() -> Theme {
    let text_faint = hex(0xa1a1a8);
    Theme {
        dark: true,
        bg: hex(0x0b0b0c),
        window: hex(0x101011),
        sidebar: hex(0x080809),
        surface: hex(0x171718),
        surface2: hex(0x202022),
        field: rgba(200, 200, 205, 0.05),
        border: rgba(200, 200, 205, 0.14),
        border2: rgba(200, 200, 205, 0.26),
        text: hex(0xececed),
        text_dim: hex(0xb2b2b6),
        text_faint,
        accent: hex(0xc7cad1),
        accent_soft: rgba(199, 202, 209, 0.16),
        accent_hover: hex(0xe1e3e8),
        accent_fg: hex(0x0b0b0c),
        ok: hex(0x45d27c),
        warn: hex(0xffd84a),
        err: hex(0xff5470),
        info: hex(0x4fd1e8),
        violet: hex(0xa78bfa),
        ok_fg: hex(0x7be3a4),
        warn_fg: hex(0xffe27a),
        err_fg: hex(0xff9aaa),
        info_fg: hex(0x8fe3f2),
        violet_fg: hex(0xc4b5fd),
        st_run: hex(0x6aa9b8),
        st_bad: hex(0xd17a86),
        st_warn: hex(0xc4a45a),
        st_ok: hex(0x6bb08a),
        st_done: hex(0xa496d4),
        st_idle: text_faint,
        tint_xs: rgba(200, 200, 205, 0.03),
        tint_sm: rgba(200, 200, 205, 0.05),
        tint: rgba(200, 200, 205, 0.07),
        tint_hover: rgba(200, 200, 205, 0.12),
        select: rgba(200, 200, 205, 0.30),
        sunken: rgba(0, 0, 0, 0.35),
        sunken2: rgba(0, 0, 0, 0.30),
        sunken3: rgba(0, 0, 0, 0.18),
        scroll_thumb: rgba(200, 200, 205, 0.18),
        scrim: rgba(4, 4, 5, 0.7),
        shadow: rgba(0, 0, 0, 0.5),
        switch_off: rgba(255, 255, 255, 0.14),
        switch_knob: hex(0xececef),
        logo: [hex(0xd4d4d8), hex(0x4fd1e8), hex(0x45d27c), hex(0xececed)],
        agents: [
            hex(0xf5b740),
            hex(0xf472b6),
            hex(0xc084fc),
            hex(0x5ea3ff),
            hex(0xff8a5c),
            hex(0x38d1c6),
            hex(0xa3e635),
            hex(0x45d27c),
            hex(0xfbbf24),
        ],
        agent_fallback: [
            hex(0x5ea3ff),
            hex(0xf472b6),
            hex(0x45d27c),
            hex(0xf5b740),
            hex(0xa78bfa),
            hex(0x38d1c6),
            hex(0xff8a5c),
        ],
        ..shared()
    }
}

fn light_base() -> Theme {
    let text_faint = hex(0x5c5c66);
    Theme {
        dark: false,
        bg: hex(0xf4f4f6),
        window: hex(0xfafafb),
        sidebar: hex(0xeeeef1),
        surface: hex(0xffffff),
        surface2: hex(0xf0f0f3),
        field: rgba(20, 20, 25, 0.04),
        border: rgba(20, 20, 25, 0.12),
        border2: rgba(20, 20, 25, 0.22),
        text: hex(0x17171a),
        text_dim: hex(0x46464d),
        text_faint,
        accent: hex(0x565b66),
        accent_soft: rgba(86, 91, 102, 0.12),
        accent_hover: hex(0x3f434c),
        accent_fg: hex(0xffffff),
        ok: hex(0x12703a),
        warn: hex(0x8a5a00),
        err: hex(0xc4153a),
        info: hex(0x00657a),
        violet: hex(0x6d44d6),
        ok_fg: hex(0x0d5e30),
        warn_fg: hex(0x6e4800),
        err_fg: hex(0xa50f30),
        info_fg: hex(0x00576a),
        violet_fg: hex(0x5a32c0),
        st_run: hex(0x1d6272),
        st_bad: hex(0xa5384e),
        st_warn: hex(0x77561a),
        st_ok: hex(0x2b6a48),
        st_done: hex(0x5f47ad),
        st_idle: text_faint,
        tint_xs: rgba(20, 20, 25, 0.03),
        tint_sm: rgba(20, 20, 25, 0.05),
        tint: rgba(20, 20, 25, 0.07),
        tint_hover: rgba(20, 20, 25, 0.12),
        select: rgba(20, 20, 25, 0.20),
        sunken: rgba(20, 20, 25, 0.06),
        sunken2: rgba(20, 20, 25, 0.05),
        sunken3: rgba(20, 20, 25, 0.03),
        scroll_thumb: rgba(20, 20, 25, 0.22),
        scrim: rgba(20, 20, 25, 0.4),
        shadow: rgba(20, 20, 25, 0.22),
        switch_off: rgba(20, 20, 25, 0.2),
        switch_knob: hex(0xffffff),
        logo: [hex(0x46464d), hex(0x00657a), hex(0x12703a), hex(0x17171a)],
        agents: [
            hex(0x8a5a00),
            hex(0xb0246f),
            hex(0x7e32c4),
            hex(0x1f5fd6),
            hex(0xb8430f),
            hex(0x0b7a72),
            hex(0x4d7a0a),
            hex(0x12703a),
            hex(0x8f5f00),
        ],
        agent_fallback: [
            hex(0x1f5fd6),
            hex(0xb0246f),
            hex(0x12703a),
            hex(0x8a5a00),
            hex(0x6d44d6),
            hex(0x0b7a72),
            hex(0xb8430f),
        ],
        ..shared()
    }
}

/// Fields that do not differ between the two palettes; `build` overwrites the density-dependent ones.
fn shared() -> Theme {
    let z = Hsla::default();
    Theme {
        dark: true,
        bg: z,
        window: z,
        sidebar: z,
        surface: z,
        surface2: z,
        field: z,
        border: z,
        border2: z,
        text: z,
        text_dim: z,
        text_faint: z,
        accent: z,
        accent_soft: z,
        accent_hover: z,
        accent_fg: z,
        ok: z,
        warn: z,
        err: z,
        info: z,
        violet: z,
        ok_fg: z,
        warn_fg: z,
        err_fg: z,
        info_fg: z,
        violet_fg: z,
        st_run: z,
        st_bad: z,
        st_warn: z,
        st_ok: z,
        st_done: z,
        st_idle: z,
        tint_xs: z,
        tint_sm: z,
        tint: z,
        tint_hover: z,
        select: z,
        sunken: z,
        sunken2: z,
        sunken3: z,
        scroll_thumb: z,
        scrim: z,
        shadow: z,
        switch_off: z,
        switch_knob: z,
        logo: [z; 4],
        agents: [z; 9],
        agent_fallback: [z; 7],
        radius: px(7.0),
        space: 1.0,
        pad_y: px(6.0),
        pad_x: px(10.0),
        gap: px(16.0),
        pad_page: px(22.0),
        pad_row: px(11.0),
        pad_btn_y: px(6.0),
        pad_card: px(16.0),
        font_ui: "Inter".into(),
        font_mono: "JetBrains Mono".into(),
        font_size: px(13.5),
        reduced_motion: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(theme: ThemeMode, accent: Accent, density: Density, font_size: FontSize) -> Theme {
        Theme::build(
            &Appearance {
                theme,
                accent,
                density,
                font_size,
                reduced_motion: false,
            },
            true,
        )
    }

    fn same(a: Hsla, b: Hsla) -> bool {
        let (x, y) = (a.to_rgb(), b.to_rgb());
        (x.r - y.r).abs() < 1e-4
            && (x.g - y.g).abs() < 1e-4
            && (x.b - y.b).abs() < 1e-4
            && (a.a - b.a).abs() < 1e-4
    }

    #[test]
    fn dark_defaults_match_the_css() {
        let t = build(
            ThemeMode::Dark,
            Accent::Silver,
            Density::Comfortable,
            FontSize::Medium,
        );
        assert!(
            same(t.bg, hex(0x0b0b0c))
                && same(t.surface, hex(0x171718))
                && same(t.accent, hex(0xc7cad1))
        );
        assert!(same(t.border, rgba(200, 200, 205, 0.14)));
        assert_eq!(
            (t.pad_page, t.gap, t.pad_card),
            (px(22.0), px(16.0), px(16.0))
        );
        assert_eq!((t.font_size, t.radius), (px(13.5), px(7.0)));
    }

    #[test]
    fn light_overrides_surfaces_text_and_accent() {
        let t = build(
            ThemeMode::Light,
            Accent::Blue,
            Density::Comfortable,
            FontSize::Medium,
        );
        assert!(
            same(t.bg, hex(0xf4f4f6))
                && same(t.text, hex(0x17171a))
                && same(t.err_fg, hex(0xa50f30))
        );
        assert!(same(t.accent, hex(0x1f5fd6)) && same(t.accent_fg, hex(0xffffff)));
        assert!(same(t.accent_soft, rgba(31, 95, 214, 0.12)));
        assert!(same(t.tint, rgba(20, 20, 25, 0.07)) && same(t.select, rgba(20, 20, 25, 0.2)));
        assert!(same(t.agent_color("ceo"), hex(0x8a5a00)));
    }

    #[test]
    fn every_accent_has_both_palettes() {
        for dark in [true, false] {
            for (accent, _) in SWATCHES {
                let t = build(
                    if dark {
                        ThemeMode::Dark
                    } else {
                        ThemeMode::Light
                    },
                    accent,
                    Density::Comfortable,
                    FontSize::Medium,
                );
                assert!(t.accent.a == 1.0 && t.accent_soft.a < 0.2);
                assert!(same(
                    t.accent_fg,
                    hex(if dark { 0x0b0b0c } else { 0xffffff })
                ));
            }
        }
        let t = build(
            ThemeMode::Dark,
            Accent::Rose,
            Density::Comfortable,
            FontSize::Medium,
        );
        assert!(same(t.accent, hex(0xff7a9c)) && same(t.accent_hover, hex(0xffa3ba)));
    }

    #[test]
    fn density_and_font_size_scale() {
        let t = build(
            ThemeMode::Dark,
            Accent::Silver,
            Density::Compact,
            FontSize::Small,
        );
        assert_eq!(
            (t.pad_y, t.pad_x, t.gap, t.pad_page),
            (px(4.0), px(8.0), px(12.0), px(17.0))
        );
        assert_eq!(
            (t.pad_row, t.pad_btn_y, t.pad_card),
            (px(8.0), px(4.0), px(12.0))
        );
        assert_eq!(t.font_size, px(12.5));
        let l = build(
            ThemeMode::Dark,
            Accent::Silver,
            Density::Comfortable,
            FontSize::Large,
        );
        assert_eq!(l.font_size, px(15.0));
    }

    #[test]
    fn system_follows_the_os() {
        let a = Appearance::default();
        assert!(Theme::build(&a, true).dark);
        assert!(!Theme::build(&a, false).dark);
    }

    #[test]
    fn agent_colors_known_and_hashed() {
        let t = build(
            ThemeMode::Dark,
            Accent::Silver,
            Density::Comfortable,
            FontSize::Medium,
        );
        assert!(same(t.agent_color("orchestrator"), hex(0xf5b740)));
        assert!(same(t.agent_color("devops-engineer"), hex(0x38d1c6)));
        // "a" = 97, 97 % 7 = 6 -> f7
        assert_eq!(agent_hash("a"), 97);
        assert!(same(t.agent_color("a"), hex(0xff8a5c)));
        assert!(same(t.agent_color(""), t.agent_fallback[0]));
    }
}
