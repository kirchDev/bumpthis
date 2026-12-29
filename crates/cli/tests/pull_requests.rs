mod support;

use serde_json::Value;
use support::Repo;

fn data(repo: &Repo, command: &str) -> Value {
    let output = repo.run(command, &["--json"]);
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"].clone()
}

#[test]
fn configured_promotion_keeps_each_direct_commit_in_the_changelog() {
    let repo = Repo::init(&["-b", "main"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "changelog-pull-request-references = true\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    repo.git(&["tag", "api-v1.0.0"]);
    repo.git(&["tag", "web-v1.0.0"]);
    repo.git(&["switch", "-qc", "dev"]);
    std::fs::create_dir(repo.0.join("api")).unwrap();
    std::fs::write(repo.0.join("api/index"), "feature").unwrap();
    repo.git(&["add", "api"]);
    repo.commit("feat(api): index results");
    let feature = repo.git(&["rev-parse", "HEAD"]);
    std::fs::create_dir(repo.0.join("web")).unwrap();
    std::fs::write(repo.0.join("web/index"), "fix").unwrap();
    std::fs::write(repo.0.join("api/index"), "fix").unwrap();
    repo.git(&["add", "api", "web"]);
    repo.commit("fix(api): skip stale results");
    let fix = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["switch", "-q", "main"]);
    repo.git(&[
        "merge",
        "--no-ff",
        "-qm",
        "Merge pull request #17 from example/dev\n\nfeat: Promote dev",
        "dev",
    ]);

    let grouped = data(&repo, "changelog");
    assert_eq!(grouped["entries"].as_array().unwrap().len(), 1);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "changelog-pull-request-references = true\nintegration-branches = ['dev']\n",
    )
    .unwrap();
    let notes = data(&repo, "changelog");
    assert_eq!(notes["nextVersion"], grouped["nextVersion"]);
    let entries = notes["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2, "{entries:?}");
    for (entry, (id, subject)) in entries
        .iter()
        .zip([(&feature, "index results"), (&fix, "skip stale results")])
    {
        assert_eq!(entry["id"], id.as_str());
        assert_eq!(entry["subject"], subject);
        assert_eq!(entry["scope"], "api");
        assert_eq!(entry["pullRequest"], 17);
    }
    assert_eq!(
        notes["markdown"].as_str().unwrap().matches("(#17)").count(),
        2
    );
    let attribution = data(&repo, "explain");
    assert!(
        attribution["commits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|commit| commit["pullRequest"] == 17)
    );
    repo.git(&[
        "commit",
        "--amend",
        "-qm",
        "chore: merge dev into main (#17)",
    ]);
    assert_eq!(data(&repo, "changelog")["entries"], notes["entries"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "integration-branches = ['dev']\n[components.api]\npath = 'api'\n[components.web]\npath = 'web'\n",
    )
    .unwrap();
    for (name, expected) in [("api", vec![&feature, &fix]), ("web", vec![&fix])] {
        let out = repo.run("changelog", &["--json", "--component", name]);
        assert!(out.status.success(), "{out:?}");
        let doc = serde_json::from_slice::<Value>(&out.stdout).unwrap();
        let ids: Vec<_> = doc["data"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, expected);
    }
}

#[cfg(unix)]
#[test]
fn github_refines_promotion_notes_without_absorbing_nested_pull_requests() {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let repo = Repo::init(&["-b", "main"]);
    fs::write(
        repo.0.join("bumpthis.toml"),
        "integration-branches = ['release/dev']\nchangelog-authors = true\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    repo.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/demo/widgets.git",
    ]);
    repo.git(&["switch", "-qc", "release/dev"]);
    repo.commit("feat(api): index results");
    let indexed = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["switch", "-qc", "topic"]);
    repo.commit("feat: show matching files");
    repo.commit("fix: skip stale files");
    repo.git(&["switch", "-q", "release/dev"]);
    repo.git(&[
        "merge",
        "--no-ff",
        "-qm",
        "Merge pull request #15 from demo/topic\n\nfeat: Matching files",
        "topic",
    ]);
    repo.commit("fix: preserve whitespace (#16)");
    repo.commit("fix: refresh index");
    let rebase_first = repo.git(&["rev-parse", "HEAD"]);
    repo.commit("fix: rebuild index");
    let rebase_last = repo.git(&["rev-parse", "HEAD"]);
    repo.commit("fix(api): skip stale results");
    repo.commit("feat: cancelled experiment");
    let cancelled = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&format!("revert: {cancelled}"));
    repo.git(&["switch", "-q", "main"]);
    repo.git(&[
        "merge",
        "--no-ff",
        "-qm",
        "feat: Promote changes",
        "release/dev",
    ]);
    let promotion = repo.git(&["rev-parse", "HEAD"]);

    let offline = data(&repo, "changelog");
    assert!(
        offline["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["pullRequest"] != 17)
    );
    let bin = repo.0.join("bin");
    fs::create_dir(&bin).unwrap();
    let curl = bin.join("curl");
    fs::write(&curl, r#"#!/bin/sh
cat >/dev/null
for url do :; done
test "$FAIL_LOOKUP" != 1 || exit 1
case "$url" in
  */graphql)
    case "$*" in *X-GitHub-Api-Version*|*application/vnd.github*) exit 1;; esac
    echo lookup >>merge-lookups
    printf '{"data":{"repository":{"pullRequest":{"number":17,"merged":true,"mergeCommit":{"oid":"%s"}}}}}\n200' "$MERGE";;
  */commits/"$REBASE_FIRST"/pulls*|*/commits/"$REBASE_LAST"/pulls*) printf '[%s,%s]\n200' "$PROMOTION" "$REBASE";;
  */commits/*/pulls*) printf '[%s]\n200' "$PROMOTION";;
  */commits/"$INDEXED") printf '{"author":{"login":"index-author"}}\n200';;
  */commits/*) printf '{"author":null}\n200';;
  *) exit 1;;
esac
"#).unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let pull = |number, title: &str, head: &str| {
        serde_json::json!({
            "number": number, "title": title, "merged_at": "2026-01-01",
            "user": { "login": if number == 17 { "maintainer" } else { "pr-author" } },
            "head": {"ref": head},
            "base": {"repo": {"full_name": "demo/widgets"}}
        })
    };
    let online = |fail: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .env("PATH", &path)
            .env("GITHUB_TOKEN", "mock-token")
            .env_remove("GH_TOKEN")
            .env("MERGE", &promotion)
            .env(
                "PROMOTION",
                pull(17, "feat: Promotion title", "release/dev").to_string(),
            )
            .env(
                "REBASE",
                pull(18, "fix: Rebased index fixes", "index").to_string(),
            )
            .env("INDEXED", &indexed)
            .env("REBASE_FIRST", &rebase_first)
            .env("REBASE_LAST", &rebase_last)
            .env("FAIL_LOOKUP", if fail { "1" } else { "0" })
            .args(["changelog", "--github", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"].clone()
    };
    assert_eq!(online(true), offline);
    let enriched = online(false);
    assert_eq!(
        fs::read_to_string(repo.0.join("merge-lookups")).unwrap(),
        "lookup\n"
    );
    assert_eq!(enriched["nextVersion"], offline["nextVersion"]);
    let entries = enriched["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 5, "{entries:?}");
    for (number, subject) in [
        (15, "Matching files"),
        (16, "preserve whitespace"),
        (17, "index results"),
        (17, "skip stale results"),
        (18, "Rebased index fixes"),
    ] {
        assert!(
            entries
                .iter()
                .any(|e| e["pullRequest"] == number && e["subject"] == subject),
            "{entries:?}"
        );
    }
    let author = |subject| {
        &entries
            .iter()
            .find(|entry| entry["subject"] == subject)
            .unwrap()["author"]
    };
    assert_eq!(author("index results"), "@index-author");
    assert_eq!(author("skip stale results"), "Tester");
    assert_eq!(author("Rebased index fixes"), "@pr-author");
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
        assert_eq!(group["subject"], "Search overhaul");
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
    use std::{fs, process::Command};

    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "changelog-authors = true\nchangelog-issue-references = true\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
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
    support::executable::write(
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
    );
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let pull = serde_json::json!({"number":91, "title":"fix!: PR title", "user":{"login":"tester"}, "body":"Resolves #12; see #31", "merged_at":"2026-01-01", "base":{"repo":{"full_name":"demo/widgets"}}});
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
                    assert_eq!(online["entries"][0]["subject"], "PR title");
                    assert_eq!(online["entries"][0]["section"], "Features");
                    assert_eq!(online["entries"][0]["author"], "@tester");
                    assert_eq!(
                        online["entries"][0]["issues"],
                        serde_json::json!([{"number":12,"url":"https://github.com/demo/widgets/issues/12"}])
                    );
                }
            } else if count == 1 {
                assert_eq!(online["commits"][0]["strategy"], "rebase");
                assert_eq!(online["commits"][0]["evidence"], "GitHub association");
            }
        }
    }
    let mut missing = pull.clone();
    missing["body"] = "BEGIN_RELEASE_NOTES\nMissing release note.\nEND_RELEASE_NOTES".into();
    let doctor = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .current_dir(&repo.0)
        .env("PATH", &path)
        .env("GITHUB_TOKEN", "mock-token")
        .env("FIXTURE", serde_json::json!([missing]).to_string())
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let missing: Vec<_> = report["data"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "doctor.missing_override_block")
        .collect();
    assert_eq!(missing.len(), 1);
    assert!(missing[0]["message"].as_str().unwrap().contains("#91"));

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
    assert_eq!(entries[0]["subject"], "PR title");
}

#[test]
fn commit_overrides_replace_the_whole_merged_pr_and_revert_with_it() {
    let repo = Repo::init(&["-b", "main"]);
    repo.commit("chore: baseline");
    repo.git(&["tag", "v1.3.0"]);
    repo.git(&["switch", "-qc", "topic"]);
    std::fs::write(repo.0.join("api"), "new").unwrap();
    repo.git(&["add", "api"]);
    repo.commit("feat!: original breaking change");
    repo.git(&["switch", "-q", "main"]);
    repo.git(&["merge", "--no-ff", "-qm", "Merge pull request #7 from demo/topic\n\nOriginal title\n\nBEGIN_COMMIT_OVERRIDE\nfix: first change\nfix: second change\nEND_COMMIT_OVERRIDE\n\nBEGIN_RELEASE_NOTES\nExtra details.\nEND_RELEASE_NOTES", "topic"]);
    let id = repo.git(&["rev-parse", "HEAD"]);
    let changelog = data(&repo, "changelog");
    assert_eq!(changelog["nextVersion"], "1.3.1");
    assert_eq!(changelog["entries"].as_array().unwrap().len(), 2);
    for text in ["first change", "second change", "Extra details."] {
        assert!(changelog["markdown"].as_str().unwrap().contains(text));
    }
    assert!(
        changelog["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["pullRequest"] == 7)
    );
    let explain = data(&repo, "explain");
    assert!(explain["overrides"].to_string().contains(&id));
    repo.git(&["revert", "--no-edit", "-m", "1", &id]);
    assert_eq!(data(&repo, "next")["pending"], false);
    assert!(
        !data(&repo, "changelog")["markdown"]
            .as_str()
            .unwrap()
            .contains("Extra details")
    );
}

#[test]
fn release_as_selects_the_highest_surviving_footer_and_rejects_old_versions() {
    let repo = Repo::new();
    repo.commit("chore: baseline");
    repo.git(&["tag", "v1.0.0"]);
    std::fs::write(repo.0.join("file"), "build: initial override").unwrap();
    repo.git(&["add", "file"]);
    repo.commit("build: initial override\n\nRelease-As: 3.0.0");
    let winner = repo.git(&["rev-parse", "HEAD"]);
    std::fs::write(repo.0.join("file"), "version request").unwrap();
    repo.git(&["add", "file"]);
    repo.commit("version request\n\nRelease-As: 2.3.4");
    let report = data(&repo, "next");
    assert_eq!(report["nextVersion"], "3.0.0");
    assert_eq!(report["bump"], "major");
    assert_eq!(data(&repo, "explain")["decidingCommit"], winner);
    assert!(
        String::from_utf8(repo.run("next", &[]).stdout)
            .unwrap()
            .starts_with("3.0.0 (major)")
    );
    assert!(report["overrides"].to_string().contains(&winner));
    let doctor = repo.run("doctor", &["--json"]);
    assert!(!doctor.status.success());
    assert!(String::from_utf8_lossy(&doctor.stdout).contains("doctor.conflicting_release_as"));
    repo.commit(&format!("revert: {winner}"));
    assert_eq!(data(&repo, "next")["nextVersion"], "2.3.4");
    std::fs::write(repo.0.join("file"), "chore: bad target").unwrap();
    repo.git(&["add", "file"]);
    repo.commit("chore: bad target\n\nRelease-As: 1.0.0");
    let invalid = repo.run("next", &["--json"]);
    assert!(!invalid.status.success());
    let json: Value = serde_json::from_slice(&invalid.stdout).unwrap();
    assert_eq!(json["error"]["code"], "release.invalid_override");
    assert!(
        json["error"]["suggestion"]
            .as_str()
            .unwrap()
            .contains("higher")
    );
}

#[test]
fn an_empty_targeted_commit_and_its_revert_reach_only_the_selected_component() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\npath='api'\n[components.web]\npath='web'\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.commit("chore: version request\n\nRelease-As: 4.0.0\nRelease-Component: api");
    let id = repo.git(&["rev-parse", "HEAD"]);
    let next = |component: &str| {
        let out = repo.run("next", &["--json", "--component", component]);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"]["nextVersion"].clone()
    };
    assert_eq!(next("api"), "4.0.0");
    assert_eq!(next("web"), Value::Null);
    repo.commit(&format!("revert: {id}"));
    assert_eq!(next("api"), Value::Null);
}

#[test]
fn release_please_release_as_survives_init() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("release-please-config.json"),
        r#"{"packages":{".":{"release-as":"2.2.2"}}}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    assert_eq!(data(&repo, "next")["nextVersion"], "2.2.2");
    let init = repo.run("init", &[]);
    assert!(init.status.success(), "{init:?}");
    assert!(
        std::fs::read_to_string(repo.0.join("bumpthis.toml"))
            .unwrap()
            .contains("release-as")
    );
    assert_eq!(data(&repo, "next")["nextVersion"], "2.2.2");
}

fn impact(repo: &Repo, message: &str, paths: &[&str]) -> Value {
    let mut impact = std::process::Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .current_dir(&repo.0)
        .args(["impact", "--json"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(
        &mut impact.stdin.take().unwrap(),
        serde_json::to_string(&serde_json::json!({"message":message,"paths":paths}))
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    let output = impact.wait_with_output().unwrap();
    assert!(output.status.success());
    let preview: Value = serde_json::from_slice(&output.stdout).unwrap();
    preview["data"]["components"].clone()
}

#[test]
fn targeted_merge_override_tracks_version_separately_from_path_ownership() {
    let repo = Repo::init(&["-b", "main"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\npath='api'\n[components.web]\npath='web'\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["api-v1.0.0", "web-v1.0.0"] {
        repo.git(&["tag", tag]);
    }
    repo.git(&["switch", "-qc", "topic"]);
    std::fs::create_dir(repo.0.join("web")).unwrap();
    std::fs::write(repo.0.join("web/change"), "menu").unwrap();
    repo.git(&["add", "."]);
    let message = "fix: repair menu\n\nRelease-As: 3.0.0\nRelease-Component: api";
    let planned = impact(&repo, message, &["web/change"]);
    repo.commit(message);
    repo.git(&["switch", "-q", "main"]);
    repo.git(&[
        "merge",
        "--no-ff",
        "-qm",
        "Merge pull request #7 from demo/topic",
        "topic",
    ]);
    let component = |command: &str, name: &str| {
        let out = repo.run(command, &["--json", "--component", name]);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"].clone()
    };
    assert_eq!(
        planned,
        serde_json::json!([
            {"name":"api","beforeNextVersion":null,"afterNextVersion":"3.0.0","bump":"none"},
            {"name":"web","beforeNextVersion":null,"afterNextVersion":"3.0.0","bump":"patch"}
        ])
    );
    for row in planned.as_array().unwrap() {
        assert_eq!(
            row["afterNextVersion"],
            component("next", row["name"].as_str().unwrap())["nextVersion"]
        );
    }
    assert_eq!(component("next", "api")["nextVersion"], "3.0.0");
    assert_eq!(component("next", "web")["nextVersion"], "3.0.0");
    assert!(
        component("changelog", "api")["entries"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        component("changelog", "web")["entries"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let preview = impact(&repo, "fix: api adjustment", &["api/foo"]);
    assert_eq!(
        preview,
        serde_json::json!([{"name":"api","beforeNextVersion":"3.0.0","afterNextVersion":"3.0.0","bump":"patch"}])
    );
    let merge = repo.git(&["rev-parse", "HEAD"]);
    let parent = repo.git(&["rev-parse", "HEAD^1"]);
    let preview = impact(
        &repo,
        &format!(
            "revert: {merge}\n\nThis reverts commit {merge}, reversing\nchanges made to {parent}."
        ),
        &["web/change"],
    );
    repo.git(&["revert", "--no-edit", "-m", "1", "HEAD"]);
    assert_eq!(preview.as_array().unwrap().len(), 2, "{preview}");
    for row in preview.as_array().unwrap() {
        assert_eq!(row["beforeNextVersion"], "3.0.0");
        assert_eq!(
            row["afterNextVersion"],
            component("next", row["name"].as_str().unwrap())["nextVersion"]
        );
    }
    assert_eq!(component("next", "api")["pending"], false);
    assert_eq!(component("next", "web")["pending"], false);
    repo.git(&["revert", "--no-edit", "HEAD"]);
    assert_eq!(component("next", "api")["nextVersion"], "3.0.0");
}

#[test]
fn impact_preserves_release_me_fileless_ownership_with_a_version_override() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("release-me.yaml"),
        "components:\n  api:\n    path: api\n  web:\n    path: web\n",
    )
    .unwrap();
    std::fs::create_dir(repo.0.join("web")).unwrap();
    std::fs::write(repo.0.join("web/file"), "menu").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["api/v1.0.0", "web/v1.0.0"] {
        repo.git(&["tag", tag]);
    }
    let message = "fix: rebuild\n\nRelease-As: 3.0.0";
    let planned = impact(&repo, message, &[]);
    repo.commit(message);
    assert_eq!(
        planned,
        serde_json::json!([
            {"name":"web","beforeNextVersion":null,"afterNextVersion":"1.0.1","bump":"patch"}
        ])
    );
    for row in planned.as_array().unwrap() {
        let out = repo.run(
            "next",
            &["--json", "--component", row["name"].as_str().unwrap()],
        );
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            row["afterNextVersion"],
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"]["nextVersion"]
        );
    }
}

#[test]
fn scoped_footer_and_proposed_revert_match_committed_history() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.web]\n[components.api]\n[components.sdk]\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    std::fs::create_dir(repo.0.join("web")).unwrap();
    std::fs::write(repo.0.join("web/file"), "menu").unwrap();
    let message = "fix: edit menu\n\nRelease-As: 3.0.0\nRelease-Component: api, unknown";
    let versions = |message| impact(&repo, message, &["web/file"]);
    let compare = |rows: &Value| {
        let rows = rows.as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["api", "web"]
        );
        for row in rows {
            let out = repo.run(
                "next",
                &["--json", "--component", row["name"].as_str().unwrap()],
            );
            assert!(out.status.success());
            assert_eq!(
                row["afterNextVersion"],
                serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"]["nextVersion"]
            );
        }
    };
    let initial = versions(message);
    repo.git(&["add", "web/file"]);
    repo.commit(message);
    compare(&initial);
    assert!(
        initial
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["afterNextVersion"] == "3.0.0")
    );
    let original = repo.git(&["rev-parse", "HEAD"]);
    let revert = format!("revert: {original}");
    let undo = versions(&revert);
    repo.git(&["rm", "web/file"]);
    repo.commit(&revert);
    compare(&undo);
    assert!(
        undo.as_array()
            .unwrap()
            .iter()
            .all(|r| r["afterNextVersion"].is_null())
    );

    let restore_file = || {
        std::fs::create_dir_all(repo.0.join("web")).unwrap();
        std::fs::write(repo.0.join("web/file"), "menu").unwrap();
        repo.git(&["add", "web/file"]);
    };
    let restore = format!("revert: {}", repo.git(&["rev-parse", "HEAD"]));
    restore_file();
    repo.commit(&restore);

    let rollback = format!(
        "revert: {original}\n\nBEGIN_RELEASE_NOTES\nRoll back the menu.\nEND_RELEASE_NOTES\n\nRelease-As: 2.0.0\nRelease-Component: api"
    );
    let planned = versions(&rollback);
    repo.git(&["rm", "web/file"]);
    repo.commit(&rollback);
    compare(&planned);
    let web_notes = || {
        let out = repo.run("changelog", &["--component", "web", "--json"]);
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"]["markdown"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(
        planned
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["beforeNextVersion"] == "3.0.0" && row["afterNextVersion"] == "2.0.0")
    );
    assert!(web_notes().contains("Roll back the menu."));

    let reapply = format!("revert: {}", repo.git(&["rev-parse", "HEAD"]));
    let planned = versions(&reapply);
    restore_file();
    repo.commit(&reapply);
    compare(&planned);
    assert!(
        planned
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["beforeNextVersion"] == "2.0.0" && row["afterNextVersion"] == "3.0.0")
    );
    assert!(!web_notes().contains("Roll back the menu."));
    let doctor = repo.run("doctor", &["--component", "web", "--json"]);
    let report: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert!(
        report["data"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| finding["code"] != "doctor.conflicting_release_as")
    );
}

#[test]
fn revert_instructions_apply_to_a_new_recipient_with_no_original_change() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.web]\n[components.sdk]\n",
    )
    .unwrap();
    std::fs::create_dir(repo.0.join("web")).unwrap();
    std::fs::write(repo.0.join("web/file"), "menu").unwrap();
    repo.git(&["add", "."]);
    repo.commit("fix: menu");
    let rollback = format!(
        "revert: {}\n\nRelease-As: 2.0.0\nRelease-Component: sdk",
        repo.git(&["rev-parse", "HEAD"])
    );
    let preview = impact(&repo, &rollback, &["web/file"]);
    repo.git(&["rm", "web/file"]);
    repo.commit(&rollback);
    let sdk = repo.run("next", &["--json", "--component", "sdk"]);
    assert_eq!(
        serde_json::from_slice::<Value>(&sdk.stdout).unwrap()["data"]["nextVersion"],
        "2.0.0"
    );
    assert_eq!(preview[0]["name"], "sdk");
    assert_eq!(preview[0]["afterNextVersion"], "2.0.0");
}

#[test]
fn revert_of_released_change_keeps_ordinary_patch_with_path_owner() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\n[components.web]\n",
    )
    .unwrap();
    std::fs::create_dir(repo.0.join("web")).unwrap();
    std::fs::write(repo.0.join("web/file"), "menu").unwrap();
    repo.git(&["add", "."]);
    repo.commit("fix: update menu");
    for tag in ["api-v1.0.0", "web-v1.0.0"] {
        repo.git(&["tag", tag]);
    }

    let rollback = format!(
        "revert: {}\n\nRelease-As: 2.0.0\nRelease-Component: api",
        repo.git(&["rev-parse", "HEAD"])
    );
    let preview = impact(&repo, &rollback, &["web/file"]);
    assert_eq!(
        preview,
        serde_json::json!([
            {"name":"api","beforeNextVersion":null,"afterNextVersion":"2.0.0","bump":"none"},
            {"name":"web","beforeNextVersion":null,"afterNextVersion":"2.0.0","bump":"patch"}
        ])
    );
    repo.git(&["rm", "web/file"]);
    repo.commit(&rollback);
    let changelog = |name| {
        let out = repo.run("changelog", &["--json", "--component", name]);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"].clone()
    };
    for (name, count) in [("api", 0), ("web", 1)] {
        let notes = changelog(name);
        assert_eq!(notes["nextVersion"], "2.0.0");
        assert_eq!(notes["entries"].as_array().unwrap().len(), count);
    }

    let undo = format!("revert: {}", repo.git(&["rev-parse", "HEAD"]));
    let preview = impact(&repo, &undo, &["web/file"]);
    assert_eq!(
        preview,
        serde_json::json!([
            {"name":"api","beforeNextVersion":"2.0.0","afterNextVersion":null,"bump":"none"},
            {"name":"web","beforeNextVersion":"2.0.0","afterNextVersion":null,"bump":"none"}
        ])
    );
    repo.git(&["checkout", "HEAD^", "--", "web/file"]);
    repo.commit(&undo);
    for name in ["api", "web"] {
        let notes = changelog(name);
        assert!(notes["nextVersion"].is_null());
        assert!(notes["entries"].as_array().unwrap().is_empty());
    }
}

#[test]
fn implicit_root_requires_a_changed_path_or_a_named_root_for_release_as() {
    let repo = Repo::new();
    let message = "chore: align\n\nRelease-As: 3.0.0";
    repo.commit(message);
    assert_eq!(data(&repo, "next")["nextVersion"], Value::Null);
    let named = format!("{message}\nRelease-Component: .");
    let forecast = impact(&repo, &named, &[]);
    repo.commit(&named);
    assert_eq!(forecast[0]["afterNextVersion"], "3.0.0");
    assert_eq!(data(&repo, "next")["nextVersion"], "3.0.0");
}

#[test]
fn merge_footer_applies_to_the_delivered_paths_and_named_components() {
    let repo = Repo::init(&["-b", "main"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.web]\n[components.api]\n[components.sdk]\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["switch", "-qc", "topic"]);
    std::fs::create_dir(repo.0.join("web")).unwrap();
    std::fs::write(repo.0.join("web/file"), "menu").unwrap();
    repo.git(&["add", "."]);
    repo.commit("fix: menu");
    repo.git(&["switch", "-q", "main"]);
    repo.git(&[
        "merge",
        "--no-ff",
        "-qm",
        "Merge pull request #7 from demo/topic\n\nRelease-As: 3.0.0\nRelease-Component: api",
        "topic",
    ]);
    for (name, expected) in [
        ("web", Some("3.0.0")),
        ("api", Some("3.0.0")),
        ("sdk", None),
    ] {
        let out = repo.run("next", &["--json", "--component", name]);
        assert!(out.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"]["nextVersion"].as_str(),
            expected
        );
    }
}

#[test]
fn forecasts_the_same_correction_and_rollback_as_committed_history() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    repo.commit("feat: wrong");
    let original = repo.git(&["rev-parse", "HEAD"]);
    let correction = format!(
        "chore: correct\n\nBumpthis-Corrects: {original}\nBumpthis-Replacement: fix: right"
    );
    for (message, expected) in [(Some(correction), "1.0.1"), (None, "1.1.0")] {
        let message =
            message.unwrap_or_else(|| format!("revert: {}", repo.git(&["rev-parse", "HEAD"])));
        let projected = impact(&repo, &message, &["src/main.rs"]);
        repo.commit(&message);
        assert_eq!(projected[0]["afterNextVersion"], expected);
        assert_eq!(
            projected[0]["afterNextVersion"],
            data(&repo, "next")["nextVersion"]
        );
    }
}

#[test]
fn correction_forecast_lists_the_target_owner_and_owners_of_proposed_paths() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\n[components.cli]\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["api-v1.0.0", "cli-v1.0.0"] {
        repo.git(&["tag", tag]);
    }
    std::fs::create_dir(repo.0.join("api")).unwrap();
    std::fs::write(repo.0.join("api/file"), "feature").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: wrong");
    let id = repo.git(&["rev-parse", "HEAD"]);
    let message =
        format!("chore: correct\n\nBumpthis-Corrects: {id}\nBumpthis-Replacement: fix: right");
    let rows = impact(&repo, &message, &[]);
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["name"], "api");
    assert_eq!(rows[0]["beforeNextVersion"], "1.1.0");
    assert_eq!(rows[0]["afterNextVersion"], "1.0.1");

    let rows = impact(&repo, &message, &["cli/file"]);
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[1]["name"], "cli");
}
