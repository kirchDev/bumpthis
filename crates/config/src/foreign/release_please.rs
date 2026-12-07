use std::{collections::BTreeMap, path::Path};

use super::{Effect, MANIFEST, RP_CONFIG, Unmapped, invalid};
use crate::version_files::presets;
use crate::{
    Config, Files, Settings, Updater, VersionFile, file_text, settings::ComponentSettings,
};
use bumpthis_core::{Diagnostic, Location};
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Package {
    release_type: Option<String>,
    version_file: Option<String>,
    component: Option<String>,
    draft: Option<bool>,
    release_as: Option<String>,
    package_name: Option<String>,
    tag_separator: Option<String>,
    include_component_in_tag: Option<bool>,
    include_v_in_tag: Option<bool>,
    bump_minor_pre_major: bool,
    bump_patch_for_minor_pre_major: bool,
}

fn changelog(
    map: &Map<String, Value>,
    component: Option<(&str, &str)>,
    findings: &mut Vec<Unmapped>,
) -> Result<bumpthis_core::changelog::ChangelogOptions, Diagnostic> {
    #[derive(Deserialize, Default)]
    #[serde(default, rename_all = "kebab-case")]
    struct Rendering {
        changelog_sections: Option<Vec<bumpthis_core::changelog::Section>>,
        include_commit_authors: Option<bool>,
        date_format: Option<String>,
    }
    let rendering: Rendering =
        serde_json::from_value(Value::Object(map.clone())).map_err(|e| invalid(RP_CONFIG, e))?;
    let date_format = rendering.date_format.filter(|format| {
        if let Err(why) = crate::changelog::validate_date_format(format) {
            let field = component.map_or_else(
                || "date-format".into(),
                |(path, _)| format!("packages[{path}].date-format"),
            );
            findings.push(Unmapped::new(
                RP_CONFIG,
                &field,
                &map["date-format"],
                component.map(|(_, name)| name),
                Effect::Presentation(why.message),
            ));
            false
        } else {
            true
        }
    });
    Ok(bumpthis_core::changelog::ChangelogOptions {
        changelog_sections: rendering.changelog_sections,
        changelog_authors: rendering.include_commit_authors,
        changelog_date_format: date_format,
        ..Default::default()
    })
}

fn read_object(files: &Files, name: &str) -> Result<Map<String, Value>, Diagnostic> {
    match files.get(name) {
        None => Ok(Map::new()),
        Some(file) => serde_json::from_str(file_text(name, file)?).map_err(|e| invalid(name, e)),
    }
}

fn unmapped(
    settings: &Map<String, Value>,
    package: Option<(&str, &str)>,
    kind: Option<&str>,
) -> Vec<Unmapped> {
    settings
        .iter()
        .filter_map(|(key, value)| {
            let effect = match key.as_str() {
                "signoff" if package.is_none() => return None,
                "draft"
                | "extra-files"
                | "changelog-sections"
                | "include-commit-authors"
                | "date-format"
                | "component"
                | "release-as"
                | "package-name"
                | "tag-separator"
                | "include-component-in-tag"
                | "include-v-in-tag"
                | "bump-minor-pre-major"
                | "bump-patch-for-minor-pre-major" => return None,
                "release-type"
                    if value
                        .as_str()
                        .is_some_and(|kind| !presets::patterns(kind).is_empty()) =>
                {
                    return None;
                }
                "version-file" if value.is_string() && matches!(kind, Some("ruby" | "go")) => {
                    return None;
                }
                "release-type"
                    if matches!(value.as_str(), Some("simple" | "rust" | "node" | "python")) =>
                {
                    Effect::Output
                }
                "$schema"
                | "changelog-path"
                | "draft-pull-request"
                | "pull-request-title-pattern"
                | "pull-request-header"
                | "pull-request-footer"
                | "labels" => Effect::Output,
                "plugins" if value.as_array().is_some_and(Vec::is_empty) => Effect::Output,
                "plugins" => Effect::Plugins,
                _ => Effect::Unknown,
            };
            let field = package.map_or_else(
                || key.clone(),
                |(path, _)| format!("packages[{path}].{key}"),
            );
            Some(Unmapped::new(
                RP_CONFIG,
                &field,
                value,
                package.map(|(_, name)| name),
                effect,
            ))
        })
        .collect()
}

fn extra_files(
    value: &Value,
    base: &str,
    date_format: Option<&Value>,
) -> Result<Vec<VersionFile>, Diagnostic> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ExtraFile {
        path: String,
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        glob: bool,
        jsonpath: Option<String>,
        xpath: Option<String>,
    }
    let entries = value
        .as_array()
        .ok_or_else(|| invalid(RP_CONFIG, "extra-files: expected an array"))?;
    entries
        .iter()
        .map(|value| {
            let date_key = date_format.and_then(Value::as_str).map(str::to_owned);
            let (path, updater, key, glob) = if let Some(path) = value.as_str() {
                (path.to_owned(), Updater::ReleasePlease, date_key, false)
            } else {
                let entry: ExtraFile = serde_json::from_value(value.clone())
                    .map_err(|e| invalid(RP_CONFIG, format!("extra-files: {e}")))?;
                let (updater, key) = match entry.kind.as_str() {
                    "json" | "yaml" | "toml" => {
                        let updater = serde_json::from_value(Value::String(entry.kind))
                            .map_err(|e| invalid(RP_CONFIG, e))?;
                        (
                            updater,
                            Some(entry.jsonpath.ok_or_else(|| {
                                invalid(RP_CONFIG, "extra-files: missing jsonpath")
                            })?),
                        )
                    }
                    "xml" => (
                        Updater::Xml,
                        Some(
                            entry
                                .xpath
                                .ok_or_else(|| invalid(RP_CONFIG, "extra-files: missing xpath"))?,
                        ),
                    ),
                    "generic" => (Updater::Generic, date_key),
                    "pom" => (
                        Updater::Xml,
                        Some("/*[local-name()='project']/*[local-name()='version']".into()),
                    ),
                    kind => {
                        return Err(invalid(
                            RP_CONFIG,
                            format!("extra-files: unsupported type '{kind}'"),
                        ));
                    }
                };
                (entry.path, updater, key, entry.glob)
            };
            let path = if let Some(rooted) = path.strip_prefix('/') {
                rooted.to_owned()
            } else if base == "." {
                path
            } else {
                format!("{base}/{path}")
            };
            let path = if glob { format!(":(glob){path}") } else { path };
            Ok(VersionFile {
                path,
                updater,
                key,
                component: None,
            })
        })
        .collect()
}

pub(super) fn import(
    files: &Files,
    root: &Path,
    revision: Option<&str>,
) -> Result<Config, Diagnostic> {
    let source = if files.contains_key(RP_CONFIG) {
        RP_CONFIG
    } else {
        MANIFEST
    };
    let mut defaults = read_object(files, RP_CONFIG)?;
    let manifest = read_object(files, MANIFEST)?;
    let packages: BTreeMap<String, Map<String, Value>> = match defaults.remove("packages") {
        Some(packages) => serde_json::from_value(packages)
            .map_err(|e| invalid(source, format!("packages: {e}")))?,
        None if manifest.is_empty() => [(".".into(), Map::new())].into(),
        None => manifest
            .keys()
            .map(|path| (path.clone(), Map::new()))
            .collect(),
    };
    for (path, version) in &manifest {
        if version.as_str().is_none() {
            return Err(invalid(
                MANIFEST,
                format!("{path}: expected a version string"),
            ));
        }
    }
    if packages.is_empty() {
        return Err(invalid(
            source,
            "packages: expected at least one package path",
        ));
    }
    let mut findings = unmapped(
        &defaults,
        None,
        defaults.get("release-type").and_then(Value::as_str),
    );
    let mut settings = Settings::default();
    settings.draft = serde_json::from_value(defaults.get("draft").cloned().unwrap_or(false.into()))
        .map_err(|e| invalid(source, format!("draft: {e}")))?;
    settings.signoff = defaults
        .get("signoff")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|e| invalid(source, format!("signoff: {e}")))?;
    settings.changelog = changelog(&defaults, None, &mut findings)?;
    for (path, overrides) in packages {
        let mut effective = defaults.clone();
        effective.extend(overrides.clone());
        let extras = effective
            .get("extra-files")
            .map(|entries| extra_files(entries, &path, effective.get("date-format")))
            .transpose()?
            .unwrap_or_default();
        let package: Package = serde_json::from_value(Value::Object(effective))
            .map_err(|e| invalid(source, format!("packages.{path}: {e}")))?;
        let name = package
            .component
            .or(package.package_name)
            .unwrap_or_else(|| {
                Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&path)
                    .to_owned()
            });
        for mut file in extras {
            file.component = Some(name.clone());
            settings.version_files.push(file);
        }
        if let Some(kind) = package.release_type.as_deref() {
            settings.version_files.extend(strategy_files(
                root,
                revision,
                &path,
                kind,
                &name,
                package.version_file.as_deref(),
            )?);
        }
        findings.extend(unmapped(
            &overrides,
            Some((&path, &name)),
            package.release_type.as_deref(),
        ));
        let mut template = String::new();
        if package.include_component_in_tag.unwrap_or(name != ".") {
            template.push_str("{component}");
            template.push_str(package.tag_separator.as_deref().unwrap_or("-"));
        }
        if package.include_v_in_tag.unwrap_or(true) {
            template.push('v');
        }
        template.push_str("{version}");
        let component = ComponentSettings {
            draft: package.draft,
            major_tag: None,
            initial_version: None,
            release_as: package.release_as.filter(|s| !s.is_empty()),
            changelog: changelog(&overrides, Some((&path, &name)), &mut findings)?,
            version_scheme: None,
            path: Some(path.into()),
            tag_template: Some(template),
            breaking_as_minor_before_one: Some(package.bump_minor_pre_major),
            feature_as_patch_before_one: Some(package.bump_patch_for_minor_pre_major),
        };
        if settings
            .components
            .insert(name.clone(), component)
            .is_some()
        {
            return Err(invalid(
                source,
                format!("duplicate component name '{name}'"),
            ));
        }
    }
    let mut config = settings
        .resolve()
        .map_err(|e| e.at(Location::File(source.into())))?;
    config.unmapped = findings;
    Ok(config)
}

fn strategy_files(
    root: &Path,
    revision: Option<&str>,
    directory: &str,
    kind: &str,
    name: &str,
    version_file: Option<&str>,
) -> Result<Vec<crate::VersionFile>, Diagnostic> {
    use crate::Updater::*;
    let mut files = Vec::new();
    let prefix = if directory == "." {
        String::new()
    } else {
        format!("{directory}/")
    };
    let literal_prefix = regex::escape(&prefix);
    for &(pattern, updater, default_key) in presets::patterns(kind) {
        let custom = matches!(updater, Go | Ruby)
            .then_some(version_file)
            .flatten();
        let spec = match custom {
            Some(path) => format!(":(top,literal){prefix}{path}"),
            None => format!(":(top,glob){literal_prefix}{pattern}"),
        };
        let paths = bumpthis_git::workspace_paths(root, revision, &[spec])?;
        for path in paths {
            let mut key = default_key.map(str::to_owned);
            match updater {
                GemfileLock => key = Some(name.to_owned()),
                Expo => {
                    let package = format!("{prefix}package.json");
                    let packages =
                        crate::manifest_files(root, revision, &[package.clone()].into())?;
                    if let Some(file) = packages.get(&package) {
                        let doc: Value = serde_json::from_str(file_text(&package, file)?)
                            .map_err(|e| invalid(&package, e))?;
                        key = doc
                            .pointer("/dependencies/expo")
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                    }
                }
                Python | KrmBlueprint => {
                    let sources = crate::manifest_files(root, revision, &[path.clone()].into())?;
                    let Some(source) = sources.get(&path) else {
                        continue;
                    };
                    let text = file_text(&path, source)?;
                    let candidate = presets::file(path.clone(), updater, None);
                    if !candidate.has_literal(text) {
                        continue;
                    }
                }
                _ => {}
            }
            files.push(presets::file(path, updater, key.as_deref()));
        }
    }
    Ok(files)
}
