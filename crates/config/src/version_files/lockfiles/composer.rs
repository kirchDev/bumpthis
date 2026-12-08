use super::{
    Editor,
    local::{self, Releases},
    npm::{object, property, replace},
};
use crate::version_files::Result;
use serde_json::{Value, value::RawValue};
use std::collections::BTreeMap;

pub(super) fn directories(text: &str) -> Vec<String> {
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return vec![];
    };
    ["packages", "packages-dev"]
        .iter()
        .filter_map(|k| doc[k].as_array())
        .flatten()
        .filter(|p| p["dist"]["type"] == "path")
        .filter_map(|p| p["dist"]["url"].as_str().map(str::to_owned))
        .collect()
}

fn value(token: &RawValue) -> Result<String> {
    serde_json::from_str(token.get()).map_err(|e| e.to_string())
}

pub(super) fn update(
    edit: &mut Editor,
    lock: &str,
    format: &mut String,
    releases: &Releases,
    owner: Option<(&str, &str)>,
) -> Result<()> {
    let doc = object(edit.source)?;
    *format = value(property(&doc, "plugin-api-version")?)?;
    if !matches!(format.split('.').next(), Some("1" | "2")) {
        return Err("Unsupported Composer lockfile.".into());
    }
    if let Some((before, after)) = owner
        && before != after
    {
        let old = super::hashes::composer(before)?;
        let new = super::hashes::composer(after)?;
        if old != new {
            replace(edit, property(&doc, "content-hash")?, &old, &new)?;
        }
    }
    let mut locals = Vec::new();
    let mut changes = BTreeMap::new();
    for key in ["packages", "packages-dev"] {
        let Some(list) = doc.get(key) else {
            if key == "packages" {
                return Err("Missing Composer packages.".into());
            }
            continue;
        };
        let list: Vec<&RawValue> = serde_json::from_str(list.get()).map_err(|e| e.to_string())?;
        for entry in list {
            let pkg = object(entry.get())?;
            let Some(dist) = pkg.get("dist") else {
                continue;
            };
            let dist: Value = serde_json::from_str(dist.get()).map_err(|e| e.to_string())?;
            if dist["type"] != "path" {
                continue;
            }
            let name = value(property(&pkg, "name")?)?;
            let dir = dist["url"].as_str().ok_or("Missing path repository URL.")?;
            if let Some(r) = local::resolve(releases, lock, dir, "composer.json") {
                if name != r.name {
                    return Err(format!("Unexpected Composer package at {dir}."));
                }
                replace(edit, property(&pkg, "version")?, &r.old, &r.new)?;
                changes.insert(name, r);
            }
            locals.push(pkg);
        }
    }
    if let Some((_, after)) = owner
        && !changes.is_empty()
    {
        let manifest: Value = serde_json::from_str(after).map_err(|e| e.to_string())?;
        for (name, release) in &changes {
            for group in ["require", "require-dev"] {
                if let Some(spec) = manifest[group][name].as_str() {
                    let exact = spec
                        .trim()
                        .trim_start_matches('=')
                        .trim_start()
                        .trim_start_matches('v');
                    if crate::version_files::semver(exact) && exact != release.new {
                        let consumer = std::path::Path::new(lock).with_file_name("composer.json");
                        return Err(format!(
                            "{} requires {name} {spec}, incompatible with {}.",
                            consumer
                                .to_string_lossy()
                                .replace(std::path::MAIN_SEPARATOR, "/"),
                            release.new
                        ));
                    }
                }
            }
        }
    }
    for pkg in locals {
        if let Some(raw) = pkg.get("require") {
            for (name, token) in object(raw.get())? {
                if let Some(r) = changes.get(&name) {
                    let spec = value(token)?;
                    if let Some(prefix) = spec.strip_suffix(&r.old)
                        && matches!(prefix, "" | "=" | "~" | "^")
                    {
                        replace(edit, token, &spec, &format!("{prefix}{}", r.new))?;
                    }
                }
            }
        }
    }
    Ok(())
}
