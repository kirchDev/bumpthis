mod support;

use support::Repo;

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
