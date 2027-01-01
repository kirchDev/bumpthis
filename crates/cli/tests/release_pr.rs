#[path = "support/commit_rules.rs"]
mod commit_rules;
#[path = "support/edition.rs"]
mod edition;
#[path = "support/forge.rs"]
mod forge;
mod support;

use std::process::Command;
use support::Repo;

#[test]
fn release_pr_requires_opt_in_and_a_token_before_contacting_the_forge() {
    let repo = Repo::new();
    repo.commit("feat: first release");
    for (flags, code) in [
        (vec![], "release.opt_in"),
        (vec!["--dry-run", "--write"], "cli.invalid_arguments"),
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

#[test]
fn release_requires_explicit_opt_in_and_token() {
    let repo = Repo::new();
    for (flags, code) in [
        (vec![], "release.opt_in"),
        (vec!["--dry-run", "--write"], "cli.invalid_arguments"),
        (vec!["--write"], "release.forge"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args([
                "release",
                "--json",
                "--target",
                "main",
                "--project",
                "org/repo",
                "--pr",
                "17",
            ])
            .args(flags)
            .env_remove("GITHUB_TOKEN")
            .env_remove("GH_TOKEN")
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["error"]["code"],
            code
        );
    }
}

mod lifecycle {
    mod integration_branches;

    use super::*;
    use std::fs;

    use super::forge::{executable, mock_forge};

    fn release(repo: &Repo, path: &std::ffi::OsStr) -> std::process::Output {
        release_with(repo, path, &[])
    }

    #[test]
    fn release_pr_skips_excluded_dependency_manifests_across_ecosystems() {
        let repo = Repo::init(&["-b", "main"]);
        let pattern = "templates/**/{Cargo.toml,package.json,pyproject.toml}";
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("[dependency-updates]\nexclude = ['{pattern}']\n"),
        )
        .unwrap();
        fs::create_dir_all(repo.0.join("templates/nested")).unwrap();
        fs::create_dir(repo.0.join("consumer")).unwrap();
        let manifests = [
            (
                "Cargo.toml",
                "[package]\nname = 'widget'\nversion = '1.0.0'\n",
                "[dependencies]\nwidget = \"^1.0.0\" # keep this comment\n",
            ),
            (
                "package.json",
                r#"{"name":"@scope/widget","version":"1.0.0"}"#,
                "{\n  \"dependencies\" : { \"@scope/widget\" : \"^1.0.0\" }\n}\n",
            ),
            (
                "pyproject.toml",
                "[project]\nname = 'widget'\nversion = '1.0.0'\n",
                "[project]\ndependencies = ['widget==1.0.0'] # keep this comment\n",
            ),
        ];
        for (file, release, consumer) in manifests {
            fs::write(repo.0.join(file), release).unwrap();
            fs::write(repo.0.join("consumer").join(file), consumer).unwrap();
            fs::write(repo.0.join("templates/nested").join(file), consumer).unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("feat: update widget");

        let path = mock_forge(&repo);
        let plan = release_with(&repo, &path, &["--dry-run", "--json"]);
        assert!(plan.status.success(), "{plan:?}");
        let doc: Value = serde_json::from_slice(&plan.stdout).unwrap();
        assert_eq!(
            doc["data"]["skippedDependencyUpdates"],
            json!(manifests.map(|(file, _, _)| json!({
                "path": format!("templates/nested/{file}"),
                "pattern": pattern
            })))
        );
        let steps = doc["data"]["steps"].as_array().unwrap();
        for (file, _, _) in manifests {
            assert!(
                steps
                    .iter()
                    .any(|step| step["action"] == format!("Edit consumer/{file}")),
                "{doc}"
            );
            assert!(
                steps.iter().any(|step| {
                    step["action"].as_str().unwrap().starts_with(&format!(
                        "Skip dependency rewrite in 'templates/nested/{file}'"
                    ))
                }),
                "{doc}"
            );
        }

        let out = release(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        let head = "bumpthis/release/main";
        for (file, _, consumer) in manifests {
            let excluded = format!("templates/nested/{file}");
            assert_eq!(
                repo.git(&["rev-parse", &format!("HEAD:{excluded}")]),
                repo.git(&["rev-parse", &format!("{head}:{excluded}")]),
            );
            assert_eq!(
                repo.git(&["show", &format!("{head}:consumer/{file}")]),
                consumer.replace("1.0.0", "1.1.0").trim_end()
            );
        }
        merge_prepared(&repo, MergeMethod::Squash);
        let out = publish_with(&repo, &path, "17", &["--dry-run"]);
        assert!(out.status.success(), "{out:?}");
    }

    #[test]
    fn release_pr_blocks_when_an_exclusion_matches_a_version_file_that_must_change() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[dependency-updates]\nexclude = ['**/package.json']",
        )
        .unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"1.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("fix: update widget");
        let before = repo.git(&["show-ref"]);

        let out = release_with(&repo, &mock_forge(&repo), &["--json"]);
        assert!(!out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["error"]["code"], "manifest.excluded_edit");
        assert_eq!(repo.git(&["show-ref"]), before);
        assert!(!repo.0.join("writes").exists());
    }

    #[test]
    fn github_release_only_rejects_publish_on_the_target_before_preparing() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "[publish]\n").unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("feat: first release");
        fs::remove_file(repo.0.join("bumpthis.toml")).unwrap();
        let path = mock_forge(&repo);
        let before = repo.git(&["show-ref"]);

        let out = release_with(&repo, &path, &["--github-release-only", "--json"]);

        assert_eq!(out.status.code(), Some(2), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["error"]["code"], "release.github_only_config", "{doc}");
        assert!(
            doc["error"]["message"]
                .as_str()
                .unwrap()
                .contains("[publish]")
        );
        assert_eq!(repo.git(&["show-ref"]), before);
        assert!(!repo.0.join("writes").exists());
    }

    #[test]
    fn calendar_release_checks_manifest_compatibility_before_writing() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "version-scheme = 'calver'\ncalver-pattern = 'YY.0M'\n",
        )
        .unwrap();
        fs::write(
            repo.0.join("Cargo.toml"),
            "[package]\nname = 'service'\nversion = '0.1.0'\n",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        let before = repo.git(&["show-ref"]);
        let out = release_with(&repo, &path, &["--json"]);
        assert!(!out.status.success(), "{out:?}");
        let json = String::from_utf8_lossy(&out.stdout);
        assert!(
            json.contains("Cargo.toml") && json.contains("26.02"),
            "{out:?}"
        );
        assert_eq!(repo.git(&["show-ref"]), before);
    }

    #[test]
    fn calendar_release_writes_and_tags_the_target_commit_period() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "version-scheme = 'calver'\ncalver-pattern = 'YY.0M'\nversion-files = [{ path = 'VERSION', updater = 'plain' }]\n",
        )
        .unwrap();
        fs::write(repo.0.join("VERSION"), "25.12\n").unwrap();
        repo.git(&["add", "."]);
        repo.git_with_env(
            &["commit", "-qm", "feat: ship the service"],
            &[("GIT_COMMITTER_DATE", "2026-04-01T22:00:00Z")],
        );
        repo.git(&["config", "receive.denyCurrentBranch", "updateInstead"]);
        let path = mock_forge(&repo);
        forge::release_api(&repo);
        let out = forge::cli(&repo)
            .current_dir(&repo.0)
            .args([
                "release-pr",
                "--project",
                "org/repo",
                "--target",
                "main",
                "--direct",
                "--write",
            ])
            .env("PATH", &path)
            .env("GITHUB_TOKEN", "fixture")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(repo.git(&["show", "main:VERSION"]), "26.04");
        assert_eq!(
            repo.git(&["rev-parse", "v26.04^{}"]),
            repo.git(&["rev-parse", "main"])
        );
        assert!(
            repo.git(&["show", "main:CHANGELOG.md"])
                .starts_with("# 26.04 (")
        );
    }

    #[test]
    fn four_part_writes_a_managed_release_and_plans_the_tag() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("VERSION"), "1.4.0.57\n").unwrap();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "version-scheme = 'four-part'\n[[version-files]]\npath = 'VERSION'\nupdater = 'plain'\n",
        ).unwrap();
        repo.git(&["add", "VERSION", "bumpthis.toml"]);
        repo.commit("chore: base");
        repo.git(&["tag", "v1.4.0.57"]);
        repo.commit("fix: correct search");
        let path = mock_forge(&repo);

        let rejected = release_with(&repo, &path, &["--dry-run", "--json", "--prerelease", "rc"]);
        assert!(!rejected.status.success(), "{rejected:?}");
        assert!(
            String::from_utf8_lossy(&rejected.stdout).contains("release.unsupported_prerelease"),
            "{rejected:?}"
        );

        let prepared = release(&repo, &path);
        assert!(prepared.status.success(), "{prepared:?}");
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:VERSION"]),
            "1.4.1.58"
        );
        merge_prepared(&repo, MergeMethod::MergeCommit);

        let preview = publish_with(&repo, &path, "17", &["--dry-run"]);
        assert!(preview.status.success(), "{preview:?}");
        assert!(
            String::from_utf8_lossy(&preview.stdout).contains("v1.4.1.58"),
            "{preview:?}"
        );
    }

    #[test]
    fn dry_run_previews_the_managed_files_without_creating_a_branch() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "package.json"]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        let before = repo.git(&["show-ref"]);
        let out = release_with(&repo, &path, &["--dry-run", "--json"]);
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["command"], "release-pr-plan");
        assert_eq!(doc["data"]["revision"], repo.git(&["rev-parse", "HEAD"]));
        assert!(doc["data"]["steps"].to_string().contains("CHANGELOG.md"));
        assert_eq!(repo.git(&["show-ref"]), before);
        assert!(release(&repo, &path).status.success());
        let again = release_with(&repo, &path, &["--dry-run"]);
        assert!(again.status.success(), "{again:?}");
        assert!(String::from_utf8_lossy(&again.stdout).contains("[done]"));
    }

    #[test]
    fn candidate_platform_mapping_keeps_the_release_tag_and_updates_the_file() {
        let repo = Repo::init(&["-b", "main"]);
        let config = "version-files = [{path='Info.plist', updater='plist'}]\n";
        fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
        fs::write(
            repo.0.join("Info.plist"),
            "<plist><dict><key>CFBundleShortVersionString</key><string>0.0.0</string><key>CFBundleVersion</key><string>1</string></dict></plist>",
        ).unwrap();
        fs::write(
            repo.0.join("pyproject.toml"),
            "[project]\nname='widget'\nversion='0.0.0'\n",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        forge::release_api(&repo);
        let before = repo.git(&["show-ref"]);
        let blocked = release_with(&repo, &path, &["--prerelease", "rc", "--dry-run", "--json"]);
        assert_eq!(blocked.status.code(), Some(2), "{blocked:?}");
        let doc: Value = serde_json::from_slice(&blocked.stdout).unwrap();
        assert_eq!(doc["data"]["versionTargets"][1]["target"], "apple");
        assert!(
            doc["data"]["versionTargets"][1]["blocker"]["suggestion"]
                .as_str()
                .unwrap()
                .contains("mapping")
        );
        let failed = release_with(&repo, &path, &["--prerelease", "rc"]);
        assert!(!failed.status.success(), "{failed:?}");
        assert_eq!(repo.git(&["show-ref"]), before);
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("{config}[version-targets.\".\".apple.mapping]\nrc='base'\n[version-targets.\".\".oci]\n"),
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: configure Apple candidates");
        let preview = release_with(&repo, &path, &["--prerelease", "rc", "--dry-run", "--json"]);
        assert!(preview.status.success(), "{preview:?}");
        let doc: Value = serde_json::from_slice(&preview.stdout).unwrap();
        let body = doc["data"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|step| step["action"].as_str())
            .find_map(|action| action.strip_prefix("Create pull request: "))
            .expect("release PR body");
        assert!(body.contains("## Features"), "{body}");
        assert!(!body.contains("oci:"), "{body}");
        assert!(!body.contains("apple:"), "{body}");
        let out = release_with(&repo, &path, &["--prerelease", "rc"]);
        assert!(out.status.success(), "{out:?}");
        assert!(
            repo.git(&["show", "bumpthis/release/main:Info.plist"])
                .contains("<string>0.1.0</string><key>CFBundleVersion</key><string>2</string>")
        );
        assert!(
            repo.git(&["show", "bumpthis/release/main:pyproject.toml"])
                .contains("version='0.1.0rc1'")
        );
        assert!(
            repo.git(&["show", "bumpthis/release/main:CHANGELOG.md"])
                .contains("0.1.0-rc.1")
        );
        merge_prepared(&repo, MergeMethod::MergeCommit);
        let release = publish_with(&repo, &path, "17", &["--json"]);
        assert!(release.status.success(), "{release:?}");
        assert_eq!(repo.git(&["tag", "--list"]), "v0.1.0-rc.1");
        let doc: Value = serde_json::from_slice(&release.stdout).unwrap();
        let oci = doc["data"]["versionTargets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|target| target["target"] == "oci")
            .unwrap();
        assert_eq!(oci["version"], "0.1.0-rc.1");
    }

    #[test]
    fn vscode_candidates_require_a_mapping_and_agree_with_explicit_npm() {
        let repo = Repo::init(&["-b", "main"]);
        let manifest = r#"{"name":"widget","version":"0.0.0","engines":{"vscode":"^1.90.0"}}"#;
        fs::write(repo.0.join("package.json"), manifest).unwrap();
        fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        forge::release_api(&repo);
        let blocked = release_with(&repo, &path, &["--prerelease", "rc", "--dry-run", "--json"]);
        assert_eq!(blocked.status.code(), Some(2), "{blocked:?}");
        let doc: Value = serde_json::from_slice(&blocked.stdout).unwrap();
        let targets = doc["data"]["versionTargets"].as_array().unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0]["target"], "vscode");
        let suggestion = targets[0]["suggestion"].as_str().unwrap();
        assert!(suggestion.contains("0.1.0"), "{suggestion}");
        assert!(
            suggestion.contains("vsce publish --pre-release"),
            "{suggestion}"
        );

        let mapping = "[version-targets.\".\".vscode.mapping]\nrc = 'base'\n";
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("{mapping}[version-targets.\".\".npm]\n"),
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: select both targets");
        let before = repo.git(&["show-ref"]);
        let failed = release_with(&repo, &path, &["--prerelease", "rc", "--json"]);
        assert!(!failed.status.success(), "{failed:?}");
        let output = String::from_utf8_lossy(&failed.stdout);
        assert!(
            output.contains("0.1.0 for VS Code and 0.1.0-rc.1 for npm"),
            "{failed:?}"
        );
        assert_eq!(repo.git(&["show-ref"]), before);
        assert_eq!(repo.git(&["show", ":package.json"]), manifest);

        fs::write(repo.0.join("bumpthis.toml"), mapping).unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: select VS Code candidates");
        let out = release_with(&repo, &path, &["--prerelease", "rc"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:package.json"]),
            manifest.replace("0.0.0", "0.1.0")
        );
    }

    #[test]
    fn managed_release_requires_explicit_selectors_for_a_maven_reactor() {
        let repo = Repo::init(&["-b", "main"]);
        let parent = "<project><groupId>example</groupId><artifactId>parent</artifactId><version>1.0.0</version><packaging>pom</packaging><modules><module>api</module></modules></project>";
        let child = "<project><parent><groupId>example</groupId><artifactId>parent</artifactId><version>1.0.0</version></parent><artifactId>api</artifactId></project>";
        fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
        fs::create_dir(repo.0.join("api")).unwrap();
        fs::write(repo.0.join("pom.xml"), parent).unwrap();
        fs::write(repo.0.join("api/pom.xml"), child).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure the reactor");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("feat: extend the API");
        let path = mock_forge(&repo);
        forge::release_api(&repo);

        assert_release_target_stops_before_writing(&repo, &path, "Maven reactor", "version-files");

        fs::write(
            repo.0.join("bumpthis.toml"),
            "version-files = [
              { path = 'pom.xml', updater = 'xml', key = '/project/version' },
              { path = 'api/pom.xml', updater = 'xml', key = '/project/parent/version' },
            ]",
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: configure reactor versions");
        let out = release_with(&repo, &path, &[]);
        assert!(out.status.success(), "{out:?}");
        for (file, before) in [("pom.xml", parent), ("api/pom.xml", child)] {
            assert_eq!(
                repo.git(&["show", &format!("bumpthis/release/main:{file}")]),
                before.replace("1.0.0", "1.1.0")
            );
        }
    }

    #[test]
    fn managed_release_preserves_a_maven_revision_expression() {
        let repo = Repo::init(&["-b", "main"]);
        let pom = "<project><artifactId>example</artifactId><version>${revision}</version><properties><revision>1.3.0</revision></properties></project>";
        fs::write(repo.0.join("pom.xml"), pom).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure Maven");
        repo.git(&["tag", "v1.3.0"]);
        fs::write(repo.0.join("README.md"), "# API\n").unwrap();
        repo.git(&["add", "README.md"]);
        repo.commit("feat: extend the API");
        let path = mock_forge(&repo);
        forge::release_api(&repo);

        assert_release_target_stops_before_writing(&repo, &path, "property expression", "revision");

        fs::write(
            repo.0.join("bumpthis.toml"),
            "version-files = [{ path = 'pom.xml', updater = 'xml', key = '/project/properties/revision' }]",
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: select the Maven revision property");
        let out = release_with(&repo, &path, &[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:pom.xml"]),
            pom.replace("1.3.0", "1.4.0")
        );
    }

    #[test]
    fn managed_release_keeps_an_inherited_maven_parent_version() {
        let repo = Repo::init(&["-b", "main"]);
        let pom = "<project><parent><groupId>example</groupId><artifactId>parent</artifactId><version>1.0.0</version></parent><artifactId>api</artifactId></project>";
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[components.api]\npath = 'api'\n",
        )
        .unwrap();
        fs::create_dir(repo.0.join("api")).unwrap();
        fs::write(repo.0.join("api/pom.xml"), pom).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure the child component");
        repo.git(&["tag", "api-v1.0.0"]);
        fs::write(repo.0.join("api/README.md"), "# API\n").unwrap();
        repo.git(&["add", "api/README.md"]);
        repo.commit("feat: extend the API");
        let path = mock_forge(&repo);
        forge::release_api(&repo);

        let out = release_with(&repo, &path, &[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:api/pom.xml"]),
            pom
        );
    }

    #[test]
    fn managed_release_refuses_a_go_v2_module_without_a_major_suffix() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
        fs::write(repo.0.join("go.mod"), "module example.com/api\n").unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure the module");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("feat!: replace the API");
        let path = mock_forge(&repo);
        forge::release_api(&repo);

        assert_release_target_stops_before_writing(
            &repo,
            &path,
            "module example.com/api`",
            "module example.com/api/v2",
        );
    }

    fn assert_release_target_stops_before_writing(
        repo: &Repo,
        path: &std::ffi::OsStr,
        reason: &str,
        fix: &str,
    ) {
        let refs = repo.git(&["show-ref"]);
        let index = repo.git(&["write-tree"]);
        let out = release_with(repo, path, &["--json"]);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let error = &doc["error"];
        assert_eq!(error["code"], "release.version_target");
        assert!(
            error["message"].as_str().unwrap().contains(reason),
            "{error}"
        );
        assert!(
            error["suggestion"].as_str().unwrap().contains(fix),
            "{error}"
        );
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert_eq!(repo.git(&["write-tree"]), index);
        repo.git(&["diff", "--quiet"]);
        assert!(!repo.0.join("writes").exists());
    }

    #[test]
    fn managed_candidate_checks_npm_ranges_against_the_prerelease() {
        for (range, satisfied) in [(">=0.0.0 <1", false), (">=0.1.0-rc.1 <1", true)] {
            let repo = Repo::init(&["-b", "main"]);
            fs::create_dir(repo.0.join("companion")).unwrap();
            for (file, contents) in [
                (
                    "package.json",
                    r#"{"name":"widget","version":"0.0.0"}"#.to_owned(),
                ),
                (
                    "companion/package.json",
                    format!(r#"{{"name":"companion","peerDependencies":{{"widget":"{range}"}}}}"#),
                ),
            ] {
                fs::write(repo.0.join(file), contents).unwrap();
            }
            repo.git(&["add", "."]);
            repo.commit("feat: first release");
            let path = mock_forge(&repo);
            forge::release_api(&repo);
            let result = release_with(&repo, &path, &["--prerelease", "rc", "--dry-run", "--json"]);
            let doc: Value = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(result.status.success(), satisfied, "{doc}");
            if !satisfied {
                let blocked = doc["data"]["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|step| step["state"] == "blocked")
                    .unwrap();
                let message = blocked["action"].as_str().unwrap();
                assert!(
                    message.contains("error[manifest.invalid]")
                        && message.contains("'0.1.0-rc.1' does not satisfy"),
                    "{message}"
                );
            }
        }
    }

    #[test]
    fn managed_candidate_writes_platform_versions_to_their_own_fields() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "version-files = [{path='demo.gemspec', updater='ruby'}]\n[version-targets.\".\".chrome.mapping]\nrc = 'base'\n",
        )
        .unwrap();
        for (path, contents) in [
            (
                "pom.xml",
                "<project><artifactId>demo</artifactId><version>0.0.0</version></project>",
            ),
            (
                "Chart.yaml",
                "apiVersion: v2\nname: demo\nversion: 0.0.0\nappVersion: 5.0.0\n",
            ),
            (
                "demo.gemspec",
                "Gem::Specification.new do |s|\n  s.version = '0.0.0'\nend\n",
            ),
            (
                "manifest.json",
                r#"{"manifest_version":3,"name":"Demo","version":"0.0.1"}"#,
            ),
        ] {
            fs::write(repo.0.join(path), contents).unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        forge::release_api(&repo);
        let out = release_with(&repo, &path, &["--prerelease", "rc"]);
        assert!(out.status.success(), "{out:?}");
        for (file, version) in [
            ("pom.xml", "<version>0.1.0-RC1</version>"),
            ("Chart.yaml", "version: 0.1.0-rc.1\nappVersion: 5.0.0"),
            ("demo.gemspec", "s.version = '0.1.0.rc1'"),
            ("manifest.json", r#""version":"0.1.0""#),
        ] {
            let prepared = repo.git(&["show", &format!("bumpthis/release/main:{file}")]);
            assert!(prepared.contains(version), "{file}: {prepared}");
        }
    }

    fn direct_fixture() -> (Repo, std::ffi::OsString) {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "package.json"]);
        repo.commit("feat: first release");
        repo.git(&["config", "receive.denyCurrentBranch", "updateInstead"]);
        let path = mock_forge(&repo);
        forge::release_api(&repo);
        (repo, path)
    }

    #[test]
    fn sequential_release_planning_rejects_prereleases_before_creating_a_branch() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "version-scheme = 'sequential'",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        let path = mock_forge(&repo);
        let before = repo.git(&["show-ref"]);
        let out = release_with(&repo, &path, &["--dry-run", "--prerelease", "rc"]);
        assert!(!out.status.success(), "{out:?}");
        let blocked = String::from_utf8_lossy(&out.stdout);
        assert!(blocked.contains("release.invalid_channel"), "{out:?}");
        assert!(blocked.contains("Remove --prerelease"), "{out:?}");
        assert_eq!(repo.git(&["show-ref"]), before);
    }

    #[test]
    fn sequential_release_writes_a_plain_version_and_an_integer_tag() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("VERSION"), "118\n").unwrap();
        fs::write(
            repo.0.join("bumpthis.toml"),
            r#"version-scheme = "sequential"
tag-template = "release-{version}"
version-files = [{ path = "VERSION", updater = "plain" }]
"#,
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: previous release");
        repo.git(&["tag", "release-118"]);
        repo.commit("fix: deploy the next version");
        repo.git(&["config", "receive.denyCurrentBranch", "updateInstead"]);
        let path = mock_forge(&repo);
        forge::release_api(&repo);
        let out = release_with(&repo, &path, &["--direct"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(repo.git(&["show", "main:VERSION"]), "119");
        assert!(
            repo.git(&["show", "main:CHANGELOG.md"])
                .starts_with("# 119 (")
        );
        assert_eq!(repo.git(&["tag", "--list", "release-119"]), "release-119");
    }

    #[test]
    fn release_previews_and_writes_the_plugin_version_file() {
        for direct in [false, true] {
            let (repo, path) = direct_fixture();
            edition::install(&repo, edition::FILE);
            let mode = if direct { &["--direct"][..] } else { &[][..] };
            let preview = release_with(&repo, &path, &[mode, &["--dry-run"]].concat());
            assert!(preview.status.success(), "{preview:?}");
            assert!(
                String::from_utf8_lossy(&preview.stdout).contains("EDITION"),
                "{preview:?}"
            );
            assert_eq!(repo.git(&["show", "main:EDITION"]), "edition 1.0.0");
            let result = release_with(&repo, &path, mode);
            assert!(result.status.success(), "{result:?}");
            let branch = if direct {
                "main"
            } else {
                "bumpthis/release/main"
            };
            assert_eq!(
                repo.git(&["show", &format!("{branch}:EDITION")]),
                "edition 0.1.0"
            );
        }
    }

    #[test]
    fn relative_hook_runs_from_the_private_checkout() {
        let (repo, path) = direct_fixture();
        let program = if cfg!(windows) { "whoami.exe" } else { "true" };
        let source = if cfg!(windows) {
            std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join("System32/whoami.exe")
        } else {
            std::path::PathBuf::from("/usr/bin/true")
        };
        fs::create_dir(repo.0.join("tools")).unwrap();
        let hook = repo.0.join("tools").join(program);
        fs::copy(source, &hook).unwrap();
        fs::write(repo.0.join("bumpthis.toml"), format!(
            "[release-commands.before-commit]\nargv = ['tools/{program}']\npaths = ['generated.txt']\n"
        )).unwrap();
        repo.git(&["add", "tools", "bumpthis.toml"]);
        repo.commit("chore: configure relative hook");
        fs::remove_file(hook).unwrap();
        let out = release(&repo, &path);
        assert!(out.status.success(), "{out:?}");
    }

    #[test]
    fn direct_release_lands_the_plan_and_publishes_once() {
        let (repo, path) = direct_fixture();
        fs::write(
            repo.0.join("bumpthis.toml"),
            r#"[release-commands.before-commit]
argv = ["git", "log", "-1", "--format=release & revision %H", "--output=release record.txt"]
paths = ["release record.txt"]
"#,
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: record the release source");
        let source = repo.git(&["rev-parse", "HEAD"]);
        let before = repo.git(&["show-ref"]);
        let preview = release_with(&repo, &path, &["--direct", "--dry-run"]);
        assert!(preview.status.success(), "{preview:?}");
        assert_eq!(repo.git(&["show-ref"]), before);
        let result = release_with(&repo, &path, &["--direct", "--json"]);
        assert!(result.status.success(), "{result:?}");
        let commit = repo.git(&["rev-parse", "main"]);
        assert_eq!(
            repo.git(&["show", "main:release record.txt"]),
            format!("release & revision {source}")
        );
        assert_eq!(repo.git(&["rev-parse", "v0.1.0^{}"]), commit);
        assert!(
            repo.git(&["show", "main:CHANGELOG.md"])
                .contains("first release")
        );
        assert!(repo.git(&["show", "main:package.json"]).contains("0.1.0"));
        let doc: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(doc["data"]["commit"], commit);
        let schema = serde_json::from_str(include_str!("../schema/output-v1.json")).unwrap();
        let validator = jsonschema::validator_for(&schema).unwrap();
        assert!(validator.is_valid(&doc), "{doc}");
        assert!(repo.0.join("release-v0.1.0").exists());
        assert_eq!(repo.git(&["branch", "--list", "bumpthis/*"]), "");
        let again = release_with(&repo, &path, &["--direct", "--json"]);
        assert!(again.status.success(), "{again:?}");
        let idle: Value = serde_json::from_slice(&again.stdout).unwrap();
        assert!(validator.is_valid(&idle), "{idle}");
        assert_eq!(idle["data"]["tags"], json!([]));
        assert_eq!(repo.git(&["rev-parse", "main"]), commit);
    }

    #[test]
    fn bitbucket_direct_recovers_a_pending_push_before_tagging() {
        for advance in [false, true] {
            let (repo, path) = direct_fixture();
            let args = ["--direct", "--forge", "bitbucket"];
            repo.git(&["config", "receive.advertiseAtomic", "false"]);
            repo.git(&["config", "receive.denyCurrentBranch", "refuse"]);
            assert!(!release_with(&repo, &path, &args).status.success());
            let pending = repo.git(&["rev-parse", "bumpthis/pending/main"]);
            assert!(repo.git(&["tag", "--list"]).is_empty());
            if advance {
                repo.commit("fix: additional change");
            }
            let before = repo.git(&["show-ref"]);
            let preview = release_with(
                &repo,
                &path,
                &["--direct", "--forge", "bitbucket", "--dry-run"],
            );
            assert!(preview.status.success(), "{preview:?}");
            assert_eq!(repo.git(&["show-ref"]), before);
            repo.git(&["config", "receive.denyCurrentBranch", "updateInstead"]);
            let out = release_with(&repo, &path, &args);
            assert!(out.status.success(), "{out:?}");
            let released = repo.git(&["rev-parse", "v0.1.0^{}"]);
            assert_eq!(released == pending, !advance);
            assert_eq!(repo.git(&["rev-parse", "main"]), released);
            assert!(
                repo.git(&["branch", "--list", "bumpthis/pending/main"])
                    .is_empty()
            );
            assert!(release_with(&repo, &path, &args).status.success());
            assert_eq!(repo.git(&["rev-parse", "main"]), released);
        }
    }

    #[test]
    fn bitbucket_preserves_pending_after_tag_and_target_rewrite() {
        rewritten_bitbucket_release(Evidence::VersionTag);
    }

    #[test]
    fn bitbucket_preserves_pending_after_package_and_target_rewrite() {
        rewritten_bitbucket_release(Evidence::Package);
    }

    #[test]
    fn bitbucket_preserves_pending_after_major_tag_and_target_rewrite() {
        rewritten_bitbucket_release(Evidence::MajorTag);
    }

    /// The only publication record that remains after the rewrite.
    #[derive(PartialEq)]
    enum Evidence {
        VersionTag,
        MajorTag,
        Package,
    }

    fn rewritten_bitbucket_release(evidence: Evidence) {
        let after_package = evidence == Evidence::Package;
        let (repo, path) = direct_fixture();
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        fs::write(repo.0.join("package.json"), r#"{"name":"widget","version":"0.0.0","publishConfig":{"registry":"https://registry.invalid/"}}"#).unwrap();
        fs::write(repo.0.join("bumpthis.toml"), format!("major-tag = {}\n[publish]\n'.' = 'npm'\n[release-commands.after-publication]\nargv = ['git', 'rev-parse', '--verify', 'missing-ref']\n", evidence == Evidence::MajorTag)).unwrap();
        repo.git(&["add", "package.json", "bumpthis.toml"]);
        repo.commit("chore: configure publication");
        if !after_package {
            fs::write(repo.0.join("fail-widget"), "").unwrap();
        }
        let run = || release_with(&repo, &path, &["--direct", "--forge", "bitbucket"]);
        let first = run();
        assert!(!first.status.success(), "{first:?}");
        let release = repo.git(&["rev-parse", "bumpthis/pending/main"]);
        assert_eq!(repo.git(&["rev-parse", "v0.1.0^{}"]), release);
        let uploads = || fs::read_to_string(repo.0.join("uploads")).unwrap_or_default();
        assert_eq!(uploads(), if after_package { "widget\n" } else { "" });

        repo.git(&["reset", "--hard", "main^"]);
        if after_package {
            // The registry can be the only remaining publication record.
            repo.git(&["tag", "-d", "v0.1.0"]);
        } else {
            fs::remove_file(repo.0.join("fail-widget")).unwrap();
            repo.commit("fix: replacement history");
        }
        if evidence == Evidence::MajorTag {
            assert_eq!(repo.git(&["rev-parse", "v0"]), release);
            repo.git(&["tag", "-d", "v0.1.0"]);
        }
        let refs = repo.git(&["show-ref"]);
        let retry = run();
        assert!(!retry.status.success(), "{retry:?}");
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert!(
            String::from_utf8_lossy(&retry.stderr).contains("outside the target"),
            "{retry:?}"
        );
        assert_eq!(uploads(), if after_package { "widget\n" } else { "" });
    }

    #[test]
    fn direct_dry_run_previews_change_file_and_recovery_branch_writes() {
        let (repo, path) = direct_fixture();
        let change = repo.0.join(".changeset/widget.md");
        fs::create_dir(repo.0.join(".changeset")).unwrap();
        let contents = "---\n'.': patch\n---\n\nWidget release.\n";
        fs::write(&change, contents).unwrap();
        fs::write(repo.0.join("bumpthis.toml"), "draft = false\n").unwrap();
        repo.git(&["add", ".changeset", "bumpthis.toml"]);
        repo.commit("chore: describe widget release");

        let before = repo.git(&["show-ref"]);
        let preview = release_with(
            &repo,
            &path,
            &["--direct", "--dry-run", "--github-actions-signing"],
        );
        assert!(preview.status.success(), "{preview:?}");
        let report = String::from_utf8(preview.stdout).unwrap();
        let cleanup = "[planned] Remove bumpthis/pending/main after successful publication";
        let actions = [
            "[planned] Remove .changeset/widget.md",
            "[not verifiable] Final release commit ID",
            "[planned] Push release commit to main and create bumpthis/pending/main atomically",
            "[planned] Annotated tag",
            "[planned] Forge release",
            cleanup,
        ];
        let mut lines = report.lines();
        for action in actions {
            assert!(
                lines.any(|line| line.starts_with(action)),
                "{action}: {report}"
            );
        }
        assert_eq!(repo.git(&["show-ref"]), before);
        assert_eq!(fs::read_to_string(&change).unwrap(), contents);
        assert!(!repo.0.join("writes").exists());

        fs::write(repo.0.join("interrupt"), "").unwrap();
        let interrupted = release_with(&repo, &path, &["--direct"]);
        assert!(!interrupted.status.success());
        let refs = repo.git(&["show-ref"]);
        let writes = fs::read(repo.0.join("writes")).unwrap();
        assert_eq!(
            repo.git(&["rev-parse", "bumpthis/pending/main"]),
            repo.git(&["rev-parse", "main"])
        );
        assert!(!change.exists());
        let resumed = release_with(&repo, &path, &["--direct", "--dry-run"]);
        assert!(resumed.status.success(), "{resumed:?}");
        let report = String::from_utf8(resumed.stdout).unwrap();
        assert!(report.contains("Resume publication of the landed release commit"));
        assert!(report.contains(cleanup));
        assert!(!report.contains("Push release commit"));
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
    }

    #[test]
    fn direct_release_retries_only_the_publication_command() {
        let (repo, path) = direct_fixture();
        fs::write(repo.0.join("package.json"), r#"{"name":"widget","version":"0.0.0","publishConfig":{"registry":"https://registry.invalid/"}}"#).unwrap();
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!(
                r#"
[publish]
'.' = 'npm'
[release-commands.before-commit]
argv = ["sh", "generate.sh", {0}]
paths = ["generated.txt"]
[release-commands.after-publication]
argv = ["sh", "after.sh", {0}]
"#,
                json!(
                    repo.0
                        .to_str()
                        .unwrap()
                        .replace(std::path::MAIN_SEPARATOR, "/")
                )
            ),
        )
        .unwrap();
        fs::write(
            repo.0.join("generate.sh"),
            r#"set -eu
test ! -e "$1/generated-once"
touch "$1/generated-once"
cat CHANGELOG.md > generated.txt
"#,
        )
        .unwrap();
        fs::write(
            repo.0.join("after.sh"),
            r#"set -eu
cmp CHANGELOG.md generated.txt
test -e "$1/release-v0.1.0"
test -e "$1/npm-widget"
git rev-parse HEAD >> "$1/after-attempts"
test -e "$1/allow-after"
"#,
        )
        .unwrap();
        repo.git(&[
            "add",
            "package.json",
            "bumpthis.toml",
            "generate.sh",
            "after.sh",
        ]);
        repo.commit("chore: configure release commands");

        let preview = || {
            let refs = repo.git(&["show-ref"]);
            let writes = fs::read(repo.0.join("writes")).ok();
            let out = release_with(&repo, &path, &["--direct", "--dry-run"]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(repo.git(&["show-ref"]), refs);
            assert_eq!(fs::read(repo.0.join("writes")).ok(), writes);
            String::from_utf8(out.stdout).unwrap()
        };
        let report = preview();
        let mut lines = report.lines();
        for action in [
            "Before release commit",
            "Generated file generated.txt",
            "Push release commit",
            "Package widget@",
            "After publication",
            "Remove bumpthis/pending/main",
        ] {
            assert!(
                lines.any(|line| line.contains(action)),
                "{action}: {report}"
            );
        }
        // The generated file changes the commit, so its ID is unknown before the write.
        assert!(report.contains("[not verifiable] Final release commit ID"));
        assert!(report.contains("[planned] Annotated tag v0.1.0 at the new release commit\n"));
        assert!(!repo.0.join("generated-once").exists());
        assert!(!repo.0.join("after-attempts").exists());

        let first = release_with(&repo, &path, &["--direct"]);
        assert!(!first.status.success(), "{first:?}");
        let commit = repo.git(&["rev-parse", "bumpthis/pending/main"]);
        assert_eq!(repo.git(&["rev-parse", "v0.1.0^{}"]), commit);
        let attempts = repo.0.join("after-attempts");
        assert_eq!(
            fs::read_to_string(&attempts).unwrap(),
            format!("{commit}\n")
        );
        repo.commit("feat: newer change");
        let later = repo.git(&["rev-parse", "main"]);
        let report = preview();
        assert!(!report.contains("Before release commit"));
        assert!(report.contains("After publication"));
        assert!(report.contains(&format!("[done] Annotated tag v0.1.0 at {commit}")));
        assert_eq!(
            fs::read_to_string(&attempts).unwrap(),
            format!("{commit}\n")
        );

        fs::write(repo.0.join("allow-after"), "").unwrap();
        let retry = release_with(&repo, &path, &["--direct"]);
        assert!(retry.status.success(), "{retry:?}");
        assert_eq!(
            fs::read_to_string(attempts).unwrap(),
            format!("{commit}\n{commit}\n")
        );
        assert_eq!(
            fs::read_to_string(repo.0.join("uploads")).unwrap(),
            "widget\n"
        );
        assert_eq!(repo.git(&["rev-parse", "main"]), later);
        assert_eq!(repo.git(&["branch", "--list", "bumpthis/pending/*"]), "");
    }

    #[test]
    fn direct_release_reports_missing_notification_settings_and_finishes_publication() {
        let (repo, path) = direct_fixture();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[notifications]\nteam = 'slack'",
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: configure release announcements");

        let preview = release_with(&repo, &path, &["--direct", "--dry-run"]);
        assert!(
            String::from_utf8_lossy(&preview.stdout)
                .contains("[blocked] Check notification settings for team"),
            "{preview:?}"
        );

        let out = release_with(&repo, &path, &["--direct", "--json"]);
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["data"]["notifications"]["team"], "failed");
        assert_eq!(
            repo.git(&["rev-parse", "v0.1.0^{}"]),
            repo.git(&["rev-parse", "main"])
        );
        assert!(repo.0.join("release-v0.1.0").exists());
        assert_eq!(repo.git(&["branch", "--list", "bumpthis/pending/*"]), "");
    }

    #[test]
    fn direct_release_recovers_the_older_plan_before_preparing_new_changes() {
        let (repo, path) = direct_fixture();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[publish]\n'.' = 'npm'\n[notifications]\nteam = 'slack'",
        )
        .unwrap();
        fs::write(repo.0.join("package.json"), r#"{"name":"widget","version":"0.0.0","publishConfig":{"registry":"https://registry.invalid/"}}"#).unwrap();
        repo.git(&["add", "bumpthis.toml", "package.json"]);
        repo.commit("chore: configure package publishing");
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        fs::write(repo.0.join("interrupt"), "").unwrap();
        let first = release_with(&repo, &path, &["--direct"]);
        assert!(!first.status.success());
        let release_commit = repo.git(&["rev-parse", "bumpthis/pending/main"]);
        assert_eq!(repo.git(&["rev-parse", "main"]), release_commit);
        assert!(!repo.0.join("release-v0.1.0").exists());
        repo.commit("feat: next release");
        let later = repo.git(&["rev-parse", "main"]);
        let managed = release(&repo, &path);
        assert!(!managed.status.success(), "{managed:?}");
        assert!(String::from_utf8_lossy(&managed.stderr).contains("pending direct release"));
        fs::remove_file(repo.0.join("interrupt")).unwrap();
        fs::write(repo.0.join("fail-widget"), "").unwrap();
        let package_failure = release_with(&repo, &path, &["--direct"]);
        assert!(!package_failure.status.success());
        assert!(repo.0.join("release-v0.1.0").exists());
        assert_eq!(
            repo.git(&["rev-parse", "bumpthis/pending/main"]),
            release_commit
        );
        fs::remove_file(repo.0.join("fail-widget")).unwrap();
        let retry = release_with(&repo, &path, &["--direct"]);
        assert!(retry.status.success(), "{retry:?}");
        let report = String::from_utf8_lossy(&retry.stderr);
        assert!(report.contains("Notification team: skipped"), "{report}");
        assert!(!report.contains("--resend"), "{report}");
        assert_eq!(repo.git(&["rev-parse", "main"]), later);
        assert_eq!(repo.git(&["rev-parse", "v0.1.0^{}"]), release_commit);
        assert_eq!(repo.git(&["tag", "--list"]), "v0.1.0");
        assert_eq!(
            fs::read_to_string(repo.0.join("uploads")).unwrap(),
            "widget\n"
        );
    }

    #[test]
    fn direct_publication_preflight_stops_before_updating_refs() {
        for (forge, config, registry, reason) in [
            ("gitlab", "draft = true", "", "DraftAssets"),
            (
                "github",
                "[publish]\n'.' = 'npm'",
                r#","publishConfig":{"registry":123}"#,
                "Invalid npm publish registry",
            ),
        ] {
            let (repo, path) = direct_fixture();
            fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
            fs::write(
                repo.0.join("package.json"),
                format!(r#"{{"name":"widget","version":"0.0.0"{registry}}}"#),
            )
            .unwrap();
            repo.git(&["add", "bumpthis.toml", "package.json"]);
            repo.commit("chore: configure publication");
            let refs = repo.git(&["show-ref"]);
            let result = release_with(&repo, &path, &["--direct", "--forge", forge]);
            assert!(!result.status.success());
            assert!(
                String::from_utf8_lossy(&result.stderr).contains(reason),
                "{result:?}"
            );
            assert_eq!(repo.git(&["show-ref"]), refs);
            assert!(!repo.0.join("release-v0.1.0").exists());
        }
    }

    #[test]
    fn direct_retry_uses_the_summary_in_the_landed_commit() {
        let (repo, path) = direct_fixture();
        let changelog = repo.run("changelog", &[]);
        let canonical = String::from_utf8(changelog.stdout).unwrap();
        let summary = "> **Generated summary:** First release of widget.";
        let accepted = canonical.replacen('\n', &format!("\n\n{summary}\n"), 1);
        fs::write(repo.0.join("accepted.md"), accepted.replace('\n', "\r\n")).unwrap();
        let flags = ["--direct", "--accept-summary", "accepted.md"];
        fs::write(repo.0.join("interrupt"), "").unwrap();
        let first = release_with(&repo, &path, &flags);
        assert!(!first.status.success());
        assert_eq!(repo.git(&["tag", "--list"]), "v0.1.0", "{first:?}");
        fs::remove_file(repo.0.join("accepted.md")).unwrap();
        fs::remove_file(repo.0.join("interrupt")).unwrap();
        let retry = release_with(&repo, &path, &flags);
        assert!(retry.status.success(), "{retry:?}");
        let record: Value =
            serde_json::from_slice(&fs::read(repo.0.join("release-v0.1.0")).unwrap()).unwrap();
        assert!(record["body"].as_str().unwrap().contains(summary));
        assert_eq!(repo.git(&["branch", "--list", "bumpthis/pending/*"]), "");
    }

    #[test]
    fn direct_release_reports_a_protected_branch_before_creating_tags() {
        let (repo, path) = direct_fixture();
        repo.git(&["config", "receive.denyCurrentBranch", "refuse"]);
        let before = repo.git(&["show-ref"]);
        let result = release_with(&repo, &path, &["--direct"]);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("Target push rejected"),
            "{result:?}"
        );
        assert_eq!(repo.git(&["show-ref"]), before);
        assert!(!repo.0.join("release-v0.1.0").exists());
    }

    #[test]
    fn direct_release_preserves_a_target_that_moves_at_push_time() {
        let (repo, path) = direct_fixture();
        fs::write(repo.0.join("racing-head"), repo.git(&["rev-parse", "main"])).unwrap();
        let result = release_with(&repo, &path, &["--direct"]);
        assert!(!result.status.success(), "{result:?}");
        assert_eq!(
            repo.git(&["log", "-1", "--format=%s", "main"]),
            "feat: racing change"
        );
        assert_eq!(repo.git(&["tag", "--list"]), "");
        assert_eq!(repo.git(&["branch", "--list", "bumpthis/pending/*"]), "");
    }

    #[test]
    fn direct_release_rejects_candidate_promotion_and_verified_artifacts_before_push() {
        let (repo, path) = direct_fixture();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "verification = { artifacts = { '.' = ['widget.bin'] } }",
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: configure verified artifacts");
        let before = repo.git(&["show-ref"]);
        for flags in [
            &["--direct", "--prerelease", "rc"][..],
            &["--direct", "--promote", "17"],
            &["--direct"],
        ] {
            let result = release_with(&repo, &path, flags);
            assert!(!result.status.success(), "{result:?}");
            if flags.len() == 1 {
                assert!(
                    String::from_utf8_lossy(&result.stderr).contains("verified artifacts"),
                    "{result:?}"
                );
            }
            assert_eq!(repo.git(&["show-ref"]), before);
        }
    }

    #[test]
    fn direct_release_names_an_open_managed_pull() {
        let (repo, path) = direct_fixture();
        assert!(release(&repo, &path).status.success());
        let before = repo.git(&["show-ref"]);
        let out = release_with(&repo, &path, &["--direct"]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("#17"),
            "{out:?}"
        );
        assert_eq!(repo.git(&["show-ref"]), before);
    }

    #[test]
    fn before_commit_command_reads_planned_files_and_dry_run_only_lists_it() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!(
                r#"
[release-commands.before-commit]
argv = ["sh", "generate.sh", {}]
paths = ["release.txt", "revision.txt", "stamp.txt"]
"#,
                json!(
                    repo.0
                        .join("command-ran")
                        .to_str()
                        .unwrap()
                        .replace(std::path::MAIN_SEPARATOR, "/")
                )
            ),
        )
        .unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        fs::create_dir(repo.0.join(".changeset")).unwrap();
        fs::write(
            repo.0.join(".changeset/widget.md"),
            "---\n'.': minor\n---\n\nWidget release.\n",
        )
        .unwrap();
        fs::write(repo.0.join(".gitattributes"), "stamp.txt text eol=crlf\n").unwrap();
        fs::write(repo.0.join("stamp.txt"), "old\n").unwrap();
        fs::write(
            repo.0.join("generate.sh"),
            r#"set -eu
test -z "${GITHUB_TOKEN:-}"
test "$BUMPTHIS_RELEASE_VERSIONS" = '{".":"0.1.0"}'
test ! -e .changeset/widget.md
touch "$1"
cat CHANGELOG.md > release.txt
git rev-parse HEAD > revision.txt
test -z "$(git remote)"
git ls-files --eol stamp.txt | grep -q w/crlf
sed -i s/old/new/ stamp.txt
"#,
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        let refs = repo.git(&["show-ref"]);
        let preview = release_with(&repo, &path, &["--dry-run"]);
        assert!(preview.status.success(), "{preview:?}");
        let plan = String::from_utf8(preview.stdout).unwrap();
        assert!(
            plan.contains("[planned] Remove .changeset/widget.md"),
            "{plan}"
        );
        assert!(plan.contains("generate.sh"), "{plan}");
        assert!(
            plan.contains("[not verifiable] Generated file release.txt"),
            "{plan}"
        );
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert!(repo.0.join(".changeset/widget.md").is_file());
        assert!(repo.run("next", &[]).status.success());
        assert!(!repo.0.join("command-ran").exists());
        let out = release(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:release.txt"]),
            repo.git(&["show", "bumpthis/release/main:CHANGELOG.md"])
        );
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:revision.txt"]),
            repo.git(&["rev-parse", "HEAD"])
        );
        let raw = Command::new("git")
            .current_dir(&repo.0)
            .args(["show", "bumpthis/release/main:stamp.txt"])
            .output()
            .unwrap();
        assert_eq!(raw.stdout, b"new\n");
        assert!(repo.0.join("command-ran").exists());
        assert!(!repo.0.join("release.txt").exists());
        repo.git(&["checkout", "bumpthis/release/main"]);
        assert!(
            repo.git(&["status", "--porcelain", "--", "stamp.txt"])
                .is_empty()
        );
    }

    #[test]
    fn idle_component_changelogs_are_reserved_before_running_a_command() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            r#"
components.api.path = "api"
components.web.path = "web"
changelog-files.web = "docs/web.md"
release-commands.before-commit = { argv = ["false"], paths = ["docs/web.md"] }
"#,
        )
        .unwrap();
        for name in ["api", "web"] {
            fs::create_dir(repo.0.join(name)).unwrap();
            fs::write(
                repo.0.join(name).join("package.json"),
                json!({"name":name,"version":"1.0.0"}).to_string(),
            )
            .unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        for tag in ["api-v1.0.0", "web-v1.0.0"] {
            repo.git(&["tag", tag]);
        }
        fs::write(repo.0.join("api/file"), "fix").unwrap();
        repo.git(&["add", "api/file"]);
        repo.commit("fix: update api");
        let before = repo.git(&["show-ref"]);
        let output = release(&repo, &mock_forge(&repo));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("docs/web.md overlaps"),
            "{output:?}"
        );
        assert_eq!(repo.git(&["show-ref"]), before);
    }

    #[test]
    fn undeclared_command_outputs_stop_preparation_before_the_forge_write() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            r#"release-commands.before-commit = { argv = ["git", "log", "-1", "--output=ignored.log"] }"#,
        )
        .unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        fs::write(repo.0.join(".gitignore"), "*.log\n").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let before = repo.git(&["show-ref"]);
        let out = release(&repo, &mock_forge(&repo));
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("undeclared path ignored.log"),
            "{out:?}"
        );
        assert_eq!(repo.git(&["show-ref"]), before);
    }

    #[test]
    fn dry_run_leaves_the_api_minimum_version_unverified() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "api-minimum = true\npublish.'.' = 'crates-io'\nrelease-commands.before-commit = { argv = ['record-version'] }\nrelease-commands.before-publication = { argv = ['prepare-packages'] }\nrelease-commands.after-publication = { argv = ['announce-release'] }",
        )
        .unwrap();
        fs::write(
            repo.0.join("Cargo.toml"),
            "[package]\nname='widget'\nversion='1.0.0'",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: expose API");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("chore: revise API");
        let path = mock_forge(&repo);
        executable(
            &repo,
            "cargo-semver-checks",
            "#!/bin/sh\ntouch \"$(dirname \"$0\")/invoked\"\nexit 101\n",
        );
        let before = repo.git(&["show-ref"]);
        let out = release_with(&repo, &path, &["--dry-run"]);
        let plan = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{out:?}");
        assert!(
            plan.lines().any(|line| line.starts_with("[not verifiable]")
                && line.contains("version")
                && line.contains("cargo-semver-checks")),
            "{plan}"
        );
        assert!(plan.contains("record-version"));
        assert!(!plan.contains("prepare-packages"), "{plan}");
        assert!(!plan.contains("No release pending"));
        let direct = release_with(&repo, &path, &["--direct", "--dry-run"]);
        assert!(direct.status.success(), "{direct:?}");
        let report = String::from_utf8_lossy(&direct.stdout);
        assert!(
            report.contains("target and pending branch updates"),
            "{report}"
        );
        assert!(!report.contains("pull request"), "{report}");
        let commands = ["record-version", "prepare-packages", "announce-release"]
            .map(|name| report.find(name).unwrap());
        assert!(commands.is_sorted(), "{report}");
        assert!(!repo.0.join("bin/invoked").exists());
        assert_eq!(repo.git(&["show-ref"]), before);
    }

    #[test]
    fn dry_run_blocks_on_api_minimum_inputs_before_starting_the_checker() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "api-minimum = true").unwrap();
        fs::write(
            repo.0.join("Cargo.toml"),
            "[package]\nname='widget'\nversion='1.0.0'",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: expose API");
        let path = mock_forge(&repo);
        executable(
            &repo,
            "cargo-semver-checks",
            "#!/bin/sh\ntouch \"$(dirname \"$0\")/invoked\"\nexit 101\n",
        );
        let check = |code: &str| {
            let before = repo.git(&["show-ref"]);
            let write = release_with(&repo, &path, &["--json"]);
            assert_eq!(write.status.code(), Some(2), "{write:?}");
            assert!(
                String::from_utf8_lossy(&write.stdout).contains(code),
                "{write:?}"
            );
            let out = release_with(&repo, &path, &["--dry-run", "--json"]);
            assert_eq!(out.status.code(), Some(2), "{out:?}");
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert!(
                doc["data"]["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|step| step["state"] == "blocked"
                        && step["action"].as_str().unwrap().contains(code)),
                "{doc}"
            );
            assert_eq!(repo.git(&["show-ref"]), before);
            assert!(!repo.0.join("bin/invoked").exists());
        };
        check("api.no_baseline");
        repo.git(&["tag", "v1.0.0"]);
        fs::create_dir(repo.0.join(".changeset")).unwrap();
        fs::write(
            repo.0.join(".changeset/widget.md"),
            "---\n'.': patc\n---\nFix widget.\n",
        )
        .unwrap();
        repo.git(&["add", ".changeset"]);
        repo.commit("fix: describe widget change");
        check("changeset.invalid");
        repo.git(&["rm", ".changeset/widget.md"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "api-minimum = true\nrelease-as = '1.0.0'",
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: configure an obsolete version override");
        check("release.invalid_override");
        fs::write(repo.0.join("bumpthis.toml"), "api-minimum = true").unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.git(&["rm", "Cargo.toml"]);
        repo.commit("chore: remove manifest");
        check("api.missing_manifest");
    }

    #[test]
    fn managed_release_uses_and_explains_the_checked_api_minimum() {
        checked_api_release(false);
    }

    #[test]
    fn release_requires_a_new_api_check_after_a_source_change() {
        checked_api_release(true);
    }

    fn checked_api_release(advance_base: bool) {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "api-minimum = true\nchangelog-template = 'Custom release notes.'",
        )
        .unwrap();
        fs::write(
            repo.0.join("Cargo.toml"),
            "[package]\nname='widget'\nversion='1.0.0'",
        )
        .unwrap();
        fs::create_dir(repo.0.join("src")).unwrap();
        fs::write(repo.0.join("src/lib.rs"), "pub fn old() {}").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: expose function");
        repo.git(&["tag", "v1.0.0"]);
        let baseline = repo.git(&["rev-parse", "HEAD"]);
        fs::write(repo.0.join("src/lib.rs"), "").unwrap();
        repo.git(&["add", "src"]);
        repo.commit("chore: clean up");
        let target = repo.git(&["rev-parse", "HEAD"]);
        let path = mock_forge(&repo);
        executable(
            &repo,
            "cargo-semver-checks",
            "#!/bin/sh\necho 'build failed' >&2\nexit 101\n",
        );
        let failed = release(&repo, &path);
        assert!(!failed.status.success());
        assert!(
            String::from_utf8_lossy(&failed.stderr).contains("api.checker_failed"),
            "{failed:?}"
        );
        executable(
            &repo,
            "cargo-semver-checks",
            "#!/bin/sh\necho '--- failure function_missing: pub fn removed ---'\nexit 100\n",
        );
        let out = release(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        let notes = repo.git(&["show", "bumpthis/release/main:CHANGELOG.md"]);
        for fact in [
            "Custom release notes.",
            "2.0.0",
            "major",
            "function_missing",
            &baseline,
            &target,
        ] {
            assert!(notes.contains(fact), "{notes}");
        }
        repo.git(&["checkout", "bumpthis/release/main"]);
        let explanation = repo.run("explain", &[]);
        assert!(
            String::from_utf8_lossy(&explanation.stdout).contains("function_missing"),
            "{explanation:?}"
        );
        repo.git(&["checkout", "main"]);
        if advance_base {
            fs::write(repo.0.join("src/lib.rs"), "pub fn different() {}").unwrap();
            repo.git(&["add", "src"]);
            repo.commit("chore: update API after review");
        }
        merge_prepared(&repo, MergeMethod::MergeCommit);
        executable(&repo, "cargo-semver-checks", "#!/bin/sh\nexit 101\n");
        let out = publish_with(&repo, &path, "17", &["--json"]);
        if advance_base {
            assert!(!out.status.success());
            assert!(
                String::from_utf8_lossy(&out.stdout).contains("after the Rust API check"),
                "{out:?}"
            );
            return;
        }
        assert!(out.status.success(), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["data"]["releases"][0]["tag"], "v2.0.0");
        let published: Value =
            serde_json::from_slice(&fs::read(repo.0.join("release-v2.0.0")).unwrap()).unwrap();
        let body = published["body"].as_str().unwrap();
        assert!(
            body.contains("Custom release notes.") && body.contains("function_missing"),
            "{body}"
        );
    }

    #[test]
    fn docs_only_refresh_retains_summary_and_updates_api_evidence() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "api-minimum=true").unwrap();
        fs::write(
            repo.0.join("Cargo.toml"),
            "[package]\nname='widget'\nversion='1.0.0'",
        )
        .unwrap();
        fs::create_dir(repo.0.join("src")).unwrap();
        fs::write(repo.0.join("src/lib.rs"), "pub fn widget() {}").unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure widget");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("feat: introduce filters");
        let before = repo.git(&["rev-parse", "HEAD"]);
        let path = mock_forge(&repo);
        executable(&repo, "cargo-semver-checks", "#!/bin/sh\nexit 0\n");
        let preview = String::from_utf8(repo.run("changelog", &[]).stdout).unwrap();
        let marker = "> **Generated summary:** Filter the result list.";
        fs::write(
            repo.0.join("accepted.md"),
            preview.replacen('\n', &format!("\n\n{marker}\n"), 1),
        )
        .unwrap();
        let initial = release_with(&repo, &path, &["--accept-summary", "accepted.md"]);
        assert!(initial.status.success(), "{initial:?}");
        let notes = || repo.git(&["show", "bumpthis/release/main:CHANGELOG.md"]);
        let body = || fs::read_to_string(repo.0.join("pull-body")).unwrap();
        let original = [notes(), body()];
        for text in &original {
            assert!(
                text.contains("1.1.0") && text.contains(marker) && text.contains(&before),
                "{text}"
            );
        }
        fs::write(repo.0.join("README.md"), "Contributor guide").unwrap();
        repo.git(&["add", "README.md"]);
        repo.commit("docs: update contributor guide");
        let after = repo.git(&["rev-parse", "HEAD"]);
        let refreshed = release(&repo, &path);
        assert!(refreshed.status.success(), "{refreshed:?}");
        for (old, new) in original.iter().zip([notes(), body()]) {
            assert_eq!(new, old.replace(&before, &after));
        }
    }

    #[test]
    fn checked_candidate_keeps_accepted_summary_and_promotes_api_evidence_after_squash() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "api-minimum=true").unwrap();
        fs::write(
            repo.0.join("Cargo.toml"),
            "[package]\nname='widget'\nversion='1.0.0'",
        )
        .unwrap();
        fs::create_dir(repo.0.join("src")).unwrap();
        fs::write(repo.0.join("src/lib.rs"), "pub fn old() {}").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: expose function");
        repo.git(&["tag", "v1.0.0"]);
        let baseline = repo.git(&["rev-parse", "HEAD"]);
        fs::write(repo.0.join("src/lib.rs"), "").unwrap();
        repo.git(&["add", "src"]);
        repo.commit("feat: replace old function");
        let target = repo.git(&["rev-parse", "HEAD"]);
        let path = mock_forge(&repo);
        executable(
            &repo,
            "cargo-semver-checks",
            "#!/bin/sh\necho '--- failure function_missing: removed ---'\nexit 100\n",
        );
        let preview = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args(["changelog", "--check-api", "--prerelease", "rc"])
            .env("PATH", &path)
            .output()
            .unwrap();
        assert!(preview.status.success(), "{preview:?}");
        let canonical = String::from_utf8(preview.stdout).unwrap();
        let marker = "\n> **Generated summary:** Removes the old function.\n";
        fs::write(
            repo.0.join("accepted.md"),
            canonical.replacen('\n', &format!("\n{marker}"), 1),
        )
        .unwrap();
        let head = "bumpthis/release/main";
        let initial = release_with(
            &repo,
            &path,
            &["--prerelease", "rc", "--accept-summary", "accepted.md"],
        );
        assert!(initial.status.success(), "{initial:?}");
        let prepared = repo.git(&["rev-parse", head]);
        let refresh = release_with(&repo, &path, &["--prerelease", "rc"]);
        assert!(refresh.status.success(), "{refresh:?}");
        assert_eq!(repo.git(&["rev-parse", head]), prepared);
        assert!(
            repo.git(&["show", "bumpthis/release/main:CHANGELOG.md"])
                .contains(marker)
        );

        repo.git(&["merge", "--squash", head]);
        repo.commit("chore: merge candidate");
        let pull = json!({
            "number":17,"title":"chore: release main","body":"Managed by bumpthis for main.",
            "state":"closed","merged_at":"2026-02-04","merge_commit_sha":repo.git(&["rev-parse","HEAD"]),
            "head":{"ref":head,"sha":prepared,"repo":{"full_name":"org/repo"}},
            "base":{"ref":"main","repo":{"full_name":"org/repo"}}
        });
        fs::write(repo.0.join("pull.json"), pull.to_string()).unwrap();
        forge::release_api(&repo);
        let published = publish(&repo, &path);
        assert!(published.status.success(), "{published:?}");
        let promotion = release_with(&repo, &path, &["--promote", "17"]);
        assert!(promotion.status.success(), "{promotion:?}");
        repo.git(&["checkout", head]);
        let explain = repo.run("explain", &[]);
        let explanation = String::from_utf8(explain.stdout).unwrap();
        for fact in [
            baseline.as_str(),
            target.as_str(),
            "requires major",
            "function_missing",
        ] {
            assert!(explanation.contains(fact), "{explanation}");
        }
    }

    #[test]
    fn custom_notes_survive_preparation_and_publication() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            r#"changelog-date-format = "%Y-%m-%d"
changelog-template = """

{% for note in notes %}> {{ note }}
{% endfor %}"""
"#,
        )
        .unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml", "package.json"]);
        repo.commit(
            "feat: introduce filters\n\nBEGIN_RELEASE_NOTES\nUse filters.\nEND_RELEASE_NOTES",
        );
        let preview = repo.run("changelog", &["--date", "2026-02-03"]);
        assert!(preview.status.success(), "{preview:?}");
        let preview = String::from_utf8(preview.stdout).unwrap();
        let body = "\n> Use filters.\n";
        assert_eq!(preview, format!("# 0.1.0 (2026-02-03)\n\n{body}"));
        let path = mock_forge(&repo);
        let prepared = release(&repo, &path);
        assert!(prepared.status.success(), "{prepared:?}");
        let pull: String =
            serde_json::from_slice(&fs::read(repo.0.join("pull-body")).unwrap()).unwrap();
        assert!(pull.contains(&preview), "{pull}");
        merge_prepared(&repo, MergeMethod::Squash);
        assert_eq!(
            fs::read_to_string(repo.0.join("CHANGELOG.md")).unwrap(),
            preview
        );
        let result = publish(&repo, &path);
        assert!(result.status.success(), "{result:?}");
        let record: Value =
            serde_json::from_slice(&fs::read(repo.0.join("release-v0.1.0")).unwrap()).unwrap();
        assert_eq!(record["body"], body);
    }

    #[test]
    fn stable_change_files_are_consumed_once_and_publication_resumes_from_the_merge() {
        let repo = Repo::init(&["-b", "main"]);
        fs::create_dir(repo.0.join(".changeset")).unwrap();
        fs::write(
            repo.0.join(".changeset/widget.md"),
            "---\n'.': patch\n---\n\nWidget release.\n",
        )
        .unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(repo.0.join("bumpthis.toml"), "draft = false\n").unwrap();
        repo.git(&["add", "package.json", "bumpthis.toml"]);
        repo.commit("chore: configure");
        repo.git(&["tag", "v1.0.0"]);
        repo.git(&["add", ".changeset"]);
        repo.commit("feat!: raw");
        let path = mock_forge(&repo);
        forge::release_api(&repo);
        let preview_removal = |state: &str| {
            let refs = repo.git(&["show-ref"]);
            let out = release_with(
                &repo,
                &path,
                &[
                    "--dry-run",
                    "--json",
                    "--github-app-signing",
                    "41898282+github-actions",
                ],
            );
            assert!(out.status.success(), "{out:?}");
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert!(
                doc["data"]["steps"].as_array().unwrap().contains(&json!({
                    "action": "Remove .changeset/widget.md", "state": state
                })),
                "{doc}"
            );
            assert!(repo.0.join(".changeset/widget.md").is_file());
            assert_eq!(repo.git(&["show-ref"]), refs);
        };
        preview_removal("planned");
        let prepared = release_with(
            &repo,
            &path,
            &["--github-app-signing", "41898282+github-actions"],
        );
        assert!(prepared.status.success(), "{prepared:?}");
        preview_removal("done");
        merge_prepared(&repo, MergeMethod::Squash);
        assert!(!repo.0.join(".changeset/widget.md").exists());
        // A merged PR is no longer returned by the forge's open-pull query.
        fs::remove_file(repo.0.join("promotion-open")).unwrap();
        let retry = release_with(
            &repo,
            &path,
            &["--github-app-signing", "41898282+github-actions"],
        );
        assert!(
            String::from_utf8_lossy(&retry.stderr).contains("release.unpublished_stable"),
            "{retry:?}"
        );
        assert!(
            repo.git(&["branch", "--list", "bumpthis/release/main"])
                .is_empty()
        );
        for _ in 0..2 {
            let out = publish_with(
                &repo,
                &path,
                "17",
                &["--github-app-signing", "41898282+github-actions"],
            );
            assert!(out.status.success(), "{out:?}");
        }
        let notes = fs::read_to_string(repo.0.join("CHANGELOG.md")).unwrap();
        assert_eq!(notes.matches("Widget release.").count(), 1);
        assert_eq!(repo.git(&["tag", "--list"]), "v1.0.0\nv1.0.1");
        assert!(
            String::from_utf8(repo.run("next", &[]).stdout)
                .unwrap()
                .contains("1.0.2")
        );
    }

    #[test]
    fn stable_cleanup_keeps_a_new_recipient_on_a_candidate() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[components.api]\n[components.cli]\n",
        )
        .unwrap();
        for name in ["api", "cli"] {
            fs::create_dir(repo.0.join(name)).unwrap();
            fs::write(
                repo.0.join(name).join("package.json"),
                json!({"name":name,"version":"1.0.0"}).to_string(),
            )
            .unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        repo.git(&["tag", "api-v1.0.0"]);
        fs::create_dir(repo.0.join(".changeset")).unwrap();
        let file = ".changeset/shared.md";
        fs::write(repo.0.join(file), "---\napi: patch\n---\nShared note.").unwrap();
        repo.git(&["add", file]);
        repo.commit("chore: api note");
        repo.git(&["tag", "cli-v1.0.0"]);
        fs::write(
            repo.0.join(file),
            "---\napi: patch\ncli: minor\n---\nShared note.",
        )
        .unwrap();
        fs::write(repo.0.join("cli/input"), "input").unwrap();
        repo.git(&["add", file, "cli/input"]);
        repo.commit("chore: include cli\n\nBumpthis-Prerelease: rc");
        let path = mock_forge(&repo);
        let prepared = release(&repo, &path);
        assert!(prepared.status.success(), "{prepared:?}");
        let managed = "bumpthis/release/main";
        assert!(
            repo.git(&["show", &format!("{managed}:api/CHANGELOG.md")])
                .contains("1.0.1")
        );
        assert!(
            repo.git(&["show", &format!("{managed}:cli/CHANGELOG.md")])
                .contains("1.1.0-rc.1")
        );
        assert_eq!(
            repo.git(&["ls-tree", "--name-only", managed, "--", file]),
            file
        );
    }

    #[test]
    fn invalid_templates_stop_before_opening_a_release_pull() {
        for (template, expected) in [
            ("text\n{% if %}", "line 2"),
            ("{{ missing }}", "line 1"),
            ("# lib 9.9.9 (2026-02-03)", "output line 1"),
        ] {
            let repo = Repo::init(&["-b", "main"]);
            fs::write(
                repo.0.join("bumpthis.toml"),
                format!("changelog-template = '''{template}'''"),
            )
            .unwrap();
            fs::write(
                repo.0.join("package.json"),
                r#"{"name":"widget","version":"0.0.0"}"#,
            )
            .unwrap();
            repo.git(&["add", "bumpthis.toml", "package.json"]);
            repo.commit("feat: introduce filters");
            let result = release(&repo, &mock_forge(&repo));
            assert!(!result.status.success());
            let error = String::from_utf8_lossy(&result.stderr);
            assert!(
                error.contains("changelog-template") && error.contains(expected),
                "{error}"
            );
            assert!(!repo.0.join("pull-body").exists());
        }
    }

    #[test]
    fn version_file_drift_warns_and_opens_the_release_pr() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"1.0.5"}"#,
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: initialize");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("fix: repair widget");
        let out = release(&repo, &mock_forge(&repo));
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("doctor.version_file_drift"));
        assert!(
            repo.git(&["show", "bumpthis/release/main:package.json"])
                .contains("1.0.1")
        );
    }

    #[test]
    fn release_pr_updates_configured_version_file_alongside_manifest() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"1.0.0","buildVersion":"1.0.0"}"#,
        )
        .unwrap();
        prepare_version_file_release(
            &repo,
            ", {path='package.json', updater='json', key='$.buildVersion'}",
        );
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:package.json"]),
            r#"{"name":"widget","version":"1.0.1","buildVersion":"1.0.1"}"#
        );
    }

    #[test]
    fn release_pr_updates_configured_version_file_without_package_manifest() {
        let repo = Repo::init(&["-b", "main"]);
        prepare_version_file_release(&repo, "");
    }

    #[test]
    fn release_pr_skips_a_versionless_tooling_manifest() {
        let repo = Repo::init(&["-b", "main"]);
        let tools = r#"{"name":"tools","private":true}"#;
        fs::write(repo.0.join("package.json"), tools).unwrap();
        prepare_version_file_release(&repo, "");
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:package.json"]),
            tools
        );
    }

    fn prepare_version_file_release(repo: &Repo, extra: &str) {
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("version-files = [{{path='VERSION', updater='plain'}}{extra}]"),
        )
        .unwrap();
        fs::write(repo.0.join("VERSION"), "0.9.9\n").unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: initialize");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("fix: repair widget");
        let out = release(repo, &mock_forge(repo));
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            repo.git(&["show", "bumpthis/release/main:VERSION"]),
            "1.0.1"
        );
        assert!(
            repo.git(&["show", "bumpthis/release/main:CHANGELOG.md"])
                .contains("1.0.1")
        );
    }

    fn release_with(repo: &Repo, path: &std::ffi::OsStr, extra: &[&str]) -> std::process::Output {
        forge::cli(repo)
            .current_dir(&repo.0)
            .args([
                "release-pr",
                "--project",
                "org/repo",
                "--target",
                "main",
                "--date",
                "2026-02-03",
            ])
            .args((!extra.contains(&"--dry-run")).then_some("--write"))
            .args(extra)
            .env_remove("BUMPTHIS_NOTIFY_TEAM_URL")
            .env("BUMPTHIS_ARTIFACT_DIR", repo.0.join("artifacts"))
            .env("PATH", path)
            .env("GITHUB_TOKEN", "fixture")
            .env("BITBUCKET_TOKEN", "fixture")
            .env("GITLAB_TOKEN", "fixture")
            .output()
            .unwrap()
    }

    use serde_json::{Value, json};

    #[test]
    fn pep440_release_as_comment_updates_the_python_release_plan() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "version-scheme = 'pep440'").unwrap();
        fs::write(
            repo.0.join("pyproject.toml"),
            "[project]\nname = 'fixture'\nversion = '1.4.0'\n",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        repo.git(&["tag", "v1.4.0"]);
        repo.commit("fix: packaging");
        let path = mock_forge(&repo);
        let first = release(&repo, &path);
        assert!(first.status.success(), "{first:?}");
        set_comments(
            &repo,
            json!([{"id":11,"user":{"login":"writer"},"body":"/bumpthis release-as 1.4.0-01"}]),
        );
        let result = release(&repo, &path);
        assert!(result.status.success(), "{result:?}");
        let head = "bumpthis/release/main";
        assert!(
            repo.git(&["show", "-s", "--format=%B", head])
                .contains("Release-As: 1.4.0.post1")
        );
        assert!(
            repo.git(&["show", "bumpthis/release/main:pyproject.toml"])
                .contains("version = '1.4.0.post1'")
        );
        assert!(
            repo.git(&["show", "bumpthis/release/main:CHANGELOG.md"])
                .contains("# 1.4.0.post1 (")
        );
    }

    #[test]
    fn comment_commands_reconcile_the_managed_commit_and_survive_merge() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"fixture","version":"0.0.0"}"#,
        )
        .unwrap();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "signoff = 'Release Bot <bot@example.org>'\n",
        )
        .unwrap();
        repo.git(&["add", "package.json", "bumpthis.toml"]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        assert!(release(&repo, &path).status.success());
        fs::write(
            repo.0.join("comments.json"),
            json!([
                {"id":1,"user":{"login":"writer"},"body":"/bumpthis release-as 3.0.0"},
                {"id":2,"user":{"login":"writer"},"body":"/bumpthis release-as 2.0.0"},
                {"id":3,"user":{"login":"reader"},"body":"/bumpthis release-as 9.0.0"},
                {"id":4,"user":{"login":"writer"},"body":"/bumpthis notes Migration instructions"}
            ])
            .to_string(),
        )
        .unwrap();
        fs::write(
            repo.0.join("labels.json"),
            r#"{"labels":[{"name":"release: beta"}]}"#,
        )
        .unwrap();
        let refresh = release(&repo, &path);
        assert!(refresh.status.success(), "{refresh:?}");
        let head = "bumpthis/release/main";
        let message = repo.git(&["show", "-s", "--format=%B", head]);
        assert!(
            message.contains("Release-As: 2.0.0") && message.contains("Bumpthis-Prerelease: beta"),
            "{message}"
        );
        assert!(message.ends_with("Signed-off-by: Release Bot <bot@example.org>"));
        repo.git(&["checkout", "--detach", head]);
        let offline = repo.run("next", &[]);
        assert!(
            offline.status.success()
                && String::from_utf8_lossy(&offline.stdout).contains("2.0.0-beta.1"),
            "{offline:?}"
        );
        repo.git(&["checkout", "main"]);
        let replies = fs::read_to_string(repo.0.join("replies")).unwrap();
        assert!(replies.contains("write access") && replies.contains("Applied"));
        let comments_path = repo.0.join("comments.json");
        let mut comments: Vec<Value> =
            serde_json::from_slice(&fs::read(&comments_path).unwrap()).unwrap();
        comments.push(json!({"id":5,"user":{"login":"writer"},"body":"/bumpthis prerelease rc"}));
        fs::write(&comments_path, serde_json::to_string(&comments).unwrap()).unwrap();
        assert!(release(&repo, &path).status.success());
        assert!(
            repo.git(&["show", "-s", "--format=%B", head])
                .contains("Bumpthis-Prerelease: rc")
        );
        comments.push(json!({"id":6,"user":{"login":"writer"},"body":"/bumpthis prerelease off"}));
        fs::write(&comments_path, serde_json::to_string(&comments).unwrap()).unwrap();
        assert!(release(&repo, &path).status.success());
        assert!(
            !repo
                .git(&["show", "-s", "--format=%B", head])
                .contains("Bumpthis-Prerelease")
        );
        comments.truncate(4);
        fs::write(&comments_path, serde_json::to_string(&comments).unwrap()).unwrap();
        assert!(release(&repo, &path).status.success());
        fs::remove_file(repo.0.join("labels.json")).unwrap();
        let refresh = release(&repo, &path);
        assert!(refresh.status.success(), "{refresh:?}");
        repo.git(&["merge", "--ff-only", head]);
        assert!(
            !repo
                .git(&["show", "-s", "--format=%B"])
                .contains("Bumpthis-Prerelease")
        );
        for (command, expected) in [
            ("next", "2.0.0"),
            ("explain", "2.0.0"),
            ("changelog", "Migration instructions"),
        ] {
            let output = repo.run(command, &[]);
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains(expected),
                "{output:?}"
            );
        }
    }

    fn command_repo(message: &str, flags: &[&str]) -> (Repo, std::ffi::OsString) {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"fixture","version":"1.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "package.json"]);
        repo.commit("chore: configure");
        repo.git(&["tag", "v1.0.0"]);
        fs::write(repo.0.join("feature"), "change").unwrap();
        repo.git(&["add", "feature"]);
        repo.commit(message);
        let path = mock_forge(&repo);
        let result = release_with(&repo, &path, flags);
        assert!(result.status.success(), "{result:?}");
        (repo, path)
    }

    fn set_comments(repo: &Repo, comments: Value) {
        fs::write(repo.0.join("comments.json"), comments.to_string()).unwrap();
    }

    #[test]
    fn crlf_notes_survive_a_second_refresh() {
        let (repo, path) = command_repo("fix: first change", &[]);
        set_comments(
            &repo,
            json!([{"id":1,"user":{"login":"writer"},"body":"/bumpthis notes first\r\nsecond"}]),
        );
        let first = release(&repo, &path);
        assert!(first.status.success(), "{first:?}");
        let head = repo.git(&["rev-parse", "bumpthis/release/main"]);
        let second = release(&repo, &path);
        assert!(second.status.success(), "{second:?}");
        assert_eq!(repo.git(&["rev-parse", "bumpthis/release/main"]), head);
        assert!(
            repo.git(&["show", "-s", "--format=%B", &head])
                .contains("first\nsecond")
        );
    }

    #[test]
    fn off_command_clears_an_unpublished_cli_candidate() {
        let flags = ["--prerelease", "beta"];
        let (repo, path) = command_repo("fix: first change", &flags);
        set_comments(
            &repo,
            json!([{"id":1,"user":{"login":"writer"},"body":"/bumpthis prerelease off"}]),
        );
        let result = release_with(&repo, &path, &flags);
        assert!(result.status.success(), "{result:?}");
        let package: Value =
            serde_json::from_str(&repo.git(&["show", "bumpthis/release/main:package.json"]))
                .unwrap();
        assert_eq!(package["version"], "1.0.1");
    }

    #[test]
    fn lower_version_command_is_refused_when_history_forces_a_higher_release() {
        assert_version_command_refused(
            "fix: first change\n\nRelease-As: 3.0.0",
            "2.0.0",
            "3.0.0",
            "3.0.0",
        );
    }

    #[test]
    fn version_command_rejects_a_build_metadata_mismatch() {
        assert_version_command_refused(
            "fix: first change\n\nRelease-As: 2.0.0+build.1",
            "2.0.0+build.2",
            "2.0.0+build.1",
            "2.0.0+build.1",
        );
    }

    #[test]
    fn version_command_below_the_tagged_baseline_leaves_the_patch_release_pending() {
        assert_version_command_refused("fix: first change", "0.9.0", "1.0.0", "1.0.1");
    }

    fn assert_version_command_refused(
        message: &str,
        requested: &str,
        reason: &str,
        expected: &str,
    ) {
        let (repo, path) = command_repo(message, &[]);
        set_comments(
            &repo,
            json!([{"id":11,"user":{"login":"writer"},"body":format!("/bumpthis release-as {requested}")}]),
        );
        let result = release(&repo, &path);
        assert!(result.status.success(), "{result:?}");
        let replies = fs::read_to_string(repo.0.join("replies")).unwrap();
        assert!(
            replies.contains("Ignored")
                && replies.contains(requested)
                && replies.contains(reason)
                && !replies.contains("Applied"),
            "{replies}"
        );
        assert!(
            !repo
                .git(&["show", "-s", "--format=%B", "bumpthis/release/main"])
                .contains("Release-As:")
        );
        let package: Value =
            serde_json::from_str(&repo.git(&["show", "bumpthis/release/main:package.json"]))
                .unwrap();
        assert_eq!(package["version"], expected);
    }

    #[test]
    fn permission_lookup_failure_rejects_only_the_unverified_command() {
        let (repo, path) = command_repo("fix: first change", &[]);
        set_comments(
            &repo,
            json!([
                {"id":1,"user":{"login":"unknown"},"body":"/bumpthis release-as 2.0.0"},
                {"id":2,"user":{"login":"writer"},"body":"/bumpthis notes Keep this note"}
            ]),
        );
        let result = release(&repo, &path);
        assert!(result.status.success(), "{result:?}");
        let message = repo.git(&["show", "-s", "--format=%B", "bumpthis/release/main"]);
        assert!(message.contains("Keep this note") && !message.contains("Release-As:"));
        let replies = fs::read_to_string(repo.0.join("replies")).unwrap();
        assert!(
            replies.contains("Ignored")
                && replies.contains("403")
                && replies.contains("comment #1"),
            "{replies}"
        );
    }

    #[test]
    fn only_the_runners_reply_acknowledges_the_original_comment() {
        let (repo, path) = command_repo("fix: first change", &[]);
        let mut comments = vec![
            json!({"id":1,"user":{"login":"reader"},"body":"/bumpthis notes rejected"}),
            json!({"id":2,"user":{"login":"reader"},"body":"Ignored command because repository write access is required. (comment #1)"}),
            json!({"id":3,"user":{"login":"release-bot"},"body":"Ignored command because repository write access is required. (comment #99)"}),
        ];
        set_comments(&repo, json!(comments));
        let result = release(&repo, &path);
        assert!(result.status.success(), "{result:?}");
        let replies_path = repo.0.join("replies");
        let replies = fs::read_to_string(&replies_path).unwrap();
        assert!(replies.contains("comment #1"));
        comments.push(json!({"id":4,"user":{"login":"release-bot"},"body":"Ignored command because repository write access is required. (comment #1)"}));
        set_comments(&repo, json!(comments));
        let retry = release(&repo, &path);
        assert!(retry.status.success(), "{retry:?}");
        assert_eq!(fs::read_to_string(replies_path).unwrap(), replies);
    }

    enum MergeMethod {
        MergeCommit,
        Squash,
        Rebase,
        FastForward,
    }

    fn merged_group(method: MergeMethod) -> (Repo, std::ffi::OsString, Value) {
        merged_packages(method, "")
    }

    #[test]
    fn github_release_only_rejects_artifacts_in_the_merged_release_configuration() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "verification.artifacts = { lib = ['widget.tar.gz'] }",
        );
        fs::remove_file(repo.0.join("bumpthis.toml")).unwrap();
        repo.git(&["add", "-u", "bumpthis.toml"]);
        repo.commit("chore: remove artifact policy");
        let before = repo.git(&["show-ref"]);

        let out = publish_with(&repo, &path, "17", &["--github-release-only", "--json"]);

        assert_eq!(out.status.code(), Some(2), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["error"]["code"], "release.github_only_config", "{doc}");
        assert!(
            doc["error"]["message"]
                .as_str()
                .unwrap()
                .contains("verification.artifacts")
        );
        assert_eq!(repo.git(&["show-ref"]), before);
        assert!(!repo.0.join("writes").exists());
    }

    fn merged_packages(method: MergeMethod, settings: &str) -> (Repo, std::ffi::OsString, Value) {
        merged_packages_with(method, settings, |_| {})
    }

    fn merged_packages_with(
        method: MergeMethod,
        settings: &str,
        configure: impl FnOnce(&Repo),
    ) -> (Repo, std::ffi::OsString, Value) {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!(
                r#"{settings}
changelog-aggregation = "by-component"
components.cli.tag-template = "v{{version}}"
components.lib.path = "lib"
[changelog-files]
cli = "NEWS.md"
lib = "NEWS.md"
[linked-groups]
suite = ["cli", "lib"]
"#
            ),
        )
        .unwrap();
        fs::write(repo.0.join("NEWS.md"), "Older notes\n").unwrap();
        for name in ["cli", "lib"] {
            fs::create_dir(repo.0.join(name)).unwrap();
            let mut manifest = json!({"name": name, "version": "0.0.0"});
            if name == "cli" && !settings.is_empty() {
                manifest["dependencies"] = json!({"lib":"0.0.0"});
            }
            if settings.contains("npm") && !settings.contains("trusted-publishing") {
                manifest["publishConfig"] = json!({"registry":"https://registry.invalid/"});
            }
            fs::write(repo.0.join(name).join("package.json"), manifest.to_string()).unwrap();
        }
        if settings.contains("crates-io") {
            fs::write(repo.0.join("lib/Cargo.toml"), "[package]\nname = 'fixture-crate'\nversion = '0.0.0'\nedition = '2024'\nlicense = 'MIT'\ndescription = 'local fixture'\n").unwrap();
            fs::create_dir(repo.0.join("lib/src")).unwrap();
            fs::write(repo.0.join("lib/src/lib.rs"), "pub const VALUE: u8 = 44;\n").unwrap();
        }
        configure(&repo);
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        fs::write(repo.0.join("lib/file"), "feature").unwrap();
        repo.git(&["add", "lib/file"]);
        repo.commit("feat: introduce filters\n\nBEGIN_RELEASE_NOTES\n# Migration guide\n\nUpgrade the filters.\nEND_RELEASE_NOTES");
        let preview =
            String::from_utf8(repo.run("changelog", &["--component", "lib"]).stdout).unwrap();
        let marker = "\n> **Generated summary:** Filter the result list.\n";
        fs::write(
            repo.0.join("accepted.md"),
            preview.replacen('\n', &format!("\n{marker}"), 1),
        )
        .unwrap();
        let path = mock_forge(&repo);
        let prepared = release_with(&repo, &path, &["--accept-summary", "lib=accepted.md"]);
        assert!(prepared.status.success(), "{prepared:?}");
        let pull = merge_prepared(&repo, method);
        (repo, path, pull)
    }

    #[test]
    fn publishes_the_new_sections_from_a_titled_shared_changelog() {
        let (repo, path, _) = merged_packages_with(MergeMethod::Squash, "", |repo| {
            fs::write(
                repo.0.join("NEWS.md"),
                "# CHANGELOG\n\nAll changes are recorded here.\n\n## Previous release\n\n- Older feature\n",
            )
            .unwrap();
        });
        let out = publish(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        let shared = repo.git(&["show", "HEAD^:NEWS.md"]);
        let cli = shared.find("\n# cli 0.1.0 (2026-02-03)").unwrap();
        let lib = shared.find("\n# lib 0.1.0 (2026-02-03)").unwrap();
        let older = shared.find("\n## Previous release").unwrap();
        assert!(shared.starts_with("# CHANGELOG\n\nAll changes are recorded here.\n"));
        assert!(cli < lib && lib < older, "{shared}");
        let record: Value =
            serde_json::from_slice(&fs::read(repo.0.join("release-lib-v0.1.0")).unwrap()).unwrap();
        let body = record["body"].as_str().unwrap();
        assert!(body.contains("introduce filters"), "{body}");
        assert!(!body.contains("Older feature"), "{body}");
    }

    fn merge_prepared(repo: &Repo, method: MergeMethod) -> Value {
        let head = repo.git(&["rev-parse", "bumpthis/release/main"]);
        match method {
            MergeMethod::MergeCommit => {
                repo.git(&[
                    "merge",
                    "--no-ff",
                    "-m",
                    "Merge release pull request",
                    &head,
                ]);
            }
            MergeMethod::Squash => {
                repo.git(&["merge", "--squash", &head]);
                repo.commit("chore: integrate release");
            }
            MergeMethod::Rebase => {
                repo.git(&["cherry-pick", &head]);
                assert_ne!(repo.git(&["rev-parse", "HEAD"]), head);
            }
            MergeMethod::FastForward => {
                repo.git(&["merge", "--ff-only", &head]);
            }
        }
        let integrated = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["branch", "-D", "bumpthis/release/main"]);
        fs::write(repo.0.join("NEWS.md"), "later notes").unwrap();
        repo.git(&["add", "NEWS.md"]);
        repo.commit("fix: later change");
        let pull = json!({
            "number": 17, "title": "chore: release main",
            "body": "Managed by bumpthis for main.\r\n\r\n# 1.0.0 (2026-02-03)\r\n",
            "state": "closed", "merged_at": "2026-02-04", "merge_commit_sha": integrated,
            "head": {"ref":"bumpthis/release/main", "sha":head, "repo":{"full_name":"org/repo"}},
            "base": {"ref":"main","repo":{"full_name":"org/repo"}}
        });
        fs::write(repo.0.join("pull.json"), pull.to_string()).unwrap();
        forge::release_api(repo);
        pull
    }

    #[test]
    fn the_pull_request_body_shows_the_current_changelog_of_each_component() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[components.api]\npath = 'api'\n[components.web]\npath = 'web'\n",
        )
        .unwrap();
        for component in ["api", "web"] {
            let dir = repo.0.join(component);
            fs::create_dir(&dir).unwrap();
            let manifest = json!({"name": component, "version": "0.0.0"}).to_string();
            fs::write(dir.join("package.json"), manifest).unwrap();
        }
        repo.git(&["add", "bumpthis.toml", "api", "web"]);
        repo.commit("chore: initialize");
        let change = |component: &str, message: &str| {
            fs::write(repo.0.join(component).join("file"), message).unwrap();
            repo.git(&["add", component]);
            repo.commit(message);
        };
        let path = mock_forge(&repo);
        let stored = repo.0.join("pull-body");
        let body = || -> String { serde_json::from_slice(&fs::read(&stored).unwrap()).unwrap() };

        let footer = "\n\n---\n\nManaged by [bumpthis](https://github.com/kirchDev/bumpthis).";
        change("api", "feat: list widgets");
        let out = release(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        let first = body();
        assert!(
            first.starts_with("# api 0.1.0 (2026-02-03)\n") && first.ends_with(footer),
            "{first}"
        );
        assert!(first.contains("list widgets") && !first.contains("# web"));

        // A refresh replaces the text around the managed line, including edits.
        change("web", "feat: show widgets");
        fs::write(&stored, json!(format!("{first}\n\nedited")).to_string()).unwrap();
        let out = release(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        let refreshed = body();
        assert!(
            refreshed.contains("# web 0.1.0 (2026-02-03)"),
            "{refreshed}"
        );
        assert!(refreshed.contains("list widgets") && refreshed.contains("show widgets"));
        assert!(!refreshed.contains("edited"));

        fs::write(&stored, json!("Someone else's text").to_string()).unwrap();
        let out = release(&repo, &path);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("\"Managed by\" line"));
        assert_eq!(body(), "Someone else's text");

        // The sentences of older PRs are recognised and replaced.
        for older in [
            "Managed by bumpthis for main.",
            "Managed by [bumpthis](https://github.com/kirchDev/bumpthis) for main.",
        ] {
            fs::write(&stored, json!(older).to_string()).unwrap();
            let out = release(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(body(), refreshed);
        }
    }

    #[test]
    fn actions_signing_rejects_bad_objects_before_moving_the_managed_ref() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"fixture","version":"0.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "package.json"]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        forge::release_api(&repo);
        let prepare = || release_with(&repo, &path, &["--github-actions-signing"]);
        for (fault, error) in [
            ("tree", "tree differs"),
            ("unsigned", "verified signature for the selected app"),
            ("author", "verified signature for the selected app"),
            ("object", "payload differs"),
            ("message", "commit differs"),
        ] {
            fs::write(repo.0.join("signing-fault"), fault).unwrap();
            let result = prepare();
            assert!(!result.status.success(), "{fault}");
            assert!(
                String::from_utf8_lossy(&result.stderr).contains(error),
                "{result:?}"
            );
            assert!(
                repo.git(&["branch", "--list", "bumpthis/release/main"])
                    .is_empty()
            );
            assert!(!repo.0.join("promotion-open").exists());
        }
        fs::remove_file(repo.0.join("signing-fault")).unwrap();
        assert!(prepare().status.success());
        let previous = repo.git(&["rev-parse", "bumpthis/release/main"]);
        repo.commit("fix: another change");
        assert!(prepare().status.success());
        let current = repo.git(&["rev-parse", "bumpthis/release/main"]);
        assert_ne!(previous, current);
        assert_eq!(
            repo.git(&["rev-parse", "bumpthis/release/main^"]),
            repo.git(&["rev-parse", "main"])
        );
        // A head signed for another app is not adopted.
        let app = ["--github-app-signing", "7+release-helper"];
        let other = release_with(&repo, &path, &app);
        assert!(!other.status.success());
        assert!(String::from_utf8_lossy(&other.stderr).contains("managed release branch"));
        assert_eq!(repo.git(&["rev-parse", "bumpthis/release/main"]), current);
        for invalid in ["release-helper", "x+release-helper", "7+", "7+helper[bot]"] {
            let out = release_with(&repo, &path, &["--github-app-signing", invalid]);
            assert!(!out.status.success(), "{invalid}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("USER_ID+APP_SLUG"),
                "{out:?}"
            );
        }
        // Revoke the mock verification after preparation. Both refresh and
        // publication must authenticate the historical head again.
        let record = repo.0.join(format!("signature-{current}"));
        let mut commit: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        commit["verification"]["verified"] = json!(false);
        fs::write(record, commit.to_string()).unwrap();
        assert!(!prepare().status.success());
        merge_prepared(&repo, MergeMethod::MergeCommit);
        let writes = fs::read(repo.0.join("writes")).unwrap();
        assert!(
            !publish_with(&repo, &path, "17", &["--github-actions-signing"])
                .status
                .success()
        );
        assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
        assert!(repo.git(&["tag", "--list"]).is_empty());
    }

    #[test]
    fn rehearses_the_first_workspace_release_from_the_repository_configuration() {
        let repo = Repo::init(&["-b", "main"]);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for file in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"] {
            fs::copy(root.join(file), repo.0.join(file)).unwrap();
        }
        // This rehearsal exercises the forge. Registry publication has its own fixtures.
        let config = fs::read_to_string(root.join("bumpthis.toml")).unwrap();
        let (forge_config, _) = config.split_once("\n[publish]\n").unwrap();
        fs::write(repo.0.join("bumpthis.toml"), forge_config).unwrap();
        // Start a fresh history even when the real repository has released before.
        let sources = Command::new("git")
            .current_dir(&root)
            .args([
                "ls-files",
                "crates/*/Cargo.toml",
                "crates/*/src/**",
                "crates/*/examples/**",
            ])
            .output()
            .unwrap();
        assert!(sources.status.success(), "{sources:?}");
        for file in std::str::from_utf8(&sources.stdout).unwrap().lines() {
            let dest = repo.0.join(file);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::copy(root.join(file), dest).unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("chore: configure the workspace");
        fs::write(repo.0.join("crates/core/feature"), "feature").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat(core): add a feature");
        assert!(repo.git(&["tag", "--list"]).is_empty());

        let path = mock_forge(&repo);
        forge::release_api(&repo);
        // The release workflow signs with the organisation's release app.
        let app = "287319172+kirchdev-release";
        fs::write(repo.0.join("signing-app"), app).unwrap();
        let prepare = || release_with(&repo, &path, &["--github-app-signing", app]);
        let prepared = prepare();
        assert!(prepared.status.success(), "{prepared:?}");
        let head = repo.git(&["rev-parse", "bumpthis/release/main"]);
        assert!(repo.git(&["cat-file", "-p", &head]).contains("\ngpgsig "));
        let writes = fs::read(repo.0.join("writes")).unwrap();
        assert!(prepare().status.success());
        assert_eq!(repo.git(&["rev-parse", "bumpthis/release/main"]), head);
        assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
        let pull = merge_prepared(&repo, MergeMethod::MergeCommit);
        let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
        for name in &config.verification.artifacts["bumpthis"] {
            artifact_fixture(&repo, name);
        }
        let publish_signed =
            || publish_with(&repo, &path, "17", &["--json", "--github-app-signing", app]);
        // A missing signature must block the whole managed workspace before
        // the first tag. Signature bytes are exercised by test-cli-signatures.sh.
        let unsigned = publish_signed();
        assert!(!unsigned.status.success());
        assert!(
            String::from_utf8_lossy(&unsigned.stdout).contains("SHA256SUMS.sig"),
            "{unsigned:?}"
        );
        assert!(repo.git(&["tag", "--list"]).is_empty());
        let signatures = &config.attachments["bumpthis"];
        assert_eq!(
            signatures.len(),
            config.verification.artifacts["bumpthis"].len()
        );
        for name in &config.verification.artifacts["bumpthis"] {
            let signature = format!("{name}.sig");
            assert!(signatures.contains(&signature));
            fs::write(
                repo.0.join("artifacts").join(signature),
                format!("signature for {name}"),
            )
            .unwrap();
        }
        let published = publish_signed();
        assert!(published.status.success(), "{published:?}");
        let report: Value = serde_json::from_slice(&published.stdout).unwrap();
        assert_eq!(report["data"]["commit"], pull["merge_commit_sha"]);

        // Cargo resolves all path dependencies and checks the updated v4 lockfile.
        let build = Command::new("cargo")
            .current_dir(&repo.0)
            .args(["build", "--workspace", "--locked", "--offline"])
            .output()
            .unwrap();
        assert!(build.status.success(), "{build:?}");
        let metadata = Command::new("cargo")
            .current_dir(&repo.0)
            .args([
                "metadata",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
            ])
            .output()
            .unwrap();
        assert!(metadata.status.success(), "{metadata:?}");
        let workspace: Value = serde_json::from_slice(&metadata.stdout).unwrap();
        let members = workspace["packages"].as_array().unwrap();
        assert_eq!(
            report["data"]["tags"].as_array().unwrap().len(),
            members.len()
        );
        for member in members {
            let name = member["name"].as_str().unwrap();
            assert_eq!(member["version"], "0.1.0", "{name}");
            let tag = format!("{name}-v0.1.0");
            assert!(
                report["data"]["tags"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(tag))
            );
            assert_eq!(repo.git(&["cat-file", "-t", &tag]), "tag");
            assert_eq!(
                repo.git(&["rev-parse", &format!("{tag}^{{commit}}")]),
                pull["merge_commit_sha"]
            );
            let record: Value =
                serde_json::from_slice(&fs::read(repo.0.join(format!("release-{tag}"))).unwrap())
                    .unwrap();
            assert_eq!(record["name"], format!("{name} v0.1.0"));
            assert_eq!(record["make_latest"], (name == "bumpthis").to_string());
            let notes = std::path::Path::new(member["manifest_path"].as_str().unwrap())
                .with_file_name("CHANGELOG.md");
            // The release title already names the version.
            let notes = fs::read_to_string(notes).unwrap();
            let (heading, entries) = notes.split_once('\n').unwrap();
            assert!(heading.starts_with("# "), "{heading}");
            assert_eq!(record["body"], entries.trim_start_matches('\n'));
        }
        let tags = repo.git(&["show-ref", "--tags"]);
        let writes = fs::read(repo.0.join("writes")).unwrap();
        assert!(publish_signed().status.success());
        assert_eq!(repo.git(&["show-ref", "--tags"]), tags);
        assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);

        // Later, only the changed crate and the CLI that contains it release, at one version.
        fs::write(repo.0.join("crates/forge/feature"), "feature").unwrap();
        repo.git(&["add", "crates/forge/feature"]);
        repo.commit("feat(forge): add another forge");
        fs::remove_file(repo.0.join("promotion-open")).unwrap();
        let next = prepare();
        assert!(next.status.success(), "{next:?}");
        let changed = repo.git(&["diff", "--name-only", "main", "bumpthis/release/main"]);
        assert_eq!(
            changed.lines().collect::<Vec<_>>(),
            [
                "Cargo.lock",
                "crates/cli/CHANGELOG.md",
                "crates/cli/Cargo.toml",
                "crates/forge/CHANGELOG.md",
                "crates/forge/Cargo.toml",
            ]
        );
        let cli = repo.git(&["show", "bumpthis/release/main:crates/cli/Cargo.toml"]);
        assert!(cli.contains("\nversion = \"0.2.0\""), "{cli}");
        assert!(
            cli.contains("bumpthis-forge = { path = \"../forge\", version = \"0.2.0\" }"),
            "{cli}"
        );
        repo.git(&["switch", "-q", "--detach", "bumpthis/release/main"]);
        let build = Command::new("cargo")
            .current_dir(&repo.0)
            .args(["build", "--workspace", "--locked", "--offline"])
            .output()
            .unwrap();
        assert!(build.status.success(), "{build:?}");

        // Each release links to the changes since the same crate's last version.
        repo.git(&["switch", "-q", "main"]);
        merge_prepared(&repo, MergeMethod::MergeCommit);
        let published = publish_signed();
        assert!(published.status.success(), "{published:?}");
        for name in ["bumpthis", "bumpthis-forge"] {
            let record = fs::read(repo.0.join(format!("release-{name}-v0.2.0"))).unwrap();
            let record: Value = serde_json::from_slice(&record).unwrap();
            let range = format!("{name}-v0.1.0...{name}-v0.2.0");
            let link = format!(
                "**Full changes:** [{range}](https://github.com/org/repo/compare/{range})\n"
            );
            let body = record["body"].as_str().unwrap();
            assert!(body.ends_with(&format!("\n\n{link}")), "{body}");
            // The CLI has no change of its own here.
            let entry = "## Dependencies\n\n- update bumpthis-forge to 0.2.0\n";
            assert_eq!(body.starts_with(entry), name == "bumpthis", "{body}");
            assert_eq!(body.contains("Dependencies"), name == "bumpthis", "{body}");
            assert_eq!(body.contains("add another forge"), name == "bumpthis-forge");
        }
    }

    #[test]
    fn reports_only_components_in_the_verified_release() {
        for group in ["[linked-groups]\nworkspace = ['cli', 'lib']", ""] {
            let repo = Repo::init(&["-b", "main"]);
            fs::write(repo.0.join("bumpthis.toml"), format!(
                "{group}\n[components.cli]\npath = 'crates/cli'\ntag-template = 'v{{version}}'\n[components.lib]\ntag-template = 'validation-v{{version}}'\n"
            )).unwrap();
            for (dir, name) in [("crates/cli", "bumpthis"), ("lib", "lib")] {
                fs::create_dir_all(repo.0.join(dir)).unwrap();
                fs::write(
                    repo.0.join(dir).join("Cargo.toml"),
                    format!("[package]\nname = '{name}'\nversion = '0.0.0'\n"),
                )
                .unwrap();
            }
            repo.git(&["add", "."]);
            repo.commit("chore: configure");
            if group.is_empty() {
                repo.git(&["tag", "-a", "v0.0.0", "-m", "prior CLI release"]);
            }
            fs::write(repo.0.join("lib/file"), "feature").unwrap();
            repo.git(&["add", "."]);
            repo.commit("feat: introduce filters");
            let path = mock_forge(&repo);
            let prepared = release(&repo, &path);
            assert!(prepared.status.success(), "{prepared:?}");
            merge_prepared(&repo, MergeMethod::MergeCommit);

            let out = publish_with(&repo, &path, "17", &["--json"]);
            assert!(out.status.success(), "{out:?}");
            let data: Value = serde_json::from_slice(&out.stdout).unwrap();
            let mut releases = vec![];
            if !group.is_empty() {
                releases.push(json!({"component":"cli","version":"0.1.0","tag":"v0.1.0"}));
            }
            releases.push(json!({"component":"lib","version":"0.1.0","tag":"validation-v0.1.0"}));
            assert_eq!(data["data"]["releases"], json!(releases));
        }
    }

    #[test]
    fn local_action_binary_exports_the_verified_release_document() {
        let (repo, path, _) = merged_group(MergeMethod::Squash);
        let output = repo.0.join("outputs");
        let bash = std::env::split_paths(&path)
            .map(|dir| dir.join(format!("bash{}", std::env::consts::EXE_SUFFIX)))
            .find(|file| file.is_file())
            .unwrap();
        let run = Command::new(bash)
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../integrations/github/action.sh"
            ))
            .current_dir(&repo.0)
            .env("PATH", path)
            .env("GITHUB_TOKEN", "fixture")
            .env("GITHUB_PATH", repo.0.join("paths"))
            .env("GITHUB_OUTPUT", &output)
            .env_remove("BUMPTHIS_VERSION")
            .env("BUMPTHIS_BINARY_PATH", forge::cli(&repo).get_program())
            .env(
                "BUMPTHIS_COMMAND",
                "release --write --pr 17 --target main --project org/repo --json",
            )
            .output()
            .unwrap();
        assert!(run.status.success(), "{run:?}");
        let record = fs::read_to_string(output).unwrap();
        assert_eq!(record.lines().count(), 1);
        assert_eq!(
            record.strip_prefix("result=").unwrap().as_bytes(),
            run.stdout
        );
        let document: Value = serde_json::from_slice(&run.stdout).unwrap();
        assert_eq!(document["data"]["releases"][0]["component"], "cli");
    }

    fn publish(repo: &Repo, path: &std::ffi::OsStr) -> std::process::Output {
        publish_with(repo, path, "17", &[])
    }

    fn publish_with(
        repo: &Repo,
        path: &std::ffi::OsStr,
        number: &str,
        extra: &[&str],
    ) -> std::process::Output {
        publish_command(repo, path, number, extra).output().unwrap()
    }

    fn publish_command(
        repo: &Repo,
        path: &std::ffi::OsStr,
        number: &str,
        extra: &[&str],
    ) -> Command {
        let mut cmd = forge::cli(repo);
        cmd.env_remove("ACTIONS_ID_TOKEN_REQUEST_TOKEN");
        if repo.0.join("fixture-identity").exists() {
            cmd.env("GITHUB_ACTIONS", "true")
                .env(
                    "ACTIONS_ID_TOKEN_REQUEST_URL",
                    "https://actions.invalid/token?job=1",
                )
                .env("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "fixture-identity")
                .env("NODE_AUTH_TOKEN", "stored")
                .env("CARGO_REGISTRY_TOKEN", "stored");
        }
        cmd.current_dir(&repo.0)
            .args([
                "release",
                "--pr",
                number,
                "--target",
                "main",
                "--project",
                "org/repo",
            ])
            .args((!extra.contains(&"--dry-run")).then_some("--write"))
            .args(extra)
            .env("BITBUCKET_TOKEN", "fixture")
            .env("GITEA_TOKEN", "fixture")
            .env("GITLAB_TOKEN", "fixture")
            .env("GNUPGHOME", repo.0.join("gnupg"))
            .env(
                "BUMPTHIS_OPENPGP_FINGERPRINT",
                fs::read_to_string(repo.0.join("fingerprint")).unwrap_or_default(),
            )
            .env("BUMPTHIS_SIGSTORE_ISSUER", "https://issuer.invalid")
            .env("BUMPTHIS_SIGSTORE_IDENTITY", "fixture@example.invalid")
            .env("BUMPTHIS_BUILDER_ID", "https://builder.invalid/fixture")
            .env("BUMPTHIS_ARTIFACT_DIR", repo.0.join("artifacts"))
            .env("BUMPTHIS_NOTIFY_TEAM_URL", "https://slack.invalid/fixture")
            .env(
                "BUMPTHIS_NOTIFY_ROOM_URL",
                "https://matrix.invalid/_matrix/client/v3/rooms/%21room%3Ahost/send/m.room.message",
            )
            .env("BUMPTHIS_NOTIFY_ROOM_TOKEN", "matrix-fixture")
            .env(
                "BUMPTHIS_NOTIFY_CHAT_URL",
                "https://discord.invalid/fixture",
            )
            .env("PATH", path)
            .env(
                if cfg!(windows) {
                    "GITHUB_Token"
                } else {
                    "GITHUB_TOKEN"
                },
                "fixture",
            );
        cmd
    }

    #[test]
    fn after_publication_command_retries_against_the_public_release() {
        let (repo, path, _) = merged_packages_with(
            MergeMethod::Squash,
            r#"release-commands.after-publication = { argv = ["sh", "check.sh"], env = ["GITHUB_TOKEN"] }"#,
            |repo| {
                let attempts = repo.0.join("attempts");
                fs::write(
                    repo.0.join("check.sh"),
                    format!(
                        r#"set -eu
test "$GITHUB_TOKEN" = fixture
test "$BUMPTHIS_RELEASE_VERSIONS" = '{{"cli":"0.1.0","lib":"0.1.0"}}'
test -f NEWS.md
if ! test -f '{0}'; then
    echo first > '{0}'
    echo 'retry delivery' >&2
    exit 1
fi
echo again >> '{0}'
"#,
                        attempts
                            .to_str()
                            .unwrap()
                            .replace(std::path::MAIN_SEPARATOR, "/")
                    ),
                )
                .unwrap();
            },
        );
        let preview = publish_with(&repo, &path, "17", &["--dry-run"]);
        assert!(preview.status.success(), "{preview:?}");
        assert!(String::from_utf8_lossy(&preview.stdout).contains("check.sh"));
        assert!(!repo.0.join("attempts").exists());
        let first = publish_with(&repo, &path, "17", &[]);
        assert!(!first.status.success(), "{first:?}");
        assert!(
            String::from_utf8_lossy(&first.stderr).contains("retry delivery"),
            "{first:?}"
        );
        let retry = publish_with(&repo, &path, "17", &[]);
        assert!(retry.status.success(), "{retry:?}");
        assert_eq!(
            fs::read_to_string(repo.0.join("attempts")).unwrap(),
            "first\nagain\n"
        );
    }

    #[test]
    fn pypi_preview_reconciles_wheel_and_sdist_at_local_index() {
        let output = Command::new(if cfg!(windows) { "python" } else { "python3" })
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/pypi/release.py"
            ))
            .arg(env!("CARGO_BIN_EXE_bumpthis"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn pypi_build_validates_project_inputs_and_distributions() {
        let output = Command::new(if cfg!(windows) { "python" } else { "python3" })
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/pypi/test_build.py"
            ))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn plugin_settings(mapping: &str) -> String {
        let interpreter = if cfg!(windows) { "python" } else { "python3" };
        format!(
            "publish = {{ {mapping} }}\nplugins.index = {{ kind='registry', interpreter='{interpreter}', path='index.py', sha256='a6fa670fdb37fac9f34d6c35fa38760db61b93432ce8468701e56e20f41883c2' }}"
        )
    }

    #[test]
    fn registry_plugin_dry_run_looks_up_then_release_publishes_dependencies_first() {
        let (repo, path, _) = merged_packages_with(
            MergeMethod::Squash,
            &plugin_settings("cli='plugin:index', lib='plugin:index'"),
            |repo| {
                fs::write(
                    repo.0.join("index.py"),
                    include_bytes!("fixtures/registry-plugin.py"),
                )
                .unwrap()
            },
        );
        let calls = repo.0.join("registry-calls");
        assert!(!calls.exists());
        let preview = publish_with(&repo, &path, "17", &["--dry-run"]);
        assert!(preview.status.success(), "{preview:?}");
        assert_eq!(
            fs::read_to_string(&calls)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            ["lookup lib", "lookup cli"]
        );
        let release = publish(&repo, &path);
        assert!(release.status.success(), "{release:?}");
        let uploads: Vec<_> = fs::read_to_string(calls)
            .unwrap()
            .lines()
            .filter(|s| s.starts_with("upload"))
            .map(str::to_owned)
            .collect();
        assert_eq!(uploads, ["upload lib", "upload cli"]);
    }

    #[test]
    fn registry_upload_requires_a_valid_reply_even_when_bytes_arrived() {
        let modes = ["unknown", "malformed", "crash", "reported"];
        in_two_chains(&modes, |&mode| {
            let (repo, path, _) = merged_packages_with(
                MergeMethod::Squash,
                &plugin_settings("lib='plugin:index'"),
                |repo| {
                    fs::write(
                        repo.0.join("index.py"),
                        include_bytes!("fixtures/registry-plugin.py"),
                    )
                    .unwrap();
                },
            );
            fs::write(repo.0.join("upload-mode"), mode).unwrap();
            let out = publish(&repo, &path);
            if mode != "reported" {
                assert!(!out.status.success(), "{mode}: {out:?}");
                assert!(
                    String::from_utf8_lossy(&out.stderr).contains("Registry plugin 'index'"),
                    "{out:?}"
                );
                let retry = publish(&repo, &path);
                assert!(retry.status.success(), "{retry:?}");
            } else {
                assert!(out.status.success(), "{out:?}");
            }
            assert_eq!(
                fs::read_to_string(repo.0.join("registry-calls"))
                    .unwrap()
                    .lines()
                    .filter(|s| *s == "upload lib")
                    .count(),
                1
            );
        });
    }

    #[test]
    fn bitbucket_preserves_pending_after_plugin_upload_and_target_rewrite() {
        let (repo, path) = direct_fixture();
        fs::write(
            repo.0.join("index.py"),
            include_bytes!("fixtures/registry-plugin.py"),
        )
        .unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!(
                "{}\n[release-commands.after-publication]\nargv = ['git', 'rev-parse', '--verify', 'missing-ref']\n",
                plugin_settings("'.'='plugin:index'")
            ),
        )
        .unwrap();
        repo.git(&["add", "index.py", "package.json", "bumpthis.toml"]);
        repo.commit("chore: configure publication");
        let run = || release_with(&repo, &path, &["--direct", "--forge", "bitbucket"]);
        let first = run();
        assert!(!first.status.success(), "{first:?}");
        assert!(repo.0.join("widget.artifact").exists(), "{first:?}");

        repo.git(&["reset", "--hard", "main^"]);
        repo.git(&["tag", "-d", "v0.1.0"]);
        let refs = repo.git(&["show-ref"]);
        let retry = run();
        assert!(!retry.status.success(), "{retry:?}");
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert!(
            String::from_utf8_lossy(&retry.stderr).contains("a published package version exists"),
            "{retry:?}"
        );
    }

    #[test]
    fn registry_checks_every_build_digest_before_any_upload() {
        let (repo, path, _) = merged_packages_with(
            MergeMethod::Squash,
            &plugin_settings("lib='plugin:index'"),
            |repo| {
                fs::write(
                    repo.0.join("index.py"),
                    include_bytes!("fixtures/registry-plugin.py"),
                )
                .unwrap();
            },
        );
        fs::write(repo.0.join("stale-manifest"), "").unwrap();
        let out = publish(&repo, &path);
        assert!(!out.status.success(), "{out:?}");
        assert!(
            !repo.0.join("lib.artifact").exists(),
            "uploaded before validating second file"
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Registry plugin 'index'"),
            "{out:?}"
        );
    }

    #[test]
    fn direct_release_publishes_with_the_registry_plugin() {
        let (repo, path) = direct_fixture();
        fs::write(
            repo.0.join("bumpthis.toml"),
            plugin_settings("'.'='plugin:index'"),
        )
        .unwrap();
        fs::write(
            repo.0.join("index.py"),
            include_bytes!("fixtures/registry-plugin.py"),
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml", "index.py"]);
        repo.commit("chore: configure registry");
        let preview = release_with(&repo, &path, &["--direct", "--dry-run"]);
        assert!(preview.status.success(), "{preview:?}");
        let calls = repo.0.join("registry-calls");
        assert_eq!(fs::read_to_string(&calls).unwrap().trim(), "lookup widget");
        let release = release_with(&repo, &path, &["--direct"]);
        assert!(release.status.success(), "{release:?}");
        assert_eq!(
            fs::read(repo.0.join("widget.artifact")).unwrap(),
            b"package"
        );
    }

    #[test]
    fn dry_run_orders_publication_and_keeps_the_forge_and_registry_untouched() {
        let (repo, path, pull) = merged_packages(
            MergeMethod::Squash,
            "publish = { cli = 'npm', lib = 'npm' }",
        );
        executable(&repo, "npm", "#!/bin/sh\ntouch unexpected-npm\nexit 1\n");
        let refs = repo.git(&["show-ref"]);
        let out = publish_with(&repo, &path, "17", &["--dry-run", "--json"]);
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["command"], "release-plan");
        assert_eq!(doc["data"]["revision"], pull["merge_commit_sha"]);
        let steps = doc["data"]["steps"].as_array().unwrap();
        let position = |prefix| {
            steps
                .iter()
                .position(|s| s["action"].as_str().unwrap().starts_with(prefix))
                .unwrap()
        };
        assert!(position("Annotated tag v") < position("Forge release v"));
        assert!(position("Forge release v") < position("Package lib@"));
        assert!(position("Package lib@") < position("Package cli@"));
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert!(!repo.0.join("writes").exists());
        assert!(!repo.0.join("unexpected-npm").exists());
        fs::write(repo.0.join("read-only"), "").unwrap();
        let blocked = publish_with(&repo, &path, "17", &["--dry-run", "--json"]);
        assert!(!blocked.status.success());
        let doc: Value = serde_json::from_slice(&blocked.stdout).unwrap();
        assert_eq!(doc["data"]["revision"], pull["merge_commit_sha"]);
        assert!(doc["data"]["steps"].to_string().contains("ReleaseCreate"));
    }

    fn assert_blocked(out: std::process::Output, message: &str) {
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(2), "{doc}");
        assert!(
            doc["data"]["steps"].as_array().unwrap().iter().any(|step| {
                step["state"] == "blocked" && step["action"].as_str().unwrap().contains(message)
            }),
            "{doc}"
        );
    }

    #[test]
    fn preflight_blocks_a_first_release_tree_with_a_path_conflict() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        fs::write(repo.0.join("docs"), "tracked file").unwrap();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[changelog-files]\n'.' = 'docs/NEWS.md'",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let out = release_with(&repo, &mock_forge(&repo), &["--dry-run", "--json"]);
        assert_blocked(out, "path conflicts with a tracked entry");
    }

    #[test]
    fn preflight_blocks_an_invalid_local_sbom() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            r#"verification = { artifacts = { cli = ["app.bin"] } }"#,
        );
        artifact_fixture(&repo, "app.bin");
        fs::write(repo.0.join("artifacts/app.bin.spdx.json"), "{}").unwrap();
        assert_blocked(
            publish_with(&repo, &path, "17", &["--dry-run", "--json"]),
            "SPDX",
        );
        artifact_fixture(&repo, "app.bin");
        fs::write(repo.0.join("artifacts/app.bin"), "changed").unwrap();
        assert_blocked(
            publish_with(&repo, &path, "17", &["--dry-run", "--json"]),
            "SHA-256",
        );
        assert!(!repo.0.join("writes").exists());
    }

    #[test]
    fn npm_preflight_rejects_private_url_parts_without_echoing_them() {
        for (registry, key) in [
            ("https://marker@registry.invalid/", Some("registry")),
            (
                "https://registry.invalid/#marker",
                Some("@example:registry"),
            ),
            ("https://registry.invalid/?marker", None),
        ] {
            let (repo, path, _) =
                merged_packages_with(MergeMethod::Squash, "publish.lib = 'npm'", |repo| {
                    let mut package = json!({"name":"@example/lib","version":"0.0.0"});
                    if let Some(key) = key {
                        package["publishConfig"] = json!({key: registry});
                    }
                    fs::write(repo.0.join("lib/package.json"), package.to_string()).unwrap();
                });
            let mut cmd = publish_command(&repo, &path, "17", &["--dry-run", "--json"]);
            if key.is_none() {
                cmd.env("npm_config_registry", registry);
            }
            let out = cmd.output().unwrap();
            for stream in [&out.stdout, &out.stderr] {
                assert!(!String::from_utf8_lossy(stream).contains("marker"));
            }
            assert_blocked(out, "Invalid npm publish registry");
        }
    }

    #[test]
    fn preflight_blocks_a_non_string_registry_in_the_committed_manifest() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "[publish]\n'.' = 'npm'").unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0","publishConfig":{"registry":42}}"#,
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: first release");
        let path = mock_forge(&repo);
        assert!(release(&repo, &path).status.success());
        merge_prepared(&repo, MergeMethod::Squash);
        fs::write(repo.0.join("package.json"), "{}").unwrap();
        assert_blocked(
            publish_with(&repo, &path, "17", &["--dry-run", "--json"]),
            "Invalid npm publish registry",
        );
        assert!(!repo.0.join("writes").exists());
    }

    #[test]
    fn preflight_blocks_an_unsigned_existing_tag_when_signing_is_required() {
        let (repo, path, pull) =
            merged_packages(MergeMethod::Squash, "verification = { sign-tags = true }");
        repo.git(&[
            "tag",
            "-a",
            "v0.1.0",
            "-m",
            "unsigned",
            pull["merge_commit_sha"].as_str().unwrap(),
        ]);
        fs::write(repo.0.join("fingerprint"), "A".repeat(40)).unwrap();
        assert_blocked(
            publish_with(&repo, &path, "17", &["--dry-run", "--json"]),
            "no OpenPGP signature",
        );
        assert!(!repo.0.join("writes").exists());
    }

    #[test]
    fn dry_run_keeps_the_plan_with_a_known_blocker() {
        let (repo, path, pull) =
            merged_packages(MergeMethod::Squash, "verification = { sign-tags = true }");
        let out = publish_with(&repo, &path, "17", &["--dry-run", "--json"]);
        assert!(!out.status.success());
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["command"], "release-plan");
        assert_eq!(doc["data"]["revision"], pull["merge_commit_sha"]);
        assert!(
            doc["data"]["steps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["state"] == "blocked"
                    && s["action"].as_str().unwrap().contains("FINGERPRINT"))
        );
        assert!(!repo.0.join("writes").exists());
    }

    fn signing_key(repo: &Repo) -> (String, String) {
        let home = repo.0.join("gnupg");
        let builder = &mut fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(builder, 0o700);
        builder.create(&home).unwrap();
        // Git for Windows ships an MSYS GnuPG that expects a POSIX GNUPGHOME. Name the drive:
        // cygpath returns /tmp, which MSYS processes can map to different directories.
        #[cfg(windows)]
        let home = {
            let (drive, dir) = home.to_str().unwrap().split_once(':').unwrap();
            format!("/{}{}", drive.to_lowercase(), dir.replace('\\', "/"))
        };
        #[cfg(not(windows))]
        let home = home.to_str().unwrap().to_owned();
        let gpg = |args: &[&str]| {
            let out = Command::new("gpg")
                .env("GNUPGHOME", &home)
                .args(["--batch", "--passphrase", ""])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        gpg(&[
            "--quick-generate-key",
            "Fixture <fixture@example.invalid>",
            "ed25519",
            "sign",
            "0",
        ]);
        let keys = gpg(&["--with-colons", "--list-secret-keys"]);
        let fingerprint = keys
            .lines()
            .find(|line| line.starts_with("fpr:"))
            .unwrap()
            .split(':')
            .nth(9)
            .unwrap();
        (home, fingerprint.to_owned())
    }

    #[test]
    fn gitlab_signed_tags_need_push_only_when_missing_and_no_rest_tag_creation() {
        let (repo, path, _) = merged_packages(MergeMethod::Squash, "verification.sign-tags = true");
        let (home, fingerprint) = signing_key(&repo);
        fs::write(repo.0.join("fingerprint"), fingerprint).unwrap();
        let grants = [
            "read_repository_tag",
            "read_release",
            "create_release",
            "push_code",
        ];
        for permissions in [&grants[..], &grants[..2]] {
            gitlab_token(&repo, permissions);
            let out = publish_command(&repo, &path, "17", &["--forge", "gitlab"])
                .env("GNUPGHOME", &home)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        }
    }

    #[test]
    fn signs_and_checks_existing_tags_with_the_selected_key() {
        let (repo, path, pull) =
            merged_packages(MergeMethod::Squash, "verification = { sign-tags = true }");
        let (home, fingerprint) = signing_key(&repo);
        let fingerprint = fingerprint.as_str();
        let publish_signed = || {
            publish_command(&repo, &path, "17", &[])
                .env("GNUPGHOME", &home)
                .output()
                .unwrap()
        };
        for (key, ok) in [
            ("", false),
            (fingerprint, true),
            (fingerprint, true),
            ("1111111111111111111111111111111111111111", false),
        ] {
            fs::write(repo.0.join("fingerprint"), key).unwrap();
            let out = publish_signed();
            assert_eq!(out.status.success(), ok, "{out:?}");
            if key.is_empty() {
                assert!(repo.git(&["tag", "--list"]).is_empty());
            }
        }
        for tag in ["v0.1.0", "lib-v0.1.0"] {
            repo.git_with_env(&["verify-tag", tag], &[("GNUPGHOME", home.as_ref())]);
            fs::write(repo.0.join("fingerprint"), fingerprint).unwrap();
            repo.git(&["tag", "-f", tag, pull["merge_commit_sha"].as_str().unwrap()]);
            assert!(!publish_signed().status.success());
        }
    }

    #[test]
    fn highest_stable_version_controls_the_major_alias_across_branches() {
        let (repo, path, pull) = merged_packages(MergeMethod::Squash, "major-tag = true");
        let commit = pull["merge_commit_sha"].as_str().unwrap();
        repo.git(&["switch", "-c", "maintenance", &format!("{commit}^")]);
        repo.commit("fix: maintenance patch");
        let maintenance = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["tag", "v0.0.1"]);
        repo.git(&["tag", "v0"]);
        repo.git(&["switch", "main"]);
        let out = publish(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(repo.git(&["rev-parse", "v0"]), commit);
        assert_eq!(repo.git(&["rev-parse", "lib-v0"]), commit);

        repo.git(&["tag", "v0.10.0", &maintenance]);
        repo.git(&["tag", "-f", "v0", &maintenance]);
        let replay = publish(&repo, &path);
        assert!(replay.status.success(), "{replay:?}");
        assert_eq!(repo.git(&["rev-parse", "v0"]), maintenance);
    }

    #[test]
    fn latest_label_stays_with_the_highest_version_of_the_selected_component() {
        for (selected, newer, expected) in [
            ("cli", None, ["true", "false"]),
            ("lib", None, ["false", "true"]),
            ("cli", Some("v0.10.0"), ["false", "false"]),
        ] {
            let settings = format!("latest-release = '{selected}'");
            let (repo, path, pull) = merged_packages(MergeMethod::Squash, &settings);
            if let Some(tag) = newer {
                let commit = pull["merge_commit_sha"].as_str().unwrap();
                repo.git(&["switch", "-c", "next", &format!("{commit}^")]);
                repo.commit("feat: next line");
                repo.git(&["tag", tag]);
                repo.git(&["switch", "main"]);
            }
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            for (tag, latest) in ["v0.1.0", "lib-v0.1.0"].into_iter().zip(expected) {
                let record = fs::read(repo.0.join(format!("release-{tag}"))).unwrap();
                let record: Value = serde_json::from_slice(&record).unwrap();
                assert_eq!(record["make_latest"], latest, "{selected} {tag}");
            }
        }
    }

    #[test]
    fn mixed_batch_announces_only_public_releases_once_in_either_order() {
        for (draft, public_tag) in [("lib", "v0.1.0"), ("cli", "lib-v0.1.0")] {
            let settings =
                format!("notifications = {{ team = 'slack' }}\ncomponents.{draft}.draft = true");
            let (repo, path, _) = merged_packages(MergeMethod::Squash, &settings);
            notification_fixtures(&repo, &[("slack", 200)]);
            for expected in ["sent", "skipped"] {
                let out = publish_with(&repo, &path, "17", &["--json"]);
                assert!(out.status.success(), "{out:?}");
                let result: Value = serde_json::from_slice(&out.stdout).unwrap();
                assert_eq!(result["data"]["notifications"]["team"], expected);
            }
            let sent = fs::read_to_string(repo.0.join("slack-messages")).unwrap();
            let message: Value = serde_json::from_str(&sent).unwrap();
            assert_eq!(
                message["text"],
                format!(
                    "Released {public_tag} — https://github.com/org/repo/releases/tag/{public_tag}"
                )
            );
        }
    }

    #[test]
    fn keeps_drafts_and_moves_only_the_major_alias_on_stable_release() {
        let (repo, path, pull) = merged_packages(
            MergeMethod::Squash,
            "draft = true\nmajor-tag = true\nsignoff = 'Release Bot <bot@example.org>'",
        );
        let commit = pull["merge_commit_sha"].as_str().unwrap();
        let head = pull["head"]["sha"].as_str().unwrap();
        assert!(
            repo.git(&["show", "-s", "--format=%B", head])
                .ends_with("Signed-off-by: Release Bot <bot@example.org>")
        );
        repo.git(&["tag", "v0", &format!("{commit}^")]);
        for _ in 0..2 {
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            for (tag, alias) in [("v0.1.0", "v0"), ("lib-v0.1.0", "lib-v0")] {
                let record: Value = serde_json::from_slice(
                    &fs::read(repo.0.join(format!("release-{tag}"))).unwrap(),
                )
                .unwrap();
                assert_eq!(record["draft"], true);
                assert_eq!(repo.git(&["rev-parse", alias]), commit);
                assert_eq!(
                    repo.git(&["rev-parse", &format!("{tag}^{{commit}}")]),
                    commit
                );
            }
        }
        assert!(repo.git(&["tag", "-l", "v0.1"]).is_empty());
    }

    fn artifact_fixture(repo: &Repo, name: &str) -> Value {
        let artifacts = repo.0.join("artifacts");
        fs::create_dir_all(&artifacts).unwrap();
        fs::write(artifacts.join(name), b"abc").unwrap();
        let sbom = json!({
            "spdxVersion":"SPDX-2.3","SPDXID":"SPDXRef-DOCUMENT","dataLicense":"CC0-1.0",
            "name":"app","documentNamespace":"https://example.invalid/sbom/1",
            "creationInfo":{"created":"2026-01-01T00:00:00Z","creators":["Tool: fixture"]},
            "files":[{"SPDXID":"SPDXRef-file","fileName":name,"checksums":[{"algorithm":"SHA256","checksumValue":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}]}]
        });
        fs::write(
            artifacts.join(format!("{name}.spdx.json")),
            sbom.to_string(),
        )
        .unwrap();
        executable(repo, "cosign", include_str!("fixtures/cosign.py"));
        sbom
    }

    #[test]
    fn integrated_preview_checks_plain_attachment_inputs_and_stored_bytes() {
        let (repo, path, _) =
            merged_packages(MergeMethod::Squash, "attachments.lib = ['manual.txt']");
        let inspect = || publish_with(&repo, &path, "17", &["--dry-run", "--json"]);
        assert_blocked(inspect(), "manual.txt");
        let dir = repo.0.join("artifacts");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("manual.txt"), "guide").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let input = dir.join("manual.txt");
            let permissions = fs::metadata(&input).unwrap().permissions();
            fs::set_permissions(&input, fs::Permissions::from_mode(0o000)).unwrap();
            if fs::File::open(&input).is_err() {
                assert_blocked(inspect(), "Cannot read artifact input 'manual.txt'");
            }
            fs::set_permissions(&input, permissions).unwrap();
        }
        let state = || {
            let out = inspect();
            assert!(out.status.success(), "{out:?}");
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            doc["data"]["steps"]
                .as_array()
                .unwrap()
                .iter()
                .find(|step| step["action"] == "Attachment manual.txt on lib-v0.1.0")
                .unwrap()["state"]
                .clone()
        };
        assert_eq!(state(), "planned");
        assert!(!repo.0.join("writes").exists());
        assert!(publish(&repo, &path).status.success());
        assert_eq!(state(), "done");
        fs::write(dir.join("manual.txt"), "changed").unwrap();
        assert_blocked(inspect(), "conflicting digest");
    }

    #[test]
    fn integrated_preview_checks_trusted_publishing_without_requesting_credentials() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "trusted-publishing = true\npublish.lib = 'crates-io'",
        );
        let inspect = |event: &str| {
            publish_command(&repo, &path, "17", &["--dry-run", "--json"])
                .env("GITHUB_EVENT_NAME", event)
                .output()
                .unwrap()
        };
        assert_blocked(inspect("push"), "id-token: write");
        fs::write(repo.0.join("fixture-identity"), "").unwrap();
        fs::write(repo.0.join("first-publication"), "").unwrap();
        assert_blocked(inspect("push"), "first version");
        fs::remove_file(repo.0.join("first-publication")).unwrap();
        for event in ["pull_request_target", "workflow_run"] {
            assert_blocked(inspect(event), "crates.io blocks trusted publishing");
        }
        let out = inspect("push");
        assert!(out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("Revoke the temporary crates.io token")
        );
        assert!(!repo.0.join("verified-crate").exists());
        assert!(!repo.0.join("token-requests").exists());
        assert!(!repo.0.join("uploads").exists());
    }

    #[test]
    fn unresolved_npm_registry_blocks_trusted_publication() {
        let (repo, path, _) = merged_packages_with(
            MergeMethod::Squash,
            "trusted-publishing = true\npublish.lib = 'npm'",
            |repo| {
                fs::write(
                    repo.0.join("lib/.npmrc"),
                    "registry=${REVIEW_NPM_REGISTRY}\n",
                )
                .unwrap();
            },
        );
        fs::write(repo.0.join("fixture-identity"), "").unwrap();
        let out = publish_with(&repo, &path, "17", &["--dry-run", "--json"]);
        assert_blocked(out, "Cannot resolve npm package registry.");
        assert!(!repo.0.join("token-requests").exists());
    }

    #[test]
    fn integrated_preview_lists_comments_and_recognizes_delivery_markers() {
        let (repo, path, _) = merged_packages(MergeMethod::Squash, "release-comments = true");
        fs::write(repo.0.join("mock-comments"), "").unwrap();
        let inspect = || {
            let out = publish_with(&repo, &path, "17", &["--dry-run"]);
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        let text = inspect();
        assert!(
            text.contains("[planned] Release comment on pull request #23"),
            "{text}"
        );
        assert!(
            text.contains("[planned] Release comment on issue #42"),
            "{text}"
        );
        assert!(!repo.0.join("comments-23").exists());
        assert!(!repo.0.join("comments-42").exists());
        assert!(publish(&repo, &path).status.success());
        let again = inspect();
        assert!(
            again.contains("[done] Release comment on issue #42"),
            "{again}"
        );
        let file = repo.0.join("release-v0.1.0");
        let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        record.as_object_mut().unwrap().remove("html_url");
        fs::write(file, record.to_string()).unwrap();
        fs::remove_file(repo.0.join("comments-42")).unwrap();
        let deferred = inspect();
        assert!(
            deferred.contains("Missing release link for v0.1.0"),
            "{deferred}"
        );
        assert!(
            !deferred.contains("[planned] Release comment"),
            "{deferred}"
        );
    }

    #[test]
    fn plain_attachments_require_every_input_before_publication() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "attachments = { cli = ['tool.bin'], lib = ['manual.txt'] }",
        );
        let inputs = repo.0.join("artifacts");
        fs::create_dir(&inputs).unwrap();
        fs::write(inputs.join("tool.bin"), "build").unwrap();
        let failed = publish(&repo, &path);
        assert!(
            String::from_utf8_lossy(&failed.stderr).contains("manual.txt"),
            "{failed:?}"
        );
        assert!(repo.git(&["tag", "--list"]).is_empty());
        assert!(!repo.0.join("release-v0.1.0").exists());

        fs::write(inputs.join("manual.txt"), "usage").unwrap();
        let success = publish(&repo, &path);
        assert!(success.status.success(), "{success:?}");
        assert!(publish(&repo, &path).status.success());
        fs::write(inputs.join("tool.bin"), "different build").unwrap();
        let failed = publish(&repo, &path);
        assert!(
            String::from_utf8_lossy(&failed.stderr).contains("conflicting digest"),
            "{failed:?}"
        );
        assert_eq!(
            fs::read(repo.0.join("assets-1/tool.bin")).unwrap(),
            b"build"
        );
    }

    const GITEA_29: &[&str] = &["--forge", "gitea", "--host", "gitea.test"];

    #[test]
    fn gitea_29_selects_latest_across_direct_and_staged_releases() {
        for (newer, expected) in [(false, "true"), (true, "false")] {
            let (repo, path, pull) = merged_packages(
                MergeMethod::Squash,
                "latest-release = 'lib'\nattachments.lib = ['manual.txt']\ncomponents.lib.tag-template = '{component}@{version}'",
            );
            if newer {
                let commit = pull["merge_commit_sha"].as_str().unwrap();
                repo.git(&["switch", "-c", "next", &format!("{commit}^")]);
                repo.commit("feat: next line");
                repo.git(&["tag", "lib@0.10.0"]);
                repo.git(&["switch", "main"]);
            }
            let inputs = repo.0.join("artifacts");
            fs::create_dir(&inputs).unwrap();
            fs::write(inputs.join("manual.txt"), "usage").unwrap();
            for _ in 0..2 {
                let out = publish_with(&repo, &path, "17", GITEA_29);
                assert!(out.status.success(), "{out:?}");
            }
            // Both publish paths share the version lookup. Replay only verifies the records.
            let lookups = fs::read_to_string(repo.0.join("version-requests")).unwrap();
            assert_eq!(lookups.lines().count(), 1);
            for (tag, latest) in [("v0.1.0", "false"), ("lib@0.1.0", expected)] {
                let record = fs::read(repo.0.join(format!("release-{tag}"))).unwrap();
                let record: Value = serde_json::from_slice(&record).unwrap();
                assert_eq!(record["make_latest"], latest, "{tag}");
                assert_eq!(record["immutable"], true, "{tag}");
            }
        }
    }

    #[test]
    fn gitea_29_checks_attachment_digests_even_without_local_inputs() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "attachments.lib = ['manual.txt']\ncomponents.lib.tag-template = '{component}@{version}'",
        );
        let inputs = repo.0.join("artifacts");
        fs::create_dir(&inputs).unwrap();
        let manual = inputs.join("manual.txt");
        fs::write(&manual, "usage").unwrap();
        let publish = || publish_with(&repo, &path, "17", GITEA_29);
        let out = publish();
        assert!(out.status.success(), "{out:?}");
        assert!(!repo.0.join("version-requests").exists());
        fs::remove_file(&manual).unwrap();
        let verify = || {
            publish_command(&repo, &path, "17", GITEA_29)
                .args(["--packages-only", "npm"])
                .output()
                .unwrap()
        };
        let stored = repo.0.join("gitea-7");
        let digest = repo.0.join("gitea-7.digest");
        let verified = verify();
        assert!(verified.status.success(), "{verified:?}");
        fs::write(&stored, "corrupt download").unwrap();
        let failed = verify();
        assert!(
            String::from_utf8_lossy(&failed.stderr).contains("does not match its SHA-256 digest"),
            "{failed:?}"
        );
        fs::write(&stored, "usage").unwrap();
        for invalid in ["", "sha256:abc", "sha512:abc"] {
            fs::write(&digest, invalid).unwrap();
            let failed = verify();
            assert!(!failed.status.success(), "{invalid}: {failed:?}");
            assert!(String::from_utf8_lossy(&failed.stderr).contains("SHA-256"));
        }
        // Attachments uploaded before the upgrade have no stored digest.
        fs::remove_file(digest).unwrap();
        assert!(verify().status.success());

        // A retry never tries to replace a missing asset on the locked release.
        fs::write(manual, "usage").unwrap();
        fs::remove_file(&stored).unwrap();
        let failed = publish();
        assert!(String::from_utf8_lossy(&failed.stderr).contains("published release"));
        assert!(!stored.exists());
    }

    #[test]
    fn gitea_upload_removes_its_racing_copy_and_reads_the_winning_bytes() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "latest-release = 'lib'\nattachments.lib = ['manual.txt', 'tool.bin']\ncomponents.lib.tag-template = '{component}@{version}'",
        );
        let inputs = repo.0.join("artifacts");
        fs::create_dir(&inputs).unwrap();
        fs::write(inputs.join("manual.txt"), "usage").unwrap();
        fs::write(inputs.join("tool.bin"), "losing build").unwrap();
        let publish = || publish_with(&repo, &path, "17", &["--forge", "gitea"]);
        let failed = publish();
        assert!(
            String::from_utf8_lossy(&failed.stderr).contains("conflicting digest"),
            "{failed:?}"
        );
        assert_eq!(fs::read(repo.0.join("gitea-11")).unwrap(), b"winning build");
        assert!(!repo.0.join("gitea-22").exists());
        fs::write(inputs.join("tool.bin"), "winning build").unwrap();
        let out = publish();
        assert!(out.status.success(), "{out:?}");
        let record: Value =
            serde_json::from_slice(&fs::read(repo.0.join("release-lib@0.1.0")).unwrap()).unwrap();
        assert_eq!(record["draft"], false);
        assert!(record.get("make_latest").is_none());
        assert!(!repo.0.join("version-requests").exists());
    }

    fn gitlab_token(repo: &Repo, extra: &[&str]) {
        let mut permissions = vec!["read_project", "download_code", "read_merge_request"];
        permissions.extend_from_slice(extra);
        fs::write(
            repo.0.join("gitlab-permissions.json"),
            json!(permissions).to_string(),
        )
        .unwrap();
    }

    fn gitlab_release_token(repo: &Repo, extra: &[&str]) {
        let mut permissions = vec![
            "read_repository_tag",
            "create_repository_tag",
            "read_release",
            "create_release",
        ];
        permissions.extend_from_slice(extra);
        gitlab_token(repo, &permissions);
    }

    #[test]
    fn gitlab_requires_note_permissions_only_for_existing_requests_and_pending_replies() {
        let (repo, path) = direct_fixture();
        let mut grants = vec!["push_code", "create_merge_request", "update_merge_request"];
        gitlab_token(&repo, &grants);
        let prepare = || release_with(&repo, &path, &["--forge", "gitlab"]);
        let created = prepare();
        assert!(created.status.success(), "{created:?}");
        let denied = prepare();
        assert!(String::from_utf8_lossy(&denied.stderr).contains("read_work_item"));
        grants.push("read_work_item");
        gitlab_token(&repo, &grants);
        let refreshed = prepare();
        assert!(refreshed.status.success(), "{refreshed:?}");
        repo.commit("fix: another change");
        fs::write(
            repo.0.join("gitlab-notes.json"),
            json!([{"id":1, "author":{"id":5}, "body":"/bumpthis notes Updated notes"}])
                .to_string(),
        )
        .unwrap();
        fs::remove_file(repo.0.join("gitlab-write")).unwrap();
        let before = repo.git(&["show-ref"]);
        let blocked = prepare();
        assert!(!blocked.status.success(), "{blocked:?}");
        assert!(
            String::from_utf8_lossy(&blocked.stderr).contains("create_work_item"),
            "{blocked:?}"
        );
        assert_eq!(repo.git(&["show-ref"]), before);
        assert!(!repo.0.join("gitlab-write").exists());
    }

    #[test]
    fn gitlab_disabled_registry_blocks_a_later_attachment_before_any_write() {
        let (repo, path, _) =
            merged_packages(MergeMethod::Squash, "attachments.lib = ['manual.txt']");
        fs::write(repo.0.join("registry-disabled"), "").unwrap();
        fs::create_dir(repo.0.join("artifacts")).unwrap();
        fs::write(repo.0.join("artifacts/manual.txt"), "usage").unwrap();
        let before = repo.git(&["show-ref"]);
        for flags in [
            &["--forge", "gitlab", "--dry-run"][..],
            &["--forge", "gitlab"],
        ] {
            let out = publish_with(&repo, &path, "17", flags);
            assert!(!out.status.success(), "{out:?}");
            let message = [out.stdout, out.stderr].concat();
            assert!(String::from_utf8_lossy(&message).contains("package registry is disabled"));
        }
        assert_eq!(repo.git(&["show-ref"]), before);
        assert!(!repo.0.join("gitlab-write").exists());
    }

    #[test]
    fn gitlab_registry_jobs_and_replays_reuse_tags_and_verified_files_without_writes() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "major-tag = true\nattachments.lib = ['manual.txt']\npublish.lib = 'npm'",
        );
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        fs::create_dir(repo.0.join("artifacts")).unwrap();
        fs::write(repo.0.join("artifacts/manual.txt"), "usage").unwrap();
        let run = |args: &[&str]| {
            publish_with(
                &repo,
                &path,
                "17",
                &[&["--forge", "gitlab"][..], args].concat(),
            )
        };
        let first = run(&["--defer-packages"]);
        assert!(first.status.success(), "{first:?}");
        fs::remove_file(repo.0.join("gitlab-write")).unwrap();
        let reads = ["read_repository_tag", "read_release", "read_package"];
        gitlab_token(&repo, &reads);
        let refs = repo.git(&["show-ref"]);
        for args in [
            &["--defer-packages", "--dry-run"][..],
            &["--defer-packages"],
            &["--packages-only", "npm", "--dry-run"],
            &["--packages-only", "npm"],
        ] {
            let out = run(args);
            assert!(out.status.success(), "{out:?}");
        }
        assert_eq!(uploads(&repo), "lib\n");
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert!(!repo.0.join("gitlab-write").exists());
        gitlab_token(&repo, &reads[..2]);
        let blocked = run(&["--defer-packages"]);
        assert!(String::from_utf8_lossy(&blocked.stderr).contains("read_package"));
        // A staged file and its tag can outlive an interrupted release creation.
        fs::remove_file(repo.0.join("release-lib-v0.1.0")).unwrap();
        gitlab_token(&repo, &[&reads[..], &["create_release"]].concat());
        let retry = run(&["--defer-packages"]);
        assert!(retry.status.success(), "{retry:?}");
    }

    #[test]
    fn gitlab_checks_permissions_for_all_components_before_the_first_write() {
        for (settings, extra, missing) in [
            ("major-tag = true", &[][..], "push_code"),
            ("verification.sign-tags = true", &[], "push_code"),
            (
                "attachments.lib = ['manual.txt']",
                &["read_package"],
                "create_package",
            ),
            (
                "attachments.lib = ['manual.txt']",
                &["create_package"],
                "read_package",
            ),
        ] {
            let (repo, path, _) = merged_packages(MergeMethod::Squash, settings);
            gitlab_release_token(&repo, extra);
            let inputs = repo.0.join("artifacts");
            fs::create_dir(&inputs).unwrap();
            fs::write(inputs.join("manual.txt"), "usage").unwrap();
            let refs = repo.git(&["show-ref"]);
            let plan = publish_with(&repo, &path, "17", &["--forge", "gitlab", "--dry-run"]);
            let output = String::from_utf8_lossy(&plan.stdout);
            assert!(!plan.status.success(), "{plan:?}");
            assert!(
                output
                    .lines()
                    .any(|line| line.starts_with("[blocked]") && line.contains(missing)),
                "{output}"
            );
            assert!(output.contains("Forge release lib-v0.1.0"), "{output}");
            let out = publish_with(&repo, &path, "17", &["--forge", "gitlab"]);
            assert!(!out.status.success(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(missing),
                "{out:?}"
            );
            assert!(!repo.0.join("gitlab-write").exists(), "{settings}");
            assert_eq!(repo.git(&["show-ref"]), refs, "{settings}");
        }
    }

    #[test]
    fn gitlab_direct_checks_package_access_before_landing() {
        let (repo, path) = direct_fixture();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "attachments = { '.' = ['manual.txt'] }",
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml"]);
        repo.commit("chore: configure attachment");
        fs::create_dir(repo.0.join("artifacts")).unwrap();
        fs::write(repo.0.join("artifacts/manual.txt"), "usage").unwrap();
        gitlab_release_token(&repo, &["push_code", "read_package"]);
        let refs = repo.git(&["show-ref"]);
        let out = release_with(&repo, &path, &["--direct", "--forge", "gitlab"]);
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("create_package"),
            "{out:?}"
        );
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert!(!repo.0.join("gitlab-write").exists());
    }

    #[test]
    fn gitlab_fast_forward_without_merge_fields_releases_the_verified_head_without_push() {
        let (repo, path, pull) = merged_group(MergeMethod::FastForward);
        gitlab_release_token(&repo, &[]);
        let out = publish_with(&repo, &path, "17", &["--forge", "gitlab"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(repo.git(&["rev-parse", "v0.1.0"]), pull["head"]["sha"]);
    }

    #[test]
    fn gitlab_resend_preview_needs_no_push_or_package_upload() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "major-tag = true\nattachments.lib = ['manual.txt']\nnotifications.team = 'slack'",
        );
        let inputs = repo.0.join("artifacts");
        fs::create_dir(&inputs).unwrap();
        fs::write(inputs.join("manual.txt"), "usage").unwrap();
        gitlab_release_token(&repo, &["push_code", "read_package", "create_package"]);
        let out = publish_command(&repo, &path, "17", &["--forge", "gitlab"])
            .env_remove("BUMPTHIS_NOTIFY_TEAM_URL")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        gitlab_release_token(&repo, &["read_package"]);
        let plan = publish_with(
            &repo,
            &path,
            "17",
            &["--forge", "gitlab", "--dry-run", "--resend", "team"],
        );
        assert!(plan.status.success(), "{plan:?}");
    }

    #[test]
    fn gitlab_release_uses_persisted_package_links() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "attachments = { cli = ['tool.bin', 'manual.txt'] }",
        );
        let inputs = repo.0.join("artifacts");
        fs::create_dir(&inputs).unwrap();
        fs::write(inputs.join("tool.bin"), "build").unwrap();
        fs::write(inputs.join("manual.txt"), "usage").unwrap();
        let publish = || publish_with(&repo, &path, "17", &["--forge", "gitlab"]);
        let inspect = || publish_with(&repo, &path, "17", &["--forge", "gitlab", "--dry-run"]);
        let planned = inspect();
        assert!(planned.status.success(), "{planned:?}");
        assert!(
            String::from_utf8_lossy(&planned.stdout)
                .contains("[planned] Stage generic package attachment tool.bin")
        );
        let out = publish();
        assert!(out.status.success(), "{out:?}");
        assert!(publish().status.success());
        let done = inspect();
        assert!(done.status.success(), "{done:?}");
        assert!(
            String::from_utf8_lossy(&done.stdout)
                .contains("[done] Stage generic package attachment tool.bin")
        );
        let release = repo.0.join("release-v0.1.0");
        let record: Value = serde_json::from_slice(&fs::read(&release).unwrap()).unwrap();
        assert_eq!(record["assets"]["links"].as_array().unwrap().len(), 2);
        fs::write(inputs.join("tool.bin"), "other").unwrap();
        fs::write(repo.0.join("racing-gitlab-release"), "").unwrap();
        let failed = publish();
        assert!(
            String::from_utf8_lossy(&failed.stderr).contains("conflicting content"),
            "{failed:?}"
        );
        assert_eq!(
            record,
            serde_json::from_slice::<Value>(&fs::read(release).unwrap()).unwrap()
        );
    }

    #[test]
    fn retries_an_interrupted_github_draft_asset_upload() {
        let (repo, path, _) = merged_packages(
            MergeMethod::MergeCommit,
            r#"verification = { artifacts = { cli = ["app.bin"] } }"#,
        );
        artifact_fixture(&repo, "app.bin");
        fs::write(repo.0.join("interrupt-upload"), "app.bin").unwrap();

        let draft = || {
            let record = fs::read(repo.0.join("release-v0.1.0")).unwrap();
            serde_json::from_slice::<Value>(&record).unwrap()["draft"].clone()
        };
        let stored = repo.0.join("assets-1");
        assert!(!publish(&repo, &path).status.success());
        assert_eq!(draft(), true);
        assert!(fs::read(stored.join("app.bin")).unwrap().is_empty());

        fs::write(repo.0.join("redirect-assets"), "http").unwrap();
        assert!(!publish(&repo, &path).status.success());
        assert_eq!(draft(), true);
        assert!(!repo.0.join("followed-redirect").exists());
        fs::write(repo.0.join("redirect-assets"), "https").unwrap();
        let retry = publish(&repo, &path);
        assert!(retry.status.success(), "{retry:?}");
        assert!(repo.0.join("followed-redirect").exists());
        assert_eq!(draft(), false);
        assert_eq!(fs::read(stored.join("app.bin")).unwrap(), b"abc");
        assert_eq!(fs::read_dir(stored).unwrap().count(), 4);
    }

    #[test]
    fn draft_waits_for_verified_artifacts_and_reuses_uploaded_evidence() {
        let (repo, path, pull) = merged_packages(
            MergeMethod::Squash,
            r#"attachments = { cli = ["README.txt"] }
verification = { artifacts = { cli = ["app.bin"] } }
notifications = { team = "slack" }"#,
        );
        notification_fixtures(&repo, &[("slack", 204)]);
        let sbom = artifact_fixture(&repo, "app.bin");
        fs::write(repo.0.join("artifacts/README.txt"), "usage").unwrap();
        let artifacts = repo.0.join("artifacts");
        let record = repo.0.join("release-v0.1.0");
        let draft = || {
            serde_json::from_slice::<Value>(&fs::read(&record).unwrap()).unwrap()["draft"].clone()
        };
        fs::write(repo.0.join("reject-cert"), "").unwrap();
        let inspect = || publish_with(&repo, &path, "17", &["--dry-run"]);
        let planned = inspect();
        assert!(planned.status.success(), "{planned:?}");
        let text = String::from_utf8(planned.stdout).unwrap();
        assert!(text.contains("[planned] Attachment app.bin.sigstore.json"));
        assert!(text.contains("[planned] Send notification to team"));
        assert!(!repo.0.join("writes").exists());
        assert!(!repo.0.join("slack-messages").exists());
        assert!(!publish(&repo, &path).status.success());
        assert_eq!(draft(), true);
        assert!(!repo.0.join("slack-messages").exists());
        fs::remove_file(repo.0.join("reject-cert")).unwrap();
        let out = publish(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(draft(), false);
        let completed = inspect();
        assert!(completed.status.success(), "{completed:?}");
        let text = String::from_utf8(completed.stdout).unwrap();
        assert!(text.contains("[done] Attachment app.bin.sigstore.json"));
        assert!(text.contains("[done] Skip automatic notification to team"));
        let stored = repo.0.join("assets-1");
        let statement: Value =
            serde_json::from_slice(&fs::read(stored.join("app.bin.intoto.json")).unwrap()).unwrap();
        assert_eq!(
            statement["subject"][0]["digest"]["sha256"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            statement["predicate"]["buildDefinition"]["resolvedDependencies"][0]["digest"]["gitCommit"],
            pull["merge_commit_sha"]
        );
        assert_eq!(
            statement["predicate"]["runDetails"]["builder"]["id"],
            "https://builder.invalid/fixture"
        );
        assert_eq!(
            fs::read(stored.join("app.bin.spdx.json")).unwrap(),
            sbom.to_string().as_bytes()
        );
        let again = publish(&repo, &path);
        assert!(again.status.success(), "{again:?}");
        fs::rename(&artifacts, repo.0.join("inputs-offline")).unwrap();
        let prior_writes = fs::read(repo.0.join("writes")).unwrap();
        let resend = publish_with(&repo, &path, "17", &["--resend", "team"]);
        assert!(resend.status.success(), "{resend:?}");
        assert_eq!(fs::read(repo.0.join("writes")).unwrap(), prior_writes);
        assert_eq!(
            fs::read_to_string(repo.0.join("slack-messages"))
                .unwrap()
                .lines()
                .count(),
            2
        );
        fs::rename(repo.0.join("inputs-offline"), &artifacts).unwrap();
        for name in [
            "app.bin",
            "app.bin.spdx.json",
            "app.bin.intoto.json",
            "app.bin.sigstore.json",
        ] {
            let asset = stored.join(name);
            let original = fs::read(&asset).unwrap();
            fs::write(&asset, "changed").unwrap();
            assert!(!publish(&repo, &path).status.success(), "{name}");
            assert_eq!(fs::read(&asset).unwrap(), b"changed");
            fs::write(asset, original).unwrap();
        }
    }

    #[test]
    fn release_comments_follow_surviving_changes_at_integration_despite_a_failed_lookup() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), "release-comments = true").unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"1.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml", "package.json"]);
        repo.commit("chore: configure");
        repo.git(&["tag", "v1.0.0"]);
        let fix = |file: &str| {
            fs::write(repo.0.join(file), "fixed").unwrap();
            repo.git(&["add", file]);
            repo.commit(&format!("fix: {file}"));
            repo.git(&["rev-parse", "HEAD"])
        };
        let early = fix("early");
        let removed = fix("removed");
        let path = mock_forge(&repo);
        let prepared = release(&repo, &path);
        assert!(prepared.status.success(), "{prepared:?}");

        let late = fix("late");
        repo.git(&["revert", "--no-edit", &removed]);
        merge_prepared(&repo, MergeMethod::MergeCommit);
        fs::write(
            repo.0.join("mock-comments"),
            json!({early:23, late:24, removed:25}).to_string(),
        )
        .unwrap();
        let out = publish(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        assert!(
            repo.0.join("comments-24").exists(),
            "late fix missed: {out:?}"
        );
        assert!(
            !repo.0.join("comments-25").exists(),
            "reverted fix included"
        );
        assert!(repo.0.join("comments-23").exists());
        assert!(
            repo.0.join("comments-42").exists(),
            "confirmed issue missed: {out:?}"
        );
        assert!(String::from_utf8_lossy(&out.stderr).contains("#24"));
    }

    #[test]
    fn release_comments_follow_an_override_on_a_plugin_ignored_message() {
        let repo = Repo::init(&["-b", "main"]);
        super::commit_rules::configure(&repo);
        let path = repo.0.join("bumpthis.toml");
        let plugin = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("release-comments = true\n{plugin}")).unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"1.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        repo.git(&["tag", "v1.0.0"]);
        repo.commit("SYNC metadata\n\nBEGIN_COMMIT_OVERRIDE\nfeat: handwritten addition\nEND_COMMIT_OVERRIDE");
        let carrier = repo.git(&["rev-parse", "HEAD"]);
        let path = mock_forge(&repo);
        let prepared = release(&repo, &path);
        assert!(prepared.status.success(), "{prepared:?}");
        merge_prepared(&repo, MergeMethod::Squash);
        fs::write(
            repo.0.join("mock-comments"),
            json!({carrier:23}).to_string(),
        )
        .unwrap();
        let preview = publish_with(&repo, &path, "17", &["--dry-run"]);
        assert!(preview.status.success(), "{preview:?}");
        let plan = String::from_utf8(preview.stdout).unwrap();
        for target in ["pull request #23", "issue #42"] {
            assert!(
                plan.contains(&format!("Release comment on {target}")),
                "{plan}"
            );
        }
        let publication = publish(&repo, &path);
        assert!(publication.status.success(), "{publication:?}");
        for n in [23, 42] {
            assert!(
                repo.0.join(format!("comments-{n}")).exists(),
                "missing #{n}"
            );
        }
    }

    #[test]
    fn change_file_only_release_comments_on_its_pull_and_closed_issue() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("bumpthis.toml"),
            "release-comments = true\n[components.api]\n",
        )
        .unwrap();
        fs::create_dir(repo.0.join("api")).unwrap();
        fs::write(
            repo.0.join("api/package.json"),
            r#"{"name":"api","version":"1.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        repo.git(&["tag", "api-v1.0.0"]);
        fs::create_dir(repo.0.join(".changeset")).unwrap();
        fs::write(
            repo.0.join(".changeset/api.md"),
            "---\napi: patch\n---\nAPI note.",
        )
        .unwrap();
        repo.git(&["add", ".changeset"]);
        repo.commit("chore: document API");
        let commit = repo.git(&["rev-parse", "HEAD"]);
        let path = mock_forge(&repo);
        let prepared = release(&repo, &path);
        assert!(prepared.status.success(), "{prepared:?}");
        merge_prepared(&repo, MergeMethod::Squash);
        fs::write(repo.0.join("mock-comments"), json!({commit:23}).to_string()).unwrap();
        let out = publish(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        for n in [23, 42] {
            assert!(
                repo.0.join(format!("comments-{n}")).exists(),
                "missing #{n}: {out:?}"
            );
        }
    }

    #[test]
    fn release_comments_wait_for_complete_commit_associations() {
        let (repo, path, _) = merged_packages(MergeMethod::Squash, "release-comments = true");
        fs::write(repo.0.join("mock-comments"), "").unwrap();
        let commit = repo.git(&["log", "-1", "--format=%H", "--grep=chore: configure"]);
        let failure = repo.0.join("fail-pull-lookup");
        fs::write(&failure, &commit).unwrap();
        let out = publish(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(&commit),
            "{out:?}"
        );
        let recipients = ["comments-23", "comments-42"];
        assert!(recipients.iter().all(|item| !repo.0.join(item).exists()));

        fs::remove_file(failure).unwrap();
        assert!(publish(&repo, &path).status.success());
        for item in recipients {
            let comments: Vec<Value> =
                serde_json::from_slice(&fs::read(repo.0.join(item)).unwrap()).unwrap();
            assert_eq!(comments.len(), 1);
            let body = comments[0]["body"].as_str().unwrap();
            assert!(
                body.contains("cli v0.1.0") && body.contains("lib v0.1.0"),
                "{body}"
            );
        }
    }

    #[test]
    fn release_comments_are_opt_in_and_reruns_fill_only_missing_items() {
        for enabled in [false, true] {
            let settings = if enabled {
                "release-comments = true"
            } else {
                ""
            };
            let (repo, path, merged) = merged_packages(MergeMethod::Squash, settings);
            fs::write(repo.0.join("mock-comments"), "").unwrap();
            fs::write(repo.0.join("fail-comment"), "").unwrap();
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            let pull = repo.0.join("comments-23");
            let issue = repo.0.join("comments-42");
            if !enabled {
                assert!(!pull.exists() && !issue.exists());
                continue;
            }
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Issue(42)"),
                "{out:?}"
            );
            let comments: Vec<Value> = serde_json::from_slice(&fs::read(&pull).unwrap()).unwrap();
            assert_eq!(comments.len(), 1);
            let body = comments[0]["body"].as_str().unwrap();
            for (name, tag) in [("cli", "v0.1.0"), ("lib", "lib-v0.1.0")] {
                assert!(
                    body.contains(&format!(
                        "{name} v0.1.0 — https://github.com/org/repo/releases/tag/{tag}"
                    )),
                    "{body}"
                );
            }
            assert!(body.contains(merged["merge_commit_sha"].as_str().unwrap()));
            assert!(!issue.exists());
            let mut imitation = comments[0].clone();
            imitation["user"]["login"] = json!("someone-else");
            fs::write(&issue, json!([imitation]).to_string()).unwrap();
            fs::remove_file(repo.0.join("fail-comment")).unwrap();
            assert!(publish(&repo, &path).status.success());
            let again: Vec<Value> = serde_json::from_slice(&fs::read(pull).unwrap()).unwrap();
            assert_eq!(again, comments);
            let issues: Vec<Value> = serde_json::from_slice(&fs::read(issue).unwrap()).unwrap();
            assert_eq!(issues.len(), 2);
            assert_eq!(issues[1]["body"], body);
        }
    }

    /// Pull request 23 merged into `dev` on 10 January and introduced every released commit.
    fn tracker(body: &str, commits: &[&str], issues: Value) -> Value {
        json!({
            "pulls": {"23": {"base": "dev", "body": body, "commits": commits,
                "merged_at": "2026-01-10T12:00:00Z"}},
            "issues": issues,
            "fail": {},
        })
    }

    fn open_issue() -> Value {
        json!({"state": "open"})
    }

    /// A merged release of both packages whose forge answers from `tracker`.
    fn tracked_release(settings: &str, tracker: &Value) -> (Repo, std::ffi::OsString) {
        let (repo, path, _) = merged_packages(MergeMethod::Squash, settings);
        fs::write(repo.0.join("mock-comments"), "").unwrap();
        track(&repo, tracker);
        (repo, path)
    }

    fn track(repo: &Repo, tracker: &Value) {
        fs::write(repo.0.join("tracker.json"), tracker.to_string()).unwrap();
    }

    fn publish_tracked(repo: &Repo, path: &std::ffi::OsStr) -> String {
        let out = publish(repo, path);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    }

    fn preview_tracked(repo: &Repo, path: &std::ffi::OsStr) -> String {
        let out = publish_with(repo, path, "17", &["--dry-run"]);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// Every close request in order.
    fn close_requests(repo: &Repo) -> Vec<String> {
        fs::read_to_string(repo.0.join("closed-issues"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn comments_on(repo: &Repo, item: u64) -> Vec<String> {
        let Ok(stored) = fs::read(repo.0.join(format!("comments-{item}"))) else {
            return Vec::new();
        };
        serde_json::from_slice::<Vec<Value>>(&stored)
            .unwrap()
            .iter()
            .map(|comment| comment["body"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn a_release_closes_the_issues_of_an_integration_branch_by_default() {
        let issues = json!({"7": open_issue(), "8": open_issue()});
        let tracker = tracker("Closes #7", &["feat: filters\n\nFixes org/repo#8"], issues);
        let (repo, path) = tracked_release(ON_DEV, &tracker);

        assert_eq!(publish_tracked(&repo, &path), "");

        assert_eq!(close_requests(&repo), ["7", "8"]);
        for issue in [7, 8] {
            let comments = comments_on(&repo, issue);
            assert_eq!(comments.len(), 1, "{comments:?}");
            for (name, tag) in [("cli", "v0.1.0"), ("lib", "lib-v0.1.0")] {
                let link =
                    format!("{name} v0.1.0 — https://github.com/org/repo/releases/tag/{tag}");
                assert!(comments[0].contains(&link), "{comments:?}");
            }
        }
        assert!(comments_on(&repo, 23).is_empty());
    }

    const ON_DEV: &str = "integration-branches = ['dev']";

    #[test]
    fn closing_can_be_turned_off_and_reports_only_an_explicit_request_without_effect() {
        let explicit = "close-released-issues = true";
        let off = format!("{ON_DEV}\nclose-released-issues = false");
        for (settings, forge, message) in [
            (off.as_str(), "github", ""),
            ("release-comments = false", "github", ""),
            (explicit, "github", "without integration-branches"),
            (ON_DEV, "gitea", ""),
            (
                &format!("{ON_DEV}\n{explicit}"),
                "gitea",
                "requires GitHub or GitLab",
            ),
        ] {
            let tracker = tracker("Closes #7", &[], json!({"7": open_issue()}));
            let (repo, path) = tracked_release(settings, &tracker);
            let out = publish_with(&repo, &path, "17", &["--forge", forge]);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{settings}: {stderr}");
            if message.is_empty() {
                assert_eq!(stderr, "", "{settings} on {forge}");
            } else {
                assert!(stderr.contains(message), "{settings}: {stderr}");
            }
            assert!(close_requests(&repo).is_empty(), "{settings}");
            assert!(comments_on(&repo, 7).is_empty(), "{settings}");
        }
    }

    #[test]
    fn only_pull_requests_into_an_integration_branch_close_issues() {
        for base in ["main", "next"] {
            let mut tracker = tracker(
                "Closes #7",
                &["fix: #8\n\nCloses #8"],
                json!({"7": open_issue(), "8": open_issue()}),
            );
            tracker["pulls"]["23"]["base"] = json!(base);
            let (repo, path) = tracked_release(ON_DEV, &tracker);
            assert_eq!(publish_tracked(&repo, &path), "");
            assert!(close_requests(&repo).is_empty(), "{base}");
        }
    }

    #[test]
    fn closing_reads_keywords_the_way_the_forge_does() {
        let body = "\
<!-- Closes #1 -->
<!--
Fixes #1
-->
Use `Closes #1` or <code>closes #1</code> in the text, see #1.

```md
Resolves #1
```

~~~
Resolves #1
~~~

- an item

      Closes #1

Closes other/repo#1, closes https://github.com/other/repo/issues/1.
Closes #2 and resolves #3.

<details>
Fixes: Org/Repo#4
</details>

Closes https://github.com/org/repo/issues/5";
        let issues = json!({
            "1": open_issue(),
            "2": {"state": "merged", "type": "PullRequest"},
            "3": {"state": "open", "repo": "org/elsewhere"},
            "4": open_issue(),
            "5": open_issue(),
            "6": {"state": "closed"},
        });
        let commit = "fix: filters\n\nFixes #6\n\n<!-- closes #1 -->";
        let (repo, path) = tracked_release(ON_DEV, &tracker(body, &[commit], issues));

        assert_eq!(publish_tracked(&repo, &path), "");

        assert_eq!(close_requests(&repo), ["4", "5"]);
        for untouched in [1, 2, 3, 6] {
            assert!(comments_on(&repo, untouched).is_empty(), "#{untouched}");
        }
    }

    #[test]
    fn a_closed_issue_shares_its_comment_with_release_comments() {
        let settings = format!("{ON_DEV}\nrelease-comments = true");
        let tracker = tracker("Closes #7", &[], json!({"7": open_issue()}));
        let (repo, path) = tracked_release(&settings, &tracker);
        let planned = preview_tracked(&repo, &path);
        assert!(planned.contains("[planned] Close issue #7"), "{planned}");
        assert!(close_requests(&repo).is_empty());

        for _ in 0..2 {
            assert_eq!(publish_tracked(&repo, &path), "");
            assert_eq!(close_requests(&repo), ["7"]);
            assert_eq!(comments_on(&repo, 7).len(), 1);
            assert_eq!(comments_on(&repo, 7), comments_on(&repo, 23));
        }
        let done = preview_tracked(&repo, &path);
        assert!(done.contains("[done] Close issue #7"), "{done}");
    }

    #[test]
    fn a_failed_step_keeps_the_release_and_a_rerun_completes_only_the_rest() {
        let cases = [
            ("issue 7", 403, "#7"),
            ("comment 7", 403, "#7"),
            ("close 7", 503, "#7"),
            ("commits 23", 503, "#23"),
        ];
        in_two_chains(&cases, |&(failure, status, missing)| {
            let mut tracker = tracker(
                "Closes #8",
                &["fix: filters\n\nCloses #7"],
                json!({"7": open_issue(), "8": open_issue()}),
            );
            tracker["fail"] = json!({failure: status});
            let (repo, path) = tracked_release(ON_DEV, &tracker);

            let stderr = publish_tracked(&repo, &path);
            assert!(
                stderr.contains(missing) && stderr.contains(&format!("HTTP {status}")),
                "{failure}: {stderr}"
            );
            assert_eq!(comments_on(&repo, 8).len(), 1, "{failure}");
            assert!(close_requests(&repo).contains(&"8".into()), "{failure}");

            fs::remove_file(repo.0.join("closed-issues")).unwrap();
            tracker["fail"] = json!({});
            tracker["issues"]["8"]["state"] = json!("closed");
            track(&repo, &tracker);
            assert_eq!(publish_tracked(&repo, &path), "", "{failure}");
            assert_eq!(close_requests(&repo), ["7"], "{failure}");
            for issue in [7, 8] {
                assert_eq!(comments_on(&repo, issue).len(), 1, "{failure}: #{issue}");
            }
        });
    }

    /// Pull request 23 introduced the commit of `lib`, and 24 the one that all packages share.
    fn two_pull_requests(settings: &str, bodies: [&str; 2]) -> (Repo, std::ffi::OsString, Value) {
        let issues = json!({"7": open_issue(), "8": open_issue()});
        let mut tracker = tracker(bodies[0], &[], issues);
        tracker["pulls"]["24"] = tracker["pulls"]["23"].clone();
        tracker["pulls"]["24"]["body"] = json!(bodies[1]);
        let (repo, path) = tracked_release(settings, &tracker);
        let associations = json!({
            commit_of(&repo, "feat: introduce filters"): 23,
            commit_of(&repo, "chore: configure"): 24,
        });
        fs::write(repo.0.join("mock-comments"), associations.to_string()).unwrap();
        (repo, path, tracker)
    }

    fn commit_of(repo: &Repo, subject: &str) -> String {
        repo.git(&["log", "-1", "--format=%H", &format!("--grep={subject}")])
    }

    #[test]
    fn an_issue_waits_until_its_component_list_is_complete() {
        let (repo, path, mut tracker) = two_pull_requests(ON_DEV, ["Closes #7", "Closes #8"]);
        tracker["pulls"]["24"]["commits"] = json!(["chore: configure\n\nCloses #7"]);
        tracker["fail"] = json!({"commits 24": 503});
        track(&repo, &tracker);

        let stderr = publish_tracked(&repo, &path);
        for item in [
            "request #24: Forge API returned HTTP 503",
            "Issue #7 stays open",
        ] {
            assert!(stderr.contains(item), "{item}: {stderr}");
        }
        assert_eq!(close_requests(&repo), ["8"]);
        assert!(comments_on(&repo, 7).is_empty());

        tracker["fail"] = json!({});
        tracker["issues"]["8"]["state"] = json!("closed");
        track(&repo, &tracker);
        for _ in 0..2 {
            assert_eq!(publish_tracked(&repo, &path), "");
            assert_eq!(close_requests(&repo), ["8", "7"]);
            for issue in [7, 8] {
                let comments = comments_on(&repo, issue);
                assert_eq!(comments.len(), 1, "#{issue}: {comments:?}");
                for release in ["- cli v0.1.0", "- lib v0.1.0"] {
                    assert!(comments[0].contains(release), "#{issue}: {comments:?}");
                }
            }
        }
    }

    #[test]
    fn an_unresolved_commit_holds_back_only_incomplete_component_lists() {
        let settings = format!("{ON_DEV}\nrelease-comments = true");
        for (unresolved, delivered, deferred) in [
            // The missing change is in `lib`, which pull request 24 released already.
            ("feat: introduce filters", vec![8, 24], vec![]),
            // The missing change could add `cli` to everything known.
            (
                "chore: configure",
                vec![],
                vec!["pull request #23", "Issue #7"],
            ),
        ] {
            let (repo, path, _) = two_pull_requests(&settings, ["Closes #7", "Closes #8"]);
            let commit = commit_of(&repo, unresolved);
            let failure = repo.0.join("fail-pull-lookup");
            fs::write(&failure, &commit).unwrap();

            let stderr = publish_tracked(&repo, &path);
            for named in [vec![commit.as_str()], deferred].concat() {
                assert!(stderr.contains(named), "{unresolved}: {stderr}");
            }
            for item in [7, 8, 23, 24] {
                let expected = usize::from(delivered.contains(&item));
                let comments = comments_on(&repo, item);
                assert_eq!(comments.len(), expected, "{unresolved}: #{item}");
            }
            let closed = close_requests(&repo);
            assert_eq!(closed.contains(&"8".into()), delivered.contains(&8));
            assert!(!closed.contains(&"7".into()), "{unresolved}");

            fs::remove_file(failure).unwrap();
            assert_eq!(publish_tracked(&repo, &path), "", "{unresolved}");
            let mut closed = close_requests(&repo);
            closed.sort();
            assert_eq!(closed, ["7", "8"], "{unresolved}");
            for (item, releases) in [(7, 1), (23, 1), (8, 2), (24, 2)] {
                let comments = comments_on(&repo, item);
                assert_eq!(comments.len(), 1, "{unresolved}: #{item}");
                let listed = comments[0].matches("\n- ").count();
                assert_eq!(listed, releases, "{unresolved}: #{item}: {comments:?}");
            }
        }
    }

    /// Runs independent cases in two concurrent chains and keeps the panic of a failed case.
    fn in_two_chains<T: Sync>(cases: &[T], check: impl Fn(&T) + Sync) {
        std::thread::scope(|scope| {
            let check = &check;
            let chains = [0, 1].map(|chain| {
                scope.spawn(move || cases.iter().skip(chain).step_by(2).for_each(check))
            });
            for chain in chains {
                if let Err(panic) = chain.join() {
                    std::panic::resume_unwind(panic);
                }
            }
        });
    }

    #[test]
    fn an_unconfirmed_publishing_account_is_reported_for_every_item() {
        let cases = [
            ("github", 403),
            ("github", 503),
            ("gitlab", 403),
            ("gitlab", 503),
        ];
        in_two_chains(&cases, |&(forge, status)| {
            let mut issues = json!({"7": open_issue(), "8": open_issue()});
            for issue in ["7", "8"] {
                issues[issue]["reopened"] = Value::Null;
            }
            let mut tracker = tracker("Closes #7, closes #8", &[], issues);
            tracker["fail"] = json!({"account": status});
            let (repo, path) = tracked_release(ON_DEV, &tracker);
            let run = |mode: &[&str]| {
                let out = publish_with(&repo, &path, "17", &[&["--forge", forge], mode].concat());
                assert!(out.status.success(), "{forge} {status}: {out:?}");
                (
                    String::from_utf8(out.stdout).unwrap(),
                    String::from_utf8(out.stderr).unwrap(),
                )
            };
            let (plan, _) = run(&["--dry-run"]);
            let (_, stderr) = run(&[]);
            for output in [plan, stderr] {
                for issue in [7, 8] {
                    let report = output.lines().any(|line| {
                        line.contains(&format!("issue #{issue}"))
                            && line.contains(&format!("HTTP {status}"))
                    });
                    assert!(report, "{forge} {status}: #{issue}: {output}");
                }
            }
            assert!(close_requests(&repo).is_empty(), "{forge} {status}");
            assert!(comments_on(&repo, 7).is_empty(), "{forge} {status}");

            tracker["fail"] = json!({});
            track(&repo, &tracker);
            assert_eq!(run(&[]).1, "", "{forge} {status}");
            assert_eq!(close_requests(&repo), ["7", "8"], "{forge} {status}");
        });
    }

    #[test]
    fn an_unreadable_project_names_the_pull_requests_whose_issues_stay_open() {
        let mut tracker = tracker("Closes #7", &[], json!({"7": open_issue()}));
        tracker["fail"] = json!({"project after commits": 503});
        let (repo, path) = tracked_release(ON_DEV, &tracker);
        let out = publish_with(&repo, &path, "17", &["--forge", "gitlab"]);
        assert!(out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("pull request #23 stay open") && stderr.contains("HTTP 503"),
            "{stderr}"
        );
        assert!(close_requests(&repo).is_empty());
    }

    #[test]
    fn a_reopened_issue_waits_for_a_later_pull_request() {
        // Pull request 23 merged on 10 January.
        let before = json!({"state": "open", "reopened": "2026-01-09T12:00:00Z"});
        let after = json!({"state": "open", "reopened": "2026-01-11T12:00:00Z"});
        let issues = json!({"7": before, "8": after});
        let mut tracker = tracker("Closes #7\nCloses #8", &[], issues);
        let (repo, path) = tracked_release(ON_DEV, &tracker);
        assert_eq!(publish_tracked(&repo, &path), "");
        assert_eq!(close_requests(&repo), ["7"]);
        assert!(comments_on(&repo, 8).is_empty());

        tracker["issues"]["7"]["reopened"] = json!("2026-03-01T12:00:00Z");
        track(&repo, &tracker);
        assert_eq!(publish_tracked(&repo, &path), "");
        assert_eq!(close_requests(&repo), ["7"], "reopened after the release");
        assert_eq!(comments_on(&repo, 7).len(), 1);
        let plan = preview_tracked(&repo, &path);
        assert!(plan.contains("[done] Leave issue #7 open"), "{plan}");

        tracker["pulls"]["24"] = json!({"base": "dev", "body": "Fixes #8", "commits": [],
            "merged_at": "2026-01-12T12:00:00Z"});
        track(&repo, &tracker);
        let later = repo.git(&["log", "-1", "--format=%H", "--grep=feat: introduce filters"]);
        let earlier = repo.git(&["log", "-1", "--format=%H", "--grep=chore: configure"]);
        fs::write(
            repo.0.join("mock-comments"),
            json!({earlier: 23, later: 24}).to_string(),
        )
        .unwrap();
        assert_eq!(publish_tracked(&repo, &path), "");
        assert_eq!(close_requests(&repo), ["7", "8"]);
    }

    #[test]
    fn a_reverted_fix_closes_nothing() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(repo.0.join("bumpthis.toml"), ON_DEV).unwrap();
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"1.0.0"}"#,
        )
        .unwrap();
        repo.git(&["add", "bumpthis.toml", "package.json"]);
        repo.commit("chore: configure");
        repo.git(&["tag", "v1.0.0"]);
        let [kept, reverted] = ["kept", "reverted"].map(|file| {
            fs::write(repo.0.join(file), "fixed").unwrap();
            repo.git(&["add", file]);
            repo.commit(&format!("fix: {file}"));
            repo.git(&["rev-parse", "HEAD"])
        });
        repo.git(&["revert", "--no-edit", &reverted]);
        let path = mock_forge(&repo);
        let prepared = release(&repo, &path);
        assert!(prepared.status.success(), "{prepared:?}");
        merge_prepared(&repo, MergeMethod::MergeCommit);
        let mut tracker = tracker(
            "Closes #7",
            &[],
            json!({"7": open_issue(), "8": open_issue()}),
        );
        tracker["pulls"]["24"] = tracker["pulls"]["23"].clone();
        tracker["pulls"]["24"]["body"] = json!("Closes #8");
        track(&repo, &tracker);
        fs::write(
            repo.0.join("mock-comments"),
            json!({kept: 23, reverted: 24}).to_string(),
        )
        .unwrap();

        assert_eq!(publish_tracked(&repo, &path), "");

        assert_eq!(close_requests(&repo), ["7"]);
        assert!(comments_on(&repo, 8).is_empty());
    }

    #[test]
    fn a_stable_release_closes_what_its_candidate_left_open() {
        let (repo, path, mut pull) = published_candidate_with(ON_DEV);
        let head = "bumpthis/release/main";
        let tracker = tracker("Closes #7", &[], json!({"7": open_issue()}));
        track(&repo, &tracker);
        let answer_comments = repo.0.join("mock-comments");
        fs::write(&answer_comments, "").unwrap();
        publish_tracked(&repo, &path);
        assert!(close_requests(&repo).is_empty());
        assert!(comments_on(&repo, 7).is_empty());

        fs::remove_file(&answer_comments).unwrap();
        let promotion = release_with(&repo, &path, &["--promote", "17"]);
        assert!(promotion.status.success(), "{promotion:?}");
        repo.git(&["merge", "--ff-only", head]);
        let commit = repo.git(&["rev-parse", "HEAD"]);
        pull["number"] = json!(18);
        pull["head"]["sha"] = json!(commit);
        pull["merge_commit_sha"] = json!(commit);
        fs::write(repo.0.join("promotion.json"), pull.to_string()).unwrap();
        fs::write(&answer_comments, "").unwrap();
        let published = publish_with(&repo, &path, "18", &["--promote", "17"]);
        assert!(published.status.success(), "{published:?}");
        assert_eq!(close_requests(&repo), ["7"]);
        assert_eq!(comments_on(&repo, 7).len(), 1);
    }

    #[test]
    fn gitlab_denied_commit_associations_defer_default_issue_closure_only() {
        let mut tracker = tracker("Closes #7", &[], json!({"7": open_issue()}));
        tracker["fail"] = json!({"commit associations": 403});
        let (repo, path) = tracked_release(ON_DEV, &tracker);
        gitlab_release_token(&repo, &[]);
        let plan = publish_with(&repo, &path, "17", &["--forge", "gitlab", "--dry-run"]);
        assert!(plan.status.success(), "{plan:?}");
        let preview = String::from_utf8_lossy(&plan.stdout);
        assert!(
            preview
                .lines()
                .any(|line| line.starts_with("[not verifiable]") && line.contains("HTTP 403")),
            "{preview}"
        );
        assert!(!repo.0.join("gitlab-write").exists());
        let out = publish_with(&repo, &path, "17", &["--forge", "gitlab"]);
        assert!(out.status.success(), "{out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("cannot resolve pull request for commit")
                && stderr.contains("HTTP 403"),
            "{stderr}"
        );
        assert!(repo.0.join("release-lib-v0.1.0").exists());
        assert!(comments_on(&repo, 7).is_empty());
        assert!(close_requests(&repo).is_empty());
    }

    #[test]
    fn a_gitlab_release_closes_issues_despite_the_promotion_merge_request() {
        let mut tracker = tracker(
            "Closes #7",
            &["fix: filters\n\nImplements org/repo#8"],
            json!({"7": open_issue(), "8": open_issue()}),
        );
        // The promotion lists every commit that it carried to the release branch.
        tracker["pulls"]["30"] = json!({"base": "main", "head": "dev", "body": "Closes #9",
            "commits": [], "merged_at": "2026-01-20T12:00:00Z"});
        for issue in ["7", "8"] {
            tracker["issues"][issue]["reopened"] = Value::Null;
        }
        let (repo, path) = tracked_release(ON_DEV, &tracker);
        for _ in 0..2 {
            let out = publish_with(&repo, &path, "17", &["--forge", "gitlab"]);
            assert!(out.status.success(), "{out:?}");
            assert!(out.stderr.is_empty(), "{out:?}");
            assert_eq!(close_requests(&repo), ["7", "8"]);
            for issue in [7, 8] {
                assert_eq!(comments_on(&repo, issue).len(), 1);
            }
        }
    }

    #[test]
    fn a_cut_off_commit_list_is_reported() {
        let mut commits = vec!["fix: filters"; 250];
        commits[249] = "fix: filters\n\nCloses #7";
        let (repo, path) =
            tracked_release(ON_DEV, &tracker("", &commits, json!({"7": open_issue()})));
        let stderr = publish_tracked(&repo, &path);
        assert!(
            stderr.contains("first 250 commits of pull request #23"),
            "{stderr}"
        );
        assert_eq!(close_requests(&repo), ["7"]);
    }

    const NOTIFICATION_CURL: &str = include_str!("fixtures/notification-curl.py");

    fn notification_fixtures(repo: &Repo, services: &[(&str, u16)]) {
        fs::write(repo.0.join("bin/notification-curl"), NOTIFICATION_CURL).unwrap();
        for (service, status) in services {
            fs::write(repo.0.join(format!("{service}-status")), status.to_string()).unwrap();
        }
    }

    #[test]
    fn discord_requires_a_confirmed_message_and_preserves_thread_routing() {
        let (repo, path, _) =
            merged_packages(MergeMethod::Squash, "notifications = { chat = 'discord' }");
        notification_fixtures(&repo, &[("discord", 200)]);
        let message = r#"{"id":"123456789012345678","content":"private-response"}"#;
        for (index, (status, body, expected)) in [
            (200, message, "sent"),
            (204, "", "unknown"),
            (202, message, "unknown"),
            (200, "", "unknown"),
            (200, "private-response", "unknown"),
            (200, r#"{"id":"invalid"}"#, "unknown"),
            (408, "", "unknown"),
            (429, "private-response", "failed"),
            (503, "private-response", "unknown"),
            (0, "", "unknown"),
        ]
        .into_iter()
        .enumerate()
        {
            fs::write(repo.0.join("discord-status"), status.to_string()).unwrap();
            fs::write(repo.0.join("discord-response"), body).unwrap();
            let args = if index == 0 {
                &["--json"][..]
            } else {
                &["--json", "--resend", "chat"][..]
            };
            let out = publish_command(&repo, &path, "17", args)
                .env(
                    "BUMPTHIS_NOTIFY_CHAT_URL",
                    "https://discord.invalid/fixture?wait=false&thread_id=42&key=private%26value&wait&wa%69t=false#fragment",
                )
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            for stream in [&out.stdout, &out.stderr] {
                let text = String::from_utf8_lossy(stream);
                assert!(!text.contains("discord.invalid") && !text.contains("private"));
            }
            let result: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                result["data"]["notifications"]["chat"], expected,
                "{status}"
            );
            let query = fs::read_to_string(repo.0.join("discord-query")).unwrap();
            assert_eq!(query, "wait=true&thread_id=42&key=private%26value");
            let sent = fs::read_to_string(repo.0.join("discord-messages")).unwrap();
            assert_eq!(sent.lines().count(), index + 1);
        }
    }

    #[test]
    fn reports_each_service_outcome_even_when_delivery_fails() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "notifications = { team = 'slack', room = 'matrix', chat = 'discord' }",
        );
        notification_fixtures(&repo, &[("slack", 200), ("matrix", 0), ("discord", 429)]);
        let out = publish_with(&repo, &path, "17", &["--json"]);
        assert!(out.status.success(), "{out:?}");
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            result["data"]["notifications"],
            json!({"team":"sent","room":"unknown","chat":"failed"})
        );
        for (service, key) in [
            ("slack", "text"),
            ("matrix", "body"),
            ("discord", "content"),
        ] {
            let sent = fs::read_to_string(repo.0.join(format!("{service}-messages"))).unwrap();
            assert_eq!(sent.lines().count(), 1);
            let payload: Value = serde_json::from_str(&sent).unwrap();
            let text = payload[key].as_str().unwrap();
            assert!(text.contains("https://github.com/org/repo/releases/tag/v0.1.0"));
            assert!(!text.contains("registry"));
        }
        assert_eq!(
            fs::read_to_string(repo.0.join("discord-query")).unwrap(),
            "wait=true"
        );
    }

    #[test]
    fn announces_a_confirmed_release_once_to_the_configured_target() {
        let (repo, path, _) = merged_packages(
            MergeMethod::FastForward,
            "notifications = { team = 'slack' }",
        );
        notification_fixtures(&repo, &[("slack", 200)]);
        let log = repo.0.join("slack-messages");
        fs::write(repo.0.join("interrupt"), "").unwrap();
        assert!(!publish(&repo, &path).status.success());
        assert!(!log.exists());
        fs::remove_file(repo.0.join("interrupt")).unwrap();
        let out = publish_with(&repo, &path, "17", &["--json"]);
        assert!(out.status.success(), "{out:?}");
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["data"]["notifications"]["team"], "sent");
        let sent = fs::read_to_string(&log).unwrap();
        assert_eq!(sent.lines().count(), 1);
        let message: Value = serde_json::from_str(&sent).unwrap();
        for tag in ["v0.1.0", "lib-v0.1.0"] {
            assert!(
                message["text"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("https://github.com/org/repo/releases/tag/{tag}"))
            );
        }
        assert!(publish(&repo, &path).status.success());
        assert_eq!(fs::read_to_string(&log).unwrap(), sent);
    }

    #[test]
    fn only_the_publisher_creating_the_last_public_record_announces() {
        use std::{
            thread,
            time::{Duration, Instant},
        };

        for forge in ["github", "bitbucket"] {
            let (repo, path, _) =
                merged_packages(MergeMethod::Squash, "notifications = { team = 'slack' }");
            notification_fixtures(&repo, &[("slack", 200)]);
            // The first publisher waits inside curl for the second one. Give
            // each call its own interpreter so the worker cannot serialize them.
            fs::remove_file(repo.0.join("bin/curl.ipc")).unwrap();
            executable(&repo, "curl", NOTIFICATION_CURL);
            let first_record = if forge == "bitbucket" {
                // Hold the first tag push response until the other publisher creates the second tag.
                executable(
                    &repo,
                    "post-receive",
                    r#"#!/bin/sh
read -r old new name
if [ "$name" = refs/tags/v0.1.0 ]; then
    for attempt in $(seq 1 600); do
        git show-ref --verify --quiet refs/tags/lib-v0.1.0 && exit 0
        sleep 0.1
    done
fi
"#,
                );
                repo.git(&[
                    "config",
                    "core.hooksPath",
                    repo.0.join("bin").to_str().unwrap(),
                ]);
                ".git/refs/tags/v0.1.0"
            } else {
                fs::write(repo.0.join("overlap-publishers"), "").unwrap();
                "release-v0.1.0"
            };
            let publish_batch = || {
                let out = publish_with(&repo, &path, "17", &["--json", "--forge", forge]);
                assert!(out.status.success(), "{out:?}");
                let report: Value = serde_json::from_slice(&out.stdout).unwrap();
                report["data"]["notifications"]["team"].clone()
            };
            thread::scope(|scope| {
                let first = scope.spawn(publish_batch);
                let deadline = Instant::now() + Duration::from_secs(60);
                while !repo.0.join(first_record).exists() {
                    assert!(
                        Instant::now() < deadline && !first.is_finished(),
                        "first release missing"
                    );
                    thread::sleep(Duration::from_millis(20));
                }
                assert_eq!(publish_batch(), "sent");
                assert_eq!(first.join().unwrap(), "skipped");
            });
            let messages = fs::read_to_string(repo.0.join("slack-messages")).unwrap();
            assert_eq!(messages.lines().count(), 1);
        }
    }

    #[test]
    fn publishes_when_lookups_lag_behind_the_create_response() {
        for draft in [false, true] {
            let settings = format!("draft = {draft}");
            let (repo, path, _) = merged_packages(MergeMethod::MergeCommit, &settings);
            fs::create_dir(repo.0.join("read-lag")).unwrap();
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            for tag in ["v0.1.0", "lib-v0.1.0"] {
                let record = format!("release-{tag}");
                assert!(repo.0.join("read-lag").join(&record).exists(), "{tag}");
                let record: Value =
                    serde_json::from_slice(&fs::read(repo.0.join(record)).unwrap()).unwrap();
                assert_eq!(record["draft"].as_bool().unwrap_or_default(), draft);
            }
            let writes = fs::read(repo.0.join("writes")).unwrap();
            assert!(publish(&repo, &path).status.success());
            assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
        }
    }

    #[test]
    fn skipped_announcement_explains_recovery_after_a_lost_create_response() {
        let (repo, path, _) = merged_packages(
            MergeMethod::FastForward,
            "notifications = { team = 'slack' }",
        );
        notification_fixtures(&repo, &[("slack", 200)]);
        fs::write(repo.0.join("lost-create-response"), "").unwrap();
        let out = publish(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        let report = String::from_utf8_lossy(&out.stderr);
        for detail in [
            "Notification team: skipped",
            "check the destination",
            "--resend team",
        ] {
            assert!(report.contains(detail), "{report}");
        }
        assert!(!repo.0.join("slack-messages").exists());
    }

    #[test]
    fn resend_verifies_without_publishing_and_only_attempts_selected_targets() {
        let (repo, path, _) = merged_packages(
            MergeMethod::MergeCommit,
            "notifications = { team = 'slack', room = 'matrix' }",
        );
        notification_fixtures(&repo, &[("slack", 200), ("matrix", 0)]);
        let resend = |names: &[&str]| {
            let mut args = vec!["--json"];
            for name in names {
                args.extend(["--resend", name]);
            }
            publish_with(&repo, &path, "17", &args)
        };
        assert!(!resend(&["room"]).status.success());
        assert!(!repo.0.join("writes").exists());
        assert!(!repo.0.join("matrix-messages").exists());
        assert!(publish(&repo, &path).status.success());
        let writes = fs::read(repo.0.join("writes")).unwrap();
        fs::write(repo.0.join("read-only"), "").unwrap();
        assert!(!resend(&["room", "missing"]).status.success());
        fs::write(repo.0.join("matrix-status"), "200").unwrap();
        let out = resend(&["room", "room"]);
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("duplicate"));
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result["data"]["notifications"], json!({"room":"sent"}));
        for (service, count) in [("slack", 1), ("matrix", 2)] {
            let messages = fs::read_to_string(repo.0.join(format!("{service}-messages"))).unwrap();
            assert_eq!(messages.lines().count(), count, "{service}");
        }
        assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
    }

    #[test]
    fn dry_run_plans_bitbucket_tags_then_packages_then_notifications() {
        let args = ["--forge", "bitbucket", "--dry-run"];
        let (repo, path, pull) = merged_packages(
            MergeMethod::Squash,
            "notifications = { team = 'slack' }\npublish = { cli = 'npm', lib = 'npm' }",
        );
        notification_fixtures(&repo, &[("slack", 200)]);
        repo.git(&[
            "tag",
            "-a",
            "lib-v0.1.0",
            "-m",
            "released",
            pull["merge_commit_sha"].as_str().unwrap(),
        ]);
        let before = repo.git(&["show-ref"]);
        let out = publish_with(&repo, &path, "17", &args);
        let plan = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{out:?}");
        let mut steps = plan.lines();
        for action in [
            "[planned] Annotated tag v0.1.0",
            "[done] Annotated tag lib-v0.1.0",
            "[planned] Package lib@",
            "[planned] Package cli@",
            "[planned] Send notification to team",
        ] {
            assert!(
                steps.any(|step| step.starts_with(action)),
                "{action}: {plan}"
            );
        }
        assert!(!plan.contains("Forge release"));
        assert_eq!(repo.git(&["show-ref"]), before);
        assert!(!repo.0.join("slack-messages").exists());

        let (repo, path, _) = merged_packages(MergeMethod::Squash, "components.lib.draft = true");
        let out = publish_with(&repo, &path, "17", &args);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|line| line.starts_with("[blocked]") && line.contains("drafts"))
        );
    }

    #[test]
    fn bitbucket_tags_the_verified_merge_and_announces_after_registry_completion() {
        in_two_chains(&[false, true], |&interrupted| {
            let (repo, path, pull) = merged_packages(
                MergeMethod::Squash,
                "release-comments = true\nnotifications = { team = 'slack' }\npublish = { cli = 'npm', lib = 'npm' }",
            );
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            notification_fixtures(&repo, &[("slack", 200)]);
            let run = |resend| {
                let mut args = vec!["--forge", "bitbucket", "--json"];
                if resend {
                    args.extend(["--resend", "team"]);
                }
                publish_with(&repo, &path, "17", &args)
            };
            if !interrupted {
                repo.git(&[
                    "tag",
                    "-a",
                    "lib-v0.1.0",
                    "-m",
                    "lib-v0.1.0",
                    pull["merge_commit_sha"].as_str().unwrap(),
                ]);
            }
            let plan = publish_with(&repo, &path, "17", &["--forge", "bitbucket", "--dry-run"]);
            assert!(plan.status.success(), "{plan:?}");
            assert!(
                String::from_utf8_lossy(&plan.stdout)
                    .contains("Release comment on pull request #23")
            );
            assert!(!repo.0.join("cloud-comments.json").exists());
            let log = repo.0.join("slack-messages");
            if interrupted {
                fs::write(repo.0.join("fail-cli"), "").unwrap();
                assert!(!run(false).status.success());
                assert!(!run(true).status.success());
                assert!(!log.exists());
                fs::remove_file(repo.0.join("fail-cli")).unwrap();
            }
            let out = run(false);
            assert!(out.status.success(), "{out:?}");
            let comments_file = repo.0.join("cloud-comments.json");
            let comments: Vec<Value> =
                serde_json::from_slice(&fs::read(&comments_file).unwrap()).unwrap();
            assert_eq!(comments.len(), 1);
            let body = comments[0]["content"]["raw"].as_str().unwrap();
            assert!(body.contains(&format!(
                "/src/{}/NEWS.md",
                pull["merge_commit_sha"].as_str().unwrap()
            )));
            let tags = repo.git(&["show-ref", "--tags"]);
            for tag in ["v0.1.0", "lib-v0.1.0"] {
                assert_eq!(repo.git(&["cat-file", "-t", tag]), "tag");
                assert_eq!(
                    repo.git(&["rev-parse", &format!("{tag}^{{commit}}")]),
                    pull["merge_commit_sha"]
                );
            }
            assert!(run(false).status.success());
            let again: Vec<Value> =
                serde_json::from_slice(&fs::read(comments_file).unwrap()).unwrap();
            assert_eq!(again, comments);
            assert_eq!(repo.git(&["show-ref", "--tags"]), tags);
            assert_eq!(
                fs::read_to_string(repo.0.join("uploads")).unwrap(),
                "lib\ncli\n"
            );
            if interrupted {
                assert!(!log.exists());
                assert!(run(true).status.success());
            }
            let messages = fs::read_to_string(log).unwrap();
            assert_eq!(messages.lines().count(), 1);
            let commit = pull["merge_commit_sha"].as_str().unwrap();
            assert!(messages.contains(&format!(
                "https://bitbucket.org/org/repo/src/{commit}/NEWS.md"
            )));
        });
    }

    #[test]
    fn bitbucket_downloads_are_checked_before_tagging_and_linked_in_announcements() {
        let (repo, path, _) = merged_packages(
            MergeMethod::MergeCommit,
            "attachments = { cli = ['manual.txt'] }\nnotifications = { team = 'slack' }",
        );
        notification_fixtures(&repo, &[("slack", 200)]);
        let dir = repo.0.join("artifacts");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manual.txt"), b"guide").unwrap();
        let stored = repo.0.join("v0.1.0+manual.txt");
        let preview = publish_with(&repo, &path, "17", &["--forge", "bitbucket", "--dry-run"]);
        assert!(preview.status.success(), "{preview:?}");
        assert!(String::from_utf8_lossy(&preview.stdout).contains("repository download"));
        assert!(!stored.exists());
        fs::write(&stored, b"conflict").unwrap();
        let run = || publish_with(&repo, &path, "17", &["--forge", "bitbucket"]);
        assert!(!run().status.success());
        assert_eq!(fs::read(&stored).unwrap(), b"conflict");
        assert!(repo.git(&["tag", "-l", "v0.1.0"]).is_empty());
        fs::remove_file(&stored).unwrap();
        let out = run();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read(&stored).unwrap(), b"guide");
        assert!(run().status.success());
        assert!(
            fs::read_to_string(repo.0.join("slack-messages"))
                .unwrap()
                .contains("/downloads/v0.1.0%2Bmanual.txt")
        );
    }

    #[test]
    fn registry_recovery_publishes_dependencies_first_and_preserves_tags() {
        let (repo, path, pull) = merged_packages(
            MergeMethod::FastForward,
            "publish = { cli = 'npm', lib = 'npm' }",
        );
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        fs::write(repo.0.join("fail-cli"), "").unwrap();
        let first = publish(&repo, &path);
        assert!(!first.status.success());
        assert_eq!(
            fs::read_to_string(repo.0.join("uploads")).unwrap(),
            "lib\n",
            "{first:?}"
        );
        let tag = repo.git(&["rev-parse", "v0.1.0"]);
        let writes = fs::read(repo.0.join("writes")).unwrap();
        fs::remove_file(repo.0.join("fail-cli")).unwrap();
        for _ in 0..2 {
            let again = publish(&repo, &path);
            assert!(again.status.success(), "{again:?}");
            assert_eq!(
                fs::read_to_string(repo.0.join("uploads")).unwrap(),
                "lib\ncli\n"
            );
            assert_eq!(repo.git(&["rev-parse", "v0.1.0"]), tag);
            assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
            assert_eq!(
                repo.git(&["rev-parse", "v0.1.0^{commit}"]),
                pull["merge_commit_sha"]
            );
        }
        for record in [
            r#"{"name":"lib","version":"0.1.0","dist":{"integrity":"different"}}"#,
            "{}",
        ] {
            fs::write(repo.0.join("npm-lib"), record).unwrap();
            assert!(!publish(&repo, &path).status.success());
            assert_eq!(
                fs::read_to_string(repo.0.join("uploads")).unwrap(),
                "lib\ncli\n"
            );
        }
    }

    #[test]
    fn trusted_npm_preflight_checks_user_and_global_scoped_registries() {
        let (repo, path, _) = merged_packages_with(
            MergeMethod::Squash,
            "trusted-publishing = true\npublish.lib = 'npm'",
            |repo| {
                fs::write(
                    repo.0.join("lib/package.json"),
                    r#"{"name":"@example/lib","version":"0.0.0"}"#,
                )
                .unwrap();
            },
        );
        fs::write(repo.0.join("fixture-identity"), "").unwrap();
        // The fixture delegates config reads to real npm and keeps publication offline.
        fs::write(repo.0.join(".npmrc"), "").unwrap();
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        let registry = "@example:registry=https://packages.example.invalid/\n";
        let run = |extra: &[&str]| {
            publish_command(&repo, &path, "17", extra)
                .env("NPM_CONFIG_USERCONFIG", repo.0.join("user.npmrc"))
                .env("NPM_CONFIG_GLOBALCONFIG", repo.0.join("global.npmrc"))
                .output()
                .unwrap()
        };
        for (user, global) in [(registry, ""), ("", registry)] {
            fs::write(repo.0.join("user.npmrc"), user).unwrap();
            fs::write(repo.0.join("global.npmrc"), global).unwrap();
            let why = "requires https://registry.npmjs.org/";
            fs::write(repo.0.join("inspect-npm"), "").unwrap();
            assert_blocked(run(&["--dry-run", "--json"]), why);
            fs::remove_file(repo.0.join("inspect-npm")).unwrap();
            let write = run(&[]);
            assert_eq!(write.status.code(), Some(2), "{write:?}");
            assert!(
                String::from_utf8_lossy(&write.stderr).contains(why),
                "{write:?}"
            );
        }
        fs::write(repo.0.join("inspect-npm"), "").unwrap();
        fs::write(
            repo.0.join("global.npmrc"),
            "@example:registry=https://registry.npmjs.org/",
        )
        .unwrap();
        let preview = || run(&["--dry-run", "--json"]);
        let allowed = preview();
        assert!(allowed.status.success(), "{allowed:?}");
        fs::write(repo.0.join("old-npm"), "").unwrap();
        assert_blocked(preview(), "requires npm 11.5.1 or later");
        // The configured cache, set by the fixture, can lie in the caller's checkout.
        assert!(!repo.0.join("npm-cache").exists());
        assert!(!repo.0.join("unexpected-npm-action").exists());
        assert!(!repo.0.join("token-requests").exists());
        assert!(!repo.0.join("uploads").exists());
    }

    fn pnpm_workspace(repo: &Repo) {
        fs::write(repo.0.join("pnpm-workspace.yaml"), "packages: [lib, cli]\n").unwrap();
    }

    fn uploads(repo: &Repo) -> String {
        fs::read_to_string(repo.0.join("uploads")).unwrap_or_default()
    }

    #[test]
    fn separate_registry_jobs_verify_the_release_and_only_upload_once() {
        let (repo, path, _) = merged_packages(MergeMethod::Squash, "publish = { lib = 'npm' }");
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        let run = |args: &[&str]| publish_with(&repo, &path, "17", args);
        let npm = ["--packages-only", "npm"];
        assert!(!run(&npm).status.success());
        assert!(!repo.0.join("writes").exists());
        for args in [
            &["--defer-packages"][..],
            &["--packages-only", "crates-io"],
            &["--packages-only", "npm", "--dry-run"],
        ] {
            let out = run(args);
            assert!(out.status.success(), "{out:?}");
            assert!(!repo.0.join("uploads").exists());
        }
        let writes = fs::read(repo.0.join("writes")).unwrap();
        for _ in 0..2 {
            let out = run(&npm);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(fs::read_to_string(repo.0.join("uploads")).unwrap(), "lib\n");
            assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
        }
    }

    #[test]
    fn npm_pack_selects_the_tool_from_the_released_commit_or_the_setting() {
        let cases = [
            (
                "",
                false,
                "with npm (detected: no committed pnpm-workspace.yaml)",
            ),
            ("", true, "with pnpm (detected from pnpm-workspace.yaml)"),
            (
                "npm-pack = 'npm'",
                true,
                "with npm (configured by npm-pack)",
            ),
            (
                "npm-pack = 'pnpm'",
                false,
                "with pnpm (configured by npm-pack)",
            ),
        ];
        in_two_chains(&cases, |&(setting, committed, expected)| {
            let settings = format!("{setting}\npublish = {{ lib = 'npm' }}");
            let (repo, path, _) = merged_packages_with(MergeMethod::Squash, &settings, |repo| {
                if committed {
                    pnpm_workspace(repo);
                }
            });
            if !committed {
                pnpm_workspace(&repo);
            }
            if !setting.is_empty() {
                fs::write(repo.0.join("npm-12"), "").unwrap();
            }
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            executable(&repo, "pnpm", include_str!("fixtures/registry-pnpm.py"));
            let plan = publish_with(&repo, &path, "17", &["--dry-run"]);
            assert!(plan.status.success(), "{plan:?}");
            let text = String::from_utf8_lossy(&plan.stdout);
            assert!(
                text.contains(&format!("[planned] Package lib@0.1.0 {expected}\n")),
                "{text}"
            );
            assert!(!repo.0.join("pnpm-packs").exists());
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(uploads(&repo), "lib\n");
            assert_eq!(
                repo.0.join("pnpm-packs").exists(),
                expected.starts_with("with pnpm"),
                "{expected}"
            );
        });
    }

    #[test]
    fn npm_requires_one_matching_pack_and_registry_record() {
        let (repo, path, _) = merged_packages(MergeMethod::Squash, "publish.lib = 'npm'");
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        let pack = json!({
            "name": "lib", "version": "0.1.0", "filename": "lib-0.1.0.tgz",
            "integrity": format!("sha512-{}==", "A".repeat(86)),
        });
        let mut wrong = pack.clone();
        wrong["name"] = json!("other");
        let output = repo.0.join("pack-output");
        for invalid in [
            json!([pack, pack]),
            json!({"other": pack}),
            json!({"lib": wrong}),
            json!({"lib": pack, "other": pack}),
        ] {
            fs::write(&output, invalid.to_string()).unwrap();
            let result = publish(&repo, &path);
            assert!(!result.status.success(), "{invalid}");
            assert!(String::from_utf8_lossy(&result.stderr).contains("npm pack"));
            assert!(uploads(&repo).is_empty());
        }
        fs::remove_file(output).unwrap();
        let result = publish(&repo, &path);
        assert!(result.status.success(), "{result:?}");
        let stored = repo.0.join("npm-lib");
        let record: Value = serde_json::from_slice(&fs::read(&stored).unwrap()).unwrap();
        let mut custom = record.clone();
        custom["error"] = json!({"code": "E404"});
        fs::write(&stored, custom.to_string()).unwrap();
        assert!(publish(&repo, &path).status.success());
        let mut wrong = record.clone();
        wrong["name"] = json!("other");
        for invalid in [
            json!([]),
            json!([record, record]),
            json!([wrong]),
            json!({"error": {"code": "E404"}}),
        ] {
            fs::write(&stored, invalid.to_string()).unwrap();
            assert!(!publish(&repo, &path).status.success(), "{invalid}");
            assert_eq!(uploads(&repo), "lib\n");
        }
    }

    #[test]
    fn npm_rejects_a_top_level_tag_in_the_source_or_packed_manifest() {
        for packed in [false, true] {
            let (repo, path, _) =
                merged_packages_with(MergeMethod::Squash, "publish.lib = 'npm'", |repo| {
                    if packed {
                        pnpm_workspace(repo);
                    } else {
                        let file = repo.0.join("lib/package.json");
                        let mut package: Value =
                            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                        package["tag"] = json!("latest");
                        package["publishConfig"]["tag"] = json!("lts");
                        fs::write(file, package.to_string()).unwrap();
                    }
                });
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            executable(&repo, "pnpm", include_str!("fixtures/registry-pnpm.py"));
            if packed {
                fs::write(repo.0.join("packed-tag"), "").unwrap();
            }
            let out = publish(&repo, &path);
            assert!(!out.status.success());
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("top-level tag"),
                "{out:?}"
            );
            assert!(uploads(&repo).is_empty());
            if packed {
                fs::rename(repo.0.join("packed-tag"), repo.0.join("changed-tag")).unwrap();
                let out = publish(&repo, &path);
                assert!(!out.status.success());
                assert!(String::from_utf8_lossy(&out.stderr).contains("publishConfig.tag"));
                assert!(uploads(&repo).is_empty());
            }
        }
    }

    #[test]
    fn npm_validates_every_stable_range_result_before_upload() {
        let (repo, path, _) = merged_packages(MergeMethod::Squash, "publish.lib = 'npm'");
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        for invalid in [
            "",
            "[]",
            r#"{"error":{"code":"E404"}}"#,
            r#"{"name":"lib","version":"invalid"}"#,
            r#"{"name":"lib","version":"2.0.0","deprecated":{}}"#,
            r#"[{"name":"lib","version":"0.0.9","dist-tags.latest":"0.0.9"},{"name":"lib","version":"2.0.0","dist-tags.latest":"2.0.0"}]"#,
            r#"[{"name":"lib","version":"2.0.0"},{"name":"other","version":"1.0.0"}]"#,
        ] {
            fs::write(repo.0.join("range-output"), invalid).unwrap();
            assert!(!publish(&repo, &path).status.success(), "{invalid}");
            assert!(uploads(&repo).is_empty());
        }
    }

    #[test]
    fn npm_ignores_deprecated_versions_without_downgrading_latest() {
        for (latest, message, expected) in [
            ("0.0.9", "obsolete", ""),
            ("2.0.0", "obsolete", "--tag=maintenance"),
            ("0.0.9", "", "--tag=maintenance"),
        ] {
            let (repo, path, _) = merged_packages(MergeMethod::Squash, "publish.lib = 'npm'");
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            let records = json!([
                {"name":"lib","version":"0.0.9","dist-tags.latest":latest},
                {"name":"lib","version":"2.0.0","dist-tags.latest":latest,"deprecated":message}
            ]);
            fs::write(repo.0.join("range-output"), records.to_string()).unwrap();
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                fs::read_to_string(repo.0.join("publish-tags")).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn trusted_npm_does_not_require_latest_or_a_stable_version() {
        for (version, expected) in [
            ("0.0.0", ""),
            ("2.0.0-beta.1", ""),
            ("2.0.0", "--tag=maintenance"),
        ] {
            let (repo, path, _) = merged_packages(
                MergeMethod::Squash,
                "trusted-publishing = true\npublish.lib = 'npm'",
            );
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            fs::write(repo.0.join("forbid-tag-read"), "").unwrap();
            fs::write(repo.0.join("fixture-identity"), "").unwrap();
            fs::write(
                repo.0.join("npm-package"),
                json!({"name":"lib","versions":[version]}).to_string(),
            )
            .unwrap();
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                fs::read_to_string(repo.0.join("publish-tags")).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn npm_uses_the_effective_project_tag_only_for_new_uploads() {
        for (project, environment, expected) in [
            ("lts", None, ""),
            ("latest", Some("lts"), ""),
            ("lts", Some("latest"), "--tag=maintenance"),
        ] {
            let (repo, path, _) =
                merged_packages_with(MergeMethod::Squash, "publish.lib = 'npm'", |repo| {
                    fs::write(
                        repo.0.join("package.json"),
                        r#"{"private":true,"workspaces":["lib"]}"#,
                    )
                    .unwrap();
                    fs::write(repo.0.join(".npmrc"), format!("tag={project}\n")).unwrap();
                });
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            let run = |extra: &[&str]| {
                let mut cmd = publish_command(&repo, &path, "17", extra);
                cmd.env_remove("npm_config_tag")
                    .env_remove("NPM_CONFIG_TAG");
                if let Some(tag) = environment {
                    cmd.env("NPM_CONFIG_TAG", tag);
                }
                cmd.output().unwrap()
            };
            let guard = repo.0.join("forbid-tag-read");
            fs::write(&guard, "").unwrap();
            assert!(run(&["--dry-run"]).status.success());
            fs::remove_file(&guard).unwrap();
            fs::write(
                repo.0.join("npm-package"),
                r#"{"name":"lib","versions":["2.0.0"]}"#,
            )
            .unwrap();
            if expected.is_empty() {
                // A custom channel needs no stable range lookup.
                fs::write(repo.0.join("range-output"), "[]").unwrap();
            }
            let out = run(&[]);
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                fs::read_to_string(repo.0.join("publish-tags")).unwrap(),
                expected
            );
            fs::write(guard, "").unwrap();
            assert!(run(&[]).status.success());
            assert_eq!(uploads(&repo), "lib\n");
        }
    }

    #[test]
    fn npm_redirects_only_older_stable_latest_releases_to_maintenance() {
        let cases = [
            (json!(["2.0.0-beta.1"]), None, ""),
            (json!(["0.0.9", "2.0.0-rc.1"]), None, ""),
            (
                json!(["0.0.9", "0.10.0", "2.0.0-rc.1"]),
                None,
                "--tag=maintenance",
            ),
            (json!(["1.0.0"]), Some("lts"), ""),
            (json!(["1.0.0"]), Some("latest"), "--tag=maintenance"),
        ];
        in_two_chains(&cases, |&(ref versions, tag, expected)| {
            let (repo, path, _) =
                merged_packages_with(MergeMethod::Squash, "publish.lib = 'npm'", |repo| {
                    if let Some(tag) = tag {
                        let file = repo.0.join("lib/package.json");
                        let mut package: Value =
                            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                        package["publishConfig"]["tag"] = json!(tag);
                        fs::write(file, package.to_string()).unwrap();
                    }
                });
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            fs::write(
                repo.0.join("npm-package"),
                json!({"name":"lib","versions":versions}).to_string(),
            )
            .unwrap();
            let result = publish(&repo, &path);
            assert!(result.status.success(), "{result:?}");
            assert_eq!(
                fs::read_to_string(repo.0.join("publish-tags")).unwrap(),
                expected
            );
        });
    }

    #[test]
    fn a_failed_pnpm_pack_shows_its_output_and_stops_later_uploads() {
        let (repo, path, _) = merged_packages_with(
            MergeMethod::Squash,
            "publish = { cli = 'npm', lib = 'npm' }",
            pnpm_workspace,
        );
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        executable(&repo, "pnpm", include_str!("fixtures/registry-pnpm.py"));
        fs::write(repo.0.join("fail-pack-cli"), "").unwrap();
        let failed = publish(&repo, &path);
        assert!(!failed.status.success());
        let error = String::from_utf8_lossy(&failed.stderr);
        assert!(error.contains("prepack could not build"), "{error}");
        assert_eq!(uploads(&repo), "lib\n");
        fs::remove_file(repo.0.join("fail-pack-cli")).unwrap();
        let retried = publish(&repo, &path);
        assert!(retried.status.success(), "{retried:?}");
        assert_eq!(uploads(&repo), "lib\ncli\n");
    }

    // The search path holds only what bumpthis and the fixtures need, so a pnpm
    // installed on this machine stays out of reach.
    #[cfg(unix)]
    #[test]
    fn a_missing_pnpm_stops_before_the_first_upload() {
        let detected = &["cli/pnpm-workspace.yaml", "npm-pack = \"npm\""][..];
        let install = "release-commands.before-publication = { argv = ['pnpm', 'install', '--frozen-lockfile'], env = ['HOME'] }";
        for (setting, expected) in [
            ("", detected),
            (install, detected),
            ("npm-pack = 'pnpm'", &["npm-pack = \"pnpm\""]),
        ] {
            let settings = format!("{setting}\npublish = {{ cli = 'npm', lib = 'npm' }}");
            let (repo, _, _) = merged_packages_with(MergeMethod::Squash, &settings, |repo| {
                fs::write(repo.0.join("cli/pnpm-workspace.yaml"), "packages: ['.']\n").unwrap();
            });
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            let tools = repo.0.join("tools");
            fs::create_dir(&tools).unwrap();
            // Version managers put launchers on PATH that fail behind a symlink.
            let locate =
                "import shutil, sys; print(sys.executable, shutil.which('git'), sep='\\n')";
            let found = Command::new("python3")
                .args(["-c", locate])
                .output()
                .unwrap();
            let found = String::from_utf8(found.stdout).unwrap();
            for (name, program) in ["python3", "git"].iter().zip(found.lines()) {
                std::os::unix::fs::symlink(program, tools.join(name)).unwrap();
            }
            let path = std::env::join_paths([repo.0.join("bin"), tools]).unwrap();
            let out = publish(&repo, &path);
            assert!(!out.status.success());
            let error = String::from_utf8_lossy(&out.stderr);
            for text in expected {
                assert!(error.contains(text), "{error}");
            }
            assert_eq!(uploads(&repo), "");
        }
    }

    fn prepared_packages(settings: &str) -> (Repo, std::ffi::OsString, Value) {
        let settings = format!(
            "{settings}\nrelease-commands.before-publication = {{ argv = ['sh', 'prepare.sh'], env = ['STATE'] }}"
        );
        let fixture = merged_packages_with(MergeMethod::Squash, &settings, |repo| {
            fs::write(
                repo.0.join("prepare.sh"),
                r#"set -eu
test "$BUMPTHIS_RELEASE_VERSIONS" = '{"cli":"0.1.0","lib":"0.1.0"}'
echo run >> "$STATE/prepared"
touch untracked.txt
if test -e "$STATE/fail-prepare"; then
    echo 'cannot install dependencies'
    exit 1
fi
if test -e "$STATE/edit-prepare"; then
    git update-index --assume-unchanged NEWS.md
    echo edited >> NEWS.md
fi
if test -e "$STATE/commit-prepare"; then
    git -c user.name=fixture -c user.email=fixture@example.org commit -q --allow-empty -m moved
fi
"#,
            )
            .unwrap();
        });
        executable(&fixture.0, "npm", include_str!("fixtures/registry-npm.py"));
        fixture
    }

    fn publish_prepared(
        repo: &Repo,
        path: &std::ffi::OsStr,
        extra: &[&str],
    ) -> std::process::Output {
        let state = repo.0.to_str().unwrap();
        publish_command(repo, path, "17", extra)
            .env("STATE", state.replace(std::path::MAIN_SEPARATOR, "/"))
            .output()
            .unwrap()
    }

    fn preparations(repo: &Repo) -> usize {
        fs::read_to_string(repo.0.join("prepared")).map_or(0, |log| log.lines().count())
    }

    #[test]
    fn a_failed_before_publication_command_keeps_the_release_and_can_be_retried() {
        let (repo, path, _) = prepared_packages("publish = { cli = 'npm', lib = 'npm' }");
        fs::write(repo.0.join("fail-prepare"), "").unwrap();
        let failed = publish_prepared(&repo, &path, &[]);
        assert!(!failed.status.success());
        let error = String::from_utf8_lossy(&failed.stderr);
        assert!(error.contains("cannot install dependencies"), "{error}");
        assert_eq!(repo.git(&["tag"]), "lib-v0.1.0\nv0.1.0");
        for tag in ["v0.1.0", "lib-v0.1.0"] {
            assert!(repo.0.join(format!("release-{tag}")).exists(), "{tag}");
        }
        assert_eq!(uploads(&repo), "");
        fs::remove_file(repo.0.join("fail-prepare")).unwrap();
        let retried = publish_prepared(&repo, &path, &[]);
        assert!(retried.status.success(), "{retried:?}");
        assert_eq!(uploads(&repo), "lib\ncli\n");
        assert_eq!(preparations(&repo), 2);
    }

    #[test]
    fn a_before_publication_command_cannot_change_the_released_files() {
        for (change, message) in [
            ("edit-prepare", "changed tracked file NEWS.md"),
            ("commit-prepare", "changed the checked-out commit"),
        ] {
            let (repo, path, _) = prepared_packages("publish = { lib = 'npm' }");
            fs::write(repo.0.join(change), "").unwrap();
            let out = publish_prepared(&repo, &path, &[]);
            assert!(!out.status.success(), "{change}");
            let error = String::from_utf8_lossy(&out.stderr);
            assert!(error.contains(message), "{error}");
            assert_eq!(uploads(&repo), "");
        }
    }

    #[test]
    fn a_release_without_packages_skips_the_before_publication_command() {
        let (repo, path, _) = prepared_packages("");
        let plan = publish_prepared(&repo, &path, &["--dry-run"]);
        assert!(plan.status.success(), "{plan:?}");
        assert!(!String::from_utf8_lossy(&plan.stdout).contains("Before package publication"));
        let out = publish_prepared(&repo, &path, &[]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(preparations(&repo), 0);
    }

    #[test]
    fn dry_runs_list_the_before_publication_command_ahead_of_the_packages() {
        for forge in ["github", "bitbucket"] {
            let (repo, path, _) = prepared_packages("publish = { cli = 'npm', lib = 'npm' }");
            let out = publish_prepared(&repo, &path, &["--forge", forge, "--dry-run"]);
            assert!(out.status.success(), "{out:?}");
            let plan = String::from_utf8_lossy(&out.stdout);
            let mut steps = plan.lines();
            for action in [
                "[planned] Annotated tag v0.1.0",
                r#"[planned] Before package publication: ["sh","prepare.sh"]"#,
                "[planned] Package lib@0.1.0 with npm (detected",
                "[planned] Package cli@0.1.0 with npm (detected",
            ] {
                assert!(
                    steps.any(|step| step.starts_with(action)),
                    "{action}: {plan}"
                );
            }
            assert_eq!(preparations(&repo), 0);
        }
    }

    #[test]
    fn a_bitbucket_resend_prepares_the_packages_that_it_verifies() {
        let (repo, path, _) =
            prepared_packages("notifications = { team = 'slack' }\npublish = { lib = 'npm' }");
        notification_fixtures(&repo, &[("slack", 200)]);
        let first = publish_prepared(&repo, &path, &["--forge", "bitbucket"]);
        assert!(first.status.success(), "{first:?}");
        assert_eq!(preparations(&repo), 1);
        let resend = ["--forge", "bitbucket", "--resend", "team"];
        let plan = publish_prepared(&repo, &path, &[&resend[..], &["--dry-run"]].concat());
        assert!(plan.status.success(), "{plan:?}");
        let text = String::from_utf8_lossy(&plan.stdout);
        let command = text.find("Before package publication").unwrap();
        assert!(command < text.find("Verify published package lib@0.1.0").unwrap());
        assert_eq!(preparations(&repo), 1);
        let out = publish_prepared(&repo, &path, &resend);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(preparations(&repo), 2);
        assert_eq!(uploads(&repo), "lib\n");
    }

    #[test]
    fn a_direct_release_ignores_git_hooks_from_the_before_publication_command() {
        let (repo, path) = direct_fixture();
        fs::write(repo.0.join("package.json"), r#"{"name":"widget","version":"0.0.0","publishConfig":{"registry":"https://registry.invalid/"}}"#).unwrap();
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        let state = repo.0.to_str().unwrap();
        let state = state.replace(std::path::MAIN_SEPARATOR, "/");
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!(
                "publish.'.' = 'npm'\n[release-commands.before-publication]\nargv = ['sh', 'prepare.sh', '{state}']\n"
            ),
        )
        .unwrap();
        fs::write(
            repo.0.join("prepare.sh"),
            r#"set -eu
echo run >> "$1/prepared"
mkdir hooks
printf '#!/bin/sh\ntouch "%s/hook-ran"\n' "$1" > hooks/pre-push
cp hooks/pre-push hooks/reference-transaction
chmod +x hooks/*
git config core.hooksPath "$PWD/hooks"
"#,
        )
        .unwrap();
        repo.git(&["add", "package.json", "bumpthis.toml", "prepare.sh"]);
        repo.commit("chore: configure release command");
        let plan = release_with(&repo, &path, &["--direct", "--dry-run"]);
        assert!(plan.status.success(), "{plan:?}");
        let text = String::from_utf8_lossy(&plan.stdout);
        let command = text.find("Before package publication").unwrap();
        assert!(
            command < text.find("Package widget@0.1.0").unwrap(),
            "{text}"
        );
        assert_eq!(preparations(&repo), 0);
        let out = release_with(&repo, &path, &["--direct"]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(uploads(&repo), "widget\n");
        assert_eq!(preparations(&repo), 1);
        assert!(!repo.0.join("hook-ran").exists());
    }

    // Windows runners have no pnpm. The fixture covers pnpm there.
    #[cfg(unix)]
    #[test]
    fn pnpm_packs_a_workspace_with_its_scripts_and_resolved_ranges() {
        use std::{os::unix::process::CommandExt, process::Stdio, time::Duration};

        // Even offline installs lock pnpm's per-user store. Keep the fixture's
        // store and config separate from the pnpm running the gate.
        let home = tempfile::tempdir().unwrap();
        let checked_output = |stage: &str, cmd: &mut Command| {
            let budget = Duration::from_secs(30);
            let child = cmd
                .env("HOME", home.path())
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap_or_else(|err| panic!("{stage}: {err}"));
            let group = child.id().to_string();
            // Drain both pipes while waiting. A pack script can inherit them
            // and keep them open even after the immediate child exits.
            let (send, receive) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = send.send(child.wait_with_output());
            });
            if let Ok(result) = receive.recv_timeout(budget) {
                return result.unwrap();
            }

            // Only report process names, never command lines or credentials.
            // Linux lists every thread. A main thread that waits on a futex
            // like the idle V8 workers fits nodejs/node#64274.
            let columns = if cfg!(target_os = "linux") {
                ["-eL", "-o", "pgid=,pid=,lwp=,comm=,wchan="]
            } else {
                ["-ax", "-o", "pgid=,pid=,ppid=,comm=,wchan="]
            };
            if let Ok(ps) = Command::new("ps").args(columns).output() {
                for line in String::from_utf8_lossy(&ps.stdout).lines() {
                    if line.split_whitespace().next() == Some(group.as_str()) {
                        eprintln!("{stage} (pgid pid thread/ppid command wait): {line}");
                    }
                }
            }
            let killed = Command::new("kill")
                .args(["-KILL", "--", &format!("-{group}")])
                .status();
            let reaped = receive
                .recv_timeout(Duration::from_secs(2))
                .map(|result| result.map(|output| output.status));
            panic!("{stage} exceeded {budget:?}, kill: {killed:?}, wait: {reaped:?}");
        };
        let (repo, path, _) = merged_packages_with(
            MergeMethod::Squash,
            r#"release-commands.before-publication = { argv = ["pnpm", "install", "--frozen-lockfile", "--offline"], env = ["HOME"] }
publish = { cli = "npm", lib = "npm" }"#,
            |repo| {
                // Without automatic peers, the install needs no registry.
                fs::write(
                    repo.0.join("pnpm-workspace.yaml"),
                    "packages: [lib, cli]\nautoInstallPeers: false\ncatalog:\n  left-pad: ^1.3.0\n",
                )
                .unwrap();
                fs::write(repo.0.join("LICENSE"), "Fixture license\n").unwrap();
                let publish = json!({"registry":"https://registry.invalid/"});
                let prepack = r#"test -z "$GITHUB_TOKEN$NODE_AUTH_TOKEN$ACTIONS_ID_TOKEN_REQUEST_TOKEN" && echo '{"building": true}' && mkdir -p dist && cp ../LICENSE dist/"#;
                for manifest in [
                    json!({"name":"lib","version":"0.0.0","publishConfig":publish}),
                    json!({
                        "name":"cli","version":"0.0.0","publishConfig":publish,
                        "files":["dist"],"scripts":{"prepack":prepack},
                        "dependencies":{"lib":"workspace:^"},
                        "peerDependencies":{"left-pad":"catalog:"}
                    }),
                ] {
                    let file = repo.0.join(manifest["name"].as_str().unwrap());
                    fs::write(file.join("package.json"), manifest.to_string()).unwrap();
                }
                let lock = checked_output(
                    "pnpm install --lockfile-only --offline",
                    Command::new("pnpm")
                        .current_dir(&repo.0)
                        .env_clear()
                        .env("PATH", std::env::var_os("PATH").unwrap())
                        .env("CI", "true")
                        .args(["install", "--lockfile-only", "--offline"]),
                );
                assert!(lock.status.success(), "{lock:?}");
            },
        );
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        let run = |stage| {
            checked_output(
                stage,
                publish_command(&repo, &path, "17", &[])
                    .env("GITHUB_TOKEN", "fixture")
                    .env("NODE_AUTH_TOKEN", "stored")
                    .env("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "fixture-identity"),
            )
        };
        fs::write(repo.0.join("fail-cli"), "").unwrap();
        assert!(!run("publish with failing cli upload").status.success());
        assert_eq!(uploads(&repo), "lib\n");
        fs::remove_file(repo.0.join("fail-cli")).unwrap();
        let out = run("resume publication");
        assert!(out.status.success(), "{out:?}");
        assert_eq!(uploads(&repo), "lib\ncli\n");

        let record: Value =
            serde_json::from_slice(&fs::read(repo.0.join("npm-cli")).unwrap()).unwrap();
        assert_eq!(record["dependencies"], json!({"lib":"^0.1.0"}));
        assert_eq!(record["peerDependencies"], json!({"left-pad":"^1.3.0"}));
        let license = checked_output(
            "extract packed CLI license",
            Command::new("tar")
                .args(["-xzOf", "cli-0.1.0.tgz", "package/dist/LICENSE"])
                .current_dir(&repo.0),
        );
        assert_eq!(license.stdout, b"Fixture license\n", "{license:?}");

        let mut changed = record;
        changed["dist"]["integrity"] = json!(format!("sha512-{}==", "A".repeat(86)));
        fs::write(repo.0.join("npm-cli"), changed.to_string()).unwrap();
        let conflict = run("verify checksum conflict");
        assert!(!conflict.status.success());
        assert!(
            String::from_utf8_lossy(&conflict.stderr).contains("checksum conflicts"),
            "{conflict:?}"
        );
        assert_eq!(uploads(&repo), "lib\ncli\n");
    }

    #[test]
    fn npm_uses_the_workspace_scoped_registry_for_token_and_trusted_publication() {
        let cases = [(false, true), (true, true), (true, false), (false, false)];
        in_two_chains(&cases, |&(pnpm, trusted)| {
            let settings = format!("trusted-publishing = {trusted}\npublish = {{ lib = 'npm' }}");
            let (repo, path, _) = merged_packages_with(MergeMethod::Squash, &settings, |repo| {
                if pnpm {
                    fs::write(repo.0.join("pnpm-workspace.yaml"), "packages: [lib, cli]\n")
                        .unwrap();
                } else {
                    fs::write(
                        repo.0.join("package.json"),
                        r#"{"private":true,"workspaces":["lib"]}"#,
                    )
                    .unwrap();
                }
                fs::write(
                    repo.0.join("lib/package.json"),
                    r#"{"name":"@example/lib","version":"0.0.0"}"#,
                )
                .unwrap();
                fs::write(
                    repo.0.join(".npmrc"),
                    "@example:registry=https://registry.invalid/\n",
                )
                .unwrap();
            });
            executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
            executable(&repo, "pnpm", include_str!("fixtures/registry-pnpm.py"));
            fs::write(repo.0.join("npm-12"), "").unwrap();
            let plan = publish_with(&repo, &path, "17", &["--dry-run", "--json"]);
            if trusted {
                assert_blocked(plan, "requires https://registry.npmjs.org/");
            } else {
                assert!(plan.status.success(), "{plan:?}");
            }
            assert!(!repo.0.join("uploads").exists());
            let out = publish(&repo, &path);
            if trusted {
                assert!(!out.status.success());
                assert!(
                    String::from_utf8_lossy(&out.stderr)
                        .contains("requires https://registry.npmjs.org/"),
                    "{out:?}"
                );
                assert!(!repo.0.join("uploads").exists());
            } else {
                assert!(out.status.success(), "{out:?}");
                assert_eq!(
                    fs::read_to_string(repo.0.join("uploads")).unwrap(),
                    "@example/lib\n"
                );
            }
        });
    }

    #[test]
    fn trusted_npm_publishes_with_the_workflow_identity() {
        let (repo, path, _) = merged_packages(
            MergeMethod::Squash,
            "trusted-publishing = true\npublish = { lib = 'npm' }",
        );
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        fs::write(repo.0.join("npm-12"), "").unwrap();
        fs::write(repo.0.join("fixture-identity"), "").unwrap();
        fs::write(repo.0.join("unreadable-package"), "").unwrap();
        let unreadable = publish(&repo, &path);
        let diagnostic = String::from_utf8_lossy(&unreadable.stderr);
        assert!(
            diagnostic.contains("first version")
                && diagnostic.contains("private")
                && diagnostic.contains("token"),
            "{unreadable:?}"
        );
        assert!(!repo.0.join("uploads").exists());
        fs::remove_file(repo.0.join("unreadable-package")).unwrap();
        let package = repo.0.join("npm-package");
        fs::write(&package, r#"{"name":"other","versions":["1.0.0"]}"#).unwrap();
        let wrong = publish(&repo, &path);
        assert!(String::from_utf8_lossy(&wrong.stderr).contains("package identity"));
        assert!(uploads(&repo).is_empty());
        fs::write(&package, r#"{"name":"lib","versions":["1.0.0"]}"#).unwrap();
        fs::write(repo.0.join("reject-identity"), "").unwrap();
        let rejected = publish(&repo, &path);
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains("id-token: write")
                && String::from_utf8_lossy(&rejected.stderr).contains("Allowed actions"),
            "{rejected:?}"
        );
        assert!(!repo.0.join("uploads").exists());
        fs::remove_file(repo.0.join("reject-identity")).unwrap();
        let out = publish(&repo, &path);
        assert!(out.status.success(), "{out:?}");
        fs::remove_file(repo.0.join("fixture-identity")).unwrap();
        assert!(publish(&repo, &path).status.success());
        assert_eq!(fs::read_to_string(repo.0.join("uploads")).unwrap(), "lib\n");
        assert_eq!(
            fs::read_to_string(repo.0.join("publish-tags")).unwrap(),
            "--tag=maintenance"
        );
    }

    #[test]
    fn trusted_crates_io_requests_credentials_only_for_missing_versions() {
        let (repo, path, _) = merged_packages_with(
            MergeMethod::Squash,
            "trusted-publishing = true\npublish = { lib = 'crates-io' }",
            |repo| {
                let script = format!(
                    r#"fn main() {{
                    for key in ["BUMPTHIS_CRATES_IO_TOKEN", "CARGO_REGISTRY_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN"] {{
                        assert!(std::env::var_os(key).is_none());
                    }}
                    std::fs::write({:?}, "verified").unwrap();
                }}"#,
                    repo.0.join("verified-crate")
                );
                fs::write(repo.0.join("lib/build.rs"), script).unwrap();
            },
        );
        executable(&repo, "cargo", include_str!("fixtures/registry-cargo.py"));
        let run = |event: &str| {
            publish_command(&repo, &path, "17", &[])
                .env("GITHUB_EVENT_NAME", event)
                .output()
                .unwrap()
        };
        let missing = run("push");
        assert!(
            String::from_utf8_lossy(&missing.stderr).contains("id-token: write"),
            "{missing:?}"
        );
        fs::write(repo.0.join("fixture-identity"), "").unwrap();
        fs::write(repo.0.join("first-publication"), "").unwrap();
        let first = run("push");
        assert!(String::from_utf8_lossy(&first.stderr).contains("first version"));
        fs::remove_file(repo.0.join("first-publication")).unwrap();
        let blocked = run("workflow_run");
        assert!(String::from_utf8_lossy(&blocked.stderr).contains("crates.io blocks"));
        assert!(!repo.0.join("token-requests").exists());
        let out = run("push");
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("revoke"));
        let record = repo.0.join("crate-record");
        let mut metadata: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        metadata["version"]["yanked"] = json!(true);
        fs::write(&record, metadata.to_string()).unwrap();
        assert!(run("push").status.success());
        fs::remove_file(repo.0.join("fixture-identity")).unwrap();
        assert!(run("workflow_run").status.success());
        assert_eq!(
            fs::read_to_string(repo.0.join("token-requests")).unwrap(),
            "exchange\nrevoke\n"
        );
    }

    #[test]
    fn crates_io_compares_the_release_archive_before_retrying() {
        let (repo, path, _) =
            merged_packages(MergeMethod::Squash, "publish = { lib = 'crates-io' }");
        executable(&repo, "cargo", include_str!("fixtures/registry-cargo.py"));
        executable(&repo, "npm", "#!/bin/sh\nexit 99\n");
        for _ in 0..2 {
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            assert!(!String::from_utf8_lossy(&out.stderr).contains("yanked"));
        }
        let record = repo.0.join("crate-record");
        let mut metadata: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        let retry = || publish_with(&repo, &path, "17", &["--json"]);
        metadata["version"]["yanked"] = json!(false);
        fs::write(&record, metadata.to_string()).unwrap();
        let active = retry();
        assert!(active.status.success(), "{active:?}");
        assert!(!String::from_utf8_lossy(&active.stderr).contains("yanked"));
        metadata["version"]["yanked"] = json!(true);
        metadata["version"]["yank_message"] = json!("untrusted registry text");
        fs::write(&record, metadata.to_string()).unwrap();
        let warning = "warning: fixture-crate@0.1.0 is yanked on crates.io.";
        for _ in 0..2 {
            let out = retry();
            assert!(out.status.success(), "{out:?}");
            assert_eq!(out.stdout, active.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains(warning), "{out:?}");
            assert!(!stderr.contains("untrusted registry text"));
        }
        metadata["version"]["checksum"] = json!("0".repeat(64));
        fs::write(&record, metadata.to_string()).unwrap();
        let conflict = publish(&repo, &path);
        assert!(!conflict.status.success());
        let stderr = String::from_utf8_lossy(&conflict.stderr);
        assert!(stderr.contains(warning) && stderr.contains("checksum conflicts"));
        let uploads = repo.0.join("crate-uploads");
        assert_eq!(
            fs::read_to_string(&uploads).unwrap(),
            "fixture-crate-0.1.0.crate\n"
        );
        for content in [
            "{}",
            r#"{"version":{"crate":"fixture-crate","num":"0.1.0","checksum":"other"}}"#,
        ] {
            fs::write(&record, content).unwrap();
            let out = publish(&repo, &path);
            assert!(!out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains("release.registry"));
            assert_eq!(
                fs::read_to_string(&uploads).unwrap(),
                "fixture-crate-0.1.0.crate\n"
            );
        }
    }

    #[test]
    fn rejects_unverified_merges_and_conflicting_tag_targets_before_publication() {
        let (repo, path, pull) = merged_group(MergeMethod::MergeCommit);
        for (field, value) in [
            ("/state", json!("open")),
            ("/merged_at", Value::Null),
            ("/head/repo/full_name", json!("fork/repo")),
            ("/head/ref", json!("manual")),
            ("/head/sha", pull["merge_commit_sha"].clone()),
            ("/base/ref", json!("dev")),
            ("/merge_commit_sha", Value::Null),
            ("/merge_commit_sha", pull["head"]["sha"].clone()),
            ("/merge_commit_sha", json!(repo.git(&["rev-parse", "HEAD"]))),
        ] {
            let mut invalid = pull.clone();
            *invalid.pointer_mut(field).unwrap() = value;
            fs::write(repo.0.join("pull.json"), invalid.to_string()).unwrap();
            assert!(!publish(&repo, &path).status.success(), "{field}");
            assert!(!repo.0.join("writes").exists(), "{field}");
        }
        fs::write(repo.0.join("pull.json"), pull.to_string()).unwrap();
        repo.git(&["tag", "v0.1.0", pull["head"]["sha"].as_str().unwrap()]);
        assert!(!publish(&repo, &path).status.success());
        assert!(!repo.0.join("writes").exists());
    }

    #[test]
    fn stable_preparation_recognizes_only_dated_candidate_headings() {
        for (original_format, date, is_candidate) in [
            ("", "unreleased", false),
            ("", "2026-02-31", false),
            ("", "2026-02-03", true),
            ("changelog-date-format = '%d.%m.%Y'", "03.02.2026", true),
        ] {
            let repo = Repo::init(&["-b", "main"]);
            fs::write(
                repo.0.join("package.json"),
                r#"{"name":"widget","version":"1.0.0"}"#,
            )
            .unwrap();
            fs::write(repo.0.join("bumpthis.toml"), original_format).unwrap();
            fs::write(
                repo.0.join("CHANGELOG.md"),
                format!("# 2.0.0-rc.1 ({date})\n"),
            )
            .unwrap();
            repo.git(&["add", "."]);
            repo.commit("chore: record previous notes");
            repo.git(&["tag", "v1.0.0"]);
            fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
            repo.git(&["add", "bumpthis.toml"]);
            repo.commit("fix: correct parsing");
            let path = mock_forge(&repo);
            let out = release_with(&repo, &path, &["--json"]);
            assert_eq!(out.status.success(), !is_candidate, "{date}: {out:?}");
            if is_candidate {
                let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
                assert_eq!(doc["error"]["code"], "release.promotion_required");
            }
        }
    }

    fn published_candidate() -> (Repo, std::ffi::OsString, Value) {
        published_candidate_with("")
    }

    fn published_candidate_with(settings: &str) -> (Repo, std::ffi::OsString, Value) {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0","publishConfig":{"registry":"https://registry.invalid/"}}"#,
        )
        .unwrap();
        fs::write(repo.0.join("package-lock.json"), r#"{"name":"widget","version":"0.0.0","lockfileVersion":3,"packages":{"":{"name":"widget","version":"0.0.0"}}}"#).unwrap();
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!(
                "{settings}\nrelease-commands.before-commit = {{ argv = ['sh', 'versions.sh'], paths = ['versions.json'] }}\nrelease-commands.before-publication = {{ argv = ['sh', 'prepare.sh', '{}'] }}\nmajor-tag = true\nsignoff = 'Release Bot <bot@example.org>'\nchangelog-date-format = '%d/%m/%Y'\n[publish]\n'.' = 'npm'\n",
                repo.0
                    .to_str()
                    .unwrap()
                    .replace(std::path::MAIN_SEPARATOR, "/")
            ),
        )
        .unwrap();
        fs::write(repo.0.join("prepare.sh"), r#"echo run >> "$1/prepared""#).unwrap();
        fs::write(
            repo.0.join("versions.sh"),
            r#"echo "$BUMPTHIS_RELEASE_VERSIONS" > versions.json"#,
        )
        .unwrap();
        fs::create_dir(repo.0.join(".changeset")).unwrap();
        fs::write(
            repo.0.join(".changeset/widget.md"),
            "---\n'.': minor\n---\n\nIntroduce widget.\n",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: introduce widget");
        let path = mock_forge(&repo);
        executable(&repo, "npm", include_str!("fixtures/registry-npm.py"));
        let head = "bumpthis/release/main";
        let candidate = release_with(&repo, &path, &["--prerelease", "rc"]);
        assert!(candidate.status.success(), "{candidate:?}");
        let prepared = repo.git(&["rev-parse", head]);
        assert!(!release(&repo, &path).status.success());
        assert_eq!(repo.git(&["rev-parse", head]), prepared);
        repo.git(&["merge", "--ff-only", head]);
        assert!(repo.0.join(".changeset/widget.md").is_file());
        let pull = json!({
            "number":17,"title":"chore: release main","body":"Managed by bumpthis for main.",
            "state":"closed","merged_at":"2026-02-04","merge_commit_sha":prepared,
            "head":{"ref":head,"sha":prepared,"repo":{"full_name":"org/repo"}},
            "base":{"ref":"main","repo":{"full_name":"org/repo"}}
        });
        fs::write(repo.0.join("pull.json"), pull.to_string()).unwrap();
        forge::release_api(&repo);
        for _ in 0..2 {
            let out = publish(&repo, &path);
            assert!(out.status.success(), "{out:?}");
            let record: Value =
                serde_json::from_slice(&fs::read(repo.0.join("release-v0.1.0-rc.1")).unwrap())
                    .unwrap();
            assert_eq!(record["prerelease"], true);
            assert_eq!(record["body"].as_str().unwrap().trim(), "Introduce widget.");
            assert_eq!(repo.git(&["tag", "--list"]), "v0.1.0-rc.1");
            assert_eq!(repo.git(&["rev-parse", "v0.1.0-rc.1^{}"]), prepared);
        }
        (repo, path, pull)
    }

    #[test]
    fn gitlab_promotion_reads_candidate_tags_and_releases_without_note_access() {
        let (repo, path, pull) = published_candidate();
        let tag = "v0.1.0-rc.1";
        let file = repo.0.join(format!("release-{tag}"));
        let record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let release = json!({
            "tag_name": tag, "name": tag, "description": record["body"],
            "commit": {"id": pull["merge_commit_sha"]}
        });
        fs::write(file, release.to_string()).unwrap();
        let flags = ["--forge", "gitlab", "--promote", "17"];
        let grants = [
            "push_code",
            "create_merge_request",
            "update_merge_request",
            "read_release",
            "read_repository_tag",
        ];
        let refs = repo.git(&["show-ref"]);
        gitlab_token(&repo, &grants[..4]);
        let denied = release_with(&repo, &path, &flags);
        assert!(!denied.status.success(), "{denied:?}");
        assert_eq!(repo.git(&["show-ref"]), refs);
        assert!(!repo.0.join("gitlab-write").exists());
        gitlab_token(&repo, &grants);
        let out = release_with(&repo, &path, &flags);
        assert!(out.status.success(), "{out:?}");
    }

    #[test]
    fn bitbucket_promotes_the_tagged_candidate_to_a_stable_release() {
        let (repo, path, mut pull) = published_candidate();
        let head = "bumpthis/release/main";
        let flags = ["--forge", "bitbucket", "--promote", "17"];
        repo.git(&["tag", "-d", "v0.1.0-rc.1"]);
        assert!(!release_with(&repo, &path, &flags).status.success());
        repo.git(&["tag", "-a", "v0.1.0-rc.1", "-m", "candidate"]);
        let before = repo.git(&["show-ref"]);
        let preview = release_with(
            &repo,
            &path,
            &["--forge", "bitbucket", "--promote", "17", "--dry-run"],
        );
        assert!(preview.status.success(), "{preview:?}");
        assert!(
            String::from_utf8_lossy(&preview.stdout).contains("[done] Annotated tag v0.1.0-rc.1")
        );
        assert_eq!(repo.git(&["show-ref"]), before);
        // Bitbucket packs the candidate again to verify it before the promotion.
        let earlier = preparations(&repo);
        let prepared = release_with(&repo, &path, &flags);
        assert!(prepared.status.success(), "{prepared:?}");
        assert_eq!(preparations(&repo), earlier + 1);
        repo.git(&["merge", "--ff-only", head]);
        let commit = repo.git(&["rev-parse", "HEAD"]);
        pull["number"] = json!(18);
        pull["head"]["sha"] = json!(commit);
        pull["merge_commit_sha"] = json!(commit);
        fs::write(repo.0.join("promotion.json"), pull.to_string()).unwrap();
        let published = publish_with(&repo, &path, "18", &flags);
        assert!(published.status.success(), "{published:?}");
        assert_eq!(preparations(&repo), earlier + 3);
        assert_eq!(repo.git(&["rev-parse", "v0.1.0^{}"]), commit);
    }

    #[test]
    fn promotes_only_a_published_candidate_and_tags_the_promotion_revision() {
        for advance_before_merge in [false, true] {
            let (repo, path, candidate) = published_candidate();
            let head = "bumpthis/release/main";
            let options = ["--promote", "17"];
            let record = repo.0.join("release-v0.1.0-rc.1");
            let saved = fs::read(&record).unwrap();
            fs::remove_file(&record).unwrap();
            assert!(!release_with(&repo, &path, &options).status.success());
            fs::write(&record, saved).unwrap();
            assert!(!release(&repo, &path).status.success());
            let promotion = release_with(&repo, &path, &options);
            assert!(promotion.status.success(), "{promotion:?}");
            let prepared = repo.git(&["rev-parse", head]);
            assert_eq!(
                repo.git(&["diff", "--name-only", "HEAD", head]),
                ".changeset/widget.md\nCHANGELOG.md\npackage-lock.json\npackage.json\nversions.json"
            );
            if advance_before_merge {
                fs::write(repo.0.join("code"), "untested code").unwrap();
                repo.git(&["add", "code"]);
                repo.commit("feat: unrelated change");
            }
            repo.git(&["merge", "--no-ff", "-m", "Merge promotion", head]);
            let integrated = repo.git(&["rev-parse", "HEAD"]);
            let mut pull = candidate.clone();
            pull["head"]["sha"] = json!(prepared);
            pull["number"] = json!(18);
            pull["merge_commit_sha"] = json!(integrated);
            fs::write(repo.0.join("promotion.json"), pull.to_string()).unwrap();
            for flags in [&[][..], &["--promote", "18"]] {
                assert!(!publish_with(&repo, &path, "18", flags).status.success());
                assert_eq!(repo.git(&["tag", "-l", "v0.1.0"]), "");
            }
            let published = publish_with(&repo, &path, "18", &options);
            assert_eq!(
                published.status.success(),
                !advance_before_merge,
                "{published:?}"
            );
            if !advance_before_merge {
                assert_eq!(repo.git(&["rev-parse", "v0.1.0^{}"]), integrated);
                assert_eq!(repo.git(&["rev-parse", "v0"]), integrated);
                assert_ne!(integrated, candidate["merge_commit_sha"].as_str().unwrap());
                assert!(publish_with(&repo, &path, "18", &options).status.success());
            } else {
                assert_eq!(repo.git(&["tag", "-l", "v0.1.0"]), "");
            }
        }
    }

    #[test]
    fn publishes_all_linked_tags_and_frozen_sections_at_the_integrated_commit() {
        for method in [
            MergeMethod::MergeCommit,
            MergeMethod::Squash,
            MergeMethod::FastForward,
        ] {
            let (repo, path, pull) = merged_group(method);
            let result = publish(&repo, &path);
            assert!(result.status.success(), "{result:?}");
            for (tag, title, entries) in [
                ("v0.1.0", "cli v0.1.0", ""),
                (
                    "lib-v0.1.0",
                    "lib v0.1.0",
                    "\n> **Generated summary:** Filter the result list.\n\n## Features\n\n- introduce filters\n\n# Migration guide\n\nUpgrade the filters.\n",
                ),
            ] {
                assert_eq!(repo.git(&["cat-file", "-t", tag]), "tag");
                assert_eq!(
                    repo.git(&["rev-parse", &format!("{tag}^{{commit}}")]),
                    pull["merge_commit_sha"].as_str().unwrap()
                );
                let record: Value = serde_json::from_slice(
                    &fs::read(repo.0.join(format!("release-{tag}"))).unwrap(),
                )
                .unwrap();
                assert_eq!(record["name"], title);
                assert_eq!(record["make_latest"], Value::Null);
                assert_eq!(record["body"], entries.trim_start_matches('\n'));
            }
        }
    }

    #[test]
    fn recovers_partial_publication_and_rejects_incompatible_records() {
        let (repo, path, _) = merged_group(MergeMethod::MergeCommit);
        fs::write(repo.0.join("interrupt"), "").unwrap();
        fs::write(repo.0.join("conflict"), "").unwrap();
        assert!(!publish(&repo, &path).status.success());
        let retained = repo.git(&["rev-parse", "v0.1.0"]);
        assert!(!repo.0.join("release-v0.1.0").exists());
        fs::remove_file(repo.0.join("interrupt")).unwrap();
        let result = publish(&repo, &path);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(repo.git(&["rev-parse", "v0.1.0"]), retained);
        let writes = fs::read(repo.0.join("writes")).unwrap();
        let again = publish(&repo, &path);
        assert!(again.status.success(), "{again:?}");
        assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
        let file = repo.0.join("release-v0.1.0");
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        for (field, value) in [
            ("body", json!("hand edited")),
            ("name", json!("other")),
            ("draft", json!(true)),
            ("prerelease", json!(true)),
        ] {
            let mut incompatible = saved.clone();
            incompatible[field] = value;
            fs::write(&file, incompatible.to_string()).unwrap();
            assert!(!publish(&repo, &path).status.success(), "{field}");
            assert_eq!(fs::read(repo.0.join("writes")).unwrap(), writes);
        }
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
    fn release_pr_places_the_new_section_under_a_changelog_title_or_at_the_top() {
        for (old, before, after) in [
            (
                "# Changelog\n\nAll changes are recorded here.\n\n## Previous release\n",
                "# Changelog\n\nAll changes are recorded here.\n\n",
                "\n\n## Previous release",
            ),
            (
                "# changelog\r\n\r\n## Previous release\r\n\r\n- Older feature\r\n",
                "# changelog\r\n\r\n",
                "\n\n## Previous release\r\n\r\n- Older feature",
            ),
            ("# Changelog", "# Changelog\n\n", ""),
            ("# Changelog\n  ", "# Changelog\n  \n", ""),
            ("# Unreleased\n", "", "\n\n# Unreleased"),
            (
                "# 0.9.0 (2026-02-01)\n\n# Changelog\n",
                "",
                "\n\n# 0.9.0 (2026-02-01)\n\n# Changelog",
            ),
        ] {
            let repo = Repo::init(&["-b", "main"]);
            fs::write(
                repo.0.join("package.json"),
                r#"{"name":"widget","version":"0.0.0"}"#,
            )
            .unwrap();
            fs::write(repo.0.join("CHANGELOG.md"), old).unwrap();
            repo.git(&["add", "CHANGELOG.md", "package.json"]);
            repo.commit("feat: introduce filters");

            let out = release(&repo, &mock_forge(&repo));
            assert!(out.status.success(), "{out:?}");
            assert_eq!(
                repo.git(&["show", "bumpthis/release/main:CHANGELOG.md"]),
                format!(
                    "{before}# 0.1.0 (2026-02-03)\n\n## Features\n\n- introduce filters{after}"
                ),
                "{old:?}"
            );
        }
    }

    #[test]
    fn release_pr_refresh_keeps_the_summary_in_a_titled_changelog() {
        let repo = Repo::init(&["-b", "main"]);
        fs::write(
            repo.0.join("package.json"),
            r#"{"name":"widget","version":"0.0.0"}"#,
        )
        .unwrap();
        fs::write(
            repo.0.join("CHANGELOG.md"),
            "# Changelog\n\nAll changes are recorded here.",
        )
        .unwrap();
        repo.git(&["add", "CHANGELOG.md", "package.json"]);
        repo.commit("feat: introduce filters");
        let preview = String::from_utf8(repo.run("changelog", &[]).stdout).unwrap();
        let summary = "> **Generated summary:** Filter the result list.";
        let accepted = preview.replacen('\n', &format!("\n\n{summary}\n"), 1);
        fs::write(repo.0.join("accepted.md"), accepted).unwrap();

        let path = mock_forge(&repo);
        let prepared = release_with(&repo, &path, &["--accept-summary", "accepted.md"]);
        assert!(prepared.status.success(), "{prepared:?}");
        let location = "bumpthis/release/main:CHANGELOG.md";
        let frozen = repo.git(&["show", location]);
        assert!(frozen.starts_with("# Changelog\n\nAll changes are recorded here.\n\n# 0.1.0"));
        assert!(frozen.contains(summary), "{frozen}");

        let refreshed = release(&repo, &path);
        assert!(refreshed.status.success(), "{refreshed:?}");
        assert_eq!(repo.git(&["show", location]), frozen);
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
        fs::write(repo.0.join("accepted.md"), accepted.replace('\n', "\r\n")).unwrap();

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

    /// Preparation with `--github-release-only` while the previous release is unpublished.
    mod unpublished {
        use super::*;

        const ONLY: &str = "--github-release-only";
        const HEAD: &str = "bumpthis/release/main";

        fn configured(files: &[(&str, &str)]) -> Repo {
            let repo = Repo::init(&["-b", "main"]);
            for (dir, name) in [("", "widget"), ("api/", "api"), ("web/", "web")] {
                let manifest = json!({"name": name, "version": "0.0.0"}).to_string();
                write(&repo, &format!("{dir}package.json"), &manifest);
            }
            for (file, text) in files {
                write(&repo, file, text);
            }
            repo.git(&["add", "."]);
            repo.commit("chore: configure");
            repo
        }

        fn write(repo: &Repo, file: &str, text: &str) {
            let path = repo.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn change(repo: &Repo, file: &str, message: &str) {
            write(repo, file, message);
            repo.git(&["add", file]);
            repo.commit(message);
        }

        /// List the managed pull request for the commit that wrote the release and its merge.
        fn associate(repo: &Repo, pull: &Value) {
            let file = repo.0.join("pull-associations");
            let mut known: Value = fs::read(&file).map_or_else(
                |_| json!({}),
                |bytes| serde_json::from_slice(&bytes).unwrap(),
            );
            for commit in [&pull["merge_commit_sha"], &pull["head"]["sha"]] {
                known[commit.as_str().unwrap()] = json!([pull]);
            }
            fs::write(file, known.to_string()).unwrap();
        }

        /// Prepare the pending release, merge it and leave the publication to the test.
        fn merge_release(repo: &Repo, path: &std::ffi::OsStr, method: MergeMethod) -> Value {
            let out = release_with(repo, path, &[ONLY]);
            assert!(out.status.success(), "{out:?}");
            let pull = merge_prepared(repo, method);
            associate(repo, &pull);
            // A merged PR is no longer returned by the forge's open-pull query.
            for marker in ["promotion-open", "creates"] {
                let _ = fs::remove_file(repo.0.join(marker));
            }
            pull
        }

        fn merged_with(config: &str, method: MergeMethod) -> (Repo, std::ffi::OsString, Value) {
            let repo = configured(&[("bumpthis.toml", config)]);
            repo.commit("feat: first release");
            let path = mock_forge(&repo);
            let pull = merge_release(&repo, &path, method);
            (repo, path, pull)
        }

        fn merged() -> (Repo, std::ffi::OsString, Value) {
            merged_with("", MergeMethod::MergeCommit)
        }

        fn publish_only(repo: &Repo, path: &std::ffi::OsStr) {
            let out = publish_with(repo, path, "17", &[ONLY]);
            assert!(out.status.success(), "{out:?}");
        }

        /// The tag is created before the forge refuses the release record.
        fn publish_only_the_tag(repo: &Repo, path: &std::ffi::OsStr) {
            fs::write(repo.0.join("interrupt"), "").unwrap();
            let out = publish_with(repo, path, "17", &[ONLY]);
            assert!(!out.status.success(), "{out:?}");
            fs::remove_file(repo.0.join("interrupt")).unwrap();
            assert_eq!(repo.git(&["tag", "--list"]), "v0.1.0");
        }

        /// The run fails before any write. Returns the message and the help text.
        fn stopped(repo: &Repo, path: &std::ffi::OsStr) -> (String, String) {
            blocked(repo, path, "release.unpublished")
        }

        fn blocked(repo: &Repo, path: &std::ffi::OsStr, code: &str) -> (String, String) {
            let refs = repo.git(&["show-ref"]);
            let writes = fs::read(repo.0.join("writes")).ok();
            let out = release_with(repo, path, &[ONLY, "--json"]);
            assert!(!out.status.success(), "{out:?}");
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(doc["error"]["code"], code, "{doc}");
            assert_eq!(repo.git(&["show-ref"]), refs);
            assert_eq!(fs::read(repo.0.join("writes")).ok(), writes);
            assert!(!repo.0.join("promotion-open").exists());
            let text = |key: &str| doc["error"][key].as_str().unwrap().to_owned();
            (text("message"), text("suggestion"))
        }

        fn prepares(repo: &Repo, path: &std::ffi::OsStr, version: &str, file: &str) {
            let out = release_with(repo, path, &[ONLY, "--json"]);
            assert!(out.status.success(), "{out:?}");
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(doc["data"]["state"], "open", "{doc}");
            let notes = repo.git(&["show", &format!("{HEAD}:{file}")]);
            assert!(
                notes.contains(&format!("{version} (2026-02-03)")),
                "{notes}"
            );
        }

        #[test]
        fn a_missing_tag_stops_until_the_release_run_is_repeated() {
            let (repo, path, pull) = merged();
            let (message, help) = stopped(&repo, &path);
            for part in [
                "0.1.0 with tag v0.1.0",
                "#17",
                pull["merge_commit_sha"].as_str().unwrap(),
                "the tag is not in the history of main",
                "there is no GitHub release",
            ] {
                assert!(message.contains(part), "{part}: {message}");
            }
            assert!(
                help.contains("Rerun the release run of that merge"),
                "{help}"
            );

            let preview = release_with(&repo, &path, &[ONLY, "--dry-run"]);
            assert_eq!(preview.status.code(), Some(2), "{preview:?}");
            let steps = String::from_utf8_lossy(&preview.stdout);
            assert!(
                steps.contains("[blocked] error[release.unpublished]"),
                "{steps}"
            );

            publish_only(&repo, &path);
            prepares(&repo, &path, "0.1.1", "CHANGELOG.md");
        }

        #[test]
        fn only_github_release_only_runs_stop() {
            let (repo, path, _) = merged();
            let out = release(&repo, &path);
            assert!(out.status.success(), "{out:?}");
        }

        #[test]
        fn an_open_release_pull_request_stays_as_it_is() {
            let (repo, path, _) = merged();
            publish_only(&repo, &path);
            prepares(&repo, &path, "0.1.1", "CHANGELOG.md");
            repo.git(&["tag", "-d", "v0.1.0"]);
            repo.commit("feat: another change");
            let refs = repo.git(&["show-ref"]);
            let body = fs::read(repo.0.join("pull-body")).unwrap();
            let out = release_with(&repo, &path, &[ONLY]);
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("release.unpublished"),
                "{out:?}"
            );
            assert_eq!(repo.git(&["show-ref"]), refs);
            assert_eq!(fs::read(repo.0.join("pull-body")).unwrap(), body);
            assert!(repo.0.join("promotion-open").exists());
        }

        #[test]
        fn a_missing_github_release_stops_with_and_without_pending_commits() {
            let (repo, path, pull) = merged();
            publish_only_the_tag(&repo, &path);
            for pending in [true, false] {
                if !pending {
                    let merge = pull["merge_commit_sha"].as_str().unwrap();
                    repo.git(&["reset", "-q", "--hard", merge]);
                }
                let (message, help) = stopped(&repo, &path);
                assert!(message.contains("0.1.0 with tag v0.1.0"), "{message}");
                assert!(message.contains("there is no GitHub release"), "{message}");
                assert!(!message.contains("history"), "{message}");
                assert!(help.contains("Rerun the release run"), "{help}");
            }
            publish_only(&repo, &path);
            let out = release_with(&repo, &path, &[ONLY]);
            assert!(out.status.success(), "{out:?}");
            assert!(String::from_utf8_lossy(&out.stdout).contains("No release pending"));
        }

        #[test]
        fn a_draft_stops_and_the_help_depends_on_the_configuration() {
            for configured in [true, false] {
                let (repo, path, _) =
                    merged_with(&format!("draft = {configured}\n"), MergeMethod::MergeCommit);
                publish_only(&repo, &path);
                fs::write(repo.0.join("hide-drafts"), "").unwrap();
                let file = repo.0.join("release-v0.1.0");
                let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
                if !configured {
                    record["draft"] = json!(true);
                    record["prerelease"] = json!(false);
                    fs::write(&file, record.to_string()).unwrap();
                }
                assert_eq!(record["draft"], true);

                let (message, help) = stopped(&repo, &path);
                assert!(message.contains("still a draft"), "{message}");
                assert_eq!(
                    help.contains("Publish the draft release"),
                    configured,
                    "{help}"
                );
                assert_eq!(
                    help.contains("Rerun the release run"),
                    !configured,
                    "{help}"
                );

                record["draft"] = json!(false);
                fs::write(&file, record.to_string()).unwrap();
                prepares(&repo, &path, "0.1.1", "CHANGELOG.md");
            }
        }

        #[test]
        fn a_missing_draft_release_needs_the_rerun_and_the_publication() {
            let (repo, path, _) = merged_with("draft = true\n", MergeMethod::MergeCommit);
            let (_, help) = stopped(&repo, &path);
            assert!(help.contains("Rerun the release run"), "{help}");
            assert!(help.contains("publish its draft release"), "{help}");
        }

        #[test]
        fn a_candidate_stops_like_a_stable_version() {
            let repo = configured(&[("bumpthis.toml", "")]);
            repo.commit("feat: first release");
            let path = mock_forge(&repo);
            let out = release_with(&repo, &path, &[ONLY, "--prerelease", "rc"]);
            assert!(out.status.success(), "{out:?}");
            associate(&repo, &merge_prepared(&repo, MergeMethod::MergeCommit));
            let (message, _) = stopped(&repo, &path);
            assert!(
                message.contains("0.1.0-rc.1 with tag v0.1.0-rc.1"),
                "{message}"
            );
        }

        #[test]
        fn the_first_release_works_with_and_without_a_foreign_changelog() {
            for notes in [None, Some("# 1.0.0 (2020-01-01)\n\n- Imported\n")] {
                let repo = configured(&[("bumpthis.toml", "")]);
                if let Some(notes) = notes {
                    change(&repo, "CHANGELOG.md", notes);
                }
                repo.commit("feat: first release");
                let path = mock_forge(&repo);
                forge::release_api(&repo);
                fs::write(repo.0.join("pull-associations"), "{}").unwrap();
                prepares(&repo, &path, "0.1.0", "CHANGELOG.md");
            }
        }

        #[test]
        fn a_heading_in_the_root_commit_does_not_stop_the_first_release() {
            let repo = Repo::init(&["-b", "main"]);
            write(
                &repo,
                "package.json",
                r#"{"name":"widget","version":"0.0.0"}"#,
            );
            repo.git(&["add", "package.json"]);
            change(&repo, "CHANGELOG.md", "# 1.0.0 (2020-01-01)\n");
            change(&repo, "file", "feat: first release");
            let path = mock_forge(&repo);
            forge::release_api(&repo);
            fs::write(repo.0.join("pull-associations"), "{}").unwrap();
            prepares(&repo, &path, "0.1.0", "CHANGELOG.md");
        }

        #[test]
        fn every_component_is_checked_beyond_the_latest_release() {
            let components = "[components.api]\npath = 'api'\n[components.web]\npath = 'web'\n";
            let shared = format!(
                "changelog-aggregation = 'by-component'\n[changelog-files]\napi = 'docs/NOTES.md'\nweb = 'docs/NOTES.md'\n{components}"
            );
            for config in [components, &shared] {
                let repo = configured(&[("bumpthis.toml", config)]);
                let path = mock_forge(&repo);
                let mut first = None;
                for name in ["api", "web"] {
                    change(&repo, &format!("{name}/file"), &format!("feat: add {name}"));
                    let mut pull = merge_release(&repo, &path, MergeMethod::MergeCommit);
                    publish_only(&repo, &path);
                    if name == "api" {
                        // Keep the older merge addressable when the fixture reuses #17.
                        pull["number"] = json!(16);
                        associate(&repo, &pull);
                        first = Some(pull);
                    }
                }
                change(&repo, "web/file", "fix: correct web");
                repo.git(&["tag", "-d", "api-v0.1.0"]);
                fs::remove_file(repo.0.join("release-api-v0.1.0")).unwrap();

                let (message, _) = stopped(&repo, &path);
                assert!(
                    message.contains("api 0.1.0 with tag api-v0.1.0"),
                    "{message}"
                );
                let merge = first.unwrap()["merge_commit_sha"].clone();
                assert!(message.contains(merge.as_str().unwrap()), "{message}");
                assert!(!message.contains("web"), "{message}");

                repo.git(&["tag", "-d", "web-v0.1.0"]);
                let (message, help) = stopped(&repo, &path);
                assert!(message.contains("api 0.1.0"), "{message}");
                assert!(message.contains("web 0.1.0"), "{message}");
                assert!(help.contains("each named merge"), "{help}");
            }
        }

        #[test]
        fn every_merge_method_stops() {
            for method in [
                MergeMethod::MergeCommit,
                MergeMethod::Rebase,
                MergeMethod::Squash,
            ] {
                let (repo, path, pull) = merged_with("", method);
                let (message, _) = stopped(&repo, &path);
                assert!(message.contains("#17"), "{message}");
                let merge = pull["merge_commit_sha"].as_str().unwrap();
                assert!(message.contains(merge), "{message}");
                publish_only(&repo, &path);
                prepares(&repo, &path, "0.1.1", "CHANGELOG.md");
            }
        }

        #[test]
        fn a_squash_without_a_trailer_checks_every_page_before_preparing() {
            let (repo, path, pull) = merged_with("", MergeMethod::Squash);
            let merge = pull["merge_commit_sha"].as_str().unwrap();
            assert!(
                !repo
                    .git(&["show", "-s", "--format=%B", merge])
                    .contains("Bumpthis-Tree:")
            );
            let mut rows: Vec<_> = (100..200)
                .map(|number| {
                    let mut other = pull.clone();
                    other["number"] = json!(number);
                    other["head"]["ref"] = json!("dev");
                    other
                })
                .collect();
            rows.push(pull.clone());
            let save = |rows: &[Value]| {
                write(
                    &repo,
                    "pull-associations",
                    &json!({(merge): rows}).to_string(),
                );
            };
            save(&rows);
            let (message, _) = stopped(&repo, &path);
            assert!(
                message.contains(&format!("#17, merge commit {merge}")),
                "{message}"
            );

            rows[0] = pull.clone();
            rows[0]["number"] = json!(19);
            save(&rows);
            blocked(&repo, &path, "release.forge");

            rows[100] = json!({});
            save(&rows);
            blocked(&repo, &path, "release.forge");
        }

        #[test]
        fn reverting_the_release_merge_prepares_the_version_again() {
            let (repo, path, pull) = merged();
            stopped(&repo, &path);
            let merge = pull["merge_commit_sha"].as_str().unwrap();
            repo.git(&["revert", "--no-edit", "-m", "1", merge]);
            prepares(&repo, &path, "0.1.0", "CHANGELOG.md");
        }

        #[test]
        fn the_commit_trailer_is_enough_without_a_pull_request_lookup() {
            let (repo, path, pull) = merged();
            // The fixture answers other association requests with a server error.
            fs::remove_file(repo.0.join("pull-associations")).unwrap();
            let (message, _) = stopped(&repo, &path);
            let commit = pull["head"]["sha"].as_str().unwrap();
            assert!(
                message.contains(&format!("release commit {commit}")),
                "{message}"
            );
        }

        #[test]
        fn a_release_from_another_branch_does_not_stop() {
            let (repo, path, mut pull) = merged_with("", MergeMethod::Squash);
            pull["head"]["ref"] = json!("bumpthis/release/1.x");
            pull["base"]["ref"] = json!("1.x");
            associate(&repo, &pull);
            prepares(&repo, &path, "0.1.0", "CHANGELOG.md");

            // A cherry-pick keeps the message of the other branch's release commit.
            let repo = configured(&[("bumpthis.toml", "")]);
            write(&repo, "CHANGELOG.md", "# 1.0.0 (2026-02-02)\n");
            repo.git(&["add", "CHANGELOG.md"]);
            repo.commit("chore: prepare release for 1.x\n\nBumpthis-Tree: 0123");
            repo.commit("feat: first release");
            let path = mock_forge(&repo);
            forge::release_api(&repo);
            fs::write(repo.0.join("pull-associations"), "{}").unwrap();
            prepares(&repo, &path, "0.1.0", "CHANGELOG.md");
        }

        #[test]
        fn a_tag_template_changed_after_publication_does_not_stop() {
            for (config, alias) in [
                ("tag-template = 'app-{version}'\n", "app-0.1.0"),
                ("[components.app]\npath = '.'\n", "app-v0.1.0"),
            ] {
                let (repo, path, pull) = merged();
                publish_only(&repo, &path);
                write(&repo, "bumpthis.toml", config);
                repo.git(&["add", "bumpthis.toml"]);
                repo.commit("chore: change the tag format");
                // The new format needs the old version as its baseline, but no new release.
                repo.git(&["tag", alias, pull["merge_commit_sha"].as_str().unwrap()]);
                prepares(&repo, &path, "0.1.1", "CHANGELOG.md");
            }
        }

        #[test]
        fn a_component_moved_with_its_changelog_keeps_its_published_tag() {
            for (before, after, from, to, old_tag, new_tag) in [
                (
                    "[components.api]\npath = 'api'\n",
                    "[components.core]\npath = 'core'\n",
                    "api/",
                    "core/",
                    "api-v0.1.0",
                    "core-v0.1.0",
                ),
                (
                    "",
                    "[components.app]\npath = 'apps/app'\n",
                    "",
                    "apps/app/",
                    "v0.1.0",
                    "app-v0.1.0",
                ),
            ] {
                let repo = configured(&[("bumpthis.toml", before)]);
                change(&repo, &format!("{from}file"), "feat: first release");
                let path = mock_forge(&repo);
                let pull = merge_release(&repo, &path, MergeMethod::MergeCommit);
                publish_only(&repo, &path);

                fs::create_dir_all(repo.0.join(to)).unwrap();
                for file in ["CHANGELOG.md", "package.json", "file"] {
                    repo.git(&["mv", &format!("{from}{file}"), &format!("{to}{file}")]);
                }
                write(&repo, "bumpthis.toml", after);
                repo.git(&["add", "bumpthis.toml"]);
                repo.commit("chore: move the component");
                let merge = pull["merge_commit_sha"].as_str().unwrap();
                repo.git(&["tag", new_tag, merge]);
                change(&repo, &format!("{to}file"), "fix: correct the component");
                let out = release_with(&repo, &path, &[ONLY, "--dry-run"]);
                assert!(out.status.success(), "{out:?}");

                // The former tag still decides whether the version is published.
                repo.git(&["tag", "-d", old_tag]);
                let (message, _) = stopped(&repo, &path);
                assert!(message.contains(&format!("tag {old_tag}")), "{message}");
                repo.git(&["tag", old_tag, merge]);
                prepares(&repo, &path, "0.1.1", &format!("{to}CHANGELOG.md"));
            }
        }

        #[test]
        fn an_unreadable_former_configuration_falls_back_to_the_tags_of_the_release() {
            let repo = configured(&[("bumpthis.toml", "unknown-setting = [")]);
            write(&repo, "CHANGELOG.md", "# 0.1.0 (2026-02-02)\n");
            repo.git(&["add", "CHANGELOG.md"]);
            repo.commit("chore: prepare release for main\n\nBumpthis-Tree: 0123");
            let release_commit = repo.git(&["rev-parse", "HEAD"]);
            write(
                &repo,
                "bumpthis.toml",
                "[components.app]\npath = '.'\n[components.api]\npath = 'api'\n",
            );
            repo.git(&["add", "bumpthis.toml"]);
            repo.commit("fix: repair the configuration");
            let path = mock_forge(&repo);
            forge::release_api(&repo);
            fs::write(repo.0.join("pull-associations"), "{}").unwrap();

            // Tags of another version or component are no evidence for this release.
            repo.git(&["tag", "api-v0.1.0", &release_commit]);
            repo.git(&["tag", "old-10.1.0", &release_commit]);
            for tag in ["api-v0.1.0", "old-10.1.0"] {
                record_release(&repo, tag);
            }
            let (message, help) = stopped(&repo, &path);
            assert!(message.contains("app 0.1.0"), "{message}");
            assert!(message.contains("no tag for this version"), "{message}");
            assert!(!message.contains("app-v0.1.0"), "{message}");
            assert!(help.contains("Rerun the release run"), "{help}");

            repo.git(&["tag", "old-0.1.0", &release_commit]);
            let (message, _) = stopped(&repo, &path);
            assert!(message.contains("tag old-0.1.0"), "{message}");
            assert!(message.contains("there is no GitHub release"), "{message}");

            record_release(&repo, "old-0.1.0");
            let out = release_with(&repo, &path, &[ONLY, "--dry-run"]);
            assert!(out.status.success(), "{out:?}");
        }

        /// A release that someone published by hand for an existing tag.
        fn record_release(repo: &Repo, tag: &str) {
            let id = fs::read_dir(&repo.0)
                .unwrap()
                .filter(|entry| {
                    let name = entry.as_ref().unwrap().file_name();
                    name.to_string_lossy().starts_with("release-")
                })
                .count()
                + 1;
            let record = json!({"id": id, "tag_name": tag, "name": null, "body": null,
                "draft": false, "prerelease": false, "target_commitish": "main"});
            fs::write(repo.0.join(format!("release-{tag}")), record.to_string()).unwrap();
        }

        #[test]
        fn a_copied_repository_continues_after_publishing_a_release_for_the_existing_tag() {
            let (repo, path, _) = merged();
            publish_only(&repo, &path);
            // A fork has the history and tags, but neither releases nor pull requests.
            fs::remove_file(repo.0.join("release-v0.1.0")).unwrap();
            fs::write(repo.0.join("pull-associations"), "{}").unwrap();
            let (message, _) = stopped(&repo, &path);
            assert!(message.contains("there is no GitHub release"), "{message}");

            record_release(&repo, "v0.1.0");
            prepares(&repo, &path, "0.1.1", "CHANGELOG.md");
        }

        #[test]
        fn a_failed_lookup_is_a_forge_error() {
            let (repo, path, _) = merged();
            publish_only(&repo, &path);
            let refs = repo.git(&["show-ref"]);
            fs::write(repo.0.join("fail-release-lookup"), "").unwrap();
            let out = release_with(&repo, &path, &[ONLY, "--json"]);
            assert!(!out.status.success(), "{out:?}");
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(doc["error"]["code"], "release.forge", "{doc}");
            let message = doc["error"]["message"].as_str().unwrap();
            assert!(message.contains("HTTP 500"), "{message}");
            assert_eq!(repo.git(&["show-ref"]), refs);
        }
    }
}
