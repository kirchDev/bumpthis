use crate::{
    Config, Registry, Updater,
    version_files::{drift, graph, markers, mobile},
};
use bumpthis_core::{
    CandidateChannel, ChannelMapping, Diagnostic, ReleaseVersion, TargetVersion, VersionTarget,
};
use bumpthis_git::{RootFile, read_root_files};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub type SettingsByComponent = BTreeMap<String, BTreeMap<VersionTarget, Settings>>;

#[cfg_attr(test, derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub mapping: BTreeMap<String, ChannelMapping>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            mapping: BTreeMap::new(),
        }
    }
}

pub(crate) fn validate(config: &Config) -> Result<(), Diagnostic> {
    for (name, settings) in &config.version_targets {
        let invalid = |message| {
            Diagnostic::new(
                "config.invalid_setting",
                message,
                "Check the version-targets table.",
            )
        };
        if !config.components.contains_key(name) && !(name == "." && config.components.is_empty()) {
            return Err(invalid(format!(
                "Unknown version-targets component '{name}'."
            )));
        }
        for (target, settings) in settings {
            for channel in settings.mapping.keys() {
                if !matches!(channel.as_str(), "nightly" | "snapshot")
                    && channel.parse::<CandidateChannel>().is_err()
                {
                    return Err(invalid(format!(
                        "Invalid prerelease channel '{channel}' for {name} {}.",
                        target.name()
                    )));
                }
            }
        }
    }
    Ok(())
}

pub fn manifest_target(path: &str) -> Option<VersionTarget> {
    Some(match path.rsplit('/').next()? {
        "package.json" => VersionTarget::Npm,
        "Cargo.toml" => VersionTarget::CratesIo,
        "pyproject.toml" => VersionTarget::Pypi,
        _ => return None,
    })
}

pub(crate) fn file_target(updater: Updater, path: &str) -> Option<VersionTarget> {
    Some(match updater {
        Updater::Android => VersionTarget::Android,
        Updater::Plist | Updater::Xcode => VersionTarget::Apple,
        Updater::DockerCompose | Updater::Kustomize => VersionTarget::Oci,
        Updater::Python if path.rsplit('/').next() == Some("pyproject.toml") => VersionTarget::Pypi,
        _ => return None,
    })
}

fn owner<'a>(config: &'a Config, path: &str) -> Option<&'a str> {
    drift::inferred_owner(config, Path::new(path))
        .or_else(|| config.components.is_empty().then_some("."))
}

fn settings<'a>(config: &'a Config, name: &str, target: VersionTarget) -> Option<&'a Settings> {
    config.version_targets.get(name)?.get(&target)
}

pub fn render_one(
    config: &Config,
    name: &str,
    target: VersionTarget,
    version: &ReleaseVersion,
) -> Option<TargetVersion> {
    let settings = settings(config, name, target);
    if settings.is_some_and(|s| !s.enabled) {
        return None;
    }
    let scheme = config
        .components
        .get(name)
        .map_or(config.version_scheme, |c| c.version_scheme);
    let no_mapping = BTreeMap::new();
    Some(target.render(
        name,
        scheme,
        version,
        settings.map_or(&no_mapping, |s| &s.mapping),
    ))
}

pub fn assess(
    root: &Path,
    head: &str,
    config: &Config,
    name: &str,
    version: &ReleaseVersion,
    check_builds: bool,
) -> Result<Vec<TargetVersion>, Diagnostic> {
    let dir = config
        .components
        .get(name)
        .map_or(Path::new("."), |c| &c.path);
    let mut active = BTreeSet::new();
    if let Some(selected) = config.version_targets.get(name) {
        active.extend(selected.keys().copied());
    }
    let manifests = if config.components.values().filter(|c| c.path == dir).count() <= 1 {
        graph::detected_package_manifests(root, head, dir)?
    } else {
        Vec::new()
    };
    active.extend(manifests.iter().filter_map(|path| manifest_target(path)));
    if let Some(registry) = config.publish.get(name) {
        match registry {
            Registry::Npm => {
                active.insert(VersionTarget::Npm);
            }
            Registry::CratesIo => {
                active.insert(VersionTarget::CratesIo);
            }
            Registry::Plugin(_) => {}
        }
    }
    let files = markers::configured_files(config, root, head)?;
    let fields = files
        .values()
        .flatten()
        .filter_map(|file| {
            let name_of_file = file_owner(config, file);
            (name_of_file == Some(name)).then_some((file, file_target(file.updater, &file.path)?))
        })
        .collect::<Vec<_>>();
    active.extend(fields.iter().map(|(_, target)| *target));
    let mut results = Vec::new();
    for target in active {
        let Some(mut result) = render_one(config, name, target, version) else {
            continue;
        };
        if let Some(blocker) = &mut result.blocker
            && let Some(path) = manifests
                .iter()
                .find(|path| manifest_target(path) == Some(target))
        {
            blocker.message = format!("{path}: {}", blocker.message);
        }
        if check_builds {
            for (file, _) in fields.iter().filter(|(_, t)| *t == target) {
                add_build(root, head, file, &mut result);
                if result.blocker.is_some() {
                    break;
                }
            }
        }
        results.push(result);
    }
    Ok(results)
}

pub fn assess_file(
    root: &Path,
    head: &str,
    config: &Config,
    file: &crate::VersionFile,
    version: &ReleaseVersion,
) -> Option<TargetVersion> {
    let owner = file_owner(config, file)?;
    let target = file_target(file.updater, &file.path)?;
    let mut result = render_one(config, owner, target, version)?;
    add_build(root, head, file, &mut result);
    Some(result)
}

fn add_build(root: &Path, head: &str, file: &crate::VersionFile, result: &mut TargetVersion) {
    let Some(value) = result.version.as_deref() else {
        return;
    };
    if !matches!(result.target, VersionTarget::Android | VersionTarget::Apple) {
        return;
    }
    let read = || -> Result<Option<u64>, Diagnostic> {
        let source = match read_root_files(root, head, &[&file.path])?.remove(&file.path) {
            Some(RootFile::Regular(bytes)) => String::from_utf8(bytes).ok(),
            _ => None,
        }
        .ok_or_else(|| {
            crate::version_files::invalid(
                &file.path,
                "Expected a tracked regular UTF-8 version file.",
            )
        })?;
        let tagged = mobile::tagged_builds(root, head, std::iter::once(file))?;
        mobile::planned_build(
            file.updater,
            &source,
            value,
            file.key.as_deref(),
            tagged.get(&file.path).copied().unwrap_or(0),
            value != result.main_version,
        )
        .map_err(|why| crate::version_files::invalid(&file.path, why))
    };
    match read() {
        Ok(Some(number)) => {
            result.build_numbers.insert(file.path.clone(), number);
        }
        Ok(None) => {}
        Err(error) => {
            result.block(&format!("{}: {}", file.path, error.message), "Check the version file and build history. Use increment mode if the derived counter cannot advance.");
        }
    }
}

pub(crate) fn file_owner<'a>(config: &'a Config, file: &'a crate::VersionFile) -> Option<&'a str> {
    file.component
        .as_deref()
        .or_else(|| platform_owner(config, &file.path, file_target(file.updater, &file.path)))
}

pub fn manifest_owner<'a>(config: &'a Config, path: &str) -> Option<&'a str> {
    platform_owner(config, path, manifest_target(path))
}

fn platform_owner<'a>(
    config: &'a Config,
    path: &str,
    target: Option<VersionTarget>,
) -> Option<&'a str> {
    owner(config, path).or_else(|| {
        let target = target?;
        drift::inferred_owner_with(config, Path::new(path), |component| {
            settings(config, &component.name, target).is_some_and(|s| s.enabled)
        })
    })
}

pub fn require_valid(targets: &[TargetVersion]) -> Result<(), Diagnostic> {
    if let Some(blocker) = targets.iter().find_map(|target| target.blocker.as_ref()) {
        return Err(blocker.clone());
    }
    Ok(())
}

pub fn rendered(targets: &[TargetVersion], target: VersionTarget) -> Option<&str> {
    targets
        .iter()
        .find(|row| row.target == target)?
        .version
        .as_deref()
}
