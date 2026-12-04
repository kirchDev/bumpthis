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
            return Ok(super::failure(
                "lint",
                error.at(Location::Command("bumpthis lint".into())),
                json,
                1,
            ));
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
        let error = warning.at(Location::Command("bumpthis lint".into()));
        return Ok(super::failure("lint", error, json, 1));
    }
    let stage = if in_repository {
        let baseline = bumpthis_git::read_release_baseline(&repo.path, &format)?;
        Some(baseline.map_or(VersionStage::BelowOne, |r| r.version.stage()))
    } else {
        None
    };
    if let Some(notice) = notice {
        eprintln!("{notice}");
    }
    if let Some(warning) = warning {
        print_warning(&warning);
    }
    let rules = &config.rules;
    if let Some(stage) = stage {
        let (bump, _) = rules.classify(&commit, stage);
        println!("Valid (bump: {bump})");
        return Ok(ExitCode::SUCCESS);
    }
    let (stable, _) = rules.classify(&commit, VersionStage::OneAndAbove);
    let (early, _) = rules.classify(&commit, VersionStage::BelowOne);
    if early == stable {
        println!("Valid (bump: {stable})");
    } else {
        println!("Valid (pre-1.0: {early}, stable: {stable})");
    }
    Ok(ExitCode::SUCCESS)
}

pub fn print_warning(warning: &Diagnostic) {
    eprintln!("warning[{}]: {}", warning.code, warning.message);
    if let Some(location) = &warning.location {
        eprintln!("{location}");
    }
    eprintln!("help: {}", warning.suggestion);
}
