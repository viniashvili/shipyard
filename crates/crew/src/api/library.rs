//! Library: the merged agent list, a project's agent catalog and enable toggles, groups.

use axum::extract::{Path as UrlPath, Query};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiResult, AppState, NamesBody, Scope, blocking, ok, to_json};
use crate::groups;
use crate::library;
use crate::projects;
use crate::skills::global;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{id}/library/catalog", get(library_catalog))
        .route("/projects/{id}/library/agents/add", post(library_add))
        .route("/projects/{id}/library/agents/remove", post(library_remove))
        .route("/library", get(get_library))
        .route("/library/groups", get(list_groups).post(create_group))
        .route(
            "/library/groups/{gid}",
            patch(rename_group).delete(delete_group),
        )
        .route("/library/groups/{gid}/agents", post(assign_group_agent))
        .route(
            "/library/groups/agents/{name}",
            delete(unassign_group_agent),
        )
}

async fn library_catalog(UrlPath(id): UrlPath<String>) -> ApiResult {
    blocking(move || {
        let project = projects::get_project(&id)?;
        Ok(Json(json!({ "items": library::catalog(&project) })))
    })
    .await
}

async fn set_enabled(id: &str, names: &[String], enabled: bool) -> ApiResult {
    let project = projects::get_project(id)?;
    let list = library::set_enabled(&project, names, enabled)?;
    Ok(Json(json!({ "ok": true, "enabled": list })))
}

async fn library_add(UrlPath(id): UrlPath<String>, Json(b): Json<NamesBody>) -> ApiResult {
    set_enabled(&id, &b.names, true).await
}

async fn library_remove(UrlPath(id): UrlPath<String>, Json(b): Json<NamesBody>) -> ApiResult {
    set_enabled(&id, &b.names, false).await
}

async fn get_library(Query(q): Query<Scope>) -> ApiResult {
    blocking(move || {
        let agents = match &q.project {
            Some(id) => library::load_project_agents(&projects::get_project(id)?),
            None => library::load_agents(None),
        };
        let agents: Vec<Value> = agents
            .into_values()
            .map(|a| {
                let mut v = serde_json::to_value(&a).unwrap_or_default();
                if !a.skills.is_empty() {
                    v["skills"] = a.skills.iter().map(|s| json!({ "name": s.name, "source": s.source, "missing": !global::exists(&s.name) })).collect();
                }
                v
            })
            .collect();
        Ok(Json(json!({ "agents": agents, "groups": groups::list() })))
    })
    .await
}

#[derive(Deserialize)]
struct GroupBody {
    #[serde(default)]
    name: String,
}

async fn list_groups() -> ApiResult {
    to_json(groups::list())
}

async fn create_group(Json(b): Json<GroupBody>) -> ApiResult {
    to_json(groups::create(&b.name)?)
}

async fn rename_group(UrlPath(gid): UrlPath<String>, Json(b): Json<GroupBody>) -> ApiResult {
    to_json(groups::rename(&gid, &b.name)?)
}

async fn delete_group(UrlPath(gid): UrlPath<String>) -> ApiResult {
    groups::delete(&gid)?;
    ok()
}

#[derive(Deserialize)]
struct GroupAgentBody {
    #[serde(default)]
    agent: String,
}

async fn assign_group_agent(
    UrlPath(gid): UrlPath<String>,
    Json(b): Json<GroupAgentBody>,
) -> ApiResult {
    to_json(groups::assign(&gid, &b.agent)?)
}

async fn unassign_group_agent(UrlPath(name): UrlPath<String>) -> ApiResult {
    groups::unassign(&name)?;
    ok()
}
