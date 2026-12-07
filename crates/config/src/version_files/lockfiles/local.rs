//! Match a lockfile's local path against a manifest in the release snapshot.
use super::Sources;
use crate::version_files::{Result, graph::relative_manifest, python::normalized};
use std::collections::BTreeMap;

pub(super) struct Release {
    pub name: String,
    pub old: String,
    pub new: String,
}

pub(super) type Releases = BTreeMap<String, Release>;

pub(super) fn releases(sources: &Sources, edits: &Sources) -> Result<Releases> {
    let mut found = Releases::new();
    for (path, after) in edits {
        let Some(before) = sources.get(path) else {
            continue;
        };
        let identity = |text: &str| -> Result<Option<(String, String)>> {
            match path.rsplit('/').next() {
                Some("composer.json") => {
                    let doc: serde_json::Value =
                        serde_json::from_str(text).map_err(|e| e.to_string())?;
                    Ok(doc["name"]
                        .as_str()
                        .zip(doc["version"].as_str())
                        .map(|(n, v)| (n.into(), v.into())))
                }
                Some("pyproject.toml") => {
                    let doc: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
                    let Some(project) = doc
                        .get("project")
                        .or_else(|| doc.get("tool")?.get("poetry"))
                    else {
                        return Ok(None);
                    };
                    Ok(project
                        .get("name")
                        .and_then(|v| v.as_str())
                        .zip(project.get("version").and_then(|v| v.as_str()))
                        .map(|(n, v)| (normalized(n), v.into())))
                }
                _ => Ok(None),
            }
        };
        if let (Some((name, old)), Some((_, new))) = (identity(before)?, identity(after)?)
            && old != new
        {
            found.insert(path.clone(), Release { name, old, new });
        }
    }
    Ok(found)
}

pub(super) fn resolve<'a>(
    releases: &'a Releases,
    lock: &str,
    dir: &str,
    filename: &str,
) -> Option<&'a Release> {
    releases.get(&relative_manifest(lock, dir, filename)?)
}

// An independent consumer can lock a sibling package outside its workspace.
pub(super) fn consumer_locks(
    root: &std::path::Path,
    head: &str,
    releases: &Releases,
    files: &mut BTreeMap<String, bumpthis_git::RootFile>,
    groups: &mut BTreeMap<String, std::collections::BTreeSet<String>>,
) -> std::result::Result<(), bumpthis_core::Diagnostic> {
    let mut patterns = Vec::new();
    if releases.keys().any(|p| p.ends_with("pyproject.toml")) {
        patterns.extend([":(glob)**/poetry.lock".into(), ":(glob)**/uv.lock".into()]);
    }
    if releases.keys().any(|p| p.ends_with("composer.json")) {
        patterns.push(":(glob)**/composer.lock".into());
    }
    if patterns.is_empty() {
        return Ok(());
    }
    let paths = bumpthis_git::workspace_paths(root, Some(head), &patterns)?;
    for batch in paths.chunks(128) {
        let names: Vec<_> = batch.iter().map(String::as_str).collect();
        for (path, file) in bumpthis_git::read_root_files(root, head, &names)? {
            let bumpthis_git::RootFile::Regular(bytes) = &file else {
                continue;
            };
            let Ok(text) = std::str::from_utf8(bytes) else {
                continue;
            };
            let (filename, dirs) = if path.ends_with("composer.lock") {
                ("composer.json", super::composer::directories(text))
            } else {
                ("pyproject.toml", super::python::directories(text))
            };
            for dir in dirs {
                if let Some(target) = relative_manifest(&path, &dir, filename)
                    && releases.contains_key(&target)
                {
                    groups.entry(path.clone()).or_default().insert(target);
                }
            }
            if groups.contains_key(&path) {
                files.insert(path, file);
            }
        }
    }
    Ok(())
}
