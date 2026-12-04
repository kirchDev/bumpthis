pub mod linked;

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

#[derive(clap::Args, Default)]
pub struct BuildArgs {
    /// Generate a pre-release build for the predicted base version.
    #[arg(long, value_name = "nightly|snapshot")]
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
    let args = request.repository;
    let preview = bumpthis_config::load_preview_from(&args.path, args.config_source.as_deref())?;
    let line = args.maintenance.resolve(&args.path, &preview.config)?;
    report_import(&preview.config, args.component.as_deref())?;
    let (format, component) = args.select(&preview.config, command)?;
    let mut prediction = selected_prediction(
        &args,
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
    prediction.detection = preview.config.detection;
    prediction.check_line(line.as_ref())?;
    Ok(prediction)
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
    if !config.linked_groups.is_empty() || !config.dependencies.is_empty() {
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
    let mut prediction = Prediction::from_state(state, config, component, build)?;
    prediction.select_build(build)?;
    Ok(prediction)
}

type ComponentPredictions = (BTreeMap<String, Prediction>, BTreeSet<PathBuf>);

pub fn component_predictions(
    path: &Path,
    config: &Config,
    line: Option<&VersionLine>,
    explain: Option<&str>,
    build: &BuildArgs,
) -> Result<ComponentPredictions, Diagnostic> {
    let mut predictions = BTreeMap::new();
    if config.components.is_empty() {
        let format = TagFormat::for_component(None, Some(&config.tag_template))?;
        let state = read_release_state_in_line(path, &format, line)?;
        let mut prediction = Prediction::from_state(state, config, None, build)?;
        prediction.select_build(build)?;
        predictions.insert(".".into(), prediction);
        return Ok((predictions, BTreeSet::new()));
    }
    let mut history = component_history(path, config)?;
    for (name, settings) in &config.components {
        let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
        let state = history.read_in_line(&format, &settings.path, line)?;
        predictions.insert(
            name.clone(),
            Prediction::from_state(state, config, Some(settings), build)?,
        );
    }
    if !config.dependencies.is_empty() {
        let mut direct = predictions
            .iter()
            .filter(|(_, p)| p.report.bump != Bump::None)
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
                prediction.state.last_release.as_ref().map(|r| &r.version),
                &config.initial_version,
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
    linked::apply(config, &mut predictions, build)?;
    for prediction in predictions
        .values_mut()
        .filter(|p| p.deciding_member.is_none())
    {
        prediction.select_build(build)?;
    }
    Ok((predictions, history.unassigned().clone()))
}

pub struct Prediction {
    pub deciding_member: Option<String>,
    pub dependency_paths: Vec<Vec<String>>,
    pub detection: Vec<String>,
    pub state: ReleaseState,
    pub bump: Bump,
    pub report: BumpReport<String>,
    pub version: Option<StableVersion>,
    candidate: Option<String>,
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

fn build_candidate(
    build: &BuildArgs,
    base: Option<&StableVersion>,
    state: &ReleaseState,
    tags: &[(String, String)],
) -> Result<Option<String>, Diagnostic> {
    let (Some(channel), Some(base), Some(target)) = (build.prerelease, base, state.target.as_ref())
    else {
        return Ok(None);
    };
    Ok(Some(match channel {
        BuildChannel::Snapshot => bumpthis_core::snapshot(base, &target.id),
        BuildChannel::Nightly => target_date(state, build.date)?.nightly(base, &target.id, tags),
    }))
}

impl Prediction {
    pub fn from_state(
        state: ReleaseState,
        config: &Config,
        component: Option<&Component>,
        build: &BuildArgs,
    ) -> Result<Self, Diagnostic> {
        let current =
            StableVersion::parse(state.current_version()).expect("validated release version");
        let report = state.bump(current.stage(), config.rules_for(component));
        let version = StableVersion::next_release(
            state.last_release.as_ref().map(|r| &r.version),
            &config.initial_version,
            report.bump,
        );
        let scheme = component.map_or(config.version_scheme, |c| c.version_scheme);
        let version = version_for_scheme(version, &state, scheme, build.date)?;
        Ok(Self {
            candidate: None,
            deciding_member: None,
            dependency_paths: Vec::new(),
            detection: Vec::new(),
            state,
            bump: report.bump,
            report,
            version,
        })
    }

    fn select_build(&mut self, build: &BuildArgs) -> Result<(), Diagnostic> {
        self.candidate = build_candidate(
            build,
            self.version.as_ref(),
            &self.state,
            &self.state.version_tags,
        )?;
        Ok(())
    }

    pub fn version_text(&self) -> Option<&str> {
        self.candidate
            .as_deref()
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
        serde_json::json!({
            "currentVersion": self.state.current_version(),
            "nextVersion": self.version_text(),
            "pending": self.version.is_some(),
            "bump": self.bump.to_string(),
        })
    }

    pub fn print_summary(&self) {
        match self.version_text() {
            Some(version) => println!("{version} ({})", self.bump),
            None => println!("No release pending."),
        }
    }
}
