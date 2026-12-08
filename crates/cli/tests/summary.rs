#![cfg(unix)]
mod support;

use std::{fs, os::unix::fs::PermissionsExt, process::Command};
use support::Repo;

#[test]
fn sends_only_previewed_entry_text_and_preserves_canonical_notes() {
    for endpoint in [
        "https://model.example/v1/chat/completions",
        "http://127.0.0.1:8080/v1/chat/completions",
    ] {
        let repo = Repo::new();
        repo.commit("feat(ui): add filters\n\nprivate commit body");
        repo.commit("chore: internal bookkeeping");
        let curl = repo.0.join("curl");
        fs::write(
            &curl,
            r#"#!/bin/sh
echo call >> calls
printf '%s\n' "$@" > argv
cat > request
printf '%s\n200' '{"choices":[{"message":{"content":"Filter <results> by [category]."}}]}'
"#,
        )
        .unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths(
            std::iter::once(repo.0.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let run = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_bumpthis"))
                .current_dir(&repo.0)
                .args(["changelog"])
                .args(args)
                .env("PATH", &path)
                .env("BUMPTHIS_LLM_ENDPOINT", endpoint)
                .env("BUMPTHIS_LLM_MODEL", "fixture")
                .env("BUMPTHIS_LLM_API_KEY", "fixture-key")
                .output()
                .unwrap()
        };
        let canonical = run(&[]);
        assert!(
            canonical.status.success(),
            "{}",
            String::from_utf8_lossy(&canonical.stderr)
        );
        assert!(!repo.0.join("calls").exists());
        fs::write(
            repo.0.join("pending.md"),
            String::from_utf8_lossy(&canonical.stdout).replace('\n', "\r\n"),
        )
        .unwrap();
        let generated = run(&["--summarize", "pending.md", "--json"]);
        assert!(
            generated.status.success(),
            "{}",
            String::from_utf8_lossy(&generated.stdout)
        );
        let data: serde_json::Value = serde_json::from_slice(&generated.stdout).unwrap();
        let ordinary: serde_json::Value = serde_json::from_slice(&run(&["--json"]).stdout).unwrap();
        assert_eq!(data["data"]["entries"], ordinary["data"]["entries"]);
        let canonical = String::from_utf8(canonical.stdout).unwrap();
        let marked = "\n> **Generated summary:** Filter \\<results\\> by \\[category\\].\n";
        assert_eq!(
            data["data"]["markdown"],
            canonical.replacen('\n', &format!("\n{marked}"), 1)
        );
        assert!(String::from_utf8_lossy(&generated.stderr).contains("- **ui:** add filters"));
        assert_eq!(fs::read_to_string(repo.0.join("calls")).unwrap(), "call\n");
        let argv = fs::read_to_string(repo.0.join("argv")).unwrap();
        assert!(argv.lines().any(|arg| arg == endpoint));
        assert!(!argv.contains("fixture-key"));
        let request = fs::read_to_string(repo.0.join("request")).unwrap();
        let encoded = request
            .lines()
            .find_map(|s| s.strip_prefix("data-binary = "))
            .unwrap();
        let body: String = serde_json::from_str(encoded).unwrap();
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["model"], "fixture");
        assert_eq!(body["messages"][1]["content"], "- **ui:** add filters\n");
        for excluded in [
            "private commit body",
            "internal bookkeeping",
            "fixture-key",
            &repo.git(&["rev-parse", "HEAD"]),
        ] {
            assert!(!body.to_string().contains(excluded));
        }
    }
}

#[test]
fn failure_returns_canonical_notes_and_only_calls_the_provider_for_current_entries() {
    for (mode, contacted) in [
        ("stale", false),
        ("missing-preview", false),
        ("insecure", false),
        ("empty", false),
        ("http-error", true),
        ("malformed", true),
        ("empty-content", true),
        ("transport", true),
        ("oversized-summary", true),
    ] {
        let repo = Repo::new();
        repo.commit(if mode == "empty" {
            "chore: clean up"
        } else {
            "fix: recover"
        });
        let canonical = repo.run("changelog", &[]).stdout;
        let preview = repo.0.join("pending.md");
        if mode != "missing-preview" {
            fs::write(
                &preview,
                if mode == "stale" {
                    b"old preview"
                } else {
                    &canonical[..]
                },
            )
            .unwrap();
        }
        let curl = repo.0.join("curl");
        fs::write(&curl, "#!/bin/sh\ntouch contacted\ncat >/dev/null\nprintf '%s' \"$ANSWER\"\nexit \"$STATUS\"\n").unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths(
            std::iter::once(repo.0.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let content = match mode {
            "empty-content" => " ".into(),
            "oversized-summary" => "a".repeat(1001),
            _ => "Example.".into(),
        };
        let response = serde_json::json!({"choices":[{"message":{"content":content}}]});
        let answer = match mode {
            "http-error" => format!("{response}\n401"),
            "malformed" => "invalid\n200".into(),
            _ => format!("{response}\n200"),
        };
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args(["changelog", "--summarize", "pending.md"])
            .env("PATH", path)
            .env(
                "BUMPTHIS_LLM_ENDPOINT",
                if mode == "insecure" {
                    "http://model.example/v1/chat/completions"
                } else {
                    "https://model.example/v1/chat/completions"
                },
            )
            .env("BUMPTHIS_LLM_MODEL", "fixture")
            .env_remove("BUMPTHIS_LLM_API_KEY")
            .env("ANSWER", answer)
            .env("STATUS", if mode == "transport" { "7" } else { "0" })
            .output()
            .unwrap();
        assert!(out.status.success(), "{mode}");
        assert_eq!(out.stdout, canonical, "{mode}");
        assert_eq!(repo.0.join("contacted").exists(), contacted, "{mode}");
        if mode != "empty" {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Warning:"),
                "{mode}"
            );
        }
    }
}
