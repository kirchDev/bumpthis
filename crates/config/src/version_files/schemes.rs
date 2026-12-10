use crate::{Config, Updater, VersionFile, manifest_files};
use bumpthis_core::{Diagnostic, Location, VersionScheme};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(crate) fn validate_schemes(
    root: &Path,
    revision: Option<&str>,
    config: &Config,
) -> Result<(), Diagnostic> {
    let roots: Vec<_> = if config.components.is_empty() {
        vec![(Path::new("."), config.version_scheme)]
    } else {
        config
            .components
            .values()
            .map(|c| (c.path.as_path(), c.version_scheme))
            .collect()
    };
    let requires_check =
        |scheme| matches!(scheme, VersionScheme::Pep440 | VersionScheme::Sequential);
    let incompatible: BTreeMap<_, _> = roots
        .into_iter()
        .filter(|&(_, scheme)| requires_check(scheme))
        .flat_map(|(dir, scheme)| {
            super::graph::manifest_paths(dir)
                .into_iter()
                .filter(|path| semver_manifest(path))
                .map(move |path| (path, scheme))
        })
        .collect();
    if incompatible.is_empty() {
        return Ok(());
    }

    let paths: BTreeSet<_> = incompatible.keys().cloned().collect();
    for (path, file) in manifest_files(root, revision, &paths)? {
        let filename = path.rsplit('/').next().unwrap();
        let doc = super::Document::parse(filename, crate::file_text(&path, &file)?)
            .map_err(|why| super::invalid(&path, why))?;
        if doc.version_field().1
            && doc
                .name()
                .map_err(|why| super::invalid(&path, why))?
                .is_some()
        {
            return Err(invalid(&path, filename, incompatible[&path]));
        }
    }

    let scheme_for = |path: &str, component: Option<&str>| {
        component
            .or_else(|| super::drift::inferred_owner(config, Path::new(path)))
            .and_then(|name| config.components.get(name))
            .map_or(config.version_scheme, |c| c.version_scheme)
    };
    let has_sequential = incompatible
        .values()
        .any(|&scheme| scheme == VersionScheme::Sequential);
    for file in &config.version_files {
        let scheme = scheme_for(&file.path, file.component.as_deref());
        let glob = file.path.starts_with(":(glob)");
        if requires_check(scheme)
            && !(scheme == VersionScheme::Sequential && glob)
            && incompatible_updater(file, &file.path, scheme)
        {
            return Err(invalid_updater(file, &file.path, scheme));
        }
        if has_sequential && glob {
            let paths =
                bumpthis_git::workspace_paths(root, revision, std::slice::from_ref(&file.path))?;
            for path in paths {
                let scheme = scheme_for(&path, file.component.as_deref());
                if scheme == VersionScheme::Sequential && incompatible_updater(file, &path, scheme)
                {
                    return Err(invalid_updater(file, &path, scheme));
                }
            }
        }
    }
    for path in config.version_markers.keys() {
        let scheme = scheme_for(path, None);
        if requires_check(scheme) {
            return Err(invalid(path, "marker", scheme));
        }
    }
    Ok(())
}

fn incompatible_updater(file: &VersionFile, path: &str, scheme: VersionScheme) -> bool {
    semver_manifest(path)
        || matches!(
            file.updater,
            Updater::Marker
                | Updater::Generic
                | Updater::ReleasePlease
                | Updater::Go
                | Updater::Ruby
                | Updater::Elixir
                | Updater::R
                | Updater::Bazel
                | Updater::TerraformModule
                | Updater::KrmBlueprint
                | Updater::Dart
                | Updater::Sfdx
                | Updater::Deno
                | Updater::Jsr
        )
        || (scheme == VersionScheme::Sequential
            && matches!(file.updater, Updater::Plugin | Updater::Expo))
        || file.key.as_deref() == Some("semver")
            && matches!(
                file.updater,
                Updater::Android | Updater::Xcode | Updater::Plist
            )
}

fn semver_manifest(path: &str) -> bool {
    matches!(path.rsplit('/').next(), Some("Cargo.toml" | "package.json"))
}

fn invalid_updater(file: &VersionFile, path: &str, scheme: VersionScheme) -> Diagnostic {
    let updater = serde_json::to_value(file.updater).expect("updater names serialize");
    invalid(path, updater.as_str().unwrap(), scheme)
}

fn invalid(path: &str, updater: &str, scheme: VersionScheme) -> Diagnostic {
    let name = scheme.as_str();
    Diagnostic::new(
        "config.invalid_setting",
        format!("Version-file updater '{updater}' for '{path}' cannot write the {name} scheme."),
        format!("Choose a version-file updater that supports {name}, or use a compatible scheme for this component."),
    )
    .at(Location::File(path.into()))
}
