use bumpthis_config::Config;
use bumpthis_core::{BumpReport, Diagnostic};
use bumpthis_git::{ReleaseState, StableVersion};

use crate::repository::RepositoryArgs;

pub fn predict(args: RepositoryArgs, command: &str) -> Result<Prediction, Diagnostic> {
    let preview = bumpthis_config::load_preview(&args.path)?;
    let state = args.history(&preview.config, command)?;
    if let Some(notice) = preview.notice() {
        eprintln!("{notice}");
    }
    Ok(Prediction::from_state(state, &preview.config))
}

pub struct Prediction {
    pub state: ReleaseState,
    pub report: BumpReport<String>,
    pub version: Option<StableVersion>,
}

impl Prediction {
    pub fn from_state(state: ReleaseState, config: &Config) -> Self {
        let current =
            StableVersion::parse(state.current_version()).expect("validated release version");
        let report = state.bump(current.stage(), &config.rules);
        let version = state.next_version(
            current.bumped(report.bump),
            Some(config.initial_version.clone()),
        );
        Self {
            state,
            report,
            version,
        }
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
