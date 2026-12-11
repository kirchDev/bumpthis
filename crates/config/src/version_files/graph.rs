//! Map manifest package identities to the release components that own them.
use super::{Document, cargo, invalid, python, string};
use crate::{Config, Files, file_text, version_targets};
use bumpthis_core::{Diagnostic, VersionScheme, VersionTarget};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path},
};

pub(super) const MANIFESTS: [&str; 3] = ["Cargo.toml", "package.json", "pyproject.toml"];

pub(super) enum Dependency {
    Name(String),
    Manifest(String),
}

fn directory(path: &Path) -> String {
    path.components()
        .filter(|c| *c != Component::CurDir)
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Resolve a local declaration lexically. A path outside the repository cannot
/// identify one of its components.
pub(super) fn relative_manifest(manifest: &str, relative: &str, filename: &str) -> Option<String> {
    let mut dir = Path::new(manifest).parent()?.to_path_buf();
    for part in Path::new(relative).components() {
        match part {
            Component::Normal(name) => dir.push(name),
            Component::CurDir => (),
            Component::ParentDir if dir.pop() => (),
            _ => return None,
        }
    }
    Some(directory(&dir.join(filename)))
}

pub fn component_manifests(
    root: &Path,
    revision: &str,
    component: &crate::Component,
) -> std::result::Result<Vec<String>, Diagnostic> {
    package_manifests(root, revision, &component.path)
}

pub fn package_manifests(
    root: &Path,
    revision: &str,
    directory_path: &Path,
) -> Result<Vec<String>, Diagnostic> {
    let manifests = discover_package_manifests(root, revision, directory_path)?;
    if manifests.is_empty() {
        return Err(missing_manifest(directory_path));
    }
    Ok(manifests)
}

/// A component with explicitly owned version fields can release without a package manifest.
pub fn release_manifests(
    root: &Path,
    revision: &str,
    config: &Config,
    name: &str,
) -> Result<Vec<String>, Diagnostic> {
    let dir = config
        .components
        .get(name)
        .map_or(Path::new("."), |c| c.path.as_path());
    let scheme = config
        .components
        .get(name)
        .map_or(config.version_scheme, |c| c.version_scheme);
    let explicit = config
        .version_targets
        .get(name)
        .is_some_and(|targets| targets.values().any(|target| target.enabled));
    let owned = super::markers::configured_files(config, root, revision)?
        .values()
        .flatten()
        .any(|file| crate::version_targets::file_owner(config, file) == Some(name));
    let mut manifests = discover_package_manifests(root, revision, dir)?;
    if manifests.is_empty() && !explicit && !owned && scheme != VersionScheme::Sequential {
        let [module, changelog] = version_targets::check_paths(dir);
        let pom = directory(&dir.join("pom.xml"));
        if bumpthis_git::read_root_files(root, revision, &[&module, &changelog, &pom])?.is_empty() {
            return Err(missing_manifest(dir));
        }
    }
    if config.components.values().filter(|c| c.path == dir).count() > 1 {
        let mut owned = Vec::new();
        for path in manifests {
            let target = version_targets::manifest_target_at(root, revision, &path)?;
            if version_targets::platform_owner(config, &path, target)
                .is_none_or(|owner| owner == name)
                || (target == Some(VersionTarget::Vscode)
                    && version_targets::npm_named(config, name))
            {
                owned.push(path);
            }
        }
        manifests = owned;
    }
    Ok(manifests)
}

pub(super) fn manifest_paths(dir: &Path) -> [String; MANIFESTS.len()] {
    MANIFESTS.map(|filename| directory(&dir.join(filename)))
}

fn missing_manifest(dir: &Path) -> Diagnostic {
    invalid(
        &dir.to_string_lossy(),
        format!(
            "No tracked package manifest at component root '{}'.",
            dir.display()
        ),
    )
}

fn discover_package_manifests(
    root: &Path,
    revision: &str,
    dir: &Path,
) -> Result<Vec<String>, Diagnostic> {
    package_manifests_at(root, revision, dir, true)
}

pub(crate) fn detected_package_manifests(
    root: &Path,
    revision: &str,
    dir: &Path,
) -> Result<Vec<String>, Diagnostic> {
    package_manifests_at(root, revision, dir, false)
}

fn package_manifests_at(
    root: &Path,
    revision: &str,
    dir: &Path,
    strict: bool,
) -> Result<Vec<String>, Diagnostic> {
    let paths = manifest_paths(dir);
    let mut manifests = Vec::new();
    for (path, file) in
        bumpthis_git::read_root_files(root, revision, &paths.each_ref().map(String::as_str))?
    {
        let filename = path.rsplit('/').next().unwrap();
        let package = || {
            let doc = Document::parse(filename, file_text(&path, &file)?)
                .map_err(|why| invalid(&path, why))?;
            Ok::<_, Diagnostic>(
                doc.version_field().1 && doc.name().map_err(|why| invalid(&path, why))?.is_some(),
            )
        };
        match package() {
            Ok(true) => manifests.push(path),
            Err(error) if strict => return Err(error),
            _ => {}
        }
    }
    Ok(manifests)
}

pub(crate) fn dependency_manifest_paths(config: &Config) -> BTreeSet<String> {
    let mut paths = BTreeSet::new();
    for component in config.components.values() {
        for filename in MANIFESTS {
            paths.insert(directory(&component.path.join(filename)));
        }
        for ancestor in component.path.ancestors().skip(1) {
            paths.insert(directory(&ancestor.join("Cargo.toml")));
        }
    }
    paths
}

/// A Cargo member may point to a workspace outside its ancestry.
pub(crate) fn explicit_workspaces(files: &Files) -> Result<BTreeSet<String>, Diagnostic> {
    let mut paths = BTreeSet::new();
    for (path, file) in files
        .iter()
        .filter(|(p, _)| Path::new(p).ends_with("Cargo.toml"))
    {
        let doc = Document::parse("Cargo.toml", file_text(path, file)?)
            .map_err(|why| invalid(path, why))?;
        if let Document::Cargo(root) = doc
            && let Some(workspace) = root
                .get("package")
                .and_then(|p| p.get_ref().get("workspace"))
            && let Some(owner) = relative_manifest(
                path,
                string(workspace).map_err(|why| invalid(path, why))?,
                "Cargo.toml",
            )
            && !files.contains_key(&owner)
        {
            paths.insert(owner);
        }
    }
    Ok(paths)
}

pub(crate) fn dependency_graph(
    config: &Config,
    files: &Files,
) -> Result<BTreeMap<String, BTreeSet<String>>, Diagnostic> {
    let components: BTreeMap<_, _> = config
        .components
        .iter()
        .flat_map(|(name, c)| MANIFESTS.map(|filename| (directory(&c.path.join(filename)), name)))
        .collect();
    let mut owners = BTreeMap::new();
    let mut docs = BTreeMap::new();
    for (path, file) in files {
        let filename = path.rsplit('/').next().unwrap();
        let doc =
            Document::parse(filename, file_text(path, file)?).map_err(|why| invalid(path, why))?;
        if let Some(component) = components.get(path)
            && let Some(name) = doc.name().map_err(|why| invalid(path, why))?
            && owners
                .insert((filename, name.clone()), *component)
                .is_some()
        {
            return Err(invalid(
                path,
                format!("Several components declare package '{name}'."),
            ));
        }
        docs.insert(path, doc);
    }
    let cargo_docs = docs
        .iter()
        .filter_map(|(path, doc)| match doc {
            Document::Cargo(t) => Some((path.as_str(), t)),
            _ => None,
        })
        .collect();
    let mut graph = BTreeMap::<String, BTreeSet<String>>::new();
    for (path, doc) in &docs {
        let Some(&component) = components.get(*path) else {
            continue;
        };
        let include_dev = config.include_dev_dependencies;
        let dependencies = match doc {
            Document::Cargo(t) => cargo::release_dependencies(path, t, &cargo_docs, include_dev),
            Document::Npm(pkg) => pkg.release_dependencies(path, include_dev),
            Document::Python(t) => python::release_dependencies(path, t, include_dev),
        }
        .map_err(|why| invalid(path, why))?;
        let filename = path.rsplit('/').next().unwrap();
        for dependency in dependencies {
            let target = match dependency {
                Dependency::Name(name) => owners.get(&(filename, name)),
                Dependency::Manifest(path) => {
                    components.get(&path).filter(|_| files.contains_key(&path))
                }
            };
            if let Some(&target) = target
                && target != component
            {
                graph
                    .entry(component.clone())
                    .or_default()
                    .insert(target.clone());
            }
        }
    }
    Ok(graph)
}
