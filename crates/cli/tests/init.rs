mod support;

use std::fs;
use support::Repo;

#[test]
fn previews_and_creates_loadable_config_from_the_repository_root() {
    for (name, manifest) in [
        ("Cargo.toml", "[package]\nname='demo'\nversion='1.0.0'"),
        ("package.json", r#"{"name":"demo","version":"1.0.0"}"#),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join(name), manifest).unwrap();
        fs::create_dir(repo.0.join("sub")).unwrap();
        let init = repo.run("init", &["--path", "sub"]);
        assert!(init.status.success(), "{init:?}");
        let contents = fs::read_to_string(repo.0.join("bumpthis.toml")).unwrap();
        assert_eq!(String::from_utf8(init.stdout).unwrap(), contents);
        fs::remove_file(repo.0.join(name)).unwrap();
        let components = repo.run("components", &[]);
        assert!(components.status.success(), "{components:?}");
        assert!(String::from_utf8_lossy(&components.stdout).contains("demo"));
    }
}

#[test]
fn imported_config_preserves_tag_selection_and_pre_one_rules() {
    for (name, settings, tags, expected) in [
        (
            ".releaserc",
            "tagFormat: rel-${version}",
            vec!["rel-0.2.0"],
            vec![(".", "0.3.0")],
        ),
        (
            "release-please-config.json",
            r#"{"packages":{"one":{"bump-patch-for-minor-pre-major":true},"two":{}}}"#,
            vec!["one-v0.2.0", "two-v0.4.0"],
            vec![("one", "0.2.1"), ("two", "0.5.0")],
        ),
    ] {
        let repo = Repo::new();
        repo.commit("chore: start");
        for tag in tags {
            repo.git(&["tag", tag]);
        }
        for (dir, _) in &expected {
            fs::create_dir_all(repo.0.join(dir)).unwrap();
            fs::write(repo.0.join(dir).join("file"), "feature").unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("feat: extend");
        fs::write(repo.0.join(name), settings).unwrap();
        let init = repo.run("init", &[]);
        assert!(init.status.success(), "{init:?}");
        fs::remove_file(repo.0.join(name)).unwrap();
        for (component, version) in expected {
            let args = if component == "." {
                vec![]
            } else {
                vec!["--component", component]
            };
            let next = repo.run("next", &args);
            assert!(next.status.success(), "{next:?}");
            assert!(
                String::from_utf8_lossy(&next.stdout).starts_with(version),
                "{next:?}"
            );
        }
    }
}

#[test]
fn omissions_require_acceptance_and_semantic_omissions_block_even_when_accepted() {
    for (source, settings, flags, ok, omissions) in [
        (".releaserc", "dryRun: true", vec![], false, vec!["dryRun"]),
        (
            ".releaserc",
            "dryRun: true",
            vec!["--accept-omissions"],
            true,
            vec!["dryRun"],
        ),
        (
            ".releaserc",
            "dryRun: true\nextends: ./rules.cjs",
            vec!["--accept-omissions"],
            false,
            vec!["dryRun", "extends"],
        ),
        (
            "release-please-config.json",
            r#"{"packages":{"a":{},"b":{"versioning-strategy":"2.0.0"}}}"#,
            vec!["--accept-omissions"],
            false,
            vec!["packages[b].versioning-strategy"],
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join(source), settings).unwrap();
        let init = repo.run("init", &flags);
        assert_eq!(init.status.success(), ok, "{init:?}");
        assert_eq!(repo.0.join("bumpthis.toml").exists(), ok);
        let message = String::from_utf8_lossy(&init.stderr);
        for key in omissions {
            assert!(message.contains(key), "{message}");
        }
    }
}

#[test]
fn replacing_a_native_file_requires_separate_overwrite_consent() {
    for name in ["bumpthis.toml", "bumpthis.yaml", "bumpthis.json"] {
        let repo = Repo::new();
        let path = repo.0.join(name);
        fs::write(&path, "original bytes").unwrap();
        fs::write(
            repo.0.join(".releaserc"),
            "tagFormat: test-${version}\ndryRun: true",
        )
        .unwrap();
        for flags in [&["--accept-omissions"][..], &["--overwrite"]] {
            let init = repo.run("init", flags);
            assert!(!init.status.success(), "{init:?}");
            assert!(
                String::from_utf8_lossy(&init.stdout).contains("test-{version}"),
                "{init:?}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), "original bytes");
        }
        let init = repo.run("init", &["--overwrite", "--accept-omissions"]);
        assert!(init.status.success(), "{init:?}");
        assert_eq!(fs::read(&path).unwrap(), init.stdout);
        let next = repo.run("next", &[]);
        assert!(next.status.success(), "{next:?}");
    }
}

#[test]
fn imports_release_visibility_aliases_and_commit_signoff() {
    for (name, settings, major) in [
        (
            "release-me.yaml",
            "github-release-draft: true\nmajor-tag: true\nsignoff: Bot <bot@example.org>\ncomponents:\n  api: {path: api, github-release-draft: false}",
            true,
        ),
        (
            "release-please-config.json",
            r#"{"draft":true,"signoff":"Bot <bot@example.org>","packages":{"api":{"draft":false}}}"#,
            false,
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join(name), settings).unwrap();
        let init = repo.run("init", &[]);
        assert!(init.status.success(), "{init:?}");
        let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
        assert!(config.draft);
        assert!(!config.components["api"].draft);
        assert_eq!(config.components["api"].major_tag, major);
        assert_eq!(config.signoff.as_deref(), Some("Bot <bot@example.org>"));
    }
}
