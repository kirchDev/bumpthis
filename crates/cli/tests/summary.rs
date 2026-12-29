#![cfg(unix)]
mod support;

use serde_json::{Value, json};
use std::{ffi::OsString, fs, process::Command};
use support::Repo;

fn fake_curl(repo: &Repo) -> OsString {
    support::executable::write(
        &repo.0.join("curl"),
        r#"#!/bin/sh
echo call >> calls
printf '%s\n' "$@" > argv
cat > request
printf '%s' "$ANSWER"
exit "$STATUS"
"#,
    );
    std::env::join_paths(
        std::iter::once(repo.0.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap()
}

#[test]
fn sends_only_previewed_entry_text_and_preserves_canonical_notes() {
    let text = "Filter <results> by [category].";
    let message = json!({
        "id":"msg_1", "type":"message", "role":"assistant", "status":"completed",
        "content":[
            {"type":"output_text","text":"Filter <res","annotations":[]},
            {"type":"output_text","text":"ults> by [category].","annotations":[]}
        ]
    });
    let mut final_answer = message.clone();
    final_answer["phase"] = json!("final_answer");
    let custom = "https://model.example/private-path/generate";
    for (api, endpoint, answer) in [
        (
            None,
            "https://model.example/private-path/v1/chat/completions",
            json!({"choices":[{"finish_reason":"stop","message":{
                "content":text,"refusal":null,"tool_calls":null,"function_call":null
            }}]}),
        ),
        (
            Some("chat-completions"),
            "http://127.0.0.1:8080/v1/chat/completions",
            json!({"choices":[{"message":{"content":text,"tool_calls":[]}}]}),
        ),
        (
            Some("chat-completions"),
            custom,
            json!({"choices":[{"finish_reason":"eos","message":{"content":text}}]}),
        ),
        (
            Some("responses"),
            custom,
            json!({"id":"resp_1","object":"response","status":"completed",
                "error":null,"incomplete_details":null,"output":[
                    {"type":"reasoning","id":"rs_1","summary":[]},
                    {"type":"message","role":"assistant","status":"completed","phase":"commentary",
                        "content":[{"type":"output_text","text":"Working…","annotations":[]}]},
                    final_answer
                ]
            }),
        ),
        (
            Some("responses"),
            custom,
            json!({"status":"completed","output":[message]}),
        ),
    ] {
        let repo = Repo::new();
        repo.commit("feat(ui): add filters\n\nprivate commit body");
        repo.commit("chore: internal bookkeeping");
        let path = fake_curl(&repo);
        let run = |args: &[&str]| {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_bumpthis"));
            cmd.env_remove("BUMPTHIS_LLM_API");
            if let Some(api) = api {
                cmd.env("BUMPTHIS_LLM_API", api);
            }
            cmd.current_dir(&repo.0)
                .args(["changelog"])
                .args(args)
                .env("PATH", &path)
                .env("BUMPTHIS_LLM_ENDPOINT", endpoint)
                .env("BUMPTHIS_LLM_MODEL", "fixture")
                .env("BUMPTHIS_LLM_API_KEY", "fixture-key")
                .env("ANSWER", format!("{answer}\n200"))
                .env("STATUS", "0")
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
        let data: Value = serde_json::from_slice(&generated.stdout).unwrap();
        let ordinary: Value = serde_json::from_slice(&run(&["--json"]).stdout).unwrap();
        assert_eq!(data["data"]["entries"], ordinary["data"]["entries"]);
        let canonical = String::from_utf8(canonical.stdout).unwrap();
        let marked = "\n> **Generated summary:** Filter \\<results\\> by \\[category\\].\n";
        assert_eq!(
            data["data"]["markdown"],
            canonical.replacen('\n', &format!("\n{marked}"), 1)
        );
        let stderr = String::from_utf8_lossy(&generated.stderr);
        assert!(stderr.contains("- **ui:** add filters"));
        assert!(!stderr.contains("private-path") && !stderr.contains("fixture-key"));
        assert_eq!(fs::read_to_string(repo.0.join("calls")).unwrap(), "call\n");
        let argv = fs::read_to_string(repo.0.join("argv")).unwrap();
        assert!(!argv.contains(endpoint));
        assert!(!argv.contains("fixture-key"));
        let request = fs::read_to_string(repo.0.join("request")).unwrap();
        assert!(request.contains(&format!("url = \"{endpoint}\"")));
        let encoded = request
            .lines()
            .find_map(|s| s.strip_prefix("data-binary = "))
            .unwrap();
        let body: String = serde_json::from_str(encoded).unwrap();
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["model"], "fixture");
        let entries = "- **ui:** add filters\n";
        if api == Some("responses") {
            assert_eq!(body.as_object().unwrap().len(), 4);
            assert_eq!(body["store"], false);
            assert_eq!(body["input"], entries);
            let instructions = body["instructions"].as_str().unwrap();
            assert!(instructions.contains("Summarize") && !instructions.contains("add filters"));
        } else {
            assert!(body.get("store").is_none());
            assert_eq!(body["messages"][1]["content"], entries);
        }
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
fn responses_rejects_partial_or_ambiguous_output_without_retrying() {
    let repo = Repo::new();
    repo.commit("fix: recover");
    let canonical = repo.run("changelog", &[]).stdout;
    fs::write(repo.0.join("pending.md"), &canonical).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bumpthis"));
    cmd.current_dir(&repo.0)
        .args(["changelog", "--summarize", "pending.md"])
        .env("PATH", fake_curl(&repo))
        .env("BUMPTHIS_LLM_API", "responses")
        .env(
            "BUMPTHIS_LLM_ENDPOINT",
            "https://model.example/v1/responses",
        )
        .env("BUMPTHIS_LLM_MODEL", "fixture")
        .env_remove("BUMPTHIS_LLM_API_KEY")
        .env("STATUS", "0");

    let text = json!({"type":"output_text","text":"private text"});
    let message = json!({
        "type":"message","role":"assistant","status":"completed","phase":"final_answer",
        "content":[text]
    });
    let tool = json!({"type":"function_call","arguments":"private arguments"});
    let refusal = json!({"type":"refusal","refusal":"private refusal"});
    for (i, (pointer, value)) in [
        ("/status", json!("incomplete")),
        ("/status", json!("cancelled")),
        ("/status", Value::Null),
        ("/error", json!({"message":"private error"})),
        ("/incomplete_details", json!({"reason":"max_output_tokens"})),
        ("/output", json!([])),
        ("/output", json!([tool, message])),
        ("/output", json!([message, tool])),
        ("/output", json!([message, message])),
        ("/output/0/status", json!("incomplete")),
        ("/output/0/status", Value::Null),
        ("/output/0/phase", json!("commentary")),
        ("/output/0/phase", json!("unknown")),
        ("/output/0/role", json!("user")),
        ("/output/0/content", json!([text, refusal])),
        ("/output/0/content", json!([text, {"type":"output_text"}])),
        ("/output/0/content/0/text", json!("  ")),
        ("/output/0/content/0/text", json!("a".repeat(1001))),
    ]
    .into_iter()
    .enumerate()
    {
        let mut response = json!({
            "status":"completed","error":null,"incomplete_details":null,
            "output":[message],"output_text":"private SDK helper"
        });
        *response.pointer_mut(pointer).unwrap() = value;
        let answer = format!("{response}\n200");
        let out = cmd.env("ANSWER", answer).output().unwrap();
        assert!(out.status.success(), "{pointer}");
        assert_eq!(out.stdout, canonical, "{pointer}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("Warning:") && !stderr.contains("private"));
        let calls = fs::read_to_string(repo.0.join("calls")).unwrap();
        assert_eq!(calls.lines().count(), i + 1);
    }
}

#[test]
fn failure_returns_canonical_notes_and_only_calls_the_provider_for_current_entries() {
    for (mode, contacted) in [
        ("stale", false),
        ("missing-preview", false),
        ("insecure", false),
        ("empty", false),
        ("invalid-api", false),
        ("http-error", true),
        ("malformed", true),
        ("empty-content", true),
        ("transport", true),
        ("oversized-summary", true),
        ("length", true),
        ("content_filter", true),
        ("tool_calls", true),
        ("function_call", true),
        ("message-tool-calls", true),
        ("message-function-call", true),
        ("stop-with-tool-calls", true),
        ("eos-with-tool-calls", true),
        ("refusal", true),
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
        let path = fake_curl(&repo);
        let content = match mode {
            "empty-content" => " ".into(),
            "oversized-summary" => "a".repeat(1001),
            _ => "Example.".into(),
        };
        let mut response = json!({"choices":[{"message":{"content":content}}]});
        match mode {
            "length" | "content_filter" | "tool_calls" | "function_call" => {
                response["choices"][0]["finish_reason"] = mode.into();
            }
            "message-tool-calls" | "stop-with-tool-calls" | "eos-with-tool-calls" => {
                if let Some(reason) = mode.strip_suffix("-with-tool-calls") {
                    response["choices"][0]["finish_reason"] = reason.into();
                }
                response["choices"][0]["message"]["tool_calls"] = json!([
                    {"type":"function","function":{"name":"lookup","arguments":"private arguments"}}
                ]);
            }
            "message-function-call" => {
                response["choices"][0]["message"]["function_call"] =
                    json!({"name":"lookup","arguments":"private arguments"});
            }
            "refusal" => response["choices"][0]["message"]["refusal"] = "private refusal".into(),
            _ => {}
        }
        let answer = match mode {
            "http-error" => format!("{response}\n401"),
            "malformed" => "invalid\n200".into(),
            _ => format!("{response}\n200"),
        };
        let api = match mode {
            "invalid-api" => "private-value",
            "stale" | "missing-preview" | "insecure" | "empty" => "responses",
            _ => "chat-completions",
        };
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args(["changelog", "--summarize", "pending.md"])
            .env("PATH", path)
            .env("BUMPTHIS_LLM_API", api)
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
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("Example.") && !stderr.contains("private refusal"));
        assert!(!stderr.contains("private arguments"));
        assert_eq!(repo.0.join("calls").exists(), contacted, "{mode}");
        if mode == "invalid-api" {
            assert!(stderr.contains("BUMPTHIS_LLM_API to chat-completions or responses"));
            assert!(!stderr.contains("private-value"));
        }
        if mode != "empty" {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Warning:"),
                "{mode}"
            );
        }
    }
}
