//! Validate [MCP request metadata](https://modelcontextprotocol.io/specification/2026-07-28/basic#meta).

use super::{JUNE_VERSION, SUPPORTED_VERSIONS, valid_id};
use serde_json::Value;

const PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
const LOG_LEVEL: &str = "io.modelcontextprotocol/logLevel";
const REQUEST_FIELDS: &[&str] = &[
    PROTOCOL_VERSION,
    CLIENT_CAPABILITIES,
    CLIENT_INFO,
    LOG_LEVEL,
];
const LOG_LEVELS: &[&str] = &[
    "debug",
    "info",
    "notice",
    "warning",
    "error",
    "critical",
    "alert",
    "emergency",
];

/// Only legacy requests may omit the per-request version. Legacy clients
/// can still send progress tokens and vendor data in the same metadata object.
pub(super) fn request_version<'a>(
    method: &str,
    params: &'a Value,
    legacy_initialized: bool,
) -> Result<Option<&'a str>, &'static str> {
    let meta = match params.get("_meta") {
        Some(Value::Object(fields)) => Some(fields),
        Some(_) => return Err("Expected an object for params._meta"),
        None => None,
    };
    let has_modern_fields =
        meta.is_some_and(|fields| REQUEST_FIELDS.iter().any(|key| fields.contains_key(*key)));
    if !has_modern_fields
        && method != "server/discover"
        && (legacy_initialized || matches!(method, "initialize" | "ping"))
    {
        return Ok(None);
    }

    let meta = meta.ok_or("Expected protocolVersion and clientCapabilities in params._meta")?;
    let version = meta
        .get(PROTOCOL_VERSION)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .ok_or("Expected a non-empty protocolVersion string in params._meta")?;
    let invalid = "Missing or invalid clientCapabilities in params._meta";
    let capabilities = meta.get(CLIENT_CAPABILITIES).ok_or(invalid)?;
    // Both fields are required, but only supported versions have a known metadata schema.
    if !SUPPORTED_VERSIONS.contains(&version) {
        return Ok(Some(version));
    }
    if !valid_capabilities(capabilities) {
        return Err(invalid);
    }
    if meta.keys().any(|key| !valid_meta_key(key)) {
        return Err("Invalid key in params._meta");
    }
    if meta
        .get(CLIENT_INFO)
        .is_some_and(|info| !valid_client_info(info, version))
    {
        return Err("Invalid clientInfo in params._meta");
    }
    if meta
        .get("progressToken")
        .is_some_and(|token| !valid_id(token))
    {
        return Err("Expected a string or integer progressToken");
    }
    if let Some(level) = meta.get(LOG_LEVEL)
        && !level.as_str().is_some_and(|s| LOG_LEVELS.contains(&s))
    {
        return Err("Invalid logLevel in params._meta");
    }
    Ok(Some(version))
}

pub(super) fn valid_client_info(info: &Value, version: &str) -> bool {
    if !info["name"].is_string()
        || !info["version"].is_string()
        || info.get("title").is_some_and(|title| !title.is_string())
    {
        return false;
    }
    // June treats the fields introduced in November as opaque extensions.
    if version == JUNE_VERSION {
        return true;
    }
    info.get("description").is_none_or(Value::is_string)
        && info.get("websiteUrl").is_none_or(Value::is_string)
        && info.get("icons").is_none_or(|icons| {
            icons
                .as_array()
                .is_some_and(|icons| icons.iter().all(valid_icon))
        })
}

fn valid_icon(icon: &Value) -> bool {
    icon["src"].is_string()
        && icon.get("mimeType").is_none_or(Value::is_string)
        && icon
            .get("theme")
            .is_none_or(|theme| matches!(theme.as_str(), Some("dark" | "light")))
        && icon.get("sizes").is_none_or(|sizes| {
            sizes
                .as_array()
                .is_some_and(|sizes| sizes.iter().all(Value::is_string))
        })
}

fn valid_meta_key(key: &str) -> bool {
    let name = match key.split_once('/') {
        None => key,
        Some((prefix, name)) if prefix.split('.').all(valid_label) => name,
        Some(_) => return false,
    };
    let bytes = name.as_bytes();
    bytes.is_empty()
        || (bytes.first().is_some_and(u8::is_ascii_alphanumeric)
            && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
            && bytes
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_')))
}

fn valid_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-')
}

fn valid_capabilities(value: &Value) -> bool {
    let Some(capabilities) = value.as_object() else {
        return false;
    };
    capabilities.iter().all(|(name, settings)| {
        let optional_objects = |keys: &[&str]| {
            settings.is_object()
                && keys
                    .iter()
                    .all(|key| settings.get(key).is_none_or(Value::is_object))
        };
        match name.as_str() {
            "roots" => settings.is_object(),
            "sampling" => optional_objects(&["context", "tools"]),
            "elicitation" => optional_objects(&["form", "url"]),
            "experimental" => settings
                .as_object()
                .is_some_and(|map| map.values().all(Value::is_object)),
            "extensions" => settings.as_object().is_some_and(|map| {
                map.iter().all(|(key, value)| {
                    key.contains('/') && valid_meta_key(key) && value.is_object()
                })
            }),
            _ => true, // ClientCapabilities is an open set.
        }
    })
}
