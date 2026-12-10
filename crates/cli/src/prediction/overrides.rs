//! Apply history instructions after the revert resolver has decided which
//! physical commits survive. Each replacement still belongs to its carrier.
use std::collections::{BTreeMap, BTreeSet};

use bumpthis_config::{Component, Config};
use bumpthis_core::{
    Bump, BumpReport, CommitDecision, Diagnostic, Location, ReleaseScheme, Rule, StableVersion,
    VersionStage, overrides::Blocks,
};
use bumpthis_git::{Commit, CommitKind, ReleaseState};

#[derive(Clone)]
pub struct ForcedVersion {
    pub version: StableVersion,
    pub source: String,
}

#[derive(Default)]
pub struct Overrides {
    pub removed_change_files: BTreeSet<String>,
    pub change_inputs: Vec<String>,
    pub evidence: Vec<String>,
    pub notes: Vec<String>,
    pub channel: Option<bumpthis_core::CandidateChannel>,
    pub forced: Option<ForcedVersion>,
    pub conflict: bool,
    pub replacements: BTreeMap<String, Vec<CommitDecision<String>>>,
    pub rendered: Option<BumpReport<String>>,
}

impl Overrides {
    pub fn apply(
        state: &ReleaseState,
        report: &mut BumpReport<String>,
        config: &Config,
        component: Option<&Component>,
        stage: VersionStage,
        files: &bumpthis_config::changesets::ChangeHistory,
    ) -> Result<Self, Diagnostic> {
        let mut result = Self::default();
        let scheme = crate::repository::version_scheme(config, component).implementation();
        result
            .evidence
            .extend(state.corrections.evidence.iter().cloned());
        result
            .evidence
            .extend(state.corrections.findings.iter().map(|d| d.message.clone()));
        let name = component.map_or(".", |c| c.name.as_str());
        result.change_inputs.extend(
            files
                .inputs
                .get(name)
                .into_iter()
                .flatten()
                .filter(|id| state.pull_requests.pending(id))
                .cloned(),
        );
        result.removed_change_files.extend(
            files
                .removals
                .get(name)
                .into_iter()
                .flatten()
                .filter(|id| state.pull_requests.pending(id))
                .cloned(),
        );
        let changes: Vec<_> = files
            .files
            .iter()
            .filter_map(|file| {
                let bump = file.components.get(name)?;
                file.pending(name, state).then_some((file, *bump))
            })
            .collect();
        let mut covered = BTreeSet::new();
        for (file, _) in &changes {
            let origin = file.origin(state);
            covered.insert(origin);
            let members = state.pull_requests.proven_members(origin).or_else(|| {
                state
                    .pull_requests
                    .introducing_merge(origin)
                    .and_then(|merge| state.pull_requests.proven_members(merge))
            });
            if let Some(members) = members {
                covered.extend(members);
            }
        }
        let mut versions = BTreeSet::new();
        for (commit, decision) in state.commits.iter().zip(&report.commits) {
            if !decision.instructions_active
                || bumpthis_core::overrides::trailer(&commit.message, "Bumpthis-Corrects").is_some()
            {
                continue;
            }
            if commit.message.contains("Bumpthis-Api-Checks: ")
                && let Some(evidence) = bumpthis_forge::Instructions::from_message(&commit.message)
                    .api_checks
                    .get(component.map_or(".", |c| c.name.as_str()))
            {
                result.evidence.push(evidence.clone());
            }
            if let Some(channel) =
                bumpthis_core::overrides::trailer(&commit.message, "Bumpthis-Prerelease")
                    .and_then(|value| value.parse().ok())
            {
                result.channel = Some(channel);
            }
            if let Some(value) = commit.release_as.as_deref() {
                let version = scheme.parse_stable(value).ok_or_else(|| {
                    Diagnostic::new(
                        "release.invalid_override",
                        format!("Invalid Release-As '{value}' in {}.", commit.short_id),
                        format!(
                            "Use a stable version such as {}, or revert this commit.",
                            scheme.stable_example()
                        ),
                    )
                    .at(Location::Commit(commit.id.clone()))
                })?;
                versions.insert(version.to_string());
                result.add_version(version, &commit.id, state, scheme)?;
            }
            if commit.kind == CommitKind::OverrideOnly || covered.contains(commit.id.as_str()) {
                continue;
            }
            let blocks = Blocks::parse(&commit.message);
            if blocks.replacements.is_none() && blocks.notes.is_empty() {
                continue;
            }
            // Merge carriers are retained in every component for graph attribution.
            // Their PR body belongs only to components changed by the merge or its members.
            if component.is_some()
                && matches!(
                    commit.kind,
                    CommitKind::Merge {
                        resolution_change: false
                    }
                )
                && !state.commits.iter().any(|member| {
                    member.id != commit.id
                        && member.kind != CommitKind::OverrideOnly
                        && same_contribution(state, commit, member)
                })
            {
                continue;
            }
            if let Some(lines) = blocks.replacements {
                let changes = crate::commit_rules::replacement_entries(
                    &lines,
                    &commit.id,
                    stage,
                    config.rules_for(component),
                )
                .map_err(|e| e.at(Location::Commit(commit.id.clone())))?;
                result.evidence.push(format!(
                    "Commit override from {} replaces the generated entries with [{}].",
                    commit.id,
                    lines.join(", ")
                ));
                result
                    .replacements
                    .insert(commit.id.clone(), changes.commits);
            }
            for note in blocks.notes {
                result
                    .evidence
                    .push(format!("Release notes from {}: {note}", commit.id));
                result.notes.push(note);
            }
        }
        if let Some(version) = component
            .and_then(|c| c.release_as.as_ref())
            .or(config.release_as.as_ref())
        {
            let source = if let Some(c) = component.filter(|c| c.release_as.is_some()) {
                format!("components.{}.release-as", c.name)
            } else {
                "release-as configuration".into()
            };
            result.add_version(version.clone(), &source, state, scheme)?;
            versions.insert(version.to_string());
        }
        result.conflict = versions.len() > 1;
        if let Some(version) = &result.forced {
            result.evidence.push(format!(
                "Selected Release-As {} from {}.",
                version.version, version.source
            ));
        }
        if !result.replacements.is_empty() {
            result.apply_replacements(state, report);
        }
        if !changes.is_empty() {
            for decision in &mut report.commits {
                if covered.contains(decision.id.as_str()) {
                    decision.bump = Bump::None;
                    decision.rule = Rule::ReplacedByChangeset;
                }
            }
            if let Some(rendered) = &mut result.rendered {
                rendered
                    .commits
                    .retain(|d| !covered.contains(d.id.as_str()));
            }
            report.bump = report
                .commits
                .iter()
                .map(|d| d.bump)
                .max()
                .unwrap_or_default();
            for (file, bump) in changes {
                report.bump = report.bump.max(bump);
                result.evidence.push(format!(
                    "{} sets {name} to {bump}: {}",
                    file.path, file.text
                ));
                result.notes.push(file.text.clone());
            }
        }
        Ok(result)
    }

    fn add_version(
        &mut self,
        version: StableVersion,
        source: &str,
        state: &ReleaseState,
        scheme: &dyn ReleaseScheme,
    ) -> Result<(), Diagnostic> {
        if scheme.parse_stable(version.as_str()).is_none() {
            return Err(Diagnostic::new(
                "release.invalid_override",
                format!(
                    "Release-As {version} from {source} does not match the configured version scheme."
                ),
                format!("Use a stable version such as {}.", scheme.stable_example()),
            ));
        }
        if let Some(last) = &state.last_release
            && !scheme.compare(&version, &last.version).is_gt()
        {
            return Err(Diagnostic::new(
                "release.invalid_override",
                format!(
                    "Release-As {version} from {source} must be higher than {} ({}).",
                    last.version, last.tag
                ),
                "Revert the commit carrying the override or update the configuration, then use a stable version higher than the last release tag.",
            ));
        }
        self.evidence
            .push(format!("Release-As {version} from {source}."));
        if self
            .forced
            .as_ref()
            .is_none_or(|old| scheme.compare(&version, &old.version).is_gt())
        {
            self.forced = Some(ForcedVersion {
                version,
                source: source.into(),
            });
        }
        Ok(())
    }

    fn apply_replacements(&mut self, state: &ReleaseState, report: &mut BumpReport<String>) {
        let carriers: Vec<_> = state
            .commits
            .iter()
            .filter(|c| self.replacements.contains_key(&c.id))
            .collect();
        let mut rendered = Vec::new();
        for (commit, decision) in state.commits.iter().zip(&mut report.commits) {
            if let Some(entries) = self.replacements.get(&commit.id) {
                decision.bump = entries.iter().map(|d| d.bump).max().unwrap_or_default();
                decision.rule = Rule::CommitOverride;
                rendered.extend(entries.iter().cloned());
            } else if decision.cancelled_by.is_none()
                && carriers
                    .iter()
                    .any(|carrier| same_contribution(state, carrier, commit))
            {
                decision.bump = Bump::None;
                decision.rule = Rule::ReplacedByOverride;
            } else {
                rendered.push(decision.clone());
            }
        }
        report.bump = report
            .commits
            .iter()
            .map(|d| d.bump)
            .max()
            .unwrap_or_default();
        self.rendered = Some(BumpReport {
            bump: report.bump,
            commits: rendered,
        });
    }
}

fn same_contribution(state: &ReleaseState, carrier: &Commit, member: &Commit) -> bool {
    state.pull_requests.introducing_merge(&member.id) == Some(&carrier.id)
        || state
            .pull_requests
            .entry(&carrier.id)
            .is_some_and(|(number, _)| {
                state
                    .pull_requests
                    .entry(&member.id)
                    .is_some_and(|(n, _)| n == number)
            })
}
