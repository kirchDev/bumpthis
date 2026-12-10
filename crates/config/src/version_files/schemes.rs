use std::{collections::BTreeSet, path::Path};

use bumpthis_core::{Diagnostic, VersionScheme};

use crate::{Config, Updater, file_text};

use super::{Document, drift::inferred_owner, graph::manifest_paths, invalid};

pub(crate) fn validate_schemes(
    root: &Path,
    revision: Option<&str>,
    config: &Config,
) -> Result<(), Diagnostic> {
    let implicit_root =
        config.components.is_empty() && config.version_scheme == VersionScheme::Sequential;
    let dirs = config
        .components
        .values()
        .filter(|c| c.version_scheme == VersionScheme::Sequential)
        .map(|c| c.path.as_path())
        .chain(implicit_root.then_some(Path::new(".")));
    let paths: BTreeSet<_> = dirs
        .flat_map(manifest_paths)
        .filter(|path| !path.ends_with("pyproject.toml"))
        .collect();
    if paths.is_empty() {
        return Ok(());
    }

    for (path, file) in crate::manifest_files(root, revision, &paths)? {
        let name = path.rsplit('/').next().unwrap();
        let doc =
            Document::parse(name, file_text(&path, &file)?).map_err(|why| invalid(&path, why))?;
        if doc.version_field().1 && doc.name().map_err(|why| invalid(&path, why))?.is_some() {
            return Err(incompatible(name, &path));
        }
    }
    let sequential = |path: &str, component: Option<&str>| {
        implicit_root
            || component
                .or_else(|| inferred_owner(config, Path::new(path)))
                .is_some_and(|name| {
                    config.components[name].version_scheme == VersionScheme::Sequential
                })
    };
    for file in &config.version_files {
        if !matches!(
            file.updater,
            Updater::Plugin
                | Updater::Marker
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
                | Updater::Deno
                | Updater::Jsr
                | Updater::Expo
                | Updater::Sfdx
        ) && !(file.key.as_deref() == Some("semver")
            && matches!(
                file.updater,
                Updater::Android | Updater::Xcode | Updater::Plist
            ))
        {
            continue;
        }
        let paths = if file.path.starts_with(":(glob)") {
            bumpthis_git::workspace_paths(root, revision, std::slice::from_ref(&file.path))?
        } else {
            vec![file.path.clone()]
        };
        for path in paths {
            if sequential(&path, file.component.as_deref()) {
                let updater =
                    serde_json::to_value(file.updater).expect("updater names are strings");
                return Err(incompatible(updater.as_str().unwrap(), &path));
            }
        }
    }
    for path in config.version_markers.keys() {
        if sequential(path, None) {
            return Err(incompatible("marker", path));
        }
    }
    Ok(())
}

fn incompatible(updater: &str, path: &str) -> Diagnostic {
    Diagnostic::new(
        "config.invalid_setting",
        format!(
            "Version updater '{updater}' for '{path}' cannot write the sequential version scheme."
        ),
        "Use an updater that writes an integer version, such as plain, or choose a compatible version scheme.",
    )
}
