//! No test in this module contacts a real release server.
use serde_json::Value;
use std::process::Command;

#[test]
fn unproven_installation_never_attempts_an_update() {
    let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .env("PATH", "")
        .args(["self-update", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stderr.is_empty());
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"]["code"], "update.ownership", "{doc}");
}

#[test]
fn the_binary_and_binstall_use_the_release_key() {
    let key = include_str!("../../../minisign.pub")
        .lines()
        .nth(1)
        .unwrap();
    let manifest = include_str!("../Cargo.toml");
    assert!(manifest.contains(&format!("pubkey = \"{key}\"")));
    assert!(include_str!("../src/self_update.rs").contains(&format!("\"{key}\"")));
    assert!(manifest.contains("bumpthis-v{ version }/{ name }-{ target }{ archive-suffix }"));
    assert!(manifest.contains("bin-dir = \"{ bin }{ binary-ext }\""));
}

#[cfg(unix)]
#[path = "support/executable.rs"]
mod executable;

#[test]
#[cfg(unix)]
fn explicit_version_query_uses_the_cli_tag_and_keeps_errors_private() {
    let mock = tempfile::tempdir().unwrap();
    executable::write(
        &mock.path().join("curl"),
        r#"#!/bin/sh
set -eu
[ "$1" = -q ]
while [ "$1" != --output ]; do shift; done
target=$2
shift 2
[ "$1" = --write-out ] && [ "$3" = --url ]
case "$4" in
  https://api.github.com/repos/kirchDev/bumpthis/releases/latest) ;;
  *) exit 44;;
esac
printf '{"tag_name":"%s"}' "$TAG" > "$target"
echo transport-private-diagnostic >&2
printf '200:'
"#,
    );
    for (tag, code) in [
        ("bumpthis-v500.0.0", 1),
        ("bumpthis-v0.0.1", 0),
        ("bumpthis-mcp-v500.0.0", 2),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .env("PATH", mock.path())
            .env("TAG", tag)
            .env("CI", "1")
            .env("BUMPTHIS_NO_UPDATE_CHECK", "1")
            .args(["self-update", "--check", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        assert!(out.stderr.is_empty());
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["ok"], code != 2);
        assert!(!doc.to_string().contains("transport-private"));
        if code != 2 {
            assert_eq!(doc["data"]["updateAvailable"], code == 1);
        }
    }
}
