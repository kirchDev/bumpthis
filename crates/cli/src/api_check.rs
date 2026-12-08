//! Compare committed Rust APIs for advisory checks and configured release minimums.
use std::{path::Path, process::Command};

use bumpthis_config::Config;
use bumpthis_core::{Bump, Diagnostic, VersionStage};
use bumpthis_git::{ApiSnapshots, BuildTarget, Release, ReleaseState};
use serde_json::{Value, json};

use crate::{prediction::Prediction, repository::RepositoryArgs};

pub struct Evidence {
    baseline: String,
    pub checked: String,
    pub required: Bump,
    change: String,
}

impl Evidence {
    pub fn json(&self) -> Value {
        json!({"status":"checked", "baseline": self.baseline, "checkedCommit": self.checked,
            "required": self.required.to_string(), "change": self.change})
    }

    pub fn invalid_override(&self) -> Diagnostic {
        Diagnostic::new(
            "api.override_below_minimum",
            format!("The forced version is below the API minimum. {self}"),
            "Raise or remove the forced version.",
        )
    }
}

impl std::fmt::Display for Evidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Rust API check from {} to {} requires {} ({})",
            self.baseline, self.checked, self.required, self.change
        )
    }
}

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
    match args
        .select(config, "next")
        .and_then(|(_, component)| measure(&args.path, prediction, config, component))
        .map(|e| e.required)
    {
        Ok(detected) if detected > prediction.bump => ApiCheck::Warning {
            claimed: prediction.bump,
            detected,
        },
        Ok(_) => ApiCheck::Ok,
        Err(reason) => ApiCheck::Unavailable(reason),
    }
}

pub(crate) struct Inputs<'a> {
    snapshots: ApiSnapshots,
    release: &'a Release,
    head: &'a BuildTarget,
    package: Option<String>,
    directory: &'a Path,
}

pub(crate) fn inputs<'a>(
    path: &Path,
    state: &'a ReleaseState,
    config: &Config,
    component: Option<&'a bumpthis_config::Component>,
) -> Result<Inputs<'a>, Diagnostic> {
    let release = state.last_release.as_ref().ok_or_else(|| {
        Diagnostic::new(
            "api.no_baseline",
            "No release tag is available for comparison.",
            "Fetch the last release tag or run the check after the first tagged release.",
        )
    })?;
    let head = state.target.as_ref().ok_or_else(|| {
        Diagnostic::new(
            "api.no_target",
            "HEAD has no target commit.",
            "Check out the revision to compare.",
        )
    })?;
    let snapshots = ApiSnapshots::new(path, &release.commit, &head.id)?;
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
    let package = if component.map_or(config.api_minimum, |c| c.api_minimum) {
        let manifest = std::fs::read_to_string(current.join("Cargo.toml")).map_err(|error| {
            Diagnostic::new(
                "api.invalid_manifest",
                error.to_string(),
                "Select a readable committed Cargo package manifest.",
            )
        })?;
        Some(bumpthis_config::version_files::package_name(
            "Cargo.toml",
            &manifest,
        )?)
    } else {
        None
    };
    Ok(Inputs {
        snapshots,
        release,
        head,
        package,
        directory,
    })
}

pub fn measure(
    path: &Path,
    prediction: &Prediction,
    config: &Config,
    component: Option<&bumpthis_config::Component>,
) -> Result<Evidence, Diagnostic> {
    let Inputs {
        snapshots,
        release,
        head,
        package,
        directory,
    } = inputs(path, &prediction.state, config, component)?;
    let rules = config.rules_for(component);
    let current = snapshots.current().join(directory);
    let baseline = snapshots.baseline().join(directory);
    // Probe the checker's release thresholds. Exit 100 is a lint failure;
    // a build or invocation failure gives no evidence about API compatibility.
    let below_one = release.version.stage() == VersionStage::BelowOne;
    let (required, change) =
        if let Some(patch) = violations(&current, &baseline, package.as_deref(), "patch")? {
            if let Some(minor) = violations(&current, &baseline, package.as_deref(), "minor")? {
                let bump = if below_one && rules.breaking_as_minor_before_one {
                    Bump::Minor
                } else {
                    Bump::Major
                };
                (bump, format!("breaking public API change{minor}"))
            } else {
                let bump = if below_one && rules.feature_as_patch_before_one {
                    Bump::Patch
                } else {
                    Bump::Minor
                };
                (bump, format!("additive public API change{patch}"))
            }
        } else {
            (Bump::None, "compatible public API".into())
        };
    Ok(Evidence {
        baseline: release.commit.clone(),
        checked: head.id.clone(),
        required,
        change,
    })
}

fn violations(
    current: &Path,
    baseline: &Path,
    package: Option<&str>,
    release_type: &str,
) -> Result<Option<String>, Diagnostic> {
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
    command.arg("semver-checks");
    if let Some(package) = package {
        command.args(["--package", package]);
    }
    let output = command
        .current_dir(current)
        .env("CARGO_NET_OFFLINE", "true")
        .arg("--manifest-path")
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
        Some(0) => Ok(None),
        Some(100) => {
            // Keep lint identifiers, without copying build logs into release notes.
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let lints: std::collections::BTreeSet<_> = stdout
                .lines()
                .chain(stderr.lines())
                .filter_map(|line| {
                    line.trim()
                        .strip_prefix("--- failure ")
                        .and_then(|line| line.split_once(": ").map(|(id, _)| id))
                })
                .filter(|lint| lint.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
                .collect();
            Ok(Some(if lints.is_empty() {
                String::new()
            } else {
                format!(": {}", lints.into_iter().collect::<Vec<_>>().join(", "))
            }))
        }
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
