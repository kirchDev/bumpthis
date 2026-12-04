//! The shared wire format for CLI commands that accept `--json`.
use bumpthis_core::Diagnostic;
use serde_json::{Value, json};

const SCHEMA_VERSION: u32 = 1;

pub fn success_document(command: &str, data: Value) -> Value {
    json!({"schemaVersion": SCHEMA_VERSION, "command": command, "ok": true, "data": data})
}

pub fn failure_document(command: &str, error: &Diagnostic) -> Value {
    json!({"schemaVersion": SCHEMA_VERSION, "command": command, "ok": false, "error": error})
}

pub fn success(command: &str, data: Value) {
    println!("{}", success_document(command, data));
}

pub fn failure(command: &str, error: &Diagnostic) {
    println!("{}", failure_document(command, error));
}
