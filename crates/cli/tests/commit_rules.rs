#[path = "support/commit_rules.rs"]
mod fixture;
mod support;

use std::fs;
use support::Repo;

fn example() -> Repo {
    let repo = Repo::new();
    fixture::configure(&repo);
    fs::write(
        repo.0.join("package.json"),
        r#"{"name":"example","version":"1.0.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.0.0"]);
    repo
}

#[test]
fn legacy_event_is_explained_and_scored_with_configured_rules() {
    let repo = example();
    repo.commit("SEARCH+ enable");
    let out = repo.run("explain", &[]);
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("legacy") && text.contains("1.1.0 (minor)"),
        "{text}"
    );
}

fn data(repo: &Repo, command: &str, args: &[&str]) -> serde_json::Value {
    let out = repo.run(command, &[&["--json"], args].concat());
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["data"].clone()
}

#[test]
fn lint_and_notes_honor_translate_pass_and_ignore() {
    let repo = example();
    for (message, bump) in [
        ("SEARCH+ enable", "minor"),
        ("fix: typo", "patch"),
        ("SYNC metadata", "none"),
    ] {
        assert_eq!(data(&repo, "lint", &[message])["bump"], bump);
        repo.commit(message);
    }
    assert_eq!(data(&repo, "next", &[])["nextVersion"], "1.1.0");
    let notes = data(&repo, "changelog", &[]);
    assert_eq!(notes["entries"].as_array().unwrap().len(), 2);
    assert!(notes["markdown"].as_str().unwrap().contains("Add search"));
    fs::write(repo.0.join("rules.wasm"), b"wrong bytes").unwrap();
    let out = repo.run("next", &[]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("legacy"));
    let preview = data(&repo, "publish-preview", &["snapshot"]);
    assert!(
        preview["versions"]["."]
            .as_str()
            .unwrap()
            .starts_with("1.1.0-snapshot.")
    );
}

#[test]
fn release_instructions_corrections_and_reverts_take_precedence() {
    let repo = example();
    repo.commit("SEARCH+ enable");
    let id = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&format!(
        "fix: correction\n\nBumpthis-Corrects: {id}\nBumpthis-Replacement: fix: corrected"
    ));
    assert_eq!(data(&repo, "next", &[])["nextVersion"], "1.0.1");
    let correction = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&format!("revert: {correction}"));
    assert_eq!(data(&repo, "next", &[])["nextVersion"], "1.1.0");
    repo.commit(&format!("revert: {id}"));
    assert_eq!(data(&repo, "next", &[])["pending"], false);
    repo.commit("SYNC metadata\n\nRelease-As: 3.2.1\nRelease-Component: .");
    assert_eq!(data(&repo, "next", &[])["nextVersion"], "3.2.1");
}

#[test]
fn selecting_two_commit_rule_plugins_is_an_error() {
    let repo = example();
    let path = repo.0.join("bumpthis.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(
        path,
        format!(
            "{config}\n{}",
            config.replace("plugins.legacy", "plugins.second")
        ),
    )
    .unwrap();
    let out = repo.run("next", &[]);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && error.contains("legacy") && error.contains("second"),
        "{out:?}"
    );
}

#[test]
fn change_file_replaces_the_translated_entry() {
    let repo = example();
    fs::create_dir(repo.0.join(".changeset")).unwrap();
    fs::write(
        repo.0.join(".changeset/search.md"),
        "---\n.: patch\n---\nImprove search results.\n",
    )
    .unwrap();
    repo.git(&["add", ".changeset/search.md"]);
    repo.commit("SEARCH+ enable");
    let notes = data(&repo, "changelog", &[]);
    assert_eq!(notes["nextVersion"], "1.0.1");
    let markdown = notes["markdown"].as_str().unwrap();
    assert!(
        markdown.contains("Improve search results.") && !markdown.contains("Add search"),
        "{markdown}"
    );
}

#[test]
fn exact_multiline_rule_matches_proposals_and_git_history() {
    let repo = example();
    fixture::configure_with(
        &repo,
        include_str!("support/exact-message.wat"),
        "6f20b52687b5da920e0a677c37d5ad9ec035b0e61e6589ef02316a976edef515",
    );
    repo.git(&["add", "."]);
    repo.commit("chore: select exact rule");
    let message = "SEARCH+ enable\n\nbody";
    assert_eq!(data(&repo, "lint", &[message])["bump"], "minor");
    repo.commit(message);
    assert_eq!(data(&repo, "next", &[])["nextVersion"], "1.1.0");
}

#[test]
fn lint_scores_the_explicit_replacement_of_a_translated_message() {
    let repo = example();
    let message = "SEARCH+ enable\n\nBEGIN_COMMIT_OVERRIDE\nfix: repair\nEND_COMMIT_OVERRIDE";
    assert_eq!(data(&repo, "lint", &[message])["bump"], "patch");
}

#[test]
fn doctor_accepts_a_message_ignored_by_the_configured_rule() {
    let repo = example();
    repo.commit("SYNC: metadata");
    let report = data(&repo, "doctor", &[]);
    assert_eq!(report["findings"], serde_json::json!([]));
}
