//! Attribute changed Git paths against the complete set of component roots.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Component, Path, PathBuf},
};

use crate::{
    Commit, CommitKind, Error, ReleaseState, TagFormat, VersionLine, git, merges::MergeReader,
    output_bytes, read_range,
};

fn normalized(root: &Path) -> PathBuf {
    root.components()
        .filter(|part| *part != Component::CurDir)
        .collect()
}

pub(super) fn git_path(bytes: &[u8]) -> Result<PathBuf, Error> {
    #[cfg(unix)]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    str::from_utf8(bytes).map(PathBuf::from).map_err(|_| {
        Error::new(
            "git.invalid_output",
            "Git returned a non-UTF-8 path.",
            "Check the repository paths for invalid UTF-8.",
        )
    })
}

fn changed_paths(directory: &Path, commit: &Commit) -> Result<Vec<PathBuf>, Error> {
    // A rename is a deletion and an addition for ownership purposes.
    let bytes = output_bytes(git(
        directory,
        &[
            "diff-tree",
            "--root",
            "-r",
            "--no-commit-id",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-relative",
            "--ignore-submodules=none",
            &commit.id,
            "--",
        ],
    )?)?;
    bytes
        .split(|&b| b == 0)
        .filter(|p| !p.is_empty())
        .map(git_path)
        .collect()
}

/// A single snapshot of reachable commits and tag refs for all component predictions.
pub struct ComponentHistory<'a> {
    directory: &'a Path,
    history: crate::History,
    tags: Vec<u8>,
    ownership: Ownership,
}

impl<'a> ComponentHistory<'a> {
    pub fn new<'p>(
        directory: &'a Path,
        roots: impl IntoIterator<Item = &'p Path>,
    ) -> Result<Self, Error> {
        Ok(Self {
            directory,
            history: crate::history(directory)?,
            tags: crate::tag_refs(directory)?,
            ownership: Ownership::new(roots),
        })
    }

    /// Configured roots owning at least one proposed repository-relative path.
    pub fn affected_roots(&self, paths: &[PathBuf]) -> BTreeSet<PathBuf> {
        paths
            .iter()
            .filter_map(|path| Ownership::owner(&self.ownership.roots, &normalized(path)).cloned())
            .collect()
    }

    /// Paths outside all configured roots in the release ranges read so far.
    pub fn unassigned(&self) -> &BTreeSet<PathBuf> {
        &self.ownership.unassigned
    }

    pub fn read(&mut self, format: &TagFormat, root: &Path) -> Result<ReleaseState, Error> {
        self.read_in_line(format, root, None)
    }

    pub fn read_in_line(
        &mut self,
        format: &TagFormat,
        root: &Path,
        line: Option<&VersionLine>,
    ) -> Result<ReleaseState, Error> {
        let mut state = read_range(self.directory, format, line, &self.history, &self.tags)?;
        self.ownership.retain(
            &mut state,
            self.directory,
            root,
            format.component.as_deref(),
        )?;
        Ok(state)
    }
}

/// Cache ownership across the overlapping release ranges in a single prediction.
pub(super) struct Ownership {
    roots: BTreeMap<PathBuf, PathBuf>,
    merges: MergeReader,
    owners: HashMap<String, BTreeSet<PathBuf>>,
    unassigned: BTreeSet<PathBuf>,
}

impl Ownership {
    pub(super) fn new<'a>(roots: impl IntoIterator<Item = &'a Path>) -> Self {
        Self {
            merges: MergeReader::default(),
            roots: roots
                .into_iter()
                .map(|root| (normalized(root), root.to_owned()))
                .collect(),
            owners: HashMap::new(),
            unassigned: BTreeSet::new(),
        }
    }

    fn owner<'r>(roots: &'r BTreeMap<PathBuf, PathBuf>, path: &Path) -> Option<&'r PathBuf> {
        path.ancestors().find_map(|ancestor| roots.get(ancestor))
    }

    pub(super) fn retain(
        &mut self,
        state: &mut ReleaseState,
        directory: &Path,
        root: &Path,
        component: Option<&str>,
    ) -> Result<(), Error> {
        let root = normalized(root);
        for commit in &state.commits {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                self.owners.entry(commit.id.clone())
            {
                let mut owners = BTreeSet::new();
                let paths = if commit.parents.len() >= 2 {
                    self.merges.paths(directory, commit)?
                } else {
                    changed_paths(directory, commit)?
                };
                for path in paths {
                    if let Some(owner) = Self::owner(&self.roots, &path) {
                        owners.insert(normalized(owner));
                    } else {
                        self.unassigned.insert(path);
                    }
                }
                entry.insert(owners);
            }
        }
        // A release footer can select a component without touching a file.
        // Keep its revert chain too, even for empty administrative commits.
        let mut overrides = BTreeSet::new();
        state.commits.retain_mut(|commit| {
            use bumpthis_core::{RevertTarget, overrides::trailer};
            let targeted = trailer(&commit.message, "Release-As").is_some()
                && trailer(&commit.message, "Release-Component")
                    .is_none_or(|name| Some(name) == component);
            let reverts_override = match &commit.revert {
                Some(RevertTarget::InRange(id) | RevertTarget::Merge { id, .. }) => {
                    overrides.contains(id)
                }
                _ => false,
            };
            if targeted || reverts_override {
                overrides.insert(commit.id.clone());
            }
            let owned = self.owners[&commit.id].contains(&root);
            if commit.parents.len() >= 2 {
                commit.kind = CommitKind::Merge {
                    resolution_change: owned,
                };
                true
            } else {
                owned || targeted || reverts_override
            }
        });
        Ok(())
    }
}
