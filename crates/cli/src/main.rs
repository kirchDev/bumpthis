//! The `bumpthis` command-line interface.

mod explain;
mod next;
mod prediction;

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
    Next(prediction::Args),
    /// Show how each unreleased commit contributes to the next version.
    Explain(prediction::Args),
}

fn failure(command: &str, diagnostic: Diagnostic, json: bool) -> ExitCode {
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
    ExitCode::from(2)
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
            return failure("bumpthis", diagnostic, json);
        }
    };
    match cli.command {
        Some(Command::Next(args)) => match next::run(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("next", error, cli.json),
        },
        Some(Command::Explain(args)) => match explain::run(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("explain", error, cli.json),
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
