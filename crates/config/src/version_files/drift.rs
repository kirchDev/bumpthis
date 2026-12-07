//! Inspect the same version literals that the release updaters edit.
use super::{Document, Editor, cargo, graph, invalid, markers};
use crate::{Component, Config, VersionFile, file_text, manifest_files};
use bumpthis_core::{Diagnostic, Location, ReleaseVersion, StableVersion};
use bumpthis_git::{Release, manifest_sources};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Committed release preparation reads its target tree. Doctor previews tracked
/// files in the working copy, including local edits.
pub fn version_drift(
    root: &Path,
    head: &str,
    working: bool,
    config: &Config,
    component: Option<&Component>,
    release: &Release,
) -> Result<Vec<Diagnostic>, Diagnostic> {
    let dir = component.map_or(Path::new("."), |c| c.path.as_path());
    let native = graph::manifest_paths(dir);
    let mut paths: BTreeSet<_> = native.iter().cloned().collect();
    let mut findings = Vec::new();
    let mut configured = markers::configured_files(config, root, head)?;
    for (path, selectors) in &mut configured {
        if config.version_drift_exclude.contains(path) {
            continue;
        }
        let file = Path::new(path);
        if !file
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err(invalid(
                path,
                "Expected a repository-relative version file.",
            ));
        }
        let inferred = inferred_owner(config, file);
        if inferred.is_none()
            && component.is_some()
            && selectors.iter().any(|s| s.component.is_none())
        {
            findings.push(
                Diagnostic::new(
                    "config.invalid_setting",
                    format!("No component owns configured version file '{path}'."),
                    "Set the entry's component or move the file under its component root.",
                )
                .at(Location::File(path.clone())),
            );
        }
        selectors
            .retain(|s| s.component.as_deref().or(inferred) == component.map(|c| c.name.as_str()));
        if !selectors.is_empty() {
            paths.insert(path.clone());
        }
    }
    configured.retain(|_, selectors| !selectors.is_empty());
    paths.retain(|p| !config.version_drift_exclude.contains(p));
    let committed = manifest_files(root, Some(head), &paths)?;
    paths.retain(|p| configured.contains_key(p) || committed.contains_key(p));
    let checkout;
    let files = if working {
        checkout = manifest_files(root, None, &paths)?;
        &checkout
    } else {
        &committed
    };
    for path in paths {
        let Some(file) = files.get(&path) else {
            findings.push(invalid(&path, "Missing version file."));
            continue;
        };
        let source = match file_text(&path, file) {
            Ok(source) => source,
            Err(error) => {
                findings.push(error);
                continue;
            }
        };
        let selectors = configured.get(&path).map(Vec::as_slice);
        let mut differences = BTreeMap::new();
        // A manifest can declare a native package version and additional selectors.
        let checks = native
            .contains(&path)
            .then_some(None)
            .into_iter()
            .chain(selectors.map(Some));
        for check in checks {
            match inspect_file(root, head, working, &path, source, check, release) {
                Ok((found, mut fix)) => {
                    if check.is_some()
                        && let Some(owner) = component
                        && config
                            .version_files
                            .iter()
                            .any(|f| f.path == path && f.component.is_some())
                    {
                        fix = format!(
                            "bumpthis update-versions --component {} -- {}",
                            argument(&owner.name),
                            argument(&format!("{path}={}", release.version))
                        );
                    }
                    for (value, expected) in found {
                        let suggestion = if (working && committed.get(&path) != Some(file))
                            || (check.is_none() && selectors.is_some())
                        {
                            format!(
                                "From the repository root, run `vi {}` and change only the version field from {value} to {expected}.",
                                argument(&format!("./{path}"))
                            )
                        } else {
                            format!("Run `{fix}` from the repository root with a clean checkout.")
                        };
                        differences.insert((value, expected), suggestion);
                    }
                }
                Err(finding) => findings.push(finding),
            }
        }
        for ((value, expected), suggestion) in differences {
            findings.push(
                Diagnostic::new(
                    "doctor.version_file_drift",
                    format!(
                        "{path} contains {value}, expected {expected} from tag {}.",
                        release.tag
                    ),
                    suggestion,
                )
                .at(Location::File(path.clone())),
            );
        }
    }
    Ok(findings)
}

pub(super) fn inferred_owner<'a>(config: &'a Config, file: &Path) -> Option<&'a str> {
    let owner = config
        .components
        .values()
        .filter(|c| c.path == Path::new(".") || file.starts_with(&c.path))
        .max_by_key(|c| {
            c.path
                .components()
                .filter(|part| *part != std::path::Component::CurDir)
                .count()
        })
        .or_else(|| {
            (config.components.len() == 1).then(|| config.components.first_key_value().unwrap().1)
        });
    owner.map(|c| c.name.as_str())
}

type Differences = BTreeSet<(String, String)>;

fn inspect_file(
    root: &Path,
    head: &str,
    working: bool,
    path: &str,
    source: &str,
    selectors: Option<&[VersionFile]>,
    release: &Release,
) -> Result<(Differences, String), Diagnostic> {
    let expected = &release.version;
    let target = argument(&format!("{path}={expected}"));
    let fix = format!("bumpthis update-versions -- {target}");
    let mut found = Differences::new();
    let edit = if let Some(settings) = selectors {
        markers::configured_editor(
            root,
            &release.commit,
            path,
            source,
            settings.iter().map(|file| (file, expected.as_str())),
            None, // Comparing a tagged version does not allocate another build.
        )?
    } else {
        let doc = Document::parse(path.rsplit('/').next().unwrap(), source)
            .map_err(|why| invalid(path, why))?;
        let has_version = match &doc {
            Document::Npm(p) => p.version.is_some(),
            Document::Cargo(t) => t
                .get("package")
                .and_then(|p| p.get_ref().get("version"))
                .is_some(),
            Document::Python(t) => t
                .get("project")
                .and_then(|p| p.get_ref().get("version"))
                .is_some(),
        };
        if !has_version || doc.name().map_err(|why| invalid(path, why))?.is_none() {
            return Ok((found, fix));
        }
        if let Document::Cargo(table) = &doc
            && cargo::inherits(table)
        {
            let (version, command) = inherited_version(root, head, working, path, expected)?;
            if version != expected.as_str() {
                found.insert((version, expected.to_string()));
            }
            return Ok((found, command));
        }
        let mut edit = Editor {
            source,
            replacements: vec![],
        };
        doc.edit(
            path,
            &mut edit,
            Some(&ReleaseVersion::from(expected.clone())),
            &Default::default(),
            None,
        )
        .map_err(|why| invalid(path, why))?;
        edit
    };
    found.extend(
        edit.replacements
            .into_iter()
            .map(|(range, value)| (source[range].to_owned(), value)),
    );
    Ok((found, fix))
}

fn argument(value: &str) -> String {
    if value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"./_-=+".contains(&b))
    {
        value.into()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn inherited_version(
    root: &Path,
    head: &str,
    working: bool,
    path: &str,
    expected: &StableVersion,
) -> Result<(String, String), Diagnostic> {
    let sources = manifest_sources(root, head, &["Cargo.toml"].into())?;
    let files = manifest_files(
        root,
        (!working).then_some(head),
        &sources.into_keys().collect(),
    )?;
    let mut tables = Vec::new();
    for (name, file) in &files {
        if let Document::Cargo(t) = Document::parse("Cargo.toml", file_text(name, file)?)
            .map_err(|why| invalid(name, why))?
        {
            tables.push((name.as_str(), t));
        }
    }
    let manifests: cargo::Workspaces = tables.iter().map(|(name, table)| (*name, table)).collect();
    let owner =
        cargo::owner(path, manifests[path], &manifests).map_err(|why| invalid(path, why))?;
    let version = manifests[owner.as_str()]
        .get("workspace")
        .and_then(|w| w.get_ref().get("package"))
        .and_then(|p| p.get_ref().get("version"))
        .and_then(|v| v.get_ref().as_str())
        .ok_or_else(|| invalid(&owner, "Missing workspace.package.version."))?;
    let mut fix = format!(
        "bumpthis update-versions --workspace-owner {} --",
        argument(&owner)
    );
    for (name, table) in &manifests {
        if cargo::inherits(table)
            && cargo::owner(name, table, &manifests).map_err(|why| invalid(name, why))? == owner
        {
            fix.push(' ');
            fix.push_str(&argument(&format!("{name}={expected}")));
        }
    }
    Ok((version.into(), fix))
}
