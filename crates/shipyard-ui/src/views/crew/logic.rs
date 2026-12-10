//! Pure logic of the Crew page: nodes, run states, stamps, the ring layout.

use chrono::{DateTime, FixedOffset, Local};

use crate::components::badge::Tone;
use crate::types::{InvocationStatus, Run, RunStatus};

/// How one called agent is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeState {
    /// An invocation is running.
    Working,
    /// Its last call finished.
    Done,
    /// Its last call failed.
    Failed,
    /// Its last call was cancelled.
    Stopped,
}

/// One agent the run has called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// Agent name.
    pub name: String,
    /// State of its latest call.
    pub state: NodeState,
    /// How many times it was called.
    pub calls: usize,
    /// Label of the running or latest call.
    pub label: String,
    /// What the running call is doing now.
    pub activity: Option<String>,
}

/// Whether the run is working (queued or running).
pub fn is_live(r: &Run) -> bool {
    matches!(r.status, RunStatus::Running | RunStatus::Queued)
}

/// Each agent this run has called, in order of first call, with what it is doing now or last did.
pub fn crew_nodes(run: &Run) -> Vec<Node> {
    let calls: Vec<_> = run
        .invocations
        .iter()
        .filter(|i| !i.agent.is_empty() && i.agent != "orchestrator")
        .collect();
    let mut names: Vec<&str> = Vec::new();
    for c in &calls {
        if !names.contains(&c.agent.as_str()) {
            names.push(&c.agent);
        }
    }
    names
        .into_iter()
        .filter_map(|name| {
            let mine: Vec<_> = calls.iter().filter(|c| c.agent == name).collect();
            let running = mine.iter().find(|c| c.status == InvocationStatus::Running);
            let last = running.or(mine.last())?;
            let state = if running.is_some() {
                NodeState::Working
            } else {
                match last.status {
                    InvocationStatus::Failed => NodeState::Failed,
                    InvocationStatus::Done => NodeState::Done,
                    _ => NodeState::Stopped,
                }
            };
            Some(Node {
                name: name.to_string(),
                state,
                calls: mine.len(),
                label: last.label.clone(),
                activity: running.and_then(|r| r.activity.clone()),
            })
        })
        .collect()
}

/// Runs the list shows: every working run (oldest first), else the most recent run.
pub fn crew_runs(runs: &[Run]) -> Vec<Run> {
    let mut sorted: Vec<Run> = runs.to_vec();
    sorted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut live: Vec<Run> = sorted.iter().filter(|r| is_live(r)).cloned().collect();
    live.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    if live.is_empty() {
        sorted.into_iter().take(1).collect()
    } else {
        live
    }
}

/// The short "what is happening now" line of a run.
pub fn crew_doing(run: &Run) -> Option<String> {
    if !is_live(run) {
        return None;
    }
    let working = crew_nodes(run)
        .iter()
        .filter(|n| n.state == NodeState::Working)
        .count();
    Some(if working > 0 {
        format!(
            "{working} agent{} working",
            if working == 1 { "" } else { "s" }
        )
    } else if run.status == RunStatus::Queued {
        "Waiting to start".to_string()
    } else {
        "Orchestrator is planning".to_string()
    })
}

/// Topbar subtitle: how many runs are working.
pub fn crew_subtitle(runs: &[Run]) -> String {
    let live = runs.iter().filter(|r| is_live(r)).count();
    if live > 0 {
        format!("{live} working")
    } else {
        "nothing working".to_string()
    }
}

/// Path-like words shortened to their last segment: `/a/b/c.ts` to `c.ts`.
///
/// Mirrors the web regex `(?:\/[^\s/]+)+\/([^\s/]+)`: a chain of two or more `/segment` parts is replaced by
/// its last segment; a single `/segment` stays.
pub fn shorten(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let seg = |mut j: usize| -> usize {
        let start = j;
        while j < chars.len() && chars[j] != '/' && !chars[j].is_whitespace() {
            j += 1;
        }
        j - start
    };
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '/' {
            let mut j = i;
            let mut segs: Vec<(usize, usize)> = Vec::new();
            while j < chars.len() && chars[j] == '/' {
                let n = seg(j + 1);
                if n == 0 {
                    break;
                }
                segs.push((j + 1, j + 1 + n));
                j += 1 + n;
            }
            if segs.len() >= 2 {
                if let Some(&(a, b)) = segs.last() {
                    out.extend(&chars[a..b]);
                }
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Centre of node `k` of `n` on an ellipse filling a `w` x `h` stage; the first agent sits at the top.
pub fn star_point(k: usize, n: usize, w: f32, h: f32) -> (f32, f32) {
    let a = 2.0 * std::f32::consts::PI * k as f32 / n.max(1) as f32 - std::f32::consts::FRAC_PI_2;
    (w * (0.5 + 0.38 * a.cos()), h * (0.5 + 0.44 * a.sin()))
}

/// Label and tone of a run's badge (`runState` in `icons.tsx`).
pub fn run_state(status: RunStatus, merged: bool) -> (&'static str, Tone) {
    match status {
        RunStatus::Queued | RunStatus::Running => ("Working", Tone::Run),
        RunStatus::AwaitingApproval => ("Has a question", Tone::Warn),
        RunStatus::Failed => ("Failed", Tone::Bad),
        RunStatus::Interrupted => ("Interrupted", Tone::Warn),
        RunStatus::Completed if merged => ("Merged", Tone::Accent),
        RunStatus::Completed => ("Ready to merge", Tone::Ok),
        RunStatus::Cancelled => ("Cancelled", Tone::Muted),
    }
}

pub(super) fn node_status(state: NodeState) -> RunStatus {
    match state {
        NodeState::Working => RunStatus::Running,
        NodeState::Done => RunStatus::Completed,
        NodeState::Failed => RunStatus::Failed,
        NodeState::Stopped => RunStatus::Cancelled,
    }
}

/// `new Date(iso).toLocaleString()` in `en-US` style, from a parsed time.
pub fn format_stamp(dt: &DateTime<FixedOffset>) -> String {
    dt.format("%-m/%-d/%Y, %-I:%M:%S %p").to_string()
}

/// A timestamp in local time; the raw text if it does not parse.
pub fn local_stamp(iso: &str) -> String {
    DateTime::parse_from_rfc3339(iso).map_or_else(
        |_| iso.to_string(),
        |d| format_stamp(&d.with_timezone(&Local).fixed_offset()),
    )
}

/// The centre node's second line.
pub fn center_text(run: &Run, orchestrator_activity: Option<&str>) -> String {
    if is_live(run) {
        shorten(orchestrator_activity.unwrap_or("Thinking…"))
    } else if run.status == RunStatus::Completed {
        "Done".to_string()
    } else {
        format!("{:?}", run.status)
            .chars()
            .enumerate()
            .flat_map(|(i, c)| {
                if c.is_uppercase() && i > 0 {
                    vec!['_', c.to_ascii_lowercase()]
                } else {
                    vec![c.to_ascii_lowercase()]
                }
            })
            .collect::<String>()
            .replace('_', " ")
    }
}

/// Changes whenever a run appears or changes status (the Latest list refetches then).
pub(super) fn runs_key(runs: &[Run]) -> String {
    runs.iter()
        .map(|r| format!("{}{:?}", r.id, r.status))
        .collect::<Vec<_>>()
        .join(",")
}

/// `backend-engineer` to `Backend Engineer`.
pub(super) fn agent_label(name: &str) -> String {
    name.split('-')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Invocation;

    fn inv(
        agent: &str,
        status: InvocationStatus,
        label: &str,
        activity: Option<&str>,
    ) -> Invocation {
        serde_json::from_value(serde_json::json!({
            "id": format!("i-{agent}-{label}"),
            "agent": agent,
            "model": "sonnet",
            "label": label,
            "status": match status {
                InvocationStatus::Running => "running",
                InvocationStatus::Done => "done",
                InvocationStatus::Failed => "failed",
                InvocationStatus::Cancelled => "cancelled",
            },
            "startedAt": "2026-01-01T00:00:00Z",
            "activity": activity,
        }))
        .expect("invocation")
    }

    fn run(
        id: &str,
        status: RunStatus,
        created: &str,
        updated: &str,
        invs: Vec<Invocation>,
    ) -> Run {
        let mut r: Run = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": "p", "prompt": "do it\nmore", "status": "running",
            "createdAt": created, "updatedAt": updated, "baseBranch": "main", "baseCommit": "c",
            "branch": "b", "worktree": "w", "artifactsDir": "a",
        }))
        .expect("run");
        r.status = status;
        r.invocations = invs;
        r
    }

    #[test]
    fn nodes_follow_first_call_order_and_prefer_the_running_call() {
        let r = run(
            "r",
            RunStatus::Running,
            "a",
            "b",
            vec![
                inv("orchestrator", InvocationStatus::Running, "plan", None),
                inv("pm", InvocationStatus::Done, "spec", None),
                inv("engineer", InvocationStatus::Failed, "build", None),
                inv(
                    "pm",
                    InvocationStatus::Running,
                    "review spec",
                    Some("Read: /a/b/c.md"),
                ),
                inv("engineer", InvocationStatus::Cancelled, "retry", None),
            ],
        );
        let n = crew_nodes(&r);
        assert_eq!(
            n.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["pm", "engineer"]
        );
        assert_eq!((n[0].state, n[0].calls), (NodeState::Working, 2));
        assert_eq!(n[0].label, "review spec");
        assert_eq!(n[0].activity.as_deref(), Some("Read: /a/b/c.md"));
        assert_eq!(
            (n[1].state, n[1].label.as_str()),
            (NodeState::Stopped, "retry")
        );
        assert_eq!(crew_doing(&r).as_deref(), Some("1 agent working"));
    }

    #[test]
    fn doing_line_covers_planning_queued_and_finished() {
        let planning = run("r", RunStatus::Running, "a", "b", vec![]);
        assert_eq!(
            crew_doing(&planning).as_deref(),
            Some("Orchestrator is planning")
        );
        let queued = run("r", RunStatus::Queued, "a", "b", vec![]);
        assert_eq!(crew_doing(&queued).as_deref(), Some("Waiting to start"));
        let done = run("r", RunStatus::Completed, "a", "b", vec![]);
        assert_eq!(crew_doing(&done), None);
        let two = run(
            "r",
            RunStatus::Running,
            "a",
            "b",
            vec![
                inv("pm", InvocationStatus::Running, "x", None),
                inv("engineer", InvocationStatus::Running, "y", None),
            ],
        );
        assert_eq!(crew_doing(&two).as_deref(), Some("2 agents working"));
    }

    #[test]
    fn list_shows_working_runs_oldest_first_else_the_latest() {
        let runs = vec![
            run(
                "old-done",
                RunStatus::Completed,
                "2026-01-01",
                "2026-01-02",
                vec![],
            ),
            run(
                "late",
                RunStatus::Running,
                "2026-01-05",
                "2026-01-06",
                vec![],
            ),
            run(
                "early",
                RunStatus::Queued,
                "2026-01-03",
                "2026-01-04",
                vec![],
            ),
        ];
        let ids: Vec<_> = crew_runs(&runs).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["early", "late"]);
        let quiet = vec![
            run("a", RunStatus::Completed, "1", "2026-01-02", vec![]),
            run("b", RunStatus::Failed, "2", "2026-01-09", vec![]),
        ];
        assert_eq!(crew_runs(&quiet)[0].id, "b");
        assert!(crew_runs(&[]).is_empty());
        assert_eq!(crew_subtitle(&runs), "2 working");
        assert_eq!(crew_subtitle(&quiet), "nothing working");
    }

    #[test]
    fn shorten_matches_the_web_regex() {
        assert_eq!(shorten("Edit: /Users/me/app/src/main.rs"), "Edit: main.rs");
        assert_eq!(shorten("Read /a/b and /c/d.txt"), "Read b and d.txt");
        assert_eq!(
            shorten("Edit: src/app.ts"),
            "Edit: src/app.ts",
            "one slash stays"
        );
        assert_eq!(shorten("go to /tmp now"), "go to /tmp now");
        assert_eq!(
            shorten("src/a/b.ts"),
            "srcb.ts",
            "the regex matches from the first slash"
        );
        assert_eq!(shorten("a//b"), "a//b");
        assert_eq!(shorten("/a/b/"), "b/");
        assert_eq!(shorten(""), "");
    }

    #[test]
    fn ring_starts_at_the_top_and_fills_the_stage() {
        let (x, y) = star_point(0, 4, 1000.0, 500.0);
        assert!(
            (x - 500.0).abs() < 0.01 && (y - 30.0).abs() < 0.01,
            "{x} {y}"
        );
        let (x, y) = star_point(1, 4, 1000.0, 500.0);
        assert!((x - 880.0).abs() < 0.01 && (y - 250.0).abs() < 0.01);
        let (x, y) = star_point(0, 0, 100.0, 100.0);
        assert!(x.is_finite() && y.is_finite());
    }

    #[test]
    fn run_states_match_the_board_labels() {
        assert_eq!(run_state(RunStatus::Running, false), ("Working", Tone::Run));
        assert_eq!(
            run_state(RunStatus::Completed, true),
            ("Merged", Tone::Accent)
        );
        assert_eq!(
            run_state(RunStatus::Completed, false),
            ("Ready to merge", Tone::Ok)
        );
        assert_eq!(
            run_state(RunStatus::AwaitingApproval, false).0,
            "Has a question"
        );
        assert_eq!(run_state(RunStatus::Cancelled, false).1, Tone::Muted);
    }

    #[test]
    fn center_text_for_each_state() {
        let live = run("r", RunStatus::Running, "a", "b", vec![]);
        assert_eq!(center_text(&live, Some("Edit: /a/b/c.rs")), "Edit: c.rs");
        assert_eq!(center_text(&live, None), "Thinking…");
        let done = run("r", RunStatus::Completed, "a", "b", vec![]);
        assert_eq!(center_text(&done, None), "Done");
        let waiting = run("r", RunStatus::AwaitingApproval, "a", "b", vec![]);
        assert_eq!(center_text(&waiting, None), "awaiting approval");
    }

    #[test]
    fn stamps_and_keys() {
        let d = DateTime::parse_from_rfc3339("2026-03-04T15:05:09+00:00").expect("date");
        assert_eq!(format_stamp(&d), "3/4/2026, 3:05:09 PM");
        assert_eq!(local_stamp("not a date"), "not a date");
        let a = run("x", RunStatus::Running, "a", "b", vec![]);
        let mut b = a.clone();
        assert_eq!(
            runs_key(std::slice::from_ref(&a)),
            runs_key(std::slice::from_ref(&b))
        );
        b.status = RunStatus::Completed;
        assert_ne!(runs_key(&[a]), runs_key(&[b]));
        assert_eq!(agent_label("backend-engineer"), "Backend Engineer");
    }
}
