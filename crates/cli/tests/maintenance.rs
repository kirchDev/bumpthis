mod support;

use serde_json::Value;
use std::fs;
use support::Repo;

const CONFIG: &str = "[maintenance-branches]\n'release/*' = '[1.0.0, 2.0.0)'\n";

fn repository(config: &str) -> Repo {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: base");
    repo
}

#[test]
fn selects_the_highest_reachable_tag_in_the_branch_line() {
    for (branch, current, next) in [
        ("release/1.x", "1.10.0+build", "1.10.1"),
        ("mainline", "2.0.0", "2.0.1"),
    ] {
        let repo = repository(CONFIG);
        for tag in ["v1.9.9", "v1.10.0+build", "v2.0.0"] {
            repo.git(&["tag", tag]);
        }
        repo.git(&["checkout", "-qb", "unmerged"]);
        repo.commit("feat: separate work");
        repo.git(&["tag", "v1.99.0"]);
        repo.git(&["checkout", "-qb", branch, "HEAD^"]);
        repo.commit("fix: backport");
        let out = repo.run("next", &["--json"]);
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["data"]["currentVersion"], current);
        assert_eq!(doc["data"]["nextVersion"], next);
    }
}

#[test]
fn blocks_a_release_leaving_the_line_and_identifies_the_deciding_commit() {
    for (command, range, message, blocked) in [
        ("next", "[1.0.0, 2.0.0)", "feat!: replace API", "2.0.0"),
        ("explain", "[1.4.0, 1.5.0)", "feat: new API", "1.5.0"),
    ] {
        let repo = repository(&CONFIG.replace("[1.0.0, 2.0.0)", range));
        repo.git(&["checkout", "-qb", "release/1.x"]);
        repo.git(&["tag", "v1.4.0"]);
        repo.commit(message);
        let deciding = repo.git(&["rev-parse", "HEAD"]);
        repo.commit("fix: unrelated backport");
        let refs = repo.git(&["show-ref"]);
        let out = repo.run(command, &["--json"]);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["ok"], false);
        assert_eq!(doc["error"]["code"], "release.out_of_line");
        assert_eq!(doc["error"]["location"]["value"], deciding);
        assert!(doc["error"]["message"].as_str().unwrap().contains(blocked));
        assert_eq!(repo.git(&["show-ref"]), refs);
    }
}

#[test]
fn requires_a_reachable_tag_in_the_selected_line() {
    for tag in ["v2.0.0", "v0.9.9", "v1.0.0-rc.1", "other-v1.2.0"] {
        let repo = repository(CONFIG);
        repo.git(&["checkout", "-qb", "release/1.x"]);
        repo.git(&["tag", tag]);
        repo.commit("fix: backport");
        let out = repo.run("next", &["--json"]);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["error"]["code"], "git.no_release_in_line");
        assert!(
            doc["error"]["message"]
                .as_str()
                .unwrap()
                .contains("[1.0.0, 2.0.0)")
        );
        assert!(doc["error"]["suggestion"].as_str().unwrap().contains("tag"));
    }
}

#[test]
fn rejects_patterns_only_when_their_matching_lines_conflict() {
    for (other, success) in [("[2.0.0, 3.0.0)", false), ("[1.0.0+build,2.0.0)", true)] {
        let repo = repository(&format!("{CONFIG}'*/1.*' = '{other}'"));
        repo.git(&["checkout", "-qb", "release/1.x"]);
        repo.git(&["tag", "v1.0.0"]);
        let out = repo.run("next", &["--json"]);
        assert_eq!(out.status.success(), success, "{out:?}");
        if !success {
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(doc["error"]["code"], "config.conflicting_lines");
        }
    }
}

#[test]
fn detached_head_uses_an_explicit_branch_or_line_without_switching_refs() {
    let repo = repository(CONFIG);
    repo.git(&["tag", "v1.0.0"]);
    repo.git(&["tag", "v2.0.0"]);
    repo.commit("fix: backport");
    repo.git(&["checkout", "--detach"]);
    for (args, expected) in [
        (vec![], Err("release.detached_head")),
        (vec!["--branch", "release/1.x"], Ok("1.0.1")),
        (vec!["--branch", "main"], Ok("2.0.1")),
        (vec!["--line", "[1.0.0,2.0.0)"], Ok("1.0.1")),
        (vec!["--line", "[2.0.0,1.0.0)"], Err("cli.invalid_line")),
    ] {
        let out = repo.run("next", &[vec!["--json"], args].concat());
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.success(), expected.is_ok(), "{doc}");
        match expected {
            Ok(next) => assert_eq!(doc["data"]["nextVersion"], next),
            Err(code) => assert_eq!(doc["error"]["code"], code),
        }
        assert_eq!(repo.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
    }
}

#[test]
fn detached_lint_uses_the_selected_line_or_reports_both_version_stages() {
    let repo = repository("[maintenance-branches]\n'release/0.x' = '[0.1.0, 1.0.0)'\n");
    repo.git(&["tag", "v0.9.0"]);
    repo.git(&["tag", "v2.0.0"]);
    repo.git(&["checkout", "--detach"]);
    for (selector, expected) in [
        (&[][..], "Valid (pre-1.0: minor, stable: major)"),
        (&["--branch", "release/0.x"], "Valid (bump: minor)"),
        (&["--line", "[2.0.0, 3.0.0)"], "Valid (bump: major)"),
    ] {
        let out = repo.run("lint", &[&["feat!: replace API"][..], selector].concat());
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);
    }
}

#[test]
fn doctor_reports_line_selection_blockers_alongside_independent_findings() {
    for (checkout, code) in [
        (&["checkout", "--detach"][..], "release.detached_head"),
        (
            &["checkout", "-qb", "release/1.x"],
            "config.conflicting_lines",
        ),
    ] {
        let repo = repository(&format!("{CONFIG}'*/1.*' = '[2.0.0, 3.0.0)'"));
        repo.git(&["tag", "v1.0"]);
        repo.git(checkout);
        let out = repo.run("doctor", &["--json"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let findings = doc["data"]["findings"].as_array().unwrap();
        assert!(findings.iter().any(|f| f["code"] == code), "{doc}");
        assert!(
            findings
                .iter()
                .any(|f| f["code"] == "doctor.unexpected_tag"),
            "{doc}"
        );
        assert!(!doc["data"]["unavailable"].as_array().unwrap().is_empty());
    }
}

#[test]
fn all_component_predictions_share_the_same_line_guard() {
    for (message, blocked) in [("fix: backport", false), ("feat!: remove API", true)] {
        let repo = repository(&format!("{CONFIG}[components.api]\npath='.'\n"));
        repo.git(&["tag", "api-v1.2.0"]);
        repo.git(&["tag", "api-v2.0.0"]);
        fs::write(repo.0.join("file"), "backport").unwrap();
        repo.git(&["add", "file"]);
        repo.commit(message);
        repo.git(&["checkout", "--detach"]);
        let out = repo.run("components", &["--json", "--branch", "release/1.x"]);
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        if blocked {
            assert_eq!(doc["error"]["code"], "release.out_of_line", "{doc}");
            assert_eq!(
                doc["error"]["location"]["value"],
                repo.git(&["rev-parse", "HEAD"])
            );
        } else {
            assert_eq!(
                doc["data"]["components"][0]["nextVersion"], "1.2.1",
                "{doc}"
            );
        }
    }
}
