use super::{FastForward, VerifiedRelease, invalid, preview, publish};
use crate::dry_run::{Plan, State};
use bumpthis_core::Diagnostic;
use bumpthis_forge::{Branch, IntegratedRelease, ReleasePulls};

pub(crate) fn load(
    client: &dyn ReleasePulls,
    base: &Branch,
    repo: IntegratedRelease,
) -> Result<VerifiedRelease, Diagnostic> {
    let head = repo.commit.clone();
    let release = VerifiedRelease::from_commit(client, base, repo, head, None, Vec::new(), false)?;
    for item in &release.releases {
        if item.section.version.candidate_base().is_some() {
            return Err(invalid("Direct releases require a stable version."));
        }
        if release.verification.artifacts.contains_key(&item.name) {
            return Err(invalid(
                "Direct releases cannot build verified artifacts from the new commit.",
            ));
        }
    }
    Ok(release)
}

pub(crate) fn resume(
    client: &dyn ReleasePulls,
    base: &Branch,
    repo: IntegratedRelease,
    json: bool,
    preview: Option<&mut Plan>,
) -> Result<(), Diagnostic> {
    let release = load(client, base, repo)?;
    if let Some(plan) = preview {
        plan.revision = Some(release.repo.commit.as_str().into());
        plan.add(
            State::Planned,
            "Resume publication of the landed release commit",
        );
        return release.preview_direct(client, plan, preview::Scope::AllSteps);
    }
    release.publish_direct(client, json)
}

impl VerifiedRelease {
    pub(crate) fn check_unlanded(&self, client: &dyn ReleasePulls) -> Result<(), Diagnostic> {
        let divergence = |evidence: &str| {
            Diagnostic::new(
                "release.diverged",
                format!(
                    "Pending release {} is outside the target history of {} but {evidence} exists. Kept bumpthis/pending/{}.",
                    self.repo.commit.as_str(),
                    self.base.as_str(),
                    self.base.as_str()
                ),
                "Inspect the published release and restore the target history before retrying.",
            )
        };
        for item in &self.releases {
            if self
                .repo
                .tag_object(&item.tag)
                .map_err(crate::release_pr::forge_error)?
                .is_some()
            {
                return Err(divergence(&format!("tag {}", item.tag.as_str())));
            }
            // An alias of an older release says nothing about this commit.
            if let Some(alias) = &item.major_tag
                && self
                    .repo
                    .tag_object(alias)
                    .map_err(crate::release_pr::forge_error)?
                    .as_deref()
                    == Some(self.repo.commit.as_str())
            {
                return Err(divergence(&format!("major tag {}", alias.as_str())));
            }
            if let Some(cloud) = client.bitbucket_cloud() {
                let readback = self.repo.path().join(".git/download-readback");
                for name in &item.attachments {
                    if cloud
                        .reconcile_download(&item.tag, name, None, &readback, false)
                        .map_err(crate::release_pr::forge_error)?
                    {
                        return Err(divergence(&format!(
                            "download {}",
                            cloud.download_url(&item.tag, name)
                        )));
                    }
                }
            }
        }
        for package in self.packages.iter() {
            if package.is_published(&self.repo)? {
                return Err(divergence("a published package version"));
            }
        }
        Ok(())
    }

    pub(crate) fn preview_new_commit(
        &self,
        client: &dyn ReleasePulls,
        plan: &mut Plan,
    ) -> Result<(), Diagnostic> {
        self.preview_direct(client, plan, preview::Scope::NewCommit)
    }

    fn preview_direct(
        &self,
        client: &dyn ReleasePulls,
        plan: &mut Plan,
        scope: preview::Scope,
    ) -> Result<(), Diagnostic> {
        let public_releases = preview::existing(client, self, plan, scope)?;
        if self.waiting_for_drafts(public_releases) {
            plan.add(
                State::Done,
                format!(
                    "Keep bumpthis/pending/{} for integration branch updates after publishing the drafts",
                    self.base.as_str()
                ),
            );
            return Ok(());
        }
        plan.add(
            State::Planned,
            format!(
                "Remove bumpthis/pending/{} after successful publication",
                self.base.as_str()
            ),
        );
        Ok(())
    }

    pub(super) fn waiting_for_drafts(&self, public_releases: usize) -> bool {
        public_releases < self.releases.len()
            && self.follow_up.fast_forward == FastForward::Enabled
            && self
                .follow_up
                .integration_branches
                .iter()
                .any(|name| Branch::new(name).is_ok_and(|branch| branch != self.base))
    }

    pub(crate) fn check_direct_publication(
        &self,
        client: &dyn ReleasePulls,
    ) -> Result<(), Diagnostic> {
        let mut plan = Plan::default();
        preview::existing(
            client,
            self,
            &mut plan,
            preview::Scope::PublicationRequirements,
        )?;
        if let Some(reason) = plan.blocker() {
            return Err(Diagnostic::new(
                "release.preflight",
                reason,
                "Resolve the publication blocker and retry the direct release.",
            ));
        }
        Ok(())
    }

    pub(crate) fn publish_direct(
        &self,
        client: &dyn ReleasePulls,
        json: bool,
    ) -> Result<(), Diagnostic> {
        publish(client, self, json, None)
    }
}
