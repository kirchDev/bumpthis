//! Versioned JSON documents shared by the CLI and MCP tools.
use crate::Diagnostic;
use serde_json::{Value, json};

const SCHEMA_VERSION: u32 = 1;

pub fn success_document(command: &str, data: Value) -> Value {
    json!({"schemaVersion": SCHEMA_VERSION, "command": command, "ok": true, "data": data})
}

pub fn failure_document(command: &str, error: &Diagnostic) -> Value {
    json!({"schemaVersion": SCHEMA_VERSION, "command": command, "ok": false, "error": error})
}
