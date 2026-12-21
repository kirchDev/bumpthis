pub mod linked;
mod overrides;

use bumpthis_config::{Component, Config};
use bumpthis_core::{
    BuildChannel, Bump, BumpReport, Diagnostic, Location, Prerelease, ReleaseContext,
    ReleaseScheme, ReleaseVersionError, UtcDate, VersionScheme,
};
use bumpthis_git::{
    ReleaseState, StableVersion, TagFormat, VersionLine, read_release_state_for_scheme,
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
    if command != "explain" {
        prediction
            .ignored_tag_warnings()
            .for_each(crate::lint::print_warning);
    }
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
    if command == "explain" {
        let name = component.map_or(".", |c| c.name.as_str());
        if let Some(target) = &prediction.state.target
            && prediction.version_text().is_some()
        {
            prediction.skipped_dependency_updates = preview
                .config
                .dependency_update_exclusions
                .explain(&args.path, &target.id, &preview.config, name)?;
        }
        prediction.version_targets = crate::version_targets::assess_prediction(
            &args.path,
            &preview.config,
            name,
            &prediction,
        )?;
    }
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
    prediction.check_stable_tag(
        &args.path,
        config,
        component.map_or(".", |c| c.name.as_str()),
    )?;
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
        let state = read_release_state_for_scheme(path, &format, line, config.version_scheme)?;
        return Ok((BTreeMap::from([(".", state)]), BTreeSet::new()));
    }
    let mut history = component_history(path, config)?;
    let mut states = BTreeMap::new();
    for (name, settings) in &config.components {
        let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
        states.insert(
            name.as_str(),
            history.read_with_scheme(
                &format,
                Some(&settings.path),
                line,
                None,
                settings.version_scheme,
            )?,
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
            prediction.version = predict_version(
                prediction.release_scheme(),
                Bump::Patch,
                prediction.baseline.as_ref(),
                config.initial_version_for(config.components.get(name)),
                &prediction.state,
                ReleaseContext {
                    date: build.date,
                    tags: &prediction.state.version_tags,
                },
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
    for (name, prediction) in predictions.iter() {
        prediction.check_stable_tag(path, config, name)?;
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

pub(crate) fn check_calendar_tag(
    path: &Path,
    config: &Config,
    name: &str,
    version: &StableVersion,
) -> Result<(), Diagnostic> {
    let component = config.components.get(name);
    let pattern = component.map_or_else(
        || config.calver_pattern.unwrap_or_default(),
        |c| c.calver_pattern,
    );
    if pattern.has_counter()
        || crate::repository::version_scheme(config, component) != VersionScheme::CalVer
    {
        return Ok(());
    }
    let template = component.map_or(&config.tag_template, |c| &c.tag_template);
    let tag =
        TagFormat::for_component(component.map(|_| name), Some(template))?.tag(version.as_str());
    if bumpthis_git::tag_exists(path, &tag)? {
        return Err(Diagnostic::new(
            "release.calver_tag_occupied",
            format!("CalVer version {version} for period {version} would reuse tag '{tag}'."),
            "Wait for the next period or add a counter to calver-pattern.",
        ));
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
    pub note_pulls: Option<bumpthis_git::PullRequests>,
    pub integration_branches: Vec<String>,
    pub changelog: bumpthis_core::changelog::ChangelogOptions,
    pub deciding_member: Option<String>,
    pub dependency_paths: Vec<Vec<String>>,
    /// Components this one depends on that release with it, with their next versions.
    pub updated_dependencies: Vec<(String, String)>,
    pub detection: Vec<String>,
    pub version_targets: Vec<bumpthis_core::TargetVersion>,
    pub skipped_dependency_updates: Vec<bumpthis_config::version_files::SkippedDependencyUpdate>,
    pub state: ReleaseState,
    /// The version the bump applies to: the component's last release, or the
    /// highest release in its version family.
    pub baseline: Option<StableVersion>,
    pub bump: Bump,
    pub report: BumpReport<String>,
    pub version: Option<StableVersion>,
    pub(crate) scheme: VersionScheme,
    calver_pattern: bumpthis_core::CalVerPattern,
    candidate: Option<SelectedBuild>,
}

pub(crate) fn predict_version(
    scheme: &dyn ReleaseScheme,
    bump: Bump,
    baseline: Option<&StableVersion>,
    initial: &StableVersion,
    state: &ReleaseState,
    mut context: ReleaseContext<'_>,
) -> Result<Option<StableVersion>, Diagnostic> {
    if bump != Bump::None && scheme.needs_date() {
        context.date = Some(target_date(state, context.date)?);
    }
    scheme
        .next_release(bump, baseline, initial, context)
        .map_err(|err| match err {
            ReleaseVersionError::MissingDate => missing_target_date(),
            ReleaseVersionError::ShortYear(date) => Diagnostic::new(
                "release.invalid_date",
                format!("The UTC date {date} has an effective year before 2000 for the YY token."),
                "Use YYYY or supply a UTC date in a year or ISO week-year of 2000 or later.",
            ),
        })
}

fn target_date(state: &ReleaseState, date: Option<UtcDate>) -> Result<UtcDate, Diagnostic> {
    date.or_else(|| state.target.as_ref()?.utc_date.parse().ok())
        .ok_or_else(missing_target_date)
}

fn missing_target_date() -> Diagnostic {
    Diagnostic::new(
        "release.missing_date",
        "The target has no usable UTC committer date.",
        "Supply an explicit UTC date using --date YYYY-MM-DD.",
    )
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
    scheme: &dyn ReleaseScheme,
) -> Result<Option<SelectedBuild>, Diagnostic> {
    if let Some(channel) = &build.prerelease {
        scheme.validate_prerelease(channel, base)?;
    }
    let (Some(channel), Some(base), Some(target)) =
        (build.prerelease.as_ref(), base, state.target.as_ref())
    else {
        return Ok(None);
    };
    let mut reason = None;
    let prerelease = match channel {
        BuildChannel::Candidate(channel) => {
            let previous = scheme.highest_candidate(base, channel, tags);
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
            Prerelease::Candidate { channel, previous }
        }
        BuildChannel::Snapshot => Prerelease::Snapshot { target: &target.id },
        BuildChannel::Nightly => Prerelease::Nightly {
            date: target_date(state, build.date)?,
            target: &target.id,
            tags,
        },
    };
    let version = scheme.prerelease(base, prerelease);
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
    let scheme = crate::repository::version_scheme(config, component).implementation();
    let stage = scheme.stage(current);
    let mut report = crate::commit_rules::score(state, stage, config.rules_for(component), config)?;
    let overrides =
        overrides::Overrides::apply(state, &mut report, config, component, stage, files)?;
    Ok((report, overrides))
}

impl Prediction {
    pub(crate) fn release_scheme(&self) -> &dyn ReleaseScheme {
        self.scheme.with_pattern(&self.calver_pattern)
    }

    fn check_stable_tag(&self, path: &Path, config: &Config, name: &str) -> Result<(), Diagnostic> {
        if self.candidate.is_none()
            && let Some(version) = &self.version
        {
            check_calendar_tag(path, config, name, version)?;
        }
        Ok(())
    }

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
                self.version = predict_version(
                    self.release_scheme(),
                    self.bump,
                    self.baseline.as_ref(),
                    config.initial_version_for(component),
                    &self.state,
                    ReleaseContext {
                        date: build.date,
                        tags: &self.state.version_tags,
                    },
                )?;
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
        let scheme = crate::repository::version_scheme(config, component);
        let implementation = config.release_scheme(component);
        let current = baseline
            .as_ref()
            .unwrap_or_else(|| state.current_stable_version());
        let (report, overrides) = score_range(&state, config, component, current, files)?;
        if matches!(scheme, VersionScheme::FourPart | VersionScheme::Sequential) {
            if let Some(channel) = &build.prerelease {
                implementation.validate_prerelease(channel, None)?;
            } else if let Some(channel) = &overrides.channel {
                implementation
                    .validate_prerelease(&BuildChannel::Candidate(channel.clone()), None)?;
            }
        }
        if let (Some(forced), Some(highest)) = (&overrides.forced, family)
            && !implementation.compare(&forced.version, highest).is_gt()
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
        let (version, bump) = if let Some(forced) = &overrides.forced {
            implementation.validate_release_as(&forced.version, baseline.as_ref())?;
            (
                Some(forced.version.clone()),
                implementation.bump_to(current, &forced.version),
            )
        } else {
            (
                predict_version(
                    implementation,
                    report.bump,
                    baseline.as_ref(),
                    config.initial_version_for(component),
                    &state,
                    ReleaseContext {
                        date: build.date,
                        tags: &state.version_tags,
                    },
                )?,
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
        let note_pulls = state
            .pull_requests
            .for_release_notes(&config.integration_branches, []);
        Ok(Self {
            api_evidence: None,
            overrides,
            note_date,
            note_links: None,
            note_pulls,
            integration_branches: config.integration_branches.clone(),
            changelog,
            candidate: None,
            deciding_member: None,
            dependency_paths: Vec::new(),
            updated_dependencies: Vec::new(),
            detection: Vec::new(),
            version_targets: Vec::new(),
            skipped_dependency_updates: Vec::new(),
            state,
            baseline,
            bump,
            report,
            version,
            scheme,
            calver_pattern: component.map_or_else(
                || config.calver_pattern.unwrap_or_default(),
                |component| component.calver_pattern,
            ),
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
            self.release_scheme(),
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
            .or_else(|| {
                self.version
                    .as_ref()
                    .map(|version| self.release_scheme().version_text(version))
            })
    }

    pub fn check_line(&self, line: Option<&VersionLine>) -> Result<(), Diagnostic> {
        if let (Some(line), Some(next)) = (line, &self.version)
            && !line.contains_with(next, self.release_scheme())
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
        if self.ignored_tag_warnings().next().is_some() {
            summary["ignoredTags"] = serde_json::json!(self.state.ignored_tags);
        }
        summary
    }

    pub(crate) fn ignored_tag_warnings(&self) -> impl Iterator<Item = &Diagnostic> {
        self.state
            .ignored_tags
            .iter()
            .filter(|_| self.scheme != VersionScheme::FourPart)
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
