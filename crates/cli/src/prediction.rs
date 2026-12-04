use bumpthis_config::{Component, Config};
use bumpthis_core::{Bump, BumpReport, Diagnostic, Location};
use bumpthis_git::{
    ReleaseState, StableVersion, TagFormat, VersionLine, read_release_state_in_line,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::repository::{RepositoryArgs, component_history, report_import};

pub fn predict(args: RepositoryArgs, command: &str) -> Result<Prediction, Diagnostic> {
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
) -> Result<Prediction, Diagnostic> {
    if !config.dependencies.is_empty() {
        let name = args
            .component
            .as_ref()
            .or_else(|| config.components.keys().next())
            .expect("validated component selection");
        let (mut predictions, _) =
            component_predictions(&args.path, config, line, explain.then_some(name))?;
        return Ok(predictions.remove(name).expect("configured component"));
    }
    let state = args.selected_history(config, format, component, line)?;
    Ok(Prediction::from_state(state, config, component))
}

type ComponentPredictions = (BTreeMap<String, Prediction>, BTreeSet<PathBuf>);

pub fn component_predictions(
    path: &Path,
    config: &Config,
    line: Option<&VersionLine>,
    explain: Option<&str>,
) -> Result<ComponentPredictions, Diagnostic> {
    let mut predictions = BTreeMap::new();
    if config.components.is_empty() {
        let format = TagFormat::for_component(None, Some(&config.tag_template))?;
        let state = read_release_state_in_line(path, &format, line)?;
        predictions.insert(".".into(), Prediction::from_state(state, config, None));
        return Ok((predictions, BTreeSet::new()));
    }
    let mut history = component_history(path, config)?;
    for (name, settings) in &config.components {
        let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
        let state = history.read_in_line(&format, &settings.path, line)?;
        predictions.insert(
            name.clone(),
            Prediction::from_state(state, config, Some(settings)),
        );
    }
    if !config.dependencies.is_empty() {
        let direct = predictions
            .iter()
            .filter(|(_, p)| p.report.bump != Bump::None)
            .map(|(name, _)| name.clone())
            .collect();
        let pending = bumpthis_core::pending_components(&config.dependencies, &direct);
        if let Some(name) = explain {
            predictions
                .get_mut(name)
                .expect("configured component")
                .dependency_paths =
                bumpthis_core::dependency_paths(name, &config.dependencies, &direct, &pending);
        }
        for name in pending.difference(&direct) {
            let prediction = predictions.get_mut(name).expect("known dependent");
            prediction.bump = Bump::Patch;
            prediction.version = StableVersion::next_release(
                prediction.state.last_release.as_ref().map(|r| &r.version),
                &config.initial_version,
                Bump::Patch,
            );
        }
    }
    Ok((predictions, history.unassigned().clone()))
}

pub struct Prediction {
    pub dependency_paths: Vec<Vec<String>>,
    pub detection: Vec<String>,
    pub state: ReleaseState,
    pub bump: Bump,
    pub report: BumpReport<String>,
    pub version: Option<StableVersion>,
}

impl Prediction {
    pub fn from_state(state: ReleaseState, config: &Config, component: Option<&Component>) -> Self {
        let current =
            StableVersion::parse(state.current_version()).expect("validated release version");
        let report = state.bump(current.stage(), config.rules_for(component));
        let version = StableVersion::next_release(
            state.last_release.as_ref().map(|r| &r.version),
            &config.initial_version,
            report.bump,
        );
        Self {
            dependency_paths: Vec::new(),
            detection: Vec::new(),
            state,
            bump: report.bump,
            report,
            version,
        }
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
            "nextVersion": self.version.as_ref().map(StableVersion::as_str),
            "pending": self.version.is_some(),
            "bump": self.bump.to_string(),
        })
    }

    pub fn print_summary(&self) {
        match &self.version {
            Some(version) => println!("{version} ({})", self.bump),
            None => println!("No release pending."),
        }
    }
}
