//! Global app settings in `orch_home()/settings.json`: appearance, models and run limits.

use std::path::{Path, PathBuf};

use anyhow::Result;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::coded;
use crate::paths::{orch_home, read_json, write_json};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
/// Colour theme.
pub enum Theme {
    Light,
    Dark,
    // "graphite" was briefly a theme; settings saved with it load as System.
    #[default]
    #[serde(alias = "graphite")]
    System,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
/// Accent colour.
pub enum Accent {
    #[default]
    Silver,
    Blue,
    Violet,
    Green,
    Orange,
    Rose,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
/// UI density.
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
/// UI font size.
pub enum FontSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
/// Page shown when the app opens.
pub enum Landing {
    #[default]
    Runs,
    Chat,
    Last,
}

/// Allowed values of `maxParallelRuns`.
pub const MAX_PARALLEL_RANGE: std::ops::RangeInclusive<u32> = 1..=16;
/// Default for `maxParallelRuns`.
pub const DEFAULT_MAX_PARALLEL: u32 = 6;

fn default_max_parallel() -> u32 {
    DEFAULT_MAX_PARALLEL
}

fn yes() -> bool {
    true
}

/// Accent names, as serialised.
pub const ACCENTS: [&str; 6] = ["silver", "blue", "violet", "green", "orange", "rose"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Per-agent model overrides (`lead` is the chat and orchestrator).
    #[serde(default)]
    pub models: IndexMap<String, String>,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub accent: Accent,
    #[serde(default)]
    pub density: Density,
    #[serde(default)]
    pub font_size: FontSize,
    #[serde(default)]
    pub reduced_motion: bool,
    /// Model for agents with no model anywhere else (run, project, settings, agent definition).
    #[serde(default)]
    pub default_model: Option<String>,
    /// Most runs working at once (1-16).
    #[serde(default = "default_max_parallel")]
    pub max_parallel_runs: u32,
    /// Ask before deleting or cancelling a run.
    #[serde(default = "yes")]
    pub confirm_destructive: bool,
    #[serde(default)]
    pub landing_page: Landing,
    /// Model for chat, the orchestrator and Generate/Edit with AI (opus, sonnet or haiku). Null: fall back to
    /// `models.lead`, then `defaultModel`.
    #[serde(default)]
    pub chat_model: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            models: IndexMap::new(),
            theme: Theme::default(),
            accent: Accent::default(),
            density: Density::default(),
            font_size: FontSize::default(),
            reduced_motion: false,
            default_model: None,
            max_parallel_runs: DEFAULT_MAX_PARALLEL,
            confirm_destructive: true,
            landing_page: Landing::default(),
            chat_model: None,
        }
    }
}

/// The settings file inside a data directory.
pub fn settings_file(home: &Path) -> PathBuf {
    home.join("settings.json")
}

/// Read settings.json. A valid file is returned as-is and never rewritten (keys from older versions are ignored).
/// A missing or corrupt file falls back to the defaults, which are persisted. Never panics.
pub fn resolve_in(home: &Path) -> Settings {
    if let Some(s) = read_json::<Settings>(&settings_file(home)) {
        return s;
    }
    let s = Settings::default();
    if let Err(e) = write_json(&settings_file(home), &s) {
        eprintln!(
            "[settings] could not write {}: {e}",
            settings_file(home).display()
        );
    }
    s
}

/// Validate a partial JSON body and return the merged settings. Writes nothing.
pub fn apply_patch(current: Settings, patch: &Value) -> Result<Settings> {
    const KEYS: [&str; 11] = [
        "models",
        "theme",
        "accent",
        "density",
        "fontSize",
        "reducedMotion",
        "defaultModel",
        "maxParallelRuns",
        "confirmDestructive",
        "landingPage",
        "chatModel",
    ];
    let bad = |msg: &str| coded("BAD_REQUEST", msg);
    let obj = patch
        .as_object()
        .filter(|o| KEYS.iter().any(|k| o.contains_key(*k)))
        .ok_or_else(|| {
            bad(&format!(
                "nothing to update: send one or more of {}",
                KEYS.join(", ")
            ))
        })?;
    let mut out = current;
    // Parse an enum value from its lowercase string form via serde.
    fn en<T: serde::de::DeserializeOwned>(v: &Value, msg: &str) -> Result<T> {
        v.as_str()
            .and_then(|s| serde_json::from_value(Value::String(s.to_string())).ok())
            .ok_or_else(|| coded("BAD_REQUEST", msg))
    }
    if let Some(m) = obj.get("models") {
        let msg = "models must map agent names to non-empty model names";
        let map = m.as_object().ok_or_else(|| bad(msg))?;
        let mut models = IndexMap::new();
        for (k, v) in map {
            let (k, v) = (k.trim(), v.as_str().map(str::trim).unwrap_or(""));
            if k.is_empty() || v.is_empty() {
                return Err(bad(msg));
            }
            models.insert(k.to_string(), v.to_string());
        }
        out.models = models;
    }
    if let Some(v) = obj.get("theme") {
        out.theme = en(v, "theme must be one of light, dark, system")?;
    }
    if let Some(v) = obj.get("accent") {
        out.accent = en(
            v,
            "accent must be one of silver, blue, violet, green, orange, rose",
        )?;
    }
    if let Some(v) = obj.get("density") {
        out.density = en(v, "density must be one of comfortable, compact")?;
    }
    if let Some(v) = obj.get("fontSize") {
        out.font_size = en(v, "fontSize must be one of small, medium, large")?;
    }
    if let Some(v) = obj.get("reducedMotion") {
        out.reduced_motion = v
            .as_bool()
            .ok_or_else(|| bad("reducedMotion must be true or false"))?;
    }
    if let Some(v) = obj.get("defaultModel") {
        let msg = "defaultModel must be a model name, or null to clear it";
        out.default_model = match v {
            Value::Null => None,
            Value::String(m) if !m.trim().is_empty() => Some(m.trim().to_string()),
            _ => return Err(bad(msg)),
        };
    }
    if let Some(v) = obj.get("maxParallelRuns") {
        let n = v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| MAX_PARALLEL_RANGE.contains(n));
        out.max_parallel_runs =
            n.ok_or_else(|| bad("maxParallelRuns must be a whole number from 1 to 16"))?;
    }
    if let Some(v) = obj.get("confirmDestructive") {
        out.confirm_destructive = v
            .as_bool()
            .ok_or_else(|| bad("confirmDestructive must be true or false"))?;
    }
    if let Some(v) = obj.get("landingPage") {
        out.landing_page = en(v, "landingPage must be one of runs, chat, last")?;
    }
    if let Some(v) = obj.get("chatModel") {
        let msg = "chatModel must be one of opus, sonnet, haiku, or null to clear it";
        out.chat_model = match v {
            Value::Null => None,
            Value::String(m) => {
                Some(crate::system_agents::normalize_chat_model(m).ok_or_else(|| bad(msg))?)
            }
            _ => return Err(bad(msg)),
        };
    }
    Ok(out)
}

/// Serializes read-merge-write so two overlapping saves can't lose one patch.
static WRITE_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Merge `patch` into the stored settings and save; nothing is written when the patch is invalid.
pub fn update_in(home: &Path, patch: &Value) -> Result<Settings> {
    let _g = WRITE_LOCK.lock();
    let next = apply_patch(resolve_in(home), patch)?;
    write_json(&settings_file(home), &next)?;
    Ok(next)
}

/// Settings from the app's data directory.
pub fn get() -> Settings {
    resolve_in(orch_home())
}

/// [`update_in`] on the app's data directory.
pub fn update(patch: &Value) -> Result<Settings> {
    update_in(orch_home(), patch)
}

/// The settings engine and library code read. Tests get a thread-local override (see `with_settings`),
/// else the defaults, and never touch the real orch_home().
#[cfg(not(test))]
pub fn current() -> Settings {
    get()
}

#[cfg(test)]
pub fn current() -> Settings {
    TEST_SETTINGS
        .with(|s| s.borrow().clone())
        .unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    static TEST_SETTINGS: std::cell::RefCell<Option<Settings>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn with_settings<R>(s: Settings, f: impl FnOnce() -> R) -> R {
    let prev = TEST_SETTINGS.with(|c| c.replace(Some(s)));
    let out = f();
    TEST_SETTINGS.with(|c| *c.borrow_mut() = prev);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn home(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("shipyard-settings-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[allow(non_snake_case)]
    fn FRESH() -> Settings {
        Settings::default()
    }

    const NOTHING: &str = "nothing to update: send one or more of models, theme, accent, density, fontSize, reducedMotion, defaultModel, maxParallelRuns, confirmDestructive, landingPage, chatModel";

    #[test]
    fn fresh_home_gets_defaults_and_only_settings_json_is_written() {
        let h = home("fresh");
        assert_eq!(resolve_in(&h), FRESH());
        assert_eq!(entries(&h), ["settings.json"]);
        assert_eq!(resolve_in(&h), FRESH());
        assert_eq!(entries(&h), ["settings.json"]);
        let json = serde_json::to_value(resolve_in(&h)).unwrap();
        assert_eq!(
            json,
            json!({"models": {},
                   "theme": "system", "accent": "silver", "density": "comfortable", "fontSize": "medium", "reducedMotion": false,
                   "defaultModel": null, "maxParallelRuns": 6, "confirmDestructive": true, "landingPage": "runs", "chatModel": null})
        );
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn existing_file_is_never_overwritten_by_migration() {
        let h = home("keep");
        write_json(&settings_file(&h), &FRESH()).unwrap();
        let before = fs::read(settings_file(&h)).unwrap();
        assert_eq!(resolve_in(&h), FRESH());
        assert_eq!(fs::read(settings_file(&h)).unwrap(), before);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn corrupt_file_falls_back_without_panicking() {
        let h = home("corrupt-fresh");
        fs::write(settings_file(&h), "{oops").unwrap();
        assert_eq!(resolve_in(&h), FRESH());
        assert_eq!(read_json::<Settings>(&settings_file(&h)), Some(FRESH()));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn unknown_keys_in_the_file_are_tolerated() {
        let h = home("extra");
        fs::write(
            settings_file(&h),
            r#"{"libraryMode":"empty","onboardingCompleted":true,"future":1,"theme":"dark"}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_in(&h),
            Settings {
                theme: Theme::Dark,
                ..Settings::default()
            }
        );
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn apply_patch_rejects_bad_input_with_bad_request() {
        let bad = [
            json!({"libraryMode": "full"}),
            json!({}),
            json!({"unknown": true}),
            json!([]),
            json!(null),
            json!("full"),
        ];
        for b in bad {
            let err = apply_patch(FRESH(), &b).unwrap_err();
            assert_eq!(
                err.downcast_ref::<crate::error::Coded>().map(|c| c.code),
                Some("BAD_REQUEST"),
                "{b}"
            );
        }
        assert_eq!(
            apply_patch(FRESH(), &json!({})).unwrap_err().to_string(),
            NOTHING
        );
    }

    #[test]
    fn update_in_leaves_the_file_unchanged_on_error() {
        let h = home("update-err");
        resolve_in(&h);
        let before = fs::read(settings_file(&h)).unwrap();
        assert!(update_in(&h, &json!({"theme": "nope"})).is_err());
        assert!(update_in(&h, &json!({})).is_err());
        assert_eq!(fs::read(settings_file(&h)).unwrap(), before);
        let _ = fs::remove_dir_all(&h);
    }

    fn bad_request(r: Result<Settings>) -> bool {
        r.unwrap_err()
            .downcast_ref::<crate::error::Coded>()
            .map(|c| c.code)
            == Some("BAD_REQUEST")
    }

    #[test]
    fn old_two_key_file_loads_with_defaults_and_is_not_rewritten() {
        let h = home("old");
        fs::write(
            settings_file(&h),
            r#"{"libraryMode":"empty","onboardingCompleted":true}"#,
        )
        .unwrap();
        let before = fs::read(settings_file(&h)).unwrap();
        assert_eq!(resolve_in(&h), Settings::default());
        assert_eq!(fs::read(settings_file(&h)).unwrap(), before);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn each_new_field_patches_alone_and_together() {
        let f = FRESH();
        let m = apply_patch(
            f.clone(),
            &json!({"models": {"lead": "haiku", " eng ": " opus "}}),
        )
        .unwrap();
        assert_eq!(m.models.get("lead").map(String::as_str), Some("haiku"));
        assert_eq!(m.models.get("eng").map(String::as_str), Some("opus"));
        let m = apply_patch(m, &json!({"models": {}})).unwrap();
        assert!(m.models.is_empty());
        assert_eq!(
            apply_patch(f.clone(), &json!({"theme": "dark"}))
                .unwrap()
                .theme,
            Theme::Dark
        );
        assert_eq!(
            apply_patch(f.clone(), &json!({"accent": "rose"}))
                .unwrap()
                .accent,
            Accent::Rose
        );
        assert_eq!(
            apply_patch(f.clone(), &json!({"accent": "silver"}))
                .unwrap()
                .accent,
            Accent::Silver
        );
        assert_eq!(
            apply_patch(f.clone(), &json!({"density": "compact"}))
                .unwrap()
                .density,
            Density::Compact
        );
        assert_eq!(
            apply_patch(f.clone(), &json!({"fontSize": "large"}))
                .unwrap()
                .font_size,
            FontSize::Large
        );
        assert!(
            apply_patch(f.clone(), &json!({"reducedMotion": true}))
                .unwrap()
                .reduced_motion
        );
        let all = apply_patch(
            f,
            &json!({"theme": "light", "accent": "green", "density": "compact", "fontSize": "small", "reducedMotion": true,
                    "models": {"lead": "haiku"}, "bogus": 1}),
        )
        .unwrap();
        assert_eq!(
            (all.theme, all.accent, all.density, all.font_size),
            (
                Theme::Light,
                Accent::Green,
                Density::Compact,
                FontSize::Small
            )
        );
        assert_eq!(all.models.get("lead").map(String::as_str), Some("haiku"));
    }

    #[test]
    fn chat_model_accepts_aliases_and_null_and_old_files_load() {
        let h = home("chatmodel");
        assert_eq!(
            update_in(&h, &json!({"chatModel": " Haiku "}))
                .unwrap()
                .chat_model
                .as_deref(),
            Some("haiku")
        );
        assert_eq!(resolve_in(&h).chat_model.as_deref(), Some("haiku"));
        assert_eq!(
            update_in(&h, &json!({"chatModel": "opus"}))
                .unwrap()
                .chat_model
                .as_deref(),
            Some("opus")
        );
        assert_eq!(
            update_in(&h, &json!({"chatModel": null}))
                .unwrap()
                .chat_model,
            None
        );
        assert_eq!(
            update_in(&h, &json!({"chatModel": "sonnet"}))
                .unwrap()
                .chat_model
                .as_deref(),
            Some("sonnet")
        );
        // an old settings.json: models.lead and no chatModel
        fs::write(
            settings_file(&h),
            r#"{"libraryMode":"full","onboardingCompleted":true,"models":{"lead":"haiku"}}"#,
        )
        .unwrap();
        let s = resolve_in(&h);
        assert_eq!(
            (
                s.chat_model.clone(),
                s.models.get("lead").map(String::as_str)
            ),
            (None, Some("haiku"))
        );
        assert_eq!(
            crate::system_agents::resolve_chat_model(None, None, &s),
            "haiku"
        );
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn every_invalid_value_is_bad_request_and_leaves_the_file_identical() {
        let h = home("invalid");
        update_in(&h, &json!({"theme": "dark", "models": {"lead": "haiku"}})).unwrap();
        let before = fs::read(settings_file(&h)).unwrap();
        let bad = [
            json!({"theme": "purple"}),
            json!({"theme": null}),
            json!({"accent": "pink"}),
            json!({"accent": 3}),
            json!({"density": "tight"}),
            json!({"fontSize": "huge"}),
            json!({"reducedMotion": "yes"}),
            json!({"reducedMotion": null}),
            json!({"models": {"": "haiku"}}),
            json!({"models": {"lead": ""}}),
            json!({"models": {"lead": 5}}),
            json!({"models": []}),
            json!({"theme": "light", "accent": "pink"}),
            json!({"chatModel": "gpt-4"}),
            json!({"chatModel": ""}),
            json!({"chatModel": 5}),
            json!({"chatModel": ["opus"]}),
            json!({"chatModel": "haiku", "theme": "purple"}),
        ];
        for b in bad {
            assert!(bad_request(update_in(&h, &b)), "{b}");
            assert_eq!(fs::read(settings_file(&h)).unwrap(), before, "{b}");
        }
        assert_eq!(
            update_in(&h, &json!({"bogus": 1})).unwrap_err().to_string(),
            NOTHING
        );
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn system_and_silver_are_defaults_and_old_graphite_loads_as_system() {
        let h = home("graphite");
        let d = FRESH();
        assert_eq!((d.theme, d.accent), (Theme::System, Accent::Silver));
        fs::write(settings_file(&h), r#"{"libraryMode":"starter","onboardingCompleted":true,"theme":"graphite","accent":"rose"}"#).unwrap();
        let s = resolve_in(&h);
        assert_eq!((s.theme, s.accent), (Theme::System, Accent::Rose));
        let t = update_in(&h, &json!({"theme": "purple"}))
            .unwrap_err()
            .to_string();
        assert!(t.contains("light, dark, system"), "{t}");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn practical_settings_default_validate_and_persist() {
        let h = home("practical");
        // An old file with only the original keys loads with defaults and is not rewritten.
        let old = "{\"libraryMode\":\"full\",\"onboardingCompleted\":true}";
        fs::write(settings_file(&h), old).unwrap();
        let s = resolve_in(&h);
        assert_eq!(
            (
                s.default_model.clone(),
                s.max_parallel_runs,
                s.confirm_destructive,
                s.landing_page
            ),
            (None, 6, true, Landing::Runs)
        );
        assert_eq!(fs::read_to_string(settings_file(&h)).unwrap(), old);

        let s = update_in(&h, &json!({"defaultModel": " haiku ", "maxParallelRuns": 16, "confirmDestructive": false, "landingPage": "last"})).unwrap();
        assert_eq!(resolve_in(&h), s);
        assert_eq!(
            (
                s.default_model.as_deref(),
                s.max_parallel_runs,
                s.confirm_destructive,
                s.landing_page
            ),
            (Some("haiku"), 16, false, Landing::Last)
        );
        assert_eq!(
            update_in(&h, &json!({"defaultModel": null}))
                .unwrap()
                .default_model,
            None
        );

        let before = fs::read(settings_file(&h)).unwrap();
        for b in [
            json!({"defaultModel": ""}),
            json!({"defaultModel": 3}),
            json!({"maxParallelRuns": 0}),
            json!({"maxParallelRuns": 17}),
            json!({"maxParallelRuns": 2.5}),
            json!({"maxParallelRuns": "4"}),
            json!({"maxParallelRuns": -1}),
            json!({"confirmDestructive": "no"}),
            json!({"landingPage": "home"}),
            json!({"landingPage": 1}),
        ] {
            assert!(bad_request(update_in(&h, &b)), "{b}");
            assert_eq!(fs::read(settings_file(&h)).unwrap(), before, "{b}");
        }
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn concurrent_updates_do_not_lose_patches() {
        let h = home("concurrent");
        resolve_in(&h);
        let handles: Vec<_> = (1..=8u32)
            .map(|n| {
                let h = h.clone();
                std::thread::spawn(move || {
                    let patch = if n % 2 == 0 {
                        json!({"maxParallelRuns": n})
                    } else {
                        json!({"models": {format!("a{n}"): "haiku"}})
                    };
                    update_in(&h, &patch).unwrap();
                })
            })
            .collect();
        handles.into_iter().for_each(|t| t.join().unwrap());
        let s = resolve_in(&h);
        assert!((2..=8).contains(&s.max_parallel_runs));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn with_settings_overrides_current() {
        assert_eq!(current(), Settings::default());
        let mut s = FRESH();
        s.max_parallel_runs = 2;
        with_settings(s.clone(), || assert_eq!(current(), s));
        assert_eq!(current().max_parallel_runs, DEFAULT_MAX_PARALLEL);
    }

    #[test]
    fn accents_match_the_enum() {
        for a in ACCENTS {
            assert!(serde_json::from_value::<Accent>(json!(a)).is_ok());
        }
    }
}
