use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Repo(PathBuf);

impl Repo {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "bumpthis-next-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let repo = Self(path);
        repo.git(&["init", "-q", "--template="]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(&self.0)
            .env("GIT_CONFIG_GLOBAL", self.0.join("empty.gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Tester",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }

    fn commit(&self, message: &str) {
        self.git(&["commit", "-qm", message, "--allow-empty"]);
    }

    fn next(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&self.0)
            .arg("next")
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn predicts_the_version_from_commits_after_the_release_tag() {
    for (tag, message, expected) in [
        ("v1.3.2", "feat: add search", "1.4.0 (minor)"),
        ("v2.9.9+build", "fix: correct search", "2.9.10 (patch)"),
        (
            "v99999999999999999999.0.0",
            "feat!: replace API",
            "100000000000000000000.0.0 (major)",
        ),
        ("v0.4.1", "feat!: replace API", "0.5.0 (minor)"),
        ("v1.0.0", "chore: tidy", "No release pending."),
    ] {
        let repo = Repo::new();
        repo.commit("feat!: previously released");
        repo.git(&["tag", tag]);
        repo.commit(message);
        let out = repo.next(&[]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), expected);
        assert!(out.stderr.is_empty());
    }
}

#[test]
fn path_reads_the_working_config_and_announces_local_overrides() {
    for (message, expected) in [
        ("docs: guide", "3.2.1 (patch)"),
        ("chore: tidy", "No release pending."),
    ] {
        let caller = Repo::new();
        let target = Repo::new();
        let nested = target.0.join("nested");
        fs::create_dir(&nested).unwrap();
        target.commit(message);
        fs::write(
            target.0.join("bumpthis.toml"),
            "initial-version = '3.2.1'\n[type-bumps]\ndocs = 'patch'",
        )
        .unwrap();
        let out = caller.next(&["--path", nested.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), expected);
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains("working copy")
        );
    }
}

#[test]
fn selects_a_component_and_uses_its_tag_and_history() {
    for (other_component, args, expected) in [
        ("", vec![], "1.2.4 (patch)"),
        (
            "[components.web]",
            vec!["--component", "api"],
            "1.2.4 (patch)",
        ),
        (
            "[components.web]",
            vec!["--component", "web"],
            "3.0.0 (major)",
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join("bumpthis.toml"), format!("[components.api]\npath='packages/api'\ntag-template='api/{{version}}'\n{other_component}")).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        for tag in ["api/1.2.3", "web-v2.0.0", "v9.0.0"] {
            repo.git(&["tag", tag]);
        }
        for (dir, message) in [
            ("web", "feat!: replace site"),
            ("packages/api", "fix: handle timeout"),
        ] {
            fs::create_dir_all(repo.0.join(dir)).unwrap();
            fs::write(repo.0.join(dir).join("file"), "change").unwrap();
            repo.git(&["add", "."]);
            repo.commit(message);
        }
        let out = repo.next(&args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), expected);
    }
}

#[test]
fn invalid_component_selection_points_to_components() {
    for (config, args) in [
        ("[components.api]\n[components.web]", vec![]),
        ("[components.api]", vec!["--component", "missing"]),
        ("", vec!["--component", "missing"]),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
        let out = repo.next(&args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains("bumpthis components")
        );
    }
}

#[test]
fn empty_and_fully_reverted_histories_have_no_pending_release() {
    for with_revert in [false, true] {
        let repo = Repo::new();
        if with_revert {
            fs::write(repo.0.join("file"), "feature").unwrap();
            repo.git(&["add", "."]);
            repo.commit("feat: introduce feature");
            repo.git(&["revert", "--no-edit", "HEAD"]);
        }
        let out = repo.next(&[]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(out.stdout, b"No release pending.\n");
    }
}

#[test]
fn execution_failures_preserve_the_diagnostic_and_exit_two() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "unknown = true").unwrap();
    for (args, code) in [
        (vec![], "config.invalid_document"),
        (vec!["--path", "missing"], "git.cannot_run"),
    ] {
        let out = repo.next(&args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8(out.stderr).unwrap().contains(code));
        let mut args = args;
        args.push("--json");
        let out = repo.next(&args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stderr.is_empty());
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["ok"], false);
        assert_eq!(doc["command"], "next");
        assert_eq!(doc["error"]["code"], code);
    }
}
