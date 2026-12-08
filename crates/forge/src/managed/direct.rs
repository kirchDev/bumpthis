use super::{GitRemote, IntegratedRelease, ReleaseSnapshot, branch_ref, checked};
use crate::{Branch, Error, ObjectId};

pub(super) fn pending_ref(base: &Branch) -> String {
    format!("refs/heads/bumpthis/pending/{}", base.as_str())
}

impl GitRemote<'_> {
    /// Recover the complete frozen plan from a landed commit on the target's first-parent line.
    pub fn pending_direct(
        &self,
        snapshot: &ReleaseSnapshot,
    ) -> Result<Option<IntegratedRelease>, Error> {
        snapshot
            .refs
            .get(&pending_ref(&snapshot.base))
            .map(|oid| self.integrated(&snapshot.base, oid, oid, true))
            .transpose()
    }

    /// Keep a recovery pointer until every publisher succeeds. Both refs move or neither does.
    pub fn land_direct(
        &self,
        snapshot: &ReleaseSnapshot,
        release: &IntegratedRelease,
    ) -> Result<(), Error> {
        if release.parent != snapshot.target || release.path() != snapshot.path() {
            return Err(Error::Invalid(
                "Release commit does not belong to this target snapshot",
            ));
        }
        let commit = &release.commit;
        if self.refs(snapshot.path(), &snapshot.base, &snapshot.head)? != snapshot.refs {
            return Err(Error::Invalid(
                "Release refs moved. Rerun to calculate a new plan.",
            ));
        }
        let base = branch_ref(&snapshot.base);
        let pending = pending_ref(&snapshot.base);
        checked(self.git(snapshot.path()).args([
            "push",
            "--atomic",
            "--porcelain",
            &format!("--force-with-lease={base}:{}", snapshot.target.as_str()),
            &format!("--force-with-lease={pending}:"),
            &self.url,
            &format!("{}:{base}", commit.as_str()),
            &format!("{}:{pending}", commit.as_str()),
        ]))
        .map_err(|_| {
            Error::Invalid(
                "Target push rejected. Check branch protection and rerun from the current target.",
            )
        })
        .map(|_| ())
    }

    pub fn finish_direct(&self, base: &Branch, release: &IntegratedRelease) -> Result<(), Error> {
        let pending = pending_ref(base);
        checked(self.git(release.path()).args([
            "push",
            "--porcelain",
            &format!("--force-with-lease={pending}:{}", release.commit.as_str()),
            &self.url,
            &format!(":{pending}"),
        ]))?;
        Ok(())
    }
}

impl ReleaseSnapshot {
    /// Build a local view of the prepared commit so publication can validate the plan before push.
    pub fn direct_plan(&self, commit: ObjectId) -> Result<IntegratedRelease, Error> {
        let info = super::checked(super::git(self.path()).args([
            "show",
            "-s",
            "--format=%P%n%B",
            commit.as_str(),
        ]))?;
        let (parent, message) = info.split_once('\n').ok_or(Error::InvalidResponse)?;
        let instructions = super::Instructions::from_message(message);
        if !instructions.direct || parent != self.target.as_str() {
            return Err(Error::Invalid(
                "Direct commit must fast-forward the captured target",
            ));
        }
        Ok(IntegratedRelease {
            dir: self.dir.clone(),
            api_checks: instructions.api_checks,
            parent: self.target.clone(),
            reviewed: commit.clone(),
            commit,
            promotion: None,
        })
    }
}
