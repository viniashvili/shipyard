//! Global app settings in `orch_home()/settings.json`: which built-in definitions are visible,
//! and whether the first-launch welcome screen has been completed.

use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::Result;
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

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub library_mode: LibraryMode,
    pub onboarding_completed: bool,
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
        Settings { library_mode: LibraryMode::Full, onboarding_completed: true }
    } else {
        Settings { library_mode: LibraryMode::Starter, onboarding_completed: false }
    };
    if let Err(e) = write_json(&settings_file(home), &s) {
        eprintln!("[settings] could not write {}: {e}", settings_file(home).display());
    }
    s
}

/// Validate a partial JSON body and return the merged settings. Writes nothing.
pub fn apply_patch(current: Settings, patch: &Value) -> Result<Settings> {
    let nothing = || coded("BAD_REQUEST", "nothing to update: send libraryMode and/or onboardingCompleted");
    let obj = patch.as_object().ok_or_else(nothing)?;
    let (mode, done) = (obj.get("libraryMode"), obj.get("onboardingCompleted"));
    if mode.is_none() && done.is_none() {
        return Err(nothing());
    }
    let mut out = current;
    if let Some(m) = mode {
        out.library_mode = m.as_str().ok_or_else(|| coded("BAD_REQUEST", "libraryMode must be one of starter, full, empty"))?.parse()?;
    }
    if let Some(d) = done {
        out.onboarding_completed = d.as_bool().ok_or_else(|| coded("BAD_REQUEST", "onboardingCompleted must be true or false"))?;
    }
    Ok(out)
}

pub fn update_in(home: &Path, patch: &Value) -> Result<Settings> {
    let next = apply_patch(resolve_in(home), patch)?;
    write_json(&settings_file(home), &next)?;
    Ok(next)
}

/// Back to the default mode; onboarding status is left as it is.
pub fn reset_in(home: &Path) -> Result<Settings> {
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

    const FRESH: Settings = Settings { library_mode: LibraryMode::Starter, onboarding_completed: false };
    const EXISTING: Settings = Settings { library_mode: LibraryMode::Full, onboarding_completed: true };

    #[test]
    fn fresh_home_is_starter_and_only_settings_json_is_written() {
        let h = home("fresh");
        assert_eq!(resolve_in(&h), FRESH);
        assert_eq!(entries(&h), ["settings.json"]);
        assert_eq!(resolve_in(&h), FRESH);
        assert_eq!(entries(&h), ["settings.json"]);
        let json = serde_json::to_value(resolve_in(&h)).unwrap();
        assert_eq!(json, json!({"libraryMode": "starter", "onboardingCompleted": false}));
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
            assert_eq!(resolve_in(&h), EXISTING, "{tag}");
            assert_eq!(read_json::<Settings>(&settings_file(&h)), Some(EXISTING), "{tag} persisted");
            // Projects added later don't change a persisted decision.
            assert_eq!(resolve_in(&h), EXISTING);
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
        assert_eq!(resolve_in(&h), FRESH);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn fresh_decision_survives_a_project_added_later() {
        let h = home("later");
        assert_eq!(resolve_in(&h), FRESH);
        fs::write(h.join("projects.json"), "[]").unwrap();
        assert_eq!(resolve_in(&h), FRESH);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn existing_file_is_never_overwritten_by_migration() {
        let h = home("keep");
        fs::write(h.join("projects.json"), "[]").unwrap();
        write_json(&settings_file(&h), &FRESH).unwrap();
        let before = fs::read(settings_file(&h)).unwrap();
        assert_eq!(resolve_in(&h), FRESH);
        assert_eq!(fs::read(settings_file(&h)).unwrap(), before);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn corrupt_file_falls_back_without_panicking() {
        let h = home("corrupt-fresh");
        fs::write(settings_file(&h), "{oops").unwrap();
        assert_eq!(resolve_in(&h), FRESH);
        assert_eq!(read_json::<Settings>(&settings_file(&h)), Some(FRESH));
        let _ = fs::remove_dir_all(&h);

        let h = home("corrupt-prior");
        fs::write(h.join("projects.json"), "[]").unwrap();
        fs::write(settings_file(&h), "{\"libraryMode\":\"bogus\",\"onboardingCompleted\":false}").unwrap();
        assert_eq!(resolve_in(&h), EXISTING);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn unknown_keys_in_the_file_are_tolerated() {
        let h = home("extra");
        fs::write(settings_file(&h), r#"{"libraryMode":"empty","onboardingCompleted":true,"future":1}"#).unwrap();
        assert_eq!(resolve_in(&h), Settings { library_mode: LibraryMode::Empty, onboarding_completed: true });
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn apply_patch_valid_partials() {
        let s = apply_patch(FRESH, &json!({"libraryMode": "empty"})).unwrap();
        assert_eq!(s, Settings { library_mode: LibraryMode::Empty, onboarding_completed: false });
        let s = apply_patch(FRESH, &json!({"onboardingCompleted": true, "extra": 5})).unwrap();
        assert_eq!(s, Settings { library_mode: LibraryMode::Starter, onboarding_completed: true });
        let s = apply_patch(FRESH, &json!({"libraryMode": "full", "onboardingCompleted": true})).unwrap();
        assert_eq!(s, EXISTING);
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
            let err = apply_patch(FRESH, &b).unwrap_err();
            assert_eq!(err.downcast_ref::<crate::error::Coded>().map(|c| c.code), Some("BAD_REQUEST"), "{b}");
        }
        assert_eq!(apply_patch(FRESH, &json!({})).unwrap_err().to_string(), "nothing to update: send libraryMode and/or onboardingCompleted");
        assert_eq!(apply_patch(FRESH, &json!({"onboardingCompleted": "x"})).unwrap_err().to_string(), "onboardingCompleted must be true or false");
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
        assert_eq!(s, Settings { library_mode: LibraryMode::Empty, onboarding_completed: true });
        assert_eq!(resolve_in(&h), s);
        assert_eq!(reset_in(&h).unwrap(), Settings { library_mode: LibraryMode::Starter, onboarding_completed: true });
        assert_eq!(resolve_in(&h), Settings { library_mode: LibraryMode::Starter, onboarding_completed: true });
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
}
