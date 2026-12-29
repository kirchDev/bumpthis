//! Optional GitHub reads for the CLI. MCP and default CLI previews use Git alone.
use std::{collections::HashMap, path::Path};

use bumpthis_core::Diagnostic;
use bumpthis_forge::{CommitPull, Error, GitHub, ObjectId, Repository, Token};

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
            enrich(&hub, &mut prediction, command == "changelog");
        }
        Ok(prediction)
    }
}

pub(super) fn github(path: &Path) -> Option<GitHub> {
    let token = Token::from_env("github.com").ok()?;
    let repository = Repository::from_git(path, None).ok()?;
    GitHub::new(repository, None, token).ok()
}

fn enrich(hub: &GitHub, prediction: &mut Prediction, release_notes: bool) {
    let credit = prediction.changelog.changelog_authors == Some(true);
    let state = &mut prediction.state;
    let mut associations = HashMap::new();
    let mut pulls = HashMap::new();
    let mut lookup_available = true;
    for commit in &mut state.commits {
        let Ok(id) = ObjectId::new(&commit.id) else {
            continue;
        };
        match hub.merged_commit_pulls(&id) {
            Ok(found) => {
                if let [pull] = found.as_slice() {
                    state.pull_requests.set_details(
                        pull.number,
                        pull.body.clone(),
                        pull.login.clone(),
                    );
                    associations.insert(commit.id.clone(), (pull.number, pull.title.clone()));
                } else if credit && let Ok(Some(login)) = hub.commit_author_login(&id) {
                    commit.author = format!("@{login}");
                }
                pulls.insert(commit.id.clone(), found);
            }
            Err(Error::Http(404)) => {}
            Err(_) => {
                lookup_available = false;
                break;
            }
        }
    }
    if release_notes && !prediction.integration_branches.is_empty() {
        if lookup_available {
            collect_pulls(
                hub,
                prediction.state.pull_requests.merge_commits(),
                &mut pulls,
            );
        }
        apply_note_associations(hub, prediction, &pulls, &mut HashMap::new());
        if credit && let Some(notes) = &prediction.note_pulls {
            for commit in &mut prediction.state.commits {
                if associations.contains_key(&commit.id)
                    && !notes.is_promotion_merge(&commit.id)
                    && notes
                        .entry(&commit.id)
                        .is_some_and(|(number, _)| notes.is_promotion_number(number))
                    && let Ok(id) = ObjectId::new(&commit.id)
                    && let Ok(Some(login)) = hub.commit_author_login(&id)
                {
                    commit.author = format!("@{login}");
                }
            }
        }
    }
    prediction
        .state
        .pull_requests
        .refine(&prediction.state.commits, associations);
}

pub(super) fn enrich_managed<'a>(
    hub: &GitHub,
    predictions: impl IntoIterator<Item = &'a mut Prediction>,
) {
    let mut pulls = HashMap::new();
    let mut merges = HashMap::new();
    let mut lookup_available = true;
    for prediction in predictions {
        if prediction.integration_branches.is_empty()
            || prediction.version_text().is_none()
            || prediction
                .state
                .pull_requests
                .merge_commits()
                .next()
                .is_none()
        {
            continue;
        }
        if lookup_available {
            lookup_available = collect_pulls(
                hub,
                prediction.state.pull_requests.merge_commits(),
                &mut pulls,
            );
        }
        apply_note_associations(hub, prediction, &pulls, &mut merges);
        if lookup_available && let Some(notes) = &prediction.note_pulls {
            let promoted = prediction.state.commits.iter().filter_map(|commit| {
                let (number, _) = notes.entry(&commit.id)?;
                notes
                    .is_promotion_number(number)
                    .then_some(commit.id.as_str())
            });
            lookup_available = collect_pulls(hub, promoted, &mut pulls);
            apply_note_associations(hub, prediction, &pulls, &mut merges);
        }
    }
}

fn collect_pulls<'a>(
    hub: &GitHub,
    ids: impl IntoIterator<Item = &'a str>,
    pulls: &mut HashMap<String, Vec<CommitPull>>,
) -> bool {
    for id in ids {
        if pulls.contains_key(id) {
            continue;
        }
        let Ok(object) = ObjectId::new(id) else {
            continue;
        };
        let found = match hub.merged_commit_pulls(&object) {
            Ok(found) => found,
            Err(Error::Http(404)) => Vec::new(),
            Err(_) => return false,
        };
        pulls.insert(id.to_owned(), found);
    }
    true
}

fn apply_note_associations(
    hub: &GitHub,
    prediction: &mut Prediction,
    pulls: &HashMap<String, Vec<CommitPull>>,
    merges: &mut HashMap<u64, Option<ObjectId>>,
) {
    let offline = &prediction.state.pull_requests;
    // REST associations also list the commits inside a promotion. Only look
    // up its merge OID once, even when it contains many other pull requests.
    for pull in offline
        .merge_commits()
        .filter_map(|id| pulls.get(id))
        .flatten()
    {
        if pull.merge_commit_sha.is_none()
            && pull
                .head_ref
                .as_ref()
                .is_some_and(|head| prediction.integration_branches.contains(head))
        {
            merges
                .entry(pull.number)
                .or_insert_with(|| hub.merge_commit(pull.number).ok());
        }
    }
    let heads = pulls
        .iter()
        .flat_map(|(id, found)| found.iter().map(move |pull| (id, pull)))
        .filter_map(|(id, pull)| {
            let merge = pull
                .merge_commit_sha
                .as_deref()
                .or_else(|| merges.get(&pull.number)?.as_ref().map(ObjectId::as_str))
                .or_else(|| {
                    offline
                        .entry(id)
                        .is_some_and(|(number, _)| number == pull.number)
                        .then_some(id.as_str())
                })?;
            Some((merge, pull.number, pull.head_ref.as_deref()?))
        });
    prediction.note_pulls = offline.for_release_notes(&prediction.integration_branches, heads);
    let Some(notes) = &mut prediction.note_pulls else {
        return;
    };
    let mut associations = HashMap::new();
    for (id, found) in pulls {
        if !offline.pending(id) || notes.is_promotion_merge(id) {
            continue;
        }
        let mut independent = found
            .iter()
            .filter(|pull| !notes.is_promotion_number(pull.number));
        if let (Some(pull), None) = (independent.next(), independent.next()) {
            notes.set_details(pull.number, pull.body.clone(), pull.login.clone());
            associations.insert(id.clone(), (pull.number, pull.title.clone()));
        }
    }
    notes.refine_release_notes(associations);
}
