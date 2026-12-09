//! REST API + WebSocket live feed + static UI. Same routes and JSON as the original TypeScript server.
//! One file per resource; each exposes `routes()` and `router()` merges them under `/api`.

mod agents;
mod chats;
mod connections;
mod library;
mod projects;
mod runs;
mod settings;
mod skills;
mod system;

use std::sync::Arc;

use axum::http::{StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::{CancellationToken, DropGuard};
use tower_http::services::{ServeDir, ServeFile};

use crate::chat::ChatManager;
use crate::engine::Engine;
use crate::error::Error;
use crate::paths::web_dist;
use crate::types::Layer;

/// Native features only the desktop app can provide (folder picker, opening links).
pub struct DesktopHooks {
    /// Opens a native folder dialog; `None` when the user cancels.
    pub pick_folder: Box<dyn Fn() -> Option<String> + Send + Sync>,
    /// Opens a link in the system browser.
    pub open_url: Box<dyn Fn(&str) + Send + Sync>,
}

/// Shared handler state.
#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<Engine>,
    pub chats: Arc<ChatManager>,
    pub desktop: Option<Arc<DesktopHooks>>,
}

type ApiResult = Result<Json<Value>, Error>;

fn ok() -> ApiResult {
    Ok(Json(json!({ "ok": true })))
}

fn to_json<T: serde::Serialize>(v: T) -> ApiResult {
    Ok(Json(serde_json::to_value(v)?))
}

/// Run blocking file/git work off the async executor.
async fn blocking<T, F>(f: F) -> Result<T, Error>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, Error> + Send + 'static,
{
    tokio::task::spawn_blocking(f).await?
}

/// A token cancelled when the guard drops: a client disconnect drops the handler future, which stops the agent.
fn cancel_on_drop() -> (CancellationToken, DropGuard) {
    let token = CancellationToken::new();
    let guard = token.clone().drop_guard();
    (token, guard)
}

#[derive(Deserialize, Default)]
struct Scope {
    project: Option<String>,
    layer: Option<String>,
}

impl Scope {
    /// Library endpoints are optionally scoped to a project: ?project=<id>.
    fn project_path(&self) -> Result<Option<String>, Error> {
        Ok(match &self.project {
            Some(id) => Some(crate::projects::get_project(id)?.path),
            None => None,
        })
    }
}

fn editable_layer(v: Option<&str>) -> Result<Layer, Error> {
    match v {
        Some("global") => Ok(Layer::Global),
        Some("project") => Ok(Layer::Project),
        _ => Err(Error::invalid("layer must be \"global\" or \"project\"")),
    }
}

#[derive(Deserialize)]
struct NamesBody {
    #[serde(default)]
    names: Vec<String>,
}

/// Build the full router: `/api/*`, `/ws`, `/mcp` and the static UI.
pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .merge(projects::routes())
        .merge(library::routes())
        .merge(chats::routes())
        .merge(skills::routes())
        .merge(agents::routes())
        .merge(settings::routes())
        .merge(connections::routes())
        .merge(runs::routes())
        .merge(system::routes())
        // Unknown /api paths are 404s, never the SPA's index.html.
        .fallback(|| async { (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))) });

    let dist = web_dist();
    let app = Router::new()
        .nest("/api", api)
        .route("/ws", get(system::ws))
        .route("/mcp", post(crate::mcp::handler));
    let app = if dist.join("index.html").exists() {
        // A missing hashed asset is a 404, never the page: a WebView holding an old page must not get HTML for its script.
        let assets = ServeDir::new(dist.join("assets"));
        app.nest_service("/assets", assets)
            .fallback_service(
                ServeDir::new(&dist).fallback(ServeFile::new(dist.join("index.html"))),
            )
            .layer(axum::middleware::map_response(no_cache_html))
    } else {
        app.fallback(|| async {
            "UI not built. Run `npm run build`, or `npm run dev:web` for development."
        })
    };
    app.with_state(state)
}

/// The page must be revalidated on every load: it names the current build's hashed assets, and a cached copy from an
/// earlier build points at files that no longer exist (the desktop WebView then shows an empty window).
async fn no_cache_html(mut res: Response) -> Response {
    let html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.starts_with("text/html"));
    if html {
        res.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-cache"),
        );
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Coded;

    #[test]
    fn editable_layer_accepts_only_global_and_project() {
        assert_eq!(editable_layer(Some("global")).unwrap(), Layer::Global);
        assert_eq!(editable_layer(Some("project")).unwrap(), Layer::Project);
        for bad in [None, Some("builtin"), Some("")] {
            assert!(matches!(editable_layer(bad), Err(Error::Invalid(_))));
        }
    }

    #[tokio::test]
    async fn blocking_passes_results_and_coded_errors_through() {
        assert_eq!(blocking(|| Ok(2)).await.unwrap(), 2);
        let e = blocking::<(), _>(|| Err(crate::error::coded("NOT_FOUND", "x").into()))
            .await
            .unwrap_err();
        assert_eq!(
            e.into_anyhow().downcast_ref::<Coded>().map(|c| c.code),
            Some("NOT_FOUND")
        );
    }
}
