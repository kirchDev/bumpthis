use super::{Error, ObjectId, ScratchRepository, checked, edited_tree, git};
use std::{collections::BTreeMap, path::Path, process::Command};

pub struct PreviewCheckout {
    dir: ScratchRepository,
    pub source: ObjectId,
}

impl PreviewCheckout {
    pub fn new(repository: &Path) -> Result<Self, Error> {
        // Git for Windows cannot fetch from the verbatim path that `canonicalize` returns.
        let repository = std::path::absolute(repository).map_err(|_| Error::Transport)?;
        let dir = ScratchRepository::create()?;
        let source = ObjectId::new(
            checked(git(&repository).args(["rev-parse", "HEAD^{commit}"]))?.trim_end(),
        )?;
        let format = if source.as_str().len() == 64 {
            "--object-format=sha256"
        } else {
            "--object-format=sha1"
        };
        checked(git(&dir.0).args(["init", "--template=", format]))?;
        checked(
            git(&dir.0)
                .env("GIT_ALLOW_PROTOCOL", "file")
                .args(["fetch", "--tags", "--no-recurse-submodules"])
                .arg(&repository)
                .arg(source.as_str()),
        )?;
        checked(git(&dir.0).args(["checkout", "--detach", source.as_str()]))?;
        Ok(Self { dir, source })
    }

    pub fn path(&self) -> &Path {
        &self.dir.0
    }

    pub fn prepare(&self, edits: &BTreeMap<String, String>) -> Result<(), Error> {
        let tree = edited_tree(self.path(), &self.source, &super::write_edits(edits))?;
        let source = self.source.as_str();
        let timestamp = checked(git(self.path()).args(["show", "-s", "--format=%ct", source]))?;
        let date = format!("@{} +0000", timestamp.trim_end());
        // Cargo records HEAD in the archive. Identical retries need the same private commit.
        let commit = checked(
            git(self.path())
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date)
                .args([
                    "commit-tree",
                    tree.as_str(),
                    "-p",
                    source,
                    "-m",
                    "Prepare preview packages",
                ]),
        )?;
        checked(git(self.path()).args(["checkout", "--detach", commit.trim_end()]))?;
        Ok(())
    }

    pub fn reserve(&self, repository: &Path, tags: &[crate::Tag]) -> Result<(), Error> {
        if tags.is_empty() {
            return Ok(());
        }
        let mut push = Command::new("git");
        push.current_dir(repository).args([
            "-c",
            "push.followTags=false",
            "push",
            "--atomic",
            "origin",
        ]);
        for tag in tags {
            push.arg(format!(
                "{}:refs/tags/{}",
                self.source.as_str(),
                tag.as_str()
            ));
        }
        checked(&mut push).map_err(|_| Error::Invalid("Cannot reserve nightly tags on origin. Check permissions and fetch tags before retrying."))?;
        Ok(())
    }
}
