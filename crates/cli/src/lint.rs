use std::{io, process::ExitCode};

use crate::repository::RepositoryArgs;
use bumpthis_config::LintTypePolicy;
use bumpthis_core::{Bump, Diagnostic, Location, VersionStage, lint_message};
use serde_json::{Value, json};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    repository: RepositoryArgs,
    /// Complete message to check. Omit to read from stdin.
    message: Option<String>,
}

pub fn run(args: Args, json: bool) -> Result<ExitCode, Diagnostic> {
    let message = match args.message {
        Some(message) => message,
        None => io::read_to_string(io::stdin().lock()).map_err(|error| {
            Diagnostic::new(
                "lint.read_failed",
                error.to_string(),
                "Supply a UTF-8 message.",
            )
        })?,
    };
    let report = check(&args.repository, &message)?;
    if json {
        println!("{}", report.document());
    } else {
        match &report {
            LintReport::Invalid(finding) => eprintln!("{finding}"),
            LintReport::Valid {
                bump,
                pre_one,
                warning,
            } => {
                if let Some(warning) = warning {
                    print_warning(warning);
                }
                if let Some(early) = pre_one {
                    println!("Valid (pre-1.0: {early}, stable: {bump})");
                } else {
                    println!("Valid (bump: {bump})");
                }
            }
        }
    }
    Ok(match report {
        LintReport::Valid { .. } => ExitCode::SUCCESS,
        LintReport::Invalid(_) => ExitCode::from(1),
    })
}

pub fn document(repo: RepositoryArgs, message: &str) -> Result<Value, Value> {
    check(&repo, message)
        .map(|report| report.document())
        .map_err(|error| crate::output::failure_document("lint", &error))
}

enum LintReport {
    Invalid(Diagnostic),
    Valid {
        warning: Option<Diagnostic>,
        bump: Bump,
        pre_one: Option<Bump>,
    },
}

impl LintReport {
    fn rejected(error: Diagnostic) -> Self {
        Self::Invalid(error.at(Location::Command("bumpthis lint".into())))
    }

    fn document(&self) -> Value {
        let data = match self {
            Self::Invalid(finding) => json!({"valid": false, "findings": [finding]}),
            Self::Valid {
                warning,
                bump,
                pre_one,
            } => {
                let mut data = json!({"valid": true, "findings": warning.as_slice()});
                if let Some(early) = pre_one {
                    data["preOneBump"] = json!(early.to_string());
                    data["stableBump"] = json!(bump.to_string());
                } else {
                    data["bump"] = json!(bump.to_string());
                }
                data
            }
        };
        crate::output::success_document("lint", data)
    }
}

fn check(repo: &RepositoryArgs, message: &str) -> Result<LintReport, Diagnostic> {
    let (commit, warning) = match lint_message(message) {
        Ok(result) => result,
        Err(error) => return Ok(LintReport::rejected(error)),
    };
    let preview =
        bumpthis_config::discover_preview_from(&repo.path, repo.config_source.as_deref())?;
    let notice = preview.as_ref().and_then(|preview| preview.notice());
    let in_repository = preview.is_some();
    let config = preview.map(|preview| preview.config).unwrap_or_default();
    let (format, component) = repo.select(&config, "lint")?;
    if config.lint_type_policy == LintTypePolicy::Error
        && let Some(warning) = warning
    {
        return Ok(LintReport::rejected(warning));
    }
    let stage = if in_repository {
        let line = repo.maintenance.resolve(&repo.path, &config)?;
        let baseline =
            bumpthis_git::read_release_baseline_in_line(&repo.path, &format, line.as_ref())?;
        Some(baseline.map_or(VersionStage::BelowOne, |r| r.version.stage()))
    } else {
        None
    };
    if let Some(notice) = notice {
        eprintln!("{notice}");
    }
    let rules = config.rules_for(component);
    let (bump, _) = rules.classify(&commit, stage.unwrap_or(VersionStage::OneAndAbove));
    let early = stage
        .is_none()
        .then(|| rules.classify(&commit, VersionStage::BelowOne).0);
    Ok(LintReport::Valid {
        warning,
        bump,
        pre_one: early.filter(|&early| early != bump),
    })
}

pub fn print_warning(warning: &Diagnostic) {
    eprintln!("warning[{}]: {}", warning.code, warning.message);
    if let Some(location) = &warning.location {
        eprintln!("{location}");
    }
    eprintln!("help: {}", warning.suggestion);
}
