//! Global app settings in `orch_home()/settings.json`: which built-in definitions are visible,
//! and whether the first-launch welcome screen has been completed.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::Result;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::coded;
use crate::paths::{orch_home, read_json, write_json};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum LibraryMode {
    #[default]
    Starter,
    Full,
    Empty,
}

impl LibraryMode {
    pub fn as_str(self) -> &'static str {
        match self {
            LibraryMode::Starter => "starter",
            LibraryMode::Full => "full",
            LibraryMode::Empty => "empty",
        }
    }
}

impl FromStr for LibraryMode {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "starter" => Ok(LibraryMode::Starter),
            "full" => Ok(LibraryMode::Full),
            "empty" => Ok(LibraryMode::Empty),
            _ => Err(coded("BAD_REQUEST", "libraryMode must be one of starter, full, empty")),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Graphite,
    Light,
    Dark,
    System,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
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
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FontSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Landing {
    #[default]
    Runs,
    Chat,
    Last,
}

pub const MAX_PARALLEL_RANGE: std::ops::RangeInclusive<u32> = 1..=16;
pub const DEFAULT_MAX_PARALLEL: u32 = 6;

fn default_max_parallel() -> u32 {
    DEFAULT_MAX_PARALLEL
}

fn yes() -> bool {
    true
}

pub const ACCENTS: [&str; 6] = ["silver", "blue", "violet", "green", "orange", "rose"];
/// Optional workflow stages a user may skip by default.
pub const SKIPPABLE_STAGES: [&str; 2] = ["design", "review"];

fn auto() -> String {
    "auto".to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub library_mode: LibraryMode,
    pub onboarding_completed: bool,
    #[serde(default = "auto")]
    pub default_workflow: String,
    #[serde(default)]
    pub models: IndexMap<String, String>,
    #[serde(default)]
    pub skip_stages: Vec<String>,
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
    /// Most agents running at once across all runs (1-16).
    #[serde(default = "default_max_parallel")]
    pub max_parallel_runs: u32,
    /// Ask before deleting or cancelling a run.
    #[serde(default = "yes")]
    pub confirm_destructive: bool,
    #[serde(default)]
    pub landing_page: Landing,
    /// Model for chat, triage and Generate/Edit with AI (opus, sonnet or haiku). Null: fall back to
    /// `models.lead`, then `defaultModel`.
    #[serde(default)]
    pub chat_model: Option<String>,
}

impl Settings {
    pub fn new(library_mode: LibraryMode, onboarding_completed: bool) -> Self {
        Settings {
            library_mode,
            onboarding_completed,
            default_workflow: auto(),
            models: IndexMap::new(),
            skip_stages: Vec::new(),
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

pub fn settings_file(home: &Path) -> PathBuf {
    home.join("settings.json")
}

/// True when `home` holds prior Shipyard state: projects.json, library/ or worktrees/.
/// Ignores settings.json, server.pid, server.log, tmp/ and cache/ (the CLI and checks write these
/// before or around server start, so they don't prove an existing user).
pub fn has_prior_state(home: &Path) -> bool {
    home.join("projects.json").exists() || home.join("library").exists() || home.join("worktrees").exists()
}

/// Read settings.json. A valid file is returned as-is and never rewritten. A missing or corrupt file
/// falls back to {full, true} for an existing user and {starter, false} for a fresh install, and the
/// fallback is persisted. Never panics; writes nothing except settings.json.
pub fn resolve_in(home: &Path) -> Settings {
    if let Some(s) = read_json::<Settings>(&settings_file(home)) {
        return s;
    }
    let s = if has_prior_state(home) {
        Settings::new(LibraryMode::Full, true)
    } else {
        Settings::new(LibraryMode::Starter, false)
    };
    if let Err(e) = write_json(&settings_file(home), &s) {
        eprintln!("[settings] could not write {}: {e}", settings_file(home).display());
    }
    s
}

/// Validate a partial JSON body and return the merged settings. Writes nothing.
pub fn apply_patch(current: Settings, patch: &Value) -> Result<Settings> {
    const KEYS: [&str; 15] = [
        "libraryMode",
        "onboardingCompleted",
        "defaultWorkflow",
        "models",
        "skipStages",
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
        .ok_or_else(|| bad(&format!("nothing to update: send one or more of {}", KEYS.join(", "))))?;
    let mut out = current;
    // Parse an enum value from its lowercase string form via serde.
    fn en<T: serde::de::DeserializeOwned>(v: &Value, msg: &str) -> Result<T> {
        v.as_str()
            .and_then(|s| serde_json::from_value(Value::String(s.to_string())).ok())
            .ok_or_else(|| coded("BAD_REQUEST", msg))
    }
    if let Some(m) = obj.get("libraryMode") {
        out.library_mode = m.as_str().ok_or_else(|| bad("libraryMode must be one of starter, full, empty"))?.parse()?;
    }
    if let Some(d) = obj.get("onboardingCompleted") {
        out.onboarding_completed = d.as_bool().ok_or_else(|| bad("onboardingCompleted must be true or false"))?;
    }
    if let Some(w) = obj.get("defaultWorkflow") {
        let name = w.as_str().map(str::trim).filter(|s| !s.is_empty());
        out.default_workflow = name.ok_or_else(|| bad("defaultWorkflow must be \"auto\" or a workflow name"))?.to_string();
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
    if let Some(s) = obj.get("skipStages") {
        let msg = "skipStages items must be design or review, without duplicates";
        let mut stages: Vec<String> = Vec::new();
        for item in s.as_array().ok_or_else(|| bad(msg))? {
            let id = item.as_str().filter(|id| SKIPPABLE_STAGES.contains(id)).ok_or_else(|| bad(msg))?;
            if stages.iter().any(|x| x == id) {
                return Err(bad(msg));
            }
            stages.push(id.to_string());
        }
        out.skip_stages = stages;
    }
    if let Some(v) = obj.get("theme") {
        out.theme = en(v, "theme must be one of graphite, light, dark, system")?;
    }
    if let Some(v) = obj.get("accent") {
        out.accent = en(v, "accent must be one of silver, blue, violet, green, orange, rose")?;
    }
    if let Some(v) = obj.get("density") {
        out.density = en(v, "density must be one of comfortable, compact")?;
    }
    if let Some(v) = obj.get("fontSize") {
        out.font_size = en(v, "fontSize must be one of small, medium, large")?;
    }
    if let Some(v) = obj.get("reducedMotion") {
        out.reduced_motion = v.as_bool().ok_or_else(|| bad("reducedMotion must be true or false"))?;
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
        let n = v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| MAX_PARALLEL_RANGE.contains(n));
        out.max_parallel_runs = n.ok_or_else(|| bad("maxParallelRuns must be a whole number from 1 to 16"))?;
    }
    if let Some(v) = obj.get("confirmDestructive") {
        out.confirm_destructive = v.as_bool().ok_or_else(|| bad("confirmDestructive must be true or false"))?;
    }
    if let Some(v) = obj.get("landingPage") {
        out.landing_page = en(v, "landingPage must be one of runs, chat, last")?;
    }
    if let Some(v) = obj.get("chatModel") {
        let msg = "chatModel must be one of opus, sonnet, haiku, or null to clear it";
        out.chat_model = match v {
            Value::Null => None,
            Value::String(m) => Some(crate::system_agents::normalize_chat_model(m).ok_or_else(|| bad(msg))?),
            _ => return Err(bad(msg)),
        };
    }
    Ok(out)
}

/// Serializes read-merge-write so two overlapping saves can't lose one patch.
static WRITE_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

pub fn update_in(home: &Path, patch: &Value) -> Result<Settings> {
    let _g = WRITE_LOCK.lock();
    let next = apply_patch(resolve_in(home), patch)?;
    write_json(&settings_file(home), &next)?;
    Ok(next)
}

/// Back to the default mode; onboarding status is left as it is.
pub fn reset_in(home: &Path) -> Result<Settings> {
    let _g = WRITE_LOCK.lock();
    let next = Settings { library_mode: LibraryMode::default(), ..resolve_in(home) };
    write_json(&settings_file(home), &next)?;
    Ok(next)
}

pub fn get() -> Settings {
    resolve_in(orch_home())
}

pub fn update(patch: &Value) -> Result<Settings> {
    update_in(orch_home(), patch)
}

pub fn reset() -> Result<Settings> {
    reset_in(orch_home())
}

/// The settings engine and library code read. Tests get a thread-local override (see `with_settings`),
/// else the defaults with Full mode, and never touch the real orch_home().
#[cfg(not(test))]
pub fn current() -> Settings {
    get()
}

#[cfg(test)]
pub fn current() -> Settings {
    TEST_SETTINGS.with(|s| s.borrow().clone()).unwrap_or_else(|| Settings::new(LibraryMode::Full, true))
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

/// The mode the loaders use. Read on every call, so a switch needs no restart.
#[cfg(not(test))]
pub fn library_mode() -> LibraryMode {
    get().library_mode
}

/// In tests: the thread-local override, else Full. Never touches the real orch_home().
#[cfg(test)]
pub fn library_mode() -> LibraryMode {
    TEST_MODE.with(|m| m.get()).unwrap_or(LibraryMode::Full)
}

#[cfg(test)]
thread_local! {
    static TEST_MODE: std::cell::Cell<Option<LibraryMode>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub fn with_mode<R>(mode: LibraryMode, f: impl FnOnce() -> R) -> R {
    let prev = TEST_MODE.with(|m| m.replace(Some(mode)));
    let out = f();
    TEST_MODE.with(|m| m.set(prev));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn home(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-settings-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[allow(non_snake_case)]
    fn FRESH() -> Settings {
        Settings::new(LibraryMode::Starter, false)
    }
    #[allow(non_snake_case)]
    fn EXISTING() -> Settings {
        Settings::new(LibraryMode::Full, true)
    }

    const NOTHING: &str = "nothing to update: send one or more of libraryMode, onboardingCompleted, defaultWorkflow, models, skipStages, theme, accent, density, fontSize, reducedMotion, defaultModel, maxParallelRuns, confirmDestructive, landingPage, chatModel";

    #[test]
    fn fresh_home_is_starter_and_only_settings_json_is_written() {
        let h = home("fresh");
        assert_eq!(resolve_in(&h), FRESH());
        assert_eq!(entries(&h), ["settings.json"]);
        assert_eq!(resolve_in(&h), FRESH());
        assert_eq!(entries(&h), ["settings.json"]);
        let json = serde_json::to_value(resolve_in(&h)).unwrap();
        assert_eq!(
            json,
            json!({"libraryMode": "starter", "onboardingCompleted": false, "defaultWorkflow": "auto", "models": {}, "skipStages": [],
                   "theme": "graphite", "accent": "silver", "density": "comfortable", "fontSize": "medium", "reducedMotion": false,
                   "defaultModel": null, "maxParallelRuns": 6, "confirmDestructive": true, "landingPage": "runs", "chatModel": null})
        );
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn prior_state_migrates_to_full_and_completed_and_persists() {
        for (tag, setup) in [("proj", "projects.json"), ("lib", "library"), ("wt", "worktrees")] {
            let h = home(&format!("prior-{tag}"));
            if setup == "projects.json" {
                fs::write(h.join(setup), "[]").unwrap();
            } else {
                fs::create_dir_all(h.join(setup)).unwrap();
            }
            assert_eq!(resolve_in(&h), EXISTING(), "{tag}");
            assert_eq!(read_json::<Settings>(&settings_file(&h)), Some(EXISTING()), "{tag} persisted");
            // Projects added later don't change a persisted decision.
            assert_eq!(resolve_in(&h), EXISTING());
            let _ = fs::remove_dir_all(&h);
        }
    }

    #[test]
    fn pid_and_log_files_do_not_count_as_prior_state() {
        let h = home("pid");
        fs::write(h.join("server.pid"), "1").unwrap();
        fs::write(h.join("server.log"), "x").unwrap();
        fs::create_dir_all(h.join("tmp")).unwrap();
        fs::create_dir_all(h.join("cache")).unwrap();
        assert!(!has_prior_state(&h));
        assert_eq!(resolve_in(&h), FRESH());
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn fresh_decision_survives_a_project_added_later() {
        let h = home("later");
        assert_eq!(resolve_in(&h), FRESH());
        fs::write(h.join("projects.json"), "[]").unwrap();
        assert_eq!(resolve_in(&h), FRESH());
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn existing_file_is_never_overwritten_by_migration() {
        let h = home("keep");
        fs::write(h.join("projects.json"), "[]").unwrap();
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

        let h = home("corrupt-prior");
        fs::write(h.join("projects.json"), "[]").unwrap();
        fs::write(settings_file(&h), "{\"libraryMode\":\"bogus\",\"onboardingCompleted\":false}").unwrap();
        assert_eq!(resolve_in(&h), EXISTING());
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn unknown_keys_in_the_file_are_tolerated() {
        let h = home("extra");
        fs::write(settings_file(&h), r#"{"libraryMode":"empty","onboardingCompleted":true,"future":1}"#).unwrap();
        assert_eq!(resolve_in(&h), Settings::new(LibraryMode::Empty, true));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn apply_patch_valid_partials() {
        let s = apply_patch(FRESH(), &json!({"libraryMode": "empty"})).unwrap();
        assert_eq!(s, Settings::new(LibraryMode::Empty, false));
        let s = apply_patch(FRESH(), &json!({"onboardingCompleted": true, "extra": 5})).unwrap();
        assert_eq!(s, Settings::new(LibraryMode::Starter, true));
        let s = apply_patch(FRESH(), &json!({"libraryMode": "full", "onboardingCompleted": true})).unwrap();
        assert_eq!(s, EXISTING());
    }

    #[test]
    fn apply_patch_rejects_bad_input_with_bad_request() {
        let bad = [
            json!({"libraryMode": "everything"}),
            json!({"libraryMode": 3}),
            json!({"libraryMode": null}),
            json!({"onboardingCompleted": "yes"}),
            json!({"onboardingCompleted": 1}),
            json!({}),
            json!({"unknown": true}),
            json!([]),
            json!(null),
            json!("full"),
        ];
        for b in bad {
            let err = apply_patch(FRESH(), &b).unwrap_err();
            assert_eq!(err.downcast_ref::<crate::error::Coded>().map(|c| c.code), Some("BAD_REQUEST"), "{b}");
        }
        assert_eq!(apply_patch(FRESH(), &json!({})).unwrap_err().to_string(), NOTHING);
        assert_eq!(apply_patch(FRESH(), &json!({"onboardingCompleted": "x"})).unwrap_err().to_string(), "onboardingCompleted must be true or false");
    }

    #[test]
    fn update_in_leaves_the_file_unchanged_on_error() {
        let h = home("update-err");
        resolve_in(&h);
        let before = fs::read(settings_file(&h)).unwrap();
        assert!(update_in(&h, &json!({"libraryMode": "nope", "onboardingCompleted": true})).is_err());
        assert!(update_in(&h, &json!({})).is_err());
        assert_eq!(fs::read(settings_file(&h)).unwrap(), before);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn updates_persist_across_a_re_resolve_and_reset_keeps_onboarding() {
        let h = home("persist");
        let s = update_in(&h, &json!({"libraryMode": "empty", "onboardingCompleted": true})).unwrap();
        assert_eq!(s, Settings::new(LibraryMode::Empty, true));
        assert_eq!(resolve_in(&h), s);
        assert_eq!(reset_in(&h).unwrap(), Settings::new(LibraryMode::Starter, true));
        assert_eq!(resolve_in(&h), Settings::new(LibraryMode::Starter, true));
        update_in(&h, &json!({"onboardingCompleted": false})).unwrap();
        assert!(!reset_in(&h).unwrap().onboarding_completed);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn mode_strings_round_trip() {
        for m in [LibraryMode::Starter, LibraryMode::Full, LibraryMode::Empty] {
            assert_eq!(m.as_str().parse::<LibraryMode>().unwrap(), m);
            assert_eq!(serde_json::to_value(m).unwrap(), json!(m.as_str()));
        }
        assert!("Full".parse::<LibraryMode>().is_err());
    }

    #[test]
    fn with_mode_overrides_and_restores() {
        assert_eq!(library_mode(), LibraryMode::Full);
        with_mode(LibraryMode::Empty, || {
            assert_eq!(library_mode(), LibraryMode::Empty);
            with_mode(LibraryMode::Starter, || assert_eq!(library_mode(), LibraryMode::Starter));
            assert_eq!(library_mode(), LibraryMode::Empty);
        });
        assert_eq!(library_mode(), LibraryMode::Full);
    }

    fn bad_request(r: Result<Settings>) -> bool {
        r.unwrap_err().downcast_ref::<crate::error::Coded>().map(|c| c.code) == Some("BAD_REQUEST")
    }

    #[test]
    fn old_two_key_file_loads_with_defaults_and_is_not_rewritten() {
        let h = home("old");
        fs::write(settings_file(&h), r#"{"libraryMode":"empty","onboardingCompleted":true}"#).unwrap();
        let before = fs::read(settings_file(&h)).unwrap();
        assert_eq!(resolve_in(&h), Settings::new(LibraryMode::Empty, true));
        assert_eq!(fs::read(settings_file(&h)).unwrap(), before);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn each_new_field_patches_alone_and_together() {
        let f = FRESH();
        assert_eq!(apply_patch(f.clone(), &json!({"defaultWorkflow": "  bugfix "})).unwrap().default_workflow, "bugfix");
        let m = apply_patch(f.clone(), &json!({"models": {"lead": "haiku", " eng ": " opus "}})).unwrap();
        assert_eq!(m.models.get("lead").map(String::as_str), Some("haiku"));
        assert_eq!(m.models.get("eng").map(String::as_str), Some("opus"));
        let m = apply_patch(m, &json!({"models": {}})).unwrap();
        assert!(m.models.is_empty());
        assert_eq!(apply_patch(f.clone(), &json!({"skipStages": ["design", "review"]})).unwrap().skip_stages, ["design", "review"]);
        assert_eq!(apply_patch(f.clone(), &json!({"theme": "dark"})).unwrap().theme, Theme::Dark);
        assert_eq!(apply_patch(f.clone(), &json!({"accent": "rose"})).unwrap().accent, Accent::Rose);
        assert_eq!(apply_patch(f.clone(), &json!({"theme": "graphite"})).unwrap().theme, Theme::Graphite);
        assert_eq!(apply_patch(f.clone(), &json!({"accent": "silver"})).unwrap().accent, Accent::Silver);
        assert_eq!(apply_patch(f.clone(), &json!({"density": "compact"})).unwrap().density, Density::Compact);
        assert_eq!(apply_patch(f.clone(), &json!({"fontSize": "large"})).unwrap().font_size, FontSize::Large);
        assert!(apply_patch(f.clone(), &json!({"reducedMotion": true})).unwrap().reduced_motion);
        let all = apply_patch(
            f,
            &json!({"theme": "light", "accent": "green", "density": "compact", "fontSize": "small", "reducedMotion": true,
                    "defaultWorkflow": "quick", "skipStages": ["review"], "models": {"lead": "haiku"}, "bogus": 1}),
        )
        .unwrap();
        assert_eq!((all.theme, all.accent, all.density, all.font_size), (Theme::Light, Accent::Green, Density::Compact, FontSize::Small));
        assert_eq!(all.skip_stages, ["review"]);
        assert_eq!(all.default_workflow, "quick");
    }

    #[test]
    fn chat_model_accepts_aliases_and_null_and_old_files_load() {
        let h = home("chatmodel");
        assert_eq!(update_in(&h, &json!({"chatModel": " Haiku "})).unwrap().chat_model.as_deref(), Some("haiku"));
        assert_eq!(resolve_in(&h).chat_model.as_deref(), Some("haiku"));
        assert_eq!(update_in(&h, &json!({"chatModel": "opus"})).unwrap().chat_model.as_deref(), Some("opus"));
        assert_eq!(update_in(&h, &json!({"chatModel": null})).unwrap().chat_model, None);
        assert_eq!(update_in(&h, &json!({"chatModel": "sonnet"})).unwrap().chat_model.as_deref(), Some("sonnet"));
        // an old settings.json: models.lead and no chatModel
        fs::write(
            settings_file(&h),
            r#"{"libraryMode":"full","onboardingCompleted":true,"models":{"lead":"haiku"}}"#,
        )
        .unwrap();
        let s = resolve_in(&h);
        assert_eq!((s.chat_model.clone(), s.models.get("lead").map(String::as_str)), (None, Some("haiku")));
        assert_eq!(crate::system_agents::resolve_chat_model(None, None, &s), "haiku");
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
            json!({"skipStages": ["build"]}),
            json!({"skipStages": ["design", "design"]}),
            json!({"skipStages": "design"}),
            json!({"skipStages": [1]}),
            json!({"models": {"": "haiku"}}),
            json!({"models": {"lead": ""}}),
            json!({"models": {"lead": 5}}),
            json!({"models": []}),
            json!({"defaultWorkflow": ""}),
            json!({"defaultWorkflow": "   "}),
            json!({"defaultWorkflow": 5}),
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
        assert_eq!(update_in(&h, &json!({"bogus": 1})).unwrap_err().to_string(), NOTHING);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn graphite_and_silver_are_defaults_round_trip_and_errors_name_them() {
        let h = home("graphite");
        let d = FRESH();
        assert_eq!((d.theme, d.accent), (Theme::Graphite, Accent::Silver));
        fs::write(settings_file(&h), r#"{"libraryMode":"starter","onboardingCompleted":true}"#).unwrap();
        let s = resolve_in(&h);
        assert_eq!((s.theme, s.accent), (Theme::Graphite, Accent::Silver));
        update_in(&h, &json!({"theme": "dark", "accent": "rose"})).unwrap();
        let s = update_in(&h, &json!({"theme": "graphite", "accent": "silver"})).unwrap();
        assert_eq!(resolve_in(&h), s);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!((v["theme"].as_str(), v["accent"].as_str()), (Some("graphite"), Some("silver")));
        let t = update_in(&h, &json!({"theme": "purple"})).unwrap_err().to_string();
        assert!(t.contains("graphite"), "{t}");
        let a = update_in(&h, &json!({"accent": "pink"})).unwrap_err().to_string();
        assert!(a.contains("silver"), "{a}");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn new_fields_persist_and_reset_keeps_them() {
        let h = home("new-persist");
        let s = update_in(&h, &json!({"libraryMode": "full", "theme": "dark", "accent": "violet", "models": {"lead": "haiku"}, "skipStages": ["design"]})).unwrap();
        assert_eq!(resolve_in(&h), s);
        let r = reset_in(&h).unwrap();
        assert_eq!(r.library_mode, LibraryMode::Starter);
        assert_eq!(Settings { library_mode: LibraryMode::Full, ..r }, s);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn practical_settings_default_validate_and_persist() {
        let h = home("practical");
        // An old file with only the original keys loads with defaults and is not rewritten.
        let old = "{\"libraryMode\":\"full\",\"onboardingCompleted\":true}";
        fs::write(settings_file(&h), old).unwrap();
        let s = resolve_in(&h);
        assert_eq!((s.default_model.clone(), s.max_parallel_runs, s.confirm_destructive, s.landing_page), (None, 6, true, Landing::Runs));
        assert_eq!(fs::read_to_string(settings_file(&h)).unwrap(), old);

        let s = update_in(&h, &json!({"defaultModel": " haiku ", "maxParallelRuns": 16, "confirmDestructive": false, "landingPage": "last"})).unwrap();
        assert_eq!(resolve_in(&h), s);
        assert_eq!((s.default_model.as_deref(), s.max_parallel_runs, s.confirm_destructive, s.landing_page), (Some("haiku"), 16, false, Landing::Last));
        assert_eq!(update_in(&h, &json!({"defaultModel": null})).unwrap().default_model, None);

        let before = fs::read(settings_file(&h)).unwrap();
        for b in [
            json!({"defaultModel": ""}), json!({"defaultModel": 3}),
            json!({"maxParallelRuns": 0}), json!({"maxParallelRuns": 17}), json!({"maxParallelRuns": 2.5}), json!({"maxParallelRuns": "4"}), json!({"maxParallelRuns": -1}),
            json!({"confirmDestructive": "no"}), json!({"landingPage": "home"}), json!({"landingPage": 1}),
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
                    let patch = if n % 2 == 0 { json!({"maxParallelRuns": n}) } else { json!({"models": {format!("a{n}"): "haiku"}}) };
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
        assert_eq!(current(), Settings::new(LibraryMode::Full, true));
        let mut s = FRESH();
        s.default_workflow = "quick".into();
        with_settings(s.clone(), || assert_eq!(current(), s));
        assert_eq!(current().default_workflow, "auto");
    }

    #[test]
    fn accents_match_the_enum() {
        for a in ACCENTS {
            assert!(serde_json::from_value::<Accent>(json!(a)).is_ok());
        }
    }
}
