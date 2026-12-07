//! Select an image by repository name and edit just its tag.
use super::{Result, structured};
use crate::{Updater, VersionFile};
use serde_json::Value;
use serde_json_path::JsonPath;
use std::ops::Range;

pub(super) fn image_span(source: &str, updater: Updater, image: &str) -> Result<Range<usize>> {
    if image.is_empty() {
        return Err("Expected a nonempty image name.".into());
    }
    let yaml: serde_yaml_ng::Value = serde_yaml_ng::from_str(source).map_err(|e| e.to_string())?;
    let document = serde_json::to_value(yaml).map_err(|e| e.to_string())?;
    let selector = match updater {
        Updater::Kustomize => format!("$.images[?@.name == {}].newTag", Value::from(image)),
        Updater::DockerCompose => "$.services.*.image".into(),
        _ => unreachable!(),
    };
    let path = JsonPath::parse(&selector).map_err(|e| e.to_string())?;
    let mut found = None;
    for selected in path.query_located(&document) {
        let value = selected
            .node()
            .as_str()
            .ok_or("Expected a literal image or tag.")?;
        let tag = if updater == Updater::DockerCompose {
            let reference = value.split('@').next().unwrap();
            let Some((repository, tag)) = reference.rsplit_once(':') else {
                continue;
            };
            if repository != image || tag.contains('/') {
                continue;
            }
            if value.contains('@') {
                return Err(format!("Image '{image}' is pinned by digest."));
            }
            tag
        } else {
            value
        };
        if tag.is_empty()
            || !tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        {
            return Err(format!("Expected a literal tag for image '{image}'."));
        }
        let token = structured::yaml(source, selected.location())?;
        let literal = structured::literal(source, token, value)?;
        if found
            .replace(literal.end - tag.len()..literal.end)
            .is_some()
        {
            return Err(format!("Multiple tag targets for image '{image}'."));
        }
    }
    found.ok_or_else(|| format!("Missing tag for image '{image}'."))
}

pub(super) fn preset(file: &VersionFile, source: &str) -> Result<Range<usize>> {
    if file.key.is_some() {
        return Err("This preset selects a fixed version field and takes no key.".into());
    }
    let (format, key) = match file.updater {
        Updater::HelmAppVersion => (Updater::Yaml, "$.appVersion"),
        Updater::Citation => (Updater::Yaml, "$.version"),
        Updater::Codemeta | Updater::Deno | Updater::Jsr => (Updater::Json, "$.version"),
        Updater::Openapi if file.path.ends_with(".json") => (Updater::Json, "$.info.version"),
        Updater::Openapi => (Updater::Yaml, "$.info.version"),
        _ => unreachable!(),
    };
    structured::span(source, format, key)
}
