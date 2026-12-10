use std::{collections::BTreeMap, path::Path};

use super::{Effect, MANIFEST, RP_CONFIG, Unmapped, invalid};
use crate::version_files::presets;
mod strategies;
use crate::{
    Config, Files, Settings, Updater, VersionFile, file_text, settings::ComponentSettings,
};
use bumpthis_core::{Diagnostic, Location};
use serde::Deserialize;
use serde_json::{Map, Value};
use strategies::Project;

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
                "version-file"
                    if value.is_string() && matches!(kind, Some("ruby" | "go" | "bazel")) =>
                {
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

fn normalize_jsonpath(key: &str) -> String {
    let mut result = String::new();
    let mut chars = key.chars().peekable();
    let mut quote = None;
    while let Some(c) = chars.next() {
        result.push(c);
        if let Some(delimiter) = quote {
            if c == '\\' {
                result.extend(chars.next());
            } else if c == delimiter {
                quote = None;
            }
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if matches!(c, '=' | '!') && chars.next_if_eq(&'=').is_some() {
            result.push('=');
            chars.next_if_eq(&'=');
        }
    }
    result
}

fn extra_files(
    value: &Value,
    base: &str,
    date_format: Option<&Value>,
    project: &Project,
    component: &str,
    findings: &mut Vec<Unmapped>,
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
    let mut files = Vec::new();
    for value in entries {
        let mut skip = |path: &str, reason: String| {
            findings.push(Unmapped::new(
                RP_CONFIG,
                path,
                value,
                Some(component),
                Effect::Presentation(format!("not migrated: {reason}")),
            ));
        };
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
                    let key = normalize_jsonpath(
                        &entry
                            .jsonpath
                            .ok_or_else(|| invalid(RP_CONFIG, "extra-files: missing jsonpath"))?,
                    );
                    if let Err(e) = serde_json_path::JsonPath::parse(&key) {
                        skip(&entry.path, format!("unsupported JSONPath {key}: {e}"));
                        continue;
                    }
                    (updater, Some(key))
                }
                "xml" => {
                    let key = entry
                        .xpath
                        .ok_or_else(|| invalid(RP_CONFIG, "extra-files: missing xpath"))?;
                    if let Err(e) = xpath_eval::parse(&key) {
                        skip(&entry.path, format!("unsupported XPath {key}: {e}"));
                        continue;
                    }
                    (Updater::Xml, Some(key))
                }
                "generic" => (Updater::Generic, date_key),
                "pom" => (Updater::Xml, Some(presets::MAVEN.into())),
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
        let paths = if glob && path.contains('{') {
            let pattern = globset::GlobBuilder::new(&path)
                .literal_separator(true)
                .build()
                .map_err(|e| invalid(RP_CONFIG, e))?
                .compile_matcher();
            let paths: Vec<_> = project
                .all_paths()?
                .into_iter()
                .filter(|p| pattern.is_match(p))
                .collect();
            if paths.is_empty() {
                skip(&path, "brace glob matched no files".into());
            }
            paths
        } else if glob {
            vec![format!(":(glob){path}")]
        } else {
            vec![path]
        };
        files.extend(paths.into_iter().map(|path| VersionFile {
            path,
            updater,
            key: key.clone(),
            component: None,
        }));
    }
    Ok(files)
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
        let entries = effective.get("extra-files").cloned();
        let date = effective.get("date-format").cloned();
        let package: Package = serde_json::from_value(Value::Object(effective))
            .map_err(|e| invalid(source, format!("packages.{path}: {e}")))?;
        let project = Project::new(root, revision, &path)?;
        let kind = package.release_type.as_deref().unwrap_or("");
        let mut name = package.component.or(package.package_name);
        if name.is_none() && kind == "helm" {
            name = Some(project.chart_name()?);
        }
        let name = name.unwrap_or_else(|| {
            Path::new(&path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&path)
                .to_owned()
        });
        let extras = entries
            .as_ref()
            .map(|entries| {
                extra_files(
                    entries,
                    &path,
                    date.as_ref(),
                    &project,
                    &name,
                    &mut findings,
                )
            })
            .transpose()?
            .unwrap_or_default();
        for mut file in extras {
            file.component = Some(name.clone());
            settings.version_files.push(file);
        }
        if let Some(kind) = package.release_type.as_deref() {
            settings.version_files.extend(project.strategy_files(
                kind,
                &name,
                package.version_file.as_deref(),
                &mut findings,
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
            template.push_str(if kind == "ruby" {
                "/"
            } else {
                package.tag_separator.as_deref().unwrap_or("-")
            });
        }
        if package.include_v_in_tag.unwrap_or(true) {
            template.push('v');
        }
        template.push_str("{version}");
        let component = ComponentSettings {
            draft: package.draft,
            api_minimum: false,
            major_tag: None,
            initial_version: (kind == "helm").then(|| "1.0.0".into()),
            release_as: package.release_as.filter(|s| !s.is_empty()),
            changelog: changelog(&overrides, Some((&path, &name)), &mut findings)?,
            version_scheme: None,
            calver_pattern: None,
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
