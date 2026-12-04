//! The shared wire format for CLI commands that accept `--json`.
use bumpthis_core::Diagnostic;
use serde_json::{Value, json};

const SCHEMA_VERSION: u32 = 1;

pub fn success(command: &str, data: Value) {
    println!(
        "{}",
        json!({
            "schemaVersion": SCHEMA_VERSION, "command": command, "ok": true, "data": data
        })
    );
}

pub fn failure(command: &str, error: &Diagnostic) {
    println!(
        "{}",
        json!({
            "schemaVersion": SCHEMA_VERSION, "command": command, "ok": false, "error": error
        })
    );
}
