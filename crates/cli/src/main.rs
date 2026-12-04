//! The `bumpthis` command-line interface.

mod doctor;
mod explain;
mod lint;
mod next;
mod prediction;
mod repository;

use bumpthis_core::{Diagnostic, Location};
use clap::{Parser, Subcommand, error::ContextKind};
use std::process::ExitCode;

/// Predicts and explains the next release version from Conventional Commits.
#[derive(Parser)]
#[command(name = "bumpthis", version, about)]
struct Cli {
    /// Print errors as a JSON document.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Predict the next release version and bump kind.
    Next(repository::RepositoryArgs),
    /// Show how each unreleased commit contributes to the next version.
    Explain(repository::RepositoryArgs),
    /// Check a PR title or commit message and report its prospective bump.
    Lint(lint::Args),
    /// Check unreleased commits for unfamiliar Conventional Commit types.
    Doctor(repository::RepositoryArgs),
}

fn failure(command: &str, diagnostic: Diagnostic, json: bool, code: u8) -> ExitCode {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "schemaVersion": 1, "command": command, "ok": false, "error": diagnostic,
            })
        );
    } else {
        eprintln!("{diagnostic}");
    }
    ExitCode::from(code)
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            if !error.use_stderr() {
                error.exit();
            }
            let argument = error
                .get(ContextKind::InvalidArg)
                .or_else(|| error.get(ContextKind::InvalidSubcommand));
            let message = match argument {
                Some(arg) => format!("{}: {arg}", error.kind()),
                None => error.kind().to_string(),
            };
            let diagnostic = Diagnostic::new(
                "cli.invalid_arguments",
                message,
                "Run `bumpthis --help` to see the supported arguments.",
            )
            .at(Location::Command("bumpthis".into()));
            // A parse error has no Cli value, including when --json follows the bad argument.
            let json = std::env::args_os()
                .skip(1)
                .take_while(|arg| arg != "--")
                .any(|arg| arg == "--json");
            return failure("bumpthis", diagnostic, json, 2);
        }
    };
    match cli.command {
        Some(Command::Next(args)) => match next::run(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("next", error, cli.json, 2),
        },
        Some(Command::Lint(args)) => match lint::run(args, cli.json) {
            Ok(status) => status,
            Err(error) => failure("lint", error, cli.json, 2),
        },
        Some(Command::Doctor(args)) => match doctor::run(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("doctor", error, cli.json, 2),
        },
        Some(Command::Explain(args)) => match explain::run(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("explain", error, cli.json, 2),
        },
        None => ExitCode::SUCCESS,
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::Cli;

    #[test]
    fn command_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
