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

    /// Include fileless commits in the histories of roots present at that commit.
    pub fn with_empty_commits(mut self, include: bool) -> Self {
        self.ownership.include_empty_commits = include;
        self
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
    include_empty_commits: bool,
    empty_commits: BTreeSet<String>,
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
            include_empty_commits: false,
            empty_commits: BTreeSet::new(),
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
                if self.include_empty_commits
                    && paths.is_empty()
                    && empty_against_first_parent(directory, commit)?
                {
                    self.empty_commits.insert(commit.id.clone());
                    // Read directory names from the historical tree, including nested
                    // roots. The repository root itself always exists.
                    let dirs = output_bytes(git(
                        directory,
                        &["ls-tree", "--full-tree", "-drz", "--name-only", &commit.id],
                    )?)?;
                    owners.insert(PathBuf::new());
                    for name in dirs
                        .split(|&byte| byte == 0)
                        .filter(|name| !name.is_empty())
                    {
                        let path = git_path(name)?;
                        if self.roots.contains_key(&path) {
                            owners.insert(path);
                        }
                    }
                }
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
        // Preserve reverts of commits attributed by release footers, even when
        // the revert itself touches only another component’s files.
        let mut footer_commits = BTreeSet::new();
        state.commits.retain_mut(|commit| {
            use bumpthis_core::{
                RevertTarget,
                overrides::{release_component_matches, trailer},
            };
            let targeted = trailer(&commit.message, "Release-As").is_some()
                && trailer(&commit.message, "Release-Component")
                    .is_none_or(|name| Some(name) == component);
            let named = if self.include_empty_commits {
                component.and_then(|name| release_component_matches(&commit.message, name))
            } else {
                None
            };
            let reverts_footer = match &commit.revert {
                Some(RevertTarget::InRange(id)) => footer_commits.contains(id),
                Some(RevertTarget::Merge { id, introduced }) => {
                    footer_commits.contains(id)
                        || introduced.iter().any(|id| footer_commits.contains(id))
                }
                _ => false,
            };
            if targeted || named == Some(true) || reverts_footer {
                footer_commits.insert(commit.id.clone());
            }
            let path_owner = self.owners[&commit.id].contains(&root);
            let owned = if self.empty_commits.contains(&commit.id) {
                named.unwrap_or(path_owner)
            } else {
                path_owner || named == Some(true)
            };
            if commit.parents.len() >= 2 {
                commit.kind = CommitKind::Merge {
                    resolution_change: owned,
                };
                true
            } else {
                if !owned {
                    commit.kind = CommitKind::OverrideOnly;
                }
                owned || targeted || reverts_footer
            }
        });
        Ok(())
    }
}

// For ordinary commits changed_paths already compared the commit to its parent.
// A conflict-free merge may have brought in a branch full of file changes.
fn empty_against_first_parent(directory: &Path, commit: &Commit) -> Result<bool, Error> {
    if commit.parents.len() < 2 {
        return Ok(true);
    }
    let changes = output_bytes(git(
        directory,
        &[
            "diff-tree",
            "-r",
            "--no-commit-id",
            "--name-only",
            "-z",
            "--ignore-submodules=none",
            &commit.parents[0],
            &commit.id,
            "--",
        ],
    )?)?;
    Ok(changes.is_empty())
}
