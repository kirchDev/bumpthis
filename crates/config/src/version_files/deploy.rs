//! Select an image by repository name and edit just its tag.
use super::{Result, structured};
use crate::{Updater, VersionFile};
use serde_json::Value;
use serde_json_path::JsonPath;
use std::ops::Range;

fn valid_tag(tag: &str) -> bool {
    tag.len() <= 128
        && tag
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn image_document(source: &str) -> Result<Value> {
    let yaml: serde_yaml_ng::Value = serde_yaml_ng::from_str(source).map_err(|e| e.to_string())?;
    serde_json::to_value(yaml).map_err(|e| e.to_string())
}

pub(super) fn image_span(
    source: &str,
    updater: Updater,
    image: &str,
    version: &str,
) -> Result<Range<usize>> {
    if image.is_empty() {
        return Err("Expected a nonempty image name.".into());
    }
    if !valid_tag(version) {
        return Err(format!("'{version}' is not a valid image tag."));
    }
    let mut document = image_document(source)?;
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
        let pointer = selected.location().to_json_pointer();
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
            let entry = pointer.strip_suffix("/newTag").unwrap();
            if document
                .pointer(entry)
                .and_then(|v| v.get("digest"))
                .is_some()
            {
                return Err(format!("Image '{image}' is pinned by digest."));
            }
            value
        };
        if !valid_tag(tag) {
            return Err(format!("Expected a literal tag for image '{image}'."));
        }
        let token = structured::yaml(source, selected.location())?;
        let literal = structured::literal(source, token, value)?;
        let range = literal.end - tag.len()..literal.end;
        let new_value = format!("{}{version}", &value[..value.len() - tag.len()]);
        if found.replace((range, pointer, new_value)).is_some() {
            return Err(format!("Multiple tag targets for image '{image}'."));
        }
    }
    let (range, pointer, new_value) =
        found.ok_or_else(|| format!("Missing tag for image '{image}'."))?;
    // Aliases can give one source span several effective values in the document.
    if source.contains('*') {
        let mut edited = source.to_owned();
        edited.replace_range(range.clone(), version);
        *document.pointer_mut(&pointer).unwrap() = Value::String(new_value);
        if image_document(&edited)? != document {
            return Err(format!(
                "Cannot update image '{image}' through a shared YAML anchor."
            ));
        }
    }
    Ok(range)
}

pub(super) fn preset(
    file: &VersionFile,
    source: &str,
    version: &str,
) -> Result<(Range<usize>, String)> {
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
    if matches!(file.updater, Updater::HelmAppVersion | Updater::Openapi) {
        structured::replace_string(source, format, key, version)
    } else {
        Ok((structured::span(source, format, key)?, version.into()))
    }
}
