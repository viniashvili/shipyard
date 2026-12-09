//! Run state lives on disk inside each project; this keeps an in-memory index and broadcasts changes.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use parking_lot::Mutex;
use serde_json::json;
use tokio::sync::broadcast;

use crate::claude::reap_orphan;
use crate::error::coded;
use crate::fsutil::{read_json, read_text, write_json};
use crate::paths::{now, project_runs_dir};
use crate::projects::list_projects;
use crate::types::{InvocationStatus, LogEvent, LogKind, Run, RunStatus};

/// A run shared between the engine, its callbacks and the API; lock briefly, never across an await.
pub type SharedRun = Arc<Mutex<Run>>;

/// The in-memory index of every run, backed by `run.json` / `events.jsonl` in each run's folder.
pub struct Store {
    runs: Mutex<HashMap<String, SharedRun>>,
    dirs: Mutex<HashMap<String, PathBuf>>,
    /// Serialized WebSocket messages for every connected client.
    pub events: broadcast::Sender<String>,
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

impl Store {
    /// An empty store; call [`Store::load`] to index the runs on disk.
    pub fn new() -> Self {
        Self {
            runs: Mutex::new(HashMap::new()),
            dirs: Mutex::new(HashMap::new()),
            events: broadcast::channel(2048).0,
        }
    }

    /// Index every run of every registered project. Runs that were executing when the
    /// previous server died become `interrupted`, and their leftover agent processes are reaped.
    pub fn load(&self) {
        for project in list_projects() {
            let root = project_runs_dir(&project.path);
            let Ok(entries) = fs::read_dir(&root) else {
                continue;
            };
            for entry in entries.flatten() {
                let dir = entry.path();
                let Some(mut run) = read_json::<Run>(&dir.join("run.json")) else {
                    continue;
                };
                if matches!(run.status, RunStatus::Running | RunStatus::Queued) {
                    run.status = RunStatus::Interrupted;
                    run.error = Some(
                        "server stopped while the run was in progress — resume it to continue"
                            .into(),
                    );
                    run.activity = None;
                    for inv in run
                        .invocations
                        .iter_mut()
                        .filter(|i| i.status == InvocationStatus::Running)
                    {
                        if let Some(pid) = inv.pid.take() {
                            reap_orphan(pid);
                        }
                        inv.status = InvocationStatus::Cancelled;
                    }
                    let _ = write_json(&dir.join("run.json"), &run);
                }
                self.dirs.lock().insert(run.id.clone(), dir);
                self.runs
                    .lock()
                    .insert(run.id.clone(), Arc::new(Mutex::new(run)));
            }
        }
    }

    /// The run's folder on disk.
    pub fn dir(&self, run_id: &str) -> Result<PathBuf> {
        self.dirs
            .lock()
            .get(run_id)
            .cloned()
            .ok_or_else(|| coded("NOT_FOUND", format!("unknown run {run_id}")))
    }

    /// Add a new run living in `dir` and persist it.
    pub fn create(&self, run: Run, dir: PathBuf) -> Result<SharedRun> {
        self.dirs.lock().insert(run.id.clone(), dir);
        let shared = Arc::new(Mutex::new(run));
        self.runs
            .lock()
            .insert(shared.lock().id.clone(), shared.clone());
        self.save(&mut shared.lock())?;
        Ok(shared)
    }

    /// The shared handle of a run (`NOT_FOUND` when unknown).
    pub fn get(&self, id: &str) -> Result<SharedRun> {
        self.runs
            .lock()
            .get(id)
            .cloned()
            .ok_or_else(|| coded("NOT_FOUND", format!("unknown run {id}")))
    }

    /// A copy of the run as it is now.
    pub fn snapshot(&self, id: &str) -> Result<Run> {
        Ok(self.get(id)?.lock().clone())
    }

    /// Copies of all runs (of one project when given), newest first.
    pub fn list(&self, project_id: Option<&str>) -> Vec<Run> {
        let runs: Vec<SharedRun> = self.runs.lock().values().cloned().collect();
        let mut out: Vec<Run> = runs
            .iter()
            .map(|r| r.lock().clone())
            .filter(|r| project_id.is_none_or(|p| r.project_id == p))
            .collect();
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        out
    }

    /// Drop a run from the index (its files are the caller's to remove).
    pub fn forget(&self, id: &str) {
        self.runs.lock().remove(id);
        self.dirs.lock().remove(id);
    }

    /// Persist and broadcast. Callers hold the run's lock and pass the guarded value.
    pub fn save(&self, run: &mut Run) -> Result<()> {
        run.updated_at = now();
        write_json(&self.dir(&run.id)?.join("run.json"), run)?;
        let _ = self
            .events
            .send(json!({ "type": "run", "run": run }).to_string());
        Ok(())
    }

    /// Append an event to the run's log file and broadcast it.
    pub fn log(
        &self,
        run_id: &str,
        invocation_id: Option<&str>,
        kind: LogKind,
        text: impl Into<String>,
    ) {
        let ev = LogEvent {
            ts: now(),
            invocation_id: invocation_id.map(String::from),
            kind,
            text: text.into(),
        };
        if let Ok(dir) = self.dir(run_id)
            && let Ok(mut f) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("events.jsonl"))
        {
            let _ = writeln!(f, "{}", serde_json::to_string(&ev).unwrap_or_default());
        }
        let _ = self
            .events
            .send(json!({ "type": "log", "runId": run_id, "event": ev }).to_string());
    }

    /// Every logged event of the run, oldest first.
    pub fn read_events(&self, run_id: &str) -> Vec<LogEvent> {
        let Ok(dir) = self.dir(run_id) else {
            return vec![];
        };
        read_text(&dir.join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
}
