use super::{Diagnostic, Package, Path};
use bumpthis_core::StableVersion;
use serde::Deserialize;
use std::process::Command;
use std::{env, fs};

#[derive(Deserialize)]
struct Pack {
    name: String,
    version: String,
    filename: String,
    integrity: String,
}

pub(super) fn publish(
    pkg: &Package,
    root: &Path,
    artifacts: &Path,
    create: bool,
) -> Result<(), Diagnostic> {
    let member = root.join(&pkg.dir);
    let dir = member.as_path();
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
    // npm applies publishConfig only to publication. Give the metadata read the
    // same registry override, including a scoped package's registry selection.
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(dir.join("package.json")).map_err(|e| pkg.error(&e.to_string()))?,
    )
    .map_err(|_| pkg.error("Invalid npm manifest."))?;
    let config = &manifest["publishConfig"];
    let mut registry_args = Vec::new();
    let scope_key = pkg
        .name
        .split_once('/')
        .map(|(scope, _)| format!("{scope}:registry"));
    for key in ["registry"].into_iter().chain(scope_key.as_deref()) {
        if let Some(value) = config.get(key) {
            let registry = value
                .as_str()
                .ok_or_else(|| pkg.error("Invalid npm publish registry."))?;
            registry_args.push(format!("--{key}={registry}"));
        }
    }
    let (registry_dir, url) =
        effective_registry(pkg, root, dir, scope_key.as_deref(), &registry_args)?;
    if pkg.oidc {
        check_trusted_registry(pkg, config, scope_key.as_deref(), &url)?;
        registry_args = vec![format!("--registry={NPM_REGISTRY}")];
    } else {
        registry_args = vec![format!("--registry={url}")];
        if let Some(key) = &scope_key {
            registry_args.push(format!("--{key}={url}"));
        }
    }
    let registry_command = |action: &str| {
        let mut cmd = npm(action);
        cmd.current_dir(&registry_dir);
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
                .args(&registry_args)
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
                    .args(&registry_args)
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
            .args(&registry_args)
            .args(["--ignore-scripts", "--workspaces=false"]);
        if let Some(channel) = pkg.version.preview_channel() {
            let response = pkg.output(
                registry_command("view")
                    .arg(format!("{}@{channel}", pkg.name))
                    .args(registry_args.iter())
                    .args([
                        "version",
                        "--json",
                        "--prefer-online",
                        "--offline=false",
                        "--workspaces=false",
                    ]),
            )?;
            super::preview::check_dist_tag(pkg, dir, channel, response)?;
            upload.arg(format!("--tag={channel}"));
        } else if let Some(channel) = pkg.version.candidate_channel() {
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

fn check_trusted_registry(
    pkg: &Package,
    config: &serde_json::Value,
    scope_key: Option<&str>,
    url: &str,
) -> Result<(), Diagnostic> {
    if let Some(keys) = config.as_object()
        && keys.keys().any(|key| {
            !matches!(key.as_str(), "registry" | "access" | "tag" | "provenance")
                && Some(key.as_str()) != scope_key
        })
    {
        return Err(pkg.error("Trusted npm publishing accepts only registry, access, tag and provenance in publishConfig."));
    }
    if url.trim_end_matches('/') != NPM_REGISTRY.trim_end_matches('/') {
        return Err(pkg.error("Trusted npm publishing requires https://registry.npmjs.org/."));
    }
    Ok(())
}

fn effective_registry(
    pkg: &Package,
    checkout: &Path,
    dir: &Path,
    scope_key: Option<&str>,
    overrides: &[String],
) -> Result<(std::path::PathBuf, String), Diagnostic> {
    // npm prefix recognizes npm workspaces, but stops at a member of a pnpm-only workspace.
    let root = match dir
        .ancestors()
        .take_while(|dir| dir.starts_with(checkout))
        .find(|dir| dir.join("pnpm-workspace.yaml").is_file())
    {
        Some(dir) => dir.to_owned(),
        None => {
            let prefix = pkg.checked(Command::new("npm").current_dir(dir).arg("prefix"))?;
            std::str::from_utf8(&prefix)
                .map_err(|_| pkg.error("Invalid npm project prefix."))?
                .trim_end_matches(['\r', '\n'])
                .into()
        }
    };
    for key in scope_key.into_iter().chain(["registry"]) {
        let out = pkg.checked(
            Command::new("npm")
                .current_dir(&root)
                .args(["config", "get", key, "--workspaces=false"])
                .args(overrides),
        )?;
        let url = std::str::from_utf8(&out).unwrap_or("").trim();
        if matches!(url, "undefined" | "null" | "") {
            continue;
        }
        return Ok((root, url.to_owned()));
    }
    Err(pkg.error("Cannot resolve npm package registry."))
}
