//! Library agents: save/delete/hide/raw, and model-generated agent definitions.

use axum::extract::{Path as UrlPath, Query};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use super::{ApiResult, AppState, Error, Scope, cancel_on_drop, editable_layer, ok, to_json};
use crate::generate;
use crate::library::{self, AgentInput};
use crate::projects;
use crate::types::Layer;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/library/generate", post(generate_def))
        .route("/library/revise", post(revise_def))
        .route("/library/agents", put(put_agent))
        .route("/library/agents/{name}", delete(delete_agent))
        .route("/library/agents/{name}/hide", post(hide_agent))
        .route("/library/agents/{name}/raw", get(agent_raw))
}

async fn generate_def(Json(b): Json<generate::GenerateRequest>) -> ApiResult {
    let description = generate::validate_description(&b.description)?;
    let model = generate::validate_model(b.model.as_deref())?;
    let project = b
        .project_id
        .as_deref()
        .map(projects::get_project)
        .transpose()?;
    let ctx = generate::with_installed_skills(
        generate::context_for(project.as_ref(), model),
        project.as_ref(),
    );
    let (cancel, _stop) = cancel_on_drop();
    to_json(
        generate::generate(&description, &ctx, |req| {
            generate::run_model(req, cancel.clone())
        })
        .await?,
    )
}

async fn revise_def(Json(b): Json<generate::ReviseRequest>) -> ApiResult {
    let instruction = generate::validate_instruction(&b.instruction)?;
    let model = generate::validate_model(b.model.as_deref())?;
    let project = b
        .project_id
        .as_deref()
        .map(projects::get_project)
        .transpose()?;
    let current = generate::find_current(&b.name, project.as_ref())?;
    let ctx = generate::with_installed_skills(
        generate::context_for(project.as_ref(), model),
        project.as_ref(),
    );
    let (cancel, _stop) = cancel_on_drop();
    to_json(
        generate::revise(&current, &instruction, &ctx, |req| {
            generate::run_model(req, cancel.clone())
        })
        .await?,
    )
}

#[derive(Deserialize)]
struct AgentBody {
    layer: Option<String>,
    agent: AgentInput,
}

async fn put_agent(Query(q): Query<Scope>, Json(b): Json<AgentBody>) -> ApiResult {
    let layer = editable_layer(b.layer.as_deref())?;
    if b.agent.name.trim().is_empty() || b.agent.prompt.trim().is_empty() {
        return Err(Error::invalid("agent needs a name and a prompt"));
    }
    let p = if layer == Layer::Project {
        q.project_path()?
    } else {
        None
    };
    Ok(Json(
        json!({ "path": library::save_agent(layer, &b.agent, p.as_deref())? }),
    ))
}

async fn delete_agent(UrlPath(name): UrlPath<String>, Query(q): Query<Scope>) -> ApiResult {
    let layer = editable_layer(q.layer.as_deref())?;
    let p = if layer == Layer::Project {
        q.project_path()?
    } else {
        None
    };
    library::delete_from_layer("agents", layer, &name, p.as_deref())?;
    ok()
}

async fn hide_agent(UrlPath(name): UrlPath<String>) -> ApiResult {
    Ok(Json(
        json!({ "path": library::hide_agent(&name)?.display().to_string() }),
    ))
}

async fn agent_raw(UrlPath(name): UrlPath<String>, Query(q): Query<Scope>) -> ApiResult {
    let agents = library::load_agents(q.project_path()?.as_deref());
    let a = agents
        .get(&name)
        .ok_or_else(|| Error::invalid("not found"))?;
    let tools = serde_yaml::Value::Sequence(
        a.tools
            .iter()
            .map(|t| serde_yaml::Value::String(t.clone()))
            .collect(),
    );
    Ok(Json(
        json!({ "raw": library::agent_to_markdown(&a.name, &a.description, a.group.as_deref(), a.model.as_deref(), a.effort.as_deref(), tools, &a.skills, &a.prompt) }),
    ))
}
