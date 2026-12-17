use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use bumpthis_core::{
    BumpReport, BumpRules, HistoryEffect, RevertTarget, VersionStage, bump_history, parse,
    revert_markers::{RevertMarkers, revert_markers},
};

use super::{Commit, CommitKind, Error, ReleaseState, git, output_text};

type HistoryEntry = (
    String,
    Result<bumpthis_core::Commit, bumpthis_core::NonConventional>,
    HistoryEffect<String>,
);

pub(super) fn targets_footer(
    target: Option<&RevertTarget<String>>,
    footers: &BTreeSet<String>,
) -> bool {
    match target {
        Some(RevertTarget::InRange(id)) => footers.contains(id),
        Some(RevertTarget::Merge { id, introduced }) => {
            footers.contains(id) || introduced.iter().any(|id| footers.contains(id))
        }
        _ => false,
    }
}

impl ReleaseState {
    /// Score this release range and retain the evidence for notes and explanation.
    pub fn bump(&self, stage: VersionStage, rules: &BumpRules) -> BumpReport<String> {
        bump_history(self.scoring_history(), stage, rules)
    }

    /// Resolve a proposed revert just as if it were the next child of HEAD.
    /// No Git object or ref is written for the proposal.
    pub fn impact_of_change(
        &self,
        path: &Path,
        message: &str,
        commit: &bumpthis_core::Commit,
        initial: &crate::StableVersion,
        rules: &BumpRules,
    ) -> Result<bumpthis_core::ChangeImpact, Error> {
        let effect = self
            .proposed_revert(path, message)?
            .map_or(HistoryEffect::Ordinary, HistoryEffect::Revert);
        // The empty string is distinct from every real Git object ID.
        Ok(bumpthis_core::impact_of_change(
            self.scoring_history(),
            (String::new(), commit.clone(), effect),
            self.last_release.as_ref().map(|r| &r.version),
            initial,
            rules,
        ))
    }

    /// Append the proposed child of HEAD in memory so callers can apply the full
    /// release prediction, including configuration and history overrides.
    pub fn propose(&mut self, path: &Path, message: &str) -> Result<(), Error> {
        self.propose_with_kind(path, message, CommitKind::Ordinary)
    }

    /// Append the contribution selected for this component, retaining a version
    /// override without scoring a change that belongs to another component.
    pub fn propose_with_kind(
        &mut self,
        path: &Path,
        message: &str,
        kind: CommitKind,
    ) -> Result<(), Error> {
        let change = crate::ProposedChange {
            kind,
            release_as: bumpthis_core::overrides::release_as_for(
                message,
                self.component.as_deref().unwrap_or("."),
                false,
            ),
        };
        self.propose_change(path, message, change)
    }

    /// Append the already attributed proposal, including its scoped forced version.
    pub fn propose_change(
        &mut self,
        path: &Path,
        message: &str,
        change: crate::ProposedChange<'_>,
    ) -> Result<(), Error> {
        let revert = self.proposed_revert(path, message)?;
        let subject = message.lines().next().unwrap_or_default();
        let id = String::new(); // No real Git object has this ID.
        if let Some((number, evidence)) = crate::pull_requests::linear_marker(subject, message) {
            self.pull_requests.add_proposal(number, evidence);
        }
        self.commits.push(Commit {
            author: String::new(),
            kind: change.kind,
            release_as: change.release_as.map(str::to_owned),
            short_id: id.clone(),
            id,
            subject: subject.into(),
            message: message.into(),
            parents: self.target.iter().map(|t| t.id.clone()).collect(),
            revert,
        });
        Ok(())
    }

    /// Reverts of footer-attributed commits also affect recipients outside the proposed paths.
    pub fn proposed_footer_revert(
        &self,
        path: &Path,
        message: &str,
    ) -> Result<Option<crate::ProposedChange<'static>>, Error> {
        if self.footer_commits.is_empty() {
            return Ok(None);
        }
        let target = self.proposed_revert(path, message)?;
        Ok(
            targets_footer(target.as_ref(), &self.footer_commits).then_some(
                crate::ProposedChange {
                    kind: CommitKind::OverrideOnly,
                    release_as: None,
                },
            ),
        )
    }

    fn proposed_revert(
        &self,
        path: &Path,
        message: &str,
    ) -> Result<Option<RevertTarget<String>>, Error> {
        Ok(match revert_markers(message) {
            None => None,
            Some(_) if self.last_release.is_none() && self.commits.is_empty() => {
                Some(RevertTarget::Unresolved)
            }
            Some(markers) => {
                let mut released = HashSet::new();
                if let Some(release) = &self.last_release {
                    released.extend(
                        output_text(git(path, &["rev-list", &release.commit, "--"])?)?
                            .lines()
                            .map(str::to_owned),
                    );
                }
                Some(resolve_target(
                    path,
                    None,
                    &markers,
                    &merge_parents(&self.commits),
                    &released,
                )?)
            }
        })
    }

    /// Parsed history with the merge and revert evidence used by release predictions.
    fn scoring_history(&self) -> impl Iterator<Item = HistoryEntry> + Clone {
        self.commits.iter().map(|c| {
            let parsed = parse(&c.message);
            let effect = self.history_effect(c, parsed.is_ok());
            (c.id.clone(), parsed, effect)
        })
    }

    /// Apply Git attribution and rollback evidence to the selected interpretation of a message.
    pub fn history_effect(&self, c: &Commit, conventional: bool) -> HistoryEffect<String> {
        match c.kind {
            CommitKind::Merge { resolution_change } if !resolution_change || !conventional => {
                HistoryEffect::IgnoredMerge
            }
            _ => match &c.revert {
                Some(target) if self.corrections.replaces(&c.id) => {
                    HistoryEffect::CorrectedRevert {
                        target: target.clone(),
                        dropped: c.kind == CommitKind::OverrideOnly,
                    }
                }
                Some(RevertTarget::Released(id)) if c.kind == CommitKind::OverrideOnly => {
                    HistoryEffect::ReleasedRevertOverrideOnly(id.clone())
                }
                Some(target) => {
                    let blocks = bumpthis_core::overrides::Blocks::parse(&c.message);
                    let instructions = c.release_as.is_some()
                        || blocks.replacements.is_some()
                        || !blocks.notes.is_empty();
                    if matches!(target, RevertTarget::Unresolved)
                        && (c.kind == CommitKind::OverrideOnly
                            || conventional && parse(&c.message).is_err())
                    {
                        HistoryEffect::UnscoredUnresolvedRevert { instructions }
                    } else if instructions {
                        HistoryEffect::RevertWithInstructions(target.clone())
                    } else {
                        HistoryEffect::Revert(target.clone())
                    }
                }
                None if c.kind == CommitKind::OverrideOnly => HistoryEffect::OverrideOnly,
                None => HistoryEffect::Ordinary,
            },
        }
    }
}

fn resolve_target(
    path: &Path,
    revert: Option<&str>,
    markers: &RevertMarkers,
    merges: &HashMap<String, Vec<String>>,
    released: &HashSet<String>,
) -> Result<RevertTarget<String>, Error> {
    let Some(shortest) = markers.prefix() else {
        return Ok(RevertTarget::Unresolved);
    };
    // Disambiguate against all objects, even ones outside the release history.
    // If the shortest marker is unique, every longer marker must match that ID.
    let ids = output_text(git(
        path,
        &["rev-parse", &format!("--disambiguate={shortest}")],
    )?)?;
    let mut ids = ids.lines();
    let Some(id) = ids.next() else {
        return Ok(RevertTarget::Unresolved);
    };
    if ids.next().is_some() || Some(id) == revert || !markers.matches(id) {
        return Ok(RevertTarget::Unresolved);
    }
    if output_text(git(path, &["cat-file", "-t", id])?)?.trim_end() != "commit" {
        return Ok(RevertTarget::Unresolved);
    }
    let ancestry = git(
        path,
        &["merge-base", "--is-ancestor", id, revert.unwrap_or("HEAD")],
    )?;
    if ancestry.output.status.code() == Some(1) {
        return Ok(RevertTarget::Unresolved);
    }
    output_text(ancestry)?;
    Ok(if released.contains(id) {
        RevertTarget::Released(id.to_owned())
    } else if let Some(parents) = merges.get(id) {
        let Some(mainline) = markers.mainlines.first() else {
            return Ok(RevertTarget::Unresolved);
        };
        if !parents.contains(mainline) || markers.mainlines.iter().any(|parent| parent != mainline)
        {
            return Ok(RevertTarget::Unresolved);
        }
        let range = output_text(git(path, &["rev-list", id, &format!("^{mainline}"), "--"])?)?;
        let introduced = range
            .lines()
            .filter(|&commit| commit != id && !released.contains(commit))
            .map(str::to_owned)
            .collect();
        RevertTarget::Merge {
            id: id.to_owned(),
            introduced,
        }
    } else {
        RevertTarget::InRange(id.to_owned())
    })
}

fn merge_parents(commits: &[Commit]) -> HashMap<String, Vec<String>> {
    commits
        .iter()
        .filter(|c| c.parents.len() >= 2)
        .map(|c| (c.id.clone(), c.parents.clone()))
        .collect()
}

pub(super) fn resolve(
    path: &Path,
    commits: &mut [Commit],
    released: &HashSet<String>,
) -> Result<(), Error> {
    let merges = merge_parents(commits);
    for c in commits {
        if let Some(markers) = revert_markers(&c.message) {
            c.revert = Some(resolve_target(
                path,
                Some(&c.id),
                &markers,
                &merges,
                released,
            )?);
        }
    }
    Ok(())
}
