//! The `bumpthis` command-line interface.

use bumpthis_core::{Diagnostic, Location};
use clap::{Parser, error::ContextKind};
use std::process::ExitCode;

/// Predicts and explains the next release version from Conventional Commits.
#[derive(Parser)]
#[command(name = "bumpthis", version, about)]
struct Cli {
    /// Print errors as a JSON document.
    #[arg(long, global = true)]
    json: bool,
}

fn main() -> ExitCode {
    if let Err(error) = Cli::try_parse() {
        if !error.use_stderr() {
            error.exit();
        }
        let message = match error.get(ContextKind::InvalidArg) {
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
        if std::env::args_os()
            .skip(1)
            .take_while(|arg| arg != "--")
            .any(|arg| arg == "--json")
        {
            println!(
                "{}",
                serde_json::json!({
                    "schemaVersion": 1, "command": "bumpthis", "ok": false, "error": diagnostic,
                })
            );
        } else {
            eprintln!("{diagnostic}");
        }
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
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
