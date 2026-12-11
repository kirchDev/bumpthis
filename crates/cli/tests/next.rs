mod support;

use std::fs;
use support::Repo;

#[test]
fn pep440_starts_at_the_initial_version_and_explains_ignored_tags() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "version-scheme = 'pep440'").unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    let ignored = [
        "v1!3.0.0",
        "v4.0.0+local",
        "v5.0.0.dev1",
        "v6.0",
        "v7.0.0-snapshot.1",
    ];
    for tag in ignored {
        repo.git(&["tag", tag]);
    }
    repo.commit("fix: first release");
    let out = repo.run("next", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0.1.0 (patch)");

    let out = repo.run("explain", &[]);
    assert!(out.status.success(), "{out:?}");
    let explanation = String::from_utf8_lossy(&out.stdout);
    for tag in ignored {
        assert!(explanation.contains(tag), "{explanation}");
    }
}

#[test]
fn pep440_components_inherit_the_scheme_and_use_the_configured_initial_version() {
    let repo = Repo::new();
    let path = repo.0.join("bumpthis.toml");
    fs::write(
        &path,
        "version-scheme = 'pep440'\n[components.python]\npath = '.'\ninitial-version = '2.3.4'",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("feat: first release");
    let out = repo.run("next", &["--component", "python"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "2.3.4 (minor)");

    fs::write(
        &path,
        "version-scheme = 'pep440'\n[components.python]\ninitial-version = '2.3.4+local'",
    )
    .unwrap();
    let out = repo.run("next", &["--component", "python"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("components.python.initial-version"));
}

#[test]
fn pep440_post_releases_are_explicit_and_outrank_the_final_release() {
    let repo = Repo::new();
    let path = repo.0.join("bumpthis.toml");
    fs::write(&path, "version-scheme = 'pep440'").unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.4.0"]);
    repo.commit("fix: packaging\n\nRelease-As: 1.4.0-01\nRelease-Component: .");
    let out = repo.run("next", &[]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("1.4.0.post1 (patch)"));
    repo.git(&["tag", "v1.4.0-01"]);
    repo.commit("fix: correct packaging again");
    let out = repo.run("next", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["data"]["currentVersion"], "1.4.0.post1");
    assert_eq!(doc["data"]["nextVersion"], "1.4.1");

    fs::write(
        &path,
        "version-scheme = 'pep440'\nrelease-as = '1.4.1.post1'",
    )
    .unwrap();
    let out = repo.run("next", &[]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("1.4.1.post1 (patch)"));

    repo.git(&["tag", "v1.4.1"]);
    fs::write(&path, "version-scheme = 'semver'").unwrap();
    let out = repo.run("explain", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["data"]["currentVersion"], "1.4.1");
    assert!(doc["data"].get("ignoredTags").is_none());
}

#[test]
fn pep440_candidates_reuse_and_advance_numeric_counters() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "version-scheme = 'pep440'").unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.3.0"]);
    repo.commit("feat: add search");
    for (channel, expected) in [("a", "1.4.0a1"), ("b", "1.4.0b1"), ("rc", "1.4.0rc1")] {
        let out = repo.run("next", &["--prerelease", channel]);
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).starts_with(expected));
    }
    for tag in ["v1.4.0rc9", "v1.4.0-RC.010"] {
        repo.git(&["tag", tag]);
    }
    let candidate = |expected: &str| {
        let out = repo.run("next", &["--prerelease", "rc"]);
        assert!(out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout).starts_with(expected),
            "{out:?}"
        );
    };
    candidate("1.4.0rc10");
    repo.commit("fix: correct search");
    candidate("1.4.0rc11");
    repo.git(&["tag", "v1.4.0"]);
    repo.commit("fix: correct another bug");
    candidate("1.4.1rc1");
}

#[test]
fn pep440_rejects_an_unsupported_channel_and_version_file_updater() {
    let repo = Repo::new();
    let config = repo.0.join("bumpthis.toml");
    fs::write(&config, "version-scheme = 'pep440'").unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    for channel in ["nightly", "snapshot", "beta"] {
        let out = repo.run("next", &["--prerelease", channel, "--json"]);
        assert!(!out.status.success(), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["error"]["code"], "release.invalid_channel");
    }
    fs::write(
        repo.0.join("package.json"),
        r#"{"name":"fixture","version":"0.0.0"}"#,
    )
    .unwrap();
    let out = repo.run("next", &[]);
    assert!(!out.status.success(), "{out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        error.contains("package.json") && error.contains("pep440"),
        "{error}"
    );
}

#[test]
fn sequential_first_release_starts_at_one() {
    let repo = Repo::new();
    repo.commit("chore: previous scheme");
    repo.git(&["tag", "v2.3.4"]);
    fs::write(
        repo.0.join("bumpthis.toml"),
        "version-scheme = 'sequential'",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("fix: first change");
    let out = repo.run("next", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), "1 (patch)");
    let explain = repo.run("explain", &[]);
    assert!(explain.status.success(), "{explain:?}");
    assert!(String::from_utf8_lossy(&explain.stdout).contains("Tag 'v2.3.4' is ignored"));
}

#[test]
fn sequential_advances_the_highest_integer_once_for_pending_commits() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "version-scheme = 'sequential'",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: release nine");
    repo.git(&["tag", "v9"]);
    repo.commit("fix: release ten");
    repo.git(&["tag", "v10"]);
    repo.commit("chore: no effective bump");
    let out = repo.run("next", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        "No release pending."
    );
    repo.commit("fix: correct search");
    repo.commit("feat: add filters");
    repo.commit("feat!: replace the dashboard");
    let out = repo.run("next", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        "11 (major)"
    );
}

#[test]
fn sequential_validates_initial_versions_and_uses_the_configured_integer() {
    let repo = Repo::new();
    repo.commit("fix: first change");
    let path = repo.0.join("bumpthis.toml");
    fs::write(
        &path,
        "version-scheme = 'sequential'\ninitial-version = '118'",
    )
    .unwrap();
    let out = repo.run("next", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        "118 (patch)"
    );
    fs::write(
        &path,
        "version-scheme = 'sequential'\ninitial-version = '1.2.3'",
    )
    .unwrap();
    let out = repo.run("next", &[]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("initial-version"));
}

#[test]
fn sequential_rejects_an_incompatible_version_file_updater() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "version-scheme = 'sequential'",
    )
    .unwrap();
    fs::write(
        repo.0.join("package.json"),
        r#"{"name":"widget","version":"1.0.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("fix: first change");
    let out = repo.run("next", &[]);
    assert!(!out.status.success(), "{out:?}");
    let diagnostic = String::from_utf8_lossy(&out.stderr);
    assert!(diagnostic.contains("config.invalid_setting"), "{out:?}");
    assert!(diagnostic.contains("package.json"), "{out:?}");
    assert!(diagnostic.contains("sequential"), "{out:?}");
}

#[test]
fn predicts_the_version_from_commits_after_the_release_tag() {
    for (tag, message, expected) in [
        ("v1.3.2", "feat: add search", "1.4.0 (minor)"),
        ("v2.9.9+build", "fix: correct search", "2.9.10 (patch)"),
        (
            "v99999999999999999999.0.0",
            "feat!: replace API",
            "100000000000000000000.0.0 (major)",
        ),
        ("v0.4.1", "feat!: replace API", "0.5.0 (minor)"),
        ("v1.0.0", "chore: tidy", "No release pending."),
    ] {
        let repo = Repo::new();
        repo.commit("feat!: previously released");
        repo.git(&["tag", tag]);
        repo.commit(message);
        let out = repo.run("next", &[]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), expected);
        assert!(out.stderr.is_empty());
    }
}

#[test]
fn path_reads_the_working_config_and_announces_local_overrides() {
    for (message, expected) in [
        ("docs: guide", "3.2.1 (patch)"),
        ("chore: tidy", "No release pending."),
    ] {
        let caller = Repo::new();
        let target = Repo::new();
        let nested = target.0.join("nested");
        fs::create_dir(&nested).unwrap();
        target.commit(message);
        fs::write(
            target.0.join("bumpthis.toml"),
            "initial-version = '3.2.1'\n[type-bumps]\ndocs = 'patch'",
        )
        .unwrap();
        let out = caller.run("next", &["--path", nested.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), expected);
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains("working copy")
        );
    }
}

#[test]
fn selects_a_component_and_uses_its_tag_and_history() {
    for (other_component, args, expected) in [
        ("", vec![], "1.2.4 (patch)"),
        (
            "[components.web]",
            vec!["--component", "api"],
            "1.2.4 (patch)",
        ),
        (
            "[components.web]",
            vec!["--component", "web"],
            "3.0.0 (major)",
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join("bumpthis.toml"), format!("[components.api]\npath='packages/api'\ntag-template='api/{{version}}'\n{other_component}")).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        for tag in ["api/1.2.3", "web-v2.0.0", "v9.0.0"] {
            repo.git(&["tag", tag]);
        }
        for (dir, message) in [
            ("web", "feat!: replace site"),
            ("packages/api", "fix: handle timeout"),
        ] {
            fs::create_dir_all(repo.0.join(dir)).unwrap();
            fs::write(repo.0.join(dir).join("file"), "change").unwrap();
            repo.git(&["add", "."]);
            repo.commit(message);
        }
        let out = repo.run("next", &args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), expected);
    }
}

#[test]
fn invalid_component_selection_points_to_components() {
    for (config, args) in [
        ("[components.api]\n[components.web]", vec![]),
        ("[components.api]", vec!["--component", "missing"]),
        ("", vec!["--component", "missing"]),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
        let out = repo.run("next", &args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains("bumpthis components")
        );
    }
}

#[test]
fn empty_and_fully_reverted_histories_have_no_pending_release() {
    for with_revert in [false, true] {
        let repo = Repo::new();
        if with_revert {
            fs::write(repo.0.join("file"), "feature").unwrap();
            repo.git(&["add", "."]);
            repo.commit("feat: introduce feature");
            repo.git(&["revert", "--no-edit", "HEAD"]);
        }
        let out = repo.run("next", &[]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(out.stdout, b"No release pending.\n");
    }
}

#[test]
fn execution_failures_preserve_the_diagnostic_and_exit_two() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "unknown = true").unwrap();
    for (args, code) in [
        (vec![], "config.invalid_document"),
        (vec!["--path", "missing"], "git.cannot_run"),
    ] {
        let out = repo.run("next", &args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8(out.stderr).unwrap().contains(code));
        let mut args = args;
        args.push("--json");
        let out = repo.run("next", &args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert!(out.stderr.is_empty());
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["ok"], false);
        assert_eq!(doc["command"], "next");
        assert_eq!(doc["error"]["code"], code);
    }
}

#[test]
fn json_predictions_preserve_the_current_version_even_without_a_release() {
    for (message, pending, next, bump) in [
        ("fix: correct search", true, Some("1.2.4"), "patch"),
        ("chore: tidy", false, None, "none"),
    ] {
        let repo = Repo::new();
        repo.commit("feat: already released");
        repo.git(&["tag", "v1.2.3"]);
        repo.commit(message);
        let output = repo.run("next", &["--json"]);
        assert!(output.status.success(), "{output:?}");
        let doc: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(doc["schemaVersion"], 1);
        assert_eq!(doc["command"], "next");
        assert_eq!(doc["ok"], true);
        let data = &doc["data"];
        assert_eq!(data["currentVersion"], "1.2.3");
        assert_eq!(data["pending"], pending);
        assert_eq!(data.get("nextVersion"), Some(&serde_json::json!(next)));
        assert_eq!(data["bump"], bump);
    }
}

#[test]
fn four_part_uses_its_first_version_after_a_scheme_switch() {
    let repo = Repo::new();
    repo.commit("chore: previously released");
    repo.git(&["tag", "v1.4.0"]);
    fs::write(repo.0.join("bumpthis.toml"), "version-scheme = 'four-part'").unwrap();
    repo.commit("fix: ready to ship");

    let out = repo.run("next", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "0.1.0.1 (patch)"
    );
    let explain = repo.run("explain", &[]);
    assert!(explain.status.success(), "{explain:?}");
    assert!(String::from_utf8_lossy(&explain.stdout).contains("Tag 'v1.4.0' is ignored"));
    let doctor = repo.run("doctor", &[]);
    assert!(doctor.status.success(), "{doctor:?}");
}

#[test]
fn legacy_schemes_keep_explain_silent_about_stray_four_part_tags() {
    for scheme in ["semver", "calver"] {
        let repo = Repo::new();
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("version-scheme = '{scheme}'"),
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: base");
        repo.git(&["tag", "v1.2.3.4"]);
        repo.commit("fix: correct search");

        let out = repo.run("explain", &["--json", "--date", "2026-03-01"]);
        assert!(out.status.success(), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(doc["data"].get("ignoredTags").is_none(), "{doc}");
    }
}

#[test]
fn four_part_advances_the_revision_for_each_effective_bump() {
    for (message, expected) in [
        ("fix: correct search", "1.4.1.58 (patch)"),
        ("feat: add search", "1.5.0.58 (minor)"),
        ("feat!: replace API", "2.0.0.58 (major)"),
    ] {
        let repo = Repo::new();
        repo.commit("chore: base");
        repo.git(&["tag", "v1.4.0.9"]);
        repo.git(&["tag", "v1.4.0.57"]);
        fs::write(repo.0.join("bumpthis.toml"), "version-scheme = 'four-part'").unwrap();
        repo.commit(message);

        let out = repo.run("next", &[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expected);
    }
}

#[test]
fn four_part_rejects_prerelease_even_without_a_pending_release() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "version-scheme = 'four-part'").unwrap();
    repo.commit("chore: configure release");

    let out = repo.run("next", &["--prerelease", "rc"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("release.unsupported_prerelease"), "{out:?}");
    assert!(stderr.contains("Remove --prerelease"), "{out:?}");
}

#[test]
fn four_part_checks_the_inherited_initial_version_and_manifest_updater() {
    let repo = Repo::new();
    let config = repo.0.join("bumpthis.toml");
    fs::write(
        &config,
        "version-scheme = 'four-part'\n[components.app]\ninitial-version = '2.0.0.16'",
    )
    .unwrap();
    fs::create_dir(repo.0.join("app")).unwrap();
    fs::write(repo.0.join("app/README.md"), "App\n").unwrap();
    repo.git(&["add", "app", "bumpthis.toml"]);
    repo.commit("feat: add app");
    let out = repo.run("next", &["--component", "app"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("2.0.0.16"));

    fs::write(
        &config,
        "version-scheme = 'four-part'\n[components.app]\ninitial-version = '2.0.0'",
    )
    .unwrap();
    let out = repo.run("next", &["--component", "app"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("components.app.initial-version"));

    fs::write(&config, "version-scheme = 'four-part'\n[components.app]").unwrap();
    fs::write(
        repo.0.join("app/package.json"),
        r#"{"name":"app","version":"2.0.0"}"#,
    )
    .unwrap();
    let out = repo.run("next", &["--component", "app"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("package.json") && stderr.contains("four-part"),
        "{out:?}"
    );
}

#[test]
fn calendar_releases_count_only_matching_reachable_stable_tags() {
    for (date, expected) in [("2026-03-01", "2026.3.11"), ("2026-04-01", "2026.4.0")] {
        let repo = Repo::new();
        repo.commit("chore: base");
        for tag in [
            "v2026.3.2",
            "v2026.3.10",
            "v2026.3.90-rc.1",
            "api-v2026.3.77",
        ] {
            repo.git(&["tag", tag]);
        }
        let branch = repo.git(&["branch", "--show-current"]);
        repo.git(&["switch", "-qc", "side"]);
        repo.commit("fix: on side branch");
        repo.git(&["tag", "v2026.3.99"]);
        repo.git(&["switch", "-q", &branch]);
        fs::write(repo.0.join("bumpthis.toml"), "version-scheme = 'calver'").unwrap();
        repo.commit("fix: ready to ship");
        let out = repo.run("next", &["--date", date]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            format!("{expected} (patch)")
        );
    }
}

#[test]
fn calendar_patterns_use_the_utc_iso_week_year() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "version-scheme = 'calver'\ncalver-pattern = 'YYYY.0W'\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.git_with_env(
        &["commit", "-qm", "feat: first release"],
        &[("GIT_COMMITTER_DATE", "2027-01-04T00:30:00+02:00")],
    );
    for (flags, version) in [
        (vec!["--json"], "2026.53"),
        (vec!["--json", "--date", "2027-01-04"], "2027.01"),
    ] {
        let out = repo.run("next", &flags);
        assert!(out.status.success(), "{out:?}");
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["data"]["nextVersion"], version);
    }
}

#[test]
fn calendar_pattern_changes_keep_the_stable_history_boundary() {
    let repo = Repo::new();
    repo.commit("feat: old release");
    repo.git(&["tag", "v2026.3.8"]);
    repo.commit("fix: first short release");
    repo.git(&["tag", "v26.03.1.9"]);
    repo.commit("feat: candidate feature");
    repo.git(&["tag", "v26.03.2.0-rc.1"]);
    fs::write(
        repo.0.join("bumpthis.toml"),
        "version-scheme = 'calver'\ncalver-pattern = 'YY.0M.MINOR.MICRO'\n",
    )
    .unwrap();
    repo.commit("fix: another correction");
    let out = repo.run("next", &["--json", "--date", "2026-03-05"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["data"]["currentVersion"], "26.03.1.9");
    assert_eq!(doc["data"]["nextVersion"], "26.03.2.0");
    let out = repo.run("next", &["--json", "--date", "2026-04-01"]);
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["data"]["nextVersion"], "26.04.0.0");
}

#[test]
fn calendar_preview_suffixes_preserve_a_pattern_without_counters() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "version-scheme = 'calver'\ncalver-pattern = 'YY.0M'\n[version-targets.'.'.oci]\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: preview this");
    repo.git(&["tag", "v26.04-rc.3"]);
    repo.git(&["tag", "v26.04-nightly.20260401.5"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    for (channel, version) in [
        ("rc", "26.04-rc.3".to_owned()),
        ("nightly", "26.04-nightly.20260401.5".to_owned()),
        ("snapshot", format!("26.04-snapshot.g{head}")),
    ] {
        for command in ["next", "explain"] {
            let out = repo.run(
                command,
                &["--json", "--date", "2026-04-01", "--prerelease", channel],
            );
            assert!(out.status.success(), "{out:?}");
            let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(doc["data"]["nextVersion"], version);
            if command == "explain" {
                assert_eq!(doc["data"]["versionTargets"][0]["version"], version);
            }
        }
    }
}

#[test]
fn calendar_period_without_counters_cannot_reuse_a_stable_tag() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "version-scheme = 'calver'\ncalver-pattern = 'YY.0M'\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: already released");
    repo.git(&["tag", "v26.04"]);
    let retry = repo.run("next", &["--date", "2026-04-01"]);
    assert!(retry.status.success(), "{retry:?}");
    assert_eq!(
        String::from_utf8_lossy(&retry.stdout).trim(),
        "No release pending."
    );

    repo.commit("fix: ready to ship");
    let out = repo.run("next", &["--json", "--date", "2026-04-02"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["error"]["code"], "release.calver_tag_occupied");
    assert!(doc["error"]["message"].as_str().unwrap().contains("26.04"));
}

#[test]
fn nightly_series_use_the_component_base_utc_day_and_reachable_tags() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "[components.api]\nversion-scheme='calver'\ntag-template='r/{version}/api'\n[components.web]").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in [
        "r/2024.2.0-nightly.20240229.9/api",
        "r/2024.2.0-nightly.20240228.70/api",
        "r/2024.2.1-nightly.20240229.80/api",
        "r/2024.2.0-nightly.20240229.010/api",
        "r/2024.2.0-nightly.20240229.91+bad+metadata/api",
        "web-v2024.2.0-nightly.20240229.90",
    ] {
        repo.git(&["tag", "-am", "release", tag]);
    }
    for dir in ["api", "web"] {
        fs::create_dir(repo.0.join(dir)).unwrap();
        fs::write(repo.0.join(dir).join("file"), "change").unwrap();
    }
    repo.git(&["add", "."]);
    repo.git_with_env(
        &["commit", "-qm", "fix: publish"],
        &[
            ("GIT_AUTHOR_DATE", "2024-01-08T12:00:00Z"),
            ("GIT_COMMITTER_DATE", "2024-03-01T01:30:00+02:00"),
        ],
    );
    for (name, args, expected) in [
        ("api", vec![], "2024.2.0-nightly.20240229.10"),
        (
            "api",
            vec!["--date", "2024-03-01"],
            "2024.3.0-nightly.20240301.1",
        ),
        ("web", vec![], "0.1.0-nightly.20240229.1"),
    ] {
        let mut flags = vec!["--prerelease", "nightly", "--component", name, "--json"];
        flags.extend(args);
        let out = repo.run("next", &flags);
        assert!(out.status.success(), "{out:?}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["data"]["nextVersion"], expected);
        repo.git(&[
            "tag",
            &if name == "api" {
                format!("r/{expected}/api")
            } else {
                format!("web-v{expected}")
            },
        ]);
        assert_eq!(repo.run("next", &flags).stdout, out.stdout);
    }
}

#[test]
fn snapshot_uses_the_full_target_id_for_each_supported_git_object_format() {
    for object_format in ["sha1", "sha256"] {
        let repo = Repo::init(&["--object-format", object_format]);
        repo.commit("feat: first release");
        let head = repo.git(&["rev-parse", "HEAD"]);
        let out = repo.run("explain", &["--prerelease", "snapshot", "--json"]);
        assert!(out.status.success(), "{out:?}");
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            json["data"]["nextVersion"],
            format!("0.1.0-snapshot.g{head}")
        );
    }
}

#[test]
fn candidate_series_advance_independently_and_reuse_the_tag_at_head() {
    let repo = Repo::new();
    repo.commit("feat: introduce search");
    for (channel, expected) in [("rc", "0.1.0-rc.1"), ("beta", "0.1.0-beta.1")] {
        for command in ["next", "explain"] {
            let out = repo.run(command, &["--prerelease", channel, "--json"]);
            assert!(out.status.success(), "{out:?}");
            let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(json["data"]["nextVersion"], expected);
        }
        repo.git(&["tag", &format!("v{expected}")]);
    }
    repo.git(&["tag", "v0.1.0-beta.45"]);
    repo.git(&["tag", "v0.2.0-rc.99"]);
    repo.git(&["tag", "other-v0.1.0-rc.7"]);
    repo.git(&["tag", "v0.1.0-rc.010"]);
    for (change, expected) in [(None, "0.1.0-rc.1"), (Some("fix: search"), "0.1.0-rc.2")] {
        if let Some(change) = change {
            repo.commit(change);
        }
        let out = repo.run("next", &["--prerelease", "rc", "--json"]);
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["data"]["nextVersion"], expected);
        let stable = repo.run("next", &["--json"]);
        let json: serde_json::Value = serde_json::from_slice(&stable.stdout).unwrap();
        assert_eq!(json["data"]["nextVersion"], "0.1.0");
    }
}

#[test]
fn candidate_explains_why_a_component_counter_was_chosen() {
    let repo = Repo::new();
    for dir in ["lib", "app"] {
        fs::create_dir(repo.0.join(dir)).unwrap();
    }
    fs::write(
        repo.0.join("bumpthis.toml"),
        "bump-dependents=true\n[components.lib]\n[components.app]",
    )
    .unwrap();
    fs::write(repo.0.join("lib/file"), "first").unwrap();
    for (name, manifest) in [
        ("lib", r#"{"name":"library"}"#),
        (
            "app",
            r#"{"name":"app","dependencies":{"library":"*"},"version":"0.0.0"}"#,
        ),
    ] {
        fs::write(repo.0.join(name).join("package.json"), manifest).unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("feat: new lib");
    for (path, tag, expected, reason) in [
        ("", None, "0.1.0-rc.1", "first"),
        ("app/file", Some("lib-v0.1.0-rc.1"), "0.1.0-rc.1", "reuse"),
        ("lib/file", None, "0.1.0-rc.2", "advance"),
    ] {
        if let Some(tag) = tag {
            repo.git(&["tag", tag]);
        }
        if !path.is_empty() {
            fs::write(repo.0.join(path), "modified").unwrap();
            repo.git(&["add", path]);
            repo.commit("fix: update component");
        }
        if path.is_empty() {
            repo.git(&["tag", "app-v0.1.0-rc.1"]);
        } else if path == "app/file" {
            repo.git(&["tag", "app-v0.1.0-rc.2"]);
        } else {
            let app = repo.run(
                "next",
                &["--component", "app", "--prerelease", "rc", "--json"],
            );
            let json: serde_json::Value = serde_json::from_slice(&app.stdout).unwrap();
            assert_eq!(json["data"]["nextVersion"], "0.1.0-rc.3");
        }
        let out = repo.run(
            "explain",
            &["--component", "lib", "--prerelease", "rc", "--json"],
        );
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["data"]["nextVersion"], expected);
        assert!(
            json["data"]["candidateReason"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .contains(reason),
            "{json}"
        );
    }
}

#[test]
fn newest_unreverted_prerelease_channel_wins_offline() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    repo.commit("fix: first change");
    repo.commit("chore: prepare beta\n\nBumpthis-Prerelease: beta");
    repo.git(&["tag", "v1.0.1-beta.1"]);
    repo.commit("fix: second change");
    repo.commit("chore: prepare rc\n\nBumpthis-Prerelease: rc");
    let out = repo.run("next", &[]);
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1.0.1-rc.1"),
        "{out:?}"
    );
}

#[test]
fn writes_runner_outputs_from_the_prediction() {
    for (provider, variable) in [
        ("github", "GITHUB_OUTPUT"),
        ("forgejo", "FORGEJO_OUTPUT"),
        ("gitea", "GITEA_OUTPUT"),
        ("bitbucket", "BITBUCKET_PIPELINES_VARIABLES_PATH"),
        ("gitlab", ""),
    ] {
        let repo = Repo::new();
        repo.commit("docs: guide");
        repo.git(&["tag", "v2.1.0"]);
        let file = repo.0.join(".bumpthis-gitlab.env");
        for (msg, pending, version, bump) in [
            ("docs: guide", false, "", "none"),
            ("fix: typo", true, "2.1.1", "patch"),
        ] {
            repo.commit(msg);
            fs::write(&file, "existing=keep\n").unwrap();
            let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_bumpthis"));
            command
                .current_dir(&repo.0)
                .args(["next", "--ci-output", provider, "--json"]);
            if !variable.is_empty() {
                command.env(variable, &file);
            }
            let out = command.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            let record = if matches!(provider, "gitlab" | "bitbucket") {
                format!(
                    "BUMPTHIS_PENDING={pending}\nBUMPTHIS_NEXT_VERSION={version}\nBUMPTHIS_BUMP={bump}\n"
                )
            } else {
                format!("pending={pending}\nnext-version={version}\nbump={bump}\n")
            };
            let prefix = if provider == "gitlab" {
                ""
            } else {
                "existing=keep\n"
            };
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                format!("{prefix}{record}")
            );
        }
    }
}

#[test]
fn ci_runner_preserves_quoted_arguments_and_command_status() {
    let repo = Repo::new();
    for (command, status) in [
        ("lint 'feat: search for files'", 0),
        ("lint 'bad title'", 1),
        (" ", 2),
        ("next --component missing", 2),
    ] {
        assert_eq!(
            repo.run("ci-run", &["gitlab", "--", command]).status.code(),
            Some(status)
        );
        assert!(!repo.0.join(".bumpthis-gitlab.env").exists());
    }
    let out = repo.run("ci-run", &["gitlab", "--", "--json next"]);
    assert!(out.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["command"],
        "next"
    );
    assert!(repo.0.join(".bumpthis-gitlab.env").exists());
}
