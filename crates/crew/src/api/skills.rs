//! Skills: a project's own, the global library store, agent skill needs, and the guided skill setup.

use std::path::Path;

use axum::extract::{Path as UrlPath, Query};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiResult, AppState, Error, NamesBody, blocking, cancel_on_drop, ok, to_json};
use crate::generate;
use crate::library;
use crate::projects;
use crate::skills::{self, global, setup};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{id}/skills", get(list_skills))
        .route("/projects/{id}/skills/preview", post(preview_skills))
        .route("/projects/{id}/skills/install", post(install_skills))
        .route("/projects/{id}/skills/new", post(create_skill))
        .route("/projects/{id}/skills/{name}", delete(remove_skill))
        .route("/projects/{id}/skills/{name}/setup", post(setup_skill))
        .route("/skill-setups/{sid}/write", post(write_setup))
        .route("/skill-setups/{sid}/save", post(save_setup))
        .route("/skill-setups/{sid}", delete(discard_setup))
        .route("/projects/{id}/agent-skills", get(agent_skills))
        .route(
            "/projects/{id}/agent-skills/install",
            post(install_agent_skills),
        )
        .route("/projects/{id}/agent-skills/set", post(set_agent_skill))
        .route(
            "/library/skills",
            get(list_library_skills).post(create_library_skill),
        )
        .route("/library/skills/generate", post(generate_library_skill))
        .route("/library/skills/preview", post(preview_library_skills))
        .route("/library/skills/install", post(install_library_skills))
        .route("/library/skills/migrate", post(migrate_library_skills))
        .route(
            "/library/skills/{name}",
            get(get_library_skill)
                .put(update_library_skill)
                .delete(delete_library_skill),
        )
}

// ---------------------------------------------------------------- project skills

async fn list_skills(UrlPath(id): UrlPath<String>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let root = Path::new(&project.path);
    let agent_skills = projects::load_config(&project)
        .agent_skills
        .unwrap_or_default();
    Ok(Json(
        json!({ "skills": skills::list(root), "personal": skills::personal(), "setUp": setup::set_up(root).await, "agentSkills": agent_skills }),
    ))
}

#[derive(Deserialize)]
struct AgentSkillBody {
    agent: String,
    skill: String,
    on: bool,
}

/// An agent starts with a skill in this project (or no longer does).
async fn set_agent_skill(UrlPath(id): UrlPath<String>, Json(b): Json<AgentSkillBody>) -> ApiResult {
    let project = projects::get_project(&id)?;
    Ok(Json(
        json!({ "agentSkills": library::set_agent_skill(&project, &b.agent, &b.skill, b.on)? }),
    ))
}

#[derive(Deserialize)]
struct NewSkillBody {
    name: String,
    description: String,
    body: String,
}

async fn create_skill(UrlPath(id): UrlPath<String>, Json(b): Json<NewSkillBody>) -> ApiResult {
    let project = projects::get_project(&id)?;
    to_json(skills::create(Path::new(&project.path), &b.name, &b.description, &b.body).await?)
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

async fn install_skills(
    UrlPath(id): UrlPath<String>,
    Json(b): Json<InstallSkillsBody>,
) -> ApiResult {
    let project = projects::get_project(&id)?;
    to_json(
        skills::install(
            Path::new(&project.path),
            &b.preview_id,
            &b.names,
            b.replace,
            b.commit,
        )
        .await?,
    )
}

#[derive(Deserialize, Default)]
struct CommitQuery {
    #[serde(default)]
    commit: bool,
}

async fn remove_skill(
    UrlPath((id, name)): UrlPath<(String, String)>,
    Query(q): Query<CommitQuery>,
) -> ApiResult {
    let project = projects::get_project(&id)?;
    to_json(skills::remove(Path::new(&project.path), &name, q.commit).await?)
}

/// Skills the project's agents use that it doesn't have yet.
async fn agent_skills(UrlPath(id): UrlPath<String>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let agents = library::load_project_agents(&project);
    Ok(Json(
        json!({ "needed": skills::needed(Path::new(&project.path), agents.values()) }),
    ))
}

async fn install_agent_skills(UrlPath(id): UrlPath<String>, Json(b): Json<NamesBody>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let root = Path::new(&project.path);
    let needed = skills::needed(root, library::load_project_agents(&project).values());
    to_json(skills::install_needed(root, &needed, &b.names).await?)
}

// ---------------------------------------------------------------- skill setup

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SetupBody {
    /// Commit the skill first if it isn't (a run only sees committed files).
    #[serde(default)]
    commit_skill: bool,
}

/// Step 1 of setting up a skill: the plan and the questions for the owner (an agent reads the project; ~1 min).
async fn setup_skill(
    UrlPath((id, name)): UrlPath<(String, String)>,
    body: Option<Json<SetupBody>>,
) -> ApiResult {
    let b = body.map(|b| b.0).unwrap_or_default();
    let project = projects::get_project(&id)?;
    // A client disconnect (the dialog closed) drops this future, which stops the agent.
    let (cancel, _stop) = cancel_on_drop();
    to_json(setup::start(&project, &name, b.commit_skill, cancel).await?)
}

#[derive(Deserialize, Default)]
struct AnswersBody {
    #[serde(default)]
    answers: indexmap::IndexMap<String, String>,
}

/// Step 2: write the files with the owner's answers; returns the changes for review.
async fn write_setup(UrlPath(sid): UrlPath<String>, Json(b): Json<AnswersBody>) -> ApiResult {
    let (cancel, _stop) = cancel_on_drop();
    to_json(setup::write(&sid, &b.answers, cancel).await?)
}

#[derive(Deserialize, Default)]
struct SaveBody {
    #[serde(default)]
    overwrite: bool,
}

/// Step 3: copy the files into the project and commit them.
async fn save_setup(UrlPath(sid): UrlPath<String>, body: Option<Json<SaveBody>>) -> ApiResult {
    let b = body.map(|b| b.0).unwrap_or_default();
    to_json(setup::save(&sid, b.overwrite).await?)
}

async fn discard_setup(UrlPath(sid): UrlPath<String>) -> ApiResult {
    setup::discard(&sid).await?;
    ok()
}

// ---------------------------------------------------------------- global skills

async fn list_library_skills() -> ApiResult {
    blocking(|| Ok(Json(json!({ "skills": global::list() })))).await
}

async fn get_library_skill(UrlPath(name): UrlPath<String>) -> ApiResult {
    blocking(move || Ok(Json(serde_json::to_value(global::get(&name)?)?))).await
}

#[derive(Deserialize)]
struct SkillBody {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    body: String,
}

async fn create_library_skill(
    Json(b): Json<SkillBody>,
) -> Result<(StatusCode, Json<Value>), Error> {
    Ok((
        StatusCode::CREATED,
        to_json(global::create(&b.name, &b.description, &b.body)?)?,
    ))
}

async fn update_library_skill(
    UrlPath(name): UrlPath<String>,
    Json(b): Json<SkillBody>,
) -> ApiResult {
    to_json(global::update(&name, &b.description, &b.body)?)
}

#[derive(Deserialize, Default)]
struct ForceQuery {
    #[serde(default)]
    force: bool,
}

async fn delete_library_skill(
    UrlPath(name): UrlPath<String>,
    Query(q): Query<ForceQuery>,
) -> Result<(StatusCode, Json<Value>), Error> {
    Ok(match global::delete(&name, q.force)? {
        global::Deleted::Done { detached } => (
            StatusCode::OK,
            Json(json!({ "ok": true, "detached": detached })),
        ),
        global::Deleted::InUse(agents) => {
            let msg = format!(
                "{name} is used by {}: remove it from them first, or delete anyway",
                agents.join(", ")
            );
            (
                StatusCode::CONFLICT,
                Json(json!({ "error": msg, "code": "CONFLICT", "agents": agents })),
            )
        }
    })
}

#[derive(Deserialize)]
struct GenerateSkillBody {
    #[serde(default)]
    description: String,
    model: Option<String>,
}

async fn generate_library_skill(Json(b): Json<GenerateSkillBody>) -> ApiResult {
    let description = generate::validate_description(&b.description)?;
    let model = generate::validate_model(b.model.as_deref())?;
    let mut ctx = generate::context_for(None, model);
    ctx.existing = global::list().into_iter().map(|s| s.name).collect();
    let (cancel, _stop) = cancel_on_drop();
    to_json(
        global::generate_skill(&description, &ctx, |req| {
            generate::run_model(req, cancel.clone())
        })
        .await?,
    )
}

async fn preview_library_skills(Json(b): Json<SourceBody>) -> ApiResult {
    to_json(global::preview(&b.source).await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallLibrarySkillsBody {
    #[serde(default)]
    preview_id: String,
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    replace: bool,
}

async fn install_library_skills(Json(b): Json<InstallLibrarySkillsBody>) -> ApiResult {
    to_json(global::install(&b.preview_id, &b.names, b.replace)?)
}

async fn migrate_library_skills() -> ApiResult {
    to_json(global::migrate())
}
