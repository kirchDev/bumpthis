//! Inspect the same version literals that the release updaters edit.
use super::{Document, Editor, cargo, graph, invalid, markers};
use crate::{Component, Config, VersionFile, file_text, manifest_files};
use bumpthis_core::{Diagnostic, Location, ReleaseVersion, StableVersion};
use bumpthis_git::{Release, manifest_sources};
use std::{collections::BTreeSet, path::Path};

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
    let mut paths: BTreeSet<_> = graph::discover_package_manifests(root, head, dir)?
        .into_iter()
        .collect();
    let mut configured = markers::configured_files(config, root, head)?;
    for (path, selectors) in &mut configured {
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
        selectors.retain(|selector| {
            selector
                .component
                .as_deref()
                .or_else(|| inferred_owner(config, file))
                == component.map(|c| c.name.as_str())
        });
        if !selectors.is_empty() {
            paths.insert(path.clone());
        }
    }
    paths.retain(|p| !config.version_drift_exclude.contains(p));
    let files = manifest_files(root, (!working).then_some(head), &paths)?;
    let mut findings = Vec::new();
    for path in paths {
        let Some(file) = files.get(&path) else {
            findings.push(invalid(&path, "Missing version file."));
            continue;
        };
        let result = file_text(&path, file).and_then(|source| {
            inspect_file(
                root,
                head,
                working,
                &path,
                source,
                configured
                    .get(&path)
                    .filter(|s| !s.is_empty())
                    .map(Vec::as_slice),
                release,
            )
        });
        let (found, mut fix) = match result {
            Ok(result) => result,
            Err(finding) => {
                findings.push(finding);
                continue;
            }
        };
        if let Some(owner) = component
            && config
                .version_files
                .iter()
                .any(|f| f.path == path && f.component.is_some())
            && configured.get(&path).is_some_and(|s| !s.is_empty())
        {
            fix = format!(
                "bumpthis update-versions --component {} -- {}",
                argument(&owner.name),
                argument(&format!("{path}={}", release.version))
            );
        }
        for (value, expected) in found {
            findings.push(
                Diagnostic::new(
                    "doctor.version_file_drift",
                    format!(
                        "{path} contains {value}, expected {expected} from tag {}.",
                        release.tag
                    ),
                    format!("Run `{fix}` from the repository root with a clean checkout."),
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
        )?
    } else {
        let doc = Document::parse(path.rsplit('/').next().unwrap(), source)
            .map_err(|why| invalid(path, why))?;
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
