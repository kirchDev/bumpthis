//! Optional, advisory Rust API comparison for next.
use std::{path::Path, process::Command};

use bumpthis_config::Config;
use bumpthis_core::{Bump, Diagnostic, VersionStage};
use bumpthis_git::ApiSnapshots;
use serde_json::{Value, json};

use crate::{prediction::Prediction, repository::RepositoryArgs};

pub enum ApiCheck {
    Ok,
    Warning { claimed: Bump, detected: Bump },
    Unavailable(Diagnostic),
}

impl ApiCheck {
    pub fn json(&self) -> Value {
        match self {
            Self::Ok => json!({"status":"ok"}),
            Self::Warning { claimed, detected } => json!({
                "status":"warning", "claimed":claimed.to_string(), "detected":detected.to_string(),
            }),
            Self::Unavailable(reason) => json!({"status":"unavailable","diagnostic": reason}),
        }
    }

    pub fn print(&self) {
        match self {
            Self::Ok => eprintln!("API check passed."),
            Self::Warning { claimed, detected } => eprintln!(
                "warning: the predicted bump is {claimed}, but the public API change requires {detected}."
            ),
            Self::Unavailable(reason) => eprintln!(
                "API check unavailable: {}\nhelp: {}",
                reason.message, reason.suggestion
            ),
        }
    }
}

pub fn compare(args: &RepositoryArgs, prediction: &Prediction, config: &Config) -> ApiCheck {
    match measured_bump(args, prediction, config) {
        Ok(detected) if detected > prediction.bump => ApiCheck::Warning {
            claimed: prediction.bump,
            detected,
        },
        Ok(_) => ApiCheck::Ok,
        Err(reason) => ApiCheck::Unavailable(reason),
    }
}

fn measured_bump(
    args: &RepositoryArgs,
    prediction: &Prediction,
    config: &Config,
) -> Result<Bump, Diagnostic> {
    let release = prediction.state.last_release.as_ref().ok_or_else(|| {
        Diagnostic::new(
            "api.no_baseline",
            "No release tag is available for comparison.",
            "Fetch the last release tag or run the check after the first tagged release.",
        )
    })?;
    let head = prediction.state.target.as_ref().ok_or_else(|| {
        Diagnostic::new(
            "api.no_target",
            "HEAD has no target commit.",
            "Check out the revision to compare.",
        )
    })?;
    let snapshots = ApiSnapshots::new(&args.path, &release.commit, &head.id)?;
    let (_, component) = args.select(config, "next")?;
    let rules = config.rules_for(component);
    let directory = component.map_or(Path::new(""), |c| c.path.as_path());
    let current = snapshots.current().join(directory);
    let baseline = snapshots.baseline().join(directory);
    for (revision, path) in [("baseline", &baseline), ("target", &current)] {
        if !path.join("Cargo.toml").is_file() {
            return Err(Diagnostic::new(
                "api.missing_manifest",
                format!("The {revision} revision has no Cargo.toml at the selected crate root."),
                "Select a Rust library with a committed manifest at both revisions.",
            ));
        }
    }
    // Probe the checker's release thresholds. Exit 100 is a lint failure;
    // a build or invocation failure gives no evidence about API compatibility.
    if !violates(&current, &baseline, "patch")? {
        return Ok(Bump::None);
    }
    let below_one = release.version.stage() == VersionStage::BelowOne;
    if violates(&current, &baseline, "minor")? {
        return Ok(if below_one && rules.breaking_as_minor_before_one {
            Bump::Minor
        } else {
            Bump::Major
        });
    }
    Ok(if below_one && rules.feature_as_patch_before_one {
        Bump::Patch
    } else {
        Bump::Minor
    })
}

fn violates(current: &Path, baseline: &Path, release_type: &str) -> Result<bool, Diagnostic> {
    let mut command = Command::new("cargo-semver-checks");
    command.env_clear();
    for key in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "SystemRoot",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "TMPDIR",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let output = command
        .current_dir(current)
        .env("CARGO_NET_OFFLINE", "true")
        .args(["semver-checks", "--manifest-path"])
        .arg(current.join("Cargo.toml"))
        .arg("--baseline-root")
        .arg(baseline)
        .args(["--release-type", release_type, "--color", "never"])
        .output()
        .map_err(|e| {
            Diagnostic::new(
                "api.checker_unavailable",
                format!("Could not run cargo-semver-checks: {e}"),
                "Install cargo-semver-checks and put its executable on PATH.",
            )
        })?;
    match output.status.code() {
        Some(0) => Ok(false),
        Some(100) => Ok(true),
        _ => Err(Diagnostic::new(
            "api.checker_failed",
            format!(
                "cargo-semver-checks failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            "Check that both revisions contain a buildable Rust library and cache its Cargo dependencies for offline use.",
        )),
    }
}
