use crate::{
    impact,
    repository::{LineArgs, RepositoryArgs},
};
use bumpthis_core::Diagnostic;
use bumpthis_forge::{GitHub, PreviewPull, Repository, Token};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Mode {
    Calculate,
    Publish,
}

#[derive(Deserialize)]
struct Event {
    pull_request: PreviewPull,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Success,
    Failure,
    TargetBlocked,
    Error,
}

impl State {
    fn status(&self) -> (&'static str, &'static str) {
        match self {
            Self::Success => ("success", "PR title passes bumpthis lint"),
            Self::Failure => ("failure", "Invalid PR title"),
            Self::TargetBlocked => ("failure", "A version target blocks the release"),
            Self::Error => ("error", "Unable to evaluate the PR preview"),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Report {
    state: State,
    summary: String,
    #[serde(
        default,
        rename = "versionTargets",
        skip_serializing_if = "Vec::is_empty"
    )]
    version_targets: Vec<serde_json::Value>,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn forecast(
    pr: &PreviewPull,
    config: &bumpthis_config::Config,
    paths: Option<std::collections::BTreeSet<String>>,
    changes: &impact::ChangeFileUpdates,
) -> Report {
    let complete = paths.is_some();
    let paths = paths
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let repository = RepositoryArgs {
        path: ".".into(),
        config_source: None,
        component: None,
        maintenance: LineArgs {
            branch: Some(pr.base.branch.clone()),
            line: None,
        },
    };
    let calculate =
        |lint| impact::preview_changes(&repository, config, &pr.title, Some(&paths), changes, lint);
    let mut result = calculate(true);
    let lint_failure = result
        .as_ref()
        .is_err_and(|e| matches!(e.code, "lint.invalid_message" | "lint.unknown_type"));
    if lint_failure && !changes.is_empty() {
        result = calculate(false);
    }
    let mut version_targets = Vec::new();
    let (state, summary) = match result {
        Err(err) if matches!(err.code, "lint.invalid_message" | "lint.unknown_type") =>
            (State::Failure, "The title fails Conventional Commit lint. Edit it and the preview will refresh.".into()),
        Err(err) if err.code.starts_with("plugin.") => (State::Error, format!("Preview unavailable: {} {}", escape(&err.message), escape(&err.suggestion))),
        Err(err) => (State::Error, format!("Preview unavailable (<code>{}</code>).", escape(err.code))),
        Ok(_) if !complete => (State::Success, "Title passes. Forecast unavailable because GitHub returned an incomplete changed-file list.".into()),
        Ok(rows) if rows.is_empty() => (State::Success, "No configured component is affected.".into()),
        Ok(rows) => {
            let mut summary = String::new();
            let mut target_blocked = false;
            for row in rows {
                let forecast = row.after_next_version.map_or_else(|| "No release pending".into(), |v| format!("next version {v} (proposed bump: {})", row.bump));
                let mut line = format!("- <code>{}</code>: {forecast}", escape(&row.name));
                for target in row.version_targets {
                    version_targets.push(serde_json::json!(&target));
                    target_blocked |= target.blocker.is_some();
                    line.push_str(&format!("\n  - {}", escape(&target.summary())));
                }
                if summary.len() + line.len() > 60000 {
                    summary.push_str("\n… (additional components omitted)");
                    break;
                }
                if !summary.is_empty() { summary.push('\n'); }
                summary.push_str(&line);
            }
            if lint_failure {
                (State::Failure, format!("The title fails Conventional Commit lint.\n\n{summary}"))
            } else if target_blocked {
                (State::TargetBlocked, summary)
            } else { (State::Success, summary) }
        }
    };
    Report {
        state,
        summary,
        version_targets,
    }
}

type Failure = Box<dyn std::error::Error>;

fn append(key: &str, record: &str) -> Result<(), Failure> {
    let path = std::env::var(key)?;
    writeln!(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?,
        "{record}"
    )?;
    Ok(())
}

fn execute(mode: Mode) -> Result<(String, Vec<serde_json::Value>), Failure> {
    let event: Event = serde_json::from_slice(&fs::read(std::env::var("GITHUB_EVENT_PATH")?)?)?;
    let pr = event.pull_request;
    let server = std::env::var("GITHUB_SERVER_URL")?;
    let host = server
        .strip_prefix("https://")
        .ok_or("Expected HTTPS GitHub server URL")?;
    let github = GitHub::new(
        Repository::new(host, &std::env::var("GITHUB_REPOSITORY")?)?,
        Some(&std::env::var("GITHUB_API_URL")?),
        Token::from_env(host)?,
    )?;
    match mode {
        Mode::Calculate => {
            let Some(live) = github.current_preview(&pr)? else {
                return Ok(("stale".into(), Vec::new()));
            };
            if bumpthis_git::head_commit(Path::new("."))?.as_deref() != Some(&live.base.sha) {
                return Err("Checked-out revision differs from PR base".into());
            }
            let config = bumpthis_config::load_at_revision(Path::new("."), &live.base.sha)?;
            let is_change = |path: &str| {
                Path::new(path).parent() == Some(Path::new(&config.changeset_dir))
                    && path.ends_with(".md")
                    && !path.ends_with("/README.md")
            };
            let mut changes = impact::ChangeFileUpdates::new();
            let paths = if let Some(files) = github.preview_files(&live)? {
                let mut paths = std::collections::BTreeSet::new();
                for file in files {
                    if let Some(old) = &file.previous_filename {
                        paths.insert(old.clone());
                        if is_change(old) {
                            changes.insert(old.clone(), None);
                        }
                    }
                    if is_change(&file.filename) {
                        let bytes = if file.status.as_deref() == Some("removed") {
                            None
                        } else {
                            Some(github.preview_blob(&file)?)
                        };
                        changes.insert(file.filename.clone(), bytes);
                    }
                    paths.insert(file.filename);
                }
                Some(paths)
            } else {
                None
            };
            if github.current_preview(&pr)?.is_none() {
                return Ok(("stale".into(), Vec::new()));
            }
            let report = forecast(&pr, &config, paths, &changes);
            append(
                "GITHUB_OUTPUT",
                &format!("report={}", serde_json::to_string(&report)?),
            )?;
            Ok(("calculated".into(), report.version_targets))
        }
        Mode::Publish => {
            let report: Report = serde_json::from_str(&std::env::var("PREVIEW_REPORT")?)?;
            let (state, description) = report.state.status();
            Ok((
                github.publish_preview(&pr, &report.summary, state, description)?,
                report.version_targets,
            ))
        }
    }
}

pub fn run(mode: Mode, json: bool) -> Result<(), Diagnostic> {
    let diagnostic = |e: Failure| {
        Diagnostic::new(
            "preview.failed",
            e.to_string(),
            "Check the GitHub Actions environment, base checkout and token permissions.",
        )
    };
    let (outcome, version_targets) = execute(mode).map_err(diagnostic)?;
    let message = format!("PR preview: {outcome}");
    append("GITHUB_STEP_SUMMARY", &message).map_err(diagnostic)?;
    if json {
        let mut data = serde_json::json!({"outcome": outcome});
        if !version_targets.is_empty() {
            data["versionTargets"] = serde_json::json!(version_targets);
        }
        crate::output::success("pr-preview", data);
    } else {
        println!("{message}");
    }
    Ok(())
}
