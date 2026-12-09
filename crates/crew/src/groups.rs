//! Agent groups the user makes in the Library, in `orch_home()/groups.json`.
//! An agent is in at most one group. Assignments are kept here, not in the agent files,
//! so built-in agents can be grouped too.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::error::coded;
use crate::paths::{orch_home, read_json, slugify, write_json};

/// A named set of agents.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Group {
    /// Slug of the name, unique among groups.
    pub id: String,
    /// Display name, unique case-insensitively.
    pub name: String,
    /// Names of the agents in this group, in the order they were added.
    #[serde(default)]
    pub agents: Vec<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    groups: Vec<Group>,
}

fn file() -> PathBuf {
    orch_home().join("groups.json")
}

fn load(f: &Path) -> File {
    read_json(f).unwrap_or_default()
}

fn clean_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 60 {
        return Err(coded("BAD_REQUEST", "group name must be 1-60 characters"));
    }
    Ok(n.to_string())
}

fn check_unique(file: &File, name: &str, except: Option<&str>) -> Result<()> {
    if file
        .groups
        .iter()
        .any(|g| Some(g.id.as_str()) != except && g.name.eq_ignore_ascii_case(name))
    {
        return Err(coded(
            "CONFLICT",
            format!("a group named {name} already exists"),
        ));
    }
    Ok(())
}

fn position(file: &File, id: &str) -> Result<usize> {
    file.groups
        .iter()
        .position(|g| g.id == id)
        .ok_or_else(|| coded("NOT_FOUND", format!("unknown group {id}")))
}

/// Groups stored in file `f`.
pub fn list_in(f: &Path) -> Vec<Group> {
    load(f).groups
}

/// Add a group named `name`; `BAD_REQUEST` for a bad name, `CONFLICT` for a duplicate.
pub fn create_in(f: &Path, name: &str) -> Result<Group> {
    let name = clean_name(name)?;
    let mut data = load(f);
    check_unique(&data, &name, None)?;
    let base = slugify(&name);
    let mut id = base.clone();
    let mut n = 2;
    while data.groups.iter().any(|g| g.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    let g = Group {
        id,
        name,
        agents: vec![],
    };
    data.groups.push(g.clone());
    write_json(f, &data)?;
    Ok(g)
}

/// Rename group `id`.
pub fn rename_in(f: &Path, id: &str, name: &str) -> Result<Group> {
    let name = clean_name(name)?;
    let mut data = load(f);
    let i = position(&data, id)?;
    check_unique(&data, &name, Some(id))?;
    data.groups[i].name = name;
    let g = data.groups[i].clone();
    write_json(f, &data)?;
    Ok(g)
}

/// Deleting a group ungroups its agents.
pub fn delete_in(f: &Path, id: &str) -> Result<()> {
    let mut data = load(f);
    let i = position(&data, id)?;
    data.groups.remove(i);
    write_json(f, &data)
}

/// Moves the agent into the group (out of any other one).
pub fn assign_in(f: &Path, id: &str, agent: &str) -> Result<Group> {
    let agent = agent.trim();
    if agent.is_empty() {
        return Err(coded("BAD_REQUEST", "agent name is empty"));
    }
    let mut data = load(f);
    let i = position(&data, id)?;
    for g in &mut data.groups {
        g.agents.retain(|a| a != agent);
    }
    data.groups[i].agents.push(agent.to_string());
    let g = data.groups[i].clone();
    write_json(f, &data)?;
    Ok(g)
}

/// Take the agent out of whatever group it is in.
pub fn unassign_in(f: &Path, agent: &str) -> Result<()> {
    let mut data = load(f);
    for g in &mut data.groups {
        g.agents.retain(|a| a != agent);
    }
    write_json(f, &data)
}

/// [`list_in`] on the app's groups file.
pub fn list() -> Vec<Group> {
    list_in(&file())
}
/// [`create_in`] on the app's groups file.
pub fn create(name: &str) -> Result<Group> {
    create_in(&file(), name)
}
/// [`rename_in`] on the app's groups file.
pub fn rename(id: &str, name: &str) -> Result<Group> {
    rename_in(&file(), id, name)
}
/// [`delete_in`] on the app's groups file.
pub fn delete(id: &str) -> Result<()> {
    delete_in(&file(), id)
}
/// [`assign_in`] on the app's groups file.
pub fn assign(id: &str, agent: &str) -> Result<Group> {
    assign_in(&file(), id, agent)
}
/// [`unassign_in`] on the app's groups file.
pub fn unassign(agent: &str) -> Result<()> {
    unassign_in(&file(), agent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("shipyard-groups-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("groups.json")
    }

    fn code(e: anyhow::Error) -> Option<&'static str> {
        e.downcast_ref::<crate::error::Coded>().map(|c| c.code)
    }

    #[test]
    fn create_rename_and_names_are_unique() {
        let f = tmp("create");
        assert!(list_in(&f).is_empty());
        let a = create_in(&f, " Design ").unwrap();
        assert_eq!((a.id.as_str(), a.name.as_str()), ("design", "Design"));
        assert_eq!(code(create_in(&f, "design").unwrap_err()), Some("CONFLICT"));
        assert_eq!(code(create_in(&f, "  ").unwrap_err()), Some("BAD_REQUEST"));
        let b = create_in(&f, "Design!").unwrap();
        assert_eq!(b.id, "design-2");
        let r = rename_in(&f, "design", "Visual").unwrap();
        assert_eq!(r.name, "Visual");
        assert_eq!(rename_in(&f, "design", "Visual").unwrap().id, "design");
        assert_eq!(
            code(rename_in(&f, "design-2", "visual").unwrap_err()),
            Some("CONFLICT")
        );
        assert_eq!(
            code(rename_in(&f, "nope", "x").unwrap_err()),
            Some("NOT_FOUND")
        );
        assert_eq!(list_in(&f).len(), 2);
    }

    #[test]
    fn an_agent_is_in_one_group_and_delete_ungroups() {
        let f = tmp("assign");
        create_in(&f, "A").unwrap();
        create_in(&f, "B").unwrap();
        assign_in(&f, "a", "dev").unwrap();
        assign_in(&f, "a", "dev").unwrap();
        let b = assign_in(&f, "b", "dev").unwrap();
        assert_eq!(b.agents, vec!["dev"]);
        let groups = list_in(&f);
        assert!(groups[0].agents.is_empty());
        assert_eq!(
            code(assign_in(&f, "zzz", "dev").unwrap_err()),
            Some("NOT_FOUND")
        );
        unassign_in(&f, "dev").unwrap();
        assert!(list_in(&f).iter().all(|g| g.agents.is_empty()));
        assign_in(&f, "a", "dev").unwrap();
        delete_in(&f, "a").unwrap();
        assert_eq!(list_in(&f).len(), 1);
        assert_eq!(code(delete_in(&f, "a").unwrap_err()), Some("NOT_FOUND"));
        // re-creating the group does not bring the agent back
        let a = create_in(&f, "A").unwrap();
        assert!(a.agents.is_empty());
    }
}
