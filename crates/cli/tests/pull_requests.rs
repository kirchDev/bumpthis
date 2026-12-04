mod support;

use serde_json::Value;
use support::Repo;

fn data(repo: &Repo, command: &str) -> Value {
    let output = repo.run(command, &["--json"]);
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"].clone()
}

#[test]
fn merge_notes_use_the_pr_title_and_only_surviving_member_bumps() {
    for (cancel_feature, next, section) in
        [(false, "1.1.0", "Features"), (true, "1.0.1", "Bug fixes")]
    {
        let repo = Repo::init(&["-b", "main"]);
        repo.commit("chore: base");
        repo.git(&["tag", "v1.0.0"]);
        repo.git(&["switch", "-qc", "topic"]);
        repo.commit("feat: index results");
        let feature = repo.git(&["rev-parse", "HEAD"]);
        repo.commit("fix: skip stale results");
        if cancel_feature {
            repo.commit(&format!("revert: {feature}"));
        }
        repo.git(&["switch", "-q", "main"]);
        repo.commit("fix: standalone");
        repo.git(&[
            "merge",
            "--no-ff",
            "-qm",
            "Merge pull request #17 from example/topic\n\nfeat!: Search overhaul",
            "topic",
        ]);
        let report = data(&repo, "explain");
        let merges = report["commits"].as_array().unwrap();
        let merge = merges.last().unwrap();
        assert_eq!(merge["strategy"], "merge");
        assert_eq!(merge["evidence"], "merge subject");
        let side = merges.iter().find(|c| c["id"] == feature).unwrap();
        assert_eq!(side["pullRequest"], 17);
        assert_eq!(side["evidence"], "merge ancestry");
        let notes = data(&repo, "changelog");
        assert_eq!(notes["nextVersion"], next);
        let entries = notes["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        let group = entries.iter().find(|e| e["pullRequest"] == 17).unwrap();
        assert_eq!(group["subject"], "feat!: Search overhaul");
        assert_eq!(group["section"], section);
        assert!(entries.iter().any(|e| e["subject"] == "standalone"));
    }
}

#[test]
fn explains_history_evidence_and_keeps_unattributed_commits_separate() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    repo.git(&["branch", "-M", "main"]);
    repo.git(&["switch", "-qc", "index"]);
    repo.commit("feat: install index\n\nPull-Request: #42");
    repo.commit("fix: refresh index\n\nPull-Request: #42");
    repo.git(&["switch", "-qc", "whitespace", "main"]);
    repo.commit("fix: original");
    repo.git(&["switch", "-q", "main"]);
    repo.git(&["merge", "--squash", "whitespace"]);
    repo.commit("fix: trim whitespace (#41)");
    repo.git(&["rebase", "--keep-empty", "main", "index"]);
    repo.git(&["switch", "-q", "main"]);
    repo.git(&["merge", "--ff-only", "index"]);
    for message in [
        "fix: separate change\n\nPull-Request: #43",
        "fix: mentions #42",
        "fix: mentions #42",
    ] {
        repo.commit(message);
    }
    let report = data(&repo, "explain");
    let commits = report["commits"].as_array().unwrap();
    assert_eq!(commits.len(), 6);
    for (commit, (number, strategy, evidence)) in commits.iter().zip([
        (Some(41), "squash", "subject suffix"),
        (Some(42), "rebase", "PR trailer"),
        (Some(42), "rebase", "PR trailer"),
        (Some(43), "unknown", "PR trailer"),
        (None, "unknown", "none"),
        (None, "unknown", "none"),
    ]) {
        assert_eq!(commit["pullRequest"], serde_json::json!(number));
        assert_eq!(commit["strategy"], strategy);
        assert_eq!(commit["evidence"], evidence);
    }
    let notes = data(&repo, "changelog");
    let entries = notes["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 5);
    assert_eq!(entries[0]["subject"], "install index");
    let text = String::from_utf8(repo.run("explain", &[]).stdout).unwrap();
    assert!(text.contains("PR #42: rebase"));
    assert!(text.contains("PR #43: unknown"));
}

#[cfg(unix)]
#[test]
fn github_refines_notes_without_changing_the_forecast() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v2.0.0"]);
    repo.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/demo/widgets.git",
    ]);
    repo.git(&["branch", "-M", "main"]);
    repo.git(&["switch", "-qc", "search"]);
    repo.commit("feat: find matches");
    repo.commit("fix: skip stale matches");
    let bin = repo.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let curl = bin.join("curl");
    fs::write(
        &curl,
        r#"#!/bin/sh
cat >/dev/null
for url do :; done
case "$url" in
  https://api.github.com/repos/demo/widgets/commits/*/pulls\?*) ;;
  *) exit 1;;
esac
if [ -n "$ONLY_COMMIT" ]; then
    case "$url" in */commits/"$ONLY_COMMIT"/pulls*) ;; *) printf '[]\n200'; exit;; esac
fi
printf '%s\n200' "$FIXTURE"
"#,
    )
    .unwrap();
    fs::set_permissions(curl, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let pull = serde_json::json!({"number":91, "title":"fix!: PR title", "merged_at":"2026-01-01", "base":{"repo":{"full_name":"demo/widgets"}}});
    for (response, count) in [
        (serde_json::json!([pull]), 1),
        (
            serde_json::json!([pull, {"number":92, "merged_at":"2026-01-01", "title":"Other", "base":{"repo":{"full_name":"demo/widgets"}}}]),
            2,
        ),
        (serde_json::json!([]), 2),
    ] {
        for command in ["changelog", "explain"] {
            let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
                .current_dir(&repo.0)
                .env("PATH", &path)
                .env("GITHUB_TOKEN", "mock-token")
                .env_remove("GH_TOKEN")
                .env_remove("ONLY_COMMIT")
                .env("FIXTURE", response.to_string())
                .args([command, "--github", "--json"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            let online = &doc["data"];
            assert_eq!(online["nextVersion"], data(&repo, command)["nextVersion"]);
            if command == "changelog" {
                assert_eq!(online["entries"].as_array().unwrap().len(), count);
                if count == 1 {
                    assert_eq!(online["entries"][0]["subject"], "fix!: PR title");
                    assert_eq!(online["entries"][0]["section"], "Features");
                }
            } else if count == 1 {
                assert_eq!(online["commits"][0]["strategy"], "rebase");
                assert_eq!(online["commits"][0]["evidence"], "GitHub association");
            }
        }
    }
    // GitHub may know only the integration commit. Its second-parent ancestry
    // still belongs to the same PR, including commits without subject markers.
    repo.git(&["switch", "-q", "main"]);
    repo.commit("fix: unrelated mainline");
    repo.git(&["merge", "--no-ff", "-qm", "Integrate search", "search"]);
    let merge = repo.git(&["rev-parse", "HEAD"]);
    let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .current_dir(&repo.0)
        .env("PATH", &path)
        .env("GITHUB_TOKEN", "mock-token")
        .env_remove("GH_TOKEN")
        .env("ONLY_COMMIT", &merge)
        .env("FIXTURE", serde_json::json!([pull]).to_string())
        .args(["changelog", "--github", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    let entries = doc["data"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["subject"], "fix!: PR title");
}
