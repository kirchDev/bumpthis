use bumpthis_core::{
    Diagnostic,
    changelog::{Changelog, EntryDetails, IssueLink, configured_changelog},
};
use serde_json::{Value, json};

use crate::{
    output,
    prediction::{Prediction, predict},
    repository::RepositoryArgs,
};

use crate::release_pr::Provider;
use bumpthis_forge::Repository;
use std::collections::{BTreeSet, HashMap};

#[derive(Clone)]
pub struct LinkBase {
    commits: String,
    issues: String,
    provider: Provider,
}

impl LinkBase {
    pub fn from_remote(repo: Repository) -> Self {
        let host = repo.host().split(':').next().unwrap_or_default();
        let provider = if host.split('.').any(|label| label == "gitlab") {
            Provider::Gitlab
        } else if host == "bitbucket.org" {
            Provider::Bitbucket
        } else {
            Provider::Github
        };
        Self::new(&repo, provider)
    }

    pub fn new(repo: &Repository, provider: Provider) -> Self {
        let base = format!(
            "https://{repo}{}",
            if matches!(provider, Provider::Gitlab) {
                "/-"
            } else {
                ""
            }
        );
        let path = if matches!(provider, Provider::Bitbucket) {
            "commits"
        } else {
            "commit"
        };
        Self {
            commits: format!("{base}/{path}"),
            issues: format!("{base}/issues"),
            provider,
        }
    }
}

/// Read same-project issue numbers immediately following a closing keyword.
fn closing_issues(message: &str, provider: Provider) -> BTreeSet<u64> {
    let mut issues = BTreeSet::new();
    for (index, _) in message.match_indices('#') {
        let prefix = &message[..index];
        let before = prefix.trim_end_matches(char::is_whitespace);
        if prefix == before {
            continue;
        }
        let before = before.strip_suffix(':').unwrap_or(before);
        let keyword = before
            .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let closes = matches!(
            keyword.as_str(),
            "close"
                | "closes"
                | "closed"
                | "fix"
                | "fixes"
                | "fixed"
                | "resolve"
                | "resolves"
                | "resolved"
        );
        let extra = matches!(
            keyword.as_str(),
            "closing"
                | "fixing"
                | "resolving"
                | "implement"
                | "implements"
                | "implemented"
                | "implementing"
        );
        let bitbucket = matches!(provider, Provider::Bitbucket)
            && matches!(keyword.as_str(), "closing" | "fixing" | "resolving");
        if closes || matches!(provider, Provider::Gitlab) && extra || bitbucket {
            let reference = &message[index + 1..];
            let end = reference
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(reference.len());
            if !reference[end..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
                && let Ok(number) = reference[..end].parse::<u64>()
                && number != 0
            {
                issues.insert(number);
            }
        }
    }
    issues
}

#[derive(clap::Args)]
pub struct ChangelogArgs {
    #[command(flatten)]
    notes: crate::notes::Args,
    /// Send only the entries from this reviewed Markdown preview to the configured LLM.
    #[arg(long, value_name = "PREVIEW.md")]
    summarize: Option<std::path::PathBuf>,
}

pub(super) fn notes<'a>(
    prediction: &'a Prediction,
    heading: Option<&str>,
) -> Changelog<'a, String> {
    let pulls = &prediction.state.pull_requests;
    let overrides = &prediction.overrides;
    let report = overrides.rendered.as_ref().unwrap_or(&prediction.report);
    let options = &prediction.changelog;
    let commits: HashMap<_, _> = prediction
        .state
        .commits
        .iter()
        .map(|commit| (&commit.id, commit))
        .collect();
    let mut changelog = configured_changelog(
        heading,
        report,
        options,
        |id| {
            if overrides.replacements.contains_key(id) {
                None
            } else {
                pulls.entry(id)
            }
        },
        |id| {
            let Some(commit) = commits.get(id) else {
                return EntryDetails::default();
            };
            let mut details = EntryDetails {
                author: (options.changelog_authors == Some(true))
                    .then(|| pulls.login(id).unwrap_or(&commit.author).to_owned()),
                ..Default::default()
            };
            if let Some(base) = &prediction.note_links {
                if options.changelog_commit_links == Some(true) {
                    details.commit_url = Some(format!("{}/{id}", base.commits));
                }
                if options.changelog_issue_references == Some(true) {
                    let mut numbers = closing_issues(&commit.message, base.provider);
                    if let Some(body) = pulls.body(id) {
                        numbers.extend(closing_issues(body, base.provider));
                    }
                    details.issues = numbers
                        .into_iter()
                        .map(|number| IssueLink {
                            number,
                            url: format!("{}/{number}", base.issues),
                        })
                        .collect();
                }
            }
            details
        },
    );
    for entry in &mut changelog.entries {
        if overrides.replacements.contains_key(entry.id) {
            entry.pull_request = pulls.entry(entry.id).map(|(number, _)| number);
        }
    }
    if heading.is_some() {
        for note in &overrides.notes {
            changelog.markdown.push('\n');
            changelog.markdown.push_str(note);
            changelog.markdown.push('\n');
        }
    }
    changelog
}

fn preview(prediction: &Prediction) -> Changelog<'_, String> {
    let heading = prediction
        .version_text()
        .map(|version| match &prediction.note_date {
            Some(date) => format!("{version} ({date})"),
            None => version.to_owned(),
        });
    notes(prediction, heading.as_deref())
}

fn json_data(prediction: &Prediction, preview: Changelog<'_, String>) -> Value {
    let mut data = prediction.json_summary();
    data["markdown"] = preview.markdown.into();
    data["entries"] = json!(preview.entries);
    data
}

pub fn document(args: RepositoryArgs) -> Result<Value, Value> {
    predict(args.into(), "changelog")
        .map(|prediction| {
            let preview = preview(&prediction);
            output::success_document("changelog", json_data(&prediction, preview))
        })
        .map_err(|error| output::failure_document("changelog", &error))
}

pub fn run(args: ChangelogArgs, json: bool) -> Result<(), Diagnostic> {
    let prediction = args.notes.predict("changelog")?;
    let mut preview = preview(&prediction);
    if let Some(path) = args.summarize
        && !preview.entries.is_empty()
    {
        match crate::summary::generate(&path, &preview.markdown) {
            Ok(summary) => crate::summary::insert(&mut preview.markdown, &summary),
            Err(reason) => eprintln!("Warning: {reason}. Returning canonical release notes."),
        }
    }
    if json {
        output::success("changelog", json_data(&prediction, preview));
    } else {
        print!("{}", preview.markdown);
    }
    Ok(())
}
