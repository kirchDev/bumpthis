//! Reconstruct automatic merge trees in a disposable object database. The
//! original repository supplies objects read-only, even for an octopus merge.

use super::{Commit, CommitKind, Error, GitOutput, capture, file_error, git, output_text};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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
        let mut command = Command::new("git");
        // Repository selection and merge behavior must not come from the
        // caller's checkout, custom merge drivers, global config or hooks.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                command.env_remove(key);
            }
        }
        capture(
            &self.0,
            command
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env(
                    "GIT_CONFIG_GLOBAL",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                )
                .env("GIT_ATTR_NOSYSTEM", "1")
                .args([
                    "--no-replace-objects",
                    "--no-lazy-fetch",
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

    fn resolution_change(&self, commit: &Commit) -> Result<bool, Error> {
        let expected = output_text(self.git(&["rev-parse", &format!("{}^{{tree}}", commit.id)])?)?;
        let mut left = commit.parents[0].clone();
        for (index, right) in commit.parents[1..].iter().enumerate() {
            let merge = self.git(&[
                "merge-tree",
                "--write-tree",
                "--allow-unrelated-histories",
                "--no-messages",
                &left,
                right,
            ])?;
            // A conflict has no automatic clean result. The recorded merge
            // necessarily resolved it, including a choice of one parent's side.
            if merge.output.status.code() == Some(1) {
                return Ok(true);
            }
            let tree = output_text(merge)?;
            let tree = tree.trim_end();
            if index + 2 == commit.parents.len() {
                return Ok(tree != expected.trim_end());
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

pub(super) fn classify(path: &Path, commits: &mut [Commit]) -> Result<(), Error> {
    let mut scratch = None;
    for commit in commits.iter_mut().filter(|c| c.parents.len() >= 2) {
        let repository = match &scratch {
            Some(repo) => repo,
            None => scratch.insert(Scratch::for_repository(path)?),
        };
        commit.kind = CommitKind::Merge {
            resolution_change: repository.resolution_change(commit).map_err(|e| {
                Error::new("git.merge_inspection_failed", format!("Cannot inspect the merge: {}", e.message),
                    "Run `git fsck --full` in the source repository and check free space in the temporary directory.")
                    .at(bumpthis_core::Location::Commit(commit.id.clone()))
            })?,
        };
    }
    Ok(())
}
