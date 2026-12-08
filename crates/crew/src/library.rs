//! Agent and workflow definitions, resolved in layers: built-in < global < project.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_yaml::Value;

use crate::error::coded;
use crate::frontmatter;
use crate::paths::{builtin_library, ensure_dir, global_library, project_orch_dir, slugify};
use crate::models::{is_effort_level, validate_effort};
use crate::projects;
use crate::settings::{self, LibraryMode};
use crate::system_agents::is_system_agent;
use crate::types::{AgentDef, Layer, OutputKind, Project, ProjectConfig, StageDef, StageType, WorkflowDef};

/// Tools of an agent file without a `tools` list, and of the generalist. `Skill` = the project's installed Claude Code skills.
const DEFAULT_TOOLS: [&str; 10] = ["Read", "Glob", "Grep", "Write", "Edit", "Bash", "Skill", "WebSearch", "WebFetch", "NotebookEdit"];

fn layer_dirs(project_path: Option<&str>) -> Vec<(Layer, PathBuf)> {
    let mut dirs = vec![(Layer::Builtin, builtin_library()), (Layer::Global, global_library())];
    if let Some(p) = project_path {
        dirs.push((Layer::Project, project_orch_dir(p)));
    }
    dirs
}

fn list_files(dir: &Path, exts: &[&str]) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return vec![] };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| exts.iter().any(|e| n.ends_with(e))))
        .collect();
    files.sort();
    files
}

fn stem(p: &Path) -> String {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string()
}

fn is_hidden(file: &Path) -> bool {
    let (data, _) = frontmatter::parse(&fs::read_to_string(file).unwrap_or_default());
    data.get(Value::String("hidden".into())).and_then(Value::as_bool) == Some(true)
}

/// Delete an agent for good from the user's library: built-in agents ship with the app, so this writes a
/// `hidden: true` file in the global library, which hides the agent of that name everywhere.
pub fn hide_agent(name: &str) -> Result<PathBuf> {
    let name = slugify(name);
    if name.is_empty() {
        bail!("invalid agent name");
    }
    let file = target_dir(Layer::Global, "agents", None)?.join(format!("{name}.md"));
    fs::create_dir_all(file.parent().expect("has a parent"))?;
    fs::write(&file, format!("---\nname: {name}\nhidden: true\n---\n"))?;
    Ok(file)
}

fn parse_agent(file: &Path, source: Layer) -> Result<AgentDef> {
    Ok(agent_from_markdown(&fs::read_to_string(file)?, file, source))
}

fn agent_from_markdown(src: &str, file: &Path, source: Layer) -> AgentDef {
    let (data, body) = frontmatter::parse(src);
    let get = |k: &str| data.get(Value::String(k.into()));
    let as_string = |v: Option<&Value>| match v {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    };
    let tools = match get("tools") {
        Some(Value::Sequence(items)) => items.iter().filter_map(|v| as_string(Some(v))).collect(),
        Some(Value::String(s)) => s.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
        _ => DEFAULT_TOOLS.iter().map(|s| s.to_string()).collect(),
    };
    AgentDef {
        name: as_string(get("name")).unwrap_or_else(|| stem(file)),
        description: as_string(get("description")).unwrap_or_default(),
        model: as_string(get("model")),
        // An unknown level is ignored rather than failing the load.
        effort: as_string(get("effort")).filter(|e| is_effort_level(e)),
        tools,
        prompt: body.trim().to_string(),
        source,
        path: file.display().to_string(),
        overrides: vec![],
    }
}

/// Name of the synthesized fallback agent and workflow used when a project has nothing enabled.
pub const GENERALIST: &str = "generalist";

/// Keep project-layer items always, and builtin/global items only when named in `enabled`.
/// `None` (legacy, unmigrated config) keeps everything. Unknown names in the list are ignored.
pub fn filter_enabled<T>(all: IndexMap<String, T>, enabled: Option<&[String]>, source: impl Fn(&T) -> Layer) -> IndexMap<String, T> {
    let Some(enabled) = enabled else { return all };
    all.into_iter().filter(|(name, item)| source(item) == Layer::Project || enabled.contains(name)).collect()
}

/// Project-aware resolution: project-layer agents plus the library agents enabled in the config.
pub fn load_project_agents(project: &Project) -> IndexMap<String, AgentDef> {
    migrate_logged(project);
    let cfg = projects::load_config(project);
    filter_enabled(load_agents(Some(&project.path)), cfg.enabled_agents.as_deref(), |a| a.source)
}

pub fn load_project_workflows(project: &Project) -> (IndexMap<String, WorkflowDef>, Vec<WorkflowLoadError>) {
    migrate_logged(project);
    let cfg = projects::load_config(project);
    let (all, errors) = load_workflows(Some(&project.path));
    (filter_enabled(all, cfg.enabled_workflows.as_deref(), |w| w.source), errors)
}

fn migrate_logged(project: &Project) {
    if let Err(e) = migrate_project(project) {
        eprintln!("[library] could not migrate {}: {e}", project.name);
    }
}

/// Pure core of the migration: the config text with `enabledAgents`/`enabledWorkflows` filled in from
/// everything the builtin and global layers offer (minus the old `disabledAgents`) and `disabledAgents`
/// removed. None when both lists are already present. Err when the YAML doesn't parse.
pub fn migrated_config(raw: &str) -> Result<Option<String>> {
    let parsed: Value = serde_yaml::from_str(raw).map_err(|e| anyhow!("invalid YAML in config.yaml: {e}"))?;
    let cfg: ProjectConfig = match parsed {
        Value::Null => ProjectConfig::default(),
        v => serde_yaml::from_value(v).map_err(|e| anyhow!("invalid setting in config.yaml: {e}"))?,
    };
    if cfg.enabled_agents.is_some() && cfg.enabled_workflows.is_some() {
        return Ok(None);
    }
    let disabled = cfg.disabled_agents.clone().unwrap_or_default();
    let mut out = raw.to_string();
    if cfg.enabled_agents.is_none() {
        let agents: Vec<String> = load_agents(None).into_keys().filter(|n| !disabled.contains(n)).collect();
        out = projects::set_config_list(&out, "enabledAgents", &agents);
    }
    if cfg.enabled_workflows.is_none() {
        let workflows: Vec<String> = load_workflows(None).0.into_keys().collect();
        out = projects::set_config_list(&out, "enabledWorkflows", &workflows);
    }
    Ok(Some(projects::remove_config_key(&out, "disabledAgents")))
}

/// One-time move of a legacy project config to the enabled-list model. Returns true when config.yaml
/// was rewritten. Never writes when the YAML is broken.
pub fn migrate_project(project: &Project) -> Result<bool> {
    let raw = projects::read_config_raw(project);
    let Some(new_raw) = migrated_config(&raw)? else { return Ok(false) };
    let old = serde_yaml::from_str::<Option<ProjectConfig>>(&raw).ok().flatten().unwrap_or_default();
    let project_layer = load_agents(Some(&project.path));
    for name in old.disabled_agents.iter().flatten() {
        if project_layer.get(name).is_some_and(|a| a.source == Layer::Project) {
            eprintln!("[library] {}: agent \"{name}\" was disabled, but project definitions are always on now", project.name);
        }
    }
    projects::save_config_raw(project, &new_raw)?;
    Ok(true)
}

#[derive(Deserialize, Serialize, Debug)]
pub struct ParsedWorkflow {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Fully resolved: included workflows expanded and the edits applied.
    pub stages: Vec<StageDef>,
    /// Workflows this one includes directly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub includes: Vec<String>,
    /// A building block for other workflows: never run on its own, and the whole-workflow checks
    /// (verify needs criteria, fan-out needs tasks) apply to the workflow that includes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

/// A workflow file as written. `stages` may contain `- include: <workflow>` (optionally `as: <prefix>` to
/// prefix the included stage ids) in place of stages. `remove` (stage ids), `change` (fields to override,
/// by stage id) and `add` (new stages placed `before` or `after` one) then edit the expanded list, in that order.
#[derive(Deserialize, Debug)]
struct WorkflowFile {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    stages: Vec<Value>,
    #[serde(default)]
    partial: bool,
    #[serde(default)]
    add: Vec<StageInsert>,
    #[serde(default)]
    change: IndexMap<String, serde_yaml::Mapping>,
    #[serde(default)]
    remove: Vec<String>,
    /// Old spelling, refused with a pointer to `include`.
    #[serde(default)]
    extends: Option<Value>,
}

#[derive(Deserialize, Debug)]
struct StageInsert {
    #[serde(default)]
    before: Option<String>,
    #[serde(default)]
    after: Option<String>,
    stage: StageDef,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn read_file(raw: &str) -> Result<WorkflowFile> {
    serde_yaml::from_str(raw).map_err(|e| anyhow!("{e}"))
}

/// Whether a workflow is a partial building block (from its file; false when it doesn't parse).
pub fn is_partial(wf: &WorkflowDef) -> bool {
    read_file(&wf.raw).is_ok_and(|f| f.partial)
}

/// A definition of a workflow: its name and its position among that name's definitions, lowest layer first.
type Pos = (String, usize);

/// Every definition of each workflow name, lowest layer first, for resolving includes.
#[derive(Default)]
struct Defs(IndexMap<String, Vec<(Layer, PathBuf, String)>>);

impl Defs {
    /// The workflow `name` as seen from the definition at `from`: for its own name, the definition just below
    /// it (so a project `feature` can include the built-in one); otherwise the top definition.
    fn get(&self, name: &str, from: Option<&Pos>) -> Option<(&str, Pos)> {
        let defs = self.0.get(name)?;
        let idx = match from {
            Some((n, i)) if n == name => i.checked_sub(1)?,
            _ => defs.len().checked_sub(1)?,
        };
        Some((defs[idx].2.as_str(), (name.to_string(), idx)))
    }
}

/// How deep includes may nest.
const MAX_INCLUDE_DEPTH: usize = 6;

/// A workflow that includes nothing. Use `parse_workflow_in` for files that may include others.
pub fn parse_workflow(raw: &str) -> Result<ParsedWorkflow> {
    resolve(raw, &Defs::default(), None, &mut vec![])
}

/// Expand includes (recursively, against `defs`), apply the edits and validate. `pos` is where `raw` itself
/// sits in `defs`, None for a file not in it yet; `stack` holds the includes being expanded, for cycles.
fn resolve(raw: &str, defs: &Defs, pos: Option<&Pos>, stack: &mut Vec<Pos>) -> Result<ParsedWorkflow> {
    let f = read_file(raw)?;
    if !valid_id(&f.name) {
        bail!("name must be lowercase letters, digits, dashes");
    }
    if f.extends.is_some() {
        bail!("`extends` is now `include`: write `stages: [{{ include: <workflow> }}]` and keep `add`/`change`/`remove` as they are");
    }
    let own = pos.cloned().unwrap_or_else(|| (f.name.clone(), defs.0.get(&f.name).map_or(0, Vec::len)));
    let mut stages: Vec<StageDef> = vec![];
    let mut includes = vec![];
    let mut inherited_description = None;
    for (i, item) in f.stages.iter().enumerate() {
        let Some(target) = item.get("include") else {
            stages.push(serde_yaml::from_value(item.clone()).map_err(|e| anyhow!("stage {}: {e}", i + 1))?);
            continue;
        };
        let name = target.as_str().ok_or_else(|| anyhow!("stage {}: `include` takes a workflow name", i + 1))?;
        let prefix = match item.get("as") {
            None => None,
            Some(Value::String(p)) if valid_id(p) => Some(p.clone()),
            Some(_) => bail!("include \"{name}\": `as` must be lowercase letters, digits, dashes"),
        };
        let (sub_raw, sub_pos) = defs.get(name, Some(&own)).ok_or_else(|| {
            if name == f.name { anyhow!("includes \"{name}\", but there is no lower-level \"{name}\" to include") } else { anyhow!("includes \"{name}\", but there is no workflow \"{name}\"") }
        })?;
        if sub_pos == own || stack.contains(&sub_pos) {
            let chain: Vec<&str> = stack.iter().map(|(n, _)| n.as_str()).chain([f.name.as_str(), name]).collect();
            bail!("includes form a loop: {}", chain.join(" → "));
        }
        if stack.len() >= MAX_INCLUDE_DEPTH {
            bail!("includes nest more than {MAX_INCLUDE_DEPTH} levels deep");
        }
        stack.push(own.clone());
        let sub = resolve(sub_raw, defs, Some(&sub_pos), stack).map_err(|e| anyhow!("in included \"{name}\": {e}"));
        stack.pop();
        let sub = sub?;
        inherited_description.get_or_insert(sub.description);
        stages.extend(sub.stages.into_iter().map(|mut s| {
            if let Some(p) = &prefix {
                s.id = format!("{p}-{}", s.id);
            }
            s
        }));
        includes.push(name.to_string());
    }
    let stages = edit_stages(stages, &f)?;
    validate_stages(&stages, f.partial)?;
    // A workflow that is just one include plus edits reads as that workflow unless it says otherwise.
    let description = f.description.clone().or(if includes.len() == 1 { inherited_description } else { None }).unwrap_or_default();
    Ok(ParsedWorkflow { name: f.name, description, stages, includes, partial: f.partial })
}

/// The expanded stages with the file's `remove`, `change` and `add` applied, in that order.
fn edit_stages(mut stages: Vec<StageDef>, f: &WorkflowFile) -> Result<Vec<StageDef>> {
    let find = |stages: &[StageDef], id: &str| stages.iter().position(|s| s.id == id);
    let list = |stages: &[StageDef]| stages.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(", ");
    for id in &f.remove {
        let pos = find(&stages, id).ok_or_else(|| anyhow!("remove: there is no stage \"{id}\" (stages: {})", list(&stages)))?;
        stages.remove(pos);
    }
    for (id, patch) in &f.change {
        let pos = find(&stages, id).ok_or_else(|| anyhow!("change: there is no stage \"{id}\" (stages: {})", list(&stages)))?;
        if patch.contains_key("id") {
            bail!("change: can't rename stage \"{id}\"; remove it and add a new one instead");
        }
        let mut merged = match serde_yaml::to_value(&stages[pos])? {
            Value::Mapping(m) => m,
            _ => unreachable!("a stage serializes to a mapping"),
        };
        for (k, v) in patch {
            merged.insert(k.clone(), v.clone());
        }
        stages[pos] = serde_yaml::from_value(Value::Mapping(merged)).map_err(|e| anyhow!("change \"{id}\": {e}"))?;
    }
    for ins in &f.add {
        let id = &ins.stage.id;
        let (anchor, after) = match (&ins.before, &ins.after) {
            (Some(b), None) => (b, false),
            (None, Some(a)) => (a, true),
            _ => bail!("add \"{id}\": give exactly one of `before` or `after`"),
        };
        let pos = find(&stages, anchor)
            .ok_or_else(|| anyhow!("add \"{id}\": there is no stage \"{anchor}\" to put it {} (stages: {})", if after { "after" } else { "before" }, list(&stages)))?;
        stages.insert(if after { pos + 1 } else { pos }, ins.stage.clone());
    }
    Ok(stages)
}

/// Checks on a stage list. `partial` skips the whole-workflow ones, which the including workflow gets.
fn validate_stages(stages: &[StageDef], partial: bool) -> Result<()> {
    if stages.is_empty() {
        bail!("a workflow needs at least one stage");
    }
    let mut ids = HashSet::new();
    for s in stages {
        if !valid_id(&s.id) {
            bail!("stage id \"{}\" must be lowercase letters, digits, dashes", s.id);
        }
        if !ids.insert(s.id.as_str()) {
            bail!("duplicate stage id \"{}\" (two included workflows share it? include one of them with `as: <prefix>`)", s.id);
        }
        if matches!(s.kind, StageType::Agent | StageType::Verify) && s.agent.is_none() {
            bail!("stage \"{}\" needs an agent", s.id);
        }
        if s.max_parallel.is_some_and(|n| !(1..=16).contains(&n)) {
            bail!("stage \"{}\": maxParallel must be 1–16", s.id);
        }
        if s.max_iterations.is_some_and(|n| !(1..=10).contains(&n)) {
            bail!("stage \"{}\": maxIterations must be 1–10", s.id);
        }
    }
    if partial {
        return Ok(());
    }
    let has_tasks = stages.iter().any(|s| s.output == Some(OutputKind::Tasks));
    if stages.iter().any(|s| s.kind == StageType::Fanout) && !has_tasks {
        bail!("a fanout stage needs an earlier stage with `output: tasks`");
    }
    if let Some(v) = stages.iter().position(|s| s.kind == StageType::Verify)
        && !stages[..v].iter().any(|s| s.output == Some(OutputKind::Criteria)) {
            bail!("a verify stage needs an earlier stage with `output: criteria`");
        }
    Ok(())
}

/// Parse a workflow about to be saved in `layer`, resolving includes against the library as `project_path`
/// sees it: an include of its own name is the definition in the layers below `layer`, any other the top one.
pub fn parse_workflow_in(raw: &str, layer: Layer, project_path: Option<&str>) -> Result<ParsedWorkflow> {
    let name = read_file(raw).map(|f| f.name).unwrap_or_default();
    let defs = workflow_defs(project_path, settings::library_mode(), &mut vec![]);
    let below = defs.0.get(&name).map_or(0, |d| d.iter().take_while(|(l, _, _)| layer_rank(*l) < layer_rank(layer)).count());
    let mut defs = defs;
    // The file being saved replaces this layer's definition (and hides any above it while checking).
    if let Some(d) = defs.0.get_mut(&name) {
        d.truncate(below);
    }
    resolve(raw, &defs, Some(&(name, below)), &mut vec![])
}

fn layer_rank(l: Layer) -> u8 {
    match l {
        Layer::Builtin => 0,
        Layer::Global => 1,
        Layer::Project => 2,
    }
}

/// Built-in workflows shown in the starter mode.
pub const STARTER_WORKFLOWS: [&str; 3] = ["quick", "bugfix", "feature"];

/// Built-in names visible in `mode`: (agents, workflows), computed from the bundled files.
/// Reads the built-in workflow files directly (not via `load_workflows`) so the filter can't recurse.
pub fn visible_builtins(mode: LibraryMode) -> (HashSet<String>, HashSet<String>) {
    let builtin = builtin_library();
    let workflow_files = list_files(&builtin.join("workflows"), &[".yaml", ".yml"]);
    let parsed = workflow_files.iter().filter_map(|f| fs::read_to_string(f).ok()).filter_map(|raw| parse_workflow(&raw).ok());
    match mode {
        LibraryMode::Full => {
            let agents = list_files(&builtin.join("agents"), &[".md"])
                .iter()
                .filter_map(|f| parse_agent(f, Layer::Builtin).ok().map(|a| a.name))
                .collect();
            (agents, parsed.map(|w| w.name).collect())
        }
        LibraryMode::Empty => (HashSet::new(), HashSet::new()),
        LibraryMode::Starter => {
            let mut agents = HashSet::new();
            let mut workflows = HashSet::new();
            for w in parsed.filter(|w| STARTER_WORKFLOWS.contains(&w.name.as_str())) {
                agents.extend(w.stages.iter().flat_map(|s| [s.agent.clone(), s.fix_agent.clone()]).flatten());
                workflows.insert(w.name);
            }
            (agents, workflows)
        }
    }
}

pub fn load_agents(project_path: Option<&str>) -> IndexMap<String, AgentDef> {
    load_agents_in(project_path, settings::library_mode())
}

/// Hidden built-ins are skipped while reading the built-in layer; global and project definitions are
/// never filtered. Nothing on disk changes.
pub fn load_agents_in(project_path: Option<&str>, mode: LibraryMode) -> IndexMap<String, AgentDef> {
    let visible = (mode != LibraryMode::Full).then(|| visible_builtins(mode).0);
    let mut out: IndexMap<String, AgentDef> = IndexMap::new();
    for (layer, dir) in layer_dirs(project_path) {
        for file in list_files(&dir.join("agents"), &[".md"]) {
            match parse_agent(&file, layer) {
                // A `hidden: true` file deletes the agent of that name, including a built-in one.
                Ok(a) if is_hidden(&file) => {
                    out.shift_remove(&a.name);
                }
                Ok(mut a) => {
                    if layer == Layer::Builtin && visible.as_ref().is_some_and(|v| !v.contains(&a.name)) {
                        continue;
                    }
                    if let Some(prev) = out.get(&a.name) {
                        a.overrides = prev.overrides.clone();
                        a.overrides.push(prev.source);
                    }
                    out.insert(a.name.clone(), a);
                }
                Err(e) => eprintln!("[library] skipping agent {}: {e}", file.display()),
            }
        }
    }
    out
}

#[derive(Serialize, Clone, Debug)]
pub struct WorkflowLoadError {
    pub path: String,
    pub source: Layer,
    pub error: String,
}

pub fn load_workflows(project_path: Option<&str>) -> (IndexMap<String, WorkflowDef>, Vec<WorkflowLoadError>) {
    load_workflows_in(project_path, settings::library_mode())
}

/// Like `load_agents_in`, for workflows. Parse errors of hidden built-in files are not reported.
pub fn load_workflows_in(project_path: Option<&str>, mode: LibraryMode) -> (IndexMap<String, WorkflowDef>, Vec<WorkflowLoadError>) {
    load_workflows_resolved(project_path, mode)
}

/// Every workflow file, grouped by name, lowest layer first. Files that don't parse go to `errors`.
fn workflow_defs(project_path: Option<&str>, mode: LibraryMode, errors: &mut Vec<WorkflowLoadError>) -> Defs {
    let visible = (mode != LibraryMode::Full).then(|| visible_builtins(mode).1);
    let mut defs = Defs::default();
    for (layer, dir) in layer_dirs(project_path) {
        for file in list_files(&dir.join("workflows"), &[".yaml", ".yml"]) {
            let Ok(raw) = fs::read_to_string(&file) else { continue };
            match read_file(&raw) {
                Ok(f) => {
                    if layer == Layer::Builtin && visible.as_ref().is_some_and(|v| !v.contains(&f.name)) {
                        continue;
                    }
                    defs.0.entry(f.name).or_default().push((layer, file, raw));
                }
                Err(_) if layer == Layer::Builtin && visible.as_ref().is_some_and(|v| !v.contains(&stem(&file))) => {}
                Err(e) => errors.push(WorkflowLoadError { path: file.display().to_string(), source: layer, error: e.to_string() }),
            }
        }
    }
    defs
}

/// Each name's top definition that resolves (a broken one falls back to the one below, with an error).
fn load_workflows_resolved(project_path: Option<&str>, mode: LibraryMode) -> (IndexMap<String, WorkflowDef>, Vec<WorkflowLoadError>) {
    let mut errors = vec![];
    let defs = workflow_defs(project_path, mode, &mut errors);
    let mut workflows: IndexMap<String, WorkflowDef> = IndexMap::new();
    for (name, list) in &defs.0 {
        for (i, (layer, file, raw)) in list.iter().enumerate() {
            match resolve(raw, &defs, Some(&(name.clone(), i)), &mut vec![]) {
                Ok(w) => {
                    let overrides = workflows.get(name).map(|p| {
                        let mut o = p.overrides.clone();
                        o.push(p.source);
                        o
                    });
                    workflows.insert(
                        name.clone(),
                        WorkflowDef {
                            name: w.name,
                            description: w.description,
                            stages: w.stages,
                            source: *layer,
                            path: file.display().to_string(),
                            overrides: overrides.unwrap_or_default(),
                            raw: raw.clone(),
                        },
                    );
                }
                Err(e) => errors.push(WorkflowLoadError { path: file.display().to_string(), source: *layer, error: e.to_string() }),
            }
        }
    }
    (workflows, errors)
}

fn target_dir(layer: Layer, kind: &str, project_path: Option<&str>) -> Result<PathBuf> {
    let dir = match layer {
        Layer::Project => project_orch_dir(project_path.ok_or_else(|| anyhow!("project layer needs a project"))?).join(kind),
        Layer::Global => global_library().join(kind),
        Layer::Builtin => bail!("built-in definitions are read-only"),
    };
    ensure_dir(&dir)?;
    Ok(dir)
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AgentInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    pub prompt: String,
}

pub fn agent_to_markdown(name: &str, description: &str, model: Option<&str>, effort: Option<&str>, tools: Value, prompt: &str) -> String {
    frontmatter::stringify(
        vec![
            ("name", Value::String(name.into())),
            ("description", Value::String(description.into())),
            ("model", model.map(|m| Value::String(m.into())).unwrap_or(Value::Null)),
            ("effort", effort.map(|e| Value::String(e.into())).unwrap_or(Value::Null)),
            ("tools", tools),
        ],
        prompt,
    )
}

pub fn save_agent(layer: Layer, input: &AgentInput, project_path: Option<&str>) -> Result<PathBuf> {
    let effort = validate_effort(input.effort.as_deref())?;
    let name = slugify(&input.name);
    let file = target_dir(layer, "agents", project_path)?.join(format!("{name}.md"));
    let tools = Value::Sequence(input.tools.iter().map(|t| Value::String(t.clone())).collect());
    fs::write(&file, agent_to_markdown(&name, &input.description, input.model.as_deref(), effort.as_deref(), tools, &input.prompt))?;
    Ok(file)
}

pub fn save_workflow(layer: Layer, raw: &str, project_path: Option<&str>) -> Result<PathBuf> {
    let w = parse_workflow_in(raw, layer, project_path)?; // readable error on invalid input
    let file = target_dir(layer, "workflows", project_path)?.join(format!("{}.yaml", w.name));
    fs::write(&file, if raw.ends_with('\n') { raw.to_string() } else { format!("{raw}\n") })?;
    Ok(file)
}

/// Delete from one editable layer; lower layers (if any) become visible again.
pub fn delete_from_layer(kind: &str, layer: Layer, name: &str, project_path: Option<&str>) -> Result<()> {
    let dir = target_dir(layer, kind, project_path)?;
    let exts: &[&str] = if kind == "agents" { &["md"] } else { &["yaml", "yml"] };
    let mut removed = false;
    for ext in exts {
        let f = dir.join(format!("{}.{ext}", slugify(name)));
        if f.exists() {
            fs::remove_file(f)?;
            removed = true;
        }
    }
    if !removed {
        bail!("{} \"{name}\" not found in {} layer", kind.trim_end_matches('s'), layer.as_str());
    }
    Ok(())
}

/// Model for `agent`: run override > project models[agent] > settings models[agent] > the agent's own model
/// > settings defaultModel > sonnet.
pub fn resolve_model(
    run_override: Option<&str>,
    project: Option<&IndexMap<String, String>>,
    settings: &IndexMap<String, String>,
    agent: &str,
    agent_model: Option<&str>,
    fallback: Option<&str>,
) -> String {
    run_override
        .or_else(|| project.and_then(|m| m.get(agent)).map(String::as_str))
        .or_else(|| settings.get(agent).map(String::as_str))
        .or(agent_model)
        .or(fallback)
        .unwrap_or("sonnet")
        .to_string()
}

/// What each library mode enables, for the Settings page: {empty|starter|full: {agents, workflows}}, names sorted.
pub fn mode_preview() -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for mode in [LibraryMode::Empty, LibraryMode::Starter, LibraryMode::Full] {
        let (agents, workflows) = visible_builtins(mode);
        let sorted = |set: HashSet<String>| {
            let mut v: Vec<String> = set.into_iter().collect();
            v.sort();
            v
        };
        out.insert(mode.as_str().to_string(), serde_json::json!({"agents": sorted(agents), "workflows": sorted(workflows)}));
    }
    serde_json::Value::Object(out)
}

/// Engineer-style agent synthesized when a project has no agent for the job.
pub fn generalist_agent(model: String) -> AgentDef {
    AgentDef {
        name: GENERALIST.into(),
        description: "Default generalist: implements the request end to end.".into(),
        model: Some(model),
        effort: None,
        tools: DEFAULT_TOOLS.iter().map(|s| s.to_string()).collect(),
        prompt: "You are a generalist software engineer working in the project's git worktree. Read the request, \
explore the code to learn its conventions, then implement the request end to end: make the change, add or update \
tests, run the project's checks, and fix what fails. Keep changes focused on the request and follow the style of the \
surrounding code. Nobody else checks your work, so check it yourself: run the tests and the build, and try the change \
the way a user would when you can. End with a short report: what changed, each command you ran with its result, and \
anything you could not check."
            .into(),
        source: Layer::Builtin,
        path: String::new(),
        overrides: vec![],
    }
}

/// Single-stage workflow that runs the generalist.
pub fn generalist_workflow() -> WorkflowDef {
    let stage: StageDef = serde_yaml::from_str(&format!("id: build\ntype: agent\nagent: {GENERALIST}\n")).expect("static stage");
    WorkflowDef {
        name: GENERALIST.into(),
        description: "One build step by the default generalist.".into(),
        raw: format!("name: {GENERALIST}\nstages:\n  - id: build\n    type: agent\n    agent: {GENERALIST}\n"),
        stages: vec![stage],
        source: Layer::Builtin,
        path: String::new(),
        overrides: vec![],
    }
}

/// Workflows that exist only in code: the generalist.
pub fn add_code_workflows(workflows: &mut IndexMap<String, WorkflowDef>) {
    if !workflows.contains_key(GENERALIST) {
        workflows.insert(GENERALIST.into(), generalist_workflow());
    }
}

/// True when the project has no enabled agents and no enabled workflows (system agents don't count).
pub fn project_library_empty(project: &Project) -> bool {
    load_project_agents(project).is_empty() && load_project_workflows(project).0.is_empty()
}

/// First agent of the workflow (a stage's `agent`, then its `fixAgent`) that isn't in `agents`.
/// System agents are always available.
pub fn workflow_missing_agent(wf: &WorkflowDef, agents: &IndexMap<String, AgentDef>) -> Option<String> {
    wf.stages
        .iter()
        .flat_map(|s| [s.agent.as_ref(), s.fix_agent.as_ref()])
        .flatten()
        .find(|a| !is_system_agent(a) && !agents.contains_key(*a))
        .cloned()
}

/// Agents `wf` references that exist as built-ins, are hidden by `mode`, and have no global/project
/// definition. Hidden built-ins are deliberately not substituted: a run of such a workflow fails
/// through `workflow_missing_agent`, so "None" really means none.
pub fn hidden_agent_warnings(wf: &WorkflowDef, project_path: Option<&str>, mode: LibraryMode) -> Vec<String> {
    if mode == LibraryMode::Full {
        return vec![];
    }
    let all = load_agents_in(project_path, LibraryMode::Full);
    let shown = load_agents_in(project_path, mode);
    let mut seen: Vec<&String> = vec![];
    let mut out = vec![];
    for a in wf.stages.iter().flat_map(|s| [s.agent.as_ref(), s.fix_agent.as_ref()]).flatten() {
        if seen.contains(&a) || is_system_agent(a) {
            continue;
        }
        seen.push(a);
        if all.get(a).is_some_and(|d| d.source == Layer::Builtin) && !shown.contains_key(a) {
            out.push(format!("Uses agent \"{a}\", which is hidden by your library setting. Runs will fail until you show it."));
        }
    }
    out
}

/// Can this explicitly requested workflow run in the project? Errors name the workflow and the agent.
pub fn check_workflow_runnable(project: &Project, name: &str) -> Result<()> {
    let (all, _) = load_workflows(Some(&project.path));
    let Some(wf) = all.get(name) else {
        if name == GENERALIST {
            return Ok(());
        }
        bail!("unknown workflow \"{name}\"");
    };
    if !load_project_workflows(project).0.contains_key(name) {
        bail!("workflow \"{name}\" is not enabled for this project");
    }
    if is_partial(wf) {
        bail!("workflow \"{name}\" is a partial building block: include it in a workflow and run that");
    }
    if let Some(a) = workflow_missing_agent(wf, &load_project_agents(project)) {
        bail!("workflow \"{name}\" needs agent \"{a}\", which is not enabled for this project");
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefKind {
    Agents,
    Workflows,
}

impl std::str::FromStr for DefKind {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "agents" => Ok(DefKind::Agents),
            "workflows" => Ok(DefKind::Workflows),
            _ => Err(coded("BAD_REQUEST", "kind must be \"agents\" or \"workflows\"")),
        }
    }
}

impl DefKind {
    fn key(self) -> &'static str {
        match self {
            DefKind::Agents => "enabledAgents",
            DefKind::Workflows => "enabledWorkflows",
        }
    }
    fn noun(self) -> &'static str {
        match self {
            DefKind::Agents => "agent",
            DefKind::Workflows => "workflow",
        }
    }
    /// (library names, project-layer names) for this kind.
    fn names(self, project: &Project) -> (Vec<String>, Vec<String>) {
        let layered = |all: Vec<(String, Layer)>| all.into_iter().filter(|(_, l)| *l == Layer::Project).map(|(n, _)| n).collect();
        match self {
            DefKind::Agents => (
                load_agents(None).into_keys().collect(),
                layered(load_agents(Some(&project.path)).into_iter().map(|(n, a)| (n, a.source)).collect()),
            ),
            DefKind::Workflows => (
                load_workflows(None).0.into_keys().collect(),
                layered(load_workflows(Some(&project.path)).0.into_iter().map(|(n, w)| (n, w.source)).collect()),
            ),
        }
    }
    fn enabled(self, cfg: &ProjectConfig) -> Vec<String> {
        match self {
            DefKind::Agents => cfg.enabled_agents.clone(),
            DefKind::Workflows => cfg.enabled_workflows.clone(),
        }
        .unwrap_or_default()
    }
}

/// Enable (`enabled`) or un-enable library definitions for the project by writing config.yaml.
/// All names are validated before anything is written; idempotent; project-layer names are a no-op;
/// definition files are never touched. Returns the new list.
pub fn set_enabled(project: &Project, kind: DefKind, names: &[String], enabled: bool) -> Result<Vec<String>> {
    if names.is_empty() {
        return Err(coded("BAD_REQUEST", format!("no {} names given", kind.noun())));
    }
    migrate_project(project)?;
    let raw = projects::read_config_raw(project);
    let cfg: ProjectConfig = serde_yaml::from_str::<Option<ProjectConfig>>(&raw).map_err(|e| anyhow!("invalid YAML in config.yaml: {e}"))?.unwrap_or_default();
    let current = kind.enabled(&cfg);
    let (library, project_layer) = kind.names(project);
    for n in names {
        let known = library.contains(n) || project_layer.contains(n) || (!enabled && current.contains(n));
        if !known {
            return Err(coded("BAD_REQUEST", format!("no {} named \"{n}\" in the library", kind.noun())));
        }
    }
    let mut list = current.clone();
    for n in names {
        if enabled {
            if library.contains(n) && !list.contains(n) {
                list.push(n.clone());
            }
        } else {
            list.retain(|x| x != n);
        }
    }
    if list != current {
        projects::save_config_raw(project, &projects::set_config_list(&raw, kind.key(), &list))?;
    }
    Ok(list)
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub name: String,
    pub description: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub source: Layer,
    pub added: bool,
    /// Workflow stage ids; empty for agents.
    pub stages: Vec<String>,
    /// Distinct agent and fixAgent names a workflow uses; empty for agents.
    pub agents: Vec<String>,
}

/// Every builtin/global definition of `kind`, flagged with whether the project has it.
pub fn catalog(project: &Project, kind: DefKind) -> Vec<CatalogItem> {
    migrate_logged(project);
    let cfg = projects::load_config(project);
    let enabled = kind.enabled(&cfg);
    let (_, project_layer) = kind.names(project);
    let added = |name: &str| enabled.iter().any(|n| n == name) || project_layer.iter().any(|n| n == name);
    match kind {
        DefKind::Agents => load_agents(None)
            .into_values()
            .map(|a| CatalogItem { added: added(&a.name), name: a.name, description: a.description, model: a.model, effort: a.effort, source: a.source, stages: vec![], agents: vec![] })
            .collect(),
        DefKind::Workflows => load_workflows(None)
            .0
            .into_values()
            .map(|w| {
                let mut agents: Vec<String> = vec![];
                for n in w.stages.iter().flat_map(|s| [s.agent.as_ref(), s.fix_agent.as_ref()]).flatten() {
                    if !agents.contains(n) {
                        agents.push(n.clone());
                    }
                }
                CatalogItem {
                    added: added(&w.name),
                    stages: w.stages.iter().map(|s| s.id.clone()).collect(),
                    agents,
                    name: w.name,
                    description: w.description,
                    model: None,
                    effort: None,
                    source: w.source,
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(effort: Option<&str>) -> String {
        let tools = Value::Sequence(vec![Value::String("Read".into()), Value::String("Edit".into())]);
        agent_to_markdown("dev", "Does things", Some("claude-opus-4-1"), effort, tools, "Be careful.\n\nSecond.")
    }

    #[test]
    fn round_trip_with_effort() {
        let out = md(Some("high"));
        assert!(out.contains("\neffort: high\n"));
        let a = agent_from_markdown(&out, Path::new("dev.md"), Layer::Global);
        assert_eq!(a.name, "dev");
        assert_eq!(a.description, "Does things");
        assert_eq!(a.model.as_deref(), Some("claude-opus-4-1"));
        assert_eq!(a.effort.as_deref(), Some("high"));
        assert_eq!(a.tools, vec!["Read", "Edit"]);
        assert_eq!(a.prompt, "Be careful.\n\nSecond.");
    }

    #[test]
    fn round_trip_without_effort_matches_old_format() {
        let out = md(None);
        assert!(!out.contains("effort"));
        assert_eq!(
            out,
            "---\nname: dev\ndescription: Does things\nmodel: claude-opus-4-1\ntools:\n- Read\n- Edit\n---\nBe careful.\n\nSecond.\n"
        );
        let a = agent_from_markdown(&out, Path::new("dev.md"), Layer::Global);
        assert_eq!(a.effort, None);
        assert_eq!(a.model.as_deref(), Some("claude-opus-4-1"));
    }

    #[test]
    fn old_agent_file_with_max_budget_still_loads_and_is_not_written_back() {
        let raw = "---\nname: dev\ndescription: Does things\nmodel: sonnet\ntools:\n- Read\nmaxBudgetUsd: 1.5\n---\nBe careful.\n";
        let a = agent_from_markdown(raw, Path::new("dev.md"), Layer::Global);
        assert_eq!(a.name, "dev");
        assert_eq!(a.tools, vec!["Read"]);
        assert_eq!(a.prompt, "Be careful.");
        let tools = Value::Sequence(vec![Value::String("Read".into())]);
        let out = agent_to_markdown(&a.name, &a.description, a.model.as_deref(), a.effort.as_deref(), tools, &a.prompt);
        assert!(!out.contains("maxBudgetUsd"));
        assert!(!md(Some("high")).contains("maxBudgetUsd"));
    }

    #[test]
    fn unknown_effort_in_file_is_ignored() {
        let a = agent_from_markdown("---\nname: x\nmodel: sonnet\neffort: turbo\n---\nhi\n", Path::new("x.md"), Layer::Global);
        assert_eq!(a.effort, None);
        assert_eq!(a.model.as_deref(), Some("sonnet"));
        assert_eq!(a.prompt, "hi");
    }

    #[test]
    fn save_agent_rejects_bad_effort_before_writing() {
        let dir = std::env::temp_dir().join(format!("shipyard-effort-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let input = AgentInput {
            name: "bad".into(),
            description: String::new(),
            model: Some("sonnet".into()),
            effort: Some("turbo".into()),
            tools: vec![],
            prompt: "p".into(),
        };
        let err = save_agent(Layer::Project, &input, Some(dir.to_str().unwrap())).unwrap_err().to_string();
        assert!(err.contains("effort must be one of low, medium, high, xhigh, max"), "{err}");
        assert!(!dir.exists(), "nothing may be created");
    }

    #[test]
    fn builtin_agents_have_no_effort() {
        let agents = load_agents(None);
        assert!(!agents.is_empty());
        // only the bundled layer: the machine's global library may legitimately set effort
        assert!(agents.values().filter(|a| a.source == Layer::Builtin).all(|a| a.effort.is_none()));
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-disable-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn names<T>(m: &IndexMap<String, T>) -> Vec<String> {
        m.keys().cloned().collect()
    }

    fn fake(name: &str, source: Layer) -> AgentDef {
        AgentDef { name: name.into(), description: String::new(), model: None, effort: None, tools: vec![], prompt: "p".into(), source, path: String::new(), overrides: vec![] }
    }

    fn project_at(dir: &Path) -> Project {
        Project { id: "t".into(), name: "t".into(), path: dir.display().to_string(), added_at: String::new() }
    }

    fn project_with_config(tag: &str, config: &str) -> (PathBuf, Project) {
        let dir = tmp(tag);
        fs::create_dir_all(dir.join(".orchestrator")).unwrap();
        fs::write(dir.join(".orchestrator/config.yaml"), config).unwrap();
        let p = project_at(&dir);
        (dir, p)
    }

    fn cfg_path(dir: &Path) -> PathBuf {
        dir.join(".orchestrator/config.yaml")
    }

    fn wf(src: &str) -> WorkflowDef {
        let w = parse_workflow(src).unwrap();
        WorkflowDef { name: w.name, description: w.description, stages: w.stages, source: Layer::Builtin, path: String::new(), overrides: vec![], raw: src.into() }
    }

    fn lib_hash() -> String {
        let mut files = vec![];
        for sub in ["agents", "workflows"] {
            files.extend(list_files(&builtin_library().join(sub), &["md", "yaml", "yml"]));
        }
        let mut all = String::new();
        for f in files {
            all.push_str(&f.display().to_string());
            all.push_str(&fs::read_to_string(f).unwrap());
        }
        sha1_smol::Sha1::from(&all).digest().to_string()
    }

    const LEGACY: &str = "# my note\nbudgetUsd: 5\ndisabledAgents: [reviewer]\n# trailing comment\nmodels: {}\n";

    #[test]
    fn filter_enabled_cases() {
        let mut m = IndexMap::new();
        m.insert("p".to_string(), fake("p", Layer::Project));
        m.insert("a".to_string(), fake("a", Layer::Builtin));
        m.insert("b".to_string(), fake("b", Layer::Global));
        let src = |a: &AgentDef| a.source;
        assert_eq!(names(&filter_enabled(m.clone(), None, src)), ["p", "a", "b"]);
        assert_eq!(names(&filter_enabled(m.clone(), Some(&[]), src)), ["p"]);
        assert_eq!(names(&filter_enabled(m.clone(), Some(&["b".to_string(), "ghost".to_string()]), src)), ["p", "b"]);
    }

    #[test]
    fn fresh_config_resolves_to_nothing() {
        let (dir, p) = project_with_config("fresh", projects::DEFAULT_CONFIG_YAML);
        assert!(load_project_agents(&p).is_empty());
        assert!(load_project_workflows(&p).0.is_empty());
        assert!(project_library_empty(&p));
        assert_eq!(fs::read_to_string(cfg_path(&dir)).unwrap(), projects::DEFAULT_CONFIG_YAML, "no migration write");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_model_precedence() {
        let map = |k: &str, v: &str| IndexMap::from([(k.to_string(), v.to_string())]);
        let (proj, sett) = (map("eng", "opus"), map("eng", "haiku"));
        assert_eq!(resolve_model(Some("x"), Some(&proj), &sett, "eng", Some("sonnet"), None), "x");
        assert_eq!(resolve_model(None, Some(&proj), &sett, "eng", Some("sonnet"), None), "opus");
        assert_eq!(resolve_model(None, None, &sett, "eng", Some("sonnet"), None), "haiku");
        assert_eq!(resolve_model(None, Some(&proj), &sett, "other", Some("fable"), None), "fable");
        assert_eq!(resolve_model(None, None, &IndexMap::new(), "other", None, None), "sonnet");
        assert_eq!(resolve_model(None, None, &IndexMap::new(), "other", None, Some("haiku")), "haiku");
        // The fallback never beats an agent's own model or any explicit setting.
        assert_eq!(resolve_model(None, None, &IndexMap::new(), "other", Some("opus"), Some("haiku")), "opus");
        assert_eq!(resolve_model(None, None, &sett, "eng", None, Some("opus")), "haiku");
    }

    #[test]
    fn mode_preview_lists_what_each_mode_enables() {
        let v = mode_preview();
        assert_eq!(v["empty"], serde_json::json!({"agents": [], "workflows": []}));
        assert_eq!(v["starter"]["workflows"], serde_json::json!(["bugfix", "feature", "quick"]));
        for mode in ["empty", "starter", "full"] {
            for list in ["agents", "workflows"] {
                for n in v[mode][list].as_array().unwrap() {
                    assert!(!["lead", "harbormaster", "pilot"].contains(&n.as_str().unwrap()), "{mode} {list} {n}");
                }
            }
        }
        let b = builtin_library();
        let files = |d: &str, ext: &str| list_files(&b.join(d), &[ext]).len();
        assert_eq!(v["full"]["agents"].as_array().unwrap().len(), files("agents", ".md"));
        assert_eq!(v["full"]["workflows"].as_array().unwrap().len(), files("workflows", ".yaml") + files("workflows", ".yml"));
    }

    const BASE: &str = "name: base\ndescription: Base pipeline\nstages:\n  - { id: spec, type: agent, agent: product-manager, output: criteria }\n  - { id: design, type: agent, agent: designer, optional: true }\n  - { id: build, type: agent, agent: engineer }\n  - { id: review, type: agent, agent: reviewer, optional: true }\n  - { id: verify, type: verify, agent: tester }\n";
    const DESIGN_PHASE: &str = "name: design-phase\npartial: true\nstages:\n  - { id: brainstorm, type: agent, agent: brainstormer, produces: [brainstorm.md] }\n  - { id: design, type: agent, agent: designer, approval: true }\n";
    const CHECKS: &str = "name: checks\npartial: true\nstages:\n  - { id: review, type: agent, agent: reviewer }\n  - { id: verify, type: verify, agent: tester }\n";

    /// Definitions as if each workflow were in the built-in layer.
    fn defs(raws: &[&str]) -> Defs {
        let mut d = Defs::default();
        for raw in raws {
            let name = read_file(raw).unwrap().name;
            d.0.entry(name.clone()).or_default().push((Layer::Builtin, PathBuf::from(format!("{name}.yaml")), raw.to_string()));
        }
        d
    }

    fn resolve_in(raw: &str, d: &Defs) -> Result<ParsedWorkflow> {
        resolve(raw, d, None, &mut vec![])
    }

    fn ids(w: &ParsedWorkflow) -> Vec<&str> {
        w.stages.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn include_then_edit_replaces_copying_a_workflow() {
        let d = defs(&[BASE]);
        let w = resolve_in(
            "name: design-first\nstages:\n  - include: base\nremove: [review]\nchange:\n  design: { optional: false, approval: true, instructions: Use brainstorm.md }\nadd:\n  - before: design\n    stage: { id: brainstorm, type: agent, agent: brainstormer, produces: [brainstorm.md] }\n  - after: brainstorm\n    stage: { id: pick, type: agent, agent: designer }\n",
            &d,
        )
        .unwrap();
        assert_eq!(ids(&w), ["spec", "brainstorm", "pick", "design", "build", "verify"]);
        assert_eq!(w.includes, ["base"]);
        assert_eq!(w.description, "Base pipeline", "one include and no description: inherited");
        let design = &w.stages[3];
        assert_eq!((design.optional, design.approval, design.instructions.as_deref()), (Some(false), Some(true), Some("Use brainstorm.md")));
        assert_eq!(design.agent.as_deref(), Some("designer"), "fields not in `change` are kept");
        let out = serde_json::to_value(&w).unwrap();
        assert_eq!(out["includes"], serde_json::json!(["base"]));
        assert!(out.get("partial").is_none());
    }

    #[test]
    fn include_composes_blocks_and_own_stages() {
        let d = defs(&[DESIGN_PHASE, CHECKS]);
        let w = resolve_in(
            "name: landing\ndescription: Landing pages\nstages:\n  - include: design-phase\n  - { id: spec, type: agent, agent: product-manager, output: criteria }\n  - { id: build, type: agent, agent: frontend-engineer }\n  - include: checks\n",
            &d,
        )
        .unwrap();
        assert_eq!(ids(&w), ["brainstorm", "design", "spec", "build", "review", "verify"]);
        assert_eq!(w.includes, ["design-phase", "checks"]);
        assert_eq!(w.description, "Landing pages");
        // The same block twice, told apart by a prefix.
        let w = resolve_in("name: two\nstages:\n  - { include: design-phase, as: web }\n  - { include: design-phase, as: app }\n", &d).unwrap();
        assert_eq!(ids(&w), ["web-brainstorm", "web-design", "app-brainstorm", "app-design"]);
    }

    #[test]
    fn includes_nest_and_loops_are_refused() {
        let outer = "name: outer\nstages:\n  - include: middle\n";
        let middle = "name: middle\npartial: true\nstages:\n  - include: design-phase\n  - { id: build, type: agent, agent: engineer }\n";
        let d = defs(&[DESIGN_PHASE, middle, outer]);
        assert_eq!(ids(&resolve_in(outer, &d).unwrap()), ["brainstorm", "design", "build"]);

        let a = "name: a\nstages:\n  - include: b\n";
        let b = "name: b\nstages:\n  - include: a\n";
        let d = defs(&[a, b]);
        let e = resolve_in(a, &d).unwrap_err().to_string();
        assert!(e.contains("loop") && e.contains("a → b → a"), "{e}");
        let me = "name: me\nstages:\n  - include: me\n";
        let e = resolve_in(me, &defs(&[me])).unwrap_err().to_string();
        assert!(e.contains("no lower-level \"me\""), "{e}");
    }

    #[test]
    fn partial_blocks_skip_whole_workflow_checks_until_included() {
        // Alone, a verify without criteria is fine for a partial block…
        assert!(parse_workflow(CHECKS).unwrap().partial);
        // …but not for a full workflow, and the including workflow is checked as a whole.
        let e = parse_workflow(&CHECKS.replace("partial: true\n", "")).unwrap_err().to_string();
        assert!(e.contains("verify stage needs an earlier stage"), "{e}");
        let d = defs(&[CHECKS]);
        let e = resolve_in("name: x\nstages:\n  - { id: build, type: agent, agent: engineer }\n  - include: checks\n", &d).unwrap_err().to_string();
        assert!(e.contains("verify stage needs an earlier stage"), "{e}");
    }

    #[test]
    fn include_reports_mistakes_clearly() {
        let d = defs(&[BASE, DESIGN_PHASE]);
        let err = |raw: &str| resolve_in(raw, &d).unwrap_err().to_string();
        assert!(err("name: x\nstages:\n  - include: nope\n").contains("no workflow \"nope\""));
        assert!(err("name: x\nstages:\n  - include: base\nremove: [ghost]\n").contains("remove: there is no stage \"ghost\""));
        assert!(err("name: x\nstages:\n  - include: base\nchange: { ghost: { optional: true } }\n").contains("change: there is no stage \"ghost\""));
        assert!(err("name: x\nstages:\n  - include: base\nchange: { design: { id: other } }\n").contains("can't rename"));
        let e = err("name: x\nstages:\n  - include: base\nadd: [{ before: ghost, stage: { id: b, type: agent, agent: a } }]\n");
        assert!(e.contains("no stage \"ghost\" to put it before") && e.contains("spec, design"), "{e}");
        assert!(err("name: x\nstages:\n  - include: base\nadd: [{ stage: { id: b, type: agent, agent: a } }]\n").contains("exactly one of `before` or `after`"));
        let e = err("name: x\nstages:\n  - include: base\n  - include: design-phase\n");
        assert!(e.contains("duplicate stage id \"design\"") && e.contains("as: <prefix>"), "{e}");
        assert!(err("name: x\nstages:\n  - include: base\nremove: [spec]\n").contains("verify stage needs an earlier stage"), "the result is validated");
        assert!(err("name: x\nstages:\n  - { include: base, as: Bad }\n").contains("`as` must be"));
        assert!(err("name: x\nstages:\n  - { id: a, typo: agent }\n").starts_with("stage 1:"));
        let e = err("name: x\nextends: base\n");
        assert!(e.contains("`extends` is now `include`"), "{e}");
        // Errors inside an included workflow say where they come from.
        let broken = "name: broken\nstages:\n  - include: nope\n";
        let d = defs(&[broken]);
        let e = resolve_in("name: x\nstages:\n  - include: broken\n", &d).unwrap_err().to_string();
        assert!(e.starts_with("in included \"broken\": includes \"nope\""), "{e}");
    }

    #[test]
    fn library_resolves_includes_across_layers() {
        let (dir, _) = project_with_config("include", "enabledWorkflows: [feature]\n");
        let wdir = dir.join(".orchestrator/workflows");
        fs::create_dir_all(&wdir).unwrap();
        // A sibling built on feature, a same-name tweak of the built-in feature, and a broken one.
        fs::write(wdir.join("design-first.yaml"), "name: design-first\nstages:\n  - include: feature\nadd:\n  - before: spec\n    stage: { id: brainstorm, type: agent, agent: brainstormer }\n").unwrap();
        fs::write(wdir.join("feature.yaml"), "name: feature\nstages:\n  - include: feature\nremove: [review]\n").unwrap();
        fs::write(wdir.join("broken.yaml"), "name: broken\nstages:\n  - include: feature\nremove: [nope]\n").unwrap();
        let path = dir.display().to_string();
        let (all, errors) = load_workflows_in(Some(&path), LibraryMode::Full);
        let builtin: Vec<String> = load_workflows_in(None, LibraryMode::Full).0["feature"].stages.iter().map(|s| s.id.clone()).collect();
        let without_review: Vec<String> = builtin.iter().filter(|s| *s != "review").cloned().collect();

        let feature = &all["feature"];
        assert_eq!(feature.source, Layer::Project);
        assert!(feature.overrides.contains(&Layer::Builtin));
        assert_eq!(feature.stages.iter().map(|s| s.id.clone()).collect::<Vec<_>>(), without_review);
        // design-first includes the effective feature, i.e. the project's tweak, which itself includes the built-in.
        let df: Vec<String> = all["design-first"].stages.iter().map(|s| s.id.clone()).collect();
        assert_eq!(df[0], "brainstorm");
        assert_eq!(df[1..], without_review[..]);
        assert!(errors.iter().any(|e| e.path.ends_with("broken.yaml") && e.error.contains("no stage \"nope\"")), "{errors:?}");
        assert!(!all.contains_key("broken"));

        // Saving checks resolve the same way: an include of its own name means the layer below.
        let w = parse_workflow_in("name: feature\nstages:\n  - include: feature\n", Layer::Project, Some(&path)).unwrap();
        assert_eq!(w.stages.iter().map(|s| s.id.clone()).collect::<Vec<_>>(), builtin);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generalist_checks_its_own_work_and_leaves_commits_to_shipyard() {
        let p = generalist_agent("sonnet".into()).prompt;
        assert!(!p.to_lowercase().contains("commit"), "Shipyard commits; agents are told not to");
        assert!(p.contains("Nobody else checks your work") && p.contains("each command you ran"));
    }

    #[test]
    fn a_hidden_file_deletes_the_agent_including_a_builtin() {
        let (dir, _) = project_with_config("hidden", "enabledAgents: [architect]\n");
        let path = dir.display().to_string();
        assert!(load_agents_in(Some(&path), LibraryMode::Full).contains_key("architect"));
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/architect.md"), "---\nname: architect\nhidden: true\n---\n").unwrap();
        assert!(!load_agents_in(Some(&path), LibraryMode::Full).contains_key("architect"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_layer_is_always_on_and_overrides_library() {
        let (dir, p) = project_with_config("layer", "enabledAgents: [reviewer]\nenabledWorkflows: []\n");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/zed.md"), "---\nname: zed\n---\nhi").unwrap();
        fs::write(dir.join(".orchestrator/agents/reviewer.md"), "---\nname: reviewer\n---\nmine").unwrap();
        let agents = load_project_agents(&p);
        assert_eq!(names(&agents), ["reviewer", "zed"]);
        assert_eq!(agents.len(), 2);
        assert_eq!(agents["reviewer"].source, Layer::Project);
        assert_eq!(agents["reviewer"].prompt, "mine");
        assert_eq!(agents["zed"].source, Layer::Project);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enabled_library_agents_resolve_and_unknown_names_are_ignored() {
        let (dir, p) = project_with_config("enabled", "enabledAgents: [engineer, ghost]\nenabledWorkflows: [feature]\n");
        assert_eq!(names(&load_project_agents(&p)), ["engineer"]);
        assert_eq!(names(&load_project_workflows(&p).0), ["feature"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_enables_what_resolved_before_and_drops_disabled_agents() {
        let (dir, p) = project_with_config("migrate", LEGACY);
        let mut before = names(&load_agents(Some(&p.path)));
        before.retain(|n| n != "reviewer");
        let wf_before = names(&load_workflows(Some(&p.path)).0);
        assert!(migrate_project(&p).unwrap());
        let text = fs::read_to_string(cfg_path(&dir)).unwrap();
        assert!(!text.contains("disabledAgents"), "{text}");
        assert!(text.contains("# my note") && text.contains("# trailing comment") && text.contains("budgetUsd: 5") && text.contains("models: {}"));
        assert_eq!(names(&load_project_agents(&p)), before);
        assert_eq!(names(&load_project_workflows(&p).0), wf_before);
        assert!(!migrate_project(&p).unwrap());
        assert_eq!(fs::read_to_string(cfg_path(&dir)).unwrap(), text, "second run is a no-op");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_handles_block_style_disabled_agents() {
        let (dir, p) = project_with_config("block", "budgetUsd: 5\ndisabledAgents:\n  - reviewer\n  - architect\n# end\n");
        assert!(migrate_project(&p).unwrap());
        let agents = load_project_agents(&p);
        assert!(!agents.contains_key("reviewer") && !agents.contains_key("architect") && agents.contains_key("engineer"));
        let text = fs::read_to_string(cfg_path(&dir)).unwrap();
        assert!(!text.contains("disabledAgents") && !text.contains("- reviewer") && text.contains("# end"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_never_touches_broken_yaml() {
        let (dir, p) = project_with_config("broken", "budgetUsd: [oops\n");
        assert!(migrate_project(&p).is_err());
        assert_eq!(fs::read_to_string(cfg_path(&dir)).unwrap(), "budgetUsd: [oops\n");
        assert!(migrated_config("budgetUsd: [oops\n").is_err());
        // Resolution falls back to keeping everything.
        assert!(load_project_agents(&p).contains_key("engineer"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrated_config_is_none_when_lists_exist() {
        assert_eq!(migrated_config(projects::DEFAULT_CONFIG_YAML).unwrap(), None);
        assert!(migrated_config("enabledAgents: []\n").unwrap().unwrap().contains("enabledWorkflows: ["));
    }

    #[test]
    fn set_enabled_adds_many_removes_and_is_idempotent() {
        let (dir, p) = project_with_config("set", "# note\nenabledAgents: []\nenabledWorkflows: []\nbudgetUsd: 5\n");
        let before_lib = lib_hash();
        let two = vec!["engineer".to_string(), "reviewer".to_string()];
        assert_eq!(set_enabled(&p, DefKind::Agents, &two, true).unwrap(), two);
        let text = fs::read(cfg_path(&dir)).unwrap();
        assert_eq!(set_enabled(&p, DefKind::Agents, &two, true).unwrap(), two);
        assert_eq!(fs::read(cfg_path(&dir)).unwrap(), text, "re-add must not rewrite");
        assert_eq!(names(&load_project_agents(&p)), ["engineer", "reviewer"]);
        assert_eq!(set_enabled(&p, DefKind::Agents, &["engineer".to_string()], false).unwrap(), ["reviewer"]);
        assert_eq!(set_enabled(&p, DefKind::Workflows, &["feature".to_string()], true).unwrap(), ["feature"]);
        let s = fs::read_to_string(cfg_path(&dir)).unwrap();
        assert!(s.contains("# note") && s.contains("budgetUsd: 5"));
        assert_eq!(lib_hash(), before_lib, "builtin library untouched");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_enabled_rejects_unknown_and_empty_without_writing() {
        let (dir, p) = project_with_config("setbad", "enabledAgents: []\nenabledWorkflows: []\n");
        let before = fs::read(cfg_path(&dir)).unwrap();
        let err = set_enabled(&p, DefKind::Agents, &["engineer".to_string(), "ghost".to_string()], true).unwrap_err();
        assert_eq!(err.to_string(), "no agent named \"ghost\" in the library");
        assert_eq!(err.downcast_ref::<crate::error::Coded>().unwrap().code, "BAD_REQUEST");
        assert!(set_enabled(&p, DefKind::Workflows, &["nope".to_string()], true).is_err());
        assert!(set_enabled(&p, DefKind::Agents, &[], true).is_err());
        assert_eq!(fs::read(cfg_path(&dir)).unwrap(), before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_enabled_on_a_project_layer_name_is_a_noop_and_keeps_the_file() {
        let (dir, p) = project_with_config("setproj", "enabledAgents: []\nenabledWorkflows: []\n");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        let file = dir.join(".orchestrator/agents/zed.md");
        fs::write(&file, "---\nname: zed\n---\nhi").unwrap();
        let before = fs::read(cfg_path(&dir)).unwrap();
        assert!(set_enabled(&p, DefKind::Agents, &["zed".to_string()], true).unwrap().is_empty());
        assert!(set_enabled(&p, DefKind::Agents, &["zed".to_string()], false).unwrap().is_empty());
        assert_eq!(fs::read(cfg_path(&dir)).unwrap(), before);
        assert!(file.exists());
        assert!(load_project_agents(&p).contains_key("zed"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_enabled_never_overwrites_a_broken_config() {
        let (dir, p) = project_with_config("setbroken", "budgetUsd: [oops\n");
        assert!(set_enabled(&p, DefKind::Agents, &["engineer".to_string()], true).is_err());
        assert_eq!(fs::read_to_string(cfg_path(&dir)).unwrap(), "budgetUsd: [oops\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalog_flags_added_items() {
        let (dir, p) = project_with_config("catalog", "enabledAgents: [engineer]\nenabledWorkflows: [feature]\n");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/architect.md"), "---\nname: architect\n---\nmine").unwrap();
        let agents = catalog(&p, DefKind::Agents);
        let added = |n: &str| agents.iter().find(|a| a.name == n).unwrap().added;
        assert!(added("engineer") && added("architect") && !added("reviewer"));
        assert!(agents.iter().all(|a| a.source != Layer::Project && a.stages.is_empty()));
        let wfs = catalog(&p, DefKind::Workflows);
        let feature = wfs.iter().find(|w| w.name == "feature").unwrap();
        assert!(feature.added && !feature.stages.is_empty() && !feature.agents.is_empty());
        let mut uniq = feature.agents.clone();
        uniq.dedup();
        assert_eq!(uniq, feature.agents);
        assert!(wfs.iter().any(|w| !w.added));
        let json = serde_json::to_value(&agents[0]).unwrap();
        assert!(json.get("added").is_some() && json.get("source").is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn workflow_missing_agent_checks_agent_and_fix_agent() {
        let def = wf("name: w\nstages:\n  - id: a\n    type: agent\n    agent: architect\n  - id: b\n    type: agent\n    agent: engineer\n    fixAgent: reviewer\n");
        let mut agents = IndexMap::new();
        assert_eq!(workflow_missing_agent(&def, &agents).as_deref(), Some("architect"));
        agents.insert("architect".to_string(), fake("architect", Layer::Builtin));
        agents.insert("engineer".to_string(), fake("engineer", Layer::Builtin));
        assert_eq!(workflow_missing_agent(&def, &agents).as_deref(), Some("reviewer"));
        agents.insert("reviewer".to_string(), fake("reviewer", Layer::Builtin));
        assert_eq!(workflow_missing_agent(&def, &agents), None);
    }

    #[test]
    fn check_workflow_runnable_messages() {
        let (dir, p) = project_with_config("runnable", "enabledAgents: [engineer]\nenabledWorkflows: [feature]\n");
        assert_eq!(check_workflow_runnable(&p, "nope").unwrap_err().to_string(), "unknown workflow \"nope\"");
        assert_eq!(check_workflow_runnable(&p, "bugfix").unwrap_err().to_string(), "workflow \"bugfix\" is not enabled for this project");
        let msg = check_workflow_runnable(&p, "feature").unwrap_err().to_string();
        assert!(msg.starts_with("workflow \"feature\" needs agent \"") && msg.ends_with("\", which is not enabled for this project"), "{msg}");
        assert!(check_workflow_runnable(&p, GENERALIST).is_ok());
        let all = load_workflows(None).0;
        let agents: Vec<String> = all["feature"].stages.iter().flat_map(|s| [s.agent.clone(), s.fix_agent.clone()]).flatten().collect();
        set_enabled(&p, DefKind::Agents, &agents, true).unwrap();
        assert!(check_workflow_runnable(&p, "feature").is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    fn dir_hash(dir: &Path) -> String {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            let Ok(rd) = fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() { walk(&p, out) } else { out.push(p) }
            }
        }
        let mut files = vec![];
        walk(dir, &mut files);
        files.sort();
        let mut h = sha1_smol::Sha1::new();
        for f in files {
            h.update(f.display().to_string().as_bytes());
            h.update(&fs::read(&f).unwrap());
        }
        h.digest().to_string()
    }

    fn builtin_names<T>(m: &IndexMap<String, T>, src: impl Fn(&T) -> Layer) -> HashSet<String> {
        m.iter().filter(|(_, v)| src(v) == Layer::Builtin).map(|(k, _)| k.clone()).collect()
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn starter_agents() -> HashSet<String> {
        let mut out = HashSet::new();
        for n in STARTER_WORKFLOWS {
            let raw = fs::read_to_string(builtin_library().join(format!("workflows/{n}.yaml"))).unwrap();
            let w = parse_workflow(&raw).unwrap();
            out.extend(w.stages.iter().flat_map(|s| [s.agent.clone(), s.fix_agent.clone()]).flatten());
        }
        out
    }

    #[test]
    fn modes_filter_builtins() {
        let (full_a, full_w) = (load_agents_in(None, LibraryMode::Full), load_workflows_in(None, LibraryMode::Full).0);
        assert_eq!(builtin_names(&full_a, |a| a.source).len(), 9);
        assert_eq!(builtin_names(&full_w, |w| w.source), set(&["quick", "bugfix", "feature"]));

        let (a, w) = (load_agents_in(None, LibraryMode::Starter), load_workflows_in(None, LibraryMode::Starter).0);
        assert_eq!(builtin_names(&w, |w| w.source), set(&STARTER_WORKFLOWS));
        assert_eq!(builtin_names(&a, |a| a.source), starter_agents());
        assert!(starter_agents().len() < 9 && !starter_agents().is_empty());

        let (a, w) = (load_agents_in(None, LibraryMode::Empty), load_workflows_in(None, LibraryMode::Empty));
        assert!(builtin_names(&a, |a| a.source).is_empty());
        assert!(builtin_names(&w.0, |w| w.source).is_empty());
        assert!(w.1.is_empty());
    }

    #[test]
    fn user_layers_are_present_in_every_mode() {
        let (dir, p) = project_with_config("usermodes", "enabledAgents: []\nenabledWorkflows: []\n");
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::create_dir_all(dir.join(".orchestrator/workflows")).unwrap();
        fs::write(dir.join(".orchestrator/agents/zed.md"), "---\nname: zed\n---\nhi").unwrap();
        fs::write(dir.join(".orchestrator/workflows/mine.yaml"), "name: mine\nstages:\n  - id: a\n    type: agent\n    agent: zed\n").unwrap();
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty] {
            assert!(load_agents_in(Some(&p.path), mode).contains_key("zed"), "{mode:?}");
            assert!(load_workflows_in(Some(&p.path), mode).0.contains_key("mine"), "{mode:?}");
        }
        // switching is immediate
        assert!(settings::with_mode(LibraryMode::Empty, || !load_workflows(None).0.contains_key("quick")));
        assert!(load_workflows(None).0.contains_key("quick"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_agents_never_listed_and_user_files_are_ordinary_agents() {
        let (dir, p) = project_with_config("sysnames", "enabledAgents: []\nenabledWorkflows: []\n");
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty] {
            for loaded in [load_agents_in(Some(&p.path), mode), load_agents_in(None, mode)] {
                for n in ["lead", "harbormaster", "pilot"] {
                    assert!(!loaded.contains_key(n), "{mode:?} {n}");
                }
            }
        }
        assert!(builtin_names(&load_agents_in(None, LibraryMode::Empty), |a| a.source).is_empty());
        assert!(builtin_names(&load_workflows_in(None, LibraryMode::Empty).0, |w| w.source).is_empty());
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        for n in ["lead", "harbormaster", "pilot"] {
            fs::write(dir.join(format!(".orchestrator/agents/{n}.md")), format!("---\nname: {n}\n---\nmine")).unwrap();
        }
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty] {
            let loaded = load_agents_in(Some(&p.path), mode);
            for n in ["lead", "harbormaster", "pilot"] {
                assert_eq!((loaded[n].source, loaded[n].prompt.as_str()), (Layer::Project, "mine"), "{mode:?} {n}");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_agents_are_always_available_to_validation() {
        let (dir, p) = project_with_config("sysval", "enabledAgents: []\nenabledWorkflows: [sys]\n");
        fs::create_dir_all(dir.join(".orchestrator/workflows")).unwrap();
        fs::write(
            dir.join(".orchestrator/workflows/sys.yaml"),
            "name: sys\nstages:\n  - id: a\n    type: agent\n    agent: pilot\n    fixAgent: harbormaster\n",
        )
        .unwrap();
        fs::write(
            dir.join(".orchestrator/workflows/gone.yaml"),
            "name: gone\nstages:\n  - id: a\n    type: agent\n    agent: pilot\n    fixAgent: nobody\n",
        )
        .unwrap();
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty] {
            settings::with_mode(mode, || {
                let w = load_workflows_in(Some(&p.path), mode).0["sys"].clone();
                assert_eq!(workflow_missing_agent(&w, &IndexMap::new()), None, "{mode:?}");
                assert!(hidden_agent_warnings(&w, Some(&p.path), mode).is_empty(), "{mode:?}");
                assert!(check_workflow_runnable(&p, "sys").is_ok(), "{mode:?}");
                let g = load_workflows_in(Some(&p.path), mode).0["gone"].clone();
                assert_eq!(workflow_missing_agent(&g, &IndexMap::new()).as_deref(), Some("nobody"));
            });
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn workflow_using_a_hidden_agent_warns_and_fails_clearly() {
        let (dir, p) = project_with_config("hidden", "enabledAgents: [designer]\nenabledWorkflows: []\n");
        fs::create_dir_all(dir.join(".orchestrator/workflows")).unwrap();
        fs::write(dir.join(".orchestrator/workflows/ui.yaml"), "name: ui\nstages:\n  - id: a\n    type: agent\n    agent: designer\n").unwrap();
        settings::with_mode(LibraryMode::Empty, || {
            let (wfs, errors) = load_project_workflows(&p);
            assert!(errors.is_empty());
            let w = &wfs["ui"];
            let warnings = hidden_agent_warnings(w, Some(&p.path), LibraryMode::Empty);
            assert_eq!(warnings, ["Uses agent \"designer\", which is hidden by your library setting. Runs will fail until you show it."]);
            let msg = check_workflow_runnable(&p, "ui").unwrap_err().to_string();
            assert!(msg.starts_with("workflow \"ui\" needs agent \"designer\""), "{msg}");
        });
        settings::with_mode(LibraryMode::Full, || {
            let w = load_project_workflows(&p).0["ui"].clone();
            assert!(hidden_agent_warnings(&w, Some(&p.path), LibraryMode::Full).is_empty());
            assert!(check_workflow_runnable(&p, "ui").is_ok());
        });
        // a user-defined agent of the same name is not hidden
        fs::create_dir_all(dir.join(".orchestrator/agents")).unwrap();
        fs::write(dir.join(".orchestrator/agents/designer.md"), "---\nname: designer\n---\nmine").unwrap();
        let w = load_workflows_in(Some(&p.path), LibraryMode::Empty).0["ui"].clone();
        assert!(hidden_agent_warnings(&w, Some(&p.path), LibraryMode::Empty).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mode_changes_never_touch_files() {
        let (dir, p) = project_with_config("hash", "enabledAgents: [lead]\nenabledWorkflows: []\n");
        let (lib_before, proj_before) = (dir_hash(&builtin_library()), dir_hash(&dir.join(".orchestrator")));
        let home = std::env::temp_dir().join(format!("shipyard-settings-hash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        for mode in [LibraryMode::Full, LibraryMode::Starter, LibraryMode::Empty, LibraryMode::Starter] {
            settings::update_in(&home, &serde_json::json!({"libraryMode": mode.as_str()})).unwrap();
            settings::reset_in(&home).unwrap();
            let _ = load_agents_in(Some(&p.path), mode);
            let (wfs, _) = load_workflows_in(Some(&p.path), mode);
            for w in wfs.values() {
                let _ = hidden_agent_warnings(w, Some(&p.path), mode);
            }
        }
        let migrated = std::env::temp_dir().join(format!("shipyard-settings-hash2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&migrated);
        fs::create_dir_all(&migrated).unwrap();
        fs::write(migrated.join("projects.json"), "[]").unwrap();
        settings::resolve_in(&migrated);
        assert_eq!(dir_hash(&builtin_library()), lib_before);
        assert_eq!(dir_hash(&dir.join(".orchestrator")), proj_before);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&home);
        let _ = fs::remove_dir_all(&migrated);
    }

    #[test]
    fn generalist_shapes() {
        let w = generalist_workflow();
        assert_eq!(w.name, GENERALIST);
        assert_eq!(w.stages.len(), 1);
        assert_eq!(w.stages[0].id, "build");
        assert_eq!(w.stages[0].kind, StageType::Agent);
        assert_eq!(w.stages[0].agent.as_deref(), Some(GENERALIST));
        assert!(parse_workflow(&w.raw).is_ok());
        let a = generalist_agent("haiku".into());
        assert_eq!(a.name, GENERALIST);
        assert_eq!(a.model.as_deref(), Some("haiku"));
        assert!(a.tools.contains(&"Edit".to_string()) && !a.prompt.is_empty());
    }
}
