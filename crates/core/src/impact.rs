use crate::{
    Bump, BumpRules, Commit, HistoryEffect, NonConventional, StableVersion, VersionStage,
    bump_history,
};

/// Predicted next versions on either side of adding one proposed commit.
pub struct ChangeImpact {
    pub before: Option<StableVersion>,
    pub after: Option<StableVersion>,
    pub bump: Bump,
}

/// Score a proposal against the same parent-before-child history as a real release.
/// The caller supplies a distinct ID for the proposal and any resolved revert target.
pub fn impact_of_change<Id: Ord + Clone>(
    history: impl Iterator<Item = (Id, Result<Commit, NonConventional>, HistoryEffect<Id>)> + Clone,
    (id, commit, effect): (Id, Commit, HistoryEffect<Id>),
    baseline: Option<&StableVersion>,
    initial: &StableVersion,
    rules: &BumpRules,
) -> ChangeImpact {
    let stage = baseline.map_or(VersionStage::BelowOne, StableVersion::stage);
    let pending = bump_history(history.clone(), stage, rules).bump;
    let (bump, resulting) = if matches!(effect, HistoryEffect::Ordinary) {
        let (own, _) = rules.classify(&commit, stage);
        (own, pending.max(own))
    } else {
        let extended = history.chain(std::iter::once((id, Ok(commit), effect)));
        let report = bump_history(extended, stage, rules);
        (
            report.commits.last().expect("proposal included").bump,
            report.bump,
        )
    };
    ChangeImpact {
        before: StableVersion::next_release(baseline, initial, pending),
        after: StableVersion::next_release(baseline, initial, resulting),
        bump,
    }
}
