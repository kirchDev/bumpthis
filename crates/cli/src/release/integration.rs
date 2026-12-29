use super::{FastForward, VerifiedRelease};
use crate::dry_run::{Plan, State};
use bumpthis_forge::{Branch, IntegrationUpdate, ReleasePulls};

impl VerifiedRelease {
    pub(super) fn integration_only(
        &self,
        client: &dyn ReleasePulls,
        preview: Option<&mut Plan>,
    ) -> Result<(), bumpthis_core::Diagnostic> {
        if self.follow_up.fast_forward == FastForward::Disabled {
            let message =
                "Integration branch updates are disabled (fast-forward-integration-branches).";
            if let Some(plan) = preview {
                plan.add(State::Done, message);
            } else {
                eprintln!("{message}");
            }
            return Ok(());
        }
        if self.after_publication.is_some() {
            return Err(super::invalid(
                "Rerun the full release to run its after-publication command before updating integration branches.",
            ));
        }
        self.verify_published(client)?;
        self.packages.verify_published(&self.repo)?;
        self.fast_forward(
            client,
            self.releases.len(),
            preview.map(|plan| (plan, self.repo.commit.as_str())),
        );
        Ok(())
    }

    /// Each branch is best effort, including during a direct release's dry run.
    pub(super) fn fast_forward(
        &self,
        client: &dyn ReleasePulls,
        public_releases: usize,
        preview: Option<(&mut Plan, &str)>,
    ) {
        if !self.public_and_stable(public_releases) {
            return;
        }
        let (mut plan, target) = match preview {
            Some((plan, target)) => (Some(plan), target),
            None => (None, self.repo.commit.as_str()),
        };
        let write = plan.is_none();
        let mut report = |state, message| match &mut plan {
            Some(plan) => plan.add(state, message),
            None => eprintln!("{message}"),
        };
        match self.follow_up.fast_forward {
            FastForward::Disabled | FastForward::Maintenance => return,
            FastForward::Deferred => {
                report(
                    State::Done,
                    "Integration branches deferred. Run release --integration-branches-only after all package jobs succeed.".to_owned(),
                );
                return;
            }
            FastForward::Enabled => {}
        }
        // A second spelling must not retry a refused push against a new tip.
        let mut seen = std::collections::HashSet::new();
        for name in &self.follow_up.integration_branches {
            let branch = match Branch::new(name) {
                Ok(branch) if branch == self.base || !seen.insert(branch.clone()) => continue,
                Ok(branch) => branch,
                Err(error) => {
                    report(
                        State::Done,
                        format!("Integration branch {name:?}: {error}."),
                    );
                    continue;
                }
            };
            let name = branch.as_str();
            let result = client.git_remote().and_then(|remote| {
                remote.fast_forward_integration_branch(&self.repo, &branch, write)
            });
            let label = format!("Integration branch '{name}'");
            match result {
                Ok(IntegrationUpdate::FastForward(from)) => {
                    let action = if write {
                        "Fast-forwarded"
                    } else {
                        "Fast-forward"
                    };
                    report(
                        State::Planned,
                        format!(
                            "{action} integration branch '{name}' from {} to {target}",
                            from.as_str()
                        ),
                    );
                }
                Ok(IntegrationUpdate::Changed) => report(
                    State::Done,
                    format!("{label} changed or was deleted during the update."),
                ),
                Ok(IntegrationUpdate::Refused) => report(
                    State::NotVerifiable,
                    format!(
                        "Push to integration branch '{name}' refused or failed. Check branch protection and write access."
                    ),
                ),
                Ok(IntegrationUpdate::Missing) => {
                    report(State::Done, format!("{label} does not exist."))
                }
                Ok(IntegrationUpdate::Diverged(tip)) => report(
                    State::Done,
                    format!("{label} has diverged at {} from {target}.", tip.as_str()),
                ),
                Ok(IntegrationUpdate::UpToDate(tip)) => report(
                    State::Done,
                    format!("{label} is up to date at {}.", tip.as_str()),
                ),
                Err(error) => report(State::NotVerifiable, format!("{label}: {error}.")),
            }
        }
    }
}
