pub mod linked;
mod overrides;

use bumpthis_config::{Component, Config};
use bumpthis_core::{BuildChannel, Bump, BumpReport, Diagnostic, Location, UtcDate, VersionScheme};
use bumpthis_git::{
    ReleaseState, StableVersion, TagFormat, VersionLine, read_release_state_in_line,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::repository::{RepositoryArgs, component_history, report_import};

#[derive(clap::Args, Default, Clone)]
pub struct BuildArgs {
    /// Compare committed Rust APIs and apply configured minimum bumps.
    #[arg(long)]
    pub check_api: bool,
    /// Generate a pre-release build for the predicted base version.
    #[arg(long, value_name = "CHANNEL")]
    pub prerelease: Option<BuildChannel>,
    /// UTC date for calendar releases and nightly builds (YYYY-MM-DD).
    #[arg(long)]
    pub date: Option<UtcDate>,
}

#[derive(clap::Args)]
pub struct ForecastArgs {
    #[command(flatten)]
    pub repository: RepositoryArgs,
    #[command(flatten)]
    pub build: BuildArgs,
}

impl From<bumpthis_mcp::BuildRequest> for ForecastArgs {
    fn from(request: bumpthis_mcp::BuildRequest) -> Self {
        Self {
            repository: request.repository.into(),
            build: BuildArgs {
                check_api: false,
                date: request.date,
                prerelease: request.prerelease,
            },
        }
    }
}

impl From<RepositoryArgs> for ForecastArgs {
    fn from(repository: RepositoryArgs) -> Self {
        Self {
            repository,
            build: BuildArgs::default(),
        }
    }
}

pub fn predict(request: ForecastArgs, command: &str) -> Result<Prediction, Diagnostic> {
    predict_with_config(&request, command).map(|(prediction, _)| prediction)
}

pub fn predict_with_config(
    request: &ForecastArgs,
    command: &str,
) -> Result<(Prediction, Config), Diagnostic> {
    let args = &request.repository;
    let preview = bumpthis_config::load_preview_from(&args.path, args.config_source.as_deref())?;
    let line = args.maintenance.resolve(&args.path, &preview.config)?;
    report_import(&preview.config, args.component.as_deref())?;
    let (format, component) = args.select(&preview.config, command)?;
    let mut prediction = selected_prediction(
        args,
        &preview.config,
        &format,
        component,
        line.as_ref(),
        command == "explain",
        &request.build,
    )?;
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    prediction.detection = preview.config.detection.clone();
    if prediction.changelog.changelog_commit_links == Some(true)
        || prediction.changelog.changelog_issue_references == Some(true)
    {
        prediction.note_links = bumpthis_forge::Repository::from_git(&args.path, None)
            .ok()
            .map(crate::changelog::LinkBase::from_remote);
    }
    prediction.check_line(line.as_ref())?;
    Ok((prediction, preview.config))
}

pub fn selected_prediction(
    args: &RepositoryArgs,
    config: &Config,
    format: &TagFormat,
    component: Option<&Component>,
    line: Option<&VersionLine>,
    explain: bool,
    build: &BuildArgs,
) -> Result<Prediction, Diagnostic> {
    if !config.linked_groups.is_empty()
        || !config.version_families.is_empty()
        || !config.dependencies.is_empty()
    {
        let name = args
            .component
            .as_ref()
            .or_else(|| config.components.keys().next())
            .expect("validated component selection");
        let (mut predictions, _) =
            component_predictions(&args.path, config, line, explain.then_some(name), build)?;
        return Ok(predictions.remove(name).expect("configured component"));
    }
    let state = args.selected_history(config, format, component, line)?;
    let files = change_files(
        &args.path,
        config,
        state.target.as_ref().map(|t| t.id.as_str()),
    )?;
    let mut prediction = Prediction::from_state(state, config, component, build, None, &files)?;
    prediction.check_api_minimum(&args.path, config, component, build)?;
    prediction.select_build(&args.path, build, None)?;
    Ok(prediction)
}

type ComponentPredictions = (BTreeMap<String, Prediction>, BTreeSet<PathBuf>);

type ReleaseStates<'a> = (BTreeMap<&'a str, ReleaseState>, BTreeSet<PathBuf>);

pub(crate) fn release_states<'a>(
    path: &Path,
    config: &'a Config,
    line: Option<&VersionLine>,
) -> Result<ReleaseStates<'a>, Diagnostic> {
    if config.components.is_empty() {
        let format = TagFormat::for_component(None, Some(&config.tag_template))?;
        let state = read_release_state_in_line(path, &format, line)?;
        return Ok((BTreeMap::from([(".", state)]), BTreeSet::new()));
    }
    let mut history = component_history(path, config)?;
    let mut states = BTreeMap::new();
    for (name, settings) in &config.components {
        let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
        states.insert(
            name.as_str(),
            history.read_in_line(&format, &settings.path, line)?,
        );
    }
    Ok((states, history.unassigned().clone()))
}

pub fn component_predictions(
    path: &Path,
    config: &Config,
    line: Option<&VersionLine>,
    explain: Option<&str>,
    build: &BuildArgs,
) -> Result<ComponentPredictions, Diagnostic> {
    let (mut predictions, unassigned) = component_inputs(path, config, line, build)?;
    finish_predictions(path, config, explain, build, &mut predictions)?;
    Ok((predictions, unassigned))
}

pub(crate) fn finish_predictions(
    path: &Path,
    config: &Config,
    explain: Option<&str>,
    build: &BuildArgs,
    predictions: &mut BTreeMap<String, Prediction>,
) -> Result<(), Diagnostic> {
    for (name, prediction) in predictions.iter_mut() {
        prediction.check_api_minimum(path, config, config.components.get(name), build)?;
    }
    if !config.dependencies.is_empty() {
        let mut direct = predictions
            .iter()
            .filter(|(_, p)| p.version.is_some())
            .map(|(name, _)| name.clone())
            .collect();
        let pending =
            bumpthis_core::pending_releases(&config.dependencies, &config.linked_groups, &direct);
        // Group peers already have a release. Their consumers still receive a
        // dependency bump, with a path made only of real dependency edges.
        direct.extend(pending.linked_peers);
        if let Some(name) = explain {
            predictions
                .get_mut(name)
                .expect("configured component")
                .dependency_paths = bumpthis_core::dependency_paths(
                name,
                &config.dependencies,
                &direct,
                &pending.components,
            );
        }
        for name in pending.components.difference(&direct) {
            let prediction = predictions.get_mut(name).expect("known dependent");
            prediction.bump = Bump::Patch;
            let patch = StableVersion::next_release(
                prediction.baseline.as_ref(),
                config.initial_version_for(config.components.get(name)),
                Bump::Patch,
            );
            prediction.version = version_for_scheme(
                patch,
                &prediction.state,
                config.components[name].version_scheme,
                build.date,
            )?;
        }
    }
    // Changes to a released dependency also change the consuming candidate's inputs.
    let mut upstream = BTreeMap::<String, BTreeSet<String>>::new();
    if !config.dependencies.is_empty()
        && (matches!(build.prerelease, Some(BuildChannel::Candidate(_)))
            || predictions
                .values()
                .any(|prediction| prediction.overrides.channel.is_some()))
    {
        for (input, prediction) in predictions.iter() {
            if prediction.version.is_none() {
                continue;
            }
            let pending = bumpthis_core::pending_releases(
                &config.dependencies,
                &config.linked_groups,
                &BTreeSet::from([input.clone()]),
            );
            for consumer in pending.components.iter().filter(|name| *name != input) {
                upstream
                    .entry(consumer.clone())
                    .or_default()
                    .extend(prediction.candidate_changes(None).map(str::to_owned));
            }
        }
    }
    linked::apply(path, config, predictions, build, &upstream)?;
    for (name, prediction) in predictions
        .iter_mut()
        .filter(|(_, p)| p.deciding_member.is_none())
    {
        prediction.select_build(path, build, upstream.get(name))?;
    }
    for (name, inputs) in &config.dependencies {
        let updated = inputs
            .iter()
            .filter_map(|input| {
                Some((
                    input.clone(),
                    predictions.get(input)?.version_text()?.into(),
                ))
            })
            .collect();
        if let Some(prediction) = predictions.get_mut(name) {
            prediction.updated_dependencies = updated;
        }
    }
    Ok(())
}

pub(crate) fn component_inputs(
    path: &Path,
    config: &Config,
    line: Option<&VersionLine>,
    build: &BuildArgs,
) -> Result<ComponentPredictions, Diagnostic> {
    let mut predictions = BTreeMap::new();
    let files = change_files(path, config, bumpthis_git::head_commit(path)?.as_deref())?;
    let (states, unassigned) = release_states(path, config, line)?;
    let baselines = linked::family_baselines(config, |name| {
        states[name].last_release.as_ref().map(|r| &r.version)
    });
    for (name, state) in states {
        predictions.insert(
            name.to_owned(),
            Prediction::from_state(
                state,
                config,
                config.components.get(name),
                build,
                baselines.get(name),
                &files,
            )?,
        );
    }
    for (group, members) in &config.linked_groups {
        linked::validate_baselines(group, members, |name| {
            predictions[name]
                .state
                .last_release
                .as_ref()
                .map(|r| r.version.as_str())
        })?;
    }
    Ok((predictions, unassigned))
}

pub struct Prediction {
    pub api_evidence: Option<crate::api_check::Evidence>,
    pub overrides: overrides::Overrides,
    pub note_date: Option<String>,
    pub note_links: Option<crate::changelog::LinkBase>,
    pub changelog: bumpthis_core::changelog::ChangelogOptions,
    pub deciding_member: Option<String>,
    pub dependency_paths: Vec<Vec<String>>,
    /// Components this one depends on that release with it, with their next versions.
    pub updated_dependencies: Vec<(String, String)>,
    pub detection: Vec<String>,
    pub state: ReleaseState,
    /// The version the bump applies to: the component's last release, or the
    /// highest release in its version family.
    pub baseline: Option<StableVersion>,
    pub bump: Bump,
    pub report: BumpReport<String>,
    pub version: Option<StableVersion>,
    candidate: Option<SelectedBuild>,
}

pub fn version_for_scheme(
    proposed: Option<StableVersion>,
    state: &ReleaseState,
    scheme: VersionScheme,
    date: Option<UtcDate>,
) -> Result<Option<StableVersion>, Diagnostic> {
    if proposed.is_none() || scheme == VersionScheme::SemVer {
        return Ok(proposed);
    }
    let date = target_date(state, date)?;
    Ok(Some(date.next_calver(
        state.version_tags.iter().map(|(version, _)| version),
    )))
}

fn target_date(state: &ReleaseState, date: Option<UtcDate>) -> Result<UtcDate, Diagnostic> {
    date.or_else(|| state.target.as_ref()?.utc_date.parse().ok())
        .ok_or_else(|| {
            Diagnostic::new(
                "release.missing_date",
                "The target has no usable UTC committer date.",
                "Supply an explicit UTC date using --date YYYY-MM-DD.",
            )
        })
}

#[derive(Clone)]
struct SelectedBuild {
    version: String,
    reason: Option<String>,
}

fn build_candidate<'a>(
    path: &Path,
    changes: impl Iterator<Item = &'a str>,
    build: &BuildArgs,
    base: Option<&StableVersion>,
    state: &ReleaseState,
    tags: &[(String, String)],
) -> Result<Option<SelectedBuild>, Diagnostic> {
    let (Some(channel), Some(base), Some(target)) =
        (build.prerelease.as_ref(), base, state.target.as_ref())
    else {
        return Ok(None);
    };
    let mut reason = None;
    let version = match channel {
        BuildChannel::Candidate(channel) => {
            let previous = bumpthis_core::highest_candidate(base, channel, tags);
            let previous = if let Some((counter, commit)) = previous {
                let changed = bumpthis_git::changed_since_candidate(
                    path,
                    &target.id,
                    commit,
                    &changes.collect(),
                )?;
                reason = Some(if changed {
                    format!(
                        "Advance the {} counter from {counter} for changes since {commit}.",
                        channel.as_str()
                    )
                } else {
                    format!(
                        "Reuse the {} counter {counter} from {commit} because its inputs are unchanged.",
                        channel.as_str()
                    )
                });
                Some((counter, changed))
            } else {
                reason = Some(format!("First {} candidate for {base}.", channel.as_str()));
                None
            };
            bumpthis_core::candidate_version(base, channel, previous)
        }
        BuildChannel::Snapshot => bumpthis_core::snapshot(base, &target.id),
        BuildChannel::Nightly => target_date(state, build.date)?.nightly(base, &target.id, tags),
    };
    Ok(Some(SelectedBuild { version, reason }))
}

pub(crate) fn change_files(
    path: &Path,
    config: &Config,
    revision: Option<&str>,
) -> Result<bumpthis_config::changesets::ChangeHistory, Diagnostic> {
    revision
        .map(|id| bumpthis_config::changesets::read(path, id, config))
        .transpose()
        .map(Option::unwrap_or_default)
}

pub fn score_range(
    state: &ReleaseState,
    config: &Config,
    component: Option<&Component>,
    current: &StableVersion,
    files: &bumpthis_config::changesets::ChangeHistory,
) -> Result<(BumpReport<String>, overrides::Overrides), Diagnostic> {
    let mut report =
        crate::commit_rules::score(state, current.stage(), config.rules_for(component), config)?;
    let overrides =
        overrides::Overrides::apply(state, &mut report, config, component, current, files)?;
    Ok((report, overrides))
}

impl Prediction {
    fn check_api_minimum(
        &mut self,
        path: &Path,
        config: &Config,
        component: Option<&Component>,
        build: &BuildArgs,
    ) -> Result<(), Diagnostic> {
        if build.check_api && component.map_or(config.api_minimum, |c| c.api_minimum) {
            let evidence = crate::api_check::measure(path, self, config, component)?;
            if evidence.required > self.bump {
                if self.overrides.forced.is_some() {
                    return Err(evidence.invalid_override());
                }
                self.bump = evidence.required;
                self.version = StableVersion::next_release(
                    self.baseline.as_ref(),
                    config.initial_version_for(component),
                    self.bump,
                );
            }
            self.api_evidence = Some(evidence);
        }
        Ok(())
    }

    pub fn from_state(
        state: ReleaseState,
        config: &Config,
        component: Option<&Component>,
        build: &BuildArgs,
        family: Option<&StableVersion>,
        files: &bumpthis_config::changesets::ChangeHistory,
    ) -> Result<Self, Diagnostic> {
        let baseline = family
            .or(state.last_release.as_ref().map(|r| &r.version))
            .cloned();
        let current = baseline.clone().unwrap_or_else(|| {
            StableVersion::parse(state.current_version()).expect("validated release version")
        });
        let (report, overrides) = score_range(&state, config, component, &current, files)?;
        if let (Some(forced), Some(highest)) = (&overrides.forced, family)
            && !forced.version.precedence(highest).is_gt()
        {
            return Err(Diagnostic::new(
                "release.invalid_override",
                format!(
                    "Release-As {} from {} must be higher than {highest}, the highest release in the version family.",
                    forced.version, forced.source
                ),
                "Use a stable version higher than every release in the family.",
            ));
        }
        let version = StableVersion::next_release(
            baseline.as_ref(),
            config.initial_version_for(component),
            report.bump,
        );
        let scheme = component.map_or(config.version_scheme, |c| c.version_scheme);
        let (version, bump) = if let Some(forced) = &overrides.forced {
            (
                Some(forced.version.clone()),
                current.bump_to(&forced.version),
            )
        } else {
            (
                version_for_scheme(version, &state, scheme, build.date)?,
                report.bump,
            )
        };
        let changelog = component.map_or_else(
            || config.changelog.clone(),
            |c| c.changelog.inherit(&config.changelog),
        );
        let note_date = changelog
            .changelog_date_format
            .as_deref()
            .and_then(|format| {
                let date = build
                    .date
                    .map(|d| d.to_string())
                    .or_else(|| state.target.as_ref().map(|t| t.utc_date.clone()))?;
                Some(bumpthis_config::changelog::format_date(&date, format))
            })
            .transpose()?;
        Ok(Self {
            api_evidence: None,
            overrides,
            note_date,
            note_links: None,
            changelog,
            candidate: None,
            deciding_member: None,
            dependency_paths: Vec::new(),
            updated_dependencies: Vec::new(),
            detection: Vec::new(),
            state,
            baseline,
            bump,
            report,
            version,
        })
    }

    fn candidate_changes<'a>(
        &'a self,
        upstream: Option<&'a BTreeSet<String>>,
    ) -> impl Iterator<Item = &'a str> {
        self.state
            .commits
            .iter()
            .filter(|c| {
                if bumpthis_core::overrides::trailer(&c.message, "Bumpthis-Corrects").is_some() {
                    return self.state.corrections.contributing_sources.contains(&c.id);
                }
                self.overrides.replacements.contains_key(&c.id)
                    || bumpthis_core::overrides::trailer(&c.message, "Release-As").is_some()
                    || !matches!(
                        c.kind,
                        bumpthis_git::CommitKind::Merge {
                            resolution_change: false
                        }
                    )
            })
            .map(|c| c.id.as_str())
            .chain(self.overrides.change_inputs.iter().map(String::as_str))
            // The checker builds the whole snapshot. Its inputs may live outside
            // this component, for example a shared file loaded with include!().
            .chain(self.api_evidence.iter().map(|api| api.checked.as_str()))
            .chain(upstream.into_iter().flatten().map(String::as_str))
    }

    fn effective_build(&self, requested: &BuildArgs) -> BuildArgs {
        BuildArgs {
            check_api: requested.check_api,
            prerelease: requested
                .prerelease
                .clone()
                .or_else(|| self.overrides.channel.clone().map(BuildChannel::Candidate)),
            date: requested.date,
        }
    }

    fn select_build(
        &mut self,
        path: &Path,
        build: &BuildArgs,
        upstream: Option<&BTreeSet<String>>,
    ) -> Result<(), Diagnostic> {
        self.candidate = build_candidate(
            path,
            self.candidate_changes(upstream),
            &self.effective_build(build),
            self.version.as_ref(),
            &self.state,
            &self.state.version_tags,
        )?;
        Ok(())
    }

    pub fn candidate_reason(&self) -> Option<&str> {
        self.candidate.as_ref()?.reason.as_deref()
    }

    pub fn version_text(&self) -> Option<&str> {
        self.candidate
            .as_ref()
            .map(|b| b.version.as_str())
            .or_else(|| self.version.as_ref().map(StableVersion::as_str))
    }

    pub fn check_line(&self, line: Option<&VersionLine>) -> Result<(), Diagnostic> {
        if let (Some(line), Some(next)) = (line, &self.version)
            && !line.contains(next)
        {
            let deciding = self
                .report
                .commits
                .iter()
                .find(|commit| commit.bump == self.bump);
            let diagnostic = Diagnostic::new(
                "release.out_of_line",
                format!(
                    "Release blocked: the {} bump would move {} to {next}, outside {line}.",
                    self.bump,
                    self.state.current_version()
                ),
                "Move the out-of-line change to a branch that supports its release.",
            );
            return Err(match deciding {
                Some(commit) => diagnostic.at(Location::Commit(commit.id.clone())),
                None => diagnostic,
            });
        }
        Ok(())
    }

    pub fn json_summary(&self) -> serde_json::Value {
        let mut summary = serde_json::json!({
            "currentVersion": self.state.current_version(),
            "nextVersion": self.version_text(),
            "pending": self.version.is_some(),
            "bump": self.bump.to_string(),
        });
        if let Some(api) = &self.api_evidence {
            summary["apiCheck"] = api.json();
        }
        if !self.overrides.evidence.is_empty() {
            summary["overrides"] = serde_json::json!(self.overrides.evidence);
        }
        summary
    }

    pub fn print_summary(&self) {
        match self.version_text() {
            Some(version) => println!("{version} ({})", self.bump),
            None => println!("No release pending."),
        }
        if let Some(api) = &self.api_evidence {
            println!("{api}");
        }
        for entry in &self.overrides.evidence {
            println!("{entry}");
        }
    }
}
