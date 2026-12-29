use super::{Diagnostic, Package, Path};
use bumpthis_config::{NpmPack, NpmProject};
use bumpthis_core::StableVersion;
use serde::Deserialize;
use std::process::Command;
use std::{collections::BTreeMap, env, fmt, io::ErrorKind, path::PathBuf};

#[derive(Deserialize)]
struct Pack {
    name: String,
    version: String,
    filename: String,
    integrity: String,
}

fn npm_command() -> Command {
    Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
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
    pub(super) packing: Packing,
    project: PathBuf,
    scope_key: Option<String>,
    overrides: BTreeMap<String, String>,
}

pub(super) enum Packing {
    Npm {
        configured: bool,
    },
    Pnpm {
        /// The workspace file that selected pnpm, or `None` if the configuration did.
        workspace: Option<String>,
    },
}

impl Packing {
    fn new(setting: NpmPack, workspace: Option<String>) -> Self {
        match (setting, workspace) {
            (NpmPack::Pnpm, _) => Self::Pnpm { workspace: None },
            (NpmPack::Auto, Some(file)) => Self::Pnpm {
                workspace: Some(file),
            },
            (setting, _) => Self::Npm {
                configured: setting == NpmPack::Npm,
            },
        }
    }

    pub(super) fn check_tool(&self, pkg: &Package, root: &Path) -> Result<(), Diagnostic> {
        let Self::Pnpm { workspace } = self else {
            return Ok(());
        };
        let mut command = pnpm_command(&root.join(&pkg.dir));
        match command.arg("--version").output() {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(pnpm_error(pkg, "--version", &output)),
            Err(err) if err.kind() == ErrorKind::NotFound => Err(pkg.error(&match workspace {
                Some(file) => format!(
                    "{file} selects pnpm for packing, but pnpm is not on PATH. Install pnpm in the release job, or set npm-pack = \"npm\" to pack with npm."
                ),
                None => "npm-pack = \"pnpm\" requires pnpm on PATH. Install pnpm in the release job.".into(),
            })),
            Err(err) => Err(pkg.error(&format!("Cannot run pnpm: {err}"))),
        }
    }
}

impl fmt::Display for Packing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Npm { configured: true } => f.write_str("npm (configured by npm-pack)"),
            Self::Npm { configured: false } => {
                f.write_str("npm (detected: no committed pnpm-workspace.yaml)")
            }
            Self::Pnpm { workspace: None } => f.write_str("pnpm (configured by npm-pack)"),
            Self::Pnpm {
                workspace: Some(file),
            } => write!(f, "pnpm (detected from {file})"),
        }
    }
}

/// Pack scripts are repository code. They get no registry, forge or OIDC credentials.
fn pnpm_command(dir: &Path) -> Command {
    let mut cmd = Command::new(if cfg!(windows) { "pnpm.cmd" } else { "pnpm" });
    cmd.current_dir(dir)
        .stdin(std::process::Stdio::null())
        .env_clear();
    for (key, value) in env::vars_os() {
        let name = key.to_string_lossy();
        #[cfg(windows)]
        let name = name.to_ascii_uppercase();
        if matches!(name.as_ref(), "PATH" | "HOME" | "CI" | "TMPDIR")
            || cfg!(windows)
                && matches!(
                    name.as_ref(),
                    "SYSTEMROOT"
                        | "COMSPEC"
                        | "PATHEXT"
                        | "TEMP"
                        | "TMP"
                        | "USERPROFILE"
                        | "APPDATA"
                        | "LOCALAPPDATA"
                )
        {
            cmd.env(key, value);
        }
    }
    cmd
}

fn pnpm_error(pkg: &Package, action: &str, output: &std::process::Output) -> Diagnostic {
    pkg.error(&format!(
        "pnpm {action} failed ({}).\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn validate_url(url: &str) -> Result<(), &'static str> {
    let invalid = "Invalid npm publish registry.";
    let (scheme, address) = url.split_once("://").ok_or(invalid)?;
    let authority = address.split('/').next().unwrap_or_default();
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || authority.is_empty()
        || authority.contains('@')
        || url.contains(['?', '#', '\\'])
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid);
    }
    Ok(())
}

pub(super) fn registry(
    name: &str,
    source: &str,
    trusted: bool,
    project: NpmProject,
    npm_pack: NpmPack,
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
            validate_url(url)?;
            overrides.insert(key.to_owned(), url.to_owned());
        }
    }
    Ok(Registry {
        packing: Packing::new(npm_pack, project.pnpm_workspace),
        project: project.dir,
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
        let mut cmd = npm_command();
        cmd.current_dir(&dir).arg(action);
        cmd
    };
    let filename = format!(
        "{}-{}.tgz",
        pkg.name.trim_start_matches('@').replace('/', "-"),
        pkg.version.as_str()
    );
    let packed = match registry.packing {
        Packing::Npm { .. } => pkg.checked(
            npm("pack")
                .args([
                    ".",
                    "--ignore-scripts",
                    "--workspaces=false",
                    "--json",
                    "--pack-destination",
                ])
                .arg(artifacts),
        )?,
        Packing::Pnpm { .. } => {
            let output = pkg.output(
                pnpm_command(&dir)
                    .args(["pack", "--pack-destination"])
                    .arg(artifacts),
            )?;
            if !output.status.success() {
                return Err(pnpm_error(pkg, "pack", &output));
            }
            let archive = artifacts.join(&filename);
            if !archive.is_file() {
                return Err(pkg.error(&format!("pnpm pack did not create {filename}.")));
            }
            // Pack scripts share pnpm's output, so npm reads the archive back instead.
            pkg.checked(trusted_command("pack", artifacts).arg(archive).args([
                "--dry-run",
                "--json",
                "--ignore-scripts",
                "--workspaces=false",
            ]))?
        }
    };
    let [pack]: [Pack; 1] =
        serde_json::from_slice(&packed).map_err(|_| pkg.error("Invalid npm pack metadata."))?;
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
    let registry_args = registry.arguments(pkg, root, artifacts)?;
    let registry_dir = root.join(&registry.project);
    let registry_command = |action: &str| {
        if pkg.oidc {
            trusted_command(action, artifacts)
        } else {
            let mut cmd = npm(action);
            cmd.current_dir(&registry_dir);
            cmd
        }
    };
    let lookup = || lookup_integrity(pkg, registry_command("view"), &registry_args, artifacts);
    pkg.reconcile(&pack.integrity, create, lookup, || {
        if pkg.oidc {
            check_version(pkg, artifacts)?;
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
        if let Some(channel) = pkg.main_version.preview_channel() {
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
        } else if let Some(channel) = pkg.main_version.candidate_channel() {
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

fn lookup_integrity(
    pkg: &Package,
    mut command: Command,
    registry_args: &[String],
    artifacts: &Path,
) -> Result<Option<String>, Diagnostic> {
    let response = pkg.output(
        command
            .arg(format!("{}@{}", pkg.name, pkg.version.as_str()))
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
}

pub(crate) fn trusted_command(action: &str, artifacts: &Path) -> Command {
    let mut cmd = npm_command();
    cmd.arg(action);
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
        #[cfg(windows)]
        let name = name.to_ascii_uppercase();
        if matches!(name.as_ref(), "PATH" | "CI" | "TMPDIR")
            || cfg!(windows) && matches!(name.as_ref(), "SYSTEMROOT" | "TEMP" | "TMP")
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
    cmd
}

pub(super) fn check_version(pkg: &Package, artifacts: &Path) -> Result<(), Diagnostic> {
    let version = pkg.checked(&mut trusted_command("--version", artifacts))?;
    let minimum = StableVersion::parse("11.5.1").unwrap();
    if !std::str::from_utf8(&version)
        .ok()
        .and_then(|v| StableVersion::parse(v.trim()))
        .is_some_and(|v| v.precedence(&minimum).is_ge())
    {
        return Err(pkg.error("Trusted publishing requires npm 11.5.1 or later."));
    }
    Ok(())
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
    fn arguments(
        &self,
        pkg: &Package,
        root: &Path,
        artifacts: &Path,
    ) -> Result<Vec<String>, Diagnostic> {
        let registry_dir = root.join(&self.project);
        let url = self.resolve(pkg, &registry_dir, artifacts)?;
        let mut registry_args = vec![format!("--registry={url}")];
        if !pkg.oidc
            && let Some(key) = &self.scope_key
        {
            registry_args.push(format!("--{key}={url}"));
        }
        Ok(registry_args)
    }

    pub(super) fn contains_version(
        &self,
        pkg: &Package,
        repo: &bumpthis_forge::IntegratedRelease,
    ) -> Result<bool, Diagnostic> {
        validate(pkg)?;
        let checkout = bumpthis_git::ReleaseCheckout::new(repo.path(), repo.commit.as_str(), None)?;
        let root = checkout.path();
        let artifacts = root.join(".git");
        let args = self.arguments(pkg, root, &artifacts)?;
        let mut view = npm_command();
        view.arg("view").current_dir(root.join(&self.project));
        Ok(lookup_integrity(pkg, view, &args, &artifacts)?.is_some())
    }

    pub(super) fn inspect(
        &self,
        pkg: &Package,
        repo: &bumpthis_forge::IntegratedRelease,
    ) -> Result<String, Diagnostic> {
        repo.checkout().map_err(crate::release_pr::forge_error)?;
        self.resolve(
            pkg,
            &repo.path().join(&self.project),
            &repo.path().join(".git"),
        )
    }

    fn resolve(
        &self,
        pkg: &Package,
        project: &Path,
        artifacts: &Path,
    ) -> Result<String, Diagnostic> {
        // npm logs even config reads. A configured cache can lie in the caller's checkout.
        let cache = artifacts.join("npm-cache");
        for key in self.scope_key.as_deref().into_iter().chain(["registry"]) {
            let value = match self.overrides.get(key) {
                Some(url) => url.clone(),
                None => {
                    let out = pkg.checked(
                        npm_command()
                            .current_dir(project)
                            .args(["config", "get", key, "--workspaces=false"])
                            .arg(format!("--cache={}", cache.display()))
                            .arg(format!("--logs-dir={}", cache.join("_logs").display())),
                    )?;
                    String::from_utf8_lossy(&out).trim().to_owned()
                }
            };
            if matches!(value.as_str(), "undefined" | "null" | "") {
                continue;
            }
            if value.contains("${") {
                return Err(pkg.error("Cannot resolve npm package registry."));
            }
            validate_url(&value).map_err(|why| pkg.error(why))?;
            if pkg.oidc && value.trim_end_matches('/') != NPM_REGISTRY.trim_end_matches('/') {
                return Err(
                    pkg.error("Trusted npm publishing requires https://registry.npmjs.org/.")
                );
            }
            return Ok(if pkg.oidc {
                NPM_REGISTRY.to_owned()
            } else {
                value
            });
        }
        Err(pkg.error("Cannot resolve npm package registry."))
    }
}
