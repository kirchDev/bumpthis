mod forecast;

use bumpthis_core::Diagnostic;
use bumpthis_forge::{AppIdentity, GitHub, PreviewPull, Repository, Token};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

#[derive(clap::Subcommand)]
pub enum Mode {
    Calculate,
    Publish {
        /// Publish only the check run, without accessing timeline comments.
        #[arg(long)]
        no_comment: bool,
        /// Bot user ID and App slug for the installation token in GITHUB_TOKEN.
        #[arg(long, value_name = "BOT_ID+APP_SLUG")]
        github_app: Option<AppIdentity>,
    },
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
            Self::Error => ("failure", "Unable to evaluate the PR preview"),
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

impl Report {
    fn success(summary: impl Into<String>) -> Self {
        Self {
            state: State::Success,
            summary: summary.into(),
            version_targets: Vec::new(),
        }
    }

    fn bound_summary(&mut self) {
        const LIMIT: usize = 60_000;
        if self.summary.len() > LIMIT {
            let prefix = &self.summary[..self.summary.floor_char_boundary(LIMIT)];
            let end = prefix.rfind('\n').unwrap_or(prefix.len());
            self.summary.truncate(end);
            self.summary
                .push_str("\n\n… (additional preview details omitted)");
        }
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
    if matches!(
        &mode,
        Mode::Publish {
            github_app: Some(_),
            ..
        }
    ) && std::env::var("GITHUB_TOKEN").map_or(true, |token| token.is_empty())
    {
        return Err(
            "The configured GitHub App installation token is missing from GITHUB_TOKEN".into(),
        );
    }
    let project = std::env::var("GITHUB_REPOSITORY")?;
    let github = GitHub::new(
        Repository::new(host, &project)?,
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
            let package = project.rsplit('/').next().unwrap_or(&project);
            let report = forecast::calculate(&github, &live, Path::new("."), package);
            if github.current_preview(&pr)?.is_none() {
                return Ok(("stale".into(), Vec::new()));
            }
            append(
                "GITHUB_OUTPUT",
                &format!("report={}", serde_json::to_string(&report)?),
            )?;
            Ok(("calculated".into(), report.version_targets))
        }
        Mode::Publish {
            no_comment,
            github_app,
        } => {
            let report: Report = serde_json::from_str(&std::env::var("PREVIEW_REPORT")?)?;
            let (state, description) = report.state.status();
            let app = github_app.unwrap_or_else(AppIdentity::actions);
            Ok((
                github.publish_preview(
                    &pr,
                    &report.summary,
                    state,
                    description,
                    &app,
                    !no_comment,
                )?,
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
    let publish = matches!(mode, Mode::Publish { .. });
    let (outcome, version_targets) = execute(mode).map_err(|error| {
        if publish {
            let _ = append(
                "GITHUB_STEP_SUMMARY",
                &format!("PR preview delivery failed. {}", escape(&error.to_string())),
            );
        }
        diagnostic(error)
    })?;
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
