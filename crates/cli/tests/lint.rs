use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "bumpthis-lint-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .env_clear()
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

    fn run(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&self.0)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn standalone_reports_the_prospective_bump_from_argument_or_stdin() {
    let dir = Directory::new();
    for (message, expected) in [
        ("FIX(parser): accept input", "patch"),
        ("chore: tidy", "none"),
        (
            "feat: ship\n\nBREAKING CHANGE: remove old API\n",
            "pre-1.0: minor, stable: major",
        ),
    ] {
        for (args, stdin) in [(vec!["lint", message], ""), (vec!["lint"], message)] {
            let out = dir.run(&args, stdin);
            assert_eq!(out.status.code(), Some(0), "{out:?}");
            let stdout = String::from_utf8(out.stdout).unwrap();
            assert!(
                stdout.contains("Valid") && stdout.contains(expected),
                "{stdout}"
            );
            assert!(out.stderr.is_empty(), "{:?}", out.stderr);
        }
    }
}

#[test]
fn rejects_invalid_messages_with_a_reason_and_parseable_example() {
    use bumpthis_core::{Bump, BumpRules, VersionStage};

    let dir = Directory::new();
    for (message, reason, corrected, bump) in [
        ("feat(api)!:search", ": ", "feat(api)!: search", Bump::Major),
        ("Feat : search", "type", "Feat: search", Bump::Minor),
        (
            "feat (api): search",
            "type",
            "feat(api): search",
            Bump::Minor,
        ),
        (
            "feat!(api): search",
            "type",
            "feat(api)!: search",
            Bump::Major,
        ),
        (
            "feat!(ui:menu) : search",
            "scope",
            "feat(ui:menu)!: search",
            Bump::Major,
        ),
        ("feat:search", ": ", "feat: search", Bump::Minor),
        (
            "feat(api: search",
            "scope",
            "feat(api): search",
            Bump::Minor,
        ),
        (
            "feat: search\nbody",
            "blank line",
            "feat: search\n\nbody",
            Bump::Minor,
        ),
        ("", "header", "fix: describe the change", Bump::Patch),
        ("add search", ": ", "fix: add search", Bump::Patch),
        (
            "feat(api)!:   ",
            "description",
            "feat(api)!: describe the change",
            Bump::Major,
        ),
        ("docs()!: search", "scope", "docs!: search", Bump::Major),
        ("bad type: search", "type", "fix: search", Bump::Patch),
        (
            "CuStOm(ui:menu):search:query\r\n\r\nBREAKING CHANGE: remove v1\r\n",
            ": ",
            "CuStOm(ui:menu): search:query\r\n\r\nBREAKING CHANGE: remove v1\r\n",
            Bump::Major,
        ),
    ] {
        let out = dir.run(&["lint", "--json"], message);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stderr.is_empty());
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["command"], "lint");
        assert_eq!(json["ok"], true);
        assert_eq!(json["data"]["valid"], false);
        let error = &json["data"]["findings"][0];
        assert!(
            error["message"].as_str().unwrap().contains(reason),
            "{error}"
        );
        let example = error["suggestion"]
            .as_str()
            .unwrap()
            .strip_prefix("Example: ")
            .unwrap();
        assert_eq!(example, corrected, "{message:?}");
        let commit = bumpthis_core::parse(example).unwrap();
        assert_eq!(
            BumpRules::default()
                .classify(&commit, VersionStage::OneAndAbove)
                .0,
            bump,
            "{example}"
        );
    }
}

#[test]
fn uses_selected_component_tags_and_working_copy_rules_for_this_message_only() {
    let dir = Directory::new();
    dir.git(&["init", "-q", "--template="]);
    dir.git(&["commit", "--allow-empty", "-qm", "chore: begin"]);
    for tag in ["api/0.8.0", "web-v2.0.0", "v4.0.0"] {
        dir.git(&["tag", tag]);
    }
    dir.git(&["commit", "--allow-empty", "-qm", "feat!: pending break"]);
    fs::write(dir.0.join("bumpthis.toml"), "feature-as-patch-before-one = true\n[type-bumps]\ndocs='patch'\n[components.api]\ntag-template='api/{version}'\n[components.web]").unwrap();
    for (name, message, bump) in [
        ("api", "feat: search", "patch"),
        ("web", "feat: search", "minor"),
        ("api", "docs: examples", "patch"),
        ("web", "chore: tidy", "none"),
    ] {
        let out = dir.run(&["lint", "--component", name, message], "");
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim_end(),
            format!("Valid (bump: {bump})")
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("working copy"));
    }
    for args in [
        vec!["lint", "fix: search"],
        vec!["lint", "--component", "absent", "fix: search"],
    ] {
        let out = dir.run(&args, "");
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("bumpthis components"));
    }
}

#[test]
fn unknown_types_warn_or_fail_according_to_repository_policy() {
    let dir = Directory::new();
    dir.git(&["init", "-q", "--template="]);
    for (policy, message, status, expected) in [
        ("warn", "fet(ui)!: search", 0, "minor"),
        ("warn", "custom: search", 0, "patch"),
        ("error", "fet(ui)!: search", 1, ""),
    ] {
        fs::write(
            dir.0.join("bumpthis.toml"),
            format!("lint-type-policy='{policy}'\n[type-bumps]\ncustom='patch'"),
        )
        .unwrap();
        let out = dir.run(&["lint", message], "");
        assert_eq!(out.status.code(), Some(status), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("lint.unknown_type"), "{stderr}");
        if policy == "warn" {
            assert!(stderr.contains("warning"), "{stderr}");
            assert!(String::from_utf8_lossy(&out.stdout).contains(expected));
        } else {
            assert!(out.stdout.is_empty());
        }
        if message.starts_with("fet") {
            assert!(stderr.contains("feat(ui)!: search"), "{stderr}");
        }
    }
    for kind in [
        "build", "chore", "CI", "docs", "feat", "fix", "perf", "refactor", "revert", "style",
        "test",
    ] {
        let out = dir.run(&["lint", &format!("{kind}: example")], "");
        assert!(out.status.success(), "{out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("lint.unknown_type"));
    }
}

#[test]
fn doctor_reports_the_same_type_warning_for_unreleased_commits() {
    for pending in ["fet(ui): pending search", "fix: pending search"] {
        let dir = Directory::new();
        dir.git(&["init", "-q", "--template="]);
        dir.git(&["commit", "--allow-empty", "-qm", "fet: already shipped"]);
        dir.git(&["tag", "v1.0.0"]);
        dir.git(&["commit", "--allow-empty", "-qm", pending]);
        let lint = dir.run(&["lint", pending], "");
        let doctor = dir.run(&["doctor"], "");
        assert_eq!(
            doctor.status.code(),
            Some(i32::from(pending.starts_with("fet"))),
            "{doctor:?}"
        );
        let stderr = String::from_utf8_lossy(&doctor.stderr);
        assert!(!stderr.contains("already shipped"));
        if pending.starts_with("fet") {
            assert!(stderr.contains("commit: "), "{stderr}");
            for line in String::from_utf8_lossy(&lint.stderr).lines() {
                assert!(stderr.contains(line), "{stderr}");
            }
            assert_eq!(stderr.matches("lint.unknown_type").count(), 1);
        } else {
            assert!(stderr.is_empty(), "{stderr}");
        }
    }
}

#[test]
fn json_separates_policy_findings_from_execution_errors() {
    let dir = Directory::new();
    dir.git(&["init", "-q", "--template="]);
    for (config, message, code, status) in [
        (
            "lint-type-policy='error'",
            "fet: search",
            "lint.unknown_type",
            1,
        ),
        (
            "lint-type-policy='bad'",
            "fix: search",
            "config.invalid_document",
            2,
        ),
    ] {
        fs::write(dir.0.join("bumpthis.toml"), config).unwrap();
        let out = dir.run(&["lint", "--json", message], "");
        assert_eq!(out.status.code(), Some(status), "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["command"], "lint");
        if status == 1 {
            assert_eq!(json["ok"], true);
            assert_eq!(json["data"]["valid"], false);
            assert_eq!(json["data"]["findings"][0]["code"], code);
        } else {
            assert_eq!(json["ok"], false);
            assert_eq!(json["error"]["code"], code);
        }
    }
}
