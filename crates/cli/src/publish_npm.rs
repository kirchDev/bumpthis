//! Publish one prepared package without a managed release or a Git checkout.
use crate::release::registry::npm::trusted_command;
use bumpthis_core::{Diagnostic, StableVersion};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const REGISTRY: &str = "https://registry.npmjs.org/";

#[derive(clap::Args)]
pub struct Args {
    /// Prebuilt .tgz archive or package directory containing package.json.
    path: PathBuf,
    /// npm distribution tag.
    #[arg(long, default_value = "latest", value_parser = tag)]
    tag: String,
    /// Request a provenance attestation from npm.
    #[arg(long)]
    provenance: bool,
    /// Validate locally without publishing (the default).
    #[arg(long, conflicts_with = "write")]
    dry_run: bool,
    /// Publish publicly using GitHub Actions trusted publishing.
    #[arg(long)]
    write: bool,
}

fn tag(value: &str) -> Result<String, &'static str> {
    // Keep tags distinct from npm version ranges, including v1 and x.x.
    if value.starts_with(|c: char| c.is_ascii_alphabetic())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        && !value
            .strip_prefix('v')
            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        && !matches!(value.split('.').next(), Some("x" | "X" | "vx" | "vX"))
    {
        Ok(value.into())
    } else {
        Err("use a distribution tag such as latest, next or beta")
    }
}

fn invalid(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(
        "publish.npm",
        message,
        "Check the npm package and trusted publisher settings.",
    )
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    version: String,
    #[serde(default)]
    private: bool,
    #[serde(default, rename = "publishConfig")]
    config: serde_json::Map<String, Value>,
}

fn manifest(bytes: &[u8]) -> Result<Manifest, Diagnostic> {
    let package: Manifest = serde_json::from_slice(bytes)
        .map_err(|_| invalid("Expected package.json with a name and version."))?;
    if package.private {
        return Err(invalid("Cannot publish a private package."));
    }
    let valid = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['.', '_', '-'])
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    };
    let name = &package.name;
    let valid_name = match name.split_once('/') {
        Some((scope, part)) => scope.strip_prefix('@').is_some_and(valid) && valid(part),
        None => valid(name),
    };
    if !valid_name || name.len() > 214 {
        return Err(invalid("Invalid npm package name."));
    }
    let (base, pre) = package
        .version
        .split_once('-')
        .map_or((package.version.as_str(), None), |(base, pre)| {
            (base, Some(pre))
        });
    if package.version.contains('+')
        || StableVersion::parse(base).is_none()
        || pre.is_some_and(|p| {
            p.split('.').any(|s| {
                s.is_empty()
                    || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || (s.starts_with('0') && s.len() > 1 && s.bytes().all(|b| b.is_ascii_digit()))
            })
        })
    {
        return Err(invalid("Expected an npm version without build metadata."));
    }
    for (key, value) in &package.config {
        match key.as_str() {
            "registry" if value == REGISTRY || value == REGISTRY.trim_end_matches('/') => {}
            "access" if value == "public" => {}
            "tag" if value.is_string() => {}
            "provenance" if value.is_boolean() => {}
            _ => {
                return Err(invalid(
                    "Only public npmjs.org registry, access, tag and provenance settings are allowed in publishConfig.",
                ));
            }
        }
    }
    Ok(package)
}

fn stage(path: &Path, dir: &Path) -> Result<Manifest, Diagnostic> {
    let archive = dir.join("package.tgz");
    if path.is_dir() {
        let path = path
            .canonicalize()
            .map_err(|_| invalid("Cannot resolve package directory."))?;
        let source = fs::read(path.join("package.json"))
            .map_err(|_| invalid("Expected package.json in the package directory."))?;
        let package = manifest(&source)?;
        let result = trusted_command("pack", dir)
            .arg(path)
            .args(["--offline", "--ignore-scripts", "--workspaces=false"])
            .output()
            .map_err(|e| invalid(format!("Cannot run npm pack: {e}")))?;
        if !result.status.success() {
            return Err(invalid("npm pack failed."));
        }
        let name = package.name.trim_start_matches('@').replace('/', "-");
        fs::rename(
            dir.join(format!("{name}-{}.tgz", package.version)),
            &archive,
        )
        .map_err(|_| invalid("npm pack did not produce the expected archive."))?;
    } else if path.is_file() && path.extension().is_some_and(|ext| ext == "tgz") {
        fs::copy(path, &archive).map_err(|_| invalid("Cannot copy the npm archive."))?;
    } else {
        return Err(invalid("Expected a local .tgz file or package directory."));
    }

    // Inspect the same bytes npm will upload, without extracting files into the checkout.
    let tar = |args: &[&str]| {
        let result = Command::new("tar")
            .current_dir(dir)
            .env_remove("TAR_OPTIONS")
            .args(args)
            .output()
            .map_err(|e| invalid(format!("Cannot run tar: {e}")))?;
        if !result.status.success() {
            return Err(invalid("Cannot read the npm archive."));
        }
        Ok(result.stdout)
    };
    // npm strips the top directory. A second root could replace the inspected manifest.
    let listing = tar(&["-tzf", "package.tgz"])?;
    let entries = String::from_utf8_lossy(&listing);
    if entries.lines().any(|entry| {
        !entry.starts_with("package/")
            || entry.contains('\\')
            || entry
                .trim_end_matches('/')
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
    }) || entries
        .lines()
        .filter(|entry| entry.eq_ignore_ascii_case("package/package.json"))
        .count()
        != 1
    {
        return Err(invalid(
            "Expected one package/package.json under a single package/ root.",
        ));
    }
    manifest(&tar(&["-xOzf", "package.tgz", "package/package.json"])?)
}

fn publish_failure(result: &std::process::Output) -> Diagnostic {
    // npm may print credentials and authenticated URLs. Only accept complete code lines.
    let stderr = String::from_utf8_lossy(&result.stderr);
    let code = stderr
        .lines()
        .find_map(|line| {
            line.strip_prefix("npm error code ")
                .or_else(|| line.strip_prefix("npm ERR! code "))
        })
        .unwrap_or_default();
    let status = result.status;
    let hint = match code {
        "E401" | "ENEEDAUTH" => {
            "Check the package's trusted publisher workflow, environment and id-token: write permission."
        }
        "E403" => "Check package publish permissions and whether this version already exists.",
        "E404" => "Check the package name, scope and registry access.",
        "EPUBLISHCONFLICT" | "E409" => {
            "Check whether this version is already published before choosing a new version."
        }
        "EUSAGE" => "Check the publish options and npm provenance requirements.",
        "E429" | "E500" | "E502" | "E503" | "E504" => {
            "Check npm registry availability and retry later."
        }
        "ENOTFOUND" | "EAI_AGAIN" | "ECONNRESET" | "ECONNREFUSED" | "ETIMEDOUT" => {
            "Check network connectivity to the npm registry."
        }
        _ => {
            return Diagnostic::new(
                "publish.npm",
                format!("npm publish failed ({status})."),
                "Check the package, version and registry status before retrying.",
            );
        }
    };
    Diagnostic::new(
        "publish.npm",
        format!("npm publish failed ({status}, {code})."),
        hint,
    )
}

fn publish(args: &Args, dir: &Path) -> Result<(), Diagnostic> {
    if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || !env::var("ACTIONS_ID_TOKEN_REQUEST_URL").is_ok_and(|url| url.starts_with("https://"))
        || !env::var("ACTIONS_ID_TOKEN_REQUEST_TOKEN").is_ok_and(|token| !token.trim().is_empty())
    {
        return Err(invalid("Run in GitHub Actions with id-token: write."));
    }
    let version = trusted_command("--version", dir)
        .output()
        .map_err(|e| invalid(format!("Cannot run npm: {e}")))?;
    if !version.status.success()
        || !StableVersion::parse(String::from_utf8_lossy(&version.stdout).trim()).is_some_and(|v| {
            v.precedence(&StableVersion::parse("11.5.1").unwrap())
                .is_ge()
        })
    {
        return Err(invalid("Trusted publishing requires npm 11.5.1 or later."));
    }
    let mut command = trusted_command("publish", dir);
    command
        .args([
            "./package.tgz",
            "--access=public",
            "--ignore-scripts",
            "--workspaces=false",
        ])
        .arg(format!("--registry={REGISTRY}"))
        .arg(format!("--tag={}", args.tag));
    if args.provenance {
        command.arg("--provenance");
    }
    let result = command
        .output()
        .map_err(|e| invalid(format!("Cannot run npm publish: {e}")))?;
    if !result.status.success() {
        return Err(publish_failure(&result));
    }
    Ok(())
}

pub fn run(args: Args, json: bool) -> Result<(), Diagnostic> {
    let dir = tempfile::tempdir().map_err(|e| invalid(format!("Cannot stage npm package: {e}")))?;
    let package = stage(&args.path, dir.path())?;
    if args.write {
        publish(&args, dir.path())?;
    }
    if json {
        crate::output::success(
            "publish",
            json!({
                "registry": REGISTRY, "name": package.name, "version": package.version,
                "tag": args.tag, "access": "public", "provenance": args.provenance, "published": args.write,
            }),
        );
    } else {
        let action = if args.write {
            "Published"
        } else {
            "Dry run: would publish"
        };
        println!(
            "{action} {}@{} publicly to {REGISTRY} with tag {}",
            package.name, package.version, args.tag
        );
    }
    Ok(())
}
