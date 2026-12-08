#![cfg(target_os = "linux")]
#[path = "support/commit_rules.rs"]
mod commit_rules;
mod support;

use std::{fs, os::unix::fs::PermissionsExt, process::Command};
use support::Repo;

fn action(repo: &Repo, provider: &str, arch: &str, tag: &str, command: &str) -> Command {
    let mut cmd = Command::new("bash");
    for prefix in ["GITHUB", "FORGEJO", "GITEA"] {
        cmd.env_remove(format!("{prefix}_OUTPUT"));
    }
    cmd.arg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../integrations/github/action.sh"
    ))
    .current_dir(&repo.0)
    .env("TEST_CLI", env!("CARGO_BIN_EXE_bumpthis"))
    .env("RUNNER_OS", "Linux")
    .env("RUNNER_TEMP", &repo.0)
    .env("RUNNER_ARCH", arch)
    .env("BUMPTHIS_COMMAND", command)
    .env("BUMPTHIS_VERSION", tag)
    .env_remove("BUMPTHIS_BINARY_PATH")
    .env("BUMPTHIS_ASSET_BASE_URL", "https://[fd00::1]/assets/")
    .env(format!("{provider}_OUTPUT"), repo.0.join("output"))
    .env(format!("{provider}_PATH"), repo.0.join("paths"))
    .env(
        "PATH",
        std::env::join_paths(
            std::iter::once(repo.0.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap(),
    );
    cmd
}

fn release_assets(repo: &Repo) {
    let run = |program: &str, args: &[&str]| {
        let out = Command::new(program)
            .args(args)
            .current_dir(&repo.0)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    fs::write(
        repo.0.join("bumpthis"),
        "#!/bin/sh\nexec \"$TEST_CLI\" \"$@\"\n",
    )
    .unwrap();
    let curl = repo.0.join("curl");
    fs::write(
        &curl,
        r#"#!/bin/sh
while [ "$1" != -o ]; do shift; done
echo "$3" >> downloads
case "$3" in 'https://[fd00::1]/assets/v1.2.3/'*|'https://[fd00::1]/assets/bumpthis-v1.2.3/'*) cp "${3##*/}" "$2";; *) exit 11;; esac
"#,
    )
    .unwrap();
    fs::set_permissions(curl, fs::Permissions::from_mode(0o755)).unwrap();
    let mut sums = String::new();
    for triple in ["x86_64", "aarch64"] {
        let asset = format!("bumpthis-{triple}-unknown-linux-musl.tar.gz");
        run("tar", &["czf", &asset, "bumpthis"]);
        sums.push_str(&run("sha256sum", &[&asset]));
    }
    fs::write(repo.0.join("SHA256SUMS"), sums).unwrap();
}

#[test]
fn rejects_an_invalid_mirror_before_downloading() {
    let repo = Repo::new();
    release_assets(&repo);
    let out = action(&repo, "GITHUB", "X64", "v1.2.3", "--version")
        .env(
            "BUMPTHIS_ASSET_BASE_URL",
            "https://user@mirror.example/assets",
        )
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!repo.0.join("downloads").exists());
}

#[test]
fn a_new_step_runs_the_installed_cli_from_the_recorded_path() {
    let repo = Repo::new();
    release_assets(&repo);
    let installed = action(&repo, "GITHUB", "X64", "v1.2.3", "--version")
        .output()
        .unwrap();
    assert!(installed.status.success(), "{installed:?}");
    let path = fs::read_to_string(repo.0.join("paths")).unwrap();
    let out = Command::new("bumpthis")
        .arg("--version")
        .env("PATH", path.trim_end())
        .env("TEST_CLI", env!("CARGO_BIN_EXE_bumpthis"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, installed.stdout);
}
#[test]
fn action_installs_the_checked_archive_for_the_runner_and_passes_through_status() {
    let repo = Repo::new();
    repo.commit("fix: search");
    let prediction = repo.run("next", &["--json"]);
    release_assets(&repo);
    let checksum = fs::read_to_string(repo.0.join("SHA256SUMS")).unwrap();
    let invoke = |provider, arch, tag, command| {
        action(&repo, provider, arch, tag, command)
            .output()
            .unwrap()
    };
    for (provider, arch, triple) in [
        ("GITHUB", "X64", "x86_64"),
        ("GITEA", "arm64", "aarch64"),
        ("FORGEJO", "amd64", "x86_64"),
    ] {
        let asset = format!("bumpthis-{triple}-unknown-linux-musl.tar.gz");

        fs::write(repo.0.join("SHA256SUMS"), &checksum).unwrap();
        fs::write(repo.0.join("output"), "").unwrap();
        let out = invoke(provider, arch, "v1.2.3", "next");
        assert_eq!(out.stdout, prediction.stdout);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            fs::read_to_string(repo.0.join("output")).unwrap(),
            "pending=true\nnext-version=0.1.0\nbump=patch\n"
        );
        assert_eq!(
            invoke(provider, arch, "v1.2.3", "lint 'bad title'")
                .status
                .code(),
            Some(1)
        );
        for sums in [
            String::new(),
            checksum.repeat(2),
            format!("{}  {asset}\n", "0".repeat(64)),
        ] {
            fs::write(repo.0.join("SHA256SUMS"), sums).unwrap();
            assert!(
                !invoke(provider, arch, "v1.2.3", "--version")
                    .status
                    .success()
            );
        }
    }
    fs::write(repo.0.join("SHA256SUMS"), &checksum).unwrap();
    let out = invoke("GITHUB", "X64", "bumpthis-v1.2.3", "--version");
    assert!(out.status.success(), "{out:?}");
    let downloads = fs::read_to_string(repo.0.join("downloads")).unwrap();
    assert!(
        downloads
            .lines()
            .last()
            .unwrap()
            .contains("/bumpthis-v1.2.3/")
    );
    for (arch, tag) in [
        ("X64", "bumpthis-forge-v1.2.3"),
        ("X86", "v1.2.3"),
        ("X64", "latest"),
        ("X64", "v1.2.3-rc..1"),
    ] {
        assert!(!invoke("GITHUB", arch, tag, "--version").status.success());
    }
}

#[test]
fn preview_calculates_against_the_pr_base_with_paginated_renames() {
    use serde_json::json;
    let repo = Repo::new();
    commit_rules::configure(&repo);
    let config_file = repo.0.join("bumpthis.toml");
    let config = fs::read_to_string(&config_file).unwrap();
    fs::write(
        &config_file,
        format!("{config}\n[components.api]\n[components.ui]\n"),
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api-v1.2.0"]);
    repo.git(&["tag", "ui-v2.0.0"]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "--detach", "-q", &base]);
    fs::write(&config_file, "").unwrap();
    fs::write(repo.0.join("rules.wasm"), b"untrusted working copy").unwrap();
    mock_preview_api(&repo);
    fs::write(
        repo.0.join("first"),
        json!(vec![json!({"filename":"docs/file"}); 100]).to_string(),
    )
    .unwrap();
    fs::write(
        repo.0.join("second"),
        r#"[{"filename":"ui/new","previous_filename":"api/old"}]"#,
    )
    .unwrap();
    for (count, title, state, detail) in [
        (101, "SEARCH+ add endpoint", "success", "1.3.0"),
        (101, "fix: move endpoint", "success", "1.2.1"),
        (102, "fix: move endpoint", "success", "incomplete"),
        (102, "fix: handwritten", "success", "1.3.0"),
        (102, "bad title", "failure", "1.3.0"),
    ] {
        if title == "fix: handwritten" {
            fs::write(
                repo.0.join("blob"),
                r#"{"encoding":"base64","content":"LS0tCmFwaTogbWlub3IKLS0tClVzZSB0aGUgQVBJLgo="}"#,
            )
            .unwrap();
            fs::write(repo.0.join("second"),json!([{"filename":"ui/new","previous_filename":"api/old"},{"filename":".changeset/api.md","status":"added","sha":"a".repeat(40)}]).to_string()).unwrap();
        }
        let report = preview_report(&repo, title, count);
        assert_eq!(report["state"], state, "{report}");
        assert!(
            report["summary"].as_str().unwrap().contains(detail),
            "{report}"
        );
        if count == 101 && title.starts_with("fix:") {
            assert!(report["summary"].as_str().unwrap().contains("2.0.1"));
        }
    }
}

fn mock_preview_api(repo: &Repo) {
    let curl = repo.0.join("curl");
    fs::write(
        &curl,
        r#"#!/bin/sh
set -eu
cat > /dev/null
for url; do :; done
case "$url" in
  */pulls/43) cat pull ;;
  */git/blobs/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa) cat blob ;;
  */files\?per_page=100\&page=1) cat first ;;
  */files\?per_page=100\&page=2) cat second ;;
  *) exit 1 ;;
esac
printf '\n200:50'
"#,
    )
    .unwrap();
    fs::set_permissions(curl, fs::Permissions::from_mode(0o755)).unwrap();
}

fn preview_report(repo: &Repo, title: &str, count: usize) -> serde_json::Value {
    use serde_json::{Value, json};
    let base = repo.git(&["rev-parse", "HEAD"]);
    let pull = json!({"number":43,"state":"open","title":title,"base":{"sha":base,"ref":"dev"},"head":{"sha":"b".repeat(40)},"changed_files":count});
    fs::write(repo.0.join("pull"), pull.to_string()).unwrap();
    fs::write(
        repo.0.join("event"),
        json!({"pull_request":pull}).to_string(),
    )
    .unwrap();
    fs::write(repo.0.join("output"), "").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .args(["pr-preview", "calculate"])
        .current_dir(&repo.0)
        .env("XDG_CACHE_HOME", repo.0.join("cache"))
        .env("GITHUB_SERVER_URL", "https://acme.ghe.com")
        .env("GITHUB_API_URL", "https://api.acme.ghe.com")
        .env("GITHUB_REPOSITORY", "org/repo")
        .env("GITHUB_TOKEN", "test-token")
        .env("GITHUB_EVENT_PATH", "event")
        .env("GITHUB_STEP_SUMMARY", "summary")
        .env("GITHUB_OUTPUT", "output")
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(repo.0.clone())
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let output = fs::read_to_string(repo.0.join("output")).unwrap();
    let report: Value = serde_json::from_str(output.strip_prefix("report=").unwrap()).unwrap();
    report
}

#[test]
fn preview_names_the_install_command_for_a_missing_base_plugin() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), format!(
        "[plugins.legacy]\nkind='commit-rules'\nurl='https://example.org/rules.wasm'\nsha256='{}'",
        "a".repeat(64)
    )).unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    mock_preview_api(&repo);
    fs::write(repo.0.join("first"), r#"[{"filename":"src/file"}]"#).unwrap();
    let report = preview_report(&repo, "SEARCH+ enable", 1);
    assert_eq!(report["state"], "error", "{report}");
    let summary = report["summary"].as_str().unwrap();
    assert!(
        summary.contains("legacy") && summary.contains("bumpthis plugin install"),
        "{summary}"
    );
}
