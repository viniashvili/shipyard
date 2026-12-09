//! Small pure helpers: run list upsert, prompt text, relative times, landing page, UI-state file.

use chrono::{DateTime, Utc};

use crate::types::{LandingPage, ProjectRow, Run};

/// Replace the run with the same id, or put a new one first.
pub fn upsert(list: &mut Vec<Run>, run: Run) {
    match list.iter().position(|r| r.id == run.id) {
        Some(i) => list[i] = run,
        None => list.insert(0, run),
    }
}

/// The text without a code fence wrapping the whole of it.
pub fn unfence(s: &str) -> String {
    let t = s.trim();
    let Some(ch) = t.chars().next().filter(|c| matches!(c, '`' | '~')) else {
        return t.to_string();
    };
    let run = t.chars().take_while(|&c| c == ch).count();
    // The opening fence may give back characters to the info string, like a backtracking regex.
    for n in (3..=run).rev() {
        let fence: String = std::iter::repeat_n(ch, n).collect();
        let Some(nl) = t.find('\n') else { break };
        let rem = &t[nl + 1..];
        if let Some(body) = rem
            .strip_suffix(fence.as_str())
            .and_then(|b| b.strip_suffix('\n'))
        {
            return body.to_string();
        }
    }
    t.to_string()
}

fn is_fence_only(line: &str) -> bool {
    let Some(ch) = line.chars().next().filter(|c| matches!(c, '`' | '~')) else {
        return false;
    };
    line.chars().take_while(|&c| c == ch).count() >= 3 && !line.contains(char::is_whitespace)
}

/// First meaningful line, skipping blank lines and code fences (``` / ~~~).
pub fn first_line(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !is_fence_only(l))
        .unwrap_or("")
        .to_string()
}

fn parse_ts(iso: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// Relative time: `now`, `5m`, `3h`, `2d`. Empty for an unparsable timestamp.
pub fn ago(iso: &str) -> String {
    ago_at(iso, Utc::now())
}

/// [`ago`] against a fixed `now`.
pub fn ago_at(iso: &str, now: DateTime<Utc>) -> String {
    let Some(t) = parse_ts(iso) else {
        return String::new();
    };
    let s = (now - t).num_milliseconds() as f64 / 1000.0;
    if s < 60.0 {
        "now".into()
    } else if s < 3600.0 {
        format!("{}m", (s / 60.0).floor())
    } else if s < 86400.0 {
        format!("{}h", (s / 3600.0).floor())
    } else {
        format!("{}d", (s / 86400.0).floor())
    }
}

/// Elapsed time between two timestamps (`to` defaults to now): `12s` or `3m 5s`.
pub fn duration(from: Option<&str>, to: Option<&str>) -> String {
    duration_at(from, to, Utc::now())
}

/// [`duration`] against a fixed `now`.
pub fn duration_at(from: Option<&str>, to: Option<&str>, now: DateTime<Utc>) -> String {
    let Some(start) = from.filter(|f| !f.is_empty()) else {
        return String::new();
    };
    let Some(start) = parse_ts(start) else {
        return String::new();
    };
    let end = to.and_then(parse_ts).unwrap_or(now);
    let s = ((end - start).num_milliseconds() as f64 / 1000.0).max(0.0);
    if s < 60.0 {
        format!("{}s", s.round())
    } else {
        format!("{}m {}s", (s / 60.0).floor(), (s % 60.0).round())
    }
}

/// Where to go on app open, from the "Open on" setting. `None` = stay on the board.
pub fn landing_target(
    landing: LandingPage,
    projects: &[ProjectRow],
    runs: &[Run],
    last: Option<&str>,
) -> Option<String> {
    match landing {
        LandingPage::Last => last
            .filter(|l| l.starts_with('/') && *l != "/")
            .map(str::to_string),
        LandingPage::Chat => {
            let id = runs
                .iter()
                .find(|r| projects.iter().any(|p| p.id == r.project_id))
                .map(|r| r.project_id.as_str())
                .or_else(|| projects.first().map(|p| p.id.as_str()))?;
            Some(format!("/projects/{id}"))
        }
        LandingPage::Runs => None,
    }
}

/// UI state kept between launches in `$ORCH_HOME/ui-state.json`.
pub mod ui_state {
    use std::path::Path;

    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    /// File name inside the data directory.
    pub const FILE: &str = "ui-state.json";

    /// Last visited path and the appearance cache.
    #[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
    #[serde(rename_all = "camelCase", default)]
    pub struct UiState {
        /// Last visited route, for "Open on: last page".
        pub last_path: Option<String>,
        /// Appearance as last applied (see `appearance::to_json`).
        pub appearance: Option<Value>,
    }

    /// Read the state in `dir`; a missing or invalid file gives the default.
    pub fn load_from(dir: &Path) -> UiState {
        std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Write the state to `dir`, creating it if needed.
    pub fn save_to(dir: &Path, state: &UiState) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let text = serde_json::to_string_pretty(state).map_err(std::io::Error::other)?;
        std::fs::write(dir.join(FILE), text)
    }

    /// [`load_from`] the app data directory.
    pub fn load() -> UiState {
        load_from(crew::paths::orch_home())
    }

    /// [`save_to`] the app data directory.
    pub fn save(state: &UiState) -> std::io::Result<()> {
        save_to(crew::paths::orch_home(), state)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn round_trips_and_ignores_garbage() {
            let dir =
                std::env::temp_dir().join(format!("shipyard-ui-state-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(load_from(&dir), UiState::default());
            let s = UiState {
                last_path: Some("/runs/1".into()),
                appearance: Some(serde_json::json!({"accent": "green"})),
            };
            save_to(&dir, &s).expect("save");
            assert_eq!(load_from(&dir), s);
            std::fs::write(dir.join(FILE), "{nope").expect("write");
            assert_eq!(load_from(&dir), UiState::default());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: &str, project: &str) -> Run {
        serde_json::from_value(serde_json::json!({
            "id": id, "projectId": project, "prompt": "p", "status": "queued", "createdAt": "a", "updatedAt": "b",
            "baseBranch": "main", "baseCommit": "c", "branch": "b", "worktree": "w", "artifactsDir": "d"
        }))
        .expect("run")
    }

    fn project(id: &str) -> ProjectRow {
        ProjectRow {
            id: id.into(),
            name: id.into(),
            path: "/p".into(),
            added_at: "x".into(),
            exists: true,
        }
    }

    const FENCED: &str =
        "```\nAdd search to the products list.\n\n- Backend: filter by status\n```";

    #[test]
    fn first_line_skips_blank_lines_and_code_fences() {
        assert_eq!(first_line(FENCED), "Add search to the products list.");
        assert_eq!(first_line("\n  ~~~md\nTitle\nrest"), "Title");
        assert_eq!(first_line("Plain title\nmore"), "Plain title");
        assert_eq!(first_line("```\n```"), "");
    }

    #[test]
    fn unfence_drops_a_fence_wrapping_the_whole_prompt_only() {
        assert_eq!(
            unfence(FENCED),
            "Add search to the products list.\n\n- Backend: filter by status"
        );
        let inner = "Fix this:\n```\ncode\n```";
        assert_eq!(unfence(inner), inner);
        assert_eq!(unfence("```\n```"), "```\n```");
        assert_eq!(unfence("  plain  "), "plain");
    }

    #[test]
    fn upsert_replaces_or_prepends() {
        let mut l = vec![run("a", "p"), run("b", "p")];
        let mut changed = run("b", "p");
        changed.prompt = "new".into();
        upsert(&mut l, changed);
        assert_eq!((l.len(), l[1].prompt.as_str()), (2, "new"));
        upsert(&mut l, run("c", "p"));
        assert_eq!(
            l.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["c", "a", "b"]
        );
    }

    #[test]
    fn relative_times() {
        let now = parse_ts("2026-01-02T12:00:00Z").expect("now");
        assert_eq!(ago_at("2026-01-02T11:59:30Z", now), "now");
        assert_eq!(ago_at("2026-01-02T11:55:00Z", now), "5m");
        assert_eq!(ago_at("2026-01-02T09:00:00Z", now), "3h");
        assert_eq!(ago_at("2025-12-30T12:00:00Z", now), "3d");
        assert_eq!(ago_at("garbage", now), "");
        assert_eq!(duration_at(Some("2026-01-02T11:59:48Z"), None, now), "12s");
        assert_eq!(
            duration_at(
                Some("2026-01-02T11:56:55Z"),
                Some("2026-01-02T12:00:00Z"),
                now
            ),
            "3m 5s"
        );
        assert_eq!(duration_at(None, None, now), "");
    }

    #[test]
    fn landing_target_follows_the_setting() {
        let ps = [project("p1"), project("p2")];
        let rs = [run("r1", "gone"), run("r2", "p2")];
        assert_eq!(
            landing_target(LandingPage::Runs, &ps, &rs, Some("/crew")),
            None
        );
        assert_eq!(
            landing_target(LandingPage::Last, &ps, &rs, Some("/crew")).as_deref(),
            Some("/crew")
        );
        assert_eq!(landing_target(LandingPage::Last, &ps, &rs, Some("/")), None);
        assert_eq!(
            landing_target(LandingPage::Last, &ps, &rs, Some("crew")),
            None
        );
        assert_eq!(
            landing_target(LandingPage::Chat, &ps, &rs, None).as_deref(),
            Some("/projects/p2")
        );
        assert_eq!(
            landing_target(LandingPage::Chat, &ps, &[], None).as_deref(),
            Some("/projects/p1")
        );
        assert_eq!(landing_target(LandingPage::Chat, &[], &[], None), None);
    }
}
