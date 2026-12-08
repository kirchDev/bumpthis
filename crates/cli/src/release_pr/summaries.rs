//! Accept reviewed Markdown and carry its paragraph forward on a matching PR refresh.
use crate::summary;
use bumpthis_core::Diagnostic;
use bumpthis_forge::ReleaseSnapshot;
use bumpthis_git::{RootFile, read_root_files};
use std::collections::BTreeMap;

fn invalid(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "release.summary",
        message,
        "Review the current changelog preview and supply its generated Markdown.",
    )
}

pub(super) struct Summaries {
    accepted: BTreeMap<String, String>,
    clear: bool,
}

impl Summaries {
    pub fn load(files: &[String], clear: bool) -> Result<Self, Diagnostic> {
        let mut accepted = BTreeMap::new();
        for arg in files {
            let (component, path) = arg.split_once('=').unwrap_or(("", arg));
            let text = std::fs::read_to_string(path).map_err(|_| {
                invalid(format!("Could not read the accepted summary at '{path}'."))
            })?;
            if accepted.insert(component.into(), text).is_some() {
                return Err(invalid(format!("Duplicate summary for '{component}'.")));
            }
        }
        Ok(Self { accepted, clear })
    }

    pub fn for_pending<'a>(
        &'a self,
        pending: &[&str],
    ) -> Result<BTreeMap<String, &'a str>, Diagnostic> {
        let mut files = BTreeMap::new();
        for (requested, text) in &self.accepted {
            let name = match (requested.as_str(), pending) {
                ("", [only]) => *only,
                ("", _) => return Err(invalid("Specify COMPONENT=FILE for a pending component.")),
                (name, names) if names.contains(&name) => name,
                (name, _) => {
                    return Err(invalid(format!(
                        "No pending release for summary component '{name}'."
                    )));
                }
            };
            if files.insert(name.to_owned(), text.as_str()).is_some() {
                return Err(invalid(format!("Duplicate summary for '{name}'.")));
            }
        }
        Ok(files)
    }

    pub fn apply(
        &self,
        snapshot: &ReleaseSnapshot,
        path: &str,
        preview: Option<&str>,
        component: &str,
        prediction: &crate::prediction::Prediction,
        markdown: &mut String,
    ) -> Result<(), Diagnostic> {
        let version = prediction.version_text().expect("pending release");
        let (heading, entries) = markdown.split_once('\n').expect("dated release heading");
        let text = if let Some(preview) = preview {
            let matches_version =
                |heading: &str| match prediction.changelog.changelog_date_format.as_deref() {
                    None => heading == format!("# {version}"),
                    Some(format) => heading
                        .strip_prefix(&format!("# {version} ("))
                        .and_then(|h| h.strip_suffix(')'))
                        .and_then(|date| bumpthis_config::changelog::read_date(date, format))
                        .is_some(),
                };
            let summary = preview.split_once('\n')
                .filter(|(heading, _)| matches_version(heading))
                .and_then(|(_, body)| summary::matching_paragraph(body, entries))
                .ok_or_else(|| invalid(format!("Accepted preview differs from the pending notes for '{path}' or lacks a generated summary.")))?;
            Some(summary.to_owned())
        } else if let Some(previous) = &snapshot.previous
            && !self.clear
        {
            // Search only the sections the managed commit added. Older, already
            // published changelog text cannot supply an acceptance for this PR.
            let read = |revision: &str| -> Result<String, Diagnostic> {
                match read_root_files(snapshot.path(), revision, &[path])?.remove(path) {
                    Some(RootFile::Regular(bytes)) => String::from_utf8(bytes)
                        .map_err(|_| invalid(format!("Invalid UTF-8 changelog at '{path}'."))),
                    _ => Ok(String::new()),
                }
            };
            let frozen = read(previous.as_str())?;
            let old = read(&format!("{}^", previous.as_str()))?;
            let (release, _) = heading.rsplit_once(" (").expect("dated release heading");
            // The previous managed commit identifies the exact evidence appended
            // after this component's reviewed entries.
            let evidence = snapshot
                .instructions
                .api_checks
                .get(component)
                .and_then(|record| {
                    record.strip_prefix(&format!("Prepared {component} {version}. "))
                })
                .map(|api| format!("\n{api}"));
            frozen
                .strip_suffix(&old)
                .unwrap_or("")
                .trim_end_matches('\n')
                .trim_start_matches("# ")
                .split("\n# ")
                .find_map(|section| {
                    let (title, body) = section.split_once('\n')?;
                    let (name, _) = title.rsplit_once(" (")?;
                    if Some(name) != release.strip_prefix("# ") {
                        return None;
                    }
                    let body = body.trim_end_matches('\n');
                    let entries_with_summary = evidence
                        .as_deref()
                        .and_then(|suffix| body.strip_suffix(suffix))
                        .unwrap_or(body);
                    summary::matching_paragraph(entries_with_summary, entries).map(str::to_owned)
                })
        } else {
            None
        };
        if let Some(text) = text {
            summary::insert(markdown, &text);
        }
        if let Some(api) = &prediction.api_evidence {
            markdown.push_str(&format!("\n{api}\n"));
        }
        Ok(())
    }
}
