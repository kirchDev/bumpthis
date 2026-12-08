use super::{VerifiedRelease, invalid, preview, publish};
use crate::dry_run::{Plan, State};
use bumpthis_core::Diagnostic;
use bumpthis_forge::{Branch, IntegratedRelease, ReleasePulls};

pub(crate) fn load(
    client: &dyn ReleasePulls,
    base: &Branch,
    repo: IntegratedRelease,
) -> Result<VerifiedRelease, Diagnostic> {
    let head = repo.commit.clone();
    let release = VerifiedRelease::from_commit(client, base, repo, head, None, Vec::new())?;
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
        preview::existing(client, self, plan, scope)?;
        plan.add(
            State::Planned,
            format!(
                "Remove bumpthis/pending/{} after successful publication",
                self.base.as_str()
            ),
        );
        Ok(())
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
