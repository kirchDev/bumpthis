use super::Sources;
use crate::version_files::Result;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

pub(super) struct Project {
    pub directory: String,
    pub before: Value,
    pub after: Value,
}

impl Project {
    pub fn requirements(&self) -> impl Iterator<Item = (&str, &str, &str, &str)> {
        [
            "dependencies",
            "devDependencies",
            "optionalDependencies",
            "peerDependencies",
        ]
        .into_iter()
        .flat_map(move |group| {
            self.before[group]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(move |(key, value)| {
                    let old = value.as_str()?;
                    let new = self.after[group][key].as_str()?;
                    (old != new).then_some((group, key.as_str(), old, new))
                })
        })
    }
}

pub(super) fn projects(
    lock: &str,
    manifests: &[&str],
    sources: &Sources,
    edits: &Sources,
) -> Result<Vec<Project>> {
    let root = Path::new(lock).parent().unwrap();
    manifests
        .iter()
        .map(|&path| {
            let directory = Path::new(path)
                .parent()
                .unwrap()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let parse = |text: &str| serde_json::from_str(text).map_err(|e| format!("{path}: {e}"));
            Ok(Project {
                directory,
                before: parse(&sources[path])?,
                after: parse(edits.get(path).unwrap_or(&sources[path]))?,
            })
        })
        .collect()
}

pub(super) fn target<'a>(projects: &'a [Project], key: &str, spec: &str) -> Result<&'a str> {
    let name = spec
        .strip_prefix("workspace:")
        .or_else(|| spec.strip_prefix("npm:"))
        .and_then(|alias| alias.rsplit_once('@'))
        .filter(|(name, _)| !name.is_empty())
        .map_or(key, |(name, _)| name);
    projects
        .iter()
        .find(|p| p.before["name"].as_str() == Some(name))
        .map(|p| p.directory.as_str())
        .ok_or_else(|| format!("Cannot verify workspace resolution for {key}."))
}

pub(super) fn points_to(from: &str, relative: &str, target: &str) -> bool {
    let mut path = PathBuf::from(from);
    for part in Path::new(relative).components() {
        match part {
            Component::CurDir => (),
            Component::Normal(name) => path.push(name),
            Component::ParentDir if path.pop() => (),
            _ => return false,
        }
    }
    path == Path::new(target)
}
