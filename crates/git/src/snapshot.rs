//! Materialize committed trees without consulting the index or working files.
use super::{Error, output_bytes, scratch::Scratch};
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

/// A disposable copy of a committed or planned tree for a release command.
pub struct ReleaseCheckout(Scratch);

impl ReleaseCheckout {
    pub fn new(repository: &Path, tree: &str) -> Result<Self, Error> {
        let scratch = Scratch::for_repository(repository)?;
        output_bytes(scratch.git(&["read-tree", tree])?)?;
        output_bytes(scratch.git(&[
            "--work-tree=.",
            "checkout-index",
            "--all",
            "--prefix=release/",
        ])?)?;
        Ok(Self(scratch))
    }

    pub fn path(&self) -> PathBuf {
        self.0.path().join("release")
    }
}
