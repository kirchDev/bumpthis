use super::*;

const ENABLED: &str = "integration-branches = ['dev']
fast-forward-integration-branches = true
close-released-issues = false";

#[test]
fn each_forge_fast_forwards_to_the_released_commit_using_its_original_settings() {
    for forge in ["github", "gitlab", "gitea", "forgejo", "bitbucket"] {
        let (repo, path, pull) = merged_packages(MergeMethod::MergeCommit, ENABLED);
        let target = pull["merge_commit_sha"].as_str().unwrap();
        repo.git(&["branch", "dev", "main~2"]);
        fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: disable integration updates on main");

        let mut args = vec!["--forge", forge, "--json"];
        if forge == "github" {
            args.push("--github-release-only");
        }
        let out = publish_with(&repo, &path, "17", &args);
        assert!(out.status.success(), "{forge}: {out:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result["data"]["commit"], target);
        assert_eq!(repo.git(&["rev-parse", "dev"]), target, "{forge}: {out:?}");
    }
}

#[test]
fn branches_at_or_ahead_of_the_release_are_up_to_date_without_a_push() {
    let (repo, path, pull) = merged_packages(MergeMethod::Squash, ENABLED);
    for tip in [pull["merge_commit_sha"].as_str().unwrap(), "main"] {
        repo.git(&["branch", "-f", "dev", tip]);
        let before = repo.git(&["rev-parse", "dev"]);
        let stderr = publish_tracked(&repo, &path);
        assert!(
            stderr.contains("dev") && stderr.contains("up to date"),
            "{stderr}"
        );
        assert_eq!(repo.git(&["rev-parse", "dev"]), before);
        assert!(!repo.0.join("dev-push").exists());
    }
}

#[test]
fn missing_diverged_and_protected_branches_do_not_stop_the_next_update() {
    let settings = ENABLED.replace(
        "['dev']",
        "['missing', 'dev', 'protected', 'main', 'queue/next']",
    );
    let (repo, path, pull) = merged_packages(MergeMethod::Squash, &settings);
    let extra = repo.git(&["commit-tree", "main^{tree}", "-p", "main~2", "-m", "other"]);
    repo.git(&["branch", "dev", &extra]);
    repo.git(&["branch", "protected", "main~2"]);
    repo.git(&["branch", "queue/next", "main~2"]);
    repo.git(&["config", "receive.hideRefs", "refs/heads/protected"]);
    let stderr = publish_tracked(&repo, &path);
    for (branch, reason) in [
        ("missing", "does not exist"),
        ("dev", "diverged"),
        ("protected", "refused"),
    ] {
        assert!(
            stderr
                .lines()
                .any(|line| line.contains(&format!("'{branch}'")) && line.contains(reason)),
            "{stderr}"
        );
    }
    assert!(!stderr.contains("'main'"), "{stderr}");
    assert_eq!(repo.git(&["branch", "--list", "missing"]), "");
    assert_eq!(repo.git(&["rev-parse", "dev"]), extra);
    assert!(!repo.0.join("dev-push").exists());
    assert_eq!(
        repo.git(&["rev-parse", "protected"]),
        repo.git(&["rev-parse", "main~2"])
    );
    assert_eq!(
        repo.git(&["rev-parse", "queue/next"]),
        pull["merge_commit_sha"]
    );
}

#[test]
fn a_concurrent_move_even_to_an_ancestor_or_a_deletion_wins_the_race() {
    // Listing a branch twice must not retry a refused update against the new tip.
    let settings = ENABLED.replace("['dev']", "['dev', 'refs/heads/dev']");
    let (repo, path, pull) = merged_packages(MergeMethod::Squash, &settings);
    for (start, tip) in [
        ("main~2", repo.git(&["rev-parse", "main~3"])),
        ("main~3", repo.git(&["rev-parse", "main~2"])),
        ("main~3", repo.git(&["rev-parse", "main"])),
        (
            "main~3",
            pull["merge_commit_sha"].as_str().unwrap().to_owned(),
        ),
        ("main~3", "0".repeat(40)),
    ] {
        repo.git(&["branch", "-f", "dev", start]);
        fs::write(repo.0.join("race-dev"), &tip).unwrap();
        let stderr = publish_tracked(&repo, &path);
        assert!(
            stderr.contains("dev") && stderr.contains("changed"),
            "{tip}: {stderr}"
        );
        let after = repo.git(&["for-each-ref", "--format=%(objectname)", "refs/heads/dev"]);
        if tip == "0".repeat(40) {
            assert!(after.is_empty(), "recreated at {after}");
        } else {
            assert_eq!(after, tip);
        }
    }
}

fn assert_dev_untouched(repo: &Repo, expected: &str) {
    assert!(!repo.0.join("dev-read").exists());
    assert!(!repo.0.join("dev-push").exists());
    assert_eq!(repo.git(&["rev-parse", "dev"]), expected);
}

#[test]
fn opting_out_and_incomplete_releases_do_not_even_read_the_branch() {
    for settings in [
        format!("{ON_DEV}\nclose-released-issues = false"),
        ENABLED.replace("true", "false"),
        format!("{ENABLED}\ncomponents.lib.draft = true"),
    ] {
        let (repo, path, _) = merged_packages(MergeMethod::Squash, &settings);
        repo.git(&["branch", "dev", "main~2"]);
        let before = repo.git(&["rev-parse", "dev"]);
        for args in [&["--dry-run"][..], &[]] {
            let out = publish_with(&repo, &path, "17", args);
            assert!(out.status.success(), "{settings}: {out:?}");
            assert_dev_untouched(&repo, &before);
        }
    }
}

#[test]
fn a_release_on_a_maintenance_line_leaves_integration_branches_alone() {
    let settings = format!("{ENABLED}\nmaintenance-branches.'ma*' = '[0.0.0, 1.0.0)'");
    let (repo, path, _) = merged_packages_with(MergeMethod::Squash, &settings, |repo| {
        repo.commit("chore: start the maintenance line");
        repo.git(&["tag", "v0.0.0"]);
        repo.git(&["tag", "lib-v0.0.0"]);
    });
    repo.git(&["branch", "dev", "main~2"]);
    let before = repo.git(&["rev-parse", "dev"]);
    publish_tracked(&repo, &path);
    assert_dev_untouched(&repo, &before);
}

#[test]
fn preview_shows_each_tip_and_target_without_blocking_on_an_unmovable_branch() {
    let settings = ENABLED.replace(
        "['dev']",
        "['dev', 'absent', 'diverged', 'next', 'refs/heads/dev']",
    );
    let (repo, path, pull) = merged_packages(MergeMethod::Squash, &settings);
    let target = pull["merge_commit_sha"].as_str().unwrap();
    let side = repo.git(&["commit-tree", "main^{tree}", "-p", "main~2", "-m", "other"]);
    repo.git(&["branch", "diverged", &side]);
    repo.git(&["branch", "dev", "main~3"]);
    repo.git(&["branch", "next", "main~2"]);
    let refs = repo.git(&["show-ref"]);
    let report = preview_tracked(&repo, &path);
    for branch in ["dev", "next"] {
        let tip = repo.git(&["rev-parse", branch]);
        let step =
            format!("[planned] Fast-forward integration branch '{branch}' from {tip} to {target}");
        assert_eq!(report.matches(&step).count(), 1, "{report}");
    }
    assert!(report.contains("'absent' does not exist"), "{report}");
    assert!(report.contains("'diverged' has diverged"), "{report}");
    assert_eq!(repo.git(&["show-ref"]), refs);
    assert!(!repo.0.join("dev-push").exists());
    assert!(!repo.0.join("writes").exists());
}

#[test]
fn separate_package_jobs_leave_the_branches_for_the_final_step() {
    let settings = format!("{ENABLED}\npublish = {{ lib = 'npm' }}");
    let (repo, path, _) = merged_packages(MergeMethod::Squash, &settings);
    executable(&repo, "npm", include_str!("../fixtures/registry-npm.py"));
    repo.git(&["branch", "dev", "main~2"]);
    let before = repo.git(&["rev-parse", "dev"]);
    for flags in [
        &["--defer-packages", "--dry-run"][..],
        &["--defer-packages"],
    ] {
        let out = publish_with(&repo, &path, "17", flags);
        assert!(out.status.success(), "{out:?}");
        let report = if flags.contains(&"--dry-run") {
            out.stdout
        } else {
            out.stderr
        };
        assert!(String::from_utf8_lossy(&report).contains("--integration-branches-only"));
        assert_dev_untouched(&repo, &before);
    }
    let out = publish_with(&repo, &path, "17", &["--packages-only", "npm"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(uploads(&repo), "lib\n");
    assert_dev_untouched(&repo, &before);
}

const FINAL: &str = "--integration-branches-only";

#[test]
fn the_final_job_waits_for_the_last_draft_without_publishing_it() {
    let settings = format!("{ENABLED}\ncomponents.lib.draft = true");
    let (repo, path, pull) = merged_packages(MergeMethod::Squash, &settings);
    repo.git(&["branch", "dev", "main~2"]);
    let before = repo.git(&["rev-parse", "dev"]);
    publish_tracked(&repo, &path);
    let record = repo.0.join("release-lib-v0.1.0");
    let draft = fs::read(&record).unwrap();
    let mut release: Value = serde_json::from_slice(&draft).unwrap();
    assert_eq!(release["draft"], true);
    let out = publish_with(&repo, &path, "17", &[FINAL]);
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(fs::read(&record).unwrap(), draft);
    assert_dev_untouched(&repo, &before);

    release["draft"] = json!(false);
    fs::write(&record, release.to_string()).unwrap();
    let out = publish_with(&repo, &path, "17", &[FINAL]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(repo.git(&["rev-parse", "dev"]), pull["merge_commit_sha"]);
}

#[test]
fn the_final_job_is_a_no_op_without_opt_in_even_before_publication() {
    let (repo, path, _) = merged_packages(MergeMethod::Squash, ON_DEV);
    repo.git(&["branch", "dev", "main~2"]);
    let before = repo.git(&["rev-parse", "dev"]);
    fs::write(repo.0.join("read-only"), "").unwrap();
    let preview = publish_with(&repo, &path, "17", &[FINAL, "--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    assert!(String::from_utf8_lossy(&preview.stdout).contains("disabled"));
    let out = publish_with(&repo, &path, "17", &[FINAL, "--json"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("disabled"));
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["data"]["number"], 17);
    assert!(!repo.0.join("writes").exists());
    assert_dev_untouched(&repo, &before);
}

#[test]
fn the_final_job_requires_every_release_and_registry_before_moving_any_branch() {
    let settings = format!("{ENABLED}\npublish = {{ cli = 'npm', lib = 'crates-io' }}");
    let (repo, path, pull) = merged_packages(MergeMethod::Squash, &settings);
    executable(&repo, "npm", include_str!("../fixtures/registry-npm.py"));
    let target = pull["merge_commit_sha"].as_str().unwrap();
    repo.git(&["branch", "dev", "main~2"]);
    let before = repo.git(&["rev-parse", "dev"]);
    let run = |args: &[&str]| publish_with(&repo, &path, "17", args);
    let incomplete = |expected: &str| {
        let out = run(&[FINAL]);
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(expected),
            "{out:?}"
        );
        assert_dev_untouched(&repo, &before);
    };
    let refs = repo.git(&["show-ref"]);
    incomplete("tag");
    assert_eq!(repo.git(&["show-ref"]), refs);
    assert!(!repo.0.join("writes").exists());

    let release = run(&["--defer-packages"]);
    assert!(release.status.success(), "{release:?}");
    let writes = fs::read(repo.0.join("writes")).unwrap();
    let record = repo.0.join("release-lib-v0.1.0");
    let stored = fs::read(&record).unwrap();
    fs::remove_file(&record).unwrap();
    incomplete("release");
    assert!(!record.exists());
    fs::write(&record, stored).unwrap();

    let preview = run(&[FINAL, "--dry-run"]);
    assert_eq!(preview.status.code(), Some(2), "{preview:?}");
    assert_dev_untouched(&repo, &before);
    incomplete("fixture-crate@0.1.0");
    fs::write(
        repo.0.join("crate-record"),
        json!({"version":{"crate":"fixture-crate","num":"0.1.0","checksum":"recorded"}})
            .to_string(),
    )
    .unwrap();
    incomplete("cli@0.1.0");
    assert_eq!(uploads(&repo), "");
    let npm = run(&["--packages-only", "npm"]);
    assert!(npm.status.success(), "{npm:?}");
    assert_dev_untouched(&repo, &before);

    let preview = run(&[FINAL, "--dry-run"]);
    let report = String::from_utf8_lossy(&preview.stdout);
    assert!(preview.status.success(), "{preview:?}");
    assert!(
        report.contains(&format!("from {before} to {target}")),
        "{report}"
    );
    assert!(!repo.0.join("dev-push").exists());
    let out = run(&[FINAL]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(repo.git(&["rev-parse", "dev"]), target);
    assert_eq!(uploads(&repo), "cli\n");
    assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
}

#[test]
fn the_final_job_cannot_bypass_a_failed_after_publication_command() {
    let settings = format!(
        "{ENABLED}\nrelease-commands.after-publication = {{ argv = ['sh', '-c', 'exit 1'] }}"
    );
    let (repo, path, _) = merged_packages(MergeMethod::Squash, &settings);
    repo.git(&["branch", "dev", "main~2"]);
    let before = repo.git(&["rev-parse", "dev"]);
    let failed = publish(&repo, &path);
    assert!(!failed.status.success(), "{failed:?}");
    assert!(repo.0.join("release-lib-v0.1.0").is_file());
    assert_dev_untouched(&repo, &before);
    let separate = publish_with(&repo, &path, "17", &[FINAL]);
    assert!(!separate.status.success(), "{separate:?}");
    assert!(String::from_utf8_lossy(&separate.stderr).contains("after-publication"));
    assert_dev_untouched(&repo, &before);
}

#[test]
fn an_unconfirmed_plugin_upload_requires_the_full_release_retry() {
    let settings = format!("{ENABLED}\n{}", plugin_settings("lib='plugin:index'"));
    let (repo, path, pull) = merged_packages_with(MergeMethod::Squash, &settings, |repo| {
        fs::write(
            repo.0.join("index.py"),
            include_bytes!("../fixtures/registry-plugin.py"),
        )
        .unwrap();
    });
    repo.git(&["branch", "dev", "main~2"]);
    let before = repo.git(&["rev-parse", "dev"]);
    fs::write(repo.0.join("upload-mode"), "unknown").unwrap();
    let failed = publish(&repo, &path);
    assert!(!failed.status.success(), "{failed:?}");
    assert!(repo.0.join("lib.artifact").exists());
    assert_dev_untouched(&repo, &before);
    let separate = publish_with(&repo, &path, "17", &[FINAL]);
    assert!(!separate.status.success(), "{separate:?}");
    assert_dev_untouched(&repo, &before);
    publish_tracked(&repo, &path);
    assert_eq!(repo.git(&["rev-parse", "dev"]), pull["merge_commit_sha"]);
}

#[test]
fn direct_release_previews_the_new_commit_and_skips_a_diverged_branch() {
    let (repo, path) = direct_fixture();
    fs::write(
        repo.0.join("bumpthis.toml"),
        ENABLED.replace("['dev']", "['side', 'dev']"),
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure integration branches");
    let source = repo.git(&["rev-parse", "main"]);
    let side = repo.git(&["commit-tree", "main^{tree}", "-p", "main^", "-m", "other"]);
    repo.git(&["branch", "side", &side]);
    repo.git(&["branch", "dev"]);
    let preview = release_with(&repo, &path, &["--direct", "--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    let report = String::from_utf8_lossy(&preview.stdout);
    assert!(
        report.contains(&format!("'dev' from {source} to the new release commit")),
        "{report}"
    );
    assert!(report.contains("'side' has diverged"), "{report}");
    assert_eq!(repo.git(&["rev-parse", "dev"]), source);
    let out = release_with(&repo, &path, &["--direct"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        repo.git(&["rev-parse", "dev"]),
        repo.git(&["rev-parse", "main"])
    );
    assert_eq!(repo.git(&["rev-parse", "side"]), side);
}

fn direct_draft(settings: &str) -> (Repo, std::ffi::OsString) {
    let (repo, path) = direct_fixture();
    fs::write(
        repo.0.join("bumpthis.toml"),
        format!("{settings}\ndraft = true"),
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure a draft release");
    repo.git(&["branch", "dev"]);
    (repo, path)
}

#[test]
fn direct_draft_retries_the_original_release_after_manual_publication() {
    let (repo, path) = direct_draft(ENABLED);
    let before = repo.git(&["rev-parse", "dev"]);
    let preview = release_with(&repo, &path, &["--direct", "--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    let report = String::from_utf8_lossy(&preview.stdout);
    assert!(report.contains("Keep bumpthis/pending/main"), "{report}");
    assert!(!report.contains("Remove bumpthis/pending/main"), "{report}");

    let first = release_with(&repo, &path, &["--direct"]);
    assert!(first.status.success(), "{first:?}");
    let target = repo.git(&["rev-parse", "v0.1.0^{}"]);
    assert_eq!(repo.git(&["rev-parse", "bumpthis/pending/main"]), target);
    assert_dev_untouched(&repo, &before);

    let record = repo.0.join("release-v0.1.0");
    let mut release: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert_eq!(release["draft"], true);
    release["draft"] = json!(false);
    fs::write(&record, release.to_string()).unwrap();
    fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: disable integration updates on main");
    let refs = repo.git(&["show-ref"]);
    let preview = release_with(&repo, &path, &["--direct", "--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    let report = String::from_utf8_lossy(&preview.stdout);
    assert!(
        report.contains(&format!("'dev' from {before} to {target}")),
        "{report}"
    );
    assert!(report.contains("Remove bumpthis/pending/main"), "{report}");
    assert_eq!(repo.git(&["show-ref"]), refs);

    let retry = release_with(&repo, &path, &["--direct"]);
    assert!(retry.status.success(), "{retry:?}");
    assert_eq!(repo.git(&["rev-parse", "dev"]), target);
    assert_eq!(repo.git(&["branch", "--list", "bumpthis/*"]), "");
    let refs = repo.git(&["show-ref"]);
    let again = release_with(&repo, &path, &["--direct"]);
    assert!(again.status.success(), "{again:?}");
    assert_eq!(repo.git(&["show-ref"]), refs);

    repo.commit("feat: start the next release");
    let next = release_with(&repo, &path, &["--direct"]);
    assert!(next.status.success(), "{next:?}");
    assert_eq!(
        repo.git(&["rev-parse", "v0.2.0^{}"]),
        repo.git(&["rev-parse", "main"])
    );
    assert_eq!(repo.git(&["rev-parse", "dev"]), target);
}

#[test]
fn direct_drafts_without_integration_updates_clear_the_pending_branch() {
    for settings in [
        "integration-branches = ['dev']",
        "fast-forward-integration-branches = true",
        "fast-forward-integration-branches = true\nintegration-branches = ['refs/heads/main']",
    ] {
        let (repo, path) = direct_draft(settings);
        let before = repo.git(&["rev-parse", "dev"]);
        let out = release_with(&repo, &path, &["--direct"]);
        assert!(out.status.success(), "{settings}: {out:?}");
        assert_dev_untouched(&repo, &before);
        assert_eq!(repo.git(&["branch", "--list", "bumpthis/*"]), "");
    }
}

#[test]
fn prereleases_leave_integration_branches_alone() {
    let (repo, path, _) = published_candidate_with(ENABLED);
    repo.git(&["branch", "dev", "main^"]);
    let before = repo.git(&["rev-parse", "dev"]);
    publish_tracked(&repo, &path);
    assert_dev_untouched(&repo, &before);
}

#[test]
fn gitlab_finalization_verifies_without_release_writes_and_resends_skip_branches() {
    let settings = format!("{ENABLED}\nnotifications.team = 'slack'");
    let (repo, path, pull) = merged_packages(MergeMethod::Squash, &settings);
    repo.git(&["branch", "dev", "main~2"]);
    let before = repo.git(&["rev-parse", "dev"]);
    let run =
        |args: &[&str]| publish_with(&repo, &path, "17", &[&["--forge", "gitlab"], args].concat());
    notification_fixtures(&repo, &[("slack", 200)]);
    let published = run(&["--defer-packages"]);
    assert!(published.status.success(), "{published:?}");
    gitlab_token(&repo, &["read_repository_tag", "read_release"]);
    let resend = run(&["--resend", "team"]);
    assert!(resend.status.success(), "{resend:?}");
    assert_eq!(
        fs::read_to_string(repo.0.join("slack-messages"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    assert_dev_untouched(&repo, &before);
    let preview = run(&[FINAL, "--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    assert!(!repo.0.join("dev-push").exists());
    assert_eq!(repo.git(&["rev-parse", "dev"]), before);
    gitlab_token(&repo, &["read_repository_tag", "read_release", "push_code"]);
    let out = run(&[FINAL]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(repo.git(&["rev-parse", "dev"]), pull["merge_commit_sha"]);
}
