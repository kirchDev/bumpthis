use std::{collections::BTreeMap, path::Path};

use super::{Effect, MANIFEST, RP_CONFIG, Unmapped, invalid};
use crate::{Config, Files, Settings, file_text, settings::ComponentSettings};
use bumpthis_core::{Diagnostic, Location};
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Package {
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

fn unmapped(settings: &Map<String, Value>, package: Option<(&str, &str)>) -> Vec<Unmapped> {
    settings
        .iter()
        .filter_map(|(key, value)| {
            let effect = match key.as_str() {
                "signoff" if package.is_none() => return None,
                "draft"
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

pub(super) fn import(files: &Files) -> Result<Config, Diagnostic> {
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
    let mut findings = unmapped(&defaults, None);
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
        findings.extend(unmapped(&overrides, Some((&path, &name))));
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
