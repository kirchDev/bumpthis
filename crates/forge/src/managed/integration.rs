use super::{GitRemote, IntegratedRelease, branch_ref, checked, git};
use crate::{Branch, Error, ObjectId};

#[derive(Debug, Eq, PartialEq)]
pub enum IntegrationUpdate {
    /// Previous tip of the planned or completed fast-forward.
    FastForward(ObjectId),
    UpToDate(ObjectId),
    Diverged(ObjectId),
    Missing,
    Changed,
    Refused,
}

fn ancestor(dir: &std::path::Path, base: &str, tip: &str) -> Result<bool, Error> {
    let output = git(dir)
        .args(["merge-base", "--is-ancestor", base, tip])
        .output()
        .map_err(|_| Error::Transport)?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(Error::Invalid("Cannot verify integration branch ancestry")),
    }
}

impl GitRemote<'_> {
    /// Advance an existing branch only from the tip proven to precede the release.
    pub fn fast_forward_integration_branch(
        &self,
        repo: &IntegratedRelease,
        branch: &Branch,
        write: bool,
    ) -> Result<IntegrationUpdate, Error> {
        let dir = repo.path();
        let name = branch_ref(branch);
        let lookup = || {
            let listing = checked(
                self.git(dir)
                    .args(["ls-remote", "--refs", &self.url, &name]),
            )?;
            listing
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .find(|(_, reference)| *reference == name)
                .map(|(oid, _)| ObjectId::new(oid))
                .transpose()
        };
        let Some(current) = lookup()? else {
            return Ok(IntegrationUpdate::Missing);
        };
        // A branch ahead of the release or on a different line can have
        // commits outside the history already fetched for publication.
        if !git(dir)
            .args(["cat-file", "-e", current.as_str()])
            .output()
            .map_err(|_| Error::Transport)?
            .status
            .success()
        {
            checked(self.git(dir).args([
                "fetch",
                "--no-tags",
                "--no-recurse-submodules",
                &self.url,
                current.as_str(),
            ]))?;
        }
        let target = repo.commit.as_str();
        if ancestor(dir, target, current.as_str())? {
            return Ok(IntegrationUpdate::UpToDate(current));
        }
        // A lease alone also permits a non-fast-forward. Prove ancestry against
        // the very same object, then let the server reject a move or deletion.
        if !ancestor(dir, current.as_str(), target)? {
            return Ok(IntegrationUpdate::Diverged(current));
        }
        if !write {
            return Ok(IntegrationUpdate::FastForward(current));
        }
        let push = checked(self.git(dir).args([
            "push",
            "--porcelain",
            "--no-follow-tags",
            "--recurse-submodules=no",
            &format!("--force-with-lease={name}:{}", current.as_str()),
            &self.url,
            &format!("{target}:{name}"),
        ]));
        match push {
            // Git can also succeed without pushing if a competing writer
            // already reached the target. Only a space marks a fast-forward.
            Ok(log) if log.lines().any(|line| line.starts_with(" \t")) => {
                Ok(IntegrationUpdate::FastForward(current))
            }
            _ if lookup()?.as_ref() != Some(&current) => Ok(IntegrationUpdate::Changed),
            _ => Ok(IntegrationUpdate::Refused),
        }
    }
}
