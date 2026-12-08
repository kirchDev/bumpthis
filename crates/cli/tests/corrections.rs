mod support;

use serde_json::Value;
use support::Repo;

fn data(repo: &Repo, command: &str, args: &[&str]) -> Value {
    let output = repo.run(command, &[&["--json"], args].concat());
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"].clone()
}

fn correct(repo: &Repo, target: &str, replacement: &str) -> String {
    repo.commit(&format!("feat!: correction carrier\n\nBumpthis-Corrects: {target}\nBumpthis-Replacement: {replacement}"));
    repo.git(&["rev-parse", "HEAD"])
}

fn base() -> Repo {
    let repo = Repo::new();
    repo.git(&["branch", "-M", "main"]);
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    repo
}

#[test]
fn replace_drop_and_revert_a_squash() {
    let repo = base();
    repo.commit("feat: mistaken (#12)");
    let original = repo.git(&["rev-parse", "HEAD"]);
    let id = correct(&repo, &format!("pr {original}"), "fix: accurate");
    let explain = data(&repo, "explain", &[]);
    assert_eq!(explain["bump"], "patch");
    let evidence = explain["overrides"].to_string();
    for text in [&id, &original, "feat: mistaken", "fix: accurate"] {
        assert!(evidence.contains(text), "{evidence}");
    }
    let entries = data(&repo, "changelog", &[])["entries"].clone();
    assert_eq!(entries.as_array().unwrap().len(), 1);
    assert_eq!(entries[0]["subject"], "accurate");
    let dropped = correct(&repo, &original, "drop");
    assert_eq!(data(&repo, "next", &[])["pending"], false);
    repo.commit(&format!("revert: {dropped}"));
    assert_eq!(data(&repo, "next", &[])["bump"], "patch");
    repo.commit(&format!("revert: {id}"));
    assert_eq!(data(&repo, "next", &[])["bump"], "minor");
}

#[test]
fn one_entry_for_the_proven_merge_or_rebase_group() {
    for merge in [false, true] {
        let repo = base();
        repo.git(&["switch", "-qc", "topic"]);
        repo.commit("feat: first\n\nPull-Request: #12");
        repo.commit("feat: second\n\nPull-Request: #12");
        repo.git(&["switch", "-q", "main"]);
        if merge {
            repo.git(&[
                "merge",
                "--no-ff",
                "-qm",
                "Merge pull request #12 from topic",
                "topic",
            ]);
        } else {
            repo.git(&["merge", "--ff-only", "topic"]);
        }
        let target = repo.git(&["rev-parse", "HEAD"]);
        correct(&repo, &format!("pr {target}"), "fix: both changes");
        let notes = data(&repo, "changelog", &[]);
        assert_eq!(notes["nextVersion"], "1.0.1");
        assert_eq!(notes["entries"].as_array().unwrap().len(), 1);
        assert_eq!(notes["entries"][0]["subject"], "both changes");
    }
}

#[test]
fn parallel_corrections_require_a_common_descendant() {
    let repo = base();
    repo.commit("feat: original");
    let target = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["branch", "side"]);
    let first = correct(&repo, &target, "fix: first");
    repo.git(&["switch", "-q", "side"]);
    let second = correct(&repo, &target, "drop");
    repo.git(&["switch", "-q", "main"]);
    assert_eq!(data(&repo, "next", &[])["bump"], "patch");
    repo.git(&["merge", "--no-ff", "-qm", "merge corrections", "side"]);
    let out = repo.run("next", &[]);
    assert!(!out.status.success());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains(&first) && error.contains(&second), "{error}");
    correct(&repo, &target, "fix: resolved");
    assert_eq!(data(&repo, "next", &[])["bump"], "patch");
}

#[test]
fn moves_component_ownership_and_reports_released_or_unknown_targets() {
    let repo = base();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\n[components.cli]\n",
    )
    .unwrap();
    std::fs::create_dir(repo.0.join("api")).unwrap();
    std::fs::write(repo.0.join("api/file"), "change").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: misplaced");
    let target = repo.git(&["rev-parse", "HEAD"]);
    correct(&repo, &target, "fix: moved\nRelease-Component: cli");
    assert_eq!(
        data(&repo, "next", &["--component", "api"])["pending"],
        false
    );
    assert_eq!(
        data(&repo, "next", &["--component", "cli"])["bump"],
        "patch"
    );
    repo.git(&["tag", "cli-v1.2.0", &target]);
    assert_eq!(
        data(&repo, "next", &["--component", "cli"])["pending"],
        false
    );
    correct(&repo, "0000000000000000000000000000000000000000", "drop");
    let doctor = repo.run("doctor", &["--component", "cli", "--json"]);
    let text = String::from_utf8_lossy(&doctor.stdout);
    assert!(
        text.contains("already released") && text.contains("unknown"),
        "{text}"
    );
}

#[test]
fn dropping_an_outer_merge_removes_its_nested_branch() {
    let repo = base();
    repo.git(&["switch", "-qc", "delivery"]);
    repo.commit("feat: first");
    repo.git(&["switch", "-qc", "nested"]);
    repo.commit("feat!: nested thing");
    repo.git(&["switch", "-q", "delivery"]);
    repo.git(&["merge", "--no-ff", "-qm", "merge nested", "nested"]);
    repo.git(&["switch", "-q", "main"]);
    repo.git(&["merge", "--no-ff", "-qm", "merge delivery", "delivery"]);
    let outer = repo.git(&["rev-parse", "HEAD"]);
    correct(&repo, &format!("pr {outer}"), "drop");
    assert_eq!(data(&repo, "next", &[])["pending"], false);
}

#[test]
fn correcting_a_revert_replaces_its_bump() {
    let repo = base();
    std::fs::write(repo.0.join("feature"), "shipped").unwrap();
    repo.git(&["add", "feature"]);
    repo.commit("feat: shipped");
    repo.git(&["tag", "v1.1.0"]);
    repo.git(&["revert", "--no-edit", "HEAD"]);
    let reverted = repo.git(&["rev-parse", "HEAD"]);
    correct(&repo, &reverted, "feat: new capability");
    assert_eq!(data(&repo, "next", &[])["nextVersion"], "1.2.0");
}

#[test]
fn superseded_malformed_replacement_no_longer_blocks_release() {
    let repo = base();
    repo.commit("feat: wrong");
    let target = repo.git(&["rev-parse", "HEAD"]);
    correct(&repo, &target, "bad header");
    assert!(!repo.run("next", &[]).status.success());
    correct(&repo, &target, "fix: accurate");
    assert_eq!(data(&repo, "next", &[])["nextVersion"], "1.0.1");
}

#[test]
fn correcting_a_pending_revert_keeps_the_original_change_cancelled() {
    let repo = base();
    std::fs::write(repo.0.join("feature"), "wrong").unwrap();
    repo.git(&["add", "feature"]);
    repo.commit("feat: wrong");
    repo.git(&["revert", "--no-edit", "HEAD"]);
    let revert = repo.git(&["rev-parse", "HEAD"]);
    correct(&repo, &revert, "drop");
    let dropped = data(&repo, "changelog", &[]);
    assert!(dropped["nextVersion"].is_null());
    assert_eq!(dropped["entries"], serde_json::json!([]));

    correct(&repo, &revert, "fix: accurate summary");
    let replaced = data(&repo, "changelog", &[]);
    assert_eq!(replaced["nextVersion"], "1.0.1");
    assert_eq!(replaced["entries"].as_array().unwrap().len(), 1);
    assert_eq!(replaced["entries"][0]["subject"], "accurate summary");
}
