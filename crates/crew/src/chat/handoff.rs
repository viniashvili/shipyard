//! The handoff document written before a compaction and injected into the system prompt afterwards.

use std::fs;
use std::path::Path;

use super::types::ChatMeta;

/// File name inside the chat directory.
pub const HANDOFF_FILE: &str = "handoff.md";
/// Most of the handoff injected into the system prompt, in bytes.
pub const HANDOFF_INJECT_MAX: usize = 16 * 1024;
/// Largest handoff the user may save, in bytes.
pub const HANDOFF_PUT_MAX: usize = 64 * 1024;
/// The template headings, in order.
pub const HANDOFF_HEADINGS: [&str; 7] = [
    "# Handoff",
    "## Goal",
    "## Decisions made (and why)",
    "## Current state",
    "## Open questions",
    "## Relevant files / branches / run ids",
    "## Next steps",
];
/// Sent to the assistant on the live session before compacting.
pub const HANDOFF_PROMPT: &str = "The conversation is about to be compacted. Write a handoff so the conversation can continue from it.
Output ONLY the markdown below. No preamble, no code fence. Fill every section; write \"None\" if empty.
Be specific: names, paths, run ids, branch names, numbers. Keep it under 8 KB.
Mention under \"Current state\" any run proposals that still await the user's decision.

# Handoff
## Goal
## Decisions made (and why)
## Current state
## Open questions
## Relevant files / branches / run ids
## Next steps";

/// Cut to at most `max` bytes at a char boundary, marking the cut.
fn clip_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…(truncated)", &s[..end])
}

fn heading_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Force the seven template headings, in order. Missing sections are added empty; extra text is kept.
pub fn normalize_handoff(raw: &str) -> String {
    let mut lines: Vec<&str> = raw.trim().lines().collect();
    if lines
        .first()
        .is_some_and(|l| l.trim_start().starts_with("```"))
    {
        lines.remove(0);
        if lines.last().is_some_and(|l| l.trim() == "```") {
            lines.pop();
        }
    }
    let keys: Vec<String> = HANDOFF_HEADINGS.iter().map(|h| heading_key(h)).collect();
    const CURRENT_STATE: usize = 3;
    let mut bodies: Vec<Vec<&str>> = vec![vec![]; HANDOFF_HEADINGS.len()];
    let mut current: Option<usize> = None;
    for line in lines {
        if line.starts_with('#')
            && let Some(i) = keys.iter().position(|k| *k == heading_key(line))
        {
            current = Some(i);
            continue;
        }
        bodies[current.unwrap_or(CURRENT_STATE)].push(line);
    }
    let sections: Vec<String> = HANDOFF_HEADINGS
        .iter()
        .zip(&bodies)
        .map(|(h, body)| {
            let body = body.join("\n");
            let body = body.trim();
            if body.is_empty() {
                format!("{h}\n")
            } else {
                format!("{h}\n\n{body}\n")
            }
        })
        .collect();
    sections.join("\n")
}

/// The system-prompt section carrying the handoff; None when it is blank.
pub fn handoff_section(content: &str) -> Option<String> {
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    Some(format!(
        "# Handoff from earlier in this conversation\n\n{}",
        clip_bytes(content, HANDOFF_INJECT_MAX)
    ))
}

/// The handoff section for a chat that was compacted at least once and still has a handoff file.
pub(super) fn handoff_injection(meta: &ChatMeta, dir: &Path) -> Option<String> {
    meta.compacted_at.as_ref()?;
    handoff_section(&fs::read_to_string(dir.join(HANDOFF_FILE)).ok()?)
}
