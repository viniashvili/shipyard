//! The orchestrator's guard: a PreToolUse hook script written into each run's folder.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::json;

/// The orchestrator's guard: a PreToolUse hook that stops it from changing files itself, so the work goes to its
/// agents (and through their checks). Their tool calls carry an `agent_id`; its own don't. Bash stays open for
/// reading, tests and builds; only commands that plainly write files are stopped. Returns the settings file.
pub(super) fn write_guard(run_dir: &Path) -> Result<PathBuf> {
    let script = run_dir.join("guard.sh");
    fs::write(&script, GUARD)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
    }
    let quoted = format!("'{}'", script.display().to_string().replace('\'', "'\\''"));
    let settings = json!({ "hooks": { "PreToolUse": [
        { "matcher": "Edit|Write|MultiEdit|NotebookEdit|Bash", "hooks": [{ "type": "command", "command": quoted }] }
    ] } });
    let file = run_dir.join("guard.json");
    fs::write(&file, serde_json::to_string_pretty(&settings)?)?;
    Ok(file)
}

const GUARD: &str = r#"#!/bin/sh
# Shipyard: a run's orchestrator coordinates and its agents change the files. Agents' tool calls carry an agent_id.
input=$(cat)
case "$input" in *'"agent_id"'*) exit 0 ;; esac
if printf '%s' "$input" | grep -q '"tool_name": *"Bash"'; then
  # Reading, tests and builds pass; output thrown away or kept in /tmp is fine.
  cmd=$(printf '%s' "$input" | sed -E -e 's#[0-9&]*>>? *(/dev/null|/tmp/[^ "]*)##g' -e 's#[0-9]*>&[0-9]##g')
  printf '%s' "$cmd" | grep -Eq '(sed|perl) +-[a-zA-Z]*i|(^|[^a-zA-Z_-])tee |[^0-9<>=&-]>>? *[A-Za-z0-9_./~"$\]' || exit 0
fi
echo "Blocked: you are the orchestrator, so you don't change files yourself. Call the agent that fits (e.g. an engineer) with a short brief of the change." >&2
exit 2
"#;
