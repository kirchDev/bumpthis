use super::{Diagnostic, Package, Path};
use bumpthis_core::StableVersion;
use serde::Deserialize;
use std::process::Command;
use std::{collections::BTreeMap, env, path::PathBuf};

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

pub(super) struct Registry {
    project: PathBuf,
    scope_key: Option<String>,
    overrides: BTreeMap<String, String>,
}

pub(super) fn registry(
    name: &str,
    source: &str,
    trusted: bool,
    project: PathBuf,
) -> Result<Registry, &'static str> {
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
    let mut overrides = BTreeMap::new();
    for key in scope_key.as_deref().into_iter().chain(["registry"]) {
        if let Some(value) = config.get(key) {
            let url = value.as_str().ok_or("Invalid npm publish registry.")?;
            overrides.insert(key.to_owned(), url.to_owned());
        }
    }
    Ok(Registry {
        project,
        scope_key,
        overrides,
    })
}

pub(super) fn publish(
    pkg: &Package,
    root: &Path,
    artifacts: &Path,
    registry: &Registry,
    create: bool,
) -> Result<(), Diagnostic> {
    validate(pkg)?;
    let dir = root.join(&pkg.dir);
    let npm = |action: &str| {
        let mut cmd = Command::new("npm");
        cmd.current_dir(&dir).arg(action);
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
    let registry_dir = root.join(&registry.project);
    let url = registry
        .effective(pkg, |key| {
            let out = pkg.checked(Command::new("npm").current_dir(&registry_dir).args([
                "config",
                "get",
                key,
                "--workspaces=false",
            ]))?;
            Ok(Some(
                std::str::from_utf8(&out).unwrap_or("").trim().to_owned(),
            ))
        })?
        .ok_or_else(|| pkg.error("Cannot resolve npm package registry."))?;
    let mut registry_args = vec![format!("--registry={url}")];
    if !pkg.oidc
        && let Some(key) = &registry.scope_key
    {
        registry_args.push(format!("--{key}={url}"));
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
            super::preview::check_dist_tag(pkg, &dir, channel, response)?;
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

impl Registry {
    pub(super) fn inspect(
        &self,
        pkg: &Package,
        repo: &bumpthis_forge::IntegratedRelease,
    ) -> Result<Option<String>, Diagnostic> {
        let path = self
            .project
            .join(".npmrc")
            .to_string_lossy()
            .replace('\\', "/");
        let files = bumpthis_git::read_root_files(repo.path(), repo.commit.as_str(), &[&path])?;
        let config = match files.get(&path) {
            Some(bumpthis_git::RootFile::Regular(bytes)) => {
                std::str::from_utf8(bytes).unwrap_or_default()
            }
            _ => "",
        };
        self.effective(pkg, |key| {
            let env_value = ["npm_config_", "NPM_CONFIG_"].iter().find_map(|prefix| {
                env::var(format!("{prefix}{key}"))
                    .ok()
                    .or_else(|| env::var(format!("{prefix}{}", key.to_ascii_uppercase())).ok())
            });
            let project_value = config
                .lines()
                .filter_map(|line| line.split_once('='))
                .filter(|(k, _)| k.trim() == key)
                .map(|(_, v)| v.trim().trim_matches(['\'', '"']))
                .next_back();
            Ok(env_value
                .or_else(|| project_value.map(str::to_owned))
                .or_else(|| (key == "registry").then(|| NPM_REGISTRY.to_owned())))
        })
    }

    fn effective(
        &self,
        pkg: &Package,
        mut setting: impl FnMut(&str) -> Result<Option<String>, Diagnostic>,
    ) -> Result<Option<String>, Diagnostic> {
        for key in self.scope_key.as_deref().into_iter().chain(["registry"]) {
            let value = match self.overrides.get(key) {
                Some(url) => Some(url.clone()),
                None => setting(key)?,
            };
            let Some(url) = value.filter(|v| !matches!(v.as_str(), "undefined" | "null" | ""))
            else {
                continue;
            };
            if url.contains("${") {
                return Ok(None);
            }
            if pkg.oidc && url.trim_end_matches('/') != NPM_REGISTRY.trim_end_matches('/') {
                return Err(
                    pkg.error("Trusted npm publishing requires https://registry.npmjs.org/.")
                );
            }
            return Ok(Some(if pkg.oidc {
                NPM_REGISTRY.to_owned()
            } else {
                url
            }));
        }
        Err(pkg.error("Cannot resolve npm package registry."))
    }
}
