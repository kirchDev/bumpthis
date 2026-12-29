use super::{Diagnostic, Package, Path};
use bumpthis_config::{NpmPack, NpmProject};
use bumpthis_core::StableVersion;
use serde::Deserialize;
use serde_json::Value;
use std::process::Command;
use std::{collections::BTreeMap, env, ffi::OsString, fmt, io::ErrorKind, path::PathBuf};

#[derive(Deserialize)]
struct Pack {
    name: String,
    version: String,
    filename: String,
    integrity: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PackOutput {
    // npm 11 returns an array. npm 12 keys the result by package name.
    Array([Pack; 1]),
    ByName(BTreeMap<String, Pack>),
}

// npm 11 unwraps a single result, npm 12 keeps the surrounding array. Only
// successful `npm view` responses use these shapes. Errors stay top-level.
pub(super) fn view_record(data: Value) -> Option<Value> {
    let record = match data {
        Value::Array(mut values) if values.len() == 1 => values.pop()?,
        Value::Array(_) => return None,
        record => record,
    };
    record.get("error").is_none().then_some(record)
}

pub(super) fn view_error(data: &Value) -> Option<&str> {
    if data.as_object()?.len() != 1 {
        return None;
    }
    data.pointer("/error/code")?.as_str()
}

fn npm_command(action: &str) -> Command {
    let mut cmd = Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" });
    cmd.arg(action);
    avoid_exit_hang(&mut cmd, action, env::var_os("NODE_OPTIONS"));
    cmd
}

/// Node 24, and 26 before 26.15.1, can hang in `process.exit()`, which ends every
/// npm command, while a background compile job waits for a garbage collection
/// (nodejs/node#64274).
/// The interpreter starts no such jobs. It also disables WebAssembly, so leave
/// uploads alone: npm's login and provenance must keep working in any version.
fn avoid_exit_hang(cmd: &mut Command, action: &str, options: Option<OsString>) {
    if action == "publish" {
        return;
    }
    let mut options = options.unwrap_or_default();
    if !options.is_empty() {
        options.push(" ");
    }
    options.push("--jitless");
    cmd.env("NODE_OPTIONS", options);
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
    configured_tag: Option<String>,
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

pub(crate) fn parse_manifest(bytes: &[u8]) -> Result<Value, &'static str> {
    let manifest: Value = serde_json::from_slice(bytes).map_err(|_| "Invalid npm manifest.")?;
    // libnpmpublish prefers manifest.tag even over an explicit --tag.
    if manifest.get("tag").is_some() {
        return Err(
            "Remove the top-level tag from package.json. It overrides the npm distribution tag.",
        );
    }
    Ok(manifest)
}

pub(crate) fn archive_manifest(dir: &Path, filename: &str) -> Result<Value, String> {
    // Inspect the same bytes npm will upload, without extracting files into the checkout.
    // BSD tar needs a UTF-8 locale to read npm's PAX paths, even for listings.
    let locale = if cfg!(target_os = "macos") {
        "en_US.UTF-8"
    } else {
        "C.UTF-8"
    };
    let tar = |args: &[&str]| {
        let result = Command::new("tar")
            .current_dir(dir)
            .env_remove("TAR_OPTIONS")
            .env("LC_ALL", locale)
            .args(args)
            .output()
            .map_err(|e| format!("Cannot run tar: {e}"))?;
        if !result.status.success() {
            return Err("Cannot read the npm archive.".to_owned());
        }
        Ok(result.stdout)
    };
    // npm strips the top directory. A second root could replace the inspected manifest.
    let listing = tar(&["-tzf", filename])?;
    let entries = String::from_utf8_lossy(&listing);
    if entries.lines().any(|entry| {
        !entry.starts_with("package/")
            // In the C locale tar lists non-ASCII bytes as octal escapes.
            // A literal backslash is doubled and fails this check.
            || entry.split('\\').skip(1).any(|escaped| {
                !matches!(escaped.as_bytes(), [b'2' | b'3', b'0'..=b'7', b'0'..=b'7', ..])
            })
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
        return Err("Expected one package/package.json under a single package/ root.".into());
    }
    let bytes = tar(&["-xOzf", filename, "package/package.json"])?;
    parse_manifest(&bytes).map_err(String::from)
}

fn configured_tag(manifest: &Value) -> Option<&str> {
    manifest["publishConfig"]["tag"]
        .as_str()
        .filter(|tag| !tag.trim().is_empty())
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
    let manifest = parse_manifest(source.as_bytes())?;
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
        configured_tag: configured_tag(&manifest).map(str::to_owned),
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
        let mut cmd = npm_command(action);
        cmd.current_dir(&dir);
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
    let pack = match serde_json::from_slice(&packed) {
        Ok(PackOutput::Array([pack])) => Some(pack),
        Ok(PackOutput::ByName(mut packages)) if packages.len() == 1 => packages.remove(&pkg.name),
        _ => None,
    }
    .ok_or_else(|| pkg.error("Invalid npm pack metadata."))?;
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
    let manifest = archive_manifest(artifacts, &filename).map_err(|err| pkg.error(&err))?;
    if manifest["name"] != pkg.name || manifest["version"] != pkg.version.as_str() {
        return Err(pkg.error("Unexpected npm archive package identity."));
    }
    if configured_tag(&manifest) != registry.configured_tag.as_deref() {
        return Err(pkg.error("The packed publishConfig.tag differs from the release manifest."));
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
            // A stable range can return E404 even for a public prerelease-only package.
            if published_version(pkg)? {
                return Err(pkg.error("npm already lists this version without readable integrity."));
            }
        }
        let maintenance = if let Some(stable) = StableVersion::parse(pkg.version.as_str())
            && registry.uses_latest(pkg, &registry_dir, artifacts)?
        {
            has_newer_stable(
                pkg,
                registry_command("view")
                    .arg(format!("{}@>=0.0.0", pkg.name))
                    .args(&registry_args),
                &stable,
                artifacts,
            )?
        } else {
            false
        };
        if pkg.oidc {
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
        } else if maintenance {
            upload.arg("--tag=maintenance");
        }
        pkg.checked(&mut upload).map_err(|err| {
            if pkg.oidc {
                pkg.error(&format!(
                    "npm publish failed. {} Enable npm publish under Allowed actions for the trusted publisher.",
                    super::trusted::SETUP
                ))
            } else {
                err
            }
        })?;
        Ok(())
    })
}

// A bare package spec selects latest, which can be absent or behind another tag.
// The explicit SemVer range returns one record per stable version, in any order.
fn has_newer_stable(
    pkg: &Package,
    command: &mut Command,
    stable: &StableVersion,
    artifacts: &Path,
) -> Result<bool, Diagnostic> {
    let fields = ["name", "version", "deprecated", "dist-tags.latest"];
    let Some(data) = view(pkg, command.args(fields), artifacts)? else {
        return Ok(false);
    };
    let records = match &data {
        Value::Array(values) if values.is_empty() => return Err(pkg.error("Missing npm versions.")),
        Value::Array(values) => values.as_slice(),
        record => std::slice::from_ref(record),
    };
    // npm excludes deprecated versions from its check. Still protect latest
    // when it already points at a higher stable release, even a deprecated one.
    let latest = records[0].get("dist-tags.latest");
    let mut newer = latest
        .and_then(Value::as_str)
        .and_then(StableVersion::parse)
        .is_some_and(|version| version.precedence(stable).is_gt());
    for record in records {
        if record["name"] != pkg.name || record.get("error").is_some() {
            return Err(pkg.error("Unexpected npm registry package identity."));
        }
        if record.get("dist-tags.latest") != latest || latest.is_some_and(|tag| !tag.is_string()) {
            return Err(pkg.error("Invalid npm latest tag."));
        }
        let version = record["version"]
            .as_str()
            .and_then(StableVersion::parse)
            .ok_or_else(|| pkg.error("Invalid stable npm version."))?;
        let deprecated = match record.get("deprecated") {
            None | Some(Value::Null) => false,
            Some(Value::String(message)) => !message.is_empty(),
            Some(Value::Bool(flag)) => *flag,
            _ => return Err(pkg.error("Invalid npm deprecation metadata.")),
        };
        newer |= !deprecated && version.precedence(stable).is_gt();
    }
    Ok(newer)
}

fn lookup_integrity(
    pkg: &Package,
    mut command: Command,
    registry_args: &[String],
    artifacts: &Path,
) -> Result<Option<String>, Diagnostic> {
    let Some(record) = view(
        pkg,
        command
            .arg(format!("{}@{}", pkg.name, pkg.version.as_str()))
            .args(registry_args)
            .args(["name", "version", "dist"]),
        artifacts,
    )?
    else {
        return Ok(None);
    };
    let record =
        view_record(record).ok_or_else(|| pkg.error("Cannot read npm registry metadata."))?;
    if record["name"] != pkg.name || record["version"] != pkg.version.as_str() {
        return Err(pkg.error("Unexpected npm registry package identity."));
    }
    record
        .pointer("/dist/integrity")
        .and_then(|v| v.as_str())
        .map(|v| Some(v.to_owned()))
        .ok_or_else(|| pkg.error("Missing npm registry integrity."))
}

fn view(
    pkg: &Package,
    command: &mut Command,
    artifacts: &Path,
) -> Result<Option<Value>, Diagnostic> {
    let response = pkg.output(
        command
            .args([
                "--json",
                "--prefer-online",
                "--offline=false",
                "--workspaces=false",
                "--cache",
            ])
            .arg(artifacts.join("npm-cache")),
    )?;
    let record: Value = serde_json::from_slice(&response.stdout)
        .map_err(|_| pkg.error("Cannot read npm registry metadata."))?;
    if !response.status.success() {
        return match view_error(&record) {
            Some("E404") => Ok(None),
            Some("E401" | "E403") if pkg.oidc => Err(pkg.error(UNREADABLE_PACKAGE)),
            _ => Err(pkg.error("npm registry lookup failed.")),
        };
    }
    Ok(Some(record))
}

pub(crate) fn trusted_command(action: &str, artifacts: &Path) -> Command {
    let mut cmd = npm_command(action);
    // npm can fall back to a configured token after an OIDC rejection.
    // Use an empty project prefix and separate, absent config files.
    cmd.current_dir(artifacts)
        .env_clear()
        .env("HOME", artifacts)
        .arg(format!("--prefix={}", artifacts.display()))
        .env("NPM_CONFIG_USERCONFIG", artifacts.join("user.npmrc"))
        .env("NPM_CONFIG_GLOBALCONFIG", artifacts.join("global.npmrc"))
        .env("NPM_CONFIG_CACHE", artifacts.join("npm-cache"));
    avoid_exit_hang(&mut cmd, action, None);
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
                .filter(|versions| !versions.is_empty())
                .ok_or_else(|| pkg.error("Missing npm versions."))?;
            Ok(versions.contains_key(pkg.version.as_str()))
        }
        "401" | "403" | "404" => Err(pkg.error(UNREADABLE_PACKAGE)),
        _ => Err(pkg.error("npm package lookup failed.")),
    }
}

fn config_value(
    pkg: &Package,
    project: &Path,
    artifacts: &Path,
    key: &str,
) -> Result<String, Diagnostic> {
    // npm logs even config reads. A configured cache can lie in the caller's checkout.
    let cache = artifacts.join("npm-cache");
    let out = pkg.checked(
        npm_command("config")
            .current_dir(project)
            .args(["get", key, "--workspaces=false"])
            .arg(format!("--cache={}", cache.display()))
            .arg(format!("--logs-dir={}", cache.join("_logs").display())),
    )?;
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}

impl Registry {
    fn uses_latest(
        &self,
        pkg: &Package,
        project: &Path,
        artifacts: &Path,
    ) -> Result<bool, Diagnostic> {
        if let Some(tag) = &self.configured_tag {
            return Ok(tag.trim() == "latest");
        }
        // Trusted uploads ignore project, user and environment tag settings.
        if pkg.oidc {
            return Ok(true);
        }
        let tag = config_value(pkg, project, artifacts, "tag")?;
        if tag.is_empty() || tag.contains(['\n', '\r']) || tag.contains("${") {
            return Err(pkg.error("Cannot resolve npm distribution tag."));
        }
        Ok(tag == "latest")
    }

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
        let mut view = npm_command("view");
        view.current_dir(root.join(&self.project));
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
        for key in self.scope_key.as_deref().into_iter().chain(["registry"]) {
            let value = match self.overrides.get(key) {
                Some(url) => url.clone(),
                None => config_value(pkg, project, artifacts, key)?,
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
