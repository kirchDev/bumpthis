use super::{Report, State, escape};
use crate::{
    lint,
    prediction::{Prediction, component_predictions},
    repository::LineArgs,
};
use bumpthis_config::Config;
use bumpthis_core::{
    Bump, BumpReport, Diagnostic,
    changelog::{changelog_entries, default_markdown},
};
use bumpthis_forge::{GitHub, PreviewPull};
use bumpthis_git::{MergeStrategy, preview::PreviewHistory};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::Path,
};

pub(super) fn calculate(github: &GitHub, pull: &PreviewPull, root: &Path, package: &str) -> Report {
    let config = match bumpthis_config::load_at_revision(root, &pull.base.sha) {
        Ok(config) => config,
        Err(error) => return evaluation_error(&error),
    };
    let lint = lint::checked_message(&config, &pull.title)
        .and_then(|(_, warning)| lint::apply_type_policy(warning, config.lint_type_policy));
    let invalid = match lint {
        Ok(_) => false,
        Err(error) if matches!(error.code, "lint.invalid_message" | "lint.unknown_type") => true,
        Err(error) => return evaluation_error(&error),
    };
    let mut report = if pull.is_managed_release() {
        Report::success("See the release notes in the managed pull request body.")
    } else {
        forecast(github, pull, root, &config, package)
            .unwrap_or_else(|error| evaluation_error(&error))
    };
    if invalid {
        report.state = State::Failure;
        report.summary = format!(
            "The title fails Conventional Commit lint. Edit it to refresh the check.\n\n{}",
            report.summary
        );
    }
    report.bound_summary();
    report
}

fn evaluation_error(error: &Diagnostic) -> Report {
    Report {
        state: State::Error,
        summary: format!(
            "Could not evaluate the PR preview. {} {}",
            escape(&error.message),
            escape(&error.suggestion)
        ),
        version_targets: Vec::new(),
    }
}

fn forecast(
    github: &GitHub,
    pull: &PreviewPull,
    root: &Path,
    config: &Config,
    package: &str,
) -> Result<Report, Diagnostic> {
    let Ok(Some(method)) = github.preview_merge_method(pull) else {
        return Ok(Report::success(
            "Forecast unavailable because the allowed merge method could not be established.",
        ));
    };
    let assumption = match method {
        MergeStrategy::Squash => "Assuming a squash merge whose commit message is the PR title.",
        MergeStrategy::Merge => "Assuming a merge commit and using this PR’s commits.",
        MergeStrategy::Rebase => "Assuming a rebase merge and using this PR’s commits.",
        MergeStrategy::Unknown => unreachable!("only established methods are selected"),
    };
    let Ok(history) = github.preview_history(root, pull, method) else {
        return Ok(Report::success(format!(
            "{assumption}\n\nForecast unavailable because the pull request history could not be projected against the base."
        )));
    };
    let line = LineArgs {
        branch: Some(pull.base.branch.clone()),
        line: None,
    }
    .resolve(root, config)?;
    let build = Default::default();
    let (baseline, _) = component_predictions(root, config, line.as_ref(), None, &build)?;
    let projected_path = history.path();
    let (projected, _) =
        match component_predictions(projected_path, config, line.as_ref(), None, &build) {
            Err(error) if error.code == "git.incomplete_history" => {
                return Ok(Report::success(format!(
                    "{assumption}\n\nForecast unavailable because the Git history is incomplete."
                )));
            }
            result => result?,
        };

    let mut report = Report::success(format!("**Preview of the next release**\n\n{assumption}"));
    let induced = bumpthis_core::pending_releases(
        &config.dependencies,
        &config.linked_groups,
        &projected
            .iter()
            .filter_map(|(name, next)| {
                let has_bump = next.report.release_commits().any(|entry| {
                    entry.bump != Bump::None && history.contributions.contains(&entry.id)
                });
                (next.version.is_some()
                    && (has_bump || next.version_text() != baseline[name].version_text()))
                .then(|| name.clone())
            })
            .collect(),
    );
    let mut platforms = String::new();
    let mut affected = false;
    for (name, next) in &projected {
        let before = &baseline[name];
        let notes = new_notes(&before.overrides.notes, &next.overrides.notes);
        let directly_affected = directly_affected(next, &history) || !notes.is_empty();
        if !directly_affected
            && !induced.components.contains(name)
            && next.version_text() == before.version_text()
            && next.updated_dependencies == before.updated_dependencies
        {
            continue;
        }
        affected = true;
        let name_display = escape(if name == "." { package } else { name });
        let details = contributions(next, &history);
        let statement = match (
            next.version_text(),
            next.version_text() == before.version_text(),
        ) {
            (Some(version), true) => format!(
                "With this PR, the pending release would stay at **{name_display} {}**.",
                escape(version)
            ),
            (Some(version), false) => format!(
                "With this PR, the next release would be **{name_display} {}**.",
                escape(version)
            ),
            (None, _) => format!("With this PR, **{name_display}** would have no pending release."),
        };
        write!(report.summary, "\n\n{statement}").unwrap();
        if !directly_affected {
            report
                .summary
                .push_str(" The forecast includes changes to a dependency or linked component.");
        }
        write!(report.summary, "{details}").unwrap();
        if !notes.is_empty() {
            report.summary.push_str("\n\n## Release notes\n");
            for note in notes {
                writeln!(report.summary, "\n{}", escape(note)).unwrap();
            }
        }
        if let Some(line) = &line {
            for version in before.version.iter().chain(&next.version) {
                if !line.contains_with(version, next.release_scheme()) {
                    return Err(Diagnostic::new(
                        "release.out_of_line",
                        format!("Predicted version {version} for '{name}' is outside {line}."),
                        "Move the out-of-line change to a branch that supports its release.",
                    ));
                }
            }
        }
        for target in
            crate::version_targets::assess_prediction_at(root, &pull.base.sha, config, name, next)?
        {
            if target.blocker.is_none()
                && target.suggestion.is_none()
                && target.build_numbers.is_empty()
                && target.version.as_deref() == Some(&target.main_version)
            {
                continue;
            }
            if target.blocker.is_some() {
                report.state = State::TargetBlocked;
            }
            writeln!(platforms, "- {}", escape(&target.summary())).unwrap();
            report.version_targets.push(serde_json::json!(target));
        }
    }
    if !affected {
        report
            .summary
            .push_str("\n\nNo configured component is affected.");
    }
    if !platforms.is_empty() {
        write!(report.summary, "\n\n## Platform versions\n\n{platforms}").unwrap();
    }
    Ok(report)
}

fn directly_affected(prediction: &Prediction, history: &PreviewHistory) -> bool {
    let includes = |id: &String| history.contributions.contains(id);
    prediction.state.commits.iter().any(|commit| {
        includes(&commit.id)
            && !matches!(
                commit.kind,
                bumpthis_git::CommitKind::OverrideOnly
                    | bumpthis_git::CommitKind::Merge {
                        resolution_change: false
                    }
            )
    }) || prediction.overrides.change_inputs.iter().any(includes)
        || prediction
            .state
            .corrections
            .contributing_sources
            .iter()
            .any(includes)
}

fn new_notes<'a>(before: &[String], after: &'a [String]) -> Vec<&'a str> {
    let mut seen = BTreeMap::<&str, usize>::new();
    for note in before {
        *seen.entry(note).or_default() += 1;
    }
    after
        .iter()
        .filter_map(|note| {
            if let Some(count) = seen.get_mut(note.as_str()).filter(|count| **count > 0) {
                *count -= 1;
                None
            } else {
                Some(note.as_str())
            }
        })
        .collect()
}

fn contributions(prediction: &Prediction, history: &PreviewHistory) -> String {
    let report = prediction
        .overrides
        .rendered
        .as_ref()
        .unwrap_or(&prediction.report);
    let proposed = BumpReport {
        bump: Bump::None,
        commits: report
            .commits
            .iter()
            .filter(|entry| history.contributions.contains(&entry.id))
            .cloned()
            .collect(),
    };
    let mut entries = changelog_entries(
        &proposed,
        &prediction.changelog,
        |_| None,
        |_| Default::default(),
    );
    let visible: BTreeSet<_> = entries.iter().map(|entry| entry.id).collect();
    let mut counts = BTreeMap::<&str, usize>::new();
    for entry in proposed.release_commits() {
        if let Ok(commit) = &entry.commit
            && (entry.bump != Bump::None || visible.contains(&entry.id))
        {
            *counts.entry(&commit.kind).or_default() += 1;
        }
    }
    let mut text = String::new();
    if !counts.is_empty() {
        let counts = counts
            .into_iter()
            .map(|(kind, count)| {
                let noun = if count == 1 { "commit" } else { "commits" };
                format!("{count} <code>{}</code> {noun}", escape(kind))
            })
            .collect::<Vec<_>>()
            .join(", ");
        write!(text, "\n\nFound {counts} in this PR.").unwrap();
    }
    for entry in &mut entries {
        entry.subject = escape_inline(&entry.subject);
        entry.scope = entry.scope.as_deref().map(escape_inline);
    }
    if !entries.is_empty() {
        let markdown = default_markdown("", &entries);
        text.push_str("\n\n");
        text.push_str(markdown.trim());
    }
    text
}

fn escape_inline(text: &str) -> String {
    let mut escaped = String::new();
    for character in escape(&text.replace(['\n', '\r'], " ")).chars() {
        if matches!(character, '\\' | '[' | ']' | '*' | '_' | '`' | '~') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}
