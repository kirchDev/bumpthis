//! Optional GitHub reads for the CLI. MCP and default CLI previews use Git alone.
use std::{collections::HashMap, path::Path};

use bumpthis_core::Diagnostic;
use bumpthis_forge::{Error, GitHub, ObjectId, Repository, Token};
use bumpthis_git::ReleaseState;

use crate::prediction::{self, ForecastArgs, Prediction};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    forecast: ForecastArgs,
    /// Refine PR identities and titles with GitHub (GITHUB_TOKEN or GH_TOKEN).
    #[arg(long)]
    github: bool,
}

impl Args {
    pub fn predict(self, command: &str) -> Result<Prediction, Diagnostic> {
        let path = self.github.then(|| self.forecast.repository.path.clone());
        let mut prediction = prediction::predict(self.forecast, command)?;
        if let Some(path) = path
            && let Some(hub) = github(&path)
        {
            enrich(&hub, &mut prediction.state);
        }
        Ok(prediction)
    }
}

pub(super) fn github(path: &Path) -> Option<GitHub> {
    let token = Token::from_env("github.com").ok()?;
    let repository = Repository::from_git(path, None).ok()?;
    GitHub::new(repository, None, token).ok()
}

fn enrich(hub: &GitHub, state: &mut ReleaseState) {
    let mut associations = HashMap::new();
    for commit in &state.commits {
        let Ok(id) = ObjectId::new(&commit.id) else {
            continue;
        };
        match hub.merged_pull_for_commit(&id) {
            Ok(Some((number, title))) => {
                associations.insert(commit.id.clone(), (number, title));
            }
            Ok(None) | Err(Error::Http(404)) => {}
            Err(_) => break,
        }
    }
    state.pull_requests.refine(&state.commits, associations);
}
