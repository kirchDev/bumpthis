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

/// Read same-project issue numbers from a forge's closing clauses.
fn closing_issues(message: &str, provider: Provider) -> BTreeSet<u64> {
    let mut issues = BTreeSet::new();
    for (index, space) in message.match_indices(char::is_whitespace) {
        let before = &message[..index];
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
        let extra = match provider {
            Provider::Gitlab => matches!(
                keyword.as_str(),
                "closing"
                    | "fixing"
                    | "resolving"
                    | "implement"
                    | "implements"
                    | "implemented"
                    | "implementing"
            ),
            Provider::Bitbucket => matches!(keyword.as_str(), "closing" | "fixing" | "resolving"),
            _ => false,
        };
        if !(closes || extra) {
            continue;
        }
        let mut rest = message[index + space.len()..].trim_start();
        let gitlab = matches!(provider, Provider::Gitlab);
        loop {
            if gitlab {
                rest = rest
                    .strip_prefix("issues ")
                    .or_else(|| rest.strip_prefix("issue "))
                    .unwrap_or(rest)
                    .trim_start_matches(' ');
            }
            let Some((number, tail)) = issue_reference(rest, gitlab) else {
                break;
            };
            if let Some(number) = number {
                issues.insert(number);
            }
            if !gitlab || !tail.starts_with([',', ' ']) {
                break;
            }
            let next = tail.trim_start_matches(' ');
            let next = next
                .strip_prefix(',')
                .unwrap_or(next)
                .trim_start_matches(' ');
            rest = next
                .strip_prefix("and ")
                .unwrap_or(next)
                .trim_start_matches(' ');
        }
    }
    issues
}

/// Return the rest of the clause, skipping references to other GitLab projects.
fn issue_reference(text: &str, gitlab: bool) -> Option<(Option<u64>, &str)> {
    let local = text.starts_with('#');
    let digits = if local {
        &text[1..]
    } else if gitlab {
        let token = text.split([',', ' ', '\n', '\t']).next()?;
        let digits = if let Some((project, digits)) = token.split_once('#') {
            if !project
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
            {
                return None;
            }
            digits
        } else if token.starts_with("https://") || token.starts_with("http://") {
            token
                .split_once("/-/issues/")
                .or_else(|| token.split_once("/-/work_items/"))?
                .1
        } else {
            return None;
        };
        &text[token.len() - digits.len()..]
    } else {
        return None;
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let tail = &digits[end..];
    let number: u64 = digits[..end].parse().ok()?;
    (number != 0 && !tail.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        .then_some((local.then_some(number), tail))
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
