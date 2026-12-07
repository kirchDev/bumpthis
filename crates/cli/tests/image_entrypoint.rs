#![cfg(unix)]

use std::process::Command;

fn entrypoint() -> Command {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_bumpthis"));
    let mut cmd = Command::new("sh");
    cmd.arg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/image-entrypoint.sh"
    ))
    .env_clear()
    .env(
        "PATH",
        format!("{}:/usr/bin:/bin", binary.parent().unwrap().display()),
    );
    cmd
}

#[test]
fn explicit_cli_arguments_take_precedence_over_provider_settings() {
    let out = entrypoint()
        .env("PLUGIN_COMMAND", "next")
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        concat!("bumpthis ", env!("CARGO_PKG_VERSION"))
    );
}

#[allow(dead_code)]
mod support;

#[test]
fn bitbucket_default_predicts_in_the_clone_and_exports_variables() {
    let repo = support::Repo::new();
    repo.commit("feat: introduce search");
    let variables = repo.0.join("variables");
    let out = entrypoint()
        .env("BITBUCKET_CLONE_DIR", &repo.0)
        .env("BITBUCKET_PIPELINES_VARIABLES_PATH", &variables)
        .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "true")
        .env(
            "BUMPTHIS_VERSION",
            concat!("bumpthis-v", env!("CARGO_PKG_VERSION")),
        )
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["data"]["nextVersion"], "0.1.0");
    assert_eq!(
        std::fs::read_to_string(variables).unwrap(),
        "BUMPTHIS_PENDING=true\nBUMPTHIS_NEXT_VERSION=0.1.0\nBUMPTHIS_BUMP=minor\n"
    );
}

#[test]
fn woodpecker_preserves_quoted_arguments_and_cli_exit_status() {
    let repo = support::Repo::new();
    let out = entrypoint()
        .current_dir(&repo.0)
        .env("PLUGIN_COMMAND", r#"lint "feat: add search""#)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let out = entrypoint()
        .current_dir(&repo.0)
        .env("PLUGIN_COMMAND", "lint invalid")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn different_requested_version_names_the_matching_image() {
    for version in ["v2.3.4+test.1", "bumpthis-v2.3.4+test.1"] {
        let out = entrypoint()
            .env("PLUGIN_VERSION", version)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("ghcr.io/kirchdev/bumpthis:2.3.4_test.1")
        );
    }
}
