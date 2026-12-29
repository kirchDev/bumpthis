use bumpthis_config::version_files::package_name;
use bumpthis_core::Diagnostic;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(clap::Subcommand)]
pub enum Target {
    /// Publish a prepared npm archive or package directory.
    Npm(crate::publish_npm::Args),
    /// Show the crates.io upload plan, or publish with Cargo's credentials.
    CratesIo {
        /// Select one crate, including a member of a workspace.
        #[arg(long, default_value = "Cargo.toml")]
        manifest_path: PathBuf,
        /// Comma-separated Cargo features to enable.
        #[arg(long, value_delimiter = ',', value_parser = clap::builder::NonEmptyStringValueParser::new())]
        features: Vec<String>,
        /// Require Cargo.lock to be present and up to date.
        #[arg(long)]
        locked: bool,
        /// Run cargo publish. By default, only show the plan.
        #[arg(long)]
        write: bool,
    },
}

pub(crate) fn valid_crate_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

pub(crate) fn cargo_command(action: &str, name: &str, manifest: &Path) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.args([
        action,
        "--registry",
        "crates-io",
        "--package",
        name,
        "--manifest-path",
    ])
    .arg(manifest);
    cmd
}

fn invalid(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "publish.crates_io",
        message,
        "Check the crate manifest, Cargo options and crates.io credentials.",
    )
}

pub fn run(target: Target, json: bool) -> Result<(), Diagnostic> {
    let (manifest_path, features, locked, write) = match target {
        Target::Npm(args) => return crate::publish_npm::run(args, json),
        Target::CratesIo {
            manifest_path,
            features,
            locked,
            write,
        } => (manifest_path, features, locked, write),
    };
    let source = fs::read_to_string(&manifest_path)
        .map_err(|e| invalid(format!("Cannot read {}: {e}", manifest_path.display())))?;
    let name = package_name("Cargo.toml", &source)?;
    if !valid_crate_name(&name) {
        return Err(invalid("Invalid crates.io package name."));
    }
    let mut cargo = cargo_command("publish", &name, &manifest_path);
    if !features.is_empty() {
        cargo.arg("--features").arg(features.join(","));
    }
    if locked {
        cargo.arg("--locked");
    }
    if write {
        // The calling job owns the Cargo credential and its lifecycle.
        let status = cargo
            .env_remove("ACTIONS_ID_TOKEN_REQUEST_TOKEN")
            .env_remove("ACTIONS_ID_TOKEN_REQUEST_URL")
            .stdout(Stdio::null())
            .status()
            .map_err(|e| invalid(format!("Cannot run cargo publish: {e}")))?;
        if !status.success() {
            return Err(invalid(format!("cargo publish failed ({status}).")));
        }
    }
    if json {
        crate::output::success(
            "publish",
            serde_json::json!({
                "registry": "crates-io", "package": name, "manifestPath": manifest_path.to_string_lossy(),
                "features": features, "locked": locked, "published": write,
            }),
        );
    } else if write {
        println!("Published {name} to crates.io.");
    } else {
        let args = shell_words::join(cargo.get_args().map(|arg| arg.to_string_lossy()));
        println!("Dry run: cargo {args}");
    }
    Ok(())
}
