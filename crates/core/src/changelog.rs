//! Markdown release notes derived from the same commit decisions as the version forecast.

use serde::Serialize;
use std::fmt::Write;

use crate::{Bump, BumpReport, Commit};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(into = "&'static str")]
enum Section {
    Breaking,
    Features,
    Fixes,
    Performance,
    Other,
}

impl Section {
    fn for_commit(commit: &Commit) -> Self {
        match commit {
            c if c.breaking => Self::Breaking,
            c if c.kind.eq_ignore_ascii_case("feat") => Self::Features,
            c if c.kind.eq_ignore_ascii_case("fix") => Self::Fixes,
            c if c.kind.eq_ignore_ascii_case("perf") => Self::Performance,
            _ => Self::Other,
        }
    }
}

impl From<Section> for &'static str {
    fn from(section: Section) -> Self {
        match section {
            Section::Breaking => "Breaking changes",
            Section::Features => "Features",
            Section::Fixes => "Bug fixes",
            Section::Performance => "Performance",
            Section::Other => "Other changes",
        }
    }
}

#[derive(Serialize)]
pub struct ChangelogEntry<'a, Id> {
    pub id: &'a Id,
    section: Section,
    pub scope: Option<&'a str>,
    pub subject: &'a str,
}

pub struct Changelog<'a, Id> {
    pub markdown: String,
    pub entries: Vec<ChangelogEntry<'a, Id>>,
}

/// Render a pending version and its surviving release-affecting commits.
/// Within each section, preserve the order supplied by the history provider.
pub fn render_changelog<'a, Id>(
    version: Option<&str>,
    report: &'a BumpReport<Id>,
) -> Changelog<'a, Id> {
    let Some(version) = version else {
        return Changelog {
            markdown: "No release pending.\n".into(),
            entries: Vec::new(),
        };
    };
    let mut entries = Vec::new();
    for decision in report.release_commits().filter(|c| c.bump != Bump::None) {
        let (section, scope, subject) = match &decision.commit {
            Ok(commit) => (
                Section::for_commit(commit),
                commit.scope.as_deref(),
                commit.description.as_str(),
            ),
            // Git's generated revert has a subject but no conventional header.
            Err(raw) => (
                Section::Other,
                None,
                raw.message.lines().next().unwrap_or_default(),
            ),
        };
        entries.push(ChangelogEntry {
            id: &decision.id,
            section,
            scope,
            subject,
        });
    }
    entries.sort_by_key(|entry| entry.section);
    let mut markdown = format!("# {version}\n");
    let mut previous = None;
    for entry in &entries {
        if previous != Some(entry.section) {
            writeln!(markdown, "\n## {}\n", <&str>::from(entry.section)).unwrap();
            previous = Some(entry.section);
        }
        markdown.push_str("- ");
        if let Some(scope) = entry.scope {
            write!(markdown, "**{scope}:** ").unwrap();
        }
        writeln!(markdown, "{}", entry.subject).unwrap();
    }
    Changelog { markdown, entries }
}
