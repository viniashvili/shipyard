//! Appearance settings: parsing with per-field fallbacks and applying them to the [`Theme`] global.

use gpui::{App, WindowAppearance};
use serde_json::Value;

pub use crew::settings::{Accent, Density, FontSize, Theme as ThemeMode};

use crate::theme::Theme;

/// Accent names in picker order.
pub const ACCENTS: [Accent; 6] = [
    Accent::Silver,
    Accent::Blue,
    Accent::Violet,
    Accent::Green,
    Accent::Orange,
    Accent::Rose,
];

/// The look settings: theme, accent, density, font size, reduced motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Appearance {
    /// Light, dark or follow the OS.
    pub theme: ThemeMode,
    /// Accent colour.
    pub accent: Accent,
    /// Spacing scale.
    pub density: Density,
    /// Base font size.
    pub font_size: FontSize,
    /// Turn animations off.
    pub reduced_motion: bool,
}

fn pick<T: Copy + serde::de::DeserializeOwned>(v: Option<&Value>, fallback: T) -> T {
    v.and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or(fallback)
}

/// Unknown or missing values fall back to the defaults (the removed `graphite` theme included).
pub fn normalize_appearance(v: &Value) -> Appearance {
    let d = Appearance::default();
    let get = |k: &str| v.get(k);
    // "graphite" is an alias of System in crew's Theme; the web UI treated it as unknown, which is also System.
    Appearance {
        theme: pick(get("theme"), d.theme),
        accent: pick(get("accent"), d.accent),
        density: pick(get("density"), d.density),
        font_size: pick(get("fontSize"), d.font_size),
        reduced_motion: get("reducedMotion")
            .and_then(Value::as_bool)
            .unwrap_or(d.reduced_motion),
    }
}

/// True if the OS is in dark mode. `None` (unknown) counts as dark, the app default.
pub fn is_dark(appearance: Option<WindowAppearance>) -> bool {
    !matches!(
        appearance,
        Some(WindowAppearance::Light | WindowAppearance::VibrantLight)
    )
}

/// Build the theme for `a` against the current OS appearance, set it as the global and repaint.
pub fn apply_appearance(a: &Appearance, cx: &mut App) {
    let dark = is_dark(Some(cx.window_appearance()));
    cx.set_global(Theme::build(a, dark));
    cx.refresh_windows();
}

impl From<&crate::types::Settings> for Appearance {
    fn from(s: &crate::types::Settings) -> Self {
        Appearance {
            theme: s.theme,
            accent: s.accent,
            density: s.density,
            font_size: s.font_size,
            reduced_motion: s.reduced_motion,
        }
    }
}

/// The JSON written to the UI-state cache.
pub fn to_json(a: &Appearance) -> Value {
    serde_json::json!({
        "theme": a.theme, "accent": a.accent, "density": a.density,
        "fontSize": a.font_size, "reducedMotion": a.reduced_motion,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn falls_back_to_defaults_for_unknown_values() {
        let bad = json!({ "theme": "neon", "accent": "pink", "density": 1, "fontSize": null, "reducedMotion": "yes" });
        assert_eq!(normalize_appearance(&bad), Appearance::default());
        assert_eq!(normalize_appearance(&Value::Null), Appearance::default());
    }

    #[test]
    fn defaults_to_system_silver_and_drops_graphite() {
        let d = Appearance::default();
        assert_eq!((d.theme, d.accent), (ThemeMode::System, Accent::Silver));
        assert_eq!(
            (d.density, d.font_size),
            (Density::Comfortable, FontSize::Medium)
        );
        for x in [
            json!({}),
            Value::Null,
            json!({ "theme": "purple", "accent": "pink" }),
        ] {
            assert_eq!(normalize_appearance(&x), d);
        }
        let g = normalize_appearance(&json!({ "theme": "graphite", "accent": "rose" }));
        assert_eq!((g.theme, g.accent), (ThemeMode::System, Accent::Rose));
        for (s, t) in [
            ("light", ThemeMode::Light),
            ("dark", ThemeMode::Dark),
            ("system", ThemeMode::System),
        ] {
            assert_eq!(normalize_appearance(&json!({ "theme": s })).theme, t);
        }
        assert_eq!(
            normalize_appearance(&json!({ "accent": "blue" })).accent,
            Accent::Blue
        );
    }

    #[test]
    fn every_field_is_read() {
        let a = normalize_appearance(
            &json!({ "theme": "light", "accent": "rose", "density": "compact", "fontSize": "large", "reducedMotion": true }),
        );
        assert_eq!(
            a,
            Appearance {
                theme: ThemeMode::Light,
                accent: Accent::Rose,
                density: Density::Compact,
                font_size: FontSize::Large,
                reduced_motion: true
            }
        );
    }

    #[test]
    fn round_trips_through_the_cache_json() {
        let a = Appearance {
            theme: ThemeMode::Dark,
            accent: Accent::Green,
            density: Density::Compact,
            font_size: FontSize::Small,
            reduced_motion: true,
        };
        let j = to_json(&a);
        assert_eq!(j["accent"], "green");
        assert_eq!(j["reducedMotion"], true);
        assert_eq!(normalize_appearance(&j), a);
    }

    #[test]
    fn system_resolves_through_the_os_and_defaults_to_dark() {
        let a = Appearance::default();
        assert!(!Theme::build(&a, is_dark(Some(WindowAppearance::Light))).dark);
        assert!(Theme::build(&a, is_dark(Some(WindowAppearance::Dark))).dark);
        assert!(Theme::build(&a, is_dark(None)).dark);
        let explicit = Appearance {
            theme: ThemeMode::Light,
            ..a
        };
        assert!(!Theme::build(&explicit, true).dark);
    }
}
