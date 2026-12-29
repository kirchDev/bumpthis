use bumpthis_forge::Repository;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Checkout(PathBuf);

impl Checkout {
    fn new(urls: &[(&str, &str)]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "bumpthis-forge-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .env_clear()
                    .env("PATH", std::env::var_os("PATH").unwrap())
                    .current_dir(&path)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "-q", "--template="]);
        for (name, url) in urls {
            git(&["config", "--add", &format!("remote.{name}.url"), url]);
        }
        Self(path)
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn selects_one_normalized_repository_or_requires_an_override() {
    let https = ("origin", "https://GitHub.com/Org/Repo.git");
    let ssh = ("mirror", "git@github.com:org/repo.git");
    let fork = ("fork", "ssh://git@ghe.example.com/Member/Repo.git");
    for (urls, remote, expected) in [
        (vec![https, ssh], None, Some("github.com/org/repo")),
        (
            vec![("origin", "git@bitbucket.org:Team/Repo.git")],
            None,
            Some("bitbucket.org/team/repo"),
        ),
        (
            vec![("origin", "git@gitlab.com:Org/Sub/Repo.git")],
            None,
            Some("gitlab.com/org/sub/repo"),
        ),
        (
            vec![("origin", "git@codeberg.org:Team/Repo.git")],
            None,
            Some("codeberg.org/team/repo"),
        ),
        (
            vec![("origin", "https://forge.test:8443/Team/Repo.git")],
            None,
            Some("forge.test:8443/team/repo"),
        ),
        (vec![https, fork], None, None),
        (vec![https, ("origin", fork.1)], None, None),
        (
            vec![https, fork],
            Some("fork"),
            Some("ghe.example.com/member/repo"),
        ),
        (vec![https], Some("missing"), None),
        (vec![], None, None),
        (vec![("origin", "../local")], None, None),
    ] {
        let checkout = Checkout::new(&urls);
        let actual = Repository::from_git(&checkout.0, remote);
        assert_eq!(
            actual.ok().map(|r| r.to_string()).as_deref(),
            expected,
            "{urls:?}"
        );
    }
    assert_eq!(
        Repository::new("GHE.example.com:8443", "Org/Repo")
            .unwrap()
            .to_string(),
        "ghe.example.com:8443/org/repo"
    );
}

#[test]
fn integration_branches_have_one_identity_per_git_head() {
    use bumpthis_forge::Branch;
    let mut branches = std::collections::HashSet::new();
    assert!(branches.insert(Branch::new("queue/dev").unwrap()));
    assert!(!branches.insert(Branch::new("refs/heads/queue/dev").unwrap()));
    assert!(branches.insert(Branch::new("queue/Dev").unwrap()));
    assert!(Branch::new("refs/tags/queue/dev").is_err());
}
