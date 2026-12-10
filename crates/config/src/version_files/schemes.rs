use crate::{Config, Updater, manifest_files};
use bumpthis_core::{Diagnostic, Location, VersionScheme};
use std::{collections::BTreeSet, path::Path};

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
    let accepts = |scheme| scheme != VersionScheme::Pep440;
    let incompatible: BTreeSet<_> = roots
        .into_iter()
        .filter(|&(_, scheme)| !accepts(scheme))
        .flat_map(|(dir, _)| super::graph::manifest_paths(dir))
        .filter(|p| semver_manifest(p))
        .collect();
    if incompatible.is_empty() {
        return Ok(());
    }

    for (path, file) in manifest_files(root, revision, &incompatible)? {
        let filename = path.rsplit('/').next().unwrap();
        let doc = super::Document::parse(filename, crate::file_text(&path, &file)?)
            .map_err(|why| super::invalid(&path, why))?;
        if doc.version_field().1
            && doc
                .name()
                .map_err(|why| super::invalid(&path, why))?
                .is_some()
        {
            return Err(invalid(&path, filename));
        }
    }

    let scheme_for = |path: &str, component: Option<&str>| {
        component
            .or_else(|| super::drift::inferred_owner(config, Path::new(path)))
            .and_then(|name| config.components.get(name))
            .map_or(config.version_scheme, |c| c.version_scheme)
    };
    for file in &config.version_files {
        if accepts(scheme_for(&file.path, file.component.as_deref())) {
            continue;
        }
        let numeric_or_semver = matches!(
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
        ) || file.key.as_deref() == Some("semver")
            && matches!(
                file.updater,
                Updater::Android | Updater::Xcode | Updater::Plist
            );
        if semver_manifest(&file.path) || numeric_or_semver {
            let updater = serde_json::to_value(file.updater).expect("updater names serialize");
            return Err(invalid(&file.path, updater.as_str().unwrap()));
        }
    }
    for path in config.version_markers.keys() {
        if !accepts(scheme_for(path, None)) {
            return Err(invalid(path, "marker"));
        }
    }
    Ok(())
}

fn semver_manifest(path: &str) -> bool {
    matches!(path.rsplit('/').next(), Some("Cargo.toml" | "package.json"))
}

fn invalid(path: &str, updater: &str) -> Diagnostic {
    Diagnostic::new(
        "config.invalid_setting",
        format!("Version-file updater '{updater}' for '{path}' cannot write the pep440 scheme."),
        "Choose a version-file updater that supports PEP 440, or use a compatible scheme for this component.",
    )
    .at(Location::File(path.into()))
}
