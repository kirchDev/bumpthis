//! Changesets use YAML front matter followed by a Markdown release note.
use crate::Config;
use bumpthis_core::{Bump, Diagnostic, Location};
use bumpthis_git::{
    RootFile, changeset_paths, directory_history, directory_renames, read_root_files,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone)]
pub struct ChangeFile {
    pub path: String,
    pub components: BTreeMap<String, Bump>,
    pub text: String,
    first_added: String,
    readditions: Vec<Readdition>,
    pub updated: BTreeMap<String, String>,
}

#[derive(Clone)]
struct Readdition {
    removed: String,
    added: String,
}

pub fn invalid(path: &str, why: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::new(
        "changeset.invalid",
        format!("{path}: {why}"),
        "Use YAML front matter mapping component names to patch, minor or major, followed by release notes.",
    )
    .at(Location::File(path.into()))
}

impl ChangeFile {
    pub fn parse(path: &str, bytes: &[u8], config: &Config) -> Result<Self, Diagnostic> {
        let file = Self::decode(path, bytes)?;
        file.validate(config)?;
        Ok(file)
    }

    fn validate(&self, config: &Config) -> Result<(), Diagnostic> {
        for name in self.components.keys() {
            if !config.components.contains_key(name)
                && !(name == "." && config.components.is_empty())
            {
                return Err(invalid(&self.path, format!("unknown component '{name}'")));
            }
        }
        Ok(())
    }

    fn decode(path: &str, bytes: &[u8]) -> Result<Self, Diagnostic> {
        let source = str::from_utf8(bytes)
            .map_err(|e| invalid(path, e))?
            .replace("\r\n", "\n");
        let (header, text) = source
            .strip_prefix("---\n")
            .and_then(|s| s.split_once("\n---\n"))
            .ok_or_else(|| invalid(path, "missing front matter"))?;
        let components: BTreeMap<String, Bump> = yaml_serde::from_str::<yaml_serde::Value>(header)
            .and_then(yaml_serde::from_value)
            .map_err(|e| invalid(path, e))?;
        if components.is_empty() || text.trim().is_empty() {
            return Err(invalid(path, "missing component or release note"));
        }
        if components.values().any(|b| *b == Bump::None) {
            return Err(invalid(path, "expected patch, minor or major"));
        }
        Ok(Self {
            path: path.into(),
            components,
            text: text.trim().into(),
            first_added: String::new(),
            readditions: Vec::new(),
            updated: BTreeMap::new(),
        })
    }
}

#[derive(Default, Clone)]
pub struct ChangeHistory {
    pub files: Vec<ChangeFile>,
    /// Commits that changed a component's note, including withdrawals.
    pub inputs: BTreeMap<String, BTreeSet<String>>,
    /// Commits that removed a file containing the component.
    pub removals: BTreeMap<String, BTreeSet<String>>,
}

impl ChangeFile {
    pub fn pending(&self, name: &str, state: &bumpthis_git::ReleaseState) -> bool {
        self.updated
            .get(name)
            .is_none_or(|id| state.pull_requests.pending(id))
    }

    /// Reusing a path after this component released the deletion starts a new contribution.
    /// Pending withdrawals and candidate tags preserve the earlier attribution.
    pub fn origin(&self, state: &bumpthis_git::ReleaseState) -> &str {
        self.readditions
            .iter()
            .rev()
            .find(|event| !state.pull_requests.pending(&event.removed))
            .map_or(&self.first_added, |event| &event.added)
    }

    /// Keep a component's instruction revision across edits to other recipients.
    pub fn inherit(
        &mut self,
        parents: &[&ChangeFile],
        restored: Option<(&ChangeFile, &str)>,
        commit: &str,
    ) {
        if let Some(parent) = parents.first() {
            self.first_added.clone_from(&parent.first_added);
            self.readditions.clone_from(&parent.readditions);
        } else if let Some((prior, removed)) = restored {
            self.first_added.clone_from(&prior.first_added);
            self.readditions.clone_from(&prior.readditions);
            self.readditions.push(Readdition {
                removed: removed.to_owned(),
                added: commit.to_owned(),
            });
        } else {
            self.first_added = commit.to_owned();
        }
        for (name, bump) in &self.components {
            let previous = parents
                .iter()
                .find(|p| p.components.get(name) == Some(bump) && p.text == self.text);
            if let Some(id) = previous.and_then(|p| p.updated.get(name)) {
                self.updated.insert(name.clone(), id.clone());
            } else if !commit.is_empty() {
                self.updated.insert(name.clone(), commit.to_owned());
            }
        }
    }
}

#[derive(Default)]
struct Snapshot {
    active: BTreeMap<String, ChangeFile>,
    removed: BTreeMap<String, (ChangeFile, String)>,
}

fn read_tree(
    root: &Path,
    commit: &str,
    config: &Config,
    current: bool,
) -> Result<BTreeMap<String, ChangeFile>, Diagnostic> {
    let paths = changeset_paths(root, commit, &config.changeset_dir)?;
    let mut files = BTreeMap::new();
    for chunk in paths.chunks(128) {
        let names: Vec<_> = chunk.iter().map(String::as_str).collect();
        for (path, blob) in read_root_files(root, commit, &names)? {
            let file = match blob {
                RootFile::Regular(bytes) => ChangeFile::decode(&path, &bytes),
                RootFile::NonRegular => Err(invalid(&path, "expected a regular file")),
            };
            // Only the inspected tree must be valid. A later commit may fix a bad note.
            if current {
                let file = file?;
                file.validate(config)?;
                files.insert(path, file);
            } else if let Ok(file) = file {
                files.insert(path, file);
            }
        }
    }
    Ok(files)
}

pub fn read(root: &Path, revision: &str, config: &Config) -> Result<ChangeHistory, Diagnostic> {
    let graph = directory_history(root, revision, &config.changeset_dir)?;
    let mut history = ChangeHistory::default();
    let mut snapshots = BTreeMap::<String, Snapshot>::new();
    let last = graph.len().checked_sub(1);
    let mut consumers = BTreeMap::<String, usize>::new();
    for (_, parents) in &graph {
        for parent in parents {
            *consumers.entry(parent.clone()).or_default() += 1;
        }
    }
    for (index, (commit, parents)) in graph.into_iter().enumerate() {
        let current = Some(index) == last;
        let mut active = read_tree(root, &commit, config, current)?;
        let mut removed = BTreeMap::new();
        let mut previous = BTreeMap::<String, Vec<&ChangeFile>>::new();
        for parent in &parents {
            let snapshot = &snapshots[parent];
            removed.extend(snapshot.removed.clone());
            let renames = if snapshot.active.keys().any(|p| !active.contains_key(p))
                && active.keys().any(|p| !snapshot.active.contains_key(p))
            {
                directory_renames(root, parent, &commit, &config.changeset_dir)?
            } else {
                BTreeMap::new()
            };
            for path in active.keys() {
                let old = renames.get(path).unwrap_or(path);
                if let Some(file) = snapshot.active.get(old) {
                    previous.entry(path.clone()).or_default().push(file);
                }
            }
            for (path, file) in &snapshot.active {
                if active.contains_key(path) || renames.values().any(|old| old == path) {
                    continue;
                }
                removed.insert(path.clone(), (file.clone(), commit.clone()));
                for name in file.components.keys() {
                    history
                        .removals
                        .entry(name.clone())
                        .or_default()
                        .insert(commit.clone());
                    history
                        .inputs
                        .entry(name.clone())
                        .or_default()
                        .insert(commit.clone());
                }
            }
        }
        for (path, file) in &mut active {
            let prior = previous.get(path).map_or(&[][..], Vec::as_slice);
            let restored = removed.remove(path);
            file.inherit(
                prior,
                restored
                    .as_ref()
                    .filter(|(old, _)| old.components == file.components && old.text == file.text)
                    .map(|(old, removed)| (old, removed.as_str())),
                &commit,
            );
            for name in prior
                .iter()
                .flat_map(|f| f.components.keys())
                .filter(|n| !file.components.contains_key(*n))
                .chain(
                    file.updated
                        .iter()
                        .filter(|(_, id)| *id == &commit)
                        .map(|(n, _)| n),
                )
            {
                history
                    .inputs
                    .entry(name.clone())
                    .or_default()
                    .insert(commit.clone());
            }
        }
        for parent in parents {
            let left = consumers.get_mut(&parent).expect("parent consumer");
            *left -= 1;
            if *left == 0 {
                snapshots.remove(&parent);
            }
        }
        if current {
            history.files = active.into_values().collect();
        } else {
            snapshots.insert(commit, Snapshot { active, removed });
        }
    }
    Ok(history)
}
