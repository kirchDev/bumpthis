//! Markdown release notes derived from the same commit decisions as the version forecast.

mod template;
pub use template::{render_template, validate_template};

use serde::Serialize;
use std::{collections::HashMap, fmt::Write};

use crate::{Bump, BumpReport, Commit, Diagnostic, lint::TYPES, parse::parse};

#[cfg_attr(feature = "config-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, Serialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ChangelogOptions {
    /// MiniJinja template for the body of each release's changelog entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog_template: Option<String>,
    /// Ordered changelog sections and their commit types.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog_sections: Option<Vec<Section>>,
    /// Capitalize the first character of each changelog subject.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog_sentence_case: Option<bool>,
    /// Credit the commit author in changelog entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog_authors: Option<bool>,
    /// Single-line strftime format for the release date.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "config-schema", schemars(
        regex(pattern = r"%[-_^#0-9]*[aAcDdFejsuwx]"),
        extend("not" = {"type": "string", "pattern": r"[()\x00-\x1f\x7f-\x9f]"})
    ))]
    pub changelog_date_format: Option<String>,
    /// Link short commit IDs in changelog entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog_commit_links: Option<bool>,
    /// Link local issues closed by a commit or its pull request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog_issue_references: Option<bool>,
    /// Show attributed pull request numbers in changelog entries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog_pull_request_references: Option<bool>,
}

#[cfg_attr(feature = "config-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    /// Commit type to include, or breaking for breaking changes.
    #[serde(rename = "type")]
    #[cfg_attr(
        feature = "config-schema",
        schemars(regex(pattern = r"^\S(?:[\s\S]*\S)?$"))
    )]
    pub kind: String,
    /// Heading for visible entries of this type.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub section: String,
    /// Omit this type from the changelog.
    #[serde(default)]
    pub hidden: bool,
}

impl ChangelogOptions {
    pub fn inherit(&self, parent: &Self) -> Self {
        Self {
            changelog_template: self
                .changelog_template
                .clone()
                .or_else(|| parent.changelog_template.clone()),
            changelog_sections: self
                .changelog_sections
                .clone()
                .or_else(|| parent.changelog_sections.clone()),
            changelog_date_format: self
                .changelog_date_format
                .clone()
                .or_else(|| parent.changelog_date_format.clone()),
            changelog_authors: self.changelog_authors.or(parent.changelog_authors),
            changelog_commit_links: self
                .changelog_commit_links
                .or(parent.changelog_commit_links),
            changelog_issue_references: self
                .changelog_issue_references
                .or(parent.changelog_issue_references),
            changelog_pull_request_references: self
                .changelog_pull_request_references
                .or(parent.changelog_pull_request_references),
            changelog_sentence_case: self
                .changelog_sentence_case
                .or(parent.changelog_sentence_case),
        }
    }

    fn section(&self, commit: Option<&Commit>, bump: Bump) -> Option<(usize, String)> {
        let kind = match commit {
            Some(commit) if commit.breaking => "breaking",
            Some(commit)
                if commit.kind.eq_ignore_ascii_case("breaking")
                    && self.changelog_sections.is_some() =>
            {
                return None;
            }
            Some(commit) => &commit.kind,
            None if bump != Bump::None => "revert",
            None => return None,
        };
        if let Some(sections) = &self.changelog_sections {
            if let Some(entry) = sections.iter().find(|e| e.kind.eq_ignore_ascii_case(kind)) {
                if entry.hidden {
                    return None;
                }
                let index = sections
                    .iter()
                    .position(|e| !e.hidden && e.section == entry.section)
                    .unwrap();
                return Some((index + 1, entry.section.clone()));
            }
            return commit
                .is_some_and(|c| c.breaking)
                .then(|| (0, "Breaking changes".into()));
        }
        let (rank, name) = match kind.to_ascii_lowercase().as_str() {
            "breaking" if commit.is_some_and(|c| c.breaking) => (0, "Breaking changes"),
            "feat" => (1, "Features"),
            "fix" => (2, "Bug fixes"),
            "perf" => (3, "Performance"),
            _ => (4, "Other changes"),
        };
        (bump != Bump::None).then(|| (rank, name.into()))
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<IssueLink>,
}

#[derive(Serialize)]
pub struct IssueLink {
    pub number: u64,
    pub url: String,
}

#[derive(Serialize)]
pub struct ChangelogEntry<'a, Id> {
    pub id: &'a Id,
    #[serde(rename = "pullRequest", skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<u64>,
    section: String,
    #[serde(skip)]
    rank: usize,
    pub scope: Option<String>,
    pub subject: String,
    #[serde(flatten)]
    pub details: EntryDetails,
}

pub struct Changelog<'a, Id> {
    pub markdown: String,
    pub entries: Vec<ChangelogEntry<'a, Id>>,
}

impl<Id> Changelog<'_, Id> {
    fn no_release() -> Self {
        Self {
            markdown: "No release pending.\n".into(),
            entries: Vec::new(),
        }
    }
}

/// Split a Conventional Commits title like a commit header. Other prefixes, as in
/// "Windows: fix paths", belong to the text.
fn title_parts(title: &str) -> (Option<String>, String) {
    match parse(title) {
        Ok(commit) if TYPES.iter().any(|t| t.eq_ignore_ascii_case(&commit.kind)) => {
            (commit.scope, commit.description)
        }
        _ => (None, title.to_owned()),
    }
}

/// Render a pending version and its surviving release-affecting commits.
/// Within each section, preserve the order supplied by the history provider.
pub fn render_changelog<'a, Id>(
    version: Option<&str>,
    report: &'a BumpReport<Id>,
) -> Changelog<'a, Id> {
    render_grouped_changelog(version, report, |_| None)
}

/// Use the highest surviving member to select each PR's section. Its title
/// changes presentation only. Unassociated decisions remain individual entries.
pub fn render_grouped_changelog<'a, Id>(
    version: Option<&str>,
    report: &'a BumpReport<Id>,
    membership: impl Fn(&Id) -> Option<(u64, Option<&'a str>)>,
) -> Changelog<'a, Id> {
    let Some(version) = version else {
        return Changelog::no_release();
    };
    let entries = changelog_entries(report, &ChangelogOptions::default(), membership, |_| {
        EntryDetails::default()
    });
    Changelog {
        markdown: default_markdown(version, &entries),
        entries,
    }
}

pub fn configured_changelog<'a, Id: Serialize>(
    version: Option<&str>,
    report: &'a BumpReport<Id>,
    options: &ChangelogOptions,
    membership: impl Fn(&Id) -> Option<(u64, Option<&'a str>)>,
    details: impl Fn(&Id) -> EntryDetails,
) -> Result<Changelog<'a, Id>, Diagnostic> {
    render_entries(version, options, &[], &[], || {
        changelog_entries(report, options, membership, details)
    })
}

/// Render the prepared entries, dependency updates and manual notes as one release section.
pub fn render_entries<'a, Id: Serialize + 'a>(
    heading: Option<&str>,
    options: &ChangelogOptions,
    dependencies: &[(String, String)],
    notes: &[String],
    entries: impl FnOnce() -> Vec<ChangelogEntry<'a, Id>>,
) -> Result<Changelog<'a, Id>, Diagnostic> {
    let Some(heading) = heading else {
        if let Some(source) = &options.changelog_template {
            validate_template(source)?;
        }
        return Ok(Changelog::no_release());
    };
    let entries = entries();
    let markdown = if let Some(source) = &options.changelog_template {
        render_template(source, heading, &entries, dependencies, notes)?
    } else {
        let mut markdown = markdown_with_references(
            heading,
            &entries,
            options.changelog_pull_request_references == Some(true),
        );
        if entries.is_empty() && !dependencies.is_empty() {
            markdown.push_str("\n## Dependencies\n\n");
            for (name, version) in dependencies {
                writeln!(markdown, "- update {name} to {version}").unwrap();
            }
        }
        for note in notes {
            writeln!(markdown, "\n{note}").unwrap();
        }
        markdown
    };
    Ok(Changelog { markdown, entries })
}

pub fn changelog_entries<'a, Id>(
    report: &'a BumpReport<Id>,
    options: &ChangelogOptions,
    membership: impl Fn(&Id) -> Option<(u64, Option<&'a str>)>,
    details: impl Fn(&Id) -> EntryDetails,
) -> Vec<ChangelogEntry<'a, Id>> {
    let mut entries = Vec::<ChangelogEntry<Id>>::new();
    let mut groups = HashMap::<u64, (usize, (bool, Bump))>::new();
    for decision in report.release_commits() {
        let Some((rank, section)) = options.section(decision.commit.as_ref().ok(), decision.bump)
        else {
            continue;
        };
        let (scope, subject) = match &decision.commit {
            Ok(commit) => (commit.scope.clone(), commit.description.clone()),
            Err(raw) => (
                None,
                raw.message.lines().next().unwrap_or_default().to_owned(),
            ),
        };
        let pull = membership(&decision.id);
        let (scope, subject) = pull
            .filter(|_| decision.plugin.is_none())
            .and_then(|(_, title)| title)
            .map_or((scope, subject), title_parts);
        let subject = if options.changelog_sentence_case == Some(true) {
            let mut chars = subject.chars();
            chars.next().map_or_else(String::new, |c| {
                c.to_uppercase().collect::<String>() + chars.as_str()
            })
        } else {
            subject
        };
        let mut entry = ChangelogEntry {
            id: &decision.id,
            section,
            rank,
            pull_request: pull.map(|(number, _)| number),
            scope,
            subject,
            details: details(&decision.id),
        };
        let priority = (
            options.changelog_sections.is_some()
                && decision.commit.as_ref().is_ok_and(|c| c.breaking),
            decision.bump,
        );
        if let Some((number, _)) = pull {
            if let Some((index, highest)) = groups.get_mut(&number) {
                if priority > *highest {
                    std::mem::swap(&mut entries[*index], &mut entry);
                    *highest = priority;
                }
                for issue in entry.details.issues {
                    let links = &mut entries[*index].details.issues;
                    if !links.iter().any(|link| link.number == issue.number) {
                        links.push(issue);
                    }
                }
                continue;
            }
            groups.insert(number, (entries.len(), priority));
        }
        entries.push(entry);
    }
    entries.sort_by_key(|entry| entry.rank);
    entries
}

pub fn default_markdown<Id>(version: &str, entries: &[ChangelogEntry<Id>]) -> String {
    markdown_with_references(version, entries, false)
}

fn markdown_with_references<Id>(
    version: &str,
    entries: &[ChangelogEntry<Id>],
    show_pulls: bool,
) -> String {
    let mut markdown = format!("# {version}\n");
    let mut previous = None;
    for entry in entries {
        if previous != Some(&entry.section) {
            writeln!(markdown, "\n## {}\n", entry.section).unwrap();
            previous = Some(&entry.section);
        }
        markdown.push_str("- ");
        if let Some(scope) = &entry.scope {
            write!(markdown, "**{scope}:** ").unwrap();
        }
        markdown.push_str(&entry.subject);
        if let Some(author) = &entry.details.author {
            write!(markdown, " ({author})").unwrap();
        }
        let pull = entry.pull_request.filter(|_| show_pulls);
        let commit_url = &entry.details.commit_url;
        if pull.is_some() || commit_url.is_some() {
            markdown.push_str(" (");
            if let Some(number) = pull {
                write!(markdown, "#{number}").unwrap();
                if commit_url.is_some() {
                    markdown.push_str(", ");
                }
            }
            if let Some(url) = commit_url {
                let id = url.rsplit('/').next().unwrap_or_default();
                let short = id.get(..7).unwrap_or(id);
                write!(markdown, "[{short}]({url})").unwrap();
            }
            markdown.push(')');
        }
        for issue in &entry.details.issues {
            write!(markdown, " [#{}]({})", issue.number, issue.url).unwrap();
        }
        markdown.push('\n');
    }
    markdown
}
