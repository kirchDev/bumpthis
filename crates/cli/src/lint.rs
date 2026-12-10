use std::{io, process::ExitCode};

use crate::repository::{RepositoryArgs, report_import};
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

pub fn checked_message(
    config: &bumpthis_config::Config,
    message: &str,
) -> Result<(Option<bumpthis_core::Commit>, Option<Diagnostic>), Diagnostic> {
    let classified = crate::commit_rules::classify(message, config.commit_rules()?)?;
    let warning = classification_warning(
        message,
        classified.parsed.as_ref().ok(),
        classified.translated,
    )
    .map_err(lint_finding)?;
    Ok((classified.parsed.ok(), warning))
}

pub fn classification_warning(
    message: &str,
    commit: Option<&bumpthis_core::Commit>,
    translated: bool,
) -> Result<Option<Diagnostic>, Diagnostic> {
    let Some(commit) = commit else {
        return if translated {
            Ok(None)
        } else {
            lint_message(message).map(|(_, warning)| warning)
        };
    };
    if translated {
        let scope = commit
            .scope
            .as_ref()
            .map(|s| format!("({s})"))
            .unwrap_or_default();
        let marker = if commit.breaking { "!" } else { "" };
        Ok(bumpthis_core::type_warning(
            &commit.kind,
            &format!("{scope}{marker}: {}", commit.description),
        ))
    } else {
        let header = message.lines().next().unwrap_or_default();
        Ok(bumpthis_core::type_warning(
            &commit.kind,
            &header[commit.kind.len()..],
        ))
    }
}

fn lint_finding(error: Diagnostic) -> Diagnostic {
    error.at(Location::Command("bumpthis lint".into()))
}

pub fn apply_type_policy(
    warning: Option<Diagnostic>,
    policy: LintTypePolicy,
) -> Result<Option<Diagnostic>, Diagnostic> {
    match (policy, warning) {
        (LintTypePolicy::Error, Some(finding)) => Err(lint_finding(finding)),
        (_, warning) => Ok(warning),
    }
}

fn check(repo: &RepositoryArgs, message: &str) -> Result<LintReport, Diagnostic> {
    let preview =
        bumpthis_config::discover_preview_from(&repo.path, repo.config_source.as_deref())?;
    let notice = preview.as_ref().and_then(|preview| preview.notice());
    let in_repository = preview.is_some();
    let config = preview.map(|preview| preview.config).unwrap_or_default();
    let (commit, warning) = match checked_message(&config, message) {
        Ok(result) => result,
        Err(error) if error.code == "lint.invalid_message" => {
            return Ok(LintReport::Invalid(error));
        }
        Err(error) => return Err(error),
    };
    let blocker = report_import(&config, repo.component.as_deref()).err();
    if let Some(finding) = &blocker {
        eprintln!("{}", finding.message);
    }
    let (format, component) =
        if blocker.is_some() && repo.component.is_none() && config.components.len() > 1 {
            // With no single component context, lint against the repository-wide rules.
            (
                bumpthis_git::TagFormat::for_component(None, Some(&config.tag_template))?,
                None,
            )
        } else {
            repo.select(&config, "lint")?
        };
    let warning = match apply_type_policy(warning, config.lint_type_policy) {
        Ok(warning) => warning,
        Err(finding) => return Ok(LintReport::Invalid(finding)),
    };
    let stage = if in_repository {
        match repo.maintenance.resolve(&repo.path, &config) {
            Ok(line) => {
                let scheme = crate::repository::version_scheme(&config, component);
                let baseline = bumpthis_git::read_release_baseline_for_scheme(
                    &repo.path,
                    &format,
                    line.as_ref(),
                    scheme,
                )?;
                Some(baseline.map_or(VersionStage::BelowOne, |r| {
                    scheme.implementation().stage(&r.version)
                }))
            }
            Err(error) if error.code == "release.detached_head" => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    if let Some(notice) = notice {
        eprintln!("{notice}");
    }
    let rules = config.rules_for(component);
    let replacements = bumpthis_core::overrides::Blocks::parse(message).replacements;
    let classify = |stage| {
        if let Some(lines) = &replacements {
            return crate::commit_rules::replacement_entries(lines, "", stage, rules)
                .map(|report| report.bump)
                .map_err(lint_finding);
        }
        Ok(commit
            .as_ref()
            .map_or(Bump::None, |c| rules.classify(c, stage).0))
    };
    let bump = classify(stage.unwrap_or(VersionStage::OneAndAbove))?;
    let early = stage
        .is_none()
        .then(|| classify(VersionStage::BelowOne))
        .transpose()?;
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
