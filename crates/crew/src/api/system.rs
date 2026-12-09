//! Project knowledge (lessons, briefs, guides), desktop-only hooks and the WebSocket live feed.

use std::collections::HashMap;
use std::path::Path;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as UrlPath, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use super::{ApiResult, AppState, Error, blocking, ok, to_json};
use crate::projects;
use crate::{briefs, guides, lessons};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{id}/lessons", get(get_lessons))
        .route("/projects/{id}/lessons/remove", post(remove_lesson))
        .route("/projects/{id}/briefs", get(get_briefs))
        .route("/projects/{id}/briefs/regenerate", post(regenerate_briefs))
        .route("/projects/{id}/guides", get(get_guides))
        .route("/projects/{id}/guides/remove", post(remove_guide))
        .route("/pick-folder", post(pick_folder))
        .route("/open-external", post(open_external))
}

async fn get_lessons(UrlPath(id): UrlPath<String>) -> ApiResult {
    let project = projects::get_project(&id)?;
    blocking(move || {
        Ok(Json(serde_json::to_value(lessons::load(
            &project.id,
            Path::new(&project.path),
        ))?))
    })
    .await
}

async fn get_briefs(UrlPath(id): UrlPath<String>) -> ApiResult {
    projects::get_project(&id)?;
    to_json(briefs::load(&id))
}

/// Re-read the project and rewrite every enabled agent's brief (takes a minute or so).
async fn regenerate_briefs(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    to_json(s.engine.retailor(&id).await?)
}

async fn get_guides(UrlPath(id): UrlPath<String>) -> ApiResult {
    let project = projects::get_project(&id)?;
    blocking(move || {
        Ok(Json(serde_json::to_value(guides::list(
            &project.id,
            Path::new(&project.path),
        ))?))
    })
    .await
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

/// Delete a how-to guide; it leaves the project with the next merge.
async fn remove_guide(UrlPath(id): UrlPath<String>, Json(b): Json<NameBody>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let repo = Path::new(&project.path);
    guides::apply(
        &project.id,
        repo,
        &[guides::Change {
            name: b.name,
            remove: true,
            ..Default::default()
        }],
    )?;
    to_json(guides::list(&project.id, repo))
}

#[derive(Deserialize)]
struct RemoveLessonBody {
    #[serde(rename = "for")]
    scope: String,
    rule: String,
}

/// Drop one lesson; it leaves the project's skills with the next merge.
async fn remove_lesson(UrlPath(id): UrlPath<String>, Json(b): Json<RemoveLessonBody>) -> ApiResult {
    let project = projects::get_project(&id)?;
    let repo = Path::new(&project.path);
    let change = lessons::Change {
        scope: b.scope,
        add: vec![],
        remove: vec![b.rule],
    };
    lessons::apply(&project.id, repo, &[change])?;
    to_json(lessons::load(&project.id, repo))
}

async fn pick_folder(State(s): State<AppState>) -> ApiResult {
    let hooks = s
        .desktop
        .clone()
        .ok_or_else(|| Error::invalid("folder picker is only available in the desktop app"))?;
    let path = tokio::task::spawn_blocking(move || (hooks.pick_folder)()).await?;
    Ok(Json(json!({ "path": path })))
}

async fn open_external(
    State(s): State<AppState>,
    Json(b): Json<HashMap<String, String>>,
) -> ApiResult {
    let hooks = s
        .desktop
        .clone()
        .ok_or_else(|| Error::invalid("only available in the desktop app"))?;
    let url = b.get("url").cloned().unwrap_or_default();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(Error::invalid("only http(s) links can be opened"));
    }
    (hooks.open_url)(&url);
    ok()
}

// ---------------------------------------------------------------- live feed

pub(super) async fn ws(State(s): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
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
