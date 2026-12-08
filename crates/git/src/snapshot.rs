//! Materialize committed trees without consulting the index or working files.
use super::{Error, capture, local_git, output_bytes, output_text, scratch::Scratch};
use std::path::{Path, PathBuf};

pub struct ApiSnapshots(Scratch);

impl ApiSnapshots {
    pub fn new(path: &Path, baseline: &str, target: &str) -> Result<Self, Error> {
        let scratch = Scratch::for_repository(path)?;
        for (prefix, revision) in [("baseline/", baseline), ("current/", target)] {
            output_bytes(scratch.git(&["read-tree", revision])?)?;
            output_bytes(scratch.git(&[
                "--work-tree=.",
                "checkout-index",
                "--all",
                &format!("--prefix={prefix}"),
            ])?)?;
        }
        Ok(Self(scratch))
    }

    pub fn baseline(&self) -> PathBuf {
        self.0.path().join("baseline")
    }

    pub fn current(&self) -> PathBuf {
        self.0.path().join("current")
    }
}

/// A private local clone at the target commit. Planned edits appear as working-tree changes.
pub struct ReleaseCheckout(Scratch);

impl ReleaseCheckout {
    pub fn new(repository: &Path, commit: &str, planned_tree: Option<&str>) -> Result<Self, Error> {
        let checkout = Self(Scratch::create()?);
        // The prepared tree can be unreachable from any ref. A local clone copies it too.
        output_bytes(capture(
            checkout.path(),
            Self::git()
                .env("GIT_ALLOW_PROTOCOL", "file")
                .args([
                    "clone",
                    "--local",
                    "--no-hardlinks",
                    "--no-checkout",
                    "--template=",
                    "--",
                ])
                .arg(repository)
                .arg("."),
        )?)?;
        checkout.run(&["remote", "remove", "origin"])?;
        checkout.run(&["checkout", "--detach", commit])?;
        if let Some(tree) = planned_tree {
            checkout.run(&["read-tree", "--reset", "-u", tree])?;
            checkout.run(&["read-tree", commit])?;
        }
        Ok(checkout)
    }

    fn git() -> std::process::Command {
        let mut command = local_git();
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_ATTR_NOSYSTEM", "1");
        command
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        output_bytes(capture(self.path(), Self::git().args(args))?)
    }

    /// Apply the path's clean conversion before passing the blob to the managed commit.
    pub fn normalized_bytes(&self, path: &str) -> Result<Vec<u8>, Error> {
        let oid = output_text(capture(
            self.path(),
            Self::git().args(["hash-object", "-w", "--", path]),
        )?)?;
        self.run(&["cat-file", "blob", oid.trim_end()])
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }
}
