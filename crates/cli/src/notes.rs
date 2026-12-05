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
            enrich(
                &hub,
                &mut prediction.state,
                prediction.changelog.changelog_authors == Some(true),
            );
        }
        Ok(prediction)
    }
}

pub(super) fn github(path: &Path) -> Option<GitHub> {
    let token = Token::from_env("github.com").ok()?;
    let repository = Repository::from_git(path, None).ok()?;
    GitHub::new(repository, None, token).ok()
}

fn enrich(hub: &GitHub, state: &mut ReleaseState, credit: bool) {
    let mut associations = HashMap::new();
    for commit in &mut state.commits {
        let Ok(id) = ObjectId::new(&commit.id) else {
            continue;
        };
        match hub.merged_pull_details(&id) {
            Ok(Some(pull)) => {
                state
                    .pull_requests
                    .set_details(pull.number, pull.body, pull.login);
                associations.insert(commit.id.clone(), (pull.number, pull.title));
            }
            Ok(None) if credit => {
                if let Ok(Some(login)) = hub.commit_author_login(&id) {
                    commit.author = format!("@{login}");
                }
            }
            Ok(None) | Err(Error::Http(404)) => {}
            Err(_) => break,
        }
    }
    state.pull_requests.refine(&state.commits, associations);
}
