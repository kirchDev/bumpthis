use std::{io, process::ExitCode};

use crate::repository::RepositoryArgs;
use bumpthis_config::LintTypePolicy;
use bumpthis_core::{Diagnostic, Location, VersionStage, lint_message};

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
    let (commit, warning) = match lint_message(&message) {
        Ok(result) => result,
        Err(error) => {
            return Ok(rejected(error, json));
        }
    };
    let repo = &args.repository;
    let preview = bumpthis_config::discover_preview(&repo.path)?;
    let notice = preview.as_ref().and_then(|preview| preview.notice());
    let in_repository = preview.is_some();
    let config = preview.map(|preview| preview.config).unwrap_or_default();
    let (format, _) = repo.select(&config, "lint")?;
    if config.lint_type_policy == LintTypePolicy::Error
        && let Some(warning) = warning
    {
        return Ok(rejected(warning, json));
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
    let rules = &config.rules;
    let (bump, _) = rules.classify(&commit, stage.unwrap_or(VersionStage::OneAndAbove));
    let early = stage
        .is_none()
        .then(|| rules.classify(&commit, VersionStage::BelowOne).0);
    let differing = early.filter(|&early| early != bump);
    if json {
        let mut data = serde_json::json!({"valid": true, "findings": warning.as_slice()});
        if let Some(early) = differing {
            data["preOneBump"] = serde_json::json!(early.to_string());
            data["stableBump"] = serde_json::json!(bump.to_string());
        } else {
            data["bump"] = serde_json::json!(bump.to_string());
        }
        crate::output::success("lint", data);
    } else {
        if let Some(warning) = warning {
            print_warning(&warning);
        }
        if let Some(early) = differing {
            println!("Valid (pre-1.0: {early}, stable: {bump})");
        } else {
            println!("Valid (bump: {bump})");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn rejected(error: Diagnostic, json: bool) -> ExitCode {
    let finding = error.at(Location::Command("bumpthis lint".into()));
    if json {
        crate::output::success(
            "lint",
            serde_json::json!({"valid": false, "findings": [finding]}),
        );
    } else {
        eprintln!("{finding}");
    }
    ExitCode::from(1)
}

pub fn print_warning(warning: &Diagnostic) {
    eprintln!("warning[{}]: {}", warning.code, warning.message);
    if let Some(location) = &warning.location {
        eprintln!("{location}");
    }
    eprintln!("help: {}", warning.suggestion);
}
