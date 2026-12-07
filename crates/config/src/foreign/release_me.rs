//! Translate release-me's declarative keys into the validated native schema.
use super::{Effect, Unmapped, invalid, object};
use crate::{Config, Settings};
use bumpthis_core::{Diagnostic, Location};
use bumpthis_git::{TagFormat, reachable_tags_at};
use serde_json::{Map, Value};
use std::path::Path;

pub(super) const SOURCE: &str = "release-me.yaml";

fn files(value: &Value) -> Result<Vec<crate::VersionFile>, Diagnostic> {
    let entries = value
        .as_array()
        .ok_or_else(|| invalid(SOURCE, "files: expected an array"))?;
    entries
        .iter()
        .map(|value| {
            if let Some(file) = ecosystem_file(value)? {
                return Ok(file);
            }
            let mut entry = object(SOURCE, "files", value)?.clone();
            entry.entry("updater").or_insert("marker".into());
            let mut file: crate::VersionFile = serde_json::from_value(entry.into())
                .map_err(|e| invalid(SOURCE, format!("files: {e}")))?;
            match file.updater {
                crate::Updater::Xml
                | crate::Updater::Json
                | crate::Updater::Yaml
                | crate::Updater::Toml => {
                    let key = file.key.as_deref().ok_or_else(|| {
                        invalid(SOURCE, format!("files.{} requires a key", file.path))
                    })?;
                    let mut path = String::new();
                    if file.updater != crate::Updater::Xml {
                        path.push('$');
                    }
                    for name in key.split('.') {
                        if name.is_empty() {
                            return Err(invalid(SOURCE, "files: empty dotted key segment"));
                        }
                        if file.updater == crate::Updater::Xml {
                            if name.contains("'") {
                                return Err(invalid(SOURCE, "files: invalid XML element name"));
                            }
                            path.push_str(&format!("/*[local-name()='{name}']"));
                        } else {
                            path.push_str(&format!("[{}]", Value::String(name.into())));
                        }
                    }
                    file.key = Some(path);
                }
                crate::Updater::Marker | crate::Updater::Plain | crate::Updater::Generic
                    if file.key.is_some() =>
                {
                    return Err(invalid(SOURCE, format!("files.{} takes no key", file.path)));
                }
                _ => {}
            }
            Ok(file)
        })
        .collect()
}

pub(super) fn import(
    text: &str,
    root: &Path,
    revision: Option<&str>,
) -> Result<Config, Diagnostic> {
    let mut source: Map<String, Value> =
        serde_yaml_ng::from_str(text).map_err(|e| invalid(SOURCE, e))?;
    let locked = source
        .get("versioning")
        .is_some_and(|mode| mode == "locked");
    let mut findings = Vec::new();
    let mention = source
        .remove("comment-mention")
        .unwrap_or_else(|| "@release-me".into());
    let mut labels = Config::default().prerelease_labels;
    if let Some(Value::Object(settings)) = source.get_mut("labels") {
        if let Some(entries) = settings.remove("prerelease") {
            for (channel, value) in object(SOURCE, "labels.prerelease", &entries)? {
                match value {
                    Value::Bool(false) => {
                        labels.remove(channel);
                    }
                    Value::String(label) if label.is_empty() => {
                        labels.remove(channel);
                    }
                    Value::String(label) => {
                        labels.insert(channel.clone(), label.clone());
                    }
                    _ => {
                        return Err(invalid(
                            SOURCE,
                            format!("labels.prerelease.{channel}: expected a label name or false"),
                        ));
                    }
                }
            }
        }
        if settings.is_empty() {
            source.remove("labels");
        }
    }
    let inherited_files = source
        .get("files")
        .map(files)
        .transpose()?
        .unwrap_or_default();
    let mut version_files = Vec::new();
    let mut native = translate(&source, None, false, &mut findings);
    native.insert("comment-mention".into(), mention);
    native.insert("prerelease-labels".into(), serde_json::json!(labels));
    // release-me uses a major bump for a breaking change before 1.0 by default.
    native
        .entry("breaking-as-minor-before-one")
        .or_insert(false.into());
    if let Some(value) = source.get("components") {
        let mut components = Map::new();
        for (name, value) in object(SOURCE, "components", value)? {
            let path = format!("components.{name}");
            let entry = object(SOURCE, &path, value)?;
            if let Some(value) = entry.get("files") {
                version_files.extend(files(value)?);
            } else {
                for file in &inherited_files {
                    if !version_files.contains(file) {
                        version_files.push(file.clone());
                    }
                }
            }
            let mut component = translate(
                entry,
                Some(name),
                source.contains_key("changelog-sections"),
                &mut findings,
            );
            if entry.contains_key("release-as")
                && (locked
                    || source
                        .get("versioning")
                        .is_some_and(|mode| mode == "linked"))
            {
                return Err(invalid(
                    SOURCE,
                    format!(
                        "{path}.release-as: set release-as at the top level when components share a version"
                    ),
                ));
            }
            if locked {
                // release-me calculates the family version with the top-level rules.
                for field in [
                    "initial-version",
                    "breaking-as-minor-before-one",
                    "feature-as-patch-before-one",
                ] {
                    component.remove(field);
                }
            }
            if !entry.get("path").is_some_and(Value::is_string) {
                return Err(invalid(
                    SOURCE,
                    format!("{path}.path: expected a component path"),
                ));
            }
            let template = match entry.get("tag-prefix") {
                None => "{component}/v{version}".to_string(),
                Some(prefix) => {
                    let prefix = prefix
                        .as_str()
                        .filter(|s| !s.is_empty() && !s.contains(['{', '}']))
                        .ok_or_else(|| {
                            invalid(
                                SOURCE,
                                format!(
                                    "{path}.tag-prefix: expected a nonempty literal tag prefix"
                                ),
                            )
                        })?;
                    format!("{prefix}{{version}}")
                }
            };
            component.insert("tag-template".into(), template.into());
            components.insert(name.clone(), component.into());
        }
        if locked && !components.is_empty() {
            let members: Vec<_> = components.keys().collect();
            native.insert(
                "linked-groups".into(),
                serde_json::json!({"release-me": members}),
            );
        }
        native.insert(
            "include-empty-commits".into(),
            (!components.is_empty()).into(),
        );
        native.insert("components".into(), components.into());
    }
    if source
        .get("components")
        .and_then(Value::as_object)
        .is_none_or(Map::is_empty)
    {
        version_files = inherited_files;
    }
    let settings: Settings =
        serde_path_to_error::deserialize(Value::Object(native)).map_err(|e| invalid(SOURCE, e))?;
    let mut config = settings
        .resolve()
        .map_err(|e| e.at(Location::File(SOURCE.into())))?;
    if locked
        && config.components.len() > 1
        && let Some(commit) = revision
    {
        let tags = reachable_tags_at(root, commit)?;
        let mut baselines = Vec::new();
        for (name, settings) in &config.components {
            let format = TagFormat::for_component(Some(name), Some(&settings.tag_template))?;
            let version = tags
                .iter()
                .filter_map(|tag| format.version(tag))
                .max_by(|a, b| a.precedence(b));
            baselines.push((name, version));
        }
        if baselines
            .iter()
            .any(|(_, version)| *version != baselines[0].1)
        {
            let detail = baselines
                .iter()
                .map(|(name, version)| {
                    format!(
                        "{name} = {}",
                        version.as_ref().map_or("untagged", |v| v.as_str())
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            findings.push(Unmapped {
                source: SOURCE.into(),
                component: None,
                message: format!("{SOURCE}: versioning: locked uses the highest family tag but native linked groups require equal member baselines ({detail})"),
                blocks: true,
            });
        }
    }
    config.version_files = version_files;
    config.unmapped = findings;
    Ok(config)
}

fn translate(
    source: &Map<String, Value>,
    component: Option<&str>,
    inherited_sections: bool,
    findings: &mut Vec<Unmapped>,
) -> Map<String, Value> {
    let mut native = Map::new();
    for (key, value) in source {
        let field = match key.as_str() {
            "files" => continue,
            "release-as" => {
                let target = match value.as_str().and_then(|v| v.strip_prefix('v')) {
                    Some(version) => version.into(),
                    None => value.clone(),
                };
                native.insert(key.clone(), target);
                continue;
            }
            "changelog-sections"
            | "changelog-sentence-case"
            | "changelog-authors"
            | "changelog-commit-links"
            | "changelog-issue-references" => key,
            "changelog-date-format" => {
                if let Some(format) = value.as_str()
                    && let Err(why) = crate::changelog::validate_date_format(format)
                {
                    let field = component
                        .map_or_else(|| key.clone(), |name| format!("components.{name}.{key}"));
                    findings.push(Unmapped::new(
                        SOURCE,
                        &field,
                        value,
                        component,
                        Effect::Presentation(why.message),
                    ));
                    continue;
                }
                key
            }
            "hidden-types" if source.contains_key("changelog-sections") || inherited_sections => {
                continue;
            }
            "hidden-types"
                if value
                    .as_array()
                    .is_some_and(|types| types.iter().all(Value::is_string)) =>
            {
                let hidden = value.as_array().expect("checked array");
                let sections = default_sections(hidden);
                native.insert("changelog-sections".into(), sections.into());
                continue;
            }
            "github-release-draft" => "draft",
            "major-tag" => "major-tag",
            "signoff" if component.is_none() => "signoff",
            "initial-version" => "initial-version",
            "bump-minor-pre-major" => "breaking-as-minor-before-one",
            "bump-patch-for-minor-pre-major" => "feature-as-patch-before-one",
            "path" if component.is_some() => "path",
            "components" if component.is_none() => continue,
            "tag-prefix" if component.is_some() => continue,
            "versioning"
                if component.is_none() && (value == "independent" || value == "locked") =>
            {
                continue;
            }
            "versioning-strategy" if value == "default" => continue,
            _ => {
                let field = component
                    .map_or_else(|| key.clone(), |name| format!("components.{name}.{key}"));
                findings.push(Unmapped::new(
                    SOURCE,
                    &field,
                    value,
                    component,
                    effect(key, value),
                ));
                continue;
            }
        };
        native.insert(field.into(), value.clone());
    }
    native
}

fn default_sections(hidden: &[Value]) -> Vec<Value> {
    let sections = [
        ("feat", "Features"),
        ("fix", "Bug Fixes"),
        ("perf", "Performance"),
        ("revert", "Reverts"),
    ];
    sections
        .into_iter()
        .map(|(kind, section)| {
            let hidden = hidden.iter().any(|name| name == kind);
            serde_json::json!({ "type": kind, "section": section, "hidden": hidden })
        })
        .collect()
}

// Only settings known to govern output or release automation are advisory.
// Treat new upstream keys as potential prediction inputs until their effect is known.
fn effect(key: &str, value: &Value) -> Effect {
    match key {
        "changelog-path"
        | "changelog-type"
        | "skip-changelog"
        | "hidden-types"
        | "changelog-host"
        | "release-pull-request"
        | "release-pull-request-layout"
        | "release-pull-request-guide"
        | "release-pull-request-title"
        | "release-pull-request-shared-title"
        | "release-pull-request-draft"
        | "release-pull-request-header"
        | "release-pull-request-footer"
        | "author"
        | "signoff"
        | "major-tag"
        | "include-v-in-release-name"
        | "skip-github-release"
        | "github-release-draft"
        | "github-release-draft-until-assets-attach"
        | "force-tag-creation"
        | "delete-release-branch"
        | "labels"
        | "comment-mention"
        | "token-env"
        | "forge"
        | "base-url" => Effect::Output,
        "versioning" if value == "linked" => Effect::Unsupported(
            "release-me linked mode releases only changed members of a shared version line",
        ),
        _ => Effect::Unknown,
    }
}

fn ecosystem_file(entry: &Value) -> Result<Option<crate::VersionFile>, Diagnostic> {
    use crate::Updater::*;
    let kind = entry.get("updater").and_then(Value::as_str);
    let updater = match kind {
        Some("helm") => Yaml,
        Some("go") => Go,
        Some("gemfile-lock") => GemfileLock,
        Some("python") => Python,
        Some("ruby") => Ruby,
        Some("elixir") => Elixir,
        Some("ocaml") => Ocaml,
        Some("r") => R,
        Some("bazel") => Bazel,
        Some("terraform-module") => TerraformModule,
        Some("krm-blueprint") => KrmBlueprint,
        Some("sfdx") => Sfdx,
        Some("expo") => Expo,
        Some("dart") => Dart,
        _ => return Ok(None),
    };
    let path = entry
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(SOURCE, "files: missing path"))?;
    let key = entry.get("key").and_then(Value::as_str);
    let needs_key = matches!(updater, Go | Expo | GemfileLock);
    if needs_key && key.is_none_or(str::is_empty) {
        return Err(invalid(SOURCE, format!("{path}: missing updater key")));
    }
    if !needs_key && entry.get("key").is_some() {
        return Err(invalid(SOURCE, format!("{path}: unexpected updater key")));
    }
    Ok(Some(crate::version_files::presets::file(
        path.into(),
        updater,
        if updater == Yaml {
            Some("$.version")
        } else {
            key
        },
    )))
}
