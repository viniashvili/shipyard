//! REST API + WebSocket live feed + static UI. Same routes and JSON as the original TypeScript server.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tower_http::services::{ServeDir, ServeFile};

use crate::chat::{self, ChatManager};
use crate::connections;
use crate::engine::Engine;
use crate::error::{Coded, coded};
use crate::export::export_claude_agents;
use crate::generate;
use crate::library::{self, AgentInput, DefKind};
use crate::paths::web_dist;
use crate::projects;
use crate::settings;
use crate::skill_setup;
use crate::skills;
use crate::system_agents;
use crate::types::{FollowUpSize, Layer, Project};

/// Native features only the desktop app can provide (folder picker, opening links).
pub struct DesktopHooks {
    pub pick_folder: Box<dyn Fn() -> Option<String> + Send + Sync>,
    pub open_url: Box<dyn Fn(&str) + Send + Sync>,
}

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<Engine>,
    pub chats: Arc<ChatManager>,
    pub desktop: Option<Arc<DesktopHooks>>,
}

pub struct ApiError(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(e.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let code = self.0.downcast_ref::<Coded>().map(|c| c.code);
        let status = match code {
            Some("NOT_FOUND") => StatusCode::NOT_FOUND,
            Some("CONFLICT") => StatusCode::CONFLICT,
            Some("FORBIDDEN") => StatusCode::FORBIDDEN,
            _ => StatusCode::BAD_REQUEST,
        };
        (status, Json(json!({ "error": self.0.to_string(), "code": code }))).into_response()
    }
}

type ApiResult = Result<Json<Value>, ApiError>;

fn ok() -> ApiResult {
    Ok(Json(json!({ "ok": true })))
}

fn to_json<T: serde::Serialize>(v: T) -> ApiResult {
    Ok(Json(serde_json::to_value(v)?))
}

#[derive(Deserialize, Default)]
struct Scope {
    project: Option<String>,
    layer: Option<String>,
}

impl Scope {
    /// Library endpoints are optionally scoped to a project: ?project=<id>.
    fn project_path(&self) -> Result<Option<String>, ApiError> {
        Ok(match &self.project {
            Some(id) => Some(projects::get_project(id)?.path),
            None => None,
        })
    }
}

fn editable_layer(v: Option<&str>) -> Result<Layer, ApiError> {
    match v {
        Some("global") => Ok(Layer::Global),
        Some("project") => Ok(Layer::Project),
        _ => Err(anyhow::anyhow!("layer must be \"global\" or \"project\"").into()),
    }
}

fn project_row(p: &Project) -> Value {
    let mut v = serde_json::to_value(p).unwrap_or_default();
    v["exists"] = json!(projects::exists(p));
    v
}

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/projects", get(list_projects).post(add_project))
        .route("/projects/{id}", delete(remove_project))
        .route("/projects/{id}/config", get(get_config).put(put_config).patch(patch_config))
        .route("/projects/{id}/library/catalog", get(library_catalog))
        .route("/projects/{id}/library/{kind}/add", post(library_add))
        .route("/projects/{id}/library/{kind}/remove", post(library_remove))
        .route("/projects/{id}/chats", get(list_chats).post(create_chat))
        .route("/projects/{id}/chats/{chat}", get(get_chat).patch(update_chat).delete(delete_chat))
        .route("/projects/{id}/chats/{chat}/messages", post(send_message))
        .route("/projects/{id}/chats/{chat}/stop", post(stop_chat))
        .route("/projects/{id}/chats/{chat}/compact", post(compact_chat))
        .route("/projects/{id}/chats/{chat}/handoff", get(get_handoff).put(put_handoff))
        .route("/projects/{id}/chats/{chat}/proposals/{pid}/start", post(start_proposal))
        .route("/projects/{id}/chats/{chat}/proposals/{pid}/dismiss", post(dismiss_proposal))
        .route("/projects/{id}/export-claude", post(export_claude))
        .route("/projects/{id}/skills", get(list_skills))
        .route("/projects/{id}/skills/preview", post(preview_skills))
        .route("/projects/{id}/skills/install", post(install_skills))
        .route("/projects/{id}/skills/{name}", delete(remove_skill))
        .route("/projects/{id}/skills/{name}/setup", post(setup_skill))
        .route("/skill-setups/{sid}/write", post(write_setup))
        .route("/skill-setups/{sid}/save", post(save_setup))
        .route("/skill-setups/{sid}", delete(discard_setup))
        .route("/projects/{id}/agents/{name}/allow-skills", post(allow_skills))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/settings/reset", post(reset_settings))
        .route("/settings/modes", get(get_modes))
        .route("/connections", get(get_connections))
        .route("/connections/claude/test", post(test_claude_connection))
        .route("/library", get(get_library))
        .route("/library/generate", post(generate_def))
        .route("/library/revise", post(revise_def))
        .route("/library/agents", put(put_agent))
        .route("/library/agents/{name}", delete(delete_agent))
        .route("/library/agents/{name}/hide", post(hide_agent))
        .route("/library/agents/{name}/raw", get(agent_raw))
        .route("/library/workflows", put(put_workflow))
        .route("/library/workflows/validate", post(validate_workflow))
        .route("/library/workflows/{name}", delete(delete_workflow))
        .route("/runs", get(list_runs).post(create_run))
        .route("/runs/{id}", get(get_run).delete(delete_run))
        .route("/runs/{id}/events", get(run_events))
        .route("/runs/{id}/follow-up", post(follow_up))
        .route("/runs/{id}/criteria/review", post(review_criteria))
        .route("/runs/{id}/criteria/{cid}/review", post(review_criterion))
        .route("/runs/{id}/approve", post(approve))
        .route("/runs/{id}/reject", post(reject))
        .route("/runs/{id}/cancel", post(cancel))
        .route("/runs/{id}/resume", post(resume))
        .route("/runs/{id}/skip", post(skip_stage))
        .route("/runs/{id}/merge", post(merge))
        .route("/runs/{id}/diff", get(diff))
        .route("/runs/{id}/artifacts", get(list_artifacts))
        .route("/runs/{id}/artifacts/{name}", get(get_artifact))
        .route("/runs/{id}/logs/{inv}", get(get_log))
        .route("/pick-folder", post(pick_folder))
        .route("/open-external", post(open_external))
        // Unknown /api paths are 404s, never the SPA's index.html.
        .fallback(|| async { (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))) });

    let dist = web_dist();
    let app = Router::new().nest("/api", api).route("/ws", get(ws)).route("/mcp", post(crate::mcp::handler));
    let app = if dist.join("index.html").exists() {
        app.fallback_service(ServeDir::new(&dist).fallback(ServeFile::new(dist.join("index.html"))))
    } else {
        app.fallback(|| async { "UI not built. Run `npm run build`, or `npm run dev:web` for development." })
    };
    app.with_state(state)
}

// ---------------------------------------------------------------- projects

async fn list_projects() -> ApiResult {
    Ok(Json(Value::Array(projects::list_projects().iter().map(project_row).collect())))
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
    Ok(Json(json!({ "project": project, "createdGit": created_git })))
}

async fn remove_project(UrlPath(id): UrlPath<String>) -> ApiResult {
    projects::remove_project(&id)?;
    ok()
}

async fn get_config(UrlPath(id): UrlPath<String>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let _ = library::migrate_project(&project);
    let cfg = projects::load_config(&project);
    Ok(Json(json!({
        "raw": projects::read_config_raw(&project),
        "enabledAgents": cfg.enabled_agents.clone().unwrap_or_default(),
        "enabledWorkflows": cfg.enabled_workflows.clone().unwrap_or_default(),
        "chatAutoStart": cfg.chat_auto_start == Some(true),
        "chatAutoCompact": cfg.chat_auto_compact == Some(true),
        "chatCompactThreshold": projects::compact_threshold(&cfg),
    })))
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
    if b.chat_compact_threshold.is_some_and(|t| !(50..=95).contains(&t)) {
        return Err(anyhow::anyhow!("chatCompactThreshold must be a whole number from 50 to 95").into());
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
struct CatalogQuery {
    kind: Option<String>,
}

fn def_kind(kind: &str) -> Result<DefKind, ApiError> {
    Ok(kind.parse()?)
}

async fn library_catalog(UrlPath(id): UrlPath<String>, Query(q): Query<CatalogQuery>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let kind = def_kind(q.kind.as_deref().unwrap_or_default())?;
    Ok(Json(json!({ "items": library::catalog(&project, kind) })))
}

#[derive(Deserialize)]
struct NamesBody {
    #[serde(default)]
    names: Vec<String>,
}

async fn set_enabled(id: &str, kind: &str, names: &[String], enabled: bool) -> ApiResult {
    let project = projects::get_project(id)?;
    let list = library::set_enabled(&project, def_kind(kind)?, names, enabled)?;
    Ok(Json(json!({ "ok": true, "enabled": list })))
}

// ---------------------------------------------------------------- skills

async fn list_skills(UrlPath(id): UrlPath<String>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let root = Path::new(&project.path);
    Ok(Json(json!({ "skills": skills::list(root), "personal": skills::personal(), "setUp": skill_setup::set_up(root).await })))
}

#[derive(Deserialize)]
struct SourceBody {
    #[serde(default)]
    source: String,
}

async fn preview_skills(UrlPath(id): UrlPath<String>, Json(b): Json<SourceBody>) -> ApiResult {
    let project = projects::get_project(&id)?;
    to_json(skills::preview(Path::new(&project.path), &b.source).await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallSkillsBody {
    preview_id: String,
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    commit: bool,
}

async fn install_skills(UrlPath(id): UrlPath<String>, Json(b): Json<InstallSkillsBody>) -> ApiResult {
    let project = projects::get_project(&id)?;
    to_json(skills::install(Path::new(&project.path), &b.preview_id, &b.names, b.replace, b.commit).await?)
}

#[derive(Deserialize, Default)]
struct CommitQuery {
    #[serde(default)]
    commit: bool,
}

async fn remove_skill(UrlPath((id, name)): UrlPath<(String, String)>, Query(q): Query<CommitQuery>) -> ApiResult {
    let project = projects::get_project(&id)?;
    to_json(skills::remove(Path::new(&project.path), &name, q.commit).await?)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SetupBody {
    /// Commit the skill first if it isn't (a run only sees committed files).
    #[serde(default)]
    commit_skill: bool,
}

/// Step 1 of setting up a skill: the plan and the questions for the owner (an agent reads the project; ~1 min).
async fn setup_skill(UrlPath((id, name)): UrlPath<(String, String)>, body: Option<Json<SetupBody>>) -> ApiResult {
    let b = body.map(|b| b.0).unwrap_or_default();
    let project = projects::get_project(&id)?;
    let cancel = tokio_util::sync::CancellationToken::new();
    // A client disconnect (the dialog closed) drops this future, which stops the agent.
    let _stop = cancel.clone().drop_guard();
    to_json(skill_setup::start(&project, &name, b.commit_skill, cancel).await?)
}

#[derive(Deserialize, Default)]
struct AnswersBody {
    #[serde(default)]
    answers: indexmap::IndexMap<String, String>,
}

/// Step 2: write the files with the owner's answers; returns the changes for review.
async fn write_setup(UrlPath(sid): UrlPath<String>, Json(b): Json<AnswersBody>) -> ApiResult {
    let cancel = tokio_util::sync::CancellationToken::new();
    let _stop = cancel.clone().drop_guard();
    to_json(skill_setup::write(&sid, &b.answers, cancel).await?)
}

#[derive(Deserialize, Default)]
struct SaveBody {
    #[serde(default)]
    overwrite: bool,
}

/// Step 3: copy the files into the project and commit them.
async fn save_setup(UrlPath(sid): UrlPath<String>, body: Option<Json<SaveBody>>) -> ApiResult {
    let b = body.map(|b| b.0).unwrap_or_default();
    to_json(skill_setup::save(&sid, b.overwrite).await?)
}

async fn discard_setup(UrlPath(sid): UrlPath<String>) -> ApiResult {
    skill_setup::discard(&sid).await?;
    ok()
}

/// Give an agent the `Skill` tool: edits the project's own definition, or makes a project copy of a library one.
async fn allow_skills(UrlPath((id, name)): UrlPath<(String, String)>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let agents = library::load_project_agents(&project);
    let a = agents.get(&name).ok_or_else(|| coded("NOT_FOUND", format!("no agent named \"{name}\" in this project")))?;
    let mut tools = a.tools.clone();
    if !tools.iter().any(|t| t == "Skill") {
        tools.push("Skill".into());
    }
    let input = AgentInput { name: a.name.clone(), description: a.description.clone(), model: a.model.clone(), effort: a.effort.clone(), tools, prompt: a.prompt.clone() };
    library::save_agent(Layer::Project, &input, Some(&project.path))?;
    Ok(Json(json!({ "ok": true, "copied": a.source != Layer::Project })))
}

async fn hide_agent(UrlPath(name): UrlPath<String>) -> ApiResult {
    Ok(Json(json!({ "path": library::hide_agent(&name)?.display().to_string() })))
}

async fn library_add(UrlPath((id, kind)): UrlPath<(String, String)>, Json(b): Json<NamesBody>) -> ApiResult {
    set_enabled(&id, &kind, &b.names, true).await
}

async fn library_remove(UrlPath((id, kind)): UrlPath<(String, String)>, Json(b): Json<NamesBody>) -> ApiResult {
    set_enabled(&id, &kind, &b.names, false).await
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
    to_json(export_claude_agents(&projects::get_project(&id)?, overwrite)?)
}

// ---------------------------------------------------------------- chats

async fn list_chats(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    projects::get_project(&id)?;
    Ok(Json(Value::Array(s.chats.list(&id).iter().map(chat::summary).collect())))
}

const BAD_CHAT_MODEL: &str = "model must be one of opus, sonnet, haiku, or null";

/// A chat model from a request body: null clears, a valid alias is normalized, anything else is a 400.
fn chat_model_value(v: &Value) -> anyhow::Result<Option<String>> {
    match v {
        Value::Null => Ok(None),
        Value::String(m) => system_agents::normalize_chat_model(m).map(Some).ok_or_else(|| coded("BAD_REQUEST", BAD_CHAT_MODEL)),
        _ => Err(coded("BAD_REQUEST", BAD_CHAT_MODEL)),
    }
}

async fn create_chat(State(s): State<AppState>, UrlPath(id): UrlPath<String>, body: Option<Json<Value>>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let body = body.map(|b| b.0).unwrap_or(Value::Null);
    let model = match body.get("model") {
        Some(v) => chat_model_value(v)?,
        None => None,
    };
    let title = match body.get("title") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) => Some(t.clone()),
        Some(_) => return Err(coded("BAD_REQUEST", "title must be a string").into()),
    };
    let meta = s.chats.create(&project, title, model).await?;
    Ok(Json(chat::summary(&meta)))
}

async fn get_chat(State(s): State<AppState>, UrlPath((id, chat)): UrlPath<(String, String)>) -> ApiResult {
    let (meta, messages) = s.chats.get(&id, &chat)?;
    Ok(Json(json!({ "chat": chat::summary(&meta), "messages": messages })))
}

/// PATCH {title?, model?}: `model: null` clears the chat's model, a missing `model` leaves it alone.
/// Everything is validated before anything changes.
async fn update_chat(State(s): State<AppState>, UrlPath((id, chat)): UrlPath<(String, String)>, Json(b): Json<Value>) -> ApiResult {
    let model = b.get("model").map(chat_model_value).transpose()?;
    let title = match b.get("title") {
        None => None,
        Some(Value::String(t)) => Some(t.clone()),
        Some(_) => return Err(coded("BAD_REQUEST", "title must be a string").into()),
    };
    if model.is_none() && title.is_none() {
        return Err(coded("BAD_REQUEST", "send title and/or model").into());
    }
    let mut meta = s.chats.get(&id, &chat)?.0;
    if let Some(t) = title {
        meta = s.chats.rename(&id, &chat, &t)?;
    }
    if let Some(m) = model {
        meta = s.chats.set_model(&id, &chat, m)?;
    }
    Ok(Json(chat::summary(&meta)))
}

async fn delete_chat(State(s): State<AppState>, UrlPath((id, chat)): UrlPath<(String, String)>) -> ApiResult {
    s.chats.delete(&id, &chat)?;
    ok()
}

#[derive(Deserialize)]
struct TextBody {
    #[serde(default)]
    text: String,
}

async fn send_message(State(s): State<AppState>, UrlPath((id, chat)): UrlPath<(String, String)>, Json(b): Json<TextBody>) -> ApiResult {
    Ok(Json(json!({ "message": s.chats.send_message(&id, &chat, &b.text).await? })))
}

async fn stop_chat(State(s): State<AppState>, UrlPath((id, chat)): UrlPath<(String, String)>) -> ApiResult {
    Ok(Json(json!({ "ok": true, "stopped": s.chats.stop(&id, &chat)? })))
}

async fn compact_chat(State(s): State<AppState>, UrlPath((id, chat)): UrlPath<(String, String)>) -> Result<(StatusCode, Json<Value>), ApiError> {
    s.chats.meta(&id, &chat)?;
    s.chats.start_compaction(&id, &chat)?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))))
}

fn handoff_json((content, updated_at): (String, Option<String>)) -> ApiResult {
    Ok(Json(json!({ "content": content, "updatedAt": updated_at })))
}

async fn get_handoff(State(s): State<AppState>, UrlPath((id, chat)): UrlPath<(String, String)>) -> ApiResult {
    handoff_json(s.chats.read_handoff(&id, &chat)?)
}

#[derive(Deserialize)]
struct ContentBody {
    #[serde(default)]
    content: String,
}

async fn put_handoff(State(s): State<AppState>, UrlPath((id, chat)): UrlPath<(String, String)>, Json(b): Json<ContentBody>) -> ApiResult {
    handoff_json(s.chats.write_handoff(&id, &chat, &b.content)?)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StartBody {
    prompt: Option<String>,
    workflow: Option<String>,
    model_override: Option<String>,
    /// Uncommitted changes in the project folder: "commit" or "ignore" (see `Engine::create_run`).
    uncommitted: Option<String>,
}

async fn start_proposal(State(s): State<AppState>, UrlPath((id, chat, pid)): UrlPath<(String, String, String)>, body: Option<Json<StartBody>>) -> ApiResult {
    let b = body.map(|b| b.0).unwrap_or_default();
    let (message, run) = s.chats.start_proposal(&id, &chat, &pid, b.prompt, b.workflow, b.model_override, b.uncommitted).await?;
    Ok(Json(json!({ "message": message, "run": run })))
}

async fn dismiss_proposal(State(s): State<AppState>, UrlPath((id, chat, pid)): UrlPath<(String, String, String)>) -> ApiResult {
    Ok(Json(json!({ "message": s.chats.dismiss_proposal(&id, &chat, &pid)? })))
}

// ---------------------------------------------------------------- library

async fn generate_def(Json(b): Json<generate::GenerateRequest>) -> ApiResult {
    let description = generate::validate_description(&b.description)?;
    let model = generate::validate_model(b.model.as_deref())?;
    let project = b.project_id.as_deref().map(projects::get_project).transpose()?;
    let ctx = generate::context_for(b.kind, project.as_ref(), model);
    let cancel = tokio_util::sync::CancellationToken::new();
    // A client disconnect drops this future, which cancels the model call and kills claude.
    let _stop = cancel.clone().drop_guard();
    to_json(generate::generate(b.kind, &description, &ctx, |req| generate::run_model(req, cancel.clone())).await?)
}

async fn revise_def(Json(b): Json<generate::ReviseRequest>) -> ApiResult {
    let instruction = generate::validate_instruction(&b.instruction)?;
    let model = generate::validate_model(b.model.as_deref())?;
    let project = b.project_id.as_deref().map(projects::get_project).transpose()?;
    let current = generate::find_current(b.kind, &b.name, project.as_ref())?;
    let ctx = generate::context_for(b.kind, project.as_ref(), model);
    let cancel = tokio_util::sync::CancellationToken::new();
    let _stop = cancel.clone().drop_guard();
    to_json(generate::revise(&current, &instruction, &ctx, |req| generate::run_model(req, cancel.clone())).await?)
}

async fn get_settings() -> ApiResult {
    to_json(settings::get())
}

/// Takes the raw body so malformed JSON is a 400 like every other invalid input (axum's `Json` gives 422).
async fn put_settings(body: Bytes) -> ApiResult {
    let patch: Value = serde_json::from_slice(&body).map_err(|e| coded("BAD_REQUEST", format!("invalid JSON body: {e}")))?;
    to_json(settings::update(&patch)?)
}

async fn reset_settings() -> ApiResult {
    to_json(settings::reset()?)
}

async fn get_modes() -> ApiResult {
    Ok(Json(library::mode_preview()))
}

/// Connection routes always answer 200: problems are part of the payload.
async fn get_connections() -> ApiResult {
    to_json(connections::status(&connections::Probe::from_env()).await)
}

async fn test_claude_connection() -> ApiResult {
    to_json(connections::test_claude(&connections::Probe::from_env(), std::time::Duration::from_secs(20)).await)
}

async fn get_library(Query(q): Query<Scope>) -> ApiResult {
    let project_path = q.project_path()?;
    let (agents, (workflows, errors)) = match &q.project {
        Some(id) => {
            let project = projects::get_project(id)?;
            (library::load_project_agents(&project), library::load_project_workflows(&project))
        }
        None => (library::load_agents(None), library::load_workflows(None)),
    };
    let mode = settings::library_mode();
    let workflows: Vec<Value> = workflows
        .into_values()
        .map(|w| {
            let warnings = library::hidden_agent_warnings(&w, project_path.as_deref(), mode);
            let mut v = serde_json::to_value(&w).unwrap_or_default();
            if !warnings.is_empty() {
                v["warnings"] = json!(warnings);
            }
            v
        })
        .collect();
    Ok(Json(json!({
        "agents": agents.into_values().collect::<Vec<_>>(),
        "workflows": workflows,
        "errors": errors,
    })))
}

#[derive(Deserialize)]
struct AgentBody {
    layer: Option<String>,
    agent: AgentInput,
}

async fn put_agent(Query(q): Query<Scope>, Json(b): Json<AgentBody>) -> ApiResult {
    let layer = editable_layer(b.layer.as_deref())?;
    if b.agent.name.trim().is_empty() || b.agent.prompt.trim().is_empty() {
        return Err(anyhow::anyhow!("agent needs a name and a prompt").into());
    }
    let p = if layer == Layer::Project { q.project_path()? } else { None };
    Ok(Json(json!({ "path": library::save_agent(layer, &b.agent, p.as_deref())? })))
}

async fn delete_agent(UrlPath(name): UrlPath<String>, Query(q): Query<Scope>) -> ApiResult {
    let layer = editable_layer(q.layer.as_deref())?;
    let p = if layer == Layer::Project { q.project_path()? } else { None };
    library::delete_from_layer("agents", layer, &name, p.as_deref())?;
    ok()
}

async fn agent_raw(UrlPath(name): UrlPath<String>, Query(q): Query<Scope>) -> ApiResult {
    let agents = library::load_agents(q.project_path()?.as_deref());
    let a = agents.get(&name).ok_or_else(|| anyhow::anyhow!("not found"))?;
    let tools = serde_yaml::Value::Sequence(a.tools.iter().map(|t| serde_yaml::Value::String(t.clone())).collect());
    Ok(Json(json!({ "raw": library::agent_to_markdown(&a.name, &a.description, a.model.as_deref(), a.effort.as_deref(), tools, &a.prompt) })))
}

#[derive(Deserialize)]
struct WorkflowBody {
    layer: Option<String>,
    #[serde(default)]
    raw: String,
}

async fn put_workflow(Query(q): Query<Scope>, Json(b): Json<WorkflowBody>) -> ApiResult {
    let layer = editable_layer(b.layer.as_deref())?;
    let p = if layer == Layer::Project { q.project_path()? } else { None };
    Ok(Json(json!({ "path": library::save_workflow(layer, &b.raw, p.as_deref())? })))
}

/// `?project=` and `?layer=` say where the workflow would be saved, so `extends` resolves as it will after saving.
async fn validate_workflow(Query(q): Query<Scope>, Json(b): Json<RawBody>) -> ApiResult {
    let p = q.project_path()?;
    let layer = match q.layer.as_deref() {
        Some(l) => editable_layer(Some(l))?,
        None if p.is_some() => Layer::Project,
        None => Layer::Global,
    };
    Ok(Json(match library::parse_workflow_in(&b.raw, layer, p.as_deref()) {
        Ok(w) => json!({ "ok": true, "workflow": w }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }))
}

async fn delete_workflow(UrlPath(name): UrlPath<String>, Query(q): Query<Scope>) -> ApiResult {
    let layer = editable_layer(q.layer.as_deref())?;
    let p = if layer == Layer::Project { q.project_path()? } else { None };
    library::delete_from_layer("workflows", layer, &name, p.as_deref())?;
    ok()
}

// ---------------------------------------------------------------- runs

async fn list_runs(State(s): State<AppState>, Query(q): Query<Scope>) -> ApiResult {
    to_json(s.engine.store.list(q.project.as_deref()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateRun {
    project_id: String,
    #[serde(default)]
    prompt: String,
    workflow: Option<String>,
    model_override: Option<String>,
    /// Uncommitted changes in the project folder: "commit" or "ignore" (see `Engine::create_run`).
    uncommitted: Option<String>,
}

async fn create_run(State(s): State<AppState>, Json(b): Json<CreateRun>) -> ApiResult {
    to_json(s.engine.create_run(&b.project_id, &b.prompt, b.workflow, b.model_override, b.uncommitted.as_deref()).await?)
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
    /// "small" or "full"; absent = let the router decide.
    #[serde(default)]
    size: Option<FollowUpSize>,
}

#[derive(Deserialize)]
struct ReviewBody {
    action: String,
    note: Option<String>,
}

#[derive(Deserialize)]
struct BulkReviewBody {
    action: String,
    note: Option<String>,
    /// Empty or absent = every open criterion.
    #[serde(default)]
    ids: Vec<String>,
}

async fn review_criteria(State(s): State<AppState>, UrlPath(id): UrlPath<String>, Json(b): Json<BulkReviewBody>) -> ApiResult {
    to_json(s.engine.review_criteria(&id, &b.ids, &b.action, b.note)?)
}

async fn review_criterion(State(s): State<AppState>, UrlPath((id, cid)): UrlPath<(String, String)>, Json(b): Json<ReviewBody>) -> ApiResult {
    to_json(s.engine.review_criterion(&id, &cid, &b.action, b.note)?)
}

async fn follow_up(State(s): State<AppState>, UrlPath(id): UrlPath<String>, Json(b): Json<FollowUpBody>) -> ApiResult {
    to_json(s.engine.follow_up(&id, &b.message, b.size).await?)
}

async fn approve(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    s.engine.approve(&id)?;
    ok()
}

#[derive(Deserialize)]
struct Feedback {
    #[serde(default)]
    feedback: String,
}

async fn reject(State(s): State<AppState>, UrlPath(id): UrlPath<String>, Json(b): Json<Feedback>) -> ApiResult {
    s.engine.reject(&id, &b.feedback)?;
    ok()
}

async fn cancel(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    s.engine.cancel(&id)?;
    ok()
}

async fn resume(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    s.engine.resume(&id)?;
    ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkipBody {
    stage_id: String,
}

async fn skip_stage(State(s): State<AppState>, UrlPath(id): UrlPath<String>, Json(b): Json<SkipBody>) -> ApiResult {
    s.engine.skip_stage(&id, &b.stage_id)?;
    ok()
}

#[derive(Deserialize, Default)]
struct MergeBody {
    /// What to do with uncommitted changes in the project folder: "commit" or "stash".
    uncommitted: Option<String>,
    /// Commit message when uncommitted = "commit".
    message: Option<String>,
}

async fn merge(State(s): State<AppState>, UrlPath(id): UrlPath<String>, body: Option<Json<MergeBody>>) -> ApiResult {
    let b = body.map(|b| b.0).unwrap_or_default();
    let note = s.engine.merge_run(&id, b.uncommitted.as_deref(), b.message).await?;
    Ok(Json(json!({ "ok": true, "note": note })))
}

async fn diff(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    let d = s.engine.run_diff(&id).await?;
    Ok(Json(json!({ "stat": d.stat, "patch": d.patch, "files": d.files })))
}

async fn list_artifacts(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    let run = s.engine.store.snapshot(&id)?;
    let mut items: Vec<Value> = fs::read_dir(&run.artifacts_dir)
        .map(|d| d.flatten().map(|e| json!({ "name": e.file_name().to_string_lossy(), "size": e.metadata().map(|m| m.len()).unwrap_or(0) })).collect())
        .unwrap_or_default();
    items.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(Json(Value::Array(items)))
}

/// Only plain file names: no directories, no traversal.
fn plain_name(name: &str) -> Result<&str, ApiError> {
    if Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name) && name != ".." {
        Ok(name)
    } else {
        Err(anyhow::anyhow!("bad path").into())
    }
}

fn text(body: String) -> Response {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response()
}

async fn get_artifact(State(s): State<AppState>, UrlPath((id, name)): UrlPath<(String, String)>) -> Result<Response, ApiError> {
    let run = s.engine.store.snapshot(&id)?;
    Ok(text(fs::read_to_string(Path::new(&run.artifacts_dir).join(plain_name(&name)?))?))
}

async fn get_log(State(s): State<AppState>, UrlPath((id, inv)): UrlPath<(String, String)>) -> Result<Response, ApiError> {
    let file = s.engine.store.dir(&id)?.join("logs").join(format!("{}.jsonl", plain_name(&inv)?));
    Ok(text(fs::read_to_string(file)?))
}

// ---------------------------------------------------------------- desktop

async fn pick_folder(State(s): State<AppState>) -> ApiResult {
    let hooks = s.desktop.clone().ok_or_else(|| anyhow::anyhow!("folder picker is only available in the desktop app"))?;
    let path = tokio::task::spawn_blocking(move || (hooks.pick_folder)()).await?;
    Ok(Json(json!({ "path": path })))
}

async fn open_external(State(s): State<AppState>, Json(b): Json<HashMap<String, String>>) -> ApiResult {
    let hooks = s.desktop.clone().ok_or_else(|| anyhow::anyhow!("only available in the desktop app"))?;
    let url = b.get("url").cloned().unwrap_or_default();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(anyhow::anyhow!("only http(s) links can be opened").into());
    }
    (hooks.open_url)(&url);
    ok()
}

// ---------------------------------------------------------------- live feed

async fn ws(State(s): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| feed(socket, s))
}

async fn feed(mut socket: WebSocket, s: AppState) {
    let mut rx = s.engine.store.events.subscribe();
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(text) => {
                    if socket.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn state() -> AppState {
        let engine = Engine::new(Arc::new(Store::new()));
        AppState { chats: ChatManager::new(engine.clone(), 4399), engine, desktop: None }
    }

    fn is_bad_request(e: &anyhow::Error) -> bool {
        e.downcast_ref::<Coded>().map(|c| c.code) == Some("BAD_REQUEST")
    }

    #[test]
    fn chat_model_values() {
        assert_eq!(chat_model_value(&json!(null)).unwrap(), None);
        assert_eq!(chat_model_value(&json!(" Haiku ")).unwrap().as_deref(), Some("haiku"));
        for bad in [json!("gpt-4"), json!(""), json!(3), json!(["opus"]), json!({})] {
            assert!(is_bad_request(&chat_model_value(&bad).unwrap_err()), "{bad}");
        }
    }

    #[tokio::test]
    async fn patch_chat_validates_before_touching_anything() {
        for body in [json!({"model": "gpt-4"}), json!({"model": 5}), json!({}), json!({"other": 1}), json!({"title": 5}), json!({"title": "ok", "model": "bad"})] {
            let r = update_chat(State(state()), UrlPath(("p".into(), "c".into())), Json(body.clone())).await;
            let e = r.err().unwrap_or_else(|| panic!("{body} should fail")).0;
            assert!(is_bad_request(&e), "{body}: {e}");
        }
        // a valid body reaches the chat lookup (unknown chat), not a validation error
        let e = update_chat(State(state()), UrlPath(("p".into(), "nope".into())), Json(json!({"model": null}))).await.err().unwrap().0;
        assert_eq!(e.downcast_ref::<Coded>().map(|c| c.code), Some("NOT_FOUND"));
    }
}
