#[path = "support/forge.rs"]
mod forge;
mod support;

use std::{
    ffi::OsStr,
    fs,
    io::{BufRead, BufReader, Write},
    process::{Child, Output, Stdio},
};
use support::Repo;

fn pending() -> Repo {
    let repo = Repo::init(&["-b", "main"]);
    fs::write(repo.0.join("bumpthis.toml"), "[components.widget]\n").unwrap();
    fs::create_dir(repo.0.join("widget")).unwrap();
    fs::write(
        repo.0.join("widget/package.json"),
        r#"{"name":"widget","version":"1.0.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "widget-v1.0.0"]);
    fs::write(repo.0.join("widget/file"), "change").unwrap();
    repo.git(&["add", "widget"]);
    repo.commit("fix: restore search");
    repo
}

fn start(repo: &Repo, path: &OsStr, args: &[&str]) -> Child {
    forge::cli(repo)
        .current_dir(&repo.0)
        .env("PATH", path)
        .env("GITHUB_TOKEN", "fixture")
        .args(["tui", "--project", "org/repo", "--target", "main"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn tui(repo: &Repo, path: &OsStr, args: &[&str], input: &[u8]) -> Output {
    let mut child = start(repo, path, args);
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn previews_each_component_and_commit_without_writing_on_cancel() {
    let repo = pending();
    let path = forge::mock_forge(&repo);
    for input in ["", "\n", "no\n", "yesterday\n"] {
        let out = tui(&repo, &path, &[], input.as_bytes());
        assert!(out.status.success(), "{out:?}");
        let screen = String::from_utf8(out.stdout).unwrap();
        for detail in [
            "widget",
            "1.0.1",
            "fix: restore search",
            "patch",
            "release pull request",
        ] {
            assert!(screen.contains(detail), "{screen}");
        }
        assert!(!repo.0.join("creates").exists());
        assert_eq!(repo.git(&["branch", "--list", "bumpthis/release/*"]), "");
    }
}

fn merged() -> (Repo, std::ffi::OsString, serde_json::Value) {
    merged_with("[publish]\nwidget = 'npm'")
}

fn merged_with(settings: &str) -> (Repo, std::ffi::OsString, serde_json::Value) {
    let repo = pending();
    let path = forge::mock_forge(&repo);
    fs::write(
        repo.0.join("bumpthis.toml"),
        format!("{settings}\n[components.widget]\n"),
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure package registry");
    forge::executable(&repo, "npm", "#!/bin/sh\nexit 99\n");
    let managed = "bumpthis/release/main";
    let created = tui(&repo, &path, &[], b"yes\n");
    assert!(created.status.success(), "{created:?}");
    assert!(repo.0.join("creates").exists());
    assert_eq!(repo.git(&["tag", "--list", "widget-v1.0.1"]), "");
    let head = repo.git(&["rev-parse", managed]);
    repo.git(&["merge", "--no-ff", "-m", "Merge release", managed]);
    let integrated = repo.git(&["rev-parse", "HEAD"]);
    let pull = serde_json::json!({
        "number": 17, "state": "closed", "merged_at": "2026-02-03T00:00:00Z",
        "title":"chore: release main", "body":"Managed by bumpthis for main.",
        "merge_commit_sha": integrated,
        "head": {"ref":managed, "sha":head, "repo":{"full_name":"org/repo"}},
        "base": {"ref":"main","repo":{"full_name":"org/repo"}}
    });
    forge::release_api(&repo);
    fs::write(repo.0.join("pull.json"), pull.to_string()).unwrap();
    (repo, path, pull)
}

#[test]
fn interactive_publication_updates_integration_branches_only_after_the_complete_release() {
    for packages in ["[publish]\nwidget = 'npm'", ""] {
        let settings = format!(
            "fast-forward-integration-branches = true\nintegration-branches = ['dev']\nclose-released-issues = false\n{packages}"
        );
        let (repo, path, pull) = merged_with(&settings);
        let before = repo.git(&["rev-parse", "main^1"]);
        repo.git(&["branch", "dev", &before]);
        let cancel = tui(&repo, &path, &["--pr", "17"], b"no\n");
        assert!(cancel.status.success(), "{cancel:?}");
        assert_eq!(repo.git(&["rev-parse", "dev"]), before);
        let out = tui(&repo, &path, &["--pr", "17"], b"yes\n");
        assert!(out.status.success(), "{out:?}");
        let after = repo.git(&["rev-parse", "dev"]);
        if packages.is_empty() {
            assert_eq!(after, pull["merge_commit_sha"]);
        } else {
            assert_eq!(after, before);
            assert!(!repo.0.join("dev-read").exists());
        }
    }
}

#[test]
fn read_only_access_is_rejected_before_publication_is_offered() {
    let (repo, path, _) = merged();
    fs::write(repo.0.join("read-only"), "").unwrap();
    let out = tui(&repo, &path, &["--pr", "17"], b"");
    let screen = String::from_utf8_lossy(&out.stdout);
    assert!(
        !screen.contains("Publish these tags and releases?"),
        "{screen}"
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ReleaseCreate"));
    assert!(!repo.0.join("writes").exists());
}

#[test]
fn verified_merge_needs_its_own_confirmation_for_the_listed_tags_and_releases() {
    let (repo, path, mut pull) = merged();
    let integrated = repo.git(&["rev-parse", "HEAD"]);
    for (state, input, success, released) in [
        ("open", "yes\n", false, false),
        ("closed", "no\n", true, false),
        ("closed", "", true, false),
        ("closed", "yes\n", true, true),
    ] {
        pull["state"] = state.into();
        fs::write(repo.0.join("pull.json"), pull.to_string()).unwrap();
        let out = tui(&repo, &path, &["--pr", "17"], input.as_bytes());
        assert_eq!(out.status.success(), success, "{out:?}");
        if success {
            let screen = String::from_utf8(out.stdout).unwrap();
            for text in ["widget-v1.0.1", "tags and releases", &integrated] {
                assert!(screen.contains(text), "{screen}");
            }
        }
        assert_eq!(repo.0.join("writes").exists(), released);
        assert_eq!(repo.0.join("release-widget-v1.0.1").exists(), released);
    }
    assert_eq!(
        repo.git(&["rev-parse", "widget-v1.0.1^{commit}"]),
        integrated
    );
}

fn at_prompt(child: &mut Child) -> String {
    let mut screen = String::new();
    let mut out = BufReader::new(child.stdout.as_mut().unwrap());
    loop {
        assert_ne!(
            out.read_line(&mut screen).unwrap(),
            0,
            "ended before prompting: {screen}"
        );
        if screen.ends_with("to cancel.\n") {
            return screen;
        }
    }
}

#[test]
fn refresh_cannot_use_an_approval_for_an_earlier_revision_or_version() {
    for tag_only in [false, true] {
        let repo = pending();
        let path = forge::mock_forge(&repo);
        let created = tui(&repo, &path, &[], b"yes\n");
        assert!(created.status.success(), "{created:?}");
        let managed = "bumpthis/release/main";
        let earlier = repo.git(&["rev-parse", managed]);
        let mut child = start(&repo, &path, &[]);
        let screen = at_prompt(&mut child);
        assert!(
            screen.contains("Refresh release pull request #17"),
            "{screen}"
        );
        if tag_only {
            repo.git(&["tag", "widget-v2.0.0", "HEAD^"]);
        } else {
            // Same versions, different target revision.
            repo.commit("chore: update docs");
        }
        child.stdin.as_mut().unwrap().write_all(b"yes\n").unwrap();
        let updated = at_prompt(&mut child);
        let version = if tag_only { "2.0.1" } else { "1.0.1" };
        assert!(updated.contains(version), "{updated}");
        assert!(updated.contains(&repo.git(&["rev-parse", "main"])));
        drop(child.stdin.take());
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(repo.git(&["rev-parse", managed]), earlier);
        assert!(!repo.0.join("writes").exists());
    }
}

#[test]
fn interactive_mode_reports_json_argument_errors_before_contacting_the_forge() {
    let repo = Repo::new();
    let out = repo.run("tui", &["--json", "--target", "main"]);
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(!out.status.success());
    assert_eq!(doc["error"]["code"], "tui.interactive");
}

#[test]
fn refreshing_a_closed_pull_requires_confirmation_to_create_its_replacement() {
    let repo = pending();
    let path = forge::mock_forge(&repo);
    assert!(tui(&repo, &path, &[], b"yes\n").status.success());
    let previous = repo.git(&["rev-parse", "bumpthis/release/main"]);
    repo.commit("chore: update docs");
    let mut child = start(&repo, &path, &[]);
    assert!(at_prompt(&mut child).contains("Refresh release pull request #17"));
    fs::write(repo.0.join("closed"), "").unwrap();
    child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("Create the release pull request?"));
    assert_eq!(repo.git(&["rev-parse", "bumpthis/release/main"]), previous);
}

#[test]
fn inspecting_a_component_shows_its_commits_including_changes_with_no_bump() {
    let repo = pending();
    fs::write(repo.0.join("widget/guide"), "usage").unwrap();
    repo.git(&["add", "widget"]);
    repo.commit("docs: describe search");
    let path = forge::mock_forge(&repo);
    let out = tui(&repo, &path, &[], b"1\nno\n");
    assert!(out.status.success(), "{out:?}");
    let screen = String::from_utf8_lossy(&out.stdout);
    assert!(screen.contains("Commits for widget"), "{screen}");
    for (subject, effect) in [
        ("fix: restore search", "patch"),
        ("docs: describe search", "none"),
    ] {
        assert!(
            screen
                .lines()
                .any(|line| line.contains(subject) && line.contains(effect)),
            "{screen}"
        );
    }
    assert!(!repo.0.join("creates").exists());
}

#[test]
fn changed_merge_revision_requires_fresh_approval_even_for_the_same_tags() {
    let (repo, path, mut pull) = merged();
    let mut child = start(&repo, &path, &["--pr", "17"]);
    let shown = at_prompt(&mut child);
    assert!(shown.contains(pull["merge_commit_sha"].as_str().unwrap()));
    repo.git(&[
        "commit",
        "--amend",
        "-qm",
        "Merge the same prepared changes",
    ]);
    let updated = repo.git(&["rev-parse", "HEAD"]);
    pull["merge_commit_sha"] = updated.clone().into();
    fs::write(repo.0.join("pull.json"), pull.to_string()).unwrap();
    child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let screen = String::from_utf8_lossy(&out.stdout);
    assert!(
        screen.contains(&updated) && screen.contains("Publish these tags and releases?"),
        "{screen}"
    );
    assert!(!repo.0.join("writes").exists());
}

#[test]
fn lists_multiple_releases_and_allows_inspection_even_without_editable_manifests() {
    let repo = pending();
    let path = forge::mock_forge(&repo);
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.tool]\n[components.widget]\n",
    )
    .unwrap();
    fs::create_dir(repo.0.join("tool")).unwrap();
    fs::write(
        repo.0.join("tool/package.json"),
        r#"{"name":"tool","version":"0.0.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml", "tool"]);
    repo.commit("feat: add tool");
    for editable in [true, false] {
        if !editable {
            repo.git(&["rm", "widget/package.json"]);
            repo.commit("chore: retire manifest");
        }
        let out = tui(&repo, &path, &[], b"1\n2\n\n");
        assert!(out.status.success(), "{out:?}");
        let screen = String::from_utf8_lossy(&out.stdout);
        for text in [
            "1. tool",
            "2. widget",
            "Commits for tool",
            "Commits for widget",
        ] {
            assert!(screen.contains(text), "{screen}");
        }
        if !editable {
            let refused = tui(&repo, &path, &[], b"yes\n");
            assert!(!refused.status.success());
            assert!(String::from_utf8_lossy(&refused.stderr).contains("manifest.invalid"));
        }
        assert!(!repo.0.join("creates").exists());
    }
}

#[test]
fn an_empty_plan_never_confirms_or_closes_an_existing_pull() {
    let repo = pending();
    let path = forge::mock_forge(&repo);
    assert!(tui(&repo, &path, &[], b"yes\n").status.success());
    let previous = repo.git(&["rev-parse", "bumpthis/release/main"]);
    repo.git(&["tag", "widget-v1.0.1"]);
    let out = tui(&repo, &path, &[], b"yes\n");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "No release pending."
    );
    assert!(!repo.0.join("closed").exists());
    assert_eq!(repo.git(&["rev-parse", "bumpthis/release/main"]), previous);
}

#[cfg(unix)]
#[test]
fn update_notices_are_interactive_cached_and_best_effort() {
    let repo = pending();
    let path = forge::mock_forge(&repo);
    let output = std::process::Command::new("python3")
        .args([
            "-c",
            include_str!("fixtures/update-notice.py"),
            env!("CARGO_BIN_EXE_bumpthis"),
        ])
        .current_dir(&repo.0)
        .env("PATH", path)
        .env("GITHUB_TOKEN", "fixture")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!repo.0.join("creates").exists());
}
