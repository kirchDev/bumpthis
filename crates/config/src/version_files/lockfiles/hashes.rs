//! Reproduce manifest freshness hashes offline. Check the original hash before
//! writing a new one so a different package-manager encoding fails closed.
use super::npm::object;
use crate::version_files::Result;
use md5::{Digest, Md5};
use serde_json::Value;
use sha2::Sha256;
use std::collections::BTreeMap;

fn ascii_json_string(value: &str, php: bool) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for c in serde_json::to_string(value).unwrap().chars() {
        if c == '/' && php {
            out.push_str("\\/");
        } else if !c.is_ascii() || (!php && c == '\u{7f}') {
            for n in c.encode_utf16(&mut [0; 2]) {
                write!(out, "\\u{n:04x}").unwrap();
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn compact_php(source: &str) -> Result<String> {
    // Preserve insertion order inside Composer's require and repositories maps.
    let mut out = String::new();
    let mut tail = source;
    while !tail.is_empty() {
        if tail.starts_with('"') {
            let mut parser = serde_json::Deserializer::from_str(tail).into_iter::<String>();
            let value = parser.next().unwrap().map_err(|e| e.to_string())?;
            out.push_str(&ascii_json_string(&value, true));
            tail = &tail[parser.byte_offset()..];
        } else if let Some(rest) = tail
            .strip_prefix('{')
            .and_then(|s| s.trim_start().strip_prefix('}'))
        {
            // Composer decodes JSON objects as associative PHP arrays.
            out.push_str("[]");
            tail = rest;
        } else {
            let c = tail.chars().next().unwrap();
            if !c.is_whitespace() {
                out.push(c);
            }
            tail = &tail[c.len_utf8()..];
        }
    }
    Ok(out)
}

pub(super) fn composer(source: &str) -> Result<String> {
    let doc = object(source)?;
    let mut relevant = BTreeMap::new();
    for key in [
        "name",
        "version",
        "require",
        "require-dev",
        "conflict",
        "replace",
        "provide",
        "minimum-stability",
        "prefer-stable",
        "repositories",
        "extra",
    ] {
        if let Some(raw) = doc.get(key) {
            relevant.insert(key, compact_php(raw.get())?);
        }
    }
    if let Some(raw) = doc.get("config") {
        let config = object(raw.get())?;
        let mut keys = Vec::new();
        for key in ["platform", "policy"] {
            if let Some(value) = config.get(key) {
                keys.push(format!(
                    "{}:{}",
                    ascii_json_string(key, true),
                    compact_php(value.get())?
                ));
            }
        }
        if !keys.is_empty() {
            relevant.insert("config", format!("{{{}}}", keys.join(",")));
        }
    }
    let entries: Vec<_> = relevant
        .into_iter()
        .map(|(key, value)| format!("{}:{value}", ascii_json_string(key, true)))
        .collect();
    Ok(hex(&Md5::digest(format!("{{{}}}", entries.join(",")))))
}

fn python_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by_key(|(key, _)| *key);
            format!(
                "{{{}}}",
                entries
                    .into_iter()
                    .map(|(k, v)| format!("{}: {}", ascii_json_string(k, false), python_json(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        Value::Array(list) => format!(
            "[{}]",
            list.iter().map(python_json).collect::<Vec<_>>().join(", ")
        ),
        Value::String(s) => ascii_json_string(s, false),
        other => other.to_string(),
    }
}

pub(super) fn poetry(source: &str) -> Result<String> {
    let doc: toml::Value = toml::from_str(source).map_err(|e| e.to_string())?;
    let doc = serde_json::to_value(doc).map_err(|e| e.to_string())?;
    let mut relevant = serde_json::Map::new();
    let mut project = serde_json::Map::new();
    for k in ["requires-python", "dependencies", "optional-dependencies"] {
        if let Some(v) = doc["project"].get(k) {
            project.insert(k.into(), v.clone());
        }
    }
    if !project.is_empty() {
        relevant.insert("project".into(), project.into());
    }
    if let Some(groups) = doc["dependency-groups"]
        .as_object()
        .filter(|g| !g.is_empty())
    {
        relevant.insert("dependency-groups".into(), groups.clone().into());
    }
    let mut poetry = serde_json::Map::new();
    for k in [
        "dependencies",
        "source",
        "extras",
        "dev-dependencies",
        "group",
    ] {
        if let Some(v) = doc["tool"]["poetry"].get(k) {
            poetry.insert(k.into(), v.clone());
        } else if relevant.is_empty() && k != "group" {
            poetry.insert(k.into(), Value::Null);
        }
    }
    if relevant.is_empty() {
        relevant = poetry;
    } else {
        relevant.insert("tool".into(), serde_json::json!({"poetry":poetry}));
    }
    Ok(hex(&Sha256::digest(python_json(&relevant.into()))))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(out, "{b:02x}").unwrap();
    }
    out
}
