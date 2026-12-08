//! Extend the manifest edit with the governing locks from the same Git snapshot.
mod bun;
mod cargo;
mod composer;
mod hashes;
mod local;
mod node;
mod npm;
mod pnpm;
mod python;
mod yarn;

use super::Editor;
use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{RootFile, read_root_files};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

type Sources = BTreeMap<String, String>;
type Targets<V> = BTreeMap<String, V>;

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
        Some("composer.json") => &["composer.lock"],
        Some("Cargo.toml") => &["Cargo.lock"],
        _ => &[],
    }
}

pub(super) fn is_lockfile(name: &str) -> bool {
    super::graph::MANIFESTS
        .into_iter()
        .chain(["composer.json"])
        .any(|manifest| candidates(Path::new(manifest)).contains(&name))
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
            let doc: yaml_serde::Value = yaml_serde::from_str(source).ok()?;
            doc["__metadata"]["version"].as_u64().map(|n| n.to_string())
        }
        "npm-shrinkwrap.json" | "Pipfile.lock" => {
            let doc: serde_json::Value = serde_json::from_str(source).ok()?;
            doc.get("lockfileVersion")
                .or_else(|| doc.pointer("/_meta/pipfile-spec"))
                .map(ToString::to_string)
        }
        "pdm.lock" | "pylock.toml" => {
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
    targets: &Targets<impl AsRef<str>>,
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
                    if Some(dir) != path.parent() || *name == "pnpm-lock.yaml" {
                        if !memberships.contains_key(&key) {
                            let filename = path.file_name().unwrap().to_str().unwrap();
                            let mut members =
                                workspace_members(root, head, dir, filename, name, sources)?;
                            if *name == "yarn.lock"
                                && let RootFile::Regular(bytes) = &files[&key]
                                && let Ok(source) = std::str::from_utf8(bytes)
                                && source.lines().any(|line| line == "# yarn lockfile v1")
                            {
                                members.extend(yarn::file_members(&key, source));
                            }
                            if *name == "pnpm-lock.yaml" {
                                members.insert(
                                    dir.join("package.json")
                                        .to_string_lossy()
                                        .replace(std::path::MAIN_SEPARATOR, "/"),
                                );
                            }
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
    let releases =
        local::releases(sources, edits).map_err(|why| super::invalid("lockfiles", why))?;
    local::consumer_locks(root, head, &releases, &mut files, &mut groups)?;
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
        let owner = |name| {
            let key = Path::new(&path).with_file_name(name);
            let key = key.to_str()?.replace(std::path::MAIN_SEPARATOR, "/");
            Some((sources.get(&key)?.as_str(), edits.get(&key)?.as_str()))
        };
        let result = match Path::new(&path).file_name().and_then(|n| n.to_str()) {
            Some("pnpm-lock.yaml") => {
                // Unchanged workspace packages can be link targets for an edited importer.
                let mut workspace = manifests.clone();
                workspace.extend(
                    memberships[&path]
                        .difference(&components)
                        .filter(|path| sources.contains_key(*path))
                        .map(String::as_str),
                );
                node::projects(&path, &workspace, sources, edits).and_then(|projects| {
                    pnpm::update(&source, &mut version, &projects, manifests.len())
                })
            }
            Some(name @ ("yarn.lock" | "bun.lock")) => {
                node::projects(&path, &manifests, sources, edits)
                    .and_then(|projects| {
                        if name == "bun.lock" {
                            bun::update(&mut edit, &mut version, &projects)
                        } else {
                            yarn::update(&mut edit, &mut version, &projects)
                        }
                    })
                    .map(|()| edit.finish())
            }
            Some("package-lock.json") => node::projects(&path, &manifests, sources, edits)
                .and_then(|projects| npm::update(&mut edit, &mut version, &projects))
                .map(|()| edit.finish()),
            Some("composer.lock") => {
                let manifest = format!(
                    "{}composer.json",
                    path.strip_suffix("composer.lock").unwrap()
                );
                let files = read_root_files(root, head, &[&manifest])?;
                let before = files
                    .get(&manifest)
                    .map(|file| crate::file_text(&manifest, file))
                    .transpose()?;
                let owner =
                    before.map(|text| (text, edits.get(&manifest).map_or(text, String::as_str)));
                composer::update(&mut edit, &path, &mut version, &releases, owner)
                    .map(|()| edit.finish())
            }
            Some("uv.lock" | "poetry.lock") => python::update(
                &mut edit,
                &path,
                &mut version,
                &releases,
                &manifests,
                owner("pyproject.toml"),
            )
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
            if edits.contains_key(&path) {
                return Err(invalid(
                    &path,
                    &version,
                    &manifests,
                    "A configured edit also changes this lockfile.",
                ));
            }
            edits.insert(path.clone(), new);
        }
        sources.insert(path, source);
    }
    Ok(())
}
