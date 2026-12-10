//! Attribute changed Git paths against the complete set of component roots.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Component, Path, PathBuf},
};

use bumpthis_core::VersionScheme;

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

// Compare a merge against its first parent for the effective changes delivered by
// that merge. Ordinary bump scoring separately uses the merge resolution.
fn changed_paths(directory: &Path, commit: &Commit) -> Result<Vec<PathBuf>, Error> {
    let mut args = vec![
        "diff-tree",
        "--root",
        "-r",
        "--no-commit-id",
        "--name-only",
        "-z",
        "--no-renames",
        "--no-relative",
        "--ignore-submodules=none",
    ];
    if let Some(parent) = commit.parents.first() {
        args.push(parent);
    }
    args.extend([commit.id.as_str(), "--"]);
    let bytes = output_bytes(git(directory, &args)?)?;
    bytes
        .split(|&b| b == 0)
        .filter(|p| !p.is_empty())
        .map(git_path)
        .collect()
}

/// A proposed commit's independent contributions to ordinary scoring and forced versioning.
#[derive(Clone, Copy)]
pub struct ProposedChange<'a> {
    pub kind: CommitKind,
    pub release_as: Option<&'a str>,
}

impl<'a> ProposedChange<'a> {
    pub fn for_component(
        message: &'a str,
        component: &str,
        owns_path: bool,
        ordinary: bool,
    ) -> Option<Self> {
        let release_as = bumpthis_core::overrides::release_as_for(message, component, owns_path);
        if !ordinary && release_as.is_none() && crate::corrections::target(message).is_none() {
            return None;
        }
        let kind = if ordinary {
            CommitKind::Ordinary
        } else {
            CommitKind::OverrideOnly
        };
        Some(Self { kind, release_as })
    }
}

/// A root-only repository keeps every ordinary commit, including fileless ones,
/// but a version footer still needs a changed path or an explicit root recipient.
pub(super) fn attribute_root_footers(
    directory: &Path,
    state: &mut ReleaseState,
    name: &str,
) -> Result<(), Error> {
    for commit in &mut state.commits {
        if bumpthis_core::overrides::trailer(&commit.message, "Release-As").is_some() {
            let owns_path = !changed_paths(directory, commit)?.is_empty();
            commit.release_as =
                bumpthis_core::overrides::release_as_for(&commit.message, name, owns_path)
                    .map(str::to_owned);
        }
        if commit.release_as.is_some()
            || crate::corrections::target(&commit.message).is_some()
            || crate::revert::targets_footer(commit.revert.as_ref(), &state.footer_commits)
        {
            state.footer_commits.insert(commit.id.clone());
        }
    }
    Ok(())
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

    /// Select each component's contribution from the proposed squash message and paths.
    pub fn proposed_changes<'m, 'n, 'p>(
        &self,
        message: &'m str,
        paths: &[PathBuf],
        components: impl IntoIterator<Item = (&'n str, &'p Path)>,
    ) -> Result<BTreeMap<&'n str, ProposedChange<'m>>, Error> {
        let empty = paths.is_empty() && self.ownership.include_empty_commits;
        let owners = if empty {
            Ownership::roots_at(
                &self.ownership.roots,
                self.directory,
                self.history.target.as_ref().map(|head| head.id.as_str()),
            )?
        } else {
            self.affected_roots(paths)
                .iter()
                .map(|root| normalized(root))
                .collect()
        };
        let mut changes = BTreeMap::new();
        for (name, root) in components {
            let path_owner = owners.contains(&normalized(root));
            let owned = owns_change(
                self.ownership.explicit_owner(message, Some(name)),
                path_owner,
                empty,
            );
            if let Some(change) =
                ProposedChange::for_component(message, name, !paths.is_empty() && path_owner, owned)
            {
                changes.insert(name, change);
            }
        }
        Ok(changes)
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
        self.read_with_proposal(format, Some(root), line, None)
    }

    /// Resolve the complete range with the optional child of HEAD before applying
    /// path ownership. The caller has already attributed the child's proposed paths.
    pub fn read_with_proposal(
        &mut self,
        format: &TagFormat,
        root: Option<&Path>,
        line: Option<&VersionLine>,
        proposal: Option<(&str, ProposedChange<'_>)>,
    ) -> Result<ReleaseState, Error> {
        self.read_with_scheme(format, root, line, proposal, VersionScheme::SemVer)
    }

    pub fn read_with_scheme(
        &mut self,
        format: &TagFormat,
        root: Option<&Path>,
        line: Option<&VersionLine>,
        proposal: Option<(&str, ProposedChange<'_>)>,
        scheme: VersionScheme,
    ) -> Result<ReleaseState, Error> {
        let mut state = read_range(
            self.directory,
            format,
            line,
            &self.history,
            &self.tags,
            proposal,
            scheme.implementation(),
        )?;
        let child = proposal.and_then(|_| state.commits.pop());
        if let Some(root) = root {
            self.ownership.retain(
                &mut state,
                self.directory,
                root,
                format.component.as_deref(),
            )?;
        } else {
            crate::merges::classify(self.directory, &mut state.commits)?;
            attribute_root_footers(
                self.directory,
                &mut state,
                format.component.as_deref().unwrap_or("."),
            )?;
        }
        state.commits.extend(child);
        state.corrections.apply(
            &mut state.commits,
            format.component.as_deref().unwrap_or("."),
        );
        Ok(state)
    }
}

/// Cache ownership across the overlapping release ranges in a single prediction.
pub(super) struct Ownership {
    roots: BTreeMap<PathBuf, PathBuf>,
    merges: MergeReader,
    owners: HashMap<String, BTreeSet<PathBuf>>,
    merge_footer_owners: HashMap<String, BTreeSet<PathBuf>>,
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
            merge_footer_owners: HashMap::new(),
            include_empty_commits: false,
            empty_commits: BTreeSet::new(),
            unassigned: BTreeSet::new(),
        }
    }

    fn owner<'r>(roots: &'r BTreeMap<PathBuf, PathBuf>, path: &Path) -> Option<&'r PathBuf> {
        path.ancestors().find_map(|ancestor| roots.get(ancestor))
    }

    fn roots_at(
        roots: &BTreeMap<PathBuf, PathBuf>,
        directory: &Path,
        revision: Option<&str>,
    ) -> Result<BTreeSet<PathBuf>, Error> {
        // The repository root exists even before its first commit.
        let mut owners = BTreeSet::from([PathBuf::new()]);
        if let Some(revision) = revision {
            let dirs = output_bytes(git(
                directory,
                &["ls-tree", "--full-tree", "-drz", "--name-only", revision],
            )?)?;
            for name in dirs
                .split(|&byte| byte == 0)
                .filter(|name| !name.is_empty())
            {
                let path = git_path(name)?;
                if roots.contains_key(&path) {
                    owners.insert(path);
                }
            }
        }
        Ok(owners)
    }

    fn explicit_owner(&self, message: &str, component: Option<&str>) -> Option<bool> {
        if self.include_empty_commits {
            component
                .and_then(|name| bumpthis_core::overrides::release_component_matches(message, name))
        } else {
            None
        }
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
                if commit.parents.len() >= 2
                    && bumpthis_core::overrides::trailer(&commit.message, "Release-As").is_some()
                {
                    let delivered = changed_paths(directory, commit)?;
                    self.merge_footer_owners.insert(
                        commit.id.clone(),
                        delivered
                            .iter()
                            .filter_map(|path| {
                                Self::owner(&self.roots, path).map(|p| normalized(p))
                            })
                            .collect(),
                    );
                }
                if self.include_empty_commits
                    && paths.is_empty()
                    && empty_against_first_parent(directory, commit)?
                {
                    self.empty_commits.insert(commit.id.clone());
                    owners = Self::roots_at(&self.roots, directory, Some(&commit.id))?;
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
        let footer_commits = &mut state.footer_commits;
        footer_commits.clear();
        state.commits.retain_mut(|commit| {
            let path_owner = self.owners[&commit.id].contains(&root);
            let owns_version_path = self.merge_footer_owners.get(&commit.id).map_or_else(
                || path_owner && !self.empty_commits.contains(&commit.id),
                |owners| owners.contains(&root),
            );
            commit.release_as = bumpthis_core::overrides::release_as_for(
                &commit.message,
                component.unwrap_or("."),
                owns_version_path,
            )
            .map(str::to_owned);
            let targeted = commit.release_as.is_some();
            let named = self.explicit_owner(&commit.message, component);
            let reverts_footer =
                crate::revert::targets_footer(commit.revert.as_ref(), footer_commits);
            let correction = crate::corrections::target(&commit.message).is_some();
            let corrected_owner = state
                .corrections
                .named(&commit.id, component.unwrap_or("."))
                == Some(true);
            if correction || corrected_owner || targeted || named == Some(true) || reverts_footer {
                footer_commits.insert(commit.id.clone());
            }
            let owned = owns_change(named, path_owner, self.empty_commits.contains(&commit.id));
            if commit.parents.len() >= 2 {
                commit.kind = CommitKind::Merge {
                    resolution_change: owned,
                };
                true
            } else {
                if !owned {
                    commit.kind = CommitKind::OverrideOnly;
                }
                owned || targeted || reverts_footer || correction || corrected_owner
            }
        });
        Ok(())
    }
}

fn owns_change(named: Option<bool>, path_owner: bool, empty: bool) -> bool {
    if empty {
        named.unwrap_or(path_owner)
    } else {
        path_owner || named == Some(true)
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
