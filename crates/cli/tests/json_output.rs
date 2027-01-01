mod support;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};
use support::Repo;

fn schema() -> jsonschema::Validator {
    let schema = serde_json::from_str(include_str!("../schema/output-v1.json")).unwrap();
    jsonschema::validator_for(&schema).unwrap()
}

#[test]
fn created_changeset_validates_against_schema_v1() {
    let repo = Repo::new();
    let out = repo.run(
        "changeset",
        &[
            "first",
            "--component",
            ".:patch",
            "--text",
            "hello",
            "--json",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["data"]["path"], ".changeset/first.md");
    schema().validate(&doc).unwrap();
}

#[test]
fn cli_output_validates_against_schema_v1() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\npath='api'\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure component");
    repo.git(&["tag", "api-v2.1.0"]);
    let validator = schema();
    let run = |args: &[&str], status, command, ok: bool, input: Option<Value>| {
        let out = if let Some(input) = input {
            let mut child = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
                .current_dir(&repo.0)
                .args(args)
                .arg("--json")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.to_string().as_bytes())
                .unwrap();
            child.wait_with_output().unwrap()
        } else {
            repo.run("--json", args)
        };
        assert_eq!(out.status.code(), Some(status), "{args:?} {out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["command"], command);
        assert_eq!(doc["ok"], ok);
        validator.validate(&doc).unwrap();
        doc["data"].clone()
    };
    for args in [&[][..], &["--version"], &["help", "next"]] {
        run(args, 0, "bumpthis", true, None);
    }
    for command in ["changelog", "components", "explain", "doctor"] {
        run(&[command], 0, command, true, None);
    }
    run(&["plugin", "list"], 0, "plugin", true, None);
    let preview = run(
        &["publish-preview", "snapshot"],
        0,
        "publish-preview",
        true,
        None,
    );
    assert_eq!(preview["versions"], json!({}));
    let next = run(&["next"], 0, "next", true, None);
    assert_eq!(next["currentVersion"], "2.1.0");
    assert_eq!(next["pending"], false);
    assert_eq!(next["nextVersion"], Value::Null);
    assert_eq!(next["bump"], "none");
    run(&["lint", "fix: search"], 0, "lint", true, None);
    run(&["lint", "bad message"], 1, "lint", true, None);
    run(&["doctor", "--path", "missing"], 2, "doctor", false, None);
    run(&["next", "--component", "missing"], 2, "next", false, None);
    let blocked = run(
        &[
            "release",
            "--pr",
            "1",
            "--target",
            "main",
            "--project",
            "invalid",
            "--dry-run",
        ],
        2,
        "release-plan",
        true,
        None,
    );
    assert_eq!(blocked["steps"][0]["state"], "blocked");
    run(&["--unknown"], 2, "bumpthis", false, None);
    for (message, path, status, expected) in [
        (
            "feat: add search",
            "api/new",
            0,
            json!([{"name":"api","beforeNextVersion":null,"afterNextVersion":"2.2.0","bump":"minor"}]),
        ),
        ("fix: guide", "docs/guide", 0, json!([])),
        ("bad title", "api/new", 2, Value::Null),
    ] {
        let data = run(
            &["impact"],
            status,
            "impact",
            status == 0,
            Some(json!({"message":message,"paths":[path]})),
        );
        assert_eq!(data["components"], expected);
    }
    assert!(repo.git(&["status", "--porcelain"]).is_empty());
    let standalone = Repo::new();
    fs::remove_dir_all(standalone.0.join(".git")).unwrap();
    let path = &standalone.0;
    let lint = run(
        &[
            "lint",
            "--path",
            path.to_str().unwrap(),
            "feat!: replace API",
        ],
        0,
        "lint",
        true,
        None,
    );
    assert_eq!(lint["preOneBump"], "minor");
    assert_eq!(lint["stableBump"], "major");

    fs::create_dir(repo.0.join("api")).unwrap();
    fs::write(repo.0.join("api/file"), "feature").unwrap();
    repo.git(&["add", "api"]);
    repo.commit("feat: add endpoint");
    for command in ["next", "explain", "changelog"] {
        let data = run(&[command], 0, command, true, None);
        assert_eq!(data["nextVersion"], "2.2.0");
        if command == "explain" {
            assert_eq!(data["commits"].as_array().unwrap().len(), 1);
            assert_eq!(data["decidingCommit"], data["commits"][0]["id"]);
        }
    }
    fs::write(repo.0.join("api/file"), "update").unwrap();
    repo.git(&["add", "api"]);
    repo.commit("fet: update endpoint");
    for data in [
        run(&["lint", "fet: update endpoint"], 0, "lint", true, None),
        run(&["doctor"], 1, "doctor", true, None),
    ] {
        assert_eq!(data["findings"].as_array().unwrap().len(), 1);
        assert_eq!(data["findings"][0]["code"], "lint.unknown_type");
    }
    fs::write(
        repo.0.join("package.json"),
        r#"{"name":"api","version":"1.0.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "package.json"]);
    repo.commit("chore: add package manifest");
    assert_eq!(
        run(
            &["update-versions", "package.json=2.0.0"],
            0,
            "update-versions",
            true,
            None
        )["files"],
        json!(["package.json"])
    );
    run(&["init"], 2, "init", false, None);
    let init = run(&["init", "--overwrite"], 0, "init", true, None);
    let path = repo.0.join("bumpthis.toml");
    assert_eq!(init["path"], path.to_str().unwrap());
    assert_eq!(init["contents"], fs::read_to_string(path).unwrap());
}

#[test]
fn schema_distinguishes_completion_failure_and_prediction_states() {
    let validator = schema();
    let doc = json!({"schemaVersion":1,"command":"next","ok":true,"extra":true,"data":{"currentVersion":"1.0.0","nextVersion":"1.1.0","pending":true,"bump":"minor","extra":true}});
    validator.validate(&doc).unwrap();
    for (pointer, value) in [
        ("/schemaVersion", json!(2)),
        ("/ok", json!(false)),
        ("/data/bump", json!("other")),
        ("/data/pending", json!(false)),
        ("/data/nextVersion", Value::Null),
        (
            "/data",
            json!({"pending":false,"nextVersion":null,"bump":"none"}),
        ),
    ] {
        let mut invalid = doc.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        assert!(!validator.is_valid(&invalid), "{invalid}");
    }
    let mut invalid = doc;
    invalid["error"] = json!({});
    assert!(!validator.is_valid(&invalid));
    assert!(!validator.is_valid(
        &json!({"schemaVersion":1,"command":"next","ok":false,"error":{"code":"example"}})
    ));
}

#[test]
fn update_query_and_replacement_are_distinct_v1_documents() {
    let schema = schema();
    let mut doc = json!({"schemaVersion":1,"command":"self-update","ok":true,"data":{"currentVersion":"0.16.0","latestVersion":"0.17.0","updateAvailable":true}});
    schema.validate(&doc).unwrap();
    doc["data"]["status"] = json!("updated");
    assert!(!schema.is_valid(&doc));
    doc["data"] = json!({"currentVersion":"0.16.0","status":"updated"});
    schema.validate(&doc).unwrap();
    doc["data"]["status"] = json!("unknown");
    assert!(!schema.is_valid(&doc));
}
