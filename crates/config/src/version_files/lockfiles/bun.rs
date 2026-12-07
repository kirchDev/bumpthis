use super::{
    Editor,
    node::{self, Project},
};
use crate::version_files::Result;
use jsonc_parser::ast::{StringLit, Value};

fn replace(edit: &mut Editor, token: &StringLit, old: &str, new: &str) -> Result<()> {
    if token.value != old {
        return Err(format!("Expected {old}, found {}.", token.value));
    }
    edit.replace(token.range.start..token.range.end, old, 0..old.len(), new)
}

pub(super) fn update(edit: &mut Editor, format: &mut String, projects: &[Project]) -> Result<()> {
    let tree = jsonc_parser::parse_to_ast(edit.source, &Default::default(), &Default::default())
        .map_err(|e| e.to_string())?;
    let root = tree
        .value
        .as_ref()
        .and_then(Value::as_object)
        .ok_or("Expected a Bun lockfile object.")?;
    *format = root
        .get_number("lockfileVersion")
        .ok_or("Missing Bun lockfileVersion.")?
        .value
        .into();
    if !matches!(format.as_str(), "0" | "1" | "2") {
        return Err("Unsupported Bun lockfile.".into());
    }
    let workspaces = root
        .get_object("workspaces")
        .ok_or("Missing Bun workspaces.")?;
    let packages = root.get_object("packages").ok_or("Missing Bun packages.")?;
    for p in projects {
        let ws = workspaces
            .get_object(&p.directory)
            .ok_or_else(|| format!("Missing workspace {}.", p.directory))?;
        if let Some(name) = ws.get_string("name")
            && p.before["name"].as_str() != Some(name.value.as_ref())
        {
            return Err(format!("Unexpected Bun workspace at {}.", p.directory));
        }
        if let Some(token) = ws.get_string("version")
            && let (Some(old), Some(new)) =
                (p.before["version"].as_str(), p.after["version"].as_str())
        {
            replace(edit, token, old, new)?;
        }
        for (group, key, old, new) in p.requirements() {
            let dir = node::target(projects, key, old)?;
            let name = workspaces
                .get_object(dir)
                .and_then(|ws| ws.get_string("name"))
                .ok_or("Missing workspace name.")?;
            let locator = format!("{}@workspace:{dir}", name.value);
            let owner = p.before["name"].as_str().unwrap_or("");
            let nested = format!("{owner}/{key}");
            let entry = packages
                .get(&nested)
                .or_else(|| packages.get(key))
                .and_then(|p| p.value.as_array())
                .and_then(|a| a.elements.first())
                .and_then(Value::as_string_lit);
            if !entry.is_some_and(|s| s.value == locator) {
                return Err(format!("Unverified workspace resolution for {key}."));
            }
            let token = ws
                .get_object(group)
                .and_then(|deps| deps.get_string(key))
                .ok_or_else(|| format!("Missing Bun requirement {group}/{key}."))?;
            replace(edit, token, old, new)?;
        }
    }
    Ok(())
}
