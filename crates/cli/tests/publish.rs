use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn publish(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bumpthis"));
    cmd.current_dir(root).args(["publish", "crates-io"]);
    cmd
}

const MANIFEST: &str = "[package]\nname = 'example'\nversion = '1.2.3'\n";

#[test]
fn dry_run_reads_the_local_crate_without_git_cargo_or_credentials() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Cargo.toml"), MANIFEST).unwrap();
    let out = publish(dir.path())
        .env_clear()
        .env("PATH", dir.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "Dry run: cargo publish --registry crates-io --package example --manifest-path Cargo.toml"
    );
    let out = publish(dir.path()).arg("--json").output().unwrap();
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        doc["data"],
        json!({
            "registry": "crates-io", "package": "example", "manifestPath": "Cargo.toml",
            "features": [], "locked": false, "published": false
        })
    );
    let schema = serde_json::from_str(include_str!("../schema/output-v1.json")).unwrap();
    jsonschema::validator_for(&schema)
        .unwrap()
        .validate(&doc)
        .unwrap();
}

#[test]
fn virtual_workspace_requires_a_member_manifest() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("Cargo.toml"),
        "[workspace]\nmembers = ['app']\n",
    )
    .unwrap();
    let out = publish(dir.path()).arg("--json").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["ok"], false);
}

#[cfg(unix)]
#[path = "support/executable.rs"]
mod executable;

#[cfg(unix)]
#[test]
fn write_passes_options_and_external_credentials_to_cargo_and_reports_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("my crate")).unwrap();
    fs::write(root.join("my crate/Cargo.toml"), MANIFEST).unwrap();
    executable::write(
        &root.join("cargo"),
        r#"#!/bin/sh
set -eu
printf '%s\n' "$@" > args
test "$CARGO_REGISTRY_TOKEN" = external
test -z "${ACTIONS_ID_TOKEN_REQUEST_TOKEN:-}"
echo "cargo stdout"
exit "$RESULT"
"#,
    );
    let run = |result: &str| {
        publish(root)
            .args([
                "--manifest-path",
                "my crate/Cargo.toml",
                "--features",
                "cli,serde",
                "--locked",
                "--write",
                "--json",
            ])
            .env("PATH", root)
            .env("CARGO_REGISTRY_TOKEN", "external")
            .env("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "unused")
            .env("RESULT", result)
            .output()
            .unwrap()
    };
    let out = run("0");
    assert!(out.status.success(), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["data"]["published"], true);
    assert_eq!(doc["data"]["features"], json!(["cli", "serde"]));
    assert_eq!(
        fs::read_to_string(root.join("args")).unwrap(),
        "publish\n--registry\ncrates-io\n--package\nexample\n--manifest-path\nmy crate/Cargo.toml\n--features\ncli,serde\n--locked\n"
    );
    let out = run("101");
    assert_eq!(out.status.code(), Some(2));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["ok"], false);
    assert!(!doc.to_string().contains("external"));
}
