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

mod ecosystems;
pub(crate) use ecosystems::{add_manifest_fields, check_paths, maven_has_literal_version};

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

pub(crate) fn file_target(file: &crate::VersionFile) -> Option<VersionTarget> {
    let filename = file.path.rsplit('/').next()?;
    Some(match file.updater {
        Updater::Android => VersionTarget::Android,
        Updater::Plist | Updater::Xcode => VersionTarget::Apple,
        Updater::DockerCompose | Updater::Kustomize => VersionTarget::Oci,
        Updater::Python if filename == "pyproject.toml" => VersionTarget::Pypi,
        Updater::Xml if filename == "pom.xml" => VersionTarget::Maven,
        Updater::Xml
            if matches!(
                filename.rsplit_once('.'),
                Some((_, "csproj" | "fsproj" | "vbproj" | "nuspec"))
            ) =>
        {
            VersionTarget::Nuget
        }
        Updater::Ruby | Updater::GemfileLock => VersionTarget::Rubygems,
        Updater::Yaml if filename == "Chart.yaml" && file.key.as_deref() == Some("$.version") => {
            VersionTarget::Helm
        }
        Updater::Json
            if filename == "manifest.json" && file.key.as_deref() == Some("$.version") =>
        {
            VersionTarget::Chrome
        }
        _ => return None,
    })
}

pub fn manifest_target_at(
    root: &Path,
    head: &str,
    path: &str,
) -> Result<Option<VersionTarget>, Diagnostic> {
    let target = manifest_target(path);
    if target == Some(VersionTarget::Npm)
        && let Some(file) = read_root_files(root, head, &[path])?.get(path)
        && let Ok(source) = crate::file_text(path, file)
        && let Ok(json) = serde_json::from_str::<serde_json::Value>(source)
        && json.pointer("/engines/vscode").is_some()
    {
        return Ok(Some(VersionTarget::Vscode));
    }
    Ok(target)
}

pub(crate) fn npm_named(config: &Config, name: &str) -> bool {
    settings(config, name, VersionTarget::Npm).is_some_and(|s| s.enabled)
        || matches!(config.publish.get(name), Some(Registry::Npm))
}

fn check_shared_version(results: &mut [TargetVersion]) {
    let Some(npm) = rendered(results, VersionTarget::Npm).map(str::to_owned) else {
        return;
    };
    if let Some(vscode) = results
        .iter_mut()
        .find(|row| row.target == VersionTarget::Vscode)
        && let Some(value) = &vscode.version
        && *value != npm
    {
        vscode.block(
            &format!("package.json version would be {value} for VS Code and {npm} for npm."),
            "Use matching channel mappings or disable one target for this component.",
        );
    }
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
    let mut manifests = BTreeMap::new();
    let roots = config.components.values().filter(|c| c.path == dir).count();
    for path in graph::detected_package_manifests(root, head, dir)? {
        if let Some(target) = manifest_target_at(root, head, &path)?
            && (roots <= 1 || platform_owner(config, &path, Some(target)) == Some(name))
        {
            active.insert(target);
            manifests.insert(target, path);
        }
    }
    let [module, changelog] = ecosystems::check_paths(dir);
    let checked = read_root_files(root, head, &[&module, &changelog])?;
    for (path, target) in [
        (&module, VersionTarget::Go),
        (&changelog, VersionTarget::Debian),
    ] {
        if checked.contains_key(path)
            && (roots <= 1 || platform_owner(config, path, Some(target)) == Some(name))
        {
            active.insert(target);
        }
    }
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
            (name_of_file == Some(name)).then_some((file, file_target(file)?))
        })
        .collect::<Vec<_>>();
    active.extend(fields.iter().map(|(_, target)| *target));
    let mut results = Vec::new();
    for target in active {
        let Some(mut result) = render_one(config, name, target, version) else {
            continue;
        };
        match target {
            VersionTarget::Go => {
                ecosystems::check_go(config, dir, &module, checked.get(&module), &mut result)?
            }
            VersionTarget::Debian => {
                ecosystems::check_debian(&changelog, checked.get(&changelog), &mut result)
            }
            VersionTarget::Nuget => ecosystems::check_nuget(root, head, config, &mut result)?,
            _ => {}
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
    if manifests.contains_key(&VersionTarget::Vscode) {
        check_shared_version(&mut results);
    }
    for result in &mut results {
        if let Some(blocker) = &mut result.blocker
            && let Some(path) = manifests.get(&result.target)
        {
            blocker.message = format!("{path}: {}", blocker.message);
        }
    }
    Ok(results)
}

pub fn assess_manifest(
    config: &Config,
    path: &str,
    target: Option<VersionTarget>,
    version: &ReleaseVersion,
) -> Vec<TargetVersion> {
    let Some((owner, target)) = platform_owner(config, path, target).zip(target) else {
        return Vec::new();
    };
    let mut results: Vec<_> = render_one(config, owner, target, version)
        .into_iter()
        .collect();
    if target == VersionTarget::Vscode && npm_named(config, owner) {
        results.extend(render_one(config, owner, VersionTarget::Npm, version));
        check_shared_version(&mut results);
    }
    results
}

pub fn assess_file(
    root: &Path,
    head: &str,
    config: &Config,
    file: &crate::VersionFile,
    version: &ReleaseVersion,
) -> Result<Option<TargetVersion>, Diagnostic> {
    let Some((owner, target)) = file_owner(config, file).zip(file_target(file)) else {
        return Ok(None);
    };
    let Some(mut result) = render_one(config, owner, target, version) else {
        return Ok(None);
    };
    if target == VersionTarget::Nuget {
        ecosystems::check_nuget(root, head, config, &mut result)?;
    }
    add_build(root, head, file, &mut result);
    Ok(Some(result))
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
        .or_else(|| platform_owner(config, &file.path, file_target(file)))
}

pub(crate) fn platform_owner<'a>(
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
