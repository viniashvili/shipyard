//! Small OS-dependent decisions kept pure (OS name passed in) so both branches are testable anywhere.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Shell used to resolve the login PATH when `$SHELL` is unset.
pub fn default_shell(os: &str) -> &'static str {
    if os == "macos" { "/bin/zsh" } else { "/bin/sh" }
}

/// PATH used when the login shell can't be queried: common tool locations in front of `current`.
pub fn fallback_path(os: &str, home: &Path, current: &str) -> String {
    if os == "macos" {
        format!("/opt/homebrew/bin:/usr/local/bin:{current}")
    } else {
        format!(
            "{}/.local/bin:/usr/local/bin:/usr/bin:{current}",
            home.display()
        )
    }
}

/// Whether `dir` is one of the entries of `path`.
pub fn dir_on_path(dir: &Path, path: &OsStr) -> bool {
    std::env::split_paths(path).any(|p| p == dir)
}

/// Where the desktop app links the bundled CLI on Linux.
pub fn user_cli_link(home: &Path) -> PathBuf {
    home.join(".local").join("bin").join("shipyard")
}

/// A Wayland session (Hyprland included), judged from the environment through `get`.
#[cfg(any(target_os = "linux", test))]
pub fn is_wayland_session(get: impl Fn(&str) -> Option<String>) -> bool {
    let set = |k: &str| get(k).is_some_and(|v| !v.is_empty());
    get("XDG_SESSION_TYPE").is_some_and(|v| v.eq_ignore_ascii_case("wayland"))
        || set("WAYLAND_DISPLAY")
        || set("HYPRLAND_INSTANCE_SIGNATURE")
}

/// WebKitGTK renders a blank window on some Wayland setups unless the DMABUF renderer is disabled.
/// Any value the user already set (even empty or "0") is respected.
#[cfg(any(target_os = "linux", test))]
pub fn needs_dmabuf_workaround(get: impl Fn(&str) -> Option<String>) -> bool {
    is_wayland_session(&get) && get("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn shells() {
        assert_eq!(default_shell("macos"), "/bin/zsh");
        assert_eq!(default_shell("linux"), "/bin/sh");
    }

    #[test]
    fn fallback_paths() {
        let home = Path::new("/home/u");
        assert_eq!(
            fallback_path("macos", home, "/x"),
            "/opt/homebrew/bin:/usr/local/bin:/x"
        );
        let l = fallback_path("linux", home, "/x");
        assert!(
            l.contains("/home/u/.local/bin")
                && l.contains("/usr/local/bin")
                && l.contains("/usr/bin")
                && l.ends_with(":/x")
        );
        assert!(!l.to_lowercase().contains("homebrew"));
    }

    #[test]
    fn path_membership_and_link() {
        let path = std::env::join_paths(["/a/bin", "/b/bin"]).unwrap();
        assert!(dir_on_path(Path::new("/a/bin"), &path));
        assert!(!dir_on_path(Path::new("/c/bin"), &path));
        assert_eq!(
            user_cli_link(Path::new("/home/u")),
            PathBuf::from("/home/u/.local/bin/shipyard")
        );
    }

    #[test]
    fn wayland_detection() {
        assert!(!is_wayland_session(env(&[("XDG_SESSION_TYPE", "x11")])));
        assert!(!is_wayland_session(env(&[("WAYLAND_DISPLAY", "")])));
        assert!(is_wayland_session(env(&[("XDG_SESSION_TYPE", "Wayland")])));
        assert!(is_wayland_session(env(&[("WAYLAND_DISPLAY", "wayland-1")])));
        assert!(is_wayland_session(env(&[(
            "HYPRLAND_INSTANCE_SIGNATURE",
            "abc"
        )])));
    }

    #[test]
    fn dmabuf_workaround_respects_user_value() {
        assert!(needs_dmabuf_workaround(env(&[(
            "XDG_SESSION_TYPE",
            "wayland"
        )])));
        assert!(!needs_dmabuf_workaround(env(&[(
            "XDG_SESSION_TYPE",
            "x11"
        )])));
        assert!(!needs_dmabuf_workaround(env(&[
            ("XDG_SESSION_TYPE", "wayland"),
            ("WEBKIT_DISABLE_DMABUF_RENDERER", "0")
        ])));
        assert!(!needs_dmabuf_workaround(env(&[
            ("WAYLAND_DISPLAY", "w"),
            ("WEBKIT_DISABLE_DMABUF_RENDERER", "")
        ])));
    }
}
