use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Repository(PathBuf);

impl Repository {
    fn new() -> Self {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "bumpthis-config-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let repo = Self(path);
        repo.git(&["init", "-q"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "user.name=Tester",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn missing_file_uses_defaults() {
    let repo = Repository::new();
    let preview = bumpthis_config::load_preview(&repo.0).unwrap();
    assert_eq!(preview.config.initial_version.as_str(), "0.1.0");
    assert!(!preview.differs_from_head);
}

#[test]
fn the_three_formats_configure_the_same_release() {
    use bumpthis_core::{Bump, VersionStage, bump, parse};
    for (name, contents) in [
        (
            "bumpthis.toml",
            r#"
initial-version = "2.3.4"
tag-template = "release-{version}"
breaking-as-minor-before-one = false
feature-as-patch-before-one = true
lint-type-policy = "error"
[type-bumps]
docs = "patch"
[components.api]
path = "packages/api"
tag-template = "api/{version}"
"#,
        ),
        (
            "bumpthis.yaml",
            r#"
initial-version: '2.3.4'
tag-template: release-{version}
breaking-as-minor-before-one: false
feature-as-patch-before-one: true
lint-type-policy: error
type-bumps: {docs: patch}
components:
  api:
    path: packages/api
    tag-template: api/{version}
"#,
        ),
        (
            "bumpthis.json",
            r#"{
  "initial-version": "2.3.4",
  "tag-template": "release-{version}",
  "breaking-as-minor-before-one": false,
  "feature-as-patch-before-one": true,
  "lint-type-policy": "error",
  "type-bumps": {"docs": "patch"},
  "components": {"api": {"path": "packages/api", "tag-template": "api/{version}"}}
}"#,
        ),
    ] {
        let repo = Repository::new();
        fs::write(repo.0.join(name), contents).unwrap();
        let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
        assert_eq!(config.initial_version.as_str(), "2.3.4", "{name}");
        assert_eq!(config.tag_template, "release-{version}");
        assert_eq!(config.components["api"].path, PathBuf::from("packages/api"));
        assert_eq!(config.components["api"].tag_template, "api/{version}");
        assert_eq!(
            config.lint_type_policy,
            bumpthis_config::LintTypePolicy::Error
        );
        for (msg, expected) in [
            ("feat!: break", Bump::Major),
            ("feat: add", Bump::Patch),
            ("docs: guide", Bump::Patch),
            ("fix: correct", Bump::Patch),
        ] {
            assert_eq!(
                bump([((), parse(msg))], VersionStage::BelowOne, &config.rules).bump,
                expected
            );
        }
    }
}

#[test]
fn previews_compare_the_working_copy_with_head_and_writes_read_the_target_commit() {
    use bumpthis_config::{load_at_revision, load_preview};
    let repo = Repository::new();
    let path = repo.0.join("bumpthis.json");
    for version in ["1.2.3", "2.0.0"] {
        fs::write(&path, format!(r#"{{"initial-version":"{version}"}}"#)).unwrap();
        let preview = load_preview(&repo.0).unwrap();
        assert_eq!(preview.config.initial_version.as_str(), version);
        assert!(preview.differs_from_head);
        assert!(preview.notice().unwrap().contains("working copy"));
        repo.git(&["add", "bumpthis.json"]);
        repo.git(&["commit", "-qm", "config"]);
        assert!(load_preview(&repo.0).unwrap().notice().is_none());
    }
    let previous = repo.git(&["rev-parse", "HEAD^"]);
    fs::remove_file(&path).unwrap();
    repo.git(&["add", "-u"]);
    let preview = load_preview(&repo.0).unwrap();
    assert_eq!(preview.config.initial_version.as_str(), "0.1.0");
    assert!(preview.differs_from_head);
    fs::write(&path, "{invalid").unwrap();
    for (revision, expected) in [(previous.as_str(), "1.2.3"), ("HEAD", "2.0.0")] {
        assert_eq!(
            load_at_revision(&repo.0, revision)
                .unwrap()
                .initial_version
                .as_str(),
            expected
        );
    }
    let error = load_at_revision(&repo.0, "missing-revision").unwrap_err();
    assert_eq!(error.code, "git.unknown_revision");
    assert_eq!(
        error.location,
        Some(bumpthis_core::Location::Commit("missing-revision".into()))
    );
    assert!(error.suggestion.contains("git rev-parse --verify"));
}

#[test]
fn subdirectory_loads_use_the_repository_root() {
    use bumpthis_config::{load_at_revision, load_preview};

    let repo = Repository::new();
    let nested = repo.0.join("packages/api");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("bumpthis.json"), "invalid").unwrap();
    let config_file = repo.0.join("bumpthis.json");
    fs::write(&config_file, r#"{"initial-version":"3.0.0"}"#).unwrap();
    repo.git(&["add", "bumpthis.json"]);
    repo.git(&["commit", "-qm", "root config"]);

    for (working_version, differs) in [("3.0.0", false), ("4.0.0", true)] {
        fs::write(
            &config_file,
            format!(r#"{{"initial-version":"{working_version}"}}"#),
        )
        .unwrap();
        let preview = load_preview(&nested).unwrap();
        assert_eq!(preview.config.initial_version.as_str(), working_version);
        assert_eq!(preview.differs_from_head, differs);
        assert_eq!(
            load_at_revision(&nested, "HEAD")
                .unwrap()
                .initial_version
                .as_str(),
            "3.0.0"
        );
    }
}

#[test]
fn errors_identify_the_file_and_the_invalid_setting() {
    for (name, contents, diagnostic, suggestion) in [
        (
            "bumpthis.toml",
            "breaking-as-minor-before-one = 'yes'",
            "breaking-as-minor-before-one",
            "value",
        ),
        (
            "bumpthis.yaml",
            "breaking-as-minor-before-one: []",
            "breaking-as-minor-before-one",
            "value",
        ),
        (
            "bumpthis.json",
            r#"{"breaking-as-minor-before-one":"yes"}"#,
            "breaking-as-minor-before-one",
            "value",
        ),
        (
            "bumpthis.json",
            r#"{"lint-type-policy":"fatal"}"#,
            "lint-type-policy",
            "value",
        ),
        (
            "bumpthis.json",
            r#"{"components":{"api":{"path":7}}}"#,
            "components.api.path",
            "value",
        ),
        ("bumpthis.json", "{} {}", "trailing characters", "syntax"),
        (
            "bumpthis.toml",
            "tag-templte = 'v{version}'",
            "tag-templte",
            "field",
        ),
        (
            "bumpthis.yaml",
            "components: {api: {pth: pkg}}",
            "pth",
            "field",
        ),
        (
            "bumpthis.json",
            r#"{"components":{"api":{"tag-tmpl":"bad"}}}"#,
            "tag-tmpl",
            "field",
        ),
        (
            "bumpthis.toml",
            "initial-version = 'v1'",
            "initial-version",
            "0.1.0",
        ),
        (
            "bumpthis.yaml",
            "type-bumps: {docs: small}",
            "type-bumps.docs",
            "patch",
        ),
        (
            "bumpthis.json",
            r#"{"tag-template":"latest"}"#,
            "tag-template",
            "{version}",
        ),
        (
            "bumpthis.toml",
            "[components.api]\npath='../api'",
            "components.api.path",
            "relative",
        ),
        (
            "bumpthis.toml",
            "[components.api]\ntag-template='v{version}'\n[components.ui]\ntag-template='v{version}'",
            "colliding tag namespaces",
            "distinct tag prefixes",
        ),
    ] {
        let repo = Repository::new();
        fs::write(repo.0.join(name), contents).unwrap();
        repo.git(&["add", name]);
        repo.git(&["commit", "-qm", "config"]);
        for error in [
            bumpthis_config::load_preview(&repo.0).unwrap_err(),
            bumpthis_config::load_at_revision(&repo.0, "HEAD").unwrap_err(),
        ] {
            assert_eq!(
                error.location,
                Some(bumpthis_core::Location::File(name.into()))
            );
            assert!(error.suggestion.contains(suggestion), "{error}");
            let message = error.to_string();
            assert!(
                message.contains(name) && message.contains(diagnostic),
                "{message}"
            );
        }
    }
}

#[test]
fn multiple_files_are_named_even_when_their_contents_are_invalid() {
    let names = ["bumpthis.toml", "bumpthis.yaml", "bumpthis.json"];
    for files in [&names[0..2], &names[1..3], &names[..]] {
        let repo = Repository::new();
        for name in files {
            fs::write(repo.0.join(name), "invalid").unwrap();
        }
        repo.git(&["add", "."]);
        repo.git(&["commit", "-qm", "config"]);
        for error in [
            bumpthis_config::load_preview(&repo.0).unwrap_err(),
            bumpthis_config::load_at_revision(&repo.0, "HEAD").unwrap_err(),
        ] {
            assert_eq!(error.code, "config.multiple_files");
            assert!(error.suggestion.contains("one configuration file"));
            let message = error.to_string();
            assert!(files.iter().all(|name| message.contains(name)), "{message}");
        }
    }
}

#[test]
fn renaming_a_config_or_changing_only_its_bytes_marks_the_preview() {
    let repo = Repository::new();
    for (name, contents) in [
        ("bumpthis.yaml", "{}"),
        ("bumpthis.json", "{}"),
        ("bumpthis.json", "{}\n"),
    ] {
        fs::write(repo.0.join(name), contents).unwrap();
        assert!(
            bumpthis_config::load_preview(&repo.0)
                .unwrap()
                .differs_from_head
        );
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "config"]);
        fs::remove_file(repo.0.join(name)).unwrap();
    }
}

#[test]
fn omitted_settings_inherit_the_documented_defaults() {
    use bumpthis_config::{LintTypePolicy, load_at_revision};
    let repo = Repository::new();
    repo.git(&["commit", "--allow-empty", "-qm", "initial"]);
    let defaults = load_at_revision(&repo.0, "HEAD").unwrap();
    assert_eq!(defaults.initial_version.as_str(), "0.1.0");
    assert_eq!(defaults.tag_template, "v{version}");
    assert!(defaults.components.is_empty());
    assert_eq!(defaults.lint_type_policy, LintTypePolicy::Warn);
    assert!(defaults.rules.breaking_as_minor_before_one);
    assert!(!defaults.rules.feature_as_patch_before_one);

    fs::write(repo.0.join("bumpthis.toml"), "[components.api]").unwrap();
    let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
    assert_eq!(config.components["api"].path, PathBuf::from("api"));
    assert_eq!(
        config.components["api"].tag_template,
        "{component}-v{version}"
    );
}
