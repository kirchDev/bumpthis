mod support;

use support::Repo;

#[test]
fn legacy_prerelease_tags_are_silent_for_semver_and_calver() {
    for scheme in ["semver", "calver"] {
        let repo = Repo::new();
        std::fs::write(
            repo.0.join("bumpthis.toml"),
            format!("version-scheme = '{scheme}'"),
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("feat: preview");
        repo.git(&["tag", "v1.0.0-beta"]);
        repo.git(&["tag", "-am", "release candidate", "v1.0.0-rc1"]);
        repo.commit("feat: release");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("fix: search");

        let out = repo.run("doctor", &[]);
        assert_eq!(out.status.code(), Some(0), "{scheme}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("All clear."));
        let next = repo.run("next", &[]);
        assert!(
            next.status.success() && next.stderr.is_empty(),
            "{scheme}: {next:?}"
        );
    }
}

#[test]
fn first_quiet_and_pending_releases_are_healthy() {
    for (tag, message, notes) in [
        (None, "feat: begin", vec!["first release"]),
        (Some("v1.0.0"), "chore: tidy", vec!["no bump"]),
        (Some("v1.0.0"), "fix: search", vec![]),
    ] {
        let repo = Repo::new();
        repo.commit("chore: initialize");
        if let Some(tag) = tag {
            repo.git(&["tag", tag]);
        }
        repo.commit(message);
        let out = repo.run("doctor", &[]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains("All clear"), "{stdout}");
        for note in notes {
            assert!(stdout.contains(note), "{stdout}");
        }
        assert!(out.stderr.is_empty());
    }
}

#[test]
fn git_generated_merges_and_reverts_are_healthy() {
    for (case, commands) in [
        (
            "merge",
            vec![
                vec!["switch", "-"],
                vec!["merge", "--no-ff", "--no-edit", "topic"],
            ],
        ),
        ("revert", vec![vec!["revert", "--no-edit", "HEAD"]]),
    ] {
        let repo = Repo::new();
        repo.commit("chore: initialize");
        repo.git(&["tag", "v1.0.0"]);
        repo.git(&["switch", "-c", "topic"]);
        std::fs::write(repo.0.join("search"), "enabled").unwrap();
        repo.git(&["add", "search"]);
        repo.commit("feat: add search");
        for command in commands {
            repo.git(&command);
        }

        let out = repo.run("doctor", &[]);
        assert_eq!(out.status.code(), Some(0), "{case}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("All clear."));
        assert!(out.stderr.is_empty(), "{case}: {out:?}");
    }
}

#[test]
fn configured_revert_keeps_its_unresolved_diagnostic_when_cancelled() {
    let repo = Repo::new();
    repo.commit("chore: initialize");
    repo.git(&["tag", "v1.0.0"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[type-bumps]\nrevert = 'patch'\n",
    )
    .unwrap();
    repo.commit("revert: roll back search");
    let target = repo.git(&["rev-parse", "HEAD"]);

    for cancelled in [false, true] {
        if cancelled {
            repo.commit(&format!("revert: {target}"));
        }
        let out = repo.run("doctor", &["--json"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let findings = doc["data"]["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0]["code"], "doctor.unresolved_revert");
        assert_eq!(findings[0]["location"]["value"], target);
    }
}

#[test]
fn change_file_suppresses_the_unresolved_diagnostic_for_a_cancelled_revert() {
    let repo = Repo::init(&["-b", "main"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[type-bumps]\nrevert = 'patch'\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.0.0"]);
    repo.git(&["switch", "-c", "topic"]);
    std::fs::write(repo.0.join("search"), "disabled").unwrap();
    repo.git(&["add", "search"]);
    repo.commit("revert: roll back search");
    let target = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["revert", "--no-edit", "HEAD"]);

    let out = repo.run("doctor", &["--json"]);
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(1), "{doc}");
    let findings = doc["data"]["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["code"], "doctor.unresolved_revert");
    assert_eq!(findings[0]["location"]["value"], target);

    std::fs::create_dir(repo.0.join(".changeset")).unwrap();
    std::fs::write(
        repo.0.join(".changeset/search.md"),
        "---\n'.': patch\n---\nAdjust search settings.\n",
    )
    .unwrap();
    repo.git(&["add", ".changeset"]);
    repo.commit("fix: adjust search settings");
    repo.git(&["switch", "main"]);
    repo.git(&[
        "merge",
        "--no-ff",
        "-m",
        "Merge pull request #123 from org/topic",
        "topic",
    ]);

    let out = repo.run("doctor", &["--json"]);
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(0), "{doc}");
    assert_eq!(doc["data"]["findings"], serde_json::json!([]));
}

#[test]
fn commit_override_suppresses_the_unresolved_diagnostic_for_a_cancelled_revert() {
    let repo = Repo::init(&["-b", "main"]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[type-bumps]\nrevert = 'patch'\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.0.0"]);
    repo.git(&["switch", "-c", "topic"]);
    std::fs::write(repo.0.join("search"), "disabled").unwrap();
    repo.git(&["add", "search"]);
    repo.commit("revert: roll back search");
    repo.git(&["revert", "--no-edit", "HEAD"]);
    std::fs::write(repo.0.join("search"), "adjusted").unwrap();
    repo.git(&["add", "search"]);
    repo.commit("fix: adjust search settings");
    repo.git(&["switch", "main"]);
    repo.git(&[
        "merge",
        "--no-ff",
        "-m",
        "Merge pull request #123 from org/topic\n\nBEGIN_COMMIT_OVERRIDE\nfix: adjust search settings\nEND_COMMIT_OVERRIDE",
        "topic",
    ]);

    let out = repo.run("doctor", &["--json"]);
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(0), "{doc}");
    assert_eq!(doc["data"]["findings"], serde_json::json!([]));
}

#[test]
fn unresolved_reverts_explain_why_the_original_change_still_counts() {
    for message in ["Revert \"feat: add search\"", "revert: undo search"] {
        let repo = Repo::new();
        repo.commit("chore: initialize");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("feat: add search");
        let target = repo.git(&["rev-parse", "HEAD"]);
        repo.commit(message);

        let out = repo.run("doctor", &["--json"]);
        assert_eq!(out.status.code(), Some(1), "{message}: {out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let findings = doc["data"]["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding["code"], "doctor.unresolved_revert");
        assert_eq!(
            finding["location"]["value"],
            repo.git(&["rev-parse", "HEAD"])
        );
        assert!(
            finding["message"]
                .as_str()
                .unwrap()
                .contains("release impact")
        );
        assert!(
            finding["suggestion"]
                .as_str()
                .unwrap()
                .contains("This reverts commit <full id>.")
        );

        let corrected = format!("{message}\n\nThis reverts commit {target}.");
        repo.git(&["commit", "--amend", "--allow-empty", "-qm", &corrected]);
        let out = repo.run("doctor", &[]);
        assert_eq!(out.status.code(), Some(0), "{message}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("All clear."));
    }
}

#[test]
fn reports_each_pending_message_problem_with_its_fix() {
    let repo = Repo::new();
    repo.commit("already shipped");
    repo.git(&["tag", "v1.0.0"]);
    for msg in ["correct search", "fet(ui): pending search"] {
        repo.commit(msg);
    }
    let out = repo.run("doctor", &["--json"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["ok"], true);
    let findings = doc["data"]["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    for (finding, (code, fix, rev)) in findings.iter().zip([
        ("lint.invalid_message", "fix: correct search", "HEAD~1"),
        ("lint.unknown_type", "feat(ui): pending search", "HEAD"),
    ]) {
        assert_eq!(finding["code"], code);
        assert!(finding["suggestion"].as_str().unwrap().contains(fix));
        assert_eq!(finding["location"]["value"], repo.git(&["rev-parse", rev]));
    }
}

#[test]
fn distinguishes_reachable_release_like_tags_from_other_refs() {
    for (config, tags, expected, example) in [
        (
            "",
            vec!["1.2.3", "v2.0", "v1", "v1.0.0-rc.1", "checkpoint"],
            vec!["1.2.3", "v1", "v2.0"],
            "v1.2.3",
        ),
        (
            "tag-template='release/{version}'",
            vec!["v2.0.0", "release/1.0.0", "nightly"],
            vec!["v2.0.0"],
            "release/1.2.3",
        ),
        (
            "[components.api]\npath='.'\n[components.web]",
            vec!["api-v1.2", "api-1.0.0", "web-v2.0.0", "v4.0.0"],
            vec!["api-1.0.0", "api-v1.2"],
            "api-v1.2.3",
        ),
    ] {
        let repo = Repo::new();
        repo.commit("chore: begin");
        let branch = repo.git(&["branch", "--show-current"]);
        repo.git(&["switch", "-qc", "unreleased-side"]);
        repo.commit("chore: side branch");
        repo.git(&["tag", "9.9.9"]);
        repo.git(&["switch", "-q", &branch]);
        std::fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: configure");
        for tag in tags {
            repo.git(&["tag", tag]);
        }
        let mut args = vec!["--json"];
        if config.contains("[components.") {
            args.extend(["--component", "api"]);
        }
        let out = repo.run("doctor", &args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let findings = doc["data"]["findings"].as_array().unwrap();
        let mut tags = Vec::new();
        for f in findings {
            assert_eq!(f["code"], "doctor.unexpected_tag");
            assert!(f["suggestion"].as_str().unwrap().contains(example), "{f}");
            tags.push(f["location"]["value"].as_str().unwrap());
        }
        assert_eq!(tags, expected);
    }
}

#[test]
fn incomplete_ranges_keep_independent_findings() {
    for (depth, expected_status, expected) in [
        (
            "1",
            1,
            vec!["doctor.unexpected_tag", "git.incomplete_history"],
        ),
        (
            "2",
            1,
            vec!["doctor.unexpected_tag", "lint.invalid_message"],
        ),
    ] {
        let source = Repo::new();
        source.commit("feat: baseline");
        source.git(&["tag", "v1.0.0"]);
        source.commit("missing header");
        source.git(&["tag", "2.0.0"]);
        let repo = Repo::new();
        repo.git(&[
            "clone",
            "-q",
            "--no-local",
            "--depth",
            depth,
            source.0.to_str().unwrap(),
            "clone",
        ]);
        let out = repo.run("doctor", &["--path", "clone", "--json"]);
        assert_eq!(out.status.code(), Some(expected_status), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let data = &doc["data"];
        let findings = data["findings"].as_array().unwrap();
        assert_eq!(
            findings
                .iter()
                .map(|f| f["code"].as_str().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        if depth == "1" {
            assert!(
                findings[1]["suggestion"]
                    .as_str()
                    .unwrap()
                    .contains("--unshallow --tags")
            );
        }
        assert_eq!(
            data["unavailable"].as_array().unwrap().is_empty(),
            depth == "2"
        );
    }
}

#[test]
fn invalid_config_keeps_the_shallow_check_and_marks_dependent_checks_unavailable() {
    for (config, code, shallow) in [
        ("type-bumps = 7", "config.invalid_document", false),
        ("tag-template = 'v'", "git.invalid_tag_template", true),
    ] {
        let source = Repo::new();
        source.commit("feat: initialize");
        source.commit("chore: tidy");
        let repo = Repo::new();
        let mut clone = vec!["clone", "-q", "--no-local"];
        if shallow {
            clone.extend(["--depth", "1"]);
        }
        clone.extend([source.0.to_str().unwrap(), "clone"]);
        repo.git(&clone);
        std::fs::write(repo.0.join("clone/bumpthis.toml"), config).unwrap();
        let out = repo.run("doctor", &["--path", "clone", "--json"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["ok"], true);
        let data = &doc["data"];
        let findings = data["findings"].as_array().unwrap();
        assert_eq!(findings[0]["code"], code);
        assert_eq!(findings[0]["location"]["value"], "bumpthis.toml");
        assert!(!findings[0]["suggestion"].as_str().unwrap().is_empty());
        assert_eq!(findings.len(), if shallow { 2 } else { 1 });
        if shallow {
            assert!(
                findings[1]["suggestion"]
                    .as_str()
                    .unwrap()
                    .contains("--unshallow")
            );
        }
        assert!(!data["unavailable"].as_array().unwrap().is_empty());
        let human = repo.run("doctor", &["--path", "clone"]);
        assert!(String::from_utf8_lossy(&human.stderr).contains("Unavailable"));
        assert!(!String::from_utf8_lossy(&human.stdout).contains("All clear"));
    }
}

#[test]
fn execution_errors_use_the_failure_envelope() {
    let repo = Repo::new();
    for args in [vec!["--component", "absent"], vec!["--path", "missing"]] {
        let mut args = args;
        args.push("--json");
        let out = repo.run("doctor", &args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["ok"], false);
        assert!(doc["error"]["suggestion"].is_string());
    }
}

#[test]
fn version_file_drift_reports_the_file_versions_and_repair() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("package.json"),
        r#"{"name":"example","version":"1.0.1"}"#,
    )
    .unwrap();
    repo.git(&["add", "package.json"]);
    repo.commit("chore: initialize");
    repo.git(&["tag", "v1.0.0"]);
    let out = repo.run("doctor", &["--json"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let finding = &doc["data"]["findings"][0];
    assert_eq!(finding["code"], "doctor.version_file_drift");
    assert_eq!(finding["location"]["value"], "package.json");
    for version in ["1.0.0", "1.0.1"] {
        assert!(finding["message"].as_str().unwrap().contains(version));
    }
    assert!(
        finding["suggestion"]
            .as_str()
            .unwrap()
            .contains("package.json=1.0.0")
    );
}

#[test]
fn version_file_drift_respects_component_tags_and_excluded_paths() {
    let repo = Repo::new();
    let config = r##"
version-files = [{ path = "lib/deployed.txt", updater = "plain" }]
version-drift-exclude = ["lib/dev.txt"]
[components.lib]
[components.app]
[version-markers]
"lib/dev.txt" = ["# version"]
"app/deployed.txt" = ["# version"]
"##;
    std::fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
    for dir in ["lib", "app"] {
        std::fs::create_dir(repo.0.join(dir)).unwrap();
        std::fs::write(repo.0.join(dir).join("deployed.txt"), "2.0.0 # version").unwrap();
    }
    std::fs::write(repo.0.join("lib/deployed.txt"), "2.0.0").unwrap();
    std::fs::write(repo.0.join("lib/dev.txt"), "2.0.0-dev # version").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: initialize");
    repo.git(&["tag", "lib-v2.0.0"]);
    repo.git(&["tag", "app-v1.0.0"]);
    assert!(repo.run("doctor", &["--component", "lib"]).status.success());
    std::fs::write(repo.0.join("lib/deployed.txt"), "1.2.3").unwrap();
    let out = repo.run("doctor", &["--json", "--component", "lib"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let findings = doc["data"]["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["location"]["value"], "lib/deployed.txt");
    assert!(
        findings[0]["message"]
            .as_str()
            .unwrap()
            .contains("expected 2.0.0")
    );
}

fn drift_fixture(config: &str, files: &[(&str, &str)]) -> Repo {
    let repo = Repo::new();
    std::fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
    for (path, text) in files {
        std::fs::write(repo.0.join(path), text).unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.0.0"]);
    repo
}

fn drift_findings(repo: &Repo, args: &[&str]) -> Vec<serde_json::Value> {
    let out = repo.run("doctor", &[&["--json"][..], args].concat());
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["data"]["findings"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn drift_reports_unowned_and_empty_configured_paths() {
    let config =
        "version-files = [{path='VERSION', updater='plain'}]\n[components.a]\n[components.b]";
    let repo = drift_fixture(config, &[("VERSION", "2.0.0")]);
    for name in ["a", "b"] {
        repo.git(&["tag", &format!("{name}-v1.0.0")]);
        let findings = drift_findings(&repo, &["--component", name]);
        assert_eq!(findings[0]["location"]["value"], "VERSION");
        assert!(
            findings[0]["message"]
                .as_str()
                .unwrap()
                .contains("component")
        );
    }
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "version-files = [{path='', updater='plain'}]",
    )
    .unwrap();
    let findings = drift_findings(&repo, &[]);
    assert_eq!(findings[0]["code"], "config.invalid_setting");
}

#[test]
fn drift_checks_native_and_configured_versions_in_the_same_manifest() {
    let repo = drift_fixture(
        "version-files = [{path='package.json',updater='json',key='$.buildVersion'}]",
        &[(
            "package.json",
            r#"{"name":"pkg","version":"2.0.0","buildVersion":"2.0.0"}"#,
        )],
    );
    let findings = drift_findings(&repo, &[]);
    assert_eq!(findings.len(), 2);
    for field in ["version", "$.buildVersion"] {
        assert!(
            findings
                .iter()
                .any(|finding| finding["suggestion"]
                    == format!("Set {field} in package.json to 1.0.0.")),
            "{findings:?}"
        );
    }
    assert!(findings[0]["message"].as_str().unwrap().contains("2.0.0"));
}

#[test]
fn drift_skips_versionless_and_excluded_manifests() {
    let config = "version-files = [{path='VERSION', updater='plain'}]";
    let repo = drift_fixture(
        config,
        &[
            ("package.json", r#"{"name":"tools","private":true}"#),
            ("VERSION", "1.0.0"),
        ],
    );
    assert!(repo.run("doctor", &[]).status.success());
    std::fs::write(repo.0.join("package.json"), "{").unwrap();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        format!("{config}\nversion-drift-exclude=['package.json']"),
    )
    .unwrap();
    std::fs::write(repo.0.join("VERSION"), "2.0.0").unwrap();
    repo.git(&["add", "."]);
    repo.commit("fix: change files");
    let findings = drift_findings(&repo, &[]);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["location"]["value"], "VERSION");
}

#[test]
fn drift_gives_a_targeted_repair_for_dirty_files() {
    let repo = drift_fixture(
        "",
        &[("package.json", r#"{"name":"pkg","version":"1.0.0"}"#)],
    );
    std::fs::write(
        repo.0.join("package.json"),
        r#"{"name":"renamed","version":"1.0.1"}"#,
    )
    .unwrap();
    let findings = drift_findings(&repo, &[]);
    assert_eq!(
        findings[0]["suggestion"],
        "Set version in package.json to 1.0.0."
    );
}

#[test]
fn drift_reports_a_version_removed_since_the_release_tag() {
    let repo = drift_fixture(
        "",
        &[("package.json", r#"{"name":"app","version":"1.0.0"}"#)],
    );
    std::fs::write(repo.0.join("package.json"), r#"{"name":"app"}"#).unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: remove version");
    let findings = drift_findings(&repo, &[]);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["code"], "doctor.version_file_drift");
    assert_eq!(
        findings[0]["suggestion"],
        "Set version in package.json to 1.0.0."
    );
}

#[test]
fn drift_points_at_the_inherited_workspace_literal() {
    let repo = Repo::new();
    std::fs::create_dir(repo.0.join("app")).unwrap();
    std::fs::write(repo.0.join("bumpthis.toml"), "[components.app]").unwrap();
    let member = "[package]\nname='app'\nversion.workspace=true";
    std::fs::write(repo.0.join("app/Cargo.toml"), member).unwrap();
    let workspace = "[workspace]\nmembers=['app']\n[workspace.package]\nversion='1.0.0'";
    std::fs::write(repo.0.join("Cargo.toml"), workspace).unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: initialize");
    repo.git(&["tag", "app-v1.0.0"]);
    std::fs::write(
        repo.0.join("Cargo.toml"),
        workspace.replace("1.0.0", "1.0.1"),
    )
    .unwrap();
    for suffix in ["", "\n# unrelated edit"] {
        std::fs::write(repo.0.join("app/Cargo.toml"), format!("{member}{suffix}")).unwrap();
        let findings = drift_findings(&repo, &["--component", "app"]);
        assert_eq!(findings[0]["location"]["value"], "Cargo.toml");
        assert_eq!(
            findings[0]["suggestion"],
            "Set workspace.package.version in Cargo.toml to 1.0.0."
        );
    }
}
