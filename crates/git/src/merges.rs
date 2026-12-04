//! Reconstruct automatic merge trees in a disposable object database. The
//! original repository supplies objects read-only, even for an octopus merge.

use super::{
    Commit, CommitKind, Error, GitOutput, capture, file_error, git, local_git, output_bytes,
    output_text, paths::git_path,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, Error> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "bumpthis-merge-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut dir = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
            match dir.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(file_error(
                        &path,
                        e,
                        "Choose a writable temporary directory with enough free space.",
                    ));
                }
            }
        }
    }

    fn git(&self, args: &[&str]) -> Result<GitOutput<'_>, Error> {
        capture(
            &self.0,
            local_git()
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env(
                    "GIT_CONFIG_GLOBAL",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                )
                .env("GIT_ATTR_NOSYSTEM", "1")
                .args([
                    "-c",
                    "user.name=bumpthis",
                    "-c",
                    "user.email=bumpthis@localhost",
                    "-c",
                    "core.attributesFile=",
                ])
                .args(args),
        )
    }

    fn for_repository(path: &Path) -> Result<Self, Error> {
        let scratch = Self::create()?;
        let format = output_text(git(path, &["rev-parse", "--show-object-format"])?)?;
        output_text(scratch.git(&[
            "init",
            "--bare",
            "--quiet",
            "--template=",
            &format!("--object-format={}", format.trim_end()),
        ])?)?;
        let objects = output_text(git(
            path,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "objects",
            ],
        )?)?;
        // Git's alternates file accepts C-quoted paths, including newlines.
        let mut alternate = String::from("\"");
        for byte in objects.strip_suffix('\n').unwrap_or(&objects).bytes() {
            use std::fmt::Write;
            write!(alternate, "\\{byte:03o}").unwrap();
        }
        alternate.push_str("\"\n");
        let alternates = scratch.0.join("objects/info/alternates");
        fs::write(&alternates, alternate).map_err(|e| {
            file_error(
                &alternates,
                e,
                "Check free space and write access in the temporary directory.",
            )
        })?;
        let shallow = output_text(git(
            path,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "shallow",
            ],
        )?)?;
        match fs::copy(shallow.trim_end(), scratch.0.join("shallow")) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(file_error(
                    Path::new(shallow.trim_end()),
                    e,
                    "Check that the shallow file is readable and the temporary directory is writable.",
                ));
            }
        }
        Ok(scratch)
    }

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

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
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
