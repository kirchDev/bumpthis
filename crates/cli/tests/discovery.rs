mod support;

use serde_json::Value;
use std::fs;
use support::Repo;

#[test]
fn explains_the_selected_manifest_and_tag_family() {
    for (tags, selected, version) in [
        (vec!["v1.2.3"], "v1.2.3", "1.2.3"),
        (vec!["1.2.4"], "1.2.4", "1.2.4"),
        (vec!["widget@2.0.0", "v9.0.0"], "widget@2.0.0", "2.0.0"),
        (
            vec!["widget-v3.0.0", "other@4.0.0"],
            "widget-v3.0.0",
            "3.0.0",
        ),
    ] {
        let repo = Repo::new();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.4.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: introduce widget");
        for tag in tags {
            repo.git(&["tag", tag]);
        }
        for cmd in ["explain", "doctor"] {
            for args in [vec![], vec!["--json"]] {
                let out = repo.run(cmd, &args);
                assert_eq!(
                    out.status.code(),
                    Some(i32::from(cmd == "doctor")),
                    "{out:?}"
                );
                let text = String::from_utf8(out.stdout).unwrap();
                for expected in ["package.json", "widget", "0.4.0", selected] {
                    assert!(text.contains(expected), "{cmd} missing {expected}: {text}");
                }
                if cmd == "explain" && !args.is_empty() {
                    let doc: Value = serde_json::from_str(&text).unwrap();
                    assert_eq!(doc["data"]["currentVersion"], version);
                }
            }
        }
    }
}

#[test]
fn competing_tag_families_require_an_explicit_template() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("package.json"),
        r#"{"name":"widget","version":"0.4.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: introduce widget");
    for tag in ["widget@2.1.0", "widget-v2.2.0"] {
        repo.git(&["tag", tag]);
    }
    for cmd in ["explain", "doctor"] {
        let out = repo.run(cmd, &["--json"]);
        assert!(!out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        for expected in ["widget@2.1.0", "widget-v2.2.0", "tag-template"] {
            assert!(text.contains(expected), "{text}");
        }
    }
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.widget]\npath='.'\ntag-template='{component}@{version}'\n",
    )
    .unwrap();
    let out = repo.run("explain", &["--json"]);
    assert!(out.status.success());
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["data"]["currentVersion"], "2.1.0");
    assert!(!doc["data"].to_string().contains("package.json"));
}

#[test]
fn explicit_release_settings_take_precedence_over_detected_manifests() {
    for (name, settings, expected) in [
        ("bumpthis.toml", "", "1.0.0"),
        (
            ".releaserc.json",
            r#"{"tagFormat":"release-${version}"}"#,
            "3.0.0",
        ),
        (
            "package.json",
            r#"{"name":"widget","version":"2.0.0","release":{"tagFormat":"release-${version}"}}"#,
            "3.0.0",
        ),
    ] {
        let repo = Repo::new();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"2.0.0"}"#,
        )
        .unwrap();
        fs::write(repo.0.join(name), settings).unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: introduce widget");
        for tag in ["v1.0.0", "widget-v2.0.0", "widget@2.1.0", "release-3.0.0"] {
            repo.git(&["tag", tag]);
        }
        let out = repo.run("explain", &["--json"]);
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["data"]["currentVersion"], expected);
        assert!(doc["data"].get("detection").is_none());
    }
}
