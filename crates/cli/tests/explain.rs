mod support;

use support::Repo;

#[test]
fn standalone_revert_uses_the_configured_type_mapping() {
    let repo = Repo::new();
    repo.commit("chore: initialize");
    repo.git(&["tag", "v0.12.0"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[type-bumps]\nReVeRt = 'patch'\n",
    )
    .unwrap();
    repo.commit("ReVeRt(deps): go back to pnpm 11.25.0");

    let next = repo.run("next", &[]);
    assert!(next.status.success(), "{next:?}");
    assert_eq!(
        String::from_utf8_lossy(&next.stdout).trim(),
        "0.12.1 (patch)"
    );

    let out = repo.run("explain", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let revert = &doc["data"]["commits"][0];
    assert_eq!(revert["bump"], "patch");
    assert_eq!(revert["rule"], "unresolved revert target, type mapping");

    let text = repo.run("explain", &[]);
    assert!(text.status.success(), "{text:?}");
    assert!(
        String::from_utf8_lossy(&text.stdout)
            .contains("patch (unresolved revert target, type mapping)")
    );

    let notes = repo.run("changelog", &[]);
    assert!(notes.status.success(), "{notes:?}");
    let notes = String::from_utf8_lossy(&notes.stdout);
    assert!(
        notes.contains("## Other changes") && notes.contains("go back to pnpm 11.25.0"),
        "{notes}"
    );

    let target = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&format!("revert: {target}"));
    let next = repo.run("next", &[]);
    assert!(next.status.success(), "{next:?}");
    assert_eq!(next.stdout, b"No release pending.\n");
    let rollback = repo.git(&["rev-parse", "HEAD"]);
    repo.commit(&format!("revert: {rollback}"));
    let next = repo.run("next", &[]);
    assert!(next.status.success(), "{next:?}");
    assert_eq!(next.stdout, b"0.12.1 (patch)\n");
}

#[test]
fn breaking_unresolved_reverts_require_an_enabled_type_mapping() {
    for (tag, mapping, bump, rule) in [
        ("v0.12.0", "", "none", "unresolved revert target"),
        (
            "v1.0.0",
            "[type-bumps]\nrevert = 'none'",
            "none",
            "unresolved revert target",
        ),
        (
            "v0.12.0",
            "[type-bumps]\nrevert = 'patch'",
            "minor",
            "unresolved revert target, type mapping",
        ),
        (
            "v1.0.0",
            "[type-bumps]\nrevert = 'patch'",
            "major",
            "unresolved revert target, type mapping",
        ),
    ] {
        let repo = Repo::new();
        repo.commit("chore: initialize");
        repo.git(&["tag", tag]);
        std::fs::write(repo.0.join("bumpthis.toml"), mapping).unwrap();
        repo.commit("revert!: remove compatibility layer");

        let out = repo.run("explain", &["--json"]);
        assert!(out.status.success(), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["data"]["commits"][0]["bump"], bump);
        assert_eq!(doc["data"]["commits"][0]["rule"], rule);
    }
}

#[test]
fn lists_each_unreleased_commit_with_its_subject_bump_and_rule() {
    let repo = Repo::new();
    repo.commit("feat!: shipped");
    repo.git(&["tag", "v1.2.3"]);
    repo.git(&["config", "core.abbrev", "12"]);
    let mut expected = Vec::new();
    for (message, subject, decision) in [
        (
            "fix(parser): accept whitespace",
            "fix(parser): accept whitespace",
            "patch (type mapping)",
        ),
        (
            "Edit the guide\nand examples\n\nNot the subject",
            "Edit the guide and examples",
            "none (non-conventional)",
        ),
        (
            "feat: add search",
            "feat: add search",
            "minor (type mapping)",
        ),
    ] {
        repo.commit(message);
        let id = repo.git(&["rev-parse", "--short", "HEAD"]);
        expected.push(format!("{id}  {subject}  {decision}"));
    }
    let out = repo.run("explain", &[]);
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().take(3).collect::<Vec<_>>(), expected);
    assert!(!stdout.contains("shipped"));
    let next = repo.run("next", &[]);
    assert!(next.status.success());
    assert!(stdout.ends_with(&String::from_utf8(next.stdout).unwrap()));
}

#[test]
fn names_the_oldest_surviving_commit_at_the_final_bump() {
    for cancel_first in [false, true] {
        let repo = Repo::new();
        repo.commit("feat: first");
        let first = repo.git(&["rev-parse", "--short", "HEAD"]);
        repo.commit("feat: second");
        let second = repo.git(&["rev-parse", "--short", "HEAD"]);
        let (id, subject) = if cancel_first {
            repo.commit(&format!("revert: {first}"));
            (&second, "feat: second")
        } else {
            (&first, "feat: first")
        };
        let out = repo.run("explain", &[]);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let deciding: Vec<_> = stdout
            .lines()
            .filter(|l| l.starts_with("Deciding commit"))
            .collect();
        assert_eq!(deciding, [format!("Deciding commit: {id}  {subject}")]);
    }
}

#[test]
fn reports_no_deciding_commit_when_nothing_is_pending() {
    for messages in [vec![], vec!["chore: tidy"], vec!["feat: first", "revert"]] {
        let repo = Repo::new();
        for message in messages {
            if message == "revert" {
                let target = repo.git(&["rev-parse", "HEAD"]);
                repo.commit(&format!("revert: {target}"));
            } else {
                repo.commit(message);
            }
        }
        let out = repo.run("explain", &[]);
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(!stdout.contains("Deciding commit"), "{stdout}");
        assert!(stdout.ends_with("No release pending.\n"), "{stdout}");
    }
}

#[test]
fn json_explains_each_commit_and_names_the_deciding_commit() {
    for (message, bump, conventional, pending) in [
        ("fix: correct search", "patch", true, true),
        ("edit the guide", "none", false, false),
    ] {
        let repo = Repo::new();
        repo.commit("feat: already released");
        repo.git(&["tag", "v1.2.3"]);
        repo.commit(message);
        let id = repo.git(&["rev-parse", "HEAD"]);
        let output = repo.run("explain", &["--json"]);
        assert!(output.status.success(), "{output:?}");
        let doc: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let data = &doc["data"];
        assert_eq!(doc["command"], "explain");
        assert_eq!(data["commits"][0]["id"], id);
        assert_eq!(data["commits"][0]["subject"], message);
        assert_eq!(data["commits"][0]["conventional"], conventional);
        assert_eq!(data["commits"][0]["bump"], bump);
        assert_eq!(
            data["decidingCommit"],
            serde_json::json!(pending.then_some(id))
        );
        assert_eq!(data["pending"], pending);
    }
}
