//! Routes. Path strings are identical to the web URLs (`/projects/:id/chat/:cid`, `/library?tab=skills`, ...).

use gpui::App;

use crate::state::AppState;

/// A page of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// `/`: the board of all runs (also the fallback for unknown paths).
    Board,
    /// `/projects/:id[/:tab[/:sub]]`; the Team tab lives at tab `agents`.
    Project {
        /// Project id.
        id: String,
        /// Tab segment: `board`, `agents`, `settings`; none = Chat.
        tab: Option<String>,
        /// Third segment.
        sub: Option<String>,
    },
    /// `/runs/:id`.
    Run {
        /// Run id.
        id: String,
    },
    /// `/crew[?run=:id]`.
    Crew {
        /// Run whose crew is opened.
        run: Option<String>,
    },
    /// `/library[?tab=skills]`.
    Library {
        /// `skills`; none = agents.
        tab: Option<String>,
        /// `?generate=agents`: open the AI "new agent" chat.
        generate: bool,
    },
    /// `/settings[/:group]`.
    Settings {
        /// Open group.
        group: Option<String>,
    },
    /// `/projects/:id/chat/:cid`: a chat inside the project page (`chat_id` may be the draft marker).
    Chat {
        /// Project id.
        project_id: String,
        /// Chat id.
        chat_id: String,
    },
}

fn seg(v: Option<&str>) -> Option<String> {
    v.filter(|s| !s.is_empty()).map(str::to_string)
}

fn query_param(query: &str, name: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

impl Route {
    /// Parse a path (with optional query string). Unknown paths give [`Route::Board`].
    pub fn parse(path: &str) -> Route {
        let (p, query) = path.split_once('?').unwrap_or((path, ""));
        let mut parts = p.split('/').skip(1);
        let (section, id, tab, sub) = (parts.next(), parts.next(), parts.next(), parts.next());
        match (section, seg(id)) {
            (Some("projects"), Some(id)) => match (tab, seg(sub)) {
                (Some("chat"), Some(chat_id)) => Route::Chat {
                    project_id: id,
                    chat_id,
                },
                _ => Route::Project {
                    id,
                    tab: seg(tab),
                    sub: seg(sub),
                },
            },
            (Some("runs"), Some(id)) => Route::Run { id },
            (Some("crew"), _) => Route::Crew {
                run: query_param(query, "run"),
            },
            (Some("library"), _) => Route::Library {
                tab: (query_param(query, "tab").as_deref() == Some("skills"))
                    .then(|| "skills".to_string()),
                generate: query_param(query, "generate").as_deref() == Some("agents"),
            },
            (Some("settings"), group) => Route::Settings { group },
            _ => Route::Board,
        }
    }

    /// The path for this route; `parse(to_path())` returns the same route.
    pub fn to_path(&self) -> String {
        match self {
            Route::Board => "/".into(),
            Route::Project { id, tab: None, .. } => format!("/projects/{id}"),
            Route::Project {
                id,
                tab: Some(t),
                sub: None,
            } => format!("/projects/{id}/{t}"),
            Route::Project {
                id,
                tab: Some(t),
                sub: Some(s),
            } => format!("/projects/{id}/{t}/{s}"),
            Route::Run { id } => format!("/runs/{id}"),
            Route::Crew { run: None } => "/crew".into(),
            Route::Crew { run: Some(r) } => format!("/crew?run={r}"),
            Route::Library { generate: true, .. } => "/library?generate=agents".into(),
            Route::Library {
                tab: None,
                generate: false,
            } => "/library".into(),
            Route::Library {
                tab: Some(t),
                generate: false,
            } => format!("/library?tab={t}"),
            Route::Settings { group: None } => "/settings".into(),
            Route::Settings { group: Some(g) } => format!("/settings/{g}"),
            Route::Chat {
                project_id,
                chat_id,
            } => format!("/projects/{project_id}/chat/{chat_id}"),
        }
    }
}

/// Go to `to` (a path string): updates [`AppState::path`] and emits `AppEvent::PathChanged`.
pub fn navigate(to: &str, cx: &mut App) {
    let state = AppState::global(cx);
    let to = to.to_string();
    state.update(cx, |s, cx| s.set_path(to, cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: &str, tab: Option<&str>, sub: Option<&str>) -> Route {
        Route::Project {
            id: id.into(),
            tab: tab.map(Into::into),
            sub: sub.map(Into::into),
        }
    }

    #[test]
    fn parses_every_page() {
        assert_eq!(Route::parse("/"), Route::Board);
        assert_eq!(Route::parse(""), Route::Board);
        assert_eq!(Route::parse("/nope"), Route::Board);
        assert_eq!(Route::parse("/projects"), Route::Board);
        assert_eq!(Route::parse("/projects/p1"), p("p1", None, None));
        assert_eq!(
            Route::parse("/projects/p1/agents"),
            p("p1", Some("agents"), None)
        );
        assert_eq!(
            Route::parse("/projects/p1/board"),
            p("p1", Some("board"), None)
        );
        assert_eq!(
            Route::parse("/projects/p1/chat/c9"),
            Route::Chat {
                project_id: "p1".into(),
                chat_id: "c9".into()
            }
        );
        assert_eq!(
            Route::parse("/projects/p1/chat"),
            p("p1", Some("chat"), None)
        );
        assert_eq!(Route::parse("/runs/r1"), Route::Run { id: "r1".into() });
        assert_eq!(Route::parse("/crew"), Route::Crew { run: None });
        assert_eq!(
            Route::parse("/crew?run=r2"),
            Route::Crew {
                run: Some("r2".into())
            }
        );
        assert_eq!(
            Route::parse("/library"),
            Route::Library {
                tab: None,
                generate: false
            }
        );
        assert_eq!(
            Route::parse("/library?generate=agents"),
            Route::Library {
                tab: None,
                generate: true
            }
        );
        assert_eq!(
            Route::parse("/library?tab=skills"),
            Route::Library {
                tab: Some("skills".into()),
                generate: false
            }
        );
        assert_eq!(
            Route::parse("/library?tab=other"),
            Route::Library {
                tab: None,
                generate: false
            }
        );
        assert_eq!(Route::parse("/settings"), Route::Settings { group: None });
        assert_eq!(
            Route::parse("/settings/connections"),
            Route::Settings {
                group: Some("connections".into())
            }
        );
    }

    #[test]
    fn round_trips() {
        for path in [
            "/",
            "/projects/p1",
            "/projects/p1/settings",
            "/projects/p1/chat/c1",
            "/runs/r1",
            "/crew",
            "/crew?run=r2",
            "/library",
            "/library?tab=skills",
            "/settings",
            "/settings/workspace",
        ] {
            assert_eq!(Route::parse(path).to_path(), path);
        }
    }
}
