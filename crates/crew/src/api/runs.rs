//! Runs: list/create/inspect, follow-up, cancel, resume, merge, diff, artifacts and logs.

use std::path::Path;

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiResult, AppState, Error, Scope, blocking, ok, to_json};
use crate::projects;
use crate::types::{Project, Run};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/runs/latest", get(latest_runs))
        .route("/runs", get(list_runs).post(create_run))
        .route("/runs/{id}", get(get_run).delete(delete_run))
        .route("/runs/{id}/events", get(run_events))
        .route("/runs/{id}/follow-up", post(follow_up))
        .route("/runs/{id}/cancel", post(cancel))
        .route("/runs/{id}/resume", post(resume))
        .route("/runs/{id}/merge", post(merge))
        .route("/runs/{id}/diff", get(diff))
        .route("/runs/{id}/artifacts", get(list_artifacts))
        .route("/runs/{id}/artifacts/{name}", get(get_artifact))
        .route("/runs/{id}/logs/{inv}", get(get_log))
}

async fn list_runs(State(s): State<AppState>, Query(q): Query<Scope>) -> ApiResult {
    to_json(s.engine.store.list(q.project.as_deref()))
}

#[derive(Deserialize)]
struct LatestQuery {
    limit: Option<usize>,
}

/// The newest runs of all projects, each with its project's name and path and a short title.
fn latest_rows(runs: Vec<Run>, projects: &[Project], limit: usize) -> Vec<Value> {
    runs.into_iter()
        .take(limit)
        .map(|r| {
            let p = projects.iter().find(|p| p.id == r.project_id);
            let title = r
                .prompt
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| crate::paths::clip(l.trim(), 80))
                .unwrap_or_default();
            let mut v = serde_json::to_value(&r).unwrap_or(Value::Null);
            v["title"] = json!(title);
            v["projectName"] = json!(p.map(|p| p.name.as_str()).unwrap_or(""));
            v["projectPath"] = json!(p.map(|p| p.path.as_str()).unwrap_or(""));
            v
        })
        .collect()
}

async fn latest_runs(State(s): State<AppState>, Query(q): Query<LatestQuery>) -> ApiResult {
    let limit = q.limit.unwrap_or(20).clamp(1, 200);
    let runs = s.engine.store.list(None);
    blocking(move || {
        Ok(Json(Value::Array(latest_rows(
            runs,
            &projects::list_projects(),
            limit,
        ))))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateRun {
    project_id: String,
    #[serde(default)]
    prompt: String,
    model_override: Option<String>,
    /// Uncommitted changes in the project folder: "commit" or "ignore" (see `Engine::create_run`).
    uncommitted: Option<String>,
}

async fn create_run(State(s): State<AppState>, Json(b): Json<CreateRun>) -> ApiResult {
    to_json(
        s.engine
            .create_run(
                &b.project_id,
                &b.prompt,
                b.model_override,
                b.uncommitted.as_deref(),
            )
            .await?,
    )
}

async fn get_run(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    to_json(s.engine.store.snapshot(&id)?)
}

async fn delete_run(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    s.engine.delete_run(&id).await?;
    ok()
}

async fn run_events(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    to_json(s.engine.store.read_events(&id))
}

#[derive(Deserialize)]
struct FollowUpBody {
    #[serde(default)]
    message: String,
}

async fn follow_up(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Json(b): Json<FollowUpBody>,
) -> ApiResult {
    to_json(s.engine.follow_up(&id, &b.message).await?)
}

async fn cancel(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    s.engine.cancel(&id)?;
    ok()
}

async fn resume(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    s.engine.resume(&id)?;
    ok()
}

#[derive(Deserialize, Default)]
struct MergeBody {
    /// What to do with uncommitted changes in the project folder: "commit" or "stash".
    uncommitted: Option<String>,
    /// Commit message when uncommitted = "commit".
    message: Option<String>,
}

async fn merge(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<String>,
    body: Option<Json<MergeBody>>,
) -> ApiResult {
    let b = body.map(|b| b.0).unwrap_or_default();
    let note = s
        .engine
        .merge_run(&id, b.uncommitted.as_deref(), b.message)
        .await?;
    Ok(Json(json!({ "ok": true, "note": note })))
}

async fn diff(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    let d = s.engine.run_diff(&id).await?;
    Ok(Json(
        json!({ "stat": d.stat, "patch": d.patch, "files": d.files }),
    ))
}

async fn list_artifacts(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    let run = s.engine.store.snapshot(&id)?;
    blocking(move || {
        let mut items: Vec<Value> = std::fs::read_dir(&run.artifacts_dir)
            .map(|d| d.flatten().map(|e| json!({ "name": e.file_name().to_string_lossy(), "size": e.metadata().map(|m| m.len()).unwrap_or(0) })).collect())
            .unwrap_or_default();
        items.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(Json(Value::Array(items)))
    })
    .await
}

/// Only plain file names: no directories, no traversal.
fn plain_name(name: &str) -> Result<&str, Error> {
    if Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name) && name != ".." {
        Ok(name)
    } else {
        Err(Error::invalid("bad path"))
    }
}

fn text(body: String) -> Response {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response()
}

async fn get_artifact(
    State(s): State<AppState>,
    UrlPath((id, name)): UrlPath<(String, String)>,
) -> Result<Response, Error> {
    let run = s.engine.store.snapshot(&id)?;
    let file = Path::new(&run.artifacts_dir).join(plain_name(&name)?);
    Ok(text(
        blocking(move || Ok(std::fs::read_to_string(file)?)).await?,
    ))
}

async fn get_log(
    State(s): State<AppState>,
    UrlPath((id, inv)): UrlPath<(String, String)>,
) -> Result<Response, Error> {
    let file = s
        .engine
        .store
        .dir(&id)?
        .join("logs")
        .join(format!("{}.jsonl", plain_name(&inv)?));
    Ok(text(
        blocking(move || Ok(std::fs::read_to_string(file)?)).await?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_rows_label_runs_with_their_project_and_respect_the_limit() {
        let run = |id: &str, project: &str, prompt: &str| -> Run {
            serde_json::from_value(json!({
                "id": id, "projectId": project, "prompt": prompt, "status": "running", "createdAt": "", "updatedAt": "",
                "baseBranch": "main", "baseCommit": "abc", "branch": "b", "worktree": "/w", "artifactsDir": "/a"
            }))
            .unwrap()
        };
        let projects = vec![Project {
            id: "p1".into(),
            name: "Alpha".into(),
            path: "/a".into(),
            added_at: String::new(),
        }];
        let rows = latest_rows(
            vec![
                run("r2", "p1", "\n Fix the bug\nmore"),
                run("r1", "gone", "x"),
            ],
            &projects,
            5,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["id"], "r2");
        assert_eq!(
            (
                rows[0]["title"].as_str(),
                rows[0]["projectName"].as_str(),
                rows[0]["projectPath"].as_str()
            ),
            (Some("Fix the bug"), Some("Alpha"), Some("/a"))
        );
        assert_eq!(
            (rows[0]["projectId"].as_str(), rows[0]["status"].as_str()),
            (Some("p1"), Some("running"))
        );
        assert_eq!(rows[1]["projectName"], "");
        assert_eq!(
            latest_rows(
                vec![run("r2", "p1", "a"), run("r1", "p1", "b")],
                &projects,
                1
            )
            .len(),
            1
        );
    }

    #[test]
    fn plain_name_rejects_traversal() {
        assert!(plain_name("report.md").is_ok());
        for bad in ["..", "a/b", "../x", "/etc/passwd", ""] {
            assert!(plain_name(bad).is_err(), "{bad}");
        }
    }
}
