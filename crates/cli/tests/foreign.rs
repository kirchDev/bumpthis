mod support;

use std::fs;
use support::Repo;

#[test]
fn semantic_release_sources_select_the_release_tag() {
    for (name, contents) in [
        (".releaserc.json", r#"{"tagFormat":"rel-${version}"}"#),
        (".releaserc", "tagFormat: rel-${version}"),
        (".releaserc.yaml", "tagFormat: rel-${version}"),
        (".releaserc.yml", "tagFormat: rel-${version}"),
        (
            "package.json",
            r#"{"name":"demo","release":{"tagFormat":"rel-${version}"}}"#,
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join(name), contents).unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: start");
        let first = repo.run("next", &[]);
        assert!(first.status.success(), "{name}: {first:?}");
        assert_eq!(
            String::from_utf8_lossy(&first.stdout).trim_end(),
            "1.0.0 (minor)",
            "{name}"
        );
        repo.git(&["tag", "rel-2.3.4"]);
        repo.commit("fix: adjust");
        for (command, expected) in [
            ("next", "2.3.5 (patch)"),
            ("components", ".  2.3.4 -> 2.3.5 (patch)"),
        ] {
            let out = repo.run(command, &[]);
            assert!(out.status.success(), "{name}: {out:?}");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim_end(),
                expected,
                "{name}"
            );
        }
    }
}

#[test]
fn release_please_maps_package_roots_tag_formats_and_pre_one_overrides() {
    let repo = Repo::new();
    fs::write(repo.0.join("release-please-config.json"), r#"{
        "release-type":"simple", "bump-minor-pre-major":true, "include-v-in-tag":false,
        "packages":{
            "packages/api":{"component":"service","tag-separator":"/","bump-patch-for-minor-pre-major":true},
            "ui":{"component":"client","include-component-in-tag":false}
        }
    }"#).unwrap();
    fs::write(
        repo.0.join(".release-please-manifest.json"),
        r#"{"packages/api":"9.9.9","ui":"8.8.8"}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "service/0.3.2"]);
    repo.git(&["tag", "0.4.0"]);
    for (path, message) in [
        ("packages/api", "feat: add endpoint"),
        ("ui", "fix!: replace interface"),
    ] {
        fs::create_dir_all(repo.0.join(path)).unwrap();
        fs::write(repo.0.join(path).join("change"), "changed").unwrap();
        repo.git(&["add", path]);
        repo.commit(message);
    }
    for (args, expected) in [
        (vec!["next", "--component", "service"], "0.3.3 (patch)"),
        (vec!["next", "--component", "client"], "0.5.0 (minor)"),
        (
            vec!["components"],
            "client  0.4.0 -> 0.5.0 (minor)\nservice  0.3.2 -> 0.3.3 (patch)",
        ),
    ] {
        let out = repo.run(args[0], &args[1..]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), expected);
    }
}

#[test]
fn competing_sources_need_an_explicit_choice_and_native_config_wins() {
    let repo = Repo::new();
    for (name, contents) in [
        (".releaserc", "tagFormat: rc-${version}"),
        (
            "package.json",
            r#"{"release":{"tagFormat":"pkg-${version}"}}"#,
        ),
        ("release-please-config.json", r#"{"packages":{".":{}}}"#),
        (".release-please-manifest.json", r#"{".":"20.0.0"}"#),
    ] {
        fs::write(repo.0.join(name), contents).unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["v1.0.0", "rc-2.0.0", "pkg-3.0.0"] {
        repo.git(&["tag", tag]);
    }
    fs::write(repo.0.join("file"), "change").unwrap();
    repo.git(&["add", "file"]);
    repo.commit("fix: adjust");
    for command in ["next", "components"] {
        let out = repo.run(command, &[]);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{out:?}");
        for name in [
            ".releaserc",
            "release-please-config.json",
            "package.json",
            "--config-source",
        ] {
            assert!(error.contains(name), "{error}");
        }
        for (name, expected) in [
            (".releaserc", "2.0.1"),
            ("package.json", "3.0.1"),
            ("release-please-config.json", "1.0.1"),
        ] {
            let out = repo.run(command, &["--config-source", name]);
            assert!(
                out.status.success() && String::from_utf8_lossy(&out.stdout).contains(expected),
                "{out:?}"
            );
        }
        let out = repo.run(command, &["--config-source", ".releaserc.yaml"]);
        assert!(!out.status.success(), "{out:?}");
    }
    fs::write(
        repo.0.join("bumpthis.toml"),
        "tag-template = 'pkg-{version}'",
    )
    .unwrap();
    fs::write(repo.0.join(".releaserc"), "broken: [").unwrap();
    let out = repo.run("next", &[]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        "3.0.1 (patch)"
    );
}

#[test]
fn unmapped_settings_report_their_source_and_effect_on_prediction() {
    for (name, contents, succeeds, keys) in [
        (
            ".releaserc.json",
            r#"{"branches":["main"],"plugins":["@semantic-release/commit-analyzer","@semantic-release/release-notes-generator","@semantic-release/github"]}"#,
            true,
            vec!["branches", "plugins"],
        ),
        (".releaserc", "branches: [main]", true, vec!["branches"]),
        (
            ".releaserc",
            "branches: [{name: main}, {name: next, channel: next}]",
            true,
            vec!["branches"],
        ),
        (
            ".releaserc",
            "branches: [main, {name: beta, prerelease: true}]",
            false,
            vec!["branches"],
        ),
        (
            ".releaserc",
            "branches: [{name: stable, range: 1.x}]",
            false,
            vec!["branches"],
        ),
        (
            ".releaserc.json",
            r#"{"plugins":[["@semantic-release/commit-analyzer",{"releaseRules":[{"type":"docs","release":"major"}]}]]}"#,
            false,
            vec!["plugins", "@semantic-release/commit-analyzer"],
        ),
        (
            ".releaserc",
            "plugins: [custom-analyzer]",
            false,
            vec!["plugins", "custom-analyzer"],
        ),
        (
            ".releaserc",
            "dryRun: true\nrepositoryUrl: example",
            true,
            vec!["dryRun", "repositoryUrl"],
        ),
        (
            "release-please-config.json",
            r#"{"changelog-path":"NEWS.md","packages":{".":{}}}"#,
            true,
            vec!["changelog-path"],
        ),
        (
            ".releaserc",
            "plugins: [custom-analyzer]\nextends: ./rules.cjs\ndryRun: true",
            false,
            vec!["custom-analyzer", "extends", "dryRun"],
        ),
        (
            "release-please-config.json",
            r#"{"plugins":[{"type":"linked-versions"}],"packages":{".":{"mystery":42}}}"#,
            false,
            vec!["linked-versions", "packages[.].mystery"],
        ),
        (
            "release.config.cjs",
            "require('fs').writeFileSync('executed','yes')",
            false,
            vec!["executable"],
        ),
        (
            ".releaserc.js",
            "throw Error('executed')",
            false,
            vec!["executable"],
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join(name), contents).unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: start");
        for command in ["next", "components"] {
            let out = repo.run(command, &[]);
            assert_eq!(out.status.success(), succeeds, "{out:?}");
            let diagnostic = String::from_utf8_lossy(&out.stderr);
            for part in std::iter::once(name).chain(keys.iter().copied()) {
                assert!(diagnostic.contains(part), "{part}: {diagnostic}");
            }
            if !succeeds {
                assert!(out.stdout.is_empty());
            }
        }
        assert!(!repo.0.join("executed").exists());
    }
}

#[test]
fn a_package_local_unsupported_rule_blocks_only_affected_predictions() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("release-please-config.json"),
        r#"{"packages":{"one":{},"two":{"release-as":"2.2.2"}}}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for (command, args, ok) in [
        ("next", vec!["--component", "one"], true),
        ("next", vec!["--component", "two"], false),
        ("components", vec![], false),
    ] {
        let out = repo.run(command, &args);
        assert_eq!(out.status.success(), ok, "{out:?}");
        if !ok {
            assert!(String::from_utf8_lossy(&out.stderr).contains("release-as"));
        }
    }
}

#[test]
fn dynamic_tag_templates_cannot_silently_select_a_first_release() {
    for template in [
        "<%= branch %>-${version}",
        "${branch}-${version}",
        "rel-{version}",
    ] {
        let repo = Repo::new();
        fs::write(
            repo.0.join(".releaserc.json"),
            serde_json::json!({"tagFormat": template}).to_string(),
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: start");
        let out = repo.run("next", &["--json"]);
        assert!(!out.status.success(), "{template}: {out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["error"]["location"]["value"], ".releaserc.json");
        assert!(
            doc["error"]["message"]
                .as_str()
                .unwrap()
                .contains("tagFormat")
        );
    }
}

#[test]
fn prediction_blockers_still_allow_title_lint_and_a_doctor_report() {
    for (name, contents) in [
        (".releaserc", "plugins: [custom-analyzer]"),
        (
            "release-please-config.json",
            r#"{"packages":{"one":{},"two":{}},"plugins":[{"type":"linked-versions"}]}"#,
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join(name), contents).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        let lint = repo.run("lint", &["feat(cli): add x", "--json"]);
        assert!(lint.status.success(), "{name}: {lint:?}");
        let doc: serde_json::Value = serde_json::from_slice(&lint.stdout).unwrap();
        assert_eq!(doc["data"]["valid"], true);
        assert!(String::from_utf8_lossy(&lint.stderr).contains("plugins"));
        let doctor = repo.run("doctor", &["--json"]);
        assert_eq!(doctor.status.code(), Some(1), "{name}: {doctor:?}");
        let doc: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
        assert_eq!(doc["ok"], true);
        assert_eq!(
            doc["data"]["findings"][0]["code"],
            "config.unsupported_setting"
        );
        assert_eq!(doc["data"]["findings"][0]["location"]["value"], name);
        assert!(!doc["data"]["unavailable"].as_array().unwrap().is_empty());
    }
}
