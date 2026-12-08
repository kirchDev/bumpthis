use super::{Diagnostic, Package, Path};
use bumpthis_core::StableVersion;
use serde::Deserialize;
use std::env;
use std::process::Command;

#[derive(Deserialize)]
struct Pack {
    name: String,
    version: String,
    filename: String,
    integrity: String,
}

pub(super) fn validate(pkg: &Package) -> Result<(), Diagnostic> {
    let mut parts = pkg.name.split('/');
    let valid = |s: &str| {
        !s.is_empty()
            && !s.starts_with(['.', '-'])
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    };
    let name = parts.next().unwrap();
    let valid_name = match parts.next() {
        None => valid(name),
        Some(sub) => {
            name.strip_prefix('@').is_some_and(valid) && valid(sub) && parts.next().is_none()
        }
    };
    if !valid_name {
        return Err(pkg.error("Invalid npm registry package name."));
    }
    Ok(())
}

pub(super) fn registry_args(
    name: &str,
    source: &str,
    trusted: bool,
) -> Result<Vec<String>, &'static str> {
    // npm applies publishConfig only to publication. Give the metadata read the
    // same registry override, including a scoped package's registry selection.
    let manifest: serde_json::Value =
        serde_json::from_str(source).map_err(|_| "Invalid npm manifest.")?;
    let config = &manifest["publishConfig"];
    let scope_key = name
        .split_once('/')
        .map(|(scope, _)| format!("{scope}:registry"));
    if trusted
        && let Some(keys) = config.as_object()
        && keys.keys().any(|key| {
            !matches!(key.as_str(), "registry" | "access" | "tag" | "provenance")
                && Some(key) != scope_key.as_ref()
        })
    {
        return Err(
            "Trusted npm publishing accepts only registry, access, tag and provenance in publishConfig.",
        );
    }
    let mut registry_args = Vec::new();
    let mut keys = vec!["registry".to_owned()];
    if let Some((scope, _)) = name.split_once('/') {
        keys.push(format!("{scope}:registry"));
    }
    for key in keys {
        if let Some(value) = config.get(&key) {
            let registry = value.as_str().ok_or("Invalid npm publish registry.")?;
            registry_args.push(format!("--{key}={registry}"));
        }
    }
    Ok(registry_args)
}

pub(super) fn publish(
    pkg: &Package,
    dir: &Path,
    artifacts: &Path,
    registry_args: &[String],
    create: bool,
) -> Result<(), Diagnostic> {
    validate(pkg)?;
    let npm = |action: &str| {
        let mut cmd = Command::new("npm");
        cmd.current_dir(dir).arg(action);
        cmd
    };
    let packed = pkg.checked(
        npm("pack")
            .args([
                ".",
                "--ignore-scripts",
                "--workspaces=false",
                "--json",
                "--pack-destination",
            ])
            .arg(artifacts),
    )?;
    let [pack]: [Pack; 1] =
        serde_json::from_slice(&packed).map_err(|_| pkg.error("Invalid npm pack metadata."))?;
    let filename = format!(
        "{}-{}.tgz",
        pkg.name.trim_start_matches('@').replace('/', "-"),
        pkg.version.as_str()
    );
    if pack.name != pkg.name
        || pack.version != pkg.version.as_str()
        || pack.filename != filename
        || !pack.integrity.strip_prefix("sha512-").is_some_and(|s| {
            s.len() == 88
                && s.ends_with("==")
                && s.bytes()
                    .take(86)
                    .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
        })
    {
        return Err(pkg.error("Cannot verify npm pack identity or SHA-512 integrity."));
    }
    let spec = format!("{}@{}", pkg.name, pkg.version.as_str());
    let public_registry = [format!("--registry={NPM_REGISTRY}")];
    let registry_args = if pkg.oidc {
        check_registry(pkg, dir, registry_args)?;
        &public_registry[..]
    } else {
        registry_args
    };
    let registry_command = |action: &str| {
        let mut cmd = npm(action);
        if pkg.oidc {
            // npm can fall back to a configured token after an OIDC rejection.
            // Use an empty project prefix and separate, absent config files.
            cmd.current_dir(artifacts)
                .env_clear()
                .env("HOME", artifacts)
                .arg(format!("--prefix={}", artifacts.display()))
                .env("NPM_CONFIG_USERCONFIG", artifacts.join("user.npmrc"))
                .env("NPM_CONFIG_GLOBALCONFIG", artifacts.join("global.npmrc"))
                .env("NPM_CONFIG_CACHE", artifacts.join("npm-cache"));
            for (key, value) in env::vars_os() {
                let name = key.to_string_lossy();
                if name == "PATH"
                    || name == "CI"
                    || name == "TMPDIR"
                    || (action == "publish"
                        && (name.starts_with("GITHUB_") && name != "GITHUB_TOKEN"
                            || name.starts_with("RUNNER_")
                            || matches!(
                                name.as_ref(),
                                "ACTIONS_ID_TOKEN_REQUEST_URL" | "ACTIONS_ID_TOKEN_REQUEST_TOKEN"
                            )))
                {
                    cmd.env(key, value);
                }
            }
        }
        cmd
    };
    let lookup = || {
        let response = pkg.output(
            registry_command("view")
                .arg(&spec)
                .args(registry_args)
                .args([
                    "--json",
                    "--prefer-online",
                    "--offline=false",
                    "--workspaces=false",
                    "--cache",
                ])
                .arg(artifacts.join("npm-cache")),
        )?;
        let record: serde_json::Value = serde_json::from_slice(&response.stdout)
            .map_err(|_| pkg.error("Cannot read npm registry metadata."))?;
        if !response.status.success() {
            return match record.pointer("/error/code").and_then(|v| v.as_str()) {
                Some("E404") => Ok(None),
                Some("E401" | "E403") if pkg.oidc => Err(pkg.error(UNREADABLE_PACKAGE)),
                _ => Err(pkg.error("npm registry lookup failed.")),
            };
        }
        if record["name"] != pkg.name || record["version"] != pkg.version.as_str() {
            return Err(pkg.error("Unexpected npm registry package identity."));
        }
        record
            .pointer("/dist/integrity")
            .and_then(|v| v.as_str())
            .map(|v| Some(v.to_owned()))
            .ok_or_else(|| pkg.error("Missing npm registry integrity."))
    };
    pkg.reconcile(&pack.integrity, create, lookup, || {
        if pkg.oidc {
            let version = pkg.checked(&mut registry_command("--version"))?;
            let minimum = StableVersion::parse("11.5.1").unwrap();
            if !std::str::from_utf8(&version)
                .ok()
                .and_then(|v| StableVersion::parse(v.trim()))
                .is_some_and(|v| v.precedence(&minimum).is_ge())
            {
                return Err(pkg.error("Trusted publishing requires npm 11.5.1 or later."));
            }
            let response = pkg.output(
                registry_command("view")
                    .arg(&pkg.name)
                    .args(registry_args)
                    .args(["name", "--json", "--prefer-online"]),
            )?;
            if !response.status.success() {
                let record: serde_json::Value =
                    serde_json::from_slice(&response.stdout).unwrap_or_default();
                if matches!(
                    record.pointer("/error/code").and_then(|v| v.as_str()),
                    Some("E404" | "E401" | "E403")
                ) {
                    return Err(pkg.error(UNREADABLE_PACKAGE));
                }
                return Err(pkg.error("npm package lookup failed."));
            }
            super::trusted::identity(pkg)?;
        }
        let mut upload = registry_command("publish");
        upload
            .arg(artifacts.join(filename))
            .args(registry_args)
            .args(["--ignore-scripts", "--workspaces=false"]);
        if let Some(channel) = pkg.version.candidate_channel() {
            upload.arg(format!("--tag={}", channel.as_str()));
        }
        pkg.checked(&mut upload).map_err(|err| {
            if pkg.oidc {
                pkg.error(&format!("npm publish failed. {}", super::trusted::SETUP))
            } else {
                err
            }
        })?;
        Ok(())
    })
}

const UNREADABLE_PACKAGE: &str = "Cannot read npm package metadata anonymously. If the package does not exist yet, publish its first version once with a registry credential and configure a trusted publisher. If it is private, use token-based publishing.";
const NPM_REGISTRY: &str = "https://registry.npmjs.org/";

pub(super) fn published_version(pkg: &Package) -> Result<bool, Diagnostic> {
    let endpoint = format!("{NPM_REGISTRY}{}", pkg.name.replace('/', "%2F"));
    let (body, status) = pkg.registry_get(&endpoint)?;
    match status.as_str() {
        "200" => {
            let metadata: serde_json::Value = serde_json::from_str(&body)
                .map_err(|_| pkg.error("Cannot read npm registry metadata."))?;
            if metadata["name"] != pkg.name {
                return Err(pkg.error("Unexpected npm registry package identity."));
            }
            let versions = metadata["versions"]
                .as_object()
                .ok_or_else(|| pkg.error("Missing npm versions."))?;
            Ok(versions.contains_key(pkg.version.as_str()))
        }
        "401" | "403" | "404" => Err(pkg.error(UNREADABLE_PACKAGE)),
        _ => Err(pkg.error("npm package lookup failed.")),
    }
}

pub(super) fn registry_is_verifiable(
    pkg: &Package,
    repo: &bumpthis_forge::IntegratedRelease,
    args: &[String],
) -> Result<bool, Diagnostic> {
    let project = bumpthis_config::npm_project_dir(repo.path(), repo.commit.as_str(), &pkg.dir)?;
    let path = project.join(".npmrc").to_string_lossy().replace('\\', "/");
    let files = bumpthis_git::read_root_files(repo.path(), repo.commit.as_str(), &[&path])?;
    let config = match files.get(&path) {
        Some(bumpthis_git::RootFile::Regular(bytes)) => {
            std::str::from_utf8(bytes).unwrap_or_default()
        }
        _ => "",
    };
    let scope_key = pkg
        .name
        .split_once('/')
        .map(|(scope, _)| format!("{scope}:registry"));
    for key in scope_key.iter().map(String::as_str).chain(["registry"]) {
        let prefix = format!("--{key}=");
        let manifest = args.iter().find_map(|arg| arg.strip_prefix(&prefix));
        let environment = ["npm_config_", "NPM_CONFIG_"].iter().find_map(|prefix| {
            env::var(format!("{prefix}{key}"))
                .ok()
                .or_else(|| env::var(format!("{prefix}{}", key.to_ascii_uppercase())).ok())
        });
        let project = config
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().trim_matches(['\'', '"']))
            .next_back();
        if let Some(url) = manifest.or(environment.as_deref()).or(project) {
            // npm resolves interpolated settings and user config when the write runs.
            if url.contains("${") {
                return Ok(false);
            }
            if url.trim_end_matches('/') != NPM_REGISTRY.trim_end_matches('/') {
                return Err(
                    pkg.error("Trusted npm publishing requires https://registry.npmjs.org/.")
                );
            }
            break;
        }
    }
    Ok(true)
}

fn check_registry(pkg: &Package, dir: &Path, overrides: &[String]) -> Result<(), Diagnostic> {
    let scope_key = pkg
        .name
        .split_once('/')
        .map(|(scope, _)| format!("{scope}:registry"));
    // A member's effective .npmrc belongs to its npm workspace root.
    let prefix = pkg.checked(Command::new("npm").current_dir(dir).arg("prefix"))?;
    let root = std::str::from_utf8(&prefix)
        .map_err(|_| pkg.error("Invalid npm project prefix."))?
        .trim_end_matches(['\r', '\n']);
    for key in scope_key.iter().map(String::as_str).chain(["registry"]) {
        let out = pkg.checked(
            Command::new("npm")
                .current_dir(root)
                .args(["config", "get", key, "--workspaces=false"])
                .args(overrides),
        )?;
        let url = std::str::from_utf8(&out).unwrap_or("").trim();
        if key != "registry" && matches!(url, "undefined" | "null" | "") {
            continue;
        }
        if url.trim_end_matches('/') == NPM_REGISTRY.trim_end_matches('/') {
            return Ok(());
        }
        break;
    }
    Err(pkg.error("Trusted npm publishing requires https://registry.npmjs.org/."))
}
