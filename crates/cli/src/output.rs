//! The shared wire format for CLI commands that accept `--json`.
use bumpthis_core::Diagnostic;
pub use bumpthis_core::output::{failure_document, success_document};
use serde_json::Value;

pub fn success(command: &str, data: Value) {
    println!("{}", success_document(command, data));
}

pub fn failure(command: &str, error: &Diagnostic) {
    println!("{}", failure_document(command, error));
}
