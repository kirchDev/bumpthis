//! Exercise the pure API with commit identities and messages as recorded by Git.
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

use bumpthis_core::{Bump, BumpRules, Rule, VersionStage, bump, parse};

struct Repository(PathBuf);

impl Repository {
    fn new() -> Self {
        for attempt in 0.. {
            let path = std::env::temp_dir()
                .join(format!("bumpthis-core-{}-{attempt}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => {
                    let repo = Self(path);
                    repo.git(&["init", "--template="]);
                    return repo;
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create test repository: {e}"),
            }
        }
        unreachable!()
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(&self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.0.join("empty.gitconfig"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn attributes_stored_messages_to_their_git_ids() {
    let repo = Repository::new();
    let cases = [
        (
            "fix: correct minor typos in code\n\nSee the issue for details.\n\nReviewed-by: Z\nRefs #133",
            Bump::Patch,
            Rule::Type,
        ),
        (
            "feat: allow provided config object to extend other configs\n\nBREAKING-CHANGE: extends now selects a profile",
            Bump::Major,
            Rule::BreakingChange,
        ),
        ("Merge feature branch", Bump::None, Rule::NonConventional),
    ];
    let mut commits = Vec::new();
    let mut expected = Vec::new();
    for (message, impact, rule) in cases {
        repo.git(&["commit", "--allow-empty", "-m", message]);
        let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        let stored = repo.git(&["log", "-1", "--format=%B"]);
        commits.push((id.clone(), parse(&stored)));
        expected.push((id, impact, rule));
    }
    let report = bump(commits, VersionStage::OneAndAbove, &BumpRules::default());
    assert_eq!(report.bump, Bump::Major);
    let decisions: Vec<_> = report
        .commits
        .into_iter()
        .map(|d| (d.id, d.bump, d.rule))
        .collect();
    assert_eq!(decisions, expected);
}
