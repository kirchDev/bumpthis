//! Resolve corrections against the complete Git graph before filtering by component.
use super::{Commit, CommitKind, Error, History, MergeStrategy, ReleaseState};
use bumpthis_core::{
    BumpRules, VersionStage,
    overrides::{trailer, trailers},
};
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Debug, PartialEq, Eq, Clone)]
struct Replacement {
    header: String,
    components: BTreeSet<String>,
}

#[derive(Default, Debug)]
pub struct Corrections {
    pub evidence: Vec<String>,
    pub corrected: BTreeSet<String>,
    pub findings: Vec<Error>,
    pub contributing_sources: BTreeSet<String>,
    cancelled: BTreeSet<String>,
    // Each pending target points to the surviving instruction.
    targets: BTreeMap<String, String>,
    replacements: BTreeMap<String, Replacement>,
}

pub(super) fn target(message: &str) -> Option<&str> {
    trailer(message, "Bumpthis-Corrects")
}

fn invalid(id: &str, message: String) -> Error {
    Error::new("release.invalid_correction", message,
        "Add a correction with the full ancestor commit ID and a Conventional Commit header or drop.")
        .at(bumpthis_core::Location::Commit(id.into()))
}

fn reachable<'a>(roots: &'a [String], history: &'a History) -> HashSet<&'a str> {
    let mut seen = HashSet::new();
    let mut stack = roots.iter().collect::<Vec<_>>();
    while let Some(id) = stack.pop() {
        if seen.insert(id.as_str())
            && let Some(parent) = history.graph.get(id)
        {
            stack.extend(&parent.parents);
        }
    }
    seen
}

impl Corrections {
    pub(super) fn resolve(
        state: &ReleaseState,
        history: &History,
        released: &HashSet<String>,
    ) -> Result<Self, Error> {
        let mut result = Self::default();
        if !state.commits.iter().any(|c| target(&c.message).is_some()) {
            return Ok(result);
        }
        let report = state.bump(VersionStage::OneAndAbove, &BumpRules::default());
        let mut candidates = BTreeMap::<String, Vec<String>>::new();
        for (c, decision) in state.commits.iter().zip(report.commits) {
            if decision.cancelled_by.is_some() {
                result.cancelled.insert(c.id.clone());
            }
            let Some(reference) = target(&c.message) else {
                continue;
            };
            if !decision.instructions_active {
                continue;
            }
            let pr = reference.strip_prefix("pr ");
            let id = pr.unwrap_or(reference);
            let ancestors = reachable(&c.parents, history);
            if !history.graph.contains_key(id) || !ancestors.contains(id) {
                result.findings.push(invalid(
                    &c.id,
                    format!(
                        "Correction {} names unknown or non-ancestor commit {id}.",
                        c.id
                    ),
                ));
                continue;
            }
            if released.contains(id) {
                result.findings.push(invalid(
                    &c.id,
                    format!(
                        "Correction {} names already released commit {id} for {}.",
                        c.id,
                        state.component.as_deref().unwrap_or(".")
                    ),
                ));
                continue;
            }
            let header = trailer(&c.message, "Bumpthis-Replacement").unwrap_or("");
            let replacement = Replacement {
                header: header.into(),
                components: trailers(&c.message, "Release-Component")
                    .into_iter()
                    .flat_map(|v| v.split(','))
                    .map(|v| v.trim().to_owned())
                    .collect(),
            };
            result.replacements.insert(c.id.clone(), replacement);
            let mut members = vec![id];
            if pr.is_some() {
                let (number, strategy, _) = state.pull_requests.attribution(&history.graph[id]);
                if strategy == MergeStrategy::Unknown {
                    return Err(invalid(
                        &c.id,
                        format!(
                            "Git cannot establish the pull request containing {id}. Name its commits individually."
                        ),
                    ));
                }
                let parents = &history.graph[id].parents;
                let mut introduced = HashSet::new();
                if parents.len() > 1 {
                    introduced = reachable(&parents[1..], history);
                    let base = reachable(&parents[..1], history);
                    introduced.retain(|member| !base.contains(member));
                }
                for member in &state.commits {
                    if member.id != id
                        && (introduced.contains(member.id.as_str())
                            || number.is_some()
                                && state.pull_requests.entry(&member.id).map(|p| p.0) == number)
                    {
                        if !ancestors.contains(member.id.as_str()) {
                            return Err(invalid(
                                &c.id,
                                format!(
                                    "Pull request member {} is outside the ancestry of {}.",
                                    member.id, c.id
                                ),
                            ));
                        }
                        members.push(&member.id);
                    }
                }
            }
            for member in members {
                let choices = candidates.entry(member.into()).or_default();
                choices.retain(|earlier| !ancestors.contains(earlier.as_str()));
                choices.push(c.id.clone());
            }
        }
        for (id, choices) in candidates {
            let first = &choices[0];
            for other in &choices[1..] {
                if result.replacements[first] != result.replacements[other] {
                    return Err(invalid(
                        other,
                        format!(
                            "Parallel corrections {first} and {other} disagree for {id}. Add a correction after both."
                        ),
                    ));
                }
            }
            let header = &result.replacements[first].header;
            if header != "drop" && bumpthis_core::parse(header).is_err() {
                return Err(invalid(
                    first,
                    format!("Invalid replacement '{header}' in {first}."),
                ));
            }
            result.targets.insert(id, first.clone());
        }
        Ok(result)
    }

    pub(super) fn replaces(&self, id: &str) -> bool {
        self.targets.contains_key(id)
    }

    pub(super) fn named(&self, id: &str, component: &str) -> Option<bool> {
        let names = &self.replacements[self.targets.get(id)?].components;
        (!names.is_empty()).then(|| names.contains(component))
    }

    pub(super) fn apply(&mut self, commits: &mut [Commit], component: &str) {
        let mut emitted = BTreeSet::new();
        for c in commits {
            if target(&c.message).is_some() {
                c.kind = CommitKind::OverrideOnly;
                c.release_as = None;
                c.revert = None;
                continue;
            }
            let Some(source) = self.targets.get(&c.id) else {
                continue;
            };
            let replacement = &self.replacements[source];
            let original_owner = matches!(
                c.kind,
                CommitKind::Ordinary
                    | CommitKind::Merge {
                        resolution_change: true
                    }
            );
            let belongs = self.named(&c.id, component).unwrap_or(original_owner);
            if belongs || original_owner {
                self.contributing_sources.insert(source.clone());
            }
            let recipients = if replacement.components.is_empty() {
                String::new()
            } else {
                format!(
                    " [components: {}]",
                    replacement
                        .components
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            self.evidence.push(format!(
                "Correction {source} for {} ({}): {}{recipients}.",
                c.id, c.subject, replacement.header
            ));
            c.release_as = None;
            if belongs
                && replacement.header != "drop"
                && !self.cancelled.contains(&c.id)
                && emitted.insert(source.clone())
            {
                c.kind = CommitKind::Ordinary;
                c.message.clone_from(&replacement.header);
                self.corrected.insert(c.id.clone());
            } else {
                c.kind = CommitKind::OverrideOnly;
                c.message.clear();
            }
        }
    }
}
