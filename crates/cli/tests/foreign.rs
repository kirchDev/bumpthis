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
        r#"{"packages":{"one":{},"two":{"versioning-strategy":"2.2.2"}}}"#,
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
            assert!(String::from_utf8_lossy(&out.stderr).contains("versioning-strategy"));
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

#[test]
fn release_me_predicts_from_component_tags_and_preserves_the_rules_in_init() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("release-me.yaml"),
        r#"initial-version: 1.4.0
bump-minor-pre-major: true
components:
  api:
    path: services/api
    bump-patch-for-minor-pre-major: true
  web: {path: frontend, tag-prefix: client@}
  worker: {path: worker, initial-version: 2.0.0}
"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api/v0.3.2"]);
    repo.git(&["tag", "client@0.4.0"]);
    for (path, message) in [
        ("services/api", "feat: add endpoint"),
        ("frontend", "fix!: replace interface"),
        ("worker", "fix: handle timeout"),
    ] {
        fs::create_dir_all(repo.0.join(path)).unwrap();
        fs::write(repo.0.join(path).join("file"), "change").unwrap();
        repo.git(&["add", path]);
        repo.commit(message);
    }
    let expected = "api  0.3.2 -> 0.3.3 (patch)\nweb  0.4.0 -> 0.5.0 (minor)\nworker  0.0.0 -> 2.0.0 (patch)\nUnassigned path: release-me.yaml";
    for native in [false, true] {
        if native {
            let init = repo.run("init", &["--config-source", "release-me.yaml"]);
            assert!(init.status.success(), "{init:?}");
            fs::remove_file(repo.0.join("release-me.yaml")).unwrap();
        }
        let components = repo.run("components", &[]);
        assert!(components.status.success(), "{components:?}");
        assert_eq!(
            String::from_utf8_lossy(&components.stdout).trim_end(),
            expected
        );
        let next = repo.run("next", &["--component", "api"]);
        assert_eq!(
            String::from_utf8_lossy(&next.stdout).trim_end(),
            "0.3.3 (patch)"
        );
    }
}

#[test]
fn release_me_lists_omissions_and_withholds_affected_predictions() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("release-me.yaml"),
        r#"release-pull-request-title: custom
components:
  api: {path: api, exclude-paths: [api/generated]}
  cli: {path: cli}
"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for (command, args, succeeds) in [
        ("next", vec!["--component", "cli"], true),
        ("next", vec!["--component", "api"], false),
        ("components", vec![], false),
        ("init", vec!["--accept-omissions"], false),
    ] {
        let out = repo.run(command, &args);
        assert_eq!(out.status.success(), succeeds, "{out:?}");
        let findings = String::from_utf8_lossy(&out.stderr);
        assert!(
            findings
                .contains("release-me.yaml: release-pull-request-title: controls release metadata"),
            "{findings}"
        );
        assert!(findings.contains("release-me.yaml: components.api.exclude-paths: unsupported setting could change the predicted version"), "{findings}");
    }
}

#[test]
fn release_me_locked_releases_the_whole_group_and_linked_only_changed_members() {
    let repo = Repo::new();
    let config = repo.0.join("release-me.yaml");
    let source = "versioning: locked\ncomponents:\n  web: {path: web}\n  api: {path: api}\n";
    fs::write(&config, source).unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["api/v1.0.0", "web/v1.0.0"] {
        repo.git(&["tag", tag]);
    }
    fs::create_dir(repo.0.join("api")).unwrap();
    fs::write(repo.0.join("api/feature"), "feature").unwrap();
    repo.git(&["add", "api"]);
    repo.commit("feat: extend API");
    let expected = "1.1.0 (minor)";
    let unchanged = repo.run("next", &["--component", "web"]);
    assert_eq!(
        String::from_utf8_lossy(&unchanged.stdout).trim_end(),
        expected
    );
    let init = repo.run("init", &[]);
    assert!(init.status.success(), "{init:?}");
    let native = repo.run("next", &["--component", "web"]);
    assert_eq!(String::from_utf8_lossy(&native.stdout).trim_end(), expected);
    fs::remove_file(repo.0.join("bumpthis.toml")).unwrap();
    fs::write(
        &config,
        source.replace("{path: api}", "{path: api, exclude-paths: [api/generated]}"),
    )
    .unwrap();
    let peer = repo.run("next", &["--component", "web"]);
    assert!(!peer.status.success(), "{peer:?}");
    assert!(
        String::from_utf8_lossy(&peer.stderr).contains("components.api.exclude-paths"),
        "{peer:?}"
    );
    fs::write(&config, source.replace("locked", "linked")).unwrap();
    repo.git(&["tag", "web/v1.4.0", "web/v1.0.0"]);
    for native in [false, true] {
        if native {
            let init = repo.run("init", &[]);
            assert!(init.status.success(), "{init:?}");
        }
        for (name, expected) in [("api", "1.5.0 (minor)"), ("web", "No release pending.")] {
            let next = repo.run("next", &["--component", name]);
            assert!(next.status.success(), "{next:?}");
            assert_eq!(String::from_utf8_lossy(&next.stdout).trim_end(), expected);
        }
    }
}

#[test]
fn release_me_release_as_imports_a_stable_target_including_a_v_prefix() {
    let repo = Repo::new();
    fs::write(repo.0.join("release-me.yaml"), "release-as: v4.2.1\n").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    let next = repo.run("next", &["--json"]);
    assert!(next.status.success(), "{next:?}");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&next.stdout).unwrap()["data"]["nextVersion"],
        "4.2.1"
    );
    let init = repo.run("init", &[]);
    assert!(init.status.success(), "{init:?}");
    assert!(
        fs::read_to_string(repo.0.join("bumpthis.toml"))
            .unwrap()
            .contains("release-as = \"4.2.1\"")
    );
}

#[test]
fn imported_changelog_options_survive_init_and_format_the_release_heading() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("release-please-config.json"),
        r#"{
        "include-commit-authors": true, "date-format": "%d/%m/%Y",
        "changelog-sections": [{"type":"fix","section":"Repairs"}],
        "packages": {".": {}}
    }"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.git_with_env(
        &["commit", "-qm", "fix: correct typo"],
        &[("GIT_COMMITTER_DATE", "2026-03-07T12:00:00Z")],
    );
    for native in [false, true] {
        if native {
            let init = repo.run("init", &[]);
            assert!(init.status.success(), "{init:?}");
        }
        let out = repo.run("changelog", &[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "# 0.1.0 (07/03/2026)\n\n## Repairs\n\n- correct typo (Tester)\n"
        );
    }
}

#[test]
fn release_me_changelog_can_replace_inherited_sections_for_one_component() {
    let repo = Repo::new();
    fs::create_dir(repo.0.join("cli")).unwrap();
    fs::write(
        repo.0.join("release-me.yaml"),
        r#"
changelog-authors: true
changelog-sections: [{type: fix, section: Repairs}]
components:
  cli:
    path: cli
    changelog-sections: [{type: fix, section: Corrections}]
"#,
    )
    .unwrap();
    fs::write(repo.0.join("cli/file"), "changed").unwrap();
    repo.git(&["add", "."]);
    repo.commit("fix: retry");
    let out = repo.run("changelog", &["--component", "cli"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "# 0.1.0\n\n## Corrections\n\n- retry (Tester)\n"
    );
    let init = repo.run("init", &[]);
    assert!(init.status.success(), "{init:?}");
    let out = repo.run("changelog", &["--component", "cli"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("## Corrections\n\n- retry (Tester)"));
}

#[test]
fn release_me_withholds_locked_migration_for_unequal_and_untagged_members() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("release-me.yaml"),
        "versioning: locked\ncomponents:\n  api: {path: api}\n  web: {path: web}\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api/v1.0.0"]);
    for web in ["untagged", "2.0.0"] {
        if web != "untagged" {
            repo.git(&["tag", "web/v2.0.0"]);
        }
        for (command, args) in [
            ("components", &[][..]),
            ("next", &["--component", "api"][..]),
            ("init", &["--accept-omissions"][..]),
        ] {
            let out = repo.run(command, args);
            assert!(!out.status.success(), "{out:?}");
            let message = String::from_utf8_lossy(&out.stderr);
            for expected in [
                "release-me.yaml: versioning",
                "api = 1.0.0",
                &format!("web = {web}"),
            ] {
                assert!(message.contains(expected), "{message}");
            }
            assert!(!repo.0.join("bumpthis.toml").exists());
        }
    }
}

#[test]
fn release_me_empty_commits_follow_historical_roots_and_visibility_survives_init() {
    let repo = Repo::new();
    for dir in ["api", "web"] {
        fs::create_dir(repo.0.join(dir)).unwrap();
        fs::write(repo.0.join(dir).join("file"), "").unwrap();
    }
    fs::write(repo.0.join("release-me.yaml"), "components:\n  api: {path: api, hidden-types: [fix]}\n  web: {path: web}\n  newer: {path: newer}\n").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api/v1.0.0"]);
    repo.git(&["tag", "web/v2.0.0"]);
    repo.commit("fix: rebuild all");
    fs::create_dir(repo.0.join("newer")).unwrap();
    fs::write(repo.0.join("newer/file"), "").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: add newer");
    repo.commit("feat: rebuild web\n\nRelease-Component: missing\nrelease-component: absent, web");
    for native in [false, true] {
        if native {
            let init = repo.run("init", &[]);
            assert!(init.status.success(), "{init:?}");
            fs::remove_file(repo.0.join("release-me.yaml")).unwrap();
        }
        for (name, version, visible) in [("api", "1.0.1", false), ("web", "2.1.0", true)] {
            let next = repo.run("next", &["--component", name]);
            assert_eq!(
                String::from_utf8_lossy(&next.stdout).trim(),
                format!(
                    "{version} ({})",
                    if name == "api" { "patch" } else { "minor" }
                )
            );
            let notes = repo.run("changelog", &["--component", name]);
            assert!(notes.status.success(), "{notes:?}");
            assert_eq!(
                String::from_utf8_lossy(&notes.stdout).contains("rebuild web"),
                name == "web"
            );
            assert_eq!(
                String::from_utf8_lossy(&notes.stdout).contains("rebuild all"),
                visible
            );
        }
        let newer = repo.run("next", &["--component", "newer"]);
        assert!(
            String::from_utf8_lossy(&newer.stdout).contains("No release pending"),
            "{newer:?}"
        );
    }
}

#[test]
fn release_me_explicit_attribution_adds_owners_and_can_precede_a_root() {
    let repo = Repo::new();
    for dir in ["api", "web"] {
        fs::create_dir(repo.0.join(dir)).unwrap();
        fs::write(repo.0.join(dir).join("file"), "").unwrap();
    }
    fs::write(
        repo.0.join("release-me.yaml"),
        "components:\n  api: {path: api}\n  web: {path: web}\n  sdk: {path: sdk}\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["api/v1.0.0", "web/v1.0.0", "sdk/v1.0.0"] {
        repo.git(&["tag", tag]);
    }
    fs::write(repo.0.join("api/file"), "capability").unwrap();
    repo.git(&["add", "api/file"]);
    repo.commit(
        "feat: share capability\n\nRelease-Component: unknown\nrelease-component: other, web",
    );
    repo.commit("fix: announce sdk\n\nRelease-Component: sdk");
    fs::create_dir(repo.0.join("sdk")).unwrap();
    fs::write(repo.0.join("sdk/file"), "").unwrap();
    repo.git(&["add", "sdk/file"]);
    repo.commit("chore: create sdk directory");
    for native in [false, true] {
        if native {
            let init = repo.run("init", &[]);
            assert!(init.status.success(), "{init:?}");
            fs::remove_file(repo.0.join("release-me.yaml")).unwrap();
        }
        let components = repo.run("components", &[]);
        assert!(components.status.success(), "{components:?}");
        for (name, prediction) in [
            ("api", "1.1.0 (minor)"),
            ("web", "1.1.0 (minor)"),
            ("sdk", "1.0.1 (patch)"),
        ] {
            assert!(
                String::from_utf8_lossy(&components.stdout)
                    .contains(&format!("{name}  1.0.0 -> {prediction}")),
                "{components:?}"
            );
            let next = repo.run("next", &["--component", name]);
            assert!(next.status.success(), "{next:?}");
            assert_eq!(String::from_utf8_lossy(&next.stdout).trim(), prediction);
            let notes = repo.run("changelog", &["--component", name]);
            assert!(notes.status.success(), "{notes:?}");
            let markdown = String::from_utf8_lossy(&notes.stdout);
            assert_eq!(
                markdown.contains("share capability"),
                name != "sdk",
                "{markdown}"
            );
            assert_eq!(
                markdown.contains("announce sdk"),
                name == "sdk",
                "{markdown}"
            );
        }
    }
}

fn tagged_release_me_components() -> Repo {
    let repo = Repo::new();
    fs::write(
        repo.0.join("release-me.yaml"),
        "components:\n  api: {path: packages/api}\n  sdk: {path: packages/sdk}\n  web: {path: packages/web}\n",
    )
    .unwrap();
    let packages = repo.0.join("packages");
    for name in ["api", "sdk", "web"] {
        fs::create_dir_all(packages.join(name)).unwrap();
        fs::write(packages.join(name).join("file"), "initial").unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for name in ["api", "sdk", "web"] {
        repo.git(&["tag", &format!("{name}/v1.0.0")]);
    }
    repo
}

#[test]
fn release_me_forced_versions_follow_the_same_recipients_after_init() {
    let names = ["api", "sdk", "web"];
    for (paths, named, forced) in [
        (&["api"][..], None, &["api"][..]),
        (&["api"], Some("web"), &["api", "web"]),
        (&["api"], Some("api, web"), &["api", "web"]),
        (&["api", "sdk"], Some("web"), &["api", "sdk", "web"]),
        (&[], Some("web"), &["web"]),
        (&[], None, &[]),
    ] {
        let repo = tagged_release_me_components();
        let packages = repo.0.join("packages");
        for path in paths {
            fs::write(packages.join(path).join("file"), "changed").unwrap();
        }
        repo.git(&["add", "."]);
        let subject = if paths.is_empty() {
            "chore: coordinate versions"
        } else {
            "feat: share capability"
        };
        let mut message = format!("{subject}\n\nRelease-As: 3.0.0");
        if let Some(targets) = named {
            message.push_str(&format!("\nRelease-Component: {targets}"));
        }
        repo.commit(&message);

        let data = |command: &str, args: &[&str]| {
            let output = repo.run(command, args);
            assert!(output.status.success(), "{output:?}");
            let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            json["data"].clone()
        };
        for native in [false, true] {
            if native {
                data("init", &["--json"]);
                fs::remove_file(repo.0.join("release-me.yaml")).unwrap();
            }
            let list = data("components", &["--json"]);
            let rows = list["components"].as_array().unwrap();
            assert_eq!(rows.len(), names.len());
            for (name, row) in names.into_iter().zip(rows) {
                let receives = forced.contains(&name);
                assert_eq!(row["name"], name);
                assert_eq!(
                    row["nextVersion"],
                    serde_json::json!(receives.then_some("3.0.0")),
                    "native={native}, paths={paths:?}, named={named:?}, component={name}"
                );
                let args = ["--json", "--component", name];
                assert_eq!(data("next", &args)["nextVersion"], row["nextVersion"]);
                let notes = data("changelog", &args);
                assert_eq!(notes["nextVersion"], row["nextVersion"]);
                if !paths.is_empty() {
                    let markdown = notes["markdown"].as_str().unwrap();
                    assert_eq!(
                        markdown.contains("share capability"),
                        receives,
                        "{name}: {markdown}"
                    );
                }
            }
        }
    }
}

#[test]
fn release_me_revert_override_survives_init_and_undoing_it_restores_the_original() {
    for native in [false, true] {
        let repo = tagged_release_me_components();
        if native {
            let init = repo.run("init", &[]);
            assert!(init.status.success(), "{init:?}");
            fs::remove_file(repo.0.join("release-me.yaml")).unwrap();
        }
        let assert_forecast = |version: &str| {
            let output = repo.run("components", &["--json"]);
            assert!(output.status.success(), "{output:?}");
            let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            let rows = json["data"]["components"].as_array().unwrap();
            let forecasts: Vec<_> = rows
                .iter()
                .map(|r| (r["name"].as_str().unwrap(), r["nextVersion"].as_str()))
                .collect();
            assert_eq!(
                forecasts,
                [
                    ("api", Some(version)),
                    ("sdk", None),
                    ("web", Some(version))
                ],
                "native={native}"
            );
        };

        fs::write(repo.0.join("packages/web/file"), "changed").unwrap();
        repo.git(&["add", "packages/web/file"]);
        repo.commit("fix: update web\n\nRelease-As: 3.0.0\nRelease-Component: api");
        assert_forecast("3.0.0");

        let original = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["revert", "--no-commit", &original]);
        repo.commit(&format!(
            "revert: {original}\n\nRelease-As: 2.0.0\nRelease-Component: api"
        ));
        assert_forecast("2.0.0");

        let rollback = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["revert", "--no-commit", &rollback]);
        repo.commit(&format!("revert: {rollback}"));
        assert_forecast("3.0.0");
    }
}

#[test]
fn migrated_version_files_update_the_original_files_without_reformatting() {
    for (name, config, file, before, after) in [
        (
            "release-please-config.json",
            r#"{"packages":{".":{"extra-files":[{"path":"data*.json","glob":true,"type":"json","jsonpath":"$.meta.version"},"source"]}}}"#,
            "data.json",
            "{ \"meta\":{\"version\":\"1.0.0\"}}\r\n",
            "{ \"meta\":{\"version\":\"2.3.4\"}}\r\n",
        ),
        (
            "release-me.yaml",
            "files:\n  - { path: data.json, updater: json, key: meta.version }\n  - { path: source }\n",
            "data.json",
            "{ \"meta\":{\"version\":\"1.0.0\"}}\r\n",
            "{ \"meta\":{\"version\":\"2.3.4\"}}\r\n",
        ),
    ] {
        let repo = Repo::new();
        let marker = if name.ends_with("yaml") {
            "V='1.0.0' // release-me: version\r\n"
        } else {
            "// x-release-please-start-major\r\nmajor=1\r\n// x-release-please-end\r\nV='1.0.0' // x-release-please-version\r\n"
        };
        fs::write(repo.0.join(name), config).unwrap();
        fs::write(repo.0.join(file), before).unwrap();
        fs::write(repo.0.join("source"), marker).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        let init = repo.run("init", &["--config-source", name]);
        assert!(init.status.success(), "{init:?}");
        let native = fs::read_to_string(repo.0.join("bumpthis.toml")).unwrap();
        assert_eq!(native.matches("[[version-files]]").count(), 2, "{native}");
        fs::remove_file(repo.0.join(name)).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: migrate");
        let result = repo.run("update-versions", &["data.json=2.3.4", "source=2.3.4"]);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(fs::read_to_string(repo.0.join(file)).unwrap(), after);
        assert_eq!(
            fs::read_to_string(repo.0.join("source")).unwrap(),
            marker
                .replace("1.0.0", "2.3.4")
                .replace("major=1", "major=2")
        );
    }
}

#[test]
fn migrated_pom_prefers_project_version_and_falls_back_to_parent() {
    let repo = Repo::new();
    let config = "release-please-config.json";
    fs::write(
        repo.0.join(config),
        r#"{"extra-files":[{"path":"*.xml","glob":true,"type":"pom"}]}"#,
    )
    .unwrap();
    let parent = "<parent><version>1.0.0</version></parent>";
    for (name, direct) in [("child.xml", ""), ("own.xml", "<version>1.1.0</version>")] {
        fs::write(
            repo.0.join(name),
            format!("<project>{parent}{direct}</project>"),
        )
        .unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    let init = repo.run("init", &["--config-source", config]);
    assert!(init.status.success(), "{init:?}");
    fs::remove_file(repo.0.join(config)).unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: migrate");
    let out = repo.run("update-versions", &["child.xml=2.3.4", "own.xml=2.3.4"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        repo.git(&["show", ":child.xml"]),
        "<project><parent><version>2.3.4</version></parent></project>"
    );
    assert_eq!(
        repo.git(&["show", ":own.xml"]),
        format!("<project>{parent}<version>2.3.4</version></project>")
    );
}

fn migrate_version_fixture(name: &str, config: &str, path: &str, contents: &str) -> Repo {
    let repo = Repo::new();
    fs::write(repo.0.join(name), config).unwrap();
    fs::write(repo.0.join(path), contents).unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    let init = repo.run("init", &["--config-source", name]);
    assert!(init.status.success(), "{init:?}");
    fs::remove_file(repo.0.join(name)).unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: migrate");
    repo
}

#[test]
fn migrated_renovate_preset_keeps_its_reference() {
    let source = r#"{"extends":["github>abc/foo:xyz/sub#1.2.3"]}"#;
    let repo = migrate_version_fixture(
        "release-please-config.json",
        r#"{"extra-files":[{"path":"renovate.json","type":"json","jsonpath":"$.extends[0]"}]}"#,
        "renovate.json",
        source,
    );
    let result = repo.run("update-versions", &["renovate.json=2.3.4"]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        repo.git(&["show", ":renovate.json"]),
        source.replace("1.2.3", "2.3.4")
    );
}

#[test]
fn migrated_plain_version_refuses_empty_and_multiple_tokens() {
    for source in ["1.4.0\nbuild 512\n", "\n"] {
        let repo = migrate_version_fixture(
            "release-me.yaml",
            "files: [{path: VERSION, updater: plain}]",
            "VERSION",
            source,
        );
        let result = repo.run("update-versions", &["VERSION=2.0.0"]);
        assert!(!result.status.success(), "{result:?}");
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}
