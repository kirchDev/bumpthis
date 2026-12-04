mod support;

use std::process::Command;
use support::Repo;

#[test]
fn release_pr_requires_opt_in_and_a_token_before_contacting_the_forge() {
    let repo = Repo::new();
    repo.commit("feat: first release");
    for (flags, code) in [
        (vec![], "release.opt_in"),
        (vec!["--write"], "release.forge"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args([
                "release-pr",
                "--json",
                "--target",
                "main",
                "--project",
                "org/repo",
            ])
            .args(flags)
            .env_remove("GITHUB_TOKEN")
            .env_remove("GH_TOKEN")
            .output()
            .unwrap();
        assert!(!out.status.success());
        let json = String::from_utf8(out.stdout).unwrap();
        assert!(json.contains(code), "{json}");
    }
}

#[cfg(unix)]
mod lifecycle {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn executable(repo: &Repo, name: &str, body: &str) {
        let path = repo.0.join("bin").join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn mock_forge(repo: &Repo) -> std::ffi::OsString {
        fs::create_dir(repo.0.join("bin")).unwrap();
        executable(
            repo,
            "git",
            r#"#!/bin/sh
root=${0%/bin/git}
export GIT_ALLOW_PROTOCOL=file
export PATH=${PATH#*:}
case " $* " in
  *" fetch "*) echo fetch >> "$root/fetches" ;;
  *" push "*)
    if [ -f "$root/racing-head" ]; then
      git -C "$root" update-ref refs/heads/bumpthis/release/main "$(cat "$root/racing-head")"
      mv "$root/racing-head" "$root/raced"
      git -C "$root" -c user.name=Tester -c user.email=test@example.invalid commit --allow-empty -qm "feat: racing change"
    fi ;;
esac
exec git -c "url.file://$root.insteadOf=https://github.com/org/repo.git" "$@"
"#,
        );
        executable(repo, "curl", include_str!("fixtures/release-pr-curl.sh"));
        std::env::join_paths(
            std::iter::once(repo.0.join("bin"))
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap()
    }

    fn release(repo: &Repo, path: &std::ffi::OsStr) -> std::process::Output {
        release_with(repo, path, &[])
    }

    fn release_with(repo: &Repo, path: &std::ffi::OsStr, extra: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args([
                "release-pr",
                "--project",
                "org/repo",
                "--target",
                "main",
                "--write",
                "--date",
                "2026-02-03",
            ])
            .args(extra)
            .env("PATH", path)
            .env("GITHUB_TOKEN", "fixture")
            .output()
            .unwrap()
    }

    #[test]
    fn refreshes_one_pull_from_committed_target_then_closes_it() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
        fs::write(repo.0.join("CHANGELOG.md"), "Earlier notes\n").unwrap();
        fs::write(repo.0.join("package-lock.json"), r#"{"name":"widget","version":"1.0.0","lockfileVersion":3,"packages":{"":{"name":"widget","version":"1.0.0"}}}"#).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: initial package");
        repo.git(&["tag", "v1.0.0"]);
        fs::write(repo.0.join("widget.txt"), "fix").unwrap();
        repo.git(&["add", "widget.txt"]);
        repo.commit("fix: first change");
        assert!(repo.run("release-pr", &["--help"]).status.success());

        let path = mock_forge(&repo);
        let run = || release(&repo, &path);
        let head = "bumpthis/release/main";
        fs::write(repo.0.join("fail-create"), "").unwrap();
        let interrupted = run();
        assert!(!interrupted.status.success());
        let first = repo.git(&["rev-parse", head]);
        for (requested, version) in [("", "1.0.1"), ("feat: second change", "1.1.0")] {
            if !requested.is_empty() {
                fs::write(repo.0.join("widget.txt"), requested).unwrap();
                repo.git(&["add", "widget.txt"]);
                repo.commit(requested);
            }
            for _ in 0..2 {
                let out = run();
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                let notes = repo.git(&["show", &format!("{head}:CHANGELOG.md")]);
                assert!(
                    notes.contains(&format!("{version} (2026-02-03)")),
                    "{notes}"
                );
                assert!(notes.ends_with("Earlier notes"));
                assert_eq!(notes.matches("first change").count(), 1);
                for file in ["package.json", "package-lock.json"] {
                    assert!(
                        repo.git(&["show", &format!("{head}:{file}")])
                            .contains(version)
                    );
                }
                assert_eq!(
                    repo.git(&["rev-parse", &format!("{head}^")]),
                    repo.git(&["rev-parse", "main"])
                );
            }
        }
        repo.commit("fix: concurrent refresh");
        fs::write(repo.0.join("racing-head"), &first).unwrap();
        let out = run();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(repo.0.join("raced").exists());
        assert_eq!(
            repo.git(&["rev-parse", &format!("{head}^")]),
            repo.git(&["rev-parse", "main"])
        );
        assert!(
            repo.git(&["show", &format!("{head}:CHANGELOG.md")])
                .contains("racing change")
        );

        let previous = repo.git(&["rev-parse", head]);
        repo.commit("fix: pending refresh");
        fs::write(repo.0.join("edited-title"), "").unwrap();
        let edited = run();
        assert!(!edited.status.success());
        assert!(
            String::from_utf8_lossy(&edited.stderr)
                .contains("manual edit to the managed pull request")
        );
        assert_eq!(repo.git(&["rev-parse", head]), previous);

        repo.git(&["update-ref", &format!("refs/heads/{head}"), "main"]);
        let manual = run();
        assert!(!manual.status.success());
        assert!(String::from_utf8_lossy(&manual.stderr).contains("manual edit"));
        assert_eq!(
            repo.git(&["rev-parse", head]),
            repo.git(&["rev-parse", "main"])
        );
        repo.git(&["update-ref", &format!("refs/heads/{head}"), &previous]);

        assert_eq!(
            fs::read_to_string(repo.0.join("creates")).unwrap(),
            "create\n"
        );
        repo.git(&["tag", "v1.1.0"]);
        let out = run();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(repo.0.join("closed").exists());
    }

    #[test]
    fn accepted_summary_is_frozen_in_the_release_commit_until_entries_change() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "package.json"]);
        repo.commit("feat: introduce filters");
        let preview = repo.run("changelog", &[]);
        let canonical = String::from_utf8(preview.stdout).unwrap();
        let marker = "\n> **Generated summary:** Filter the result list.\n";
        let accepted = canonical.replacen('\n', &format!("\n{marker}"), 1);
        fs::write(repo.0.join("accepted.md"), accepted).unwrap();

        let path = mock_forge(&repo);
        let location = "bumpthis/release/main:CHANGELOG.md";
        let options: &[&str] = &["--accept-summary", "accepted.md"];
        for args in [options, &[], &["--clear-summaries"], options] {
            let out = release_with(&repo, &path, args);
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let notes = repo.git(&["show", location]);
            assert_eq!(notes.contains(marker), args != ["--clear-summaries"]);
            assert!(notes.ends_with("## Features\n\n- introduce filters"));
        }
        let frozen = repo.git(&["rev-parse", "bumpthis/release/main"]);
        fs::write(repo.0.join("widget.txt"), "handle empty results").unwrap();
        repo.git(&["add", "widget.txt"]);
        repo.commit("fix: handle empty results");
        let stale = release_with(&repo, &path, options);
        assert!(!stale.status.success());
        assert_eq!(repo.git(&["rev-parse", "bumpthis/release/main"]), frozen);
        let refreshed = release(&repo, &path);
        assert!(
            refreshed.status.success(),
            "{}",
            String::from_utf8_lossy(&refreshed.stderr)
        );
        assert!(!repo.git(&["show", location]).contains(marker));
        assert!(
            repo.git(&["show", &format!("{frozen}:CHANGELOG.md")])
                .contains(marker)
        );
    }

    #[test]
    fn refresh_waits_for_the_forge_to_report_the_published_head() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "package.json"]);
        repo.commit("feat: introduce widget");
        let path = mock_forge(&repo);
        let run = || release(&repo, &path);
        let first = run();
        assert!(
            first.status.success(),
            "{}",
            String::from_utf8_lossy(&first.stderr)
        );
        let head = "bumpthis/release/main";
        fs::write(repo.0.join("lag-from"), repo.git(&["rev-parse", head])).unwrap();
        // A refresh first sees lag after the push. Subsequent invocations see it on entry.
        for (target_change, stale_reads, times_out) in [
            (Some("fix: refresh widget"), 4, false),
            (None, 4, false),
            (None, 99, true),
        ] {
            if let Some(message) = target_change {
                repo.commit(message);
            }
            fs::write(repo.0.join("stale-reads"), stale_reads.to_string()).unwrap();
            fs::write(repo.0.join("fetches"), "").unwrap();
            let out = run();
            let stderr = String::from_utf8_lossy(&out.stderr);
            if times_out {
                assert!(!out.status.success());
                assert!(stderr.contains("release.forge_head_lag"), "{stderr}");
            } else {
                assert!(out.status.success(), "{stderr}");
                assert_eq!(
                    String::from_utf8_lossy(&out.stdout).trim(),
                    "Release pull request #17 is open."
                );
            }
            assert_eq!(
                fs::read_to_string(repo.0.join("fetches")).unwrap(),
                "fetch\n"
            );
        }
        assert_eq!(
            fs::read_to_string(repo.0.join("creates")).unwrap(),
            "create\n"
        );
    }

    #[test]
    fn component_changelogs_require_explicit_shared_aggregation() {
        for mode in ["defaults", "shared", "missing-rule"] {
            let repo = Repo::init(&["-b", "main"]);
            let mut config = String::new();
            if mode == "shared" {
                config.push_str("changelog-aggregation = 'by-component'\n");
            }
            if mode != "defaults" {
                config.push_str("[changelog-files]\napi = 'docs/NEWS.md'\nweb = 'docs/NEWS.md'\n");
            }
            for name in ["web", "api"] {
                config.push_str(&format!("[components.{name}]\npath = '{name}'\n"));
                fs::create_dir(repo.0.join(name)).unwrap();
                fs::write(
                    repo.0.join(name).join("package.json"),
                    format!(r#"{{"name":"{name}","version":"0.0.0"}}"#),
                )
                .unwrap();
            }
            fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
            repo.git(&["add", "."]);
            repo.commit("feat: introduce packages");
            let path = mock_forge(&repo);
            let out = release(&repo, &path);
            if mode == "missing-rule" {
                assert!(!out.status.success());
                assert!(String::from_utf8_lossy(&out.stderr).contains("explicit aggregation"));
                assert!(repo.git(&["branch", "--list", "bumpthis/*"]).is_empty());
                continue;
            }
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let head = "bumpthis/release/main";
            for name in ["api", "web"] {
                assert!(
                    repo.git(&["show", &format!("{head}:{name}/package.json")])
                        .contains("0.1.0")
                );
                if mode == "defaults" {
                    assert!(
                        repo.git(&["show", &format!("{head}:{name}/CHANGELOG.md")])
                            .contains("introduce packages")
                    );
                }
            }
            if mode == "shared" {
                let news = repo.git(&["show", &format!("{head}:docs/NEWS.md")]);
                assert!(news.find("# api 0.1.0").unwrap() < news.find("# web 0.1.0").unwrap());
            }
        }
    }
}
