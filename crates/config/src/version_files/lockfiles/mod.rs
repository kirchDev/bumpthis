//! Extend the manifest edit with the governing locks from the same Git snapshot.
mod cargo;
mod node;
mod npm;
mod pnpm;

use super::{Editor, StableVersion};
use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{RootFile, read_root_files};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

type Sources = BTreeMap<String, String>;
type Targets = BTreeMap<String, StableVersion>;

fn candidates(manifest: &Path) -> &'static [&'static str] {
    match manifest.file_name().and_then(|n| n.to_str()) {
        Some("package.json") => &[
            "package-lock.json",
            "pnpm-lock.yaml",
            "npm-shrinkwrap.json",
            "yarn.lock",
            "bun.lock",
            "bun.lockb",
        ],
        Some("pyproject.toml") => &[
            "uv.lock",
            "poetry.lock",
            "pdm.lock",
            "Pipfile.lock",
            "pylock.toml",
        ],
        Some("Cargo.toml") => &["Cargo.lock"],
        _ => &[],
    }
}

// Read the format marker for diagnostics only. A binary or unversioned
// format still blocks the edit and reports its version as unknown.
fn unsupported_version(name: &str, source: &str) -> Option<String> {
    match name {
        "yarn.lock" => {
            if let Some(version) = source
                .lines()
                .find_map(|s| s.strip_prefix("# yarn lockfile v"))
            {
                return Some(version.trim().to_owned());
            }
            let doc: serde_yaml_ng::Value = serde_yaml_ng::from_str(source).ok()?;
            doc["__metadata"]["version"].as_u64().map(|n| n.to_string())
        }
        "npm-shrinkwrap.json" | "Pipfile.lock" | "bun.lock" => {
            let doc: serde_json::Value = serde_json::from_str(source).ok()?;
            doc.get("lockfileVersion")
                .or_else(|| doc.pointer("/_meta/pipfile-spec"))
                .map(ToString::to_string)
        }
        "uv.lock" | "poetry.lock" | "pdm.lock" | "pylock.toml" => {
            let doc: toml::Value = toml::from_str(source).ok()?;
            let metadata = doc.get("metadata").unwrap_or(&doc);
            let value = ["lock-version", "lock_version", "version"]
                .iter()
                .find_map(|k| metadata.get(*k))?;
            Some(
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned),
            )
        }
        _ => None,
    }
}

fn invalid(
    path: &str,
    version: &str,
    components: &[&str],
    why: impl std::fmt::Display,
) -> Diagnostic {
    Diagnostic::new("lockfile.invalid", format!("{path} (format version {version}) governs {}: {why}", components.join(", ")),
        "Use a supported lockfile consistent with the committed manifests before staging the release.")
        .at(Location::File(path.into()))
}

fn workspace_members(
    root: &Path,
    head: &str,
    dir: &Path,
    manifest: &str,
    lock: &str,
    sources: &Sources,
) -> Result<BTreeSet<String>, Diagnostic> {
    let dir = dir
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/");
    let prefix = if dir.is_empty() {
        dir
    } else {
        format!("{dir}/")
    };
    if lock == "pnpm-lock.yaml" {
        let config = format!("{prefix}pnpm-workspace.yaml");
        let files = read_root_files(root, head, &[&config])?;
        if let Some(RootFile::Regular(bytes)) = files.get(&config) {
            let text =
                std::str::from_utf8(bytes).map_err(|e| super::invalid(&config, e.to_string()))?;
            return crate::discovery::declared_members(
                root,
                Some(head),
                &prefix,
                "pnpm-workspace.yaml",
                text,
            );
        }
        return Ok(BTreeSet::new());
    }
    let Some(text) = sources.get(&format!("{prefix}{manifest}")) else {
        return Ok(BTreeSet::new());
    };
    if lock == "uv.lock" {
        return crate::discovery::uv_workspace_members(root, head, &prefix, text);
    }
    crate::discovery::declared_members(root, Some(head), &prefix, manifest, text)
}

pub fn plan_lockfiles(
    root: &Path,
    head: &str,
    targets: &Targets,
    sources: &mut Sources,
    edits: &mut Sources,
) -> Result<(), Diagnostic> {
    let mut manifests: BTreeSet<_> = edits
        .keys()
        .chain(targets.keys())
        .map(String::as_str)
        .collect();
    let mut paths = BTreeSet::new();
    let cargo_manifests = sources
        .keys()
        .map(String::as_str)
        .filter(|p| p.rsplit('/').next() == Some("Cargo.toml"));
    for manifest in manifests.iter().copied().chain(cargo_manifests) {
        let path = Path::new(manifest);
        for dir in path.parent().unwrap().ancestors() {
            for name in candidates(path) {
                paths.insert(
                    dir.join(name)
                        .to_string_lossy()
                        .replace(std::path::MAIN_SEPARATOR, "/"),
                );
            }
        }
    }
    let names: Vec<_> = paths.iter().map(String::as_str).collect();
    let mut files = BTreeMap::new();
    for batch in names.chunks(128) {
        files.extend(read_root_files(root, head, batch)?);
    }
    let cargo_plan = if files
        .keys()
        .any(|path| path.rsplit('/').next() == Some("Cargo.lock"))
    {
        cargo::plan(sources, targets)?
    } else {
        cargo::Plan::default()
    };
    manifests.extend(cargo_plan.affected.keys().map(String::as_str));
    let mut memberships = BTreeMap::new();
    let mut groups = BTreeMap::<_, BTreeSet<_>>::new();
    for manifest in manifests {
        let path = Path::new(manifest);
        for dir in path.parent().unwrap().ancestors() {
            let mut found = false;
            for name in candidates(path) {
                let key = dir
                    .join(name)
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/");
                if files.contains_key(&key) {
                    if Some(dir) != path.parent() {
                        if !memberships.contains_key(&key) {
                            let filename = path.file_name().unwrap().to_str().unwrap();
                            let members =
                                workspace_members(root, head, dir, filename, name, sources)?;
                            memberships.insert(key.clone(), members);
                        }
                        if !memberships[&key].contains(manifest) {
                            continue;
                        }
                    }
                    let group = groups.entry(key).or_default();
                    group.insert(manifest.to_owned());
                    if let Some(targets) = cargo_plan.affected.get(manifest) {
                        group.extend(targets.iter().cloned());
                    }
                    found = true;
                }
            }
            if found {
                break;
            }
        }
    }
    for (path, components) in groups {
        let manifests: Vec<_> = components.iter().map(String::as_str).collect();
        let source = match files.remove(&path).unwrap() {
            RootFile::Regular(bytes) => String::from_utf8(bytes).ok(),
            RootFile::NonRegular => None,
        }
        .ok_or_else(|| {
            invalid(
                &path,
                "unknown",
                &manifests,
                "Expected a regular UTF-8 lockfile.",
            )
        })?;
        let mut edit = Editor {
            source: &source,
            replacements: vec![],
        };
        let mut version = "unknown".to_owned();
        let result = match Path::new(&path).file_name().and_then(|n| n.to_str()) {
            Some("pnpm-lock.yaml") => node::projects(&path, &manifests, sources, edits)
                .and_then(|projects| pnpm::update(&source, &mut version, &projects)),
            Some("package-lock.json") => node::projects(&path, &manifests, sources, edits)
                .and_then(|projects| npm::update(&mut edit, &mut version, &projects))
                .map(|()| edit.finish()),
            Some("Cargo.lock") => {
                cargo::update(&mut edit, &mut version, &manifests, &cargo_plan.releases)
                    .map(|()| edit.finish())
            }
            Some(name) => {
                version = unsupported_version(name, &source).unwrap_or(version);
                Err("Unsupported lockfile.".into())
            }
            None => unreachable!(),
        }
        .map_err(|why| invalid(&path, &version, &manifests, why))?;
        if let Some(new) = result {
            edits.insert(path.clone(), new);
        }
        sources.insert(path, source);
    }
    Ok(())
}
