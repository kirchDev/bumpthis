use bumpthis_config::{Component, Config};
use bumpthis_core::{BumpReport, Diagnostic, Location};
use bumpthis_git::{ReleaseState, StableVersion, VersionLine};

use crate::repository::{RepositoryArgs, report_import};

pub fn predict(args: RepositoryArgs, command: &str) -> Result<Prediction, Diagnostic> {
    let preview = bumpthis_config::load_preview_from(&args.path, args.config_source.as_deref())?;
    let line = args.maintenance.resolve(&args.path, &preview.config)?;
    report_import(&preview.config, args.component.as_deref())?;
    let (format, component) = args.select(&preview.config, command)?;
    let state = args.selected_history(&preview.config, &format, component, line.as_ref())?;
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    let mut prediction = Prediction::from_state(state, &preview.config, component);
    prediction.detection = preview.config.detection;
    prediction.check_line(line.as_ref())?;
    Ok(prediction)
}

pub struct Prediction {
    pub detection: Vec<String>,
    pub state: ReleaseState,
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
            detection: Vec::new(),
            state,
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
                .find(|commit| commit.bump == self.report.bump)
                .expect("a release bump has a deciding commit");
            return Err(Diagnostic::new(
                "release.out_of_line",
                format!(
                    "Release blocked: the {} bump would move {} to {next}, outside {line}.",
                    self.report.bump,
                    self.state.current_version()
                ),
                "Move the out-of-line change to a branch that supports its release.",
            )
            .at(Location::Commit(deciding.id.clone())));
        }
        Ok(())
    }

    pub fn json_summary(&self) -> serde_json::Value {
        serde_json::json!({
            "currentVersion": self.state.current_version(),
            "nextVersion": self.version.as_ref().map(StableVersion::as_str),
            "pending": self.version.is_some(),
            "bump": self.report.bump.to_string(),
        })
    }

    pub fn print_summary(&self) {
        match &self.version {
            Some(version) => println!("{version} ({})", self.report.bump),
            None => println!("No release pending."),
        }
    }
}
