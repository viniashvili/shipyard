//! Project chats: sessions, messages, handoff notes and run proposals.

use axum::extract::Path as UrlPath;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiResult, AppState, Error, ok};
use crate::chat;
use crate::error::coded;
use crate::projects;
use crate::system_agents;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{id}/chats", get(list_chats).post(create_chat))
        .route(
            "/projects/{id}/chats/{chat}",
            get(get_chat).patch(update_chat).delete(delete_chat),
        )
        .route("/projects/{id}/chats/{chat}/messages", post(send_message))
        .route("/projects/{id}/chats/{chat}/stop", post(stop_chat))
        .route("/projects/{id}/chats/{chat}/compact", post(compact_chat))
        .route(
            "/projects/{id}/chats/{chat}/handoff",
            get(get_handoff).put(put_handoff),
        )
        .route(
            "/projects/{id}/chats/{chat}/proposals/{pid}/start",
            post(start_proposal),
        )
        .route(
            "/projects/{id}/chats/{chat}/proposals/{pid}/dismiss",
            post(dismiss_proposal),
        )
}

async fn list_chats(State(s): State<AppState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    projects::get_project(&id)?;
    Ok(Json(Value::Array(
        s.chats.list(&id).iter().map(chat::summary).collect(),
    )))
}

const BAD_CHAT_MODEL: &str = "model must be one of opus, sonnet, haiku, or null";

/// A chat model from a request body: null clears, a valid alias is normalized, anything else is a 400.
fn chat_model_value(v: &Value) -> anyhow::Result<Option<String>> {
    match v {
        Value::Null => Ok(None),
        Value::String(m) => system_agents::normalize_chat_model(m)
            .map(Some)
            .ok_or_else(|| coded("BAD_REQUEST", BAD_CHAT_MODEL)),
        _ => Err(coded("BAD_REQUEST", BAD_CHAT_MODEL)),
    }
}

async fn create_chat(
    State(s): State<AppState>,
    UrlPath(id): UrlPath<String>,
    body: Option<Json<Value>>,
) -> ApiResult {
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

async fn get_chat(
    State(s): State<AppState>,
    UrlPath((id, chat)): UrlPath<(String, String)>,
) -> ApiResult {
    let (meta, messages) = s.chats.get(&id, &chat)?;
    Ok(Json(
        json!({ "chat": chat::summary(&meta), "messages": messages }),
    ))
}

/// PATCH {title?, model?}: `model: null` clears the chat's model, a missing `model` leaves it alone.
/// Everything is validated before anything changes.
async fn update_chat(
    State(s): State<AppState>,
    UrlPath((id, chat)): UrlPath<(String, String)>,
    Json(b): Json<Value>,
) -> ApiResult {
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

async fn delete_chat(
    State(s): State<AppState>,
    UrlPath((id, chat)): UrlPath<(String, String)>,
) -> ApiResult {
    s.chats.delete(&id, &chat)?;
    ok()
}

#[derive(Deserialize)]
struct TextBody {
    #[serde(default)]
    text: String,
}

async fn send_message(
    State(s): State<AppState>,
    UrlPath((id, chat)): UrlPath<(String, String)>,
    Json(b): Json<TextBody>,
) -> ApiResult {
    Ok(Json(
        json!({ "message": s.chats.send_message(&id, &chat, &b.text).await? }),
    ))
}

async fn stop_chat(
    State(s): State<AppState>,
    UrlPath((id, chat)): UrlPath<(String, String)>,
) -> ApiResult {
    Ok(Json(
        json!({ "ok": true, "stopped": s.chats.stop(&id, &chat)? }),
    ))
}

async fn compact_chat(
    State(s): State<AppState>,
    UrlPath((id, chat)): UrlPath<(String, String)>,
) -> Result<(StatusCode, Json<Value>), Error> {
    s.chats.meta(&id, &chat)?;
    s.chats.start_compaction(&id, &chat)?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))))
}

fn handoff_json((content, updated_at): (String, Option<String>)) -> ApiResult {
    Ok(Json(json!({ "content": content, "updatedAt": updated_at })))
}

async fn get_handoff(
    State(s): State<AppState>,
    UrlPath((id, chat)): UrlPath<(String, String)>,
) -> ApiResult {
    handoff_json(s.chats.read_handoff(&id, &chat)?)
}

#[derive(Deserialize)]
struct ContentBody {
    #[serde(default)]
    content: String,
}

async fn put_handoff(
    State(s): State<AppState>,
    UrlPath((id, chat)): UrlPath<(String, String)>,
    Json(b): Json<ContentBody>,
) -> ApiResult {
    handoff_json(s.chats.write_handoff(&id, &chat, &b.content)?)
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StartBody {
    prompt: Option<String>,
    model_override: Option<String>,
    /// Uncommitted changes in the project folder: "commit" or "ignore" (see `Engine::create_run`).
    uncommitted: Option<String>,
}

async fn start_proposal(
    State(s): State<AppState>,
    UrlPath((id, chat, pid)): UrlPath<(String, String, String)>,
    body: Option<Json<StartBody>>,
) -> ApiResult {
    let b = body.map(|b| b.0).unwrap_or_default();
    let (message, run) = s
        .chats
        .start_proposal(&id, &chat, &pid, b.prompt, b.model_override, b.uncommitted)
        .await?;
    Ok(Json(json!({ "message": message, "run": run })))
}

async fn dismiss_proposal(
    State(s): State<AppState>,
    UrlPath((id, chat, pid)): UrlPath<(String, String, String)>,
) -> ApiResult {
    Ok(Json(
        json!({ "message": s.chats.dismiss_proposal(&id, &chat, &pid)? }),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::chat::ChatManager;
    use crate::engine::Engine;
    use crate::error::Coded;
    use crate::store::Store;

    fn state() -> AppState {
        let engine = Engine::new(Arc::new(Store::new()));
        AppState {
            chats: ChatManager::new(engine.clone(), 4399),
            engine,
            desktop: None,
        }
    }

    fn is_bad_request(e: &anyhow::Error) -> bool {
        e.downcast_ref::<Coded>().map(|c| c.code) == Some("BAD_REQUEST")
    }

    #[test]
    fn chat_model_values() {
        assert_eq!(chat_model_value(&json!(null)).unwrap(), None);
        assert_eq!(
            chat_model_value(&json!(" Haiku ")).unwrap().as_deref(),
            Some("haiku")
        );
        for bad in [
            json!("gpt-4"),
            json!(""),
            json!(3),
            json!(["opus"]),
            json!({}),
        ] {
            assert!(
                is_bad_request(&chat_model_value(&bad).unwrap_err()),
                "{bad}"
            );
        }
    }

    #[tokio::test]
    async fn patch_chat_validates_before_touching_anything() {
        for body in [
            json!({"model": "gpt-4"}),
            json!({"model": 5}),
            json!({}),
            json!({"other": 1}),
            json!({"title": 5}),
            json!({"title": "ok", "model": "bad"}),
        ] {
            let r = update_chat(
                State(state()),
                UrlPath(("p".into(), "c".into())),
                Json(body.clone()),
            )
            .await;
            let e = r
                .err()
                .unwrap_or_else(|| panic!("{body} should fail"))
                .into_anyhow();
            assert!(is_bad_request(&e), "{body}: {e}");
        }
        // a valid body reaches the chat lookup (unknown chat), not a validation error
        let e = update_chat(
            State(state()),
            UrlPath(("p".into(), "nope".into())),
            Json(json!({"model": null})),
        )
        .await
        .err()
        .unwrap()
        .into_anyhow();
        assert_eq!(e.downcast_ref::<Coded>().map(|c| c.code), Some("NOT_FOUND"));
    }
}
