//! Projects: list/add/remove, config, Claude export.

use axum::Json;
use axum::Router;
use axum::extract::Path as UrlPath;
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiResult, AppState, Error, blocking, ok, to_json};
use crate::export::export_claude_agents;
use crate::library;
use crate::projects;
use crate::types::Project;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects", get(list_projects).post(add_project))
        .route("/projects/{id}", delete(remove_project))
        .route(
            "/projects/{id}/config",
            get(get_config).put(put_config).patch(patch_config),
        )
        .route("/projects/{id}/export-claude", post(export_claude))
}

fn project_row(p: &Project) -> Value {
    let mut v = serde_json::to_value(p).unwrap_or_default();
    v["exists"] = json!(projects::exists(p));
    v
}

async fn list_projects() -> ApiResult {
    blocking(|| {
        Ok(Json(Value::Array(
            projects::list_projects().iter().map(project_row).collect(),
        )))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddProject {
    #[serde(default)]
    path: String,
    #[serde(default)]
    init_git: bool,
    name: Option<String>,
}

async fn add_project(Json(b): Json<AddProject>) -> ApiResult {
    let (project, created_git) = projects::add_project(&b.path, b.init_git, b.name).await?;
    Ok(Json(
        json!({ "project": project, "createdGit": created_git }),
    ))
}

async fn remove_project(UrlPath(id): UrlPath<String>) -> ApiResult {
    projects::remove_project(&id)?;
    ok()
}

async fn get_config(UrlPath(id): UrlPath<String>) -> ApiResult {
    blocking(move || {
        let project = projects::get_project(&id)?;
        let _ = library::migrate_project(&project);
        let cfg = projects::load_config(&project);
        Ok(Json(json!({
            "raw": projects::read_config_raw(&project),
            "enabledAgents": cfg.enabled_agents.clone().unwrap_or_default(),
            "chatAutoStart": cfg.chat_auto_start == Some(true),
            "chatAutoCompact": cfg.chat_auto_compact == Some(true),
            "chatCompactThreshold": projects::compact_threshold(&cfg),
        })))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigPatch {
    chat_auto_start: Option<bool>,
    chat_auto_compact: Option<bool>,
    chat_compact_threshold: Option<i64>,
}

async fn patch_config(UrlPath(id): UrlPath<String>, Json(b): Json<ConfigPatch>) -> ApiResult {
    let project = projects::get_project(&id)?;
    if b.chat_compact_threshold
        .is_some_and(|t| !(50..=95).contains(&t))
    {
        return Err(Error::invalid(
            "chatCompactThreshold must be a whole number from 50 to 95",
        ));
    }
    let mut raw = projects::read_config_raw(&project);
    if let Some(v) = b.chat_auto_start {
        raw = projects::set_config_key(&raw, "chatAutoStart", &v.to_string());
    }
    if let Some(v) = b.chat_auto_compact {
        raw = projects::set_config_key(&raw, "chatAutoCompact", &v.to_string());
    }
    if let Some(v) = b.chat_compact_threshold {
        raw = projects::set_config_key(&raw, "chatCompactThreshold", &v.to_string());
    }
    projects::save_config_raw(&project, &raw)?;
    Ok(Json(json!({ "ok": true, "raw": raw })))
}

#[derive(Deserialize)]
struct RawBody {
    #[serde(default)]
    raw: String,
}

async fn put_config(UrlPath(id): UrlPath<String>, Json(b): Json<RawBody>) -> ApiResult {
    projects::save_config_raw(&projects::get_project(&id)?, &b.raw)?;
    ok()
}

#[derive(Deserialize, Default)]
struct ExportBody {
    #[serde(default)]
    overwrite: bool,
}

async fn export_claude(UrlPath(id): UrlPath<String>, body: Option<Json<ExportBody>>) -> ApiResult {
    let overwrite = body.map(|b| b.overwrite).unwrap_or(false);
    let project = projects::get_project(&id)?;
    to_json(blocking(move || Ok(export_claude_agents(&project, overwrite)?)).await?)
}
