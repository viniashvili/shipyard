//! Setting up an installed skill for a project, as one short conversation instead of a run:
//! 1. `start`: in a scratch checkout of HEAD, an agent reads the skill and the project (read-only) and returns the
//!    files the skill needs plus the questions only the owner can answer, each with a suggested answer.
//! 2. `write`: with the owner's answers, the agent writes those files in the scratch checkout; the changes come back
//!    for review.
//! 3. `save`: the changed files are copied into the project and committed (just those paths); `discard` drops it all.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{blocking, project};
use crate::claude::{self, AgentCall};
use crate::error::coded;
use crate::fsutil::{self, asyncfs};
use crate::git;
use crate::paths::clip;
use crate::system_agents;
use crate::types::Project;

const MAX_QUESTIONS: usize = 8;
const SESSION_TTL: Duration = Duration::from_secs(3 * 60 * 60);
const MAX_DIFF: usize = 40_000;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PlannedFile {
    pub path: String,
    #[serde(default)]
    pub purpose: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: String,
    pub question: String,
    /// One line explaining a term the owner may not know.
    #[serde(default)]
    pub help: String,
    /// The agent's best answer from the project; the form is prefilled with it.
    #[serde(default)]
    pub suggestion: String,
    /// When set, the answer is one of these.
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub setup_id: String,
    pub needs_setup: bool,
    pub summary: String,
    pub files: Vec<PlannedFile>,
    pub questions: Vec<Question>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    /// git's status letter: A(dded), M(odified), D(eleted).
    pub status: String,
    pub diff: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub summary: String,
    pub files: Vec<ChangedFile>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub paths: Vec<String>,
    pub committed: bool,
}

/// Kept on disk between the steps.
#[derive(Serialize, Deserialize)]
struct Session {
    project: PathBuf,
    skill: String,
    model: String,
    plan: Vec<PlannedFile>,
    questions: Vec<Question>,
    changed: Vec<ChangedFile>,
}

fn sessions_root() -> PathBuf {
    std::env::temp_dir().join("shipyard-skill-setup")
}

fn session_dir(id: &str) -> Result<PathBuf> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(coded("BAD_REQUEST", "unknown setup"));
    }
    Ok(sessions_root().join(id))
}

async fn load(id: &str) -> Result<(PathBuf, Session)> {
    let dir = session_dir(id)?;
    let s = asyncfs::read_json::<Session>(&dir.join("session.json"))
        .await
        .ok_or_else(|| coded("NOT_FOUND", "this setup expired; start it again"))?;
    Ok((dir, s))
}

async fn store(dir: &Path, s: &Session) -> Result<()> {
    asyncfs::write_json(&dir.join("session.json"), s).await
}

/// Drop sessions older than the TTL, with their scratch checkouts.
async fn sweep_old(project: &Path) {
    let old = blocking(|| {
        let entries = std::fs::read_dir(sessions_root())
            .into_iter()
            .flatten()
            .flatten();
        entries
            .filter(|e| {
                e.metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .is_some_and(|a| a > SESSION_TTL)
            })
            .map(|e| e.path())
            .collect::<Vec<PathBuf>>()
    })
    .await
    .unwrap_or_default();
    for dir in old {
        discard_dir(project, &dir).await;
    }
}

fn plan_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "needsSetup": { "type": "boolean" },
            "summary": { "type": "string" },
            "files": { "type": "array", "items": { "type": "object", "properties": { "path": { "type": "string" }, "purpose": { "type": "string" } }, "required": ["path", "purpose"] } },
            "questions": {
                "type": "array",
                "maxItems": MAX_QUESTIONS,
                "items": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "question": { "type": "string" },
                        "help": { "type": "string" },
                        "suggestion": { "type": "string" },
                        "options": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["id", "question", "suggestion"]
                }
            }
        },
        "required": ["needsSetup", "summary", "files", "questions"]
    })
}

fn write_schema() -> Value {
    json!({ "type": "object", "properties": { "summary": { "type": "string" } }, "required": ["summary"] })
}

const SYSTEM: &str = "You prepare a Claude Code skill for the project in your working directory, for its owner. \
Nobody can answer questions while you work: never ask, and never wait for input. Write plainly for a non-specialist.";

fn plan_prompt(skill: &str) -> String {
    format!(
        "The skill `{skill}` is installed in `.claude/skills/{skill}`. This step is read-only: don't create or change any file.\n\n\
         1. Read its SKILL.md and the reference files it points to. Work out what it needs in the project before its other \
         commands work well: a setup or init step, project context files it reads (for example PRODUCT.md or DESIGN.md), \
         config files. Only when the skill needs no project files at all, set needsSetup to false and leave files and questions \
         empty. If those files already exist, the owner is here to review and update them: plan to update them and take \
         the suggestions from what they say now.\n\
         2. List those files in `files` (path relative to the project root, and what each is for).\n\
         3. Read the project (README, docs, code, styles, existing notes) and work out as much of their content as you can.\n\
         4. In `questions`, ask only what the skill's setup needs from the owner and the project can't tell you (who the \
         users are, brand, tone, what to avoid), at most {MAX_QUESTIONS}. For each: a short question in plain words, \
         `suggestion` with your best answer from the project (never empty), `help` with one plain sentence when the question \
         uses a term a non-specialist may not know (e.g. what WCAG AA means), and `options` when the answer is one of a few short choices (then `suggestion` must be exactly one of them).\n\
         5. `summary`: two or three sentences on what the setup will create."
    )
}

fn write_prompt(
    skill: &str,
    plan: &[PlannedFile],
    questions: &[Question],
    answers: &IndexMap<String, String>,
) -> String {
    let files: Vec<String> = plan
        .iter()
        .map(|f| format!("- {}: {}", f.path, f.purpose))
        .collect();
    let qa: Vec<String> = questions
        .iter()
        .map(|q| {
            let a = answers
                .get(&q.id)
                .map(|a| a.trim())
                .filter(|a| !a.is_empty())
                .unwrap_or(q.suggestion.as_str());
            let note = if a == q.suggestion.trim() {
                " (the suggested answer, accepted)"
            } else {
                ""
            };
            format!("- {}\n  Answer: {a}{note}", q.question)
        })
        .collect();
    format!(
        "Set up the skill `{skill}` (in `.claude/skills/{skill}`) now.\n\n# Files to create or update\n{}\n\n# The owner's answers\n{}\n\n\
         Write these files in the format the skill expects (follow its own setup or init instructions and templates), using \
         the answers above and what you learn from the project. Everything is answered, so don't add open-questions sections \
         or placeholders. Change nothing else: no application code, tests, styles or skill files. \
         Then return a two-sentence `summary` of what you wrote.",
        if files.is_empty() {
            "(decide from the skill's instructions)".to_string()
        } else {
            files.join("\n")
        },
        if qa.is_empty() {
            "(no questions were needed)".to_string()
        } else {
            qa.join("\n")
        },
    )
}

async fn ask(
    model: &str,
    cwd: &Path,
    log: PathBuf,
    prompt: String,
    tools: &[&str],
    schema: Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let res = claude::run_agent(AgentCall {
        cwd: cwd.to_path_buf(),
        system_prompt: SYSTEM.into(),
        prompt,
        model: model.to_string(),
        effort: None,
        tools: tools.iter().map(|t| t.to_string()).collect(),
        add_dirs: vec![],
        json_schema: Some(schema),
        setting_sources: "project".into(),
        permission_mode: "acceptEdits".into(),
        log_file: log,
        cancel,
        on_activity: Arc::new(|_, _| {}),
        on_spawn: Arc::new(|_| {}),
        env: vec![],
        session: None,
        agents_file: None,
        settings_file: None,
        on_subagent: None,
    })
    .await;
    if res.cancelled {
        bail!("cancelled");
    }
    if !res.ok {
        bail!("the agent failed: {}", res.error.unwrap_or_default());
    }
    res.structured
        .ok_or_else(|| anyhow!("the agent returned no answer"))
}

/// Read the skill and the project; return what the setup will create and the questions for the owner.
pub async fn start(
    project: &Project,
    skill: &str,
    commit_skill: bool,
    cancel: CancellationToken,
) -> Result<Plan> {
    let root = PathBuf::from(&project.path);
    project::ensure_committed(&root, skill, commit_skill).await?;
    sweep_old(&root).await;
    let id = format!("{:016x}", rand::random::<u64>());
    let dir = sessions_root().join(&id);
    let made = dir.clone();
    blocking(move || fsutil::ensure_dir(&made)).await??;
    let wt = dir.join("wt");
    let result = async {
        git::git(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                &wt.to_string_lossy(),
                "HEAD",
            ],
            false,
        )
        .await?;
        let model = system_agents::chat_model(Some(project), None);
        let out = ask(
            &model,
            &wt,
            dir.join("plan.jsonl"),
            plan_prompt(skill),
            &["Read", "Glob", "Grep", "Skill"],
            plan_schema(),
            cancel,
        )
        .await?;
        let needs_setup = out
            .get("needsSetup")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let files: Vec<PlannedFile> =
            serde_json::from_value(out.get("files").cloned().unwrap_or_default())
                .unwrap_or_default();
        let mut questions: Vec<Question> =
            serde_json::from_value(out.get("questions").cloned().unwrap_or_default())
                .unwrap_or_default();
        questions.truncate(MAX_QUESTIONS);
        let mut seen = std::collections::HashSet::new();
        for (i, q) in questions.iter_mut().enumerate() {
            if q.id.trim().is_empty() || !seen.insert(q.id.clone()) {
                q.id = format!("q{}", i + 1);
                seen.insert(q.id.clone());
            }
        }
        let summary = out
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        store(
            &dir,
            &Session {
                project: root.clone(),
                skill: skill.to_string(),
                model,
                plan: files.clone(),
                questions: questions.clone(),
                changed: vec![],
            },
        )
        .await?;
        Ok(Plan {
            setup_id: id.clone(),
            needs_setup,
            summary,
            files,
            questions,
        })
    }
    .await;
    if result.is_err() {
        discard_dir(&root, &dir).await;
    }
    result
}

/// Write the files with the owner's answers; return the changes for review.
pub async fn write(
    setup_id: &str,
    answers: &IndexMap<String, String>,
    cancel: CancellationToken,
) -> Result<Review> {
    let (dir, mut s) = load(setup_id).await?;
    let wt = dir.join("wt");
    // A second try starts from the clean checkout again.
    git::git(&wt, &["reset", "-q", "--hard", "HEAD"], false).await?;
    git::git(&wt, &["clean", "-qfd"], false).await?;
    let out = ask(
        &s.model,
        &wt,
        dir.join("write.jsonl"),
        write_prompt(&s.skill, &s.plan, &s.questions, answers),
        &["Read", "Glob", "Grep", "Write", "Edit", "Bash", "Skill"],
        write_schema(),
        cancel,
    )
    .await?;
    let files = changes(&wt).await?;
    if files.is_empty() {
        bail!(
            "the agent didn't create or change any file; try again, or close if the skill needs no setup"
        );
    }
    s.changed = files.clone();
    store(&dir, &s).await?;
    Ok(Review {
        summary: out
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        files,
    })
}

/// Everything changed in the scratch checkout, with a diff each.
async fn changes(wt: &Path) -> Result<Vec<ChangedFile>> {
    git::git(wt, &["add", "-A"], false).await?;
    let list = git::git(
        wt,
        &["diff", "--cached", "--name-status", "--no-renames"],
        false,
    )
    .await?
    .stdout;
    let mut out = vec![];
    for line in list.lines() {
        let Some((status, path)) = line.split_once('\t') else {
            continue;
        };
        let diff = git::git(wt, &["diff", "--cached", "--", path], false)
            .await?
            .stdout;
        out.push(ChangedFile {
            path: path.to_string(),
            status: status.chars().next().unwrap_or('M').to_string(),
            diff: clip(&diff, MAX_DIFF),
        });
    }
    Ok(out)
}

/// Copy the reviewed files into the project and commit just them. `overwrite` replaces uncommitted versions there.
pub async fn save(setup_id: &str, overwrite: bool) -> Result<Saved> {
    let (dir, s) = load(setup_id).await?;
    if s.changed.is_empty() {
        return Err(coded("BAD_REQUEST", "nothing to save yet"));
    }
    let paths: Vec<String> = s.changed.iter().map(|f| f.path.clone()).collect();
    let mut status = vec!["status", "--porcelain", "--"];
    status.extend(paths.iter().map(String::as_str));
    let dirty = git::git(&s.project, &status, false).await?.stdout;
    if !dirty.trim().is_empty() && !overwrite {
        let names: Vec<&str> = dirty.lines().filter_map(|l| l.get(3..)).collect();
        return Err(coded(
            "CONFLICT",
            format!(
                "your project has uncommitted changes to {}; saving replaces them",
                names.join(", ")
            ),
        ));
    }
    let (wt, root, changed) = (dir.join("wt"), s.project.clone(), s.changed.clone());
    blocking(move || copy_back(&wt, &root, &changed)).await??;
    let committed =
        git::commit_paths(&s.project, &paths, &format!("Set up skill {}", s.skill)).await?;
    discard_dir(&s.project, &dir).await;
    Ok(Saved { paths, committed })
}

pub async fn discard(setup_id: &str) -> Result<()> {
    let dir = session_dir(setup_id)?;
    if let Ok((_, s)) = load(setup_id).await {
        discard_dir(&s.project, &dir).await;
    }
    Ok(())
}

async fn discard_dir(project: &Path, dir: &Path) {
    git::remove_worktree(project, &dir.join("wt")).await;
    let _ = asyncfs::remove_path(dir).await;
}

/// Copy the reviewed files from the scratch checkout into the project (deletions included).
fn copy_back(wt: &Path, project: &Path, changed: &[ChangedFile]) -> Result<()> {
    for f in changed {
        let (from, to) = (wt.join(&f.path), project.join(&f.path));
        if f.status == "D" {
            let _ = fsutil::remove_path(&to);
        } else {
            if let Some(parent) = to.parent() {
                fsutil::ensure_dir(parent)?;
            }
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Skills that have been set up: a "Set up skill <name>" commit exists.
pub async fn set_up(project: &Path) -> Vec<String> {
    let Ok(out) = git::git(
        project,
        &["log", "--format=%s", "--grep=^Set up skill "],
        true,
    )
    .await
    else {
        return vec![];
    };
    let mut names: Vec<String> = out
        .stdout
        .lines()
        .filter_map(|l| l.strip_prefix("Set up skill "))
        .map(|n| n.trim().to_string())
        .collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_prompt_uses_answers_and_falls_back_to_suggestions() {
        let q = |id: &str, s: &str| Question {
            id: id.into(),
            question: format!("Q {id}?"),
            help: String::new(),
            suggestion: s.into(),
            options: vec![],
        };
        let answers: IndexMap<String, String> = [
            ("a".to_string(), "Small teams".to_string()),
            ("b".to_string(), "  ".to_string()),
        ]
        .into_iter()
        .collect();
        let p = write_prompt(
            "impeccable",
            &[PlannedFile {
                path: "PRODUCT.md".into(),
                purpose: "product context".into(),
            }],
            &[q("a", "Solo devs"), q("b", "Code-first")],
            &answers,
        );
        assert!(p.contains("- PRODUCT.md: product context"));
        assert!(p.contains("Q a?\n  Answer: Small teams\n"), "{p}");
        assert!(
            p.contains("Q b?\n  Answer: Code-first (the suggested answer, accepted)"),
            "{p}"
        );
        assert!(p.contains("don't add open-questions sections"));
        assert!(
            plan_prompt("impeccable").contains("read-only")
                && plan_prompt("x").contains("never empty")
        );
    }

    async fn repo(tag: &str) -> PathBuf {
        super::super::testutil::repo(&format!("setup-{tag}")).await
    }

    /// The parts around the agent: review, save (with the dirty-file guard), commit, and the set-up marker.
    #[tokio::test]
    async fn review_and_save_commit_only_the_setup_files() {
        let project = repo("save").await;
        std::fs::write(project.join("notes.txt"), "the owner's own work").unwrap();
        let id = format!("{:016x}", rand::random::<u64>());
        let dir = sessions_root().join(&id);
        std::fs::create_dir_all(&dir).unwrap();
        let wt = dir.join("wt");
        git::git(
            &project,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                &wt.to_string_lossy(),
                "HEAD",
            ],
            false,
        )
        .await
        .unwrap();
        std::fs::write(wt.join("PRODUCT.md"), "# Product\nFor small teams.\n").unwrap();
        let changed = changes(&wt).await.unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(
            (changed[0].path.as_str(), changed[0].status.as_str()),
            ("PRODUCT.md", "A")
        );
        assert!(changed[0].diff.contains("+For small teams."));
        store(
            &dir,
            &Session {
                project: project.clone(),
                skill: "impeccable".into(),
                model: "haiku".into(),
                plan: vec![],
                questions: vec![],
                changed,
            },
        )
        .await
        .unwrap();

        // An uncommitted PRODUCT.md in the project isn't replaced without asking.
        std::fs::write(project.join("PRODUCT.md"), "mine").unwrap();
        let e = save(&id, false).await.unwrap_err().to_string();
        assert!(e.contains("uncommitted changes to PRODUCT.md"), "{e}");
        let saved = save(&id, true).await.unwrap();
        assert!(saved.committed && saved.paths == ["PRODUCT.md"]);
        assert_eq!(
            std::fs::read_to_string(project.join("PRODUCT.md")).unwrap(),
            "# Product\nFor small teams.\n"
        );
        let log = git::git(
            &project,
            &["log", "-1", "--name-only", "--format=%s"],
            false,
        )
        .await
        .unwrap()
        .stdout;
        assert!(
            log.starts_with("Set up skill impeccable") && !log.contains("notes.txt"),
            "{log}"
        );
        assert_eq!(set_up(&project).await, ["impeccable"]);
        assert!(!dir.exists(), "the session and its checkout are gone");
        assert!(
            load(&id)
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("expired")
        );
        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn session_ids_are_checked() {
        assert!(session_dir("../x").is_err());
        assert!(session_dir("").is_err());
        assert!(session_dir("00af").is_ok());
    }
}
