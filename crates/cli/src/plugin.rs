use std::{path::PathBuf, process::ExitCode};

use bumpthis_core::Diagnostic;
use clap::{Args, Subcommand};
use serde_json::json;

#[derive(Args)]
pub struct PluginArgs {
    #[command(subcommand)]
    action: Action,
    /// Repository to inspect.
    #[arg(long, global = true, default_value = ".")]
    path: PathBuf,
}

#[derive(Subcommand)]
enum Action {
    /// Verify configured plugins offline.
    List,
    /// Fetch HTTPS plugins for this platform and verify local plugins.
    Install,
}

pub fn run(args: PluginArgs, json_output: bool) -> Result<ExitCode, Diagnostic> {
    let root = bumpthis_git::worktree_root(&args.path)?;
    let config = bumpthis_config::load_preview(&root)?.config;
    let mut plugins = Vec::new();
    let mut healthy = true;
    for (name, plugin) in config.plugins {
        let result = match args.action {
            Action::List => plugin.verified_bytes(&name, &root, None).map(drop),
            Action::Install => plugin.install(&name, &root),
        };
        let mut entry = json!({"name":name,"kind":plugin.kind,"status":"verified"});
        match result {
            Ok(()) => {
                if !json_output {
                    println!("{name}: verified");
                }
            }
            Err(error) if matches!(args.action, Action::List) => {
                healthy = false;
                entry["status"] = json!(match error.code {
                    "plugin.missing" => "missing",
                    "plugin.pin_mismatch" => "changed",
                    _ => "invalid",
                });
                if !json_output {
                    println!("{} {}", error.message, error.suggestion);
                }
                entry["diagnostic"] = json!(error);
            }
            Err(error) => return Err(error),
        }
        plugins.push(entry);
    }
    if json_output {
        crate::output::success("plugin", json!({"plugins":plugins}));
    } else if plugins.is_empty() {
        println!("No plugins configured.");
    }
    Ok(if healthy {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
