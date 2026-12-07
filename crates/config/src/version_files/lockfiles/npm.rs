use super::{
    Editor,
    node::{self, Project},
};
use crate::version_files::{Result, npm::dependencies};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Object<'a>(
    #[serde(borrow, deserialize_with = "dependencies")] BTreeMap<String, &'a RawValue>,
);

pub(super) fn object(text: &str) -> Result<BTreeMap<String, &RawValue>> {
    serde_json::from_str::<Object>(text)
        .map(|v| v.0)
        .map_err(|e| e.to_string())
}

pub(super) fn property<'a>(
    values: &BTreeMap<String, &'a RawValue>,
    key: &str,
) -> Result<&'a RawValue> {
    values
        .get(key)
        .copied()
        .ok_or_else(|| format!("Missing {key}."))
}

pub(super) fn replace(edit: &mut Editor, token: &RawValue, old: &str, new: &str) -> Result<()> {
    let json = token.get();
    let value: String = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if old != value {
        return Err(format!("Expected {old}, found {value}."));
    }
    if new != old {
        let start = json.as_ptr() as usize - edit.source.as_ptr() as usize;
        edit.replacements.push((
            start..start + json.len(),
            serde_json::to_string(new).unwrap(),
        ));
    }
    Ok(())
}

pub(super) fn update(edit: &mut Editor, format: &mut String, projects: &[Project]) -> Result<()> {
    let root = object(edit.source)?;
    *format = property(&root, "lockfileVersion")?.get().to_owned();
    if format != "3" {
        return Err("Expected package-lock v3.".into());
    }
    let packages = object(property(&root, "packages")?.get())?;
    for project in projects {
        let package = object(property(&packages, &project.directory)?.get())?;
        if let Some(name) = package.get("name")
            && serde_json::from_str::<String>(name.get()).map_err(|e| e.to_string())?
                != project.before["name"].as_str().unwrap_or("")
        {
            return Err(format!(
                "Unexpected name in workspace entry '{}'.",
                project.directory
            ));
        }
        if let (Some(old), Some(new)) = (
            project.before["version"].as_str(),
            project.after["version"].as_str(),
        ) {
            replace(edit, property(&package, "version")?, old, new)?;
            if project.directory.is_empty() {
                replace(edit, property(&root, "version")?, old, new)?;
            }
        }
        for (group, key, old, new) in project.requirements() {
            let deps = object(property(&package, group)?.get())?;
            let target = node::target(projects, key, old)?;
            // npm resolves from the consumer upwards; a nested registry copy
            // can shadow the workspace link at the root.
            for parent in std::path::Path::new(&project.directory).ancestors() {
                let key_path = parent
                    .join("node_modules")
                    .join(key)
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/");
                if let Some(raw) = packages.get(&key_path) {
                    let link = object(raw.get())?;
                    let resolved: String = serde_json::from_str(property(&link, "resolved")?.get())
                        .map_err(|e| e.to_string())?;
                    if link.get("link").map(|v| v.get()) != Some("true")
                        || !node::points_to("", &resolved, target)
                    {
                        return Err(format!(
                            "{key_path} does not resolve to the planned workspace package."
                        ));
                    }
                    break;
                }
            }
            replace(edit, property(&deps, key)?, old, new)?;
        }
    }
    Ok(())
}
