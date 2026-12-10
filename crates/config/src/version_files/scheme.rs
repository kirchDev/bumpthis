use super::{drift::inferred_owner, graph::manifest_paths};
use crate::{Config, Updater, VersionFile};
use bumpthis_core::{Diagnostic, VersionScheme};
use std::{collections::BTreeSet, path::Path};

fn validate(
    scheme: VersionScheme,
    path: &str,
    file: Option<&VersionFile>,
) -> Result<(), Diagnostic> {
    if scheme != VersionScheme::FourPart {
        return Ok(());
    }
    let updater = match path.rsplit('/').next().unwrap() {
        name @ ("Cargo.toml" | "package.json") => name.to_owned(),
        _ => match file.map(|file| file.updater) {
            Some(
                updater @ (Updater::Generic
                | Updater::ReleasePlease
                | Updater::KrmBlueprint
                | Updater::Dart
                | Updater::Deno
                | Updater::Jsr),
            ) => serde_json::to_value(updater)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned(),
            Some(Updater::Marker) if file.is_some_and(|file| file.key.is_none()) => "marker".into(),
            _ => return Ok(()),
        },
    };
    Err(Diagnostic::new(
        "config.invalid_setting",
        format!("The {updater} updater for '{path}' cannot write the four-part version scheme."),
        "Use a compatible version file such as a plain VERSION file, or change the component's version scheme.",
    ))
}

pub(super) fn file_scheme(config: &Config, file: &VersionFile) -> VersionScheme {
    let name = file
        .component
        .as_deref()
        .or_else(|| inferred_owner(config, Path::new(&file.path)));
    name.and_then(|name| config.components.get(name))
        .map_or(config.version_scheme, |component| component.version_scheme)
}

pub(super) fn validate_file(config: &Config, file: &VersionFile) -> Result<(), Diagnostic> {
    validate(file_scheme(config, file), &file.path, Some(file))
}

pub(crate) fn validate_scheme_updaters(
    config: &Config,
    root: &Path,
    revision: Option<&str>,
) -> Result<(), Diagnostic> {
    for file in &config.version_files {
        if !file.path.starts_with(":(glob)") || file.component.is_some() {
            validate_file(config, file)?;
        }
    }
    let roots = config
        .components
        .values()
        .map(|component| (component.path.as_path(), component.version_scheme));
    let paths = roots
        .chain(
            config
                .components
                .is_empty()
                .then_some((Path::new("."), config.version_scheme)),
        )
        .filter(|(_, scheme)| *scheme == VersionScheme::FourPart)
        .flat_map(|(path, _)| manifest_paths(path))
        .collect::<BTreeSet<_>>();
    for path in crate::manifest_files(root, revision, &paths)?.keys() {
        validate(VersionScheme::FourPart, path, None)?;
    }
    Ok(())
}
