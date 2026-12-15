use super::{
    Editor,
    node::{self, Project},
};
use crate::version_files::Result;
use serde::Deserialize;
use std::collections::BTreeMap;
use yaml_serde::{Deserializer, Mapping, Value};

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

fn documents(source: &str) -> impl Iterator<Item = Result<Value>> {
    Deserializer::from_str(source).map(|doc| Value::deserialize(doc).map_err(|e| e.to_string()))
}

fn read_document<'a, T: Deserialize<'a>>(source: &'a str, index: usize) -> Result<T> {
    let doc = Deserializer::from_str(source)
        .nth(index)
        .ok_or("Missing pnpm workspace document.")?;
    T::deserialize(doc).map_err(|e| e.to_string())
}

fn is_package_manager(importers: &Mapping) -> bool {
    importers.values().all(|importer| {
        importer.as_mapping().is_some_and(|fields| {
            fields.keys().all(|key| {
                matches!(
                    key.as_str(),
                    Some("configDependencies" | "packageManagerDependencies")
                )
            })
        })
    }) && importers.values().any(|importer| {
        importer
            .as_mapping()
            .is_some_and(|fields| !fields.is_empty())
    })
}

fn workspace_document(documents: &[Value]) -> Result<usize> {
    let mut candidates = documents.iter().enumerate().filter_map(|(index, doc)| {
        let importers = doc.get("importers")?.as_mapping()?;
        (!is_package_manager(importers)).then_some(index)
    });
    match (candidates.next(), candidates.next()) {
        (Some(index), None) => Ok(index),
        (None, _) => Err("Missing pnpm workspace document.".into()),
        _ => Err("Multiple pnpm workspace documents.".into()),
    }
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
    let mut expected = Vec::new();
    let parsed = documents(source).try_for_each(|document| {
        expected.push(document?);
        Ok::<(), String>(())
    });
    let workspace = if parsed.is_ok() && expected.len() == 1 {
        Ok(0)
    } else {
        workspace_document(&expected)
    };
    // Keep an available workspace version even if a later document failed to parse.
    let selected = workspace.and_then(|index| {
        *format = read_document::<Header>(source, index)?.version;
        Ok(index)
    });
    if expected.is_empty()
        && let Ok(header) = yaml_serde::from_str::<Header>(source)
    {
        *format = header.version;
    }
    parsed?;
    let workspace = selected?;
    if format != "9.0" {
        return Err("Expected pnpm lockfile v9.".into());
    }
    let lock: Lock = read_document(source, workspace)?;
    let expected_workspace = &mut expected[workspace];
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
            expected_workspace["importers"][path][locked_group][key]["specifier"] =
                Value::String(new.into());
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
                    expected_workspace["packages"][id]["version"] = Value::String(new.into());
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
        let actual = documents(text).collect::<Result<Vec<_>>>()?;
        if actual != expected {
            return Err("Editing a shared YAML scalar would change other lockfile data.".into());
        }
    }
    Ok(result)
}
