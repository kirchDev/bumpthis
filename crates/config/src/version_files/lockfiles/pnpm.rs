use super::{
    Editor,
    node::{self, Project},
};
use crate::version_files::Result;
use serde::Deserialize;
use std::collections::BTreeMap;
use yaml_serde::Value;

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "lockfileVersion")]
    version: String,
}

#[derive(Deserialize)]
struct Lock<'a> {
    #[serde(borrow)]
    importers: BTreeMap<String, Importer<'a>>,
    #[serde(default, borrow)]
    packages: BTreeMap<String, Package<'a>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Importer<'a> {
    #[serde(borrow)]
    dependencies: Entries<'a>,
    #[serde(borrow)]
    dev_dependencies: Entries<'a>,
    #[serde(borrow)]
    optional_dependencies: Entries<'a>,
}

type Entries<'a> = BTreeMap<String, Dependency<'a>>;

#[derive(Deserialize)]
struct Dependency<'a> {
    specifier: &'a str,
    version: String,
}

#[derive(Deserialize)]
struct Package<'a> {
    version: Option<&'a str>,
    resolution: Resolution,
}

#[derive(Deserialize)]
struct Resolution {
    directory: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

fn replace(edit: &mut Editor, token: &str, old: &str, new: &str) -> Result<()> {
    if token != old {
        return Err(format!("Expected {old}, found {token}."));
    }
    if new != old {
        // yaml_serde borrows the scalar contents, excluding any quotes.
        let start = token.as_ptr() as usize - edit.source.as_ptr() as usize;
        edit.replacements
            .push((start..start + token.len(), new.to_owned()));
    }
    Ok(())
}

pub(super) fn update(
    source: &str,
    format: &mut String,
    projects: &[Project],
    importer_count: usize,
) -> Result<Option<String>> {
    let mut edit = Editor {
        source,
        replacements: vec![],
    };
    *format = yaml_serde::from_str::<Header>(edit.source)
        .map_err(|e| e.to_string())?
        .version;
    if format != "9.0" {
        return Err("Expected pnpm lockfile v9.".into());
    }
    let lock: Lock = yaml_serde::from_str(edit.source).map_err(|e| e.to_string())?;
    let mut expected: Value = yaml_serde::from_str(source).map_err(|e| e.to_string())?;
    for project in &projects[..importer_count] {
        let path = if project.directory.is_empty() {
            "."
        } else {
            &project.directory
        };
        let importer = lock
            .importers
            .get(path)
            .ok_or_else(|| format!("Missing importer {path}."))?;
        for (group, key, old, new) in project.requirements() {
            let (locked_group, entry) = match group {
                "devDependencies" => (group, importer.dev_dependencies.get(key)),
                "optionalDependencies" => (group, importer.optional_dependencies.get(key)),
                "peerDependencies"
                    if ["dependencies", "devDependencies", "optionalDependencies"]
                        .iter()
                        .any(|g| project.before[g].get(key).is_some()) =>
                {
                    continue;
                }
                "peerDependencies" if importer.dev_dependencies.contains_key(key) => {
                    ("devDependencies", importer.dev_dependencies.get(key))
                }
                _ => ("dependencies", importer.dependencies.get(key)),
            };
            let Some(entry) = entry else {
                if group == "peerDependencies" {
                    continue;
                }
                return Err(format!("Missing {path}/{group}/{key}."));
            };
            let target = node::target(projects, key, old)?;
            let valid = if let Some(link) = entry.version.strip_prefix("link:") {
                node::points_to(&project.directory, link, target)
            } else if let Some(file) = entry.version.strip_prefix("file:") {
                let directory = file.split('(').next().unwrap();
                node::points_to("", directory, target)
                    && lock.packages.values().any(|pkg| {
                        pkg.resolution.kind.as_deref() == Some("directory")
                            && pkg
                                .resolution
                                .directory
                                .as_deref()
                                .is_some_and(|d| node::points_to("", d, target))
                    })
            } else {
                false
            };
            if !valid {
                return Err(format!(
                    "{path}/{key} does not resolve to the planned workspace package."
                ));
            }
            replace(&mut edit, entry.specifier, old, new)?;
            expected["importers"][path][locked_group][key]["specifier"] = Value::String(new.into());
        }
        if let (Some(old), Some(new)) = (
            project.before["version"].as_str(),
            project.after["version"].as_str(),
        ) {
            for (id, pkg) in lock.packages.iter().filter(|(_, p)| {
                p.resolution.kind.as_deref() == Some("directory")
                    && p.resolution
                        .directory
                        .as_deref()
                        .is_some_and(|dir| node::points_to("", dir, &project.directory))
            }) {
                replace(
                    &mut edit,
                    pkg.version.ok_or("Missing directory package version.")?,
                    old,
                    new,
                )?;
                if old != new {
                    expected["packages"][id]["version"] = Value::String(new.into());
                }
            }
        }
    }
    edit.replacements.sort_by_key(|(span, _)| span.start);
    edit.replacements.dedup();
    if edit
        .replacements
        .windows(2)
        .any(|p| p[0].0.end > p[1].0.start)
    {
        return Err("Conflicting edits to a shared YAML scalar.".into());
    }
    let result = edit.finish();
    if let Some(text) = &result {
        let actual: Value = yaml_serde::from_str(text).map_err(|e| e.to_string())?;
        if actual != expected {
            return Err("Editing a shared YAML scalar would change other lockfile data.".into());
        }
    }
    Ok(result)
}
