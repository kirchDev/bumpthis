//! Reconstruct automatic merge trees in a disposable object database. The
//! original repository supplies objects read-only, even for an octopus merge.

use super::{
    Commit, CommitKind, Error, output_bytes, output_text, paths::git_path, scratch::Scratch,
};
use std::path::{Path, PathBuf};

impl Scratch {
    fn resolution_paths(&self, commit: &Commit) -> Result<Vec<PathBuf>, Error> {
        let mut paths = Vec::new();
        let mut left = commit.parents[0].clone();
        for (index, right) in commit.parents[1..].iter().enumerate() {
            let merge = self.git(&[
                "merge-tree",
                "--write-tree",
                "--allow-unrelated-histories",
                "--no-messages",
                "--name-only",
                "-z",
                &left,
                right,
            ])?;
            // On a conflict Git still returns the automatic tree and the names of
            // conflicted paths. Choosing a parent's side is a resolution too.
            let bytes = if merge.output.status.code() == Some(1) {
                merge.output.stdout
            } else {
                output_bytes(merge)?
            };
            let mut fields = bytes.split(|&b| b == 0);
            let tree = str::from_utf8(fields.next().unwrap_or_default())
                .map_err(|e| crate::invalid_object(e.to_string(), &commit.id))?;
            for field in fields.filter(|p| !p.is_empty()) {
                paths.push(git_path(field)?);
            }
            if index + 2 == commit.parents.len() {
                let diff = output_bytes(self.git(&[
                    "diff-tree",
                    "-r",
                    "-z",
                    "--no-renames",
                    "--name-only",
                    tree,
                    &commit.id,
                    "--",
                ])?)?;
                for field in diff.split(|&b| b == 0).filter(|p| !p.is_empty()) {
                    paths.push(git_path(field)?);
                }
                return Ok(paths);
            }
            // The next octopus leg needs both the intermediate tree and its ancestry.
            left = output_text(self.git(&[
                "commit-tree",
                tree,
                "-p",
                &left,
                "-p",
                right,
                "-m",
                "temporary merge",
            ])?)?
            .trim_end()
            .to_owned();
        }
        unreachable!("only called on merges")
    }
}

/// Lazily allocate one object database for all merge reconstructions in a read.
#[derive(Default)]
pub(super) struct MergeReader(Option<Scratch>);

impl MergeReader {
    pub(super) fn paths(
        &mut self,
        directory: &Path,
        commit: &Commit,
    ) -> Result<Vec<PathBuf>, Error> {
        let scratch = match &self.0 {
            Some(repo) => repo,
            None => self.0.insert(Scratch::for_repository(directory)?),
        };
        scratch.resolution_paths(commit).map_err(|e| {
            Error::new("git.merge_inspection_failed", format!("Cannot inspect the merge: {}", e.message),
                "Run `git fsck --full` in the source repository and check free space in the temporary directory.")
                .at(bumpthis_core::Location::Commit(commit.id.clone()))
        })
    }
}

pub(super) fn classify(path: &Path, commits: &mut [Commit]) -> Result<(), Error> {
    let mut reader = MergeReader::default();
    for commit in commits.iter_mut().filter(|c| c.parents.len() >= 2) {
        commit.kind = CommitKind::Merge {
            resolution_change: !reader.paths(path, commit)?.is_empty(),
        };
    }
    Ok(())
}
