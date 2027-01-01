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
mod self_update;
mod summary;
mod tui;
mod update_versions;
mod version_targets;

use bumpthis_core::{Diagnostic, Location};
use clap::{
    Subcommand,
    error::{ContextKind, ErrorKind},
};
use std::{
    env,
    io::{self, IsTerminal},
    process::ExitCode,
};
use zunder::{App, Globals, Outcome};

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
    /// Update a verified standalone installation.
    SelfUpdate(self_update::Args),
    #[command(name = "__install-receipt", hide = true)]
    InstallReceipt {
        assets: std::path::PathBuf,
        directory: std::path::PathBuf,
    },
    /// Serve read-only tools over MCP on stdin and stdout.
    Mcp,
    #[command(name = "__mcp-call", hide = true)]
    McpCall {
        #[arg(long)]
        mcp_tool: String,
        #[arg(long)]
        mcp_input: String,
    },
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

fn version_color_enabled(flags: &[&std::ffi::OsString]) -> bool {
    // Version is a clap early exit, before dispatch receives Globals.
    let color = flags.iter().enumerate().rev().find_map(|(i, flag)| {
        if *flag == "--color" {
            flags.get(i + 1)?.to_str()
        } else {
            flag.to_str()?.strip_prefix("--color=")
        }
    });
    match color {
        Some("never") => return false,
        Some("always") => return true,
        _ => {}
    }
    // Preserve the established terminal and CLICOLOR defaults.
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
    let flags: Vec<_> = args.iter().skip(1).take_while(|arg| *arg != "--").collect();
    let json = json_flag.is_some()
        || flags.iter().any(|arg| **arg == "--format=json")
        || flags
            .windows(2)
            .any(|pair| pair[0] == "--format" && pair[1] == "json");
    application(runner)
        .on_parse_error(|error| {
            if json_flag.is_some()
                && error.kind() == ErrorKind::DisplayHelp
                && let Some(help) = legacy_help(&args)
            {
                return parse_exit(help, true, &flags);
            }
            parse_exit(error, json, &flags)
        })
        .run_from(&args, io::stdout(), io::stderr())
}

// Keep the help text inside existing v1 JSON documents stable. The human
// help and new --format selector expose the complete set of shared flags.
fn legacy_help(args: &[std::ffi::OsString]) -> Option<clap::Error> {
    let root = clap::Command::new("bumpthis")
        .version(env!("CARGO_PKG_VERSION"))
        .about(env!("CARGO_PKG_DESCRIPTION"))
        .arg(
            clap::Arg::new("json")
                .long("json")
                .global(true)
                .help("Print the result as one versioned JSON document")
                .action(clap::ArgAction::SetTrue),
        );
    Command::augment_subcommands(root)
        .mut_subcommand("self-update", |command| command.hide(true))
        .try_get_matches_from(args)
        .err()
        .filter(|error| error.kind() == ErrorKind::DisplayHelp)
}

fn application(runner: Option<ci_output::Provider>) -> App<'static, Command> {
    App::new(
        "bumpthis",
        env!("CARGO_PKG_VERSION"),
        move |command, globals: &Globals| {
            let online = match &command {
                Command::Release(args) => args.write,
                Command::ReleasePr(args) => args.write,
                Command::Tui(_) => true,
                _ => false,
            };
            let notify = online
                && runner.is_none()
                && globals.format == "human"
                && !globals.quiet
                && !globals.no_input;
            let status = dispatch(command, globals.format == "json", globals.no_input, runner);
            if notify && status == ExitCode::SUCCESS {
                self_update::notice();
            }
            outcome(status)
        },
    )
    .about(env!("CARGO_PKG_DESCRIPTION"))
    .completion()
    .bare_with_globals(|globals| {
        if globals.format == "json" {
            output::success("bumpthis", serde_json::json!({}));
        }
        Outcome::Success(String::new())
    })
}

// Domain commands already wrote their single document, including diagnostics.
fn outcome(status: ExitCode) -> Outcome {
    if status == ExitCode::SUCCESS {
        Outcome::Success(String::new())
    } else if status == ExitCode::from(1) {
        Outcome::Finding(String::new())
    } else if status == ExitCode::from(130) {
        Outcome::Abort(String::new())
    } else {
        Outcome::Error(String::new())
    }
}

fn parse_exit(error: clap::Error, json: bool, flags: &[&std::ffi::OsString]) -> Outcome {
    if !error.use_stderr() {
        if json {
            let data = match error.kind() {
                ErrorKind::DisplayVersion => {
                    serde_json::json!({"version": env!("CARGO_PKG_VERSION")})
                }
                _ => serde_json::json!({"help": error.to_string()}),
            };
            output::success("bumpthis", data);
            return Outcome::Success(String::new());
        }
        if error.kind() == ErrorKind::DisplayVersion && version_color_enabled(flags) {
            return Outcome::Success(format!(
                "{}\n",
                branded_version(env::var("COLORTERM").ok().as_deref())
            ));
        }
        return Outcome::Success(error.to_string());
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
    outcome(failure("bumpthis", diagnostic, json))
}

fn mcp_tools() -> [bumpthis_mcp::Tool<'static>; 7] {
    [
        bumpthis_mcp::next_build_tool(&|request| next::document(request.into())),
        bumpthis_mcp::explain_build_tool(&|request| explain::document(request.into())),
        bumpthis_mcp::lint_tool(&|request, title| lint::document(request.into(), title)),
        bumpthis_mcp::impact_tool(&impact::document),
        bumpthis_mcp::doctor_build_tool(&|request| doctor::document(request.into())),
        bumpthis_mcp::list_components_tool(&components::document),
        bumpthis_mcp::preview_changelog_tool(&|request| changelog::document(request.into())),
    ]
}

fn dispatch(
    command: Command,
    json: bool,
    no_input: bool,
    runner: Option<ci_output::Provider>,
) -> ExitCode {
    match command {
        Command::Plugin(args) => {
            plugin::run(args, json).unwrap_or_else(|e| failure("plugin", e, json))
        }
        Command::Changeset(args) => match changeset::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => failure("changeset", err, json),
        },
        Command::Publish(target) => match publish::run(target, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => failure("publish", err, json),
        },
        Command::PublishPreview(args) => match release::publish_preview::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => failure("publish-preview", err, json),
        },
        Command::PrPreview { mode } => match pr_preview::run(mode, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => failure("pr-preview", err, json),
        },
        Command::CiRun { provider, command } => {
            if runner.is_some() {
                return failure("ci-run", ci_output::invalid_command(), json);
            }
            match ci_output::arguments(provider, &command) {
                Ok(mut argv) => {
                    if no_input {
                        argv.insert(1, "--no-input".into());
                    }
                    run(argv, Some(provider))
                }
                Err(err) => failure("ci-run", err, json),
            }
        }
        Command::Tui(_) if no_input => failure(
            "tui",
            Diagnostic::new(
                "tui.interactive",
                "The release UI requires interactive input.",
                "Run tui without --no-input.",
            ),
            json,
        ),
        Command::Tui(args) => match tui::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("tui", error, json),
        },
        Command::Release(args) if args.dry_run => {
            dry_run::Plan::run("release-plan", json, |plan| release::preview(args, plan))
        }
        Command::Release(args) => match release::run(args, json, runner) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("release", error, json),
        },
        Command::ReleasePr(args) if args.dry_run => {
            dry_run::Plan::run("release-pr-plan", json, |plan| {
                release_pr::preview(args, plan)
            })
        }
        Command::ReleasePr(args) => match release_pr::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("release-pr", error, json),
        },
        Command::Init(args) => match init::run(args, json, no_input) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("init", error, json),
        },
        Command::UpdateVersions(args) => match update_versions::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("update-versions", error, json),
        },
        Command::Impact(args) => match impact::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("impact", error, json),
        },
        Command::Changelog(args) => match changelog::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("changelog", error, json),
        },
        Command::Components(args) => match components::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("components", error, json),
        },
        Command::Next(args) => match next::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("next", error, json),
        },
        Command::Lint(args) => match lint::run(args, json) {
            Ok(status) => status,
            Err(error) => failure("lint", error, json),
        },
        Command::Doctor(args) => match doctor::run(args, json) {
            Ok(status) => status,
            Err(error) => failure("doctor", error, json),
        },
        Command::Explain(args) => match explain::run(args, json) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failure("explain", error, json),
        },
        Command::InstallReceipt { assets, directory } => {
            match self_update::receipt(&assets, &directory) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => failure("self-update", error, false),
            }
        }
        Command::SelfUpdate(args) => {
            self_update::run(args, json).unwrap_or_else(|e| failure("self-update", e, json))
        }
        Command::Mcp => {
            match bumpthis_mcp::serve_cli(io::stdin().lock(), io::stdout(), &mcp_tools()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("MCP transport failed: {error}");
                    ExitCode::from(2)
                }
            }
        }
        Command::McpCall {
            mcp_tool,
            mcp_input,
        } => {
            let result = bumpthis_mcp::cli_document(&mcp_tool, &mcp_input, &mcp_tools());
            let status = if result.is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            };
            println!("{}", result.unwrap_or_else(|error| error));
            status
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn command_definition_is_valid() {
        super::application(None).command().unwrap().debug_assert();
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
