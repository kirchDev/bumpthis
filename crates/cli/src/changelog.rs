use bumpthis_core::{
    Diagnostic,
    changelog::{
        Changelog, ChangelogEntry, EntryDetails, IssueLink, changelog_entries, render_entries,
    },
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
    repository: Repository,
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
            repository: repo.clone(),
        }
    }
}

/// Read same-project issue numbers from a forge's closing clauses. GitHub
/// references through `owner/repo#1` or a URL count only when `scoped`.
pub(crate) fn closing_issues(message: &str, base: &LinkBase, scoped: bool) -> BTreeSet<u64> {
    let gitlab = matches!(base.provider, Provider::Gitlab);
    let mut issues = BTreeSet::new();
    let keyword_space = |c: char| if gitlab { c == ' ' } else { c.is_whitespace() };
    for (index, space) in message.match_indices(keyword_space) {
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
        let extra = match base.provider {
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
        let mut rest = message[index + space.len()..].trim_start_matches(keyword_space);
        loop {
            if gitlab {
                rest = rest
                    .strip_prefix("issues ")
                    .or_else(|| rest.strip_prefix("issue "))
                    .unwrap_or(rest)
                    .trim_start_matches(' ');
            }
            let Some((number, tail)) =
                issue_reference(rest, (gitlab || scoped).then_some(&base.repository), gitlab)
            else {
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

/// Return the rest of the clause, skipping references to other projects.
fn issue_reference<'a>(
    text: &'a str,
    repository: Option<&Repository>,
    gitlab: bool,
) -> Option<(Option<u64>, &'a str)> {
    let token = text.split(|c: char| c == ',' || c.is_whitespace()).next()?;
    let (digits, local) = if let Some(digits) = token.strip_prefix('#') {
        (digits, true)
    } else {
        let repository = repository?;
        let scoped_project;
        let (host, project, digits) = if let Some(url) = token
            .strip_prefix("https://")
            .or_else(|| token.strip_prefix("http://"))
        {
            let (host, path) = url.split_once('/')?;
            let (project, digits) = if gitlab {
                let (project, issue) = path.split_once("/-/")?;
                let digits = issue
                    .strip_prefix("issues/")
                    .or_else(|| issue.strip_prefix("work_items/"))?;
                (project, digits)
            } else {
                path.split_once("/issues/")?
            };
            (host, project, digits)
        } else {
            let (project, digits) = token.split_once('#')?;
            let path = if project.contains('/') {
                project
            } else if !gitlab {
                return None;
            } else {
                let (namespace, _) = repository.project().rsplit_once('/')?;
                scoped_project = format!("{namespace}/{project}");
                &scoped_project
            };
            (repository.host(), path, digits)
        };
        let target = Repository::new(host, project).ok()?;
        (digits, &target == repository)
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let (number, suffix) = digits.split_at(end);
    let number: u64 = number.parse().ok()?;
    if number == 0 || suffix.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let consumed = token.len() - suffix.len();
    Some((local.then_some(number), &text[consumed..]))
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
) -> Result<Changelog<'a, String>, Diagnostic> {
    render_entries(
        heading,
        &prediction.changelog,
        &prediction.updated_dependencies,
        &prediction.overrides.notes,
        || entries(prediction),
    )
}

fn entries(prediction: &Prediction) -> Vec<ChangelogEntry<'_, String>> {
    let pulls = prediction
        .note_pulls
        .as_ref()
        .unwrap_or(&prediction.state.pull_requests);
    let overrides = &prediction.overrides;
    let report = overrides.rendered.as_ref().unwrap_or(&prediction.report);
    let options = &prediction.changelog;
    let commits: HashMap<_, _> = prediction
        .state
        .commits
        .iter()
        .map(|commit| (&commit.id, commit))
        .collect();
    let overridden = |id: &String| {
        overrides.replacements.contains_key(id)
            || prediction.state.corrections.corrected.contains(id)
    };
    let promoted = |id: &String| {
        pulls
            .entry(id)
            .is_some_and(|(number, _)| pulls.is_promotion_number(number))
    };
    let mut entries = changelog_entries(
        report,
        options,
        |id| {
            if overridden(id) || promoted(id) || pulls.is_promotion_merge(id) {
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
                author: (options.changelog_authors == Some(true)).then(|| {
                    pulls
                        .login(id)
                        .filter(|_| !promoted(id))
                        .unwrap_or(&commit.author)
                        .to_owned()
                }),
                ..Default::default()
            };
            if let Some(base) = &prediction.note_links {
                if options.changelog_commit_links == Some(true) {
                    details.commit_url = Some(format!("{}/{id}", base.commits));
                }
                if options.changelog_issue_references == Some(true) {
                    let mut numbers = closing_issues(&commit.message, base, false);
                    if let Some(body) = pulls.body(id).filter(|_| !promoted(id)) {
                        numbers.extend(closing_issues(body, base, false));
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
    entries.retain_mut(|entry| {
        let is_override = overridden(entry.id);
        if is_override {
            entry.pull_request = prediction
                .state
                .pull_requests
                .entry(entry.id)
                .map(|(number, _)| number);
        } else if promoted(entry.id) {
            entry.pull_request = pulls.entry(entry.id).map(|(number, _)| number);
        }
        is_override || !pulls.is_promotion_merge(entry.id)
    });
    entries
}

fn preview(prediction: &Prediction) -> Result<Changelog<'_, String>, Diagnostic> {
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
        .and_then(|prediction| {
            let preview = preview(&prediction)?;
            Ok(output::success_document(
                "changelog",
                json_data(&prediction, preview),
            ))
        })
        .map_err(|error| output::failure_document("changelog", &error))
}

pub fn run(args: ChangelogArgs, json: bool) -> Result<(), Diagnostic> {
    let prediction = args.notes.predict("changelog")?;
    let mut preview = preview(&prediction)?;
    if args.summarize.is_some() && prediction.changelog.changelog_template.is_some() {
        return Err(template_summary_error());
    }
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

pub(super) fn template_summary_error() -> Diagnostic {
    Diagnostic::new(
        "release.summary",
        "Summaries do not support changelog-template.",
        "Use the custom notes directly or remove changelog-template to generate a summary.",
    )
}
