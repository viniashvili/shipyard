//! Spend and usage for the Settings page, summed from the cost already recorded on runs (per agent
//! invocation) and chats. Read-only: nothing here calls a model.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Local, TimeZone, Utc};
use serde::Serialize;

use crate::chat::ChatMeta;
use crate::types::Run;

#[derive(Serialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Period {
    pub cost_usd: f64,
    /// Agent invocations plus chats that cost something in the period.
    pub calls: u32,
    /// Distinct runs with at least one invocation in the period.
    pub runs: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub name: String,
    pub cost_usd: f64,
    pub calls: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub today: Period,
    pub last7_days: Period,
    pub all_time: Period,
    /// All-time cost per agent. Chats count as "chat". Sums to `all_time.cost_usd`.
    pub by_agent: Vec<Row>,
    /// All-time cost per model for run invocations. Chats have no recorded model and are listed as "chat".
    pub by_model: Vec<Row>,
    /// The Claude CLI exposes no account balance, so this is always false.
    pub credits_available: bool,
    pub credits_note: &'static str,
}

const CREDITS_NOTE: &str = "Remaining credits aren't available: the Claude CLI doesn't report an account balance. Check your Anthropic console for it.";

/// Start of the current local day, as UTC.
pub fn local_day_start(now: DateTime<Utc>) -> DateTime<Utc> {
    let local = now.with_timezone(&Local);
    local
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|d| Local.from_local_datetime(&d).earliest())
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now - Duration::hours(24))
}

fn parse(ts: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(ts).ok().map(|d| d.with_timezone(&Utc))
}

fn add_row(map: &mut BTreeMap<String, (f64, u32)>, name: &str, cost: f64) {
    let e = map.entry(name.to_string()).or_default();
    e.0 += cost;
    e.1 += 1;
}

fn rows(map: BTreeMap<String, (f64, u32)>) -> Vec<Row> {
    let mut v: Vec<Row> = map.into_iter().map(|(name, (cost_usd, calls))| Row { name, cost_usd, calls }).collect();
    v.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd).then_with(|| a.name.cmp(&b.name)));
    v
}

/// Runs are dated by each invocation's start; a chat's whole cost is dated by its last update.
/// Invocations or chats with no recorded cost, or an unreadable date, are left out.
pub fn aggregate(runs: &[Run], chats: &[ChatMeta], now: DateTime<Utc>, today_start: DateTime<Utc>) -> Usage {
    let week_start = now - Duration::days(7);
    let (mut today, mut week, mut all) = (Period::default(), Period::default(), Period::default());
    let (mut by_agent, mut by_model) = (BTreeMap::new(), BTreeMap::new());
    let mut run_sets: [std::collections::HashSet<String>; 3] = Default::default();

    let mut add = |at: DateTime<Utc>, cost: f64, run: Option<&str>| {
        for (i, (p, in_range)) in [(&mut today, at >= today_start), (&mut week, at >= week_start), (&mut all, true)].into_iter().enumerate() {
            if in_range {
                p.cost_usd += cost;
                p.calls += 1;
                if let Some(r) = run
                    && run_sets[i].insert(r.to_string())
                {
                    p.runs += 1;
                }
            }
        }
    };

    for run in runs {
        for inv in &run.invocations {
            let (Some(cost), Some(at)) = (inv.cost_usd.filter(|c| *c > 0.0), parse(&inv.started_at)) else { continue };
            add(at, cost, Some(&run.id));
            add_row(&mut by_agent, &inv.agent, cost);
            add_row(&mut by_model, &inv.model, cost);
        }
    }
    for chat in chats {
        let (cost, Some(at)) = (chat.cost_usd, parse(&chat.updated_at)) else { continue };
        if cost <= 0.0 {
            continue;
        }
        add(at, cost, None);
        add_row(&mut by_agent, "chat", cost);
        add_row(&mut by_model, "chat", cost);
    }
    Usage { today, last7_days: week, all_time: all, by_agent: rows(by_agent), by_model: rows(by_model), credits_available: false, credits_note: CREDITS_NOTE }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Invocation, InvocationStatus};

    fn at(s: &str) -> DateTime<Utc> {
        parse(s).unwrap()
    }

    fn inv(agent: &str, model: &str, cost: Option<f64>, started: &str) -> Invocation {
        Invocation {
            id: "i".into(), agent: agent.into(), model: model.into(), effort: None, stage_id: "s".into(), task_id: None, label: "l".into(),
            status: InvocationStatus::Done, started_at: started.into(), ended_at: None, cost_usd: cost, summary: None, error: None, pid: None, activity: None,
        }
    }

    fn run(id: &str, invocations: Vec<Invocation>) -> Run {
        let mut r: Run = serde_json::from_value(serde_json::json!({
            "id": id, "projectId": "p", "prompt": "x", "requestedWorkflow": "auto", "baseCommit": "c", "workflow": "quick", "status": "completed",
            "branch": "b", "baseBranch": "main", "worktree": "w", "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-01T00:00:00.000Z",
            "artifactsDir": "a"
        })).unwrap();
        r.invocations = invocations;
        r
    }

    fn chat(cost: f64, updated: &str) -> ChatMeta {
        serde_json::from_value(serde_json::json!({
            "id": "c", "projectId": "p", "title": "t", "createdAt": updated, "updatedAt": updated, "costUsd": cost, "sessionId": "s"
        })).unwrap()
    }

    #[test]
    fn totals_by_period_and_breakdown_sums() {
        let now = at("2026-12-08T15:00:00Z");
        let today_start = at("2026-12-08T00:00:00Z");
        let runs = vec![
            run("r1", vec![
                inv("engineer", "sonnet", Some(0.5), "2026-12-08T10:00:00Z"),
                inv("reviewer", "haiku", Some(0.25), "2026-12-08T11:00:00Z"),
                inv("engineer", "sonnet", Some(1.0), "2026-12-05T09:00:00Z"),
                inv("lead", "opus", None, "2026-12-08T09:00:00Z"),
            ]),
            run("r2", vec![inv("engineer", "sonnet", Some(2.0), "2026-11-01T09:00:00Z"), inv("lead", "opus", Some(0.0), "2026-12-08T09:00:00Z")]),
        ];
        let chats = vec![chat(0.125, "2026-12-08T12:00:00Z"), chat(4.0, "2026-10-01T00:00:00Z"), chat(0.0, "2026-12-08T12:00:00Z")];
        let u = aggregate(&runs, &chats, now, today_start);

        assert_eq!(u.today, Period { cost_usd: 0.875, calls: 3, runs: 1 });
        assert_eq!(u.last7_days, Period { cost_usd: 1.875, calls: 4, runs: 1 });
        assert_eq!(u.all_time, Period { cost_usd: 7.875, calls: 6, runs: 2 });

        let names = |v: &[Row]| v.iter().map(|r| (r.name.clone(), r.cost_usd, r.calls)).collect::<Vec<_>>();
        assert_eq!(names(&u.by_agent), [("chat".into(), 4.125, 2), ("engineer".into(), 3.5, 3), ("reviewer".into(), 0.25, 1)]);
        assert_eq!(names(&u.by_model), [("chat".into(), 4.125, 2), ("sonnet".into(), 3.5, 3), ("haiku".into(), 0.25, 1)]);
        for rows in [&u.by_agent, &u.by_model] {
            assert_eq!(rows.iter().map(|r| r.cost_usd).sum::<f64>(), u.all_time.cost_usd);
            assert_eq!(rows.iter().map(|r| r.calls).sum::<u32>(), u.all_time.calls);
        }
        assert!(!u.credits_available);
    }

    #[test]
    fn empty_workspace_is_all_zeros() {
        let u = aggregate(&[], &[], at("2026-12-08T15:00:00Z"), at("2026-12-08T00:00:00Z"));
        assert_eq!((u.today.clone(), u.last7_days.clone(), u.all_time.clone()), (Period::default(), Period::default(), Period::default()));
        assert!(u.by_agent.is_empty() && u.by_model.is_empty());
    }

    #[test]
    fn local_day_start_is_within_a_day_before_now() {
        let now = Utc::now();
        let s = local_day_start(now);
        assert!(s <= now && now - s <= Duration::hours(25));
    }
}
