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
