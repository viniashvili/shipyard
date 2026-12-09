//! Native-app behaviour that is still decided by pure logic: the context menu of text fields and selections,
//! shortcuts the app must not treat as its own, and which links open in the system browser.
//! Browser-only behaviour (init script marker, DOM listeners) has no native equivalent.

/// An action of the text context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// Cut the selection.
    Cut,
    /// Copy the selection.
    Copy,
    /// Paste the clipboard.
    Paste,
    /// Select everything.
    SelectAll,
}

/// One entry of the context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// What it does.
    pub action: MenuAction,
    /// Menu text.
    pub label: &'static str,
    /// Shown greyed out.
    pub disabled: bool,
}

/// What a right click should do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextMenuDecision {
    /// Show nothing.
    Block,
    /// Show this menu.
    Menu(Vec<MenuItem>),
}

/// The text field under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    /// Cannot be edited (read-only or disabled).
    pub read_only: bool,
}

fn item(action: MenuAction, label: &'static str, disabled: bool) -> MenuItem {
    MenuItem {
        action,
        label,
        disabled,
    }
}

/// Decision for a right click: a full menu on a text field, Copy + Select All on selected text, else nothing.
pub fn decide_context_menu(field: Option<Field>, has_selection: bool) -> ContextMenuDecision {
    if let Some(f) = field {
        return ContextMenuDecision::Menu(vec![
            item(MenuAction::Cut, "Cut", f.read_only || !has_selection),
            item(MenuAction::Copy, "Copy", !has_selection),
            item(MenuAction::Paste, "Paste", f.read_only),
            item(MenuAction::SelectAll, "Select All", false),
        ]);
    }
    if has_selection {
        return ContextMenuDecision::Menu(vec![
            item(MenuAction::Copy, "Copy", false),
            item(MenuAction::SelectAll, "Select All", false),
        ]);
    }
    ContextMenuDecision::Block
}

/// A key press with its modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyLike<'a> {
    /// Key name, e.g. `r`, `F5`, `ArrowLeft`.
    pub key: &'a str,
    /// Control held.
    pub ctrl: bool,
    /// Command held.
    pub meta: bool,
    /// Shift held.
    pub shift: bool,
    /// Alt held.
    pub alt: bool,
}

/// True for keys that would reload, navigate history or zoom in a browser shell; the app ignores them.
/// Zoom stays blocked in dev too: the app has no zoom of its own.
pub fn is_blocked_shortcut(e: &KeyLike<'_>, dev: bool) -> bool {
    let m = e.ctrl || e.meta;
    let k = e.key.to_lowercase();
    if m && !e.alt && matches!(k.as_str(), "+" | "=" | "-" | "_" | "0") {
        return true;
    }
    if dev {
        return false;
    }
    k == "f5"
        || (m && k == "r")
        || (e.alt && !m && matches!(k.as_str(), "arrowleft" | "arrowright"))
        || (e.meta && matches!(k.as_str(), "[" | "]"))
}

fn origin(url: &str) -> Option<&str> {
    let rest_at = url.find("://")? + 3;
    let end = url[rest_at..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| rest_at + i);
    Some(&url[..end])
}

/// The external http(s) URL a link click should open in the system browser, or `None` to leave it alone
/// (relative links, other schemes, and links to `base`'s own origin).
pub fn external_href(href: &str, base: &str) -> Option<String> {
    let href = href.trim();
    let scheme_ok = ["http://", "https://"]
        .iter()
        .any(|s| href.to_lowercase().starts_with(s));
    if !scheme_ok {
        return None;
    }
    (origin(href)?.to_lowercase() != origin(base).unwrap_or_default().to_lowercase())
        .then(|| href.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> KeyLike<'_> {
        KeyLike {
            key: k,
            ctrl: false,
            meta: false,
            shift: false,
            alt: false,
        }
    }

    fn labels(d: &ContextMenuDecision) -> Vec<&'static str> {
        match d {
            ContextMenuDecision::Menu(items) => items.iter().map(|i| i.label).collect(),
            ContextMenuDecision::Block => vec![],
        }
    }

    #[test]
    fn blocks_on_chrome() {
        assert_eq!(decide_context_menu(None, false), ContextMenuDecision::Block);
    }

    #[test]
    fn shows_the_full_menu_on_text_fields() {
        let d = decide_context_menu(Some(Field { read_only: false }), false);
        assert_eq!(labels(&d), ["Cut", "Copy", "Paste", "Select All"]);
        let ContextMenuDecision::Menu(items) = d else {
            panic!("menu")
        };
        assert!(items[0].disabled && items[1].disabled && !items[2].disabled && !items[3].disabled);
        let ContextMenuDecision::Menu(items) =
            decide_context_menu(Some(Field { read_only: false }), true)
        else {
            panic!("menu")
        };
        assert!(items.iter().all(|i| !i.disabled));
    }

    #[test]
    fn disables_paste_and_cut_on_read_only_fields() {
        let ContextMenuDecision::Menu(items) =
            decide_context_menu(Some(Field { read_only: true }), true)
        else {
            panic!("menu")
        };
        let off = |a| items.iter().find(|i| i.action == a).map(|i| i.disabled);
        assert_eq!(
            (
                off(MenuAction::Paste),
                off(MenuAction::Cut),
                off(MenuAction::Copy)
            ),
            (Some(true), Some(true), Some(false))
        );
    }

    #[test]
    fn offers_copy_and_select_all_on_selected_text() {
        assert_eq!(
            labels(&decide_context_menu(None, true)),
            ["Copy", "Select All"]
        );
    }

    #[test]
    fn never_lists_browser_items() {
        let all = labels(&decide_context_menu(Some(Field { read_only: false }), true)).join(" ");
        for bad in ["Back", "Forward", "Reload", "Save", "Print", "Inspect"] {
            assert!(!all.contains(bad));
        }
    }

    #[test]
    fn blocks_reload_history_and_zoom_keys() {
        let cases = [
            key("F5"),
            KeyLike {
                meta: true,
                ..key("r")
            },
            KeyLike {
                ctrl: true,
                shift: true,
                ..key("R")
            },
            KeyLike {
                alt: true,
                ..key("ArrowLeft")
            },
            KeyLike {
                alt: true,
                ..key("ArrowRight")
            },
            KeyLike {
                meta: true,
                ..key("[")
            },
            KeyLike {
                meta: true,
                ..key("]")
            },
            KeyLike {
                meta: true,
                ..key("=")
            },
            KeyLike {
                ctrl: true,
                ..key("-")
            },
            KeyLike {
                meta: true,
                ..key("0")
            },
        ];
        for c in cases {
            assert!(is_blocked_shortcut(&c, false), "{c:?}");
        }
    }

    #[test]
    fn allows_cmd_k_and_ordinary_keys_and_keeps_reload_in_dev() {
        assert!(!is_blocked_shortcut(
            &KeyLike {
                meta: true,
                ..key("k")
            },
            false
        ));
        assert!(!is_blocked_shortcut(&key("a"), false));
        assert!(!is_blocked_shortcut(&key("ArrowLeft"), false));
        assert!(!is_blocked_shortcut(&key("F5"), true));
        assert!(is_blocked_shortcut(
            &KeyLike {
                meta: true,
                ..key("=")
            },
            true
        ));
    }

    #[test]
    fn external_href_returns_foreign_http_links_only() {
        let base = "http://127.0.0.1:4317/";
        assert_eq!(
            external_href("https://example.com/x", base).as_deref(),
            Some("https://example.com/x")
        );
        assert_eq!(external_href("#top", base), None);
        assert_eq!(external_href("/chat", base), None);
        assert_eq!(external_href("mailto:a@b.c", base), None);
        assert_eq!(external_href("http://127.0.0.1:4317/runs/1", base), None);
        assert_eq!(
            external_href("http://127.0.0.1:9999/", base).as_deref(),
            Some("http://127.0.0.1:9999/")
        );
    }
}
