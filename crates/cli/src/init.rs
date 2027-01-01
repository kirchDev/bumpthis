use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
};

use bumpthis_config::init::InitPlan;
use bumpthis_core::Diagnostic;

#[derive(clap::Args)]
pub struct Args {
    /// Foreign configuration filename to import when several sources exist.
    #[arg(long, value_name = "FILENAME")]
    config_source: Option<String>,
    /// Accept listed settings that do not affect version calculation.
    #[arg(long)]
    accept_omissions: bool,
    /// Replace the existing native configuration after showing the preview.
    #[arg(long)]
    overwrite: bool,
    /// Repository to initialize.
    #[arg(long, default_value = ".")]
    path: PathBuf,
}

pub fn run(args: Args, json: bool, no_input: bool) -> Result<(), Diagnostic> {
    let plan = InitPlan::prepare(&args.path, args.config_source.as_deref())?;
    let preview = if json {
        &mut io::stderr() as &mut dyn Write
    } else {
        &mut io::stdout()
    };
    preview
        .write_all(plan.contents.as_bytes())
        .and_then(|()| preview.flush())
        .map_err(|e| {
            Diagnostic::new(
                "cli.preview_failed",
                e.to_string(),
                "Retry with a writable output stream.",
            )
        })?;
    if let Some(omissions) = &plan.omissions {
        eprintln!("{omissions}");
        if !args.accept_omissions {
            confirm(
                no_input,
                "Write the configuration with these omissions?",
                "--accept-omissions",
            )?;
        }
    }
    if plan.replaces_existing() && !args.overwrite {
        confirm(
            no_input,
            &format!("Replace {}?", plan.destination().display()),
            "--overwrite",
        )?;
    }
    plan.write()?;
    if json {
        crate::output::success(
            "init",
            serde_json::json!({"path": plan.destination().display().to_string(), "contents": plan.contents}),
        );
    }
    Ok(())
}

fn confirm(no_input: bool, question: &str, flag: &str) -> Result<(), Diagnostic> {
    if !no_input && io::stdin().is_terminal() {
        eprint!("{question} [y/N] ");
        let mut reply = String::new();
        io::stdin().read_line(&mut reply).map_err(|e| {
            Diagnostic::new("cli.confirmation_failed", e.to_string(), "Retry init.")
        })?;
        if matches!(reply.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Ok(());
        }
    }
    Err(Diagnostic::new(
        "cli.confirmation_required",
        question,
        format!("Confirm interactively or pass {flag}."),
    ))
}
