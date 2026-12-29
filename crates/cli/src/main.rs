//! The `bumpthis` command-line interface.

mod api_check;
mod changelog;
mod changeset;
mod ci_output;
mod commit_rules;
mod components;
mod doctor;
mod dry_run;
mod explain;
mod impact;
mod init;
mod lint;
mod next;
mod notes;
mod output;
mod plugin;
mod pr_preview;
mod prediction;
mod publish;
mod publish_npm;
mod release;
mod release_commands;
mod release_pr;
mod repository;
mod summary;
mod tui;
mod update_versions;
mod version_targets;

use bumpthis_core::{Diagnostic, Location};
use clap::{
    Parser, Subcommand,
    error::{ContextKind, ErrorKind},
};
use std::{
    env,
    io::{self, IsTerminal},
    process::ExitCode,
};

/// Predicts and explains the next release version from Conventional Commits.
#[derive(Parser)]
#[command(name = "bumpthis", version, about)]
struct Cli {
    /// Print the result as one versioned JSON document.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Install or inspect pinned plugins.
    Plugin(plugin::PluginArgs),
    /// Create a Markdown change file for one or more components.
    Changeset(changeset::Args),
    /// Calculate or publish the current GitHub pull request preview.
    PrPreview {
        #[command(subcommand)]
        mode: pr_preview::Mode,
    },
    /// Run a quoted command from a CI adapter.
    #[command(hide = true)]
    CiRun {
        provider: ci_output::Provider,
        command: String,
    },
    /// Review pending releases and confirm the next release step interactively.
    Tui(tui::Args),
    /// Publish a package from the current checkout.
    #[command(subcommand)]
    Publish(publish::Target),
    /// Publish snapshot or nightly packages from the checked-out source commit.
    PublishPreview(release::publish_preview::Args),
    /// Tag and publish the verified merge of a managed release pull request.
    Release(release::Args),
    /// Open, refresh or close the managed release pull request.
    ReleasePr(release_pr::Args),
    /// Preview and write native release configuration for this repository.
    Init(init::Args),
    /// Update and stage release manifests and their internal dependencies.
    UpdateVersions(update_versions::Args),
    /// Serve read-only tools over MCP on stdin and stdout.
    Mcp,
    /// Predict the next release version and bump kind.
    Next(next::Args),
    /// Forecast a squash commit from a JSON message and changed paths on stdin.
    Impact(impact::Args),
    /// Preview the pending release notes as Markdown.
    Changelog(changelog::ChangelogArgs),
    /// List current and predicted versions for all components.
    Components(components::Args),
    /// Show how each unreleased commit contributes to the next version.
    Explain(notes::Args),
    /// Check a PR title or commit message and report its prospective bump.
    Lint(lint::Args),
    /// Diagnose release tags, history, configuration and unreleased commits.
    Doctor(prediction::ForecastArgs),
}

fn failure(command: &str, diagnostic: Diagnostic, json: bool) -> ExitCode {
    if json {
        output::failure(command, &diagnostic);
    } else {
        eprintln!("{diagnostic}");
    }
    ExitCode::from(2)
}

fn main() -> ExitCode {
    run(env::args_os().collect(), None)
}

fn version_color_enabled() -> bool {
    io::stdout().is_terminal()
        && env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
        && env::var("TERM").as_deref() != Ok("dumb")
        && env::var("CLICOLOR").as_deref() != Ok("0")
}

fn branded_version(colorterm: Option<&str>) -> String {
    let emerald = match colorterm {
        Some("truecolor" | "24bit") => "38;2;52;211;153",
        _ => "38;5;43",
    };
    let version = env!("CARGO_PKG_VERSION");
    format!("\x1b[1mbumpthis\x1b[{emerald}m!\x1b[0m {version}")
}

fn run(mut args: Vec<std::ffi::OsString>, runner: Option<ci_output::Provider>) -> ExitCode {
    // clap's built-in help subcommand treats trailing flags as subcommand names.
    // Read the global output mode even if parsing exits early (help or errors).
    let json_flag = args
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .position(|arg| arg == "--json");
    if let Some(position) = json_flag {
        args[1..=position + 1].rotate_right(1);
    }
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let json = json_flag.is_some();
            if !error.use_stderr() {
                if json {
                    let data = match error.kind() {
                        ErrorKind::DisplayVersion => {
                            serde_json::json!({"version": env!("CARGO_PKG_VERSION")})
                        }
                        _ => serde_json::json!({"help": error.to_string()}),
                    };
                    output::success("bumpthis", data);
                    return ExitCode::SUCCESS;
                }
                if error.kind() == ErrorKind::DisplayVersion && version_color_enabled() {
                    println!("{}", branded_version(env::var("COLORTERM").ok().as_deref()));
                    return ExitCode::SUCCESS;
                }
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
            return failure("bumpthis", diagnostic, json);
        }
    };
    match cli.command {
        Some(Command::Plugin(args)) => {
            plugin::run(args, cli.json).unwrap_or_else(|e| failure("plugin", e, cli.json))
        }
        Some(Command::Changeset(args)) => match changeset::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => failure("changeset", err, cli.json),
        },
        Some(Command::Publish(target)) => match publish::run(target, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => failure("publish", err, cli.json),
        },
        Some(Command::PublishPreview(args)) => {
            match release::publish_preview::run(args, cli.json) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => failure("publish-preview", err, cli.json),
            }
        }
        Some(Command::PrPreview { mode }) => match pr_preview::run(mode, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => failure("pr-preview", err, cli.json),
        },
        Some(Command::CiRun { provider, command }) => {
            if runner.is_some() {
                return failure("ci-run", ci_output::invalid_command(), cli.json);
            }
            match ci_output::arguments(provider, &command) {
                Ok(argv) => run(argv, Some(provider)),
                Err(err) => failure("ci-run", err, cli.json),
            }
        }
        Some(Command::Tui(args)) => match tui::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("tui", error, cli.json),
        },
        Some(Command::Release(args)) if args.dry_run => {
            dry_run::Plan::run("release-plan", cli.json, |plan| {
                release::preview(args, plan)
            })
        }
        Some(Command::Release(args)) => match release::run(args, cli.json, runner) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("release", error, cli.json),
        },
        Some(Command::ReleasePr(args)) if args.dry_run => {
            dry_run::Plan::run("release-pr-plan", cli.json, |plan| {
                release_pr::preview(args, plan)
            })
        }
        Some(Command::ReleasePr(args)) => match release_pr::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("release-pr", error, cli.json),
        },
        Some(Command::Init(args)) => match init::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("init", error, cli.json),
        },
        Some(Command::UpdateVersions(args)) => match update_versions::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("update-versions", error, cli.json),
        },
        Some(Command::Impact(args)) => match impact::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("impact", error, cli.json),
        },
        Some(Command::Changelog(args)) => match changelog::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("changelog", error, cli.json),
        },
        Some(Command::Components(args)) => match components::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("components", error, cli.json),
        },
        Some(Command::Next(args)) => match next::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("next", error, cli.json),
        },
        Some(Command::Lint(args)) => match lint::run(args, cli.json) {
            Ok(status) => status,
            Err(error) => failure("lint", error, cli.json),
        },
        Some(Command::Doctor(args)) => match doctor::run(args, cli.json) {
            Ok(status) => status,
            Err(error) => failure("doctor", error, cli.json),
        },
        Some(Command::Explain(args)) => match explain::run(args, cli.json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("explain", error, cli.json),
        },
        Some(Command::Mcp) => match bumpthis_mcp::serve_tools(
            std::io::stdin().lock(),
            std::io::stdout().lock(),
            &[
                bumpthis_mcp::next_build_tool(&|request| next::document(request.into())),
                bumpthis_mcp::explain_build_tool(&|request| explain::document(request.into())),
                bumpthis_mcp::lint_tool(&|request, title| lint::document(request.into(), title)),
                bumpthis_mcp::impact_tool(&impact::document),
                bumpthis_mcp::doctor_build_tool(&|request| doctor::document(request.into())),
                bumpthis_mcp::list_components_tool(&components::document),
                bumpthis_mcp::preview_changelog_tool(&|request| {
                    changelog::document(request.into())
                }),
            ],
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("MCP transport failed: {error}");
                ExitCode::from(2)
            }
        },
        None => {
            if cli.json {
                output::success("bumpthis", serde_json::json!({}));
            }
            ExitCode::SUCCESS
        }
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

    #[test]
    fn version_wordmark_resets_emerald_and_bold_before_the_version() {
        let version = env!("CARGO_PKG_VERSION");
        for colorterm in ["truecolor", "24bit"] {
            assert_eq!(
                super::branded_version(Some(colorterm)),
                format!("\x1b[1mbumpthis\x1b[38;2;52;211;153m!\x1b[0m {version}")
            );
        }
        assert_eq!(
            super::branded_version(None),
            format!("\x1b[1mbumpthis\x1b[38;5;43m!\x1b[0m {version}")
        );
    }
}
