#[path = "loading/import_strategies.rs"]
mod import_strategies;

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
fn dependency_update_exclusions_match_repository_relative_globs_in_native_formats() {
    let repo = Repository::new();
    for (name, config) in [
        (
            "bumpthis.toml",
            "[dependency-updates]\nexclude = ['starters/*/package.json', '**/examples/{Cargo.toml,pyproject.toml}']",
        ),
        (
            "bumpthis.yaml",
            "dependency-updates:\n  exclude: ['starters/*/package.json', '**/examples/{Cargo.toml,pyproject.toml}']",
        ),
        (
            "bumpthis.json",
            r#"{"dependency-updates":{"exclude":["starters/*/package.json","**/examples/{Cargo.toml,pyproject.toml}"]}}"#,
        ),
    ] {
        let path = repo.0.join(name);
        fs::write(&path, config).unwrap();
        let exclusions = bumpthis_config::load_preview(&repo.0)
            .unwrap()
            .config
            .dependency_update_exclusions;
        assert_eq!(
            exclusions.matching("starters/default/package.json"),
            Some("starters/*/package.json")
        );
        assert_eq!(exclusions.matching("starters/a/b/package.json"), None);
        assert_eq!(
            exclusions.matching("other/starters/default/package.json"),
            None
        );
        for path in ["examples/Cargo.toml", "docs/nested/examples/pyproject.toml"] {
            assert!(exclusions.matching(path).is_some(), "{path}");
        }
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn invalid_dependency_update_exclusion_reports_the_setting_and_glob() {
    let repo = Repository::new();
    for pattern in ["starters/[abc/package.json", "/package.json", ""] {
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("[dependency-updates]\nexclude = ['{pattern}']"),
        )
        .unwrap();
        let error = bumpthis_config::load_preview(&repo.0).unwrap_err();
        assert_eq!(error.code, "config.invalid_setting");
        assert!(
            error.message.contains("dependency-updates.exclude")
                && error.message.contains(&format!("{pattern:?}")),
            "{error:?}"
        );
        assert!(error.to_string().contains("bumpthis.toml"), "{error:?}");
    }
}

#[test]
fn calendar_patterns_inherit_by_scheme_and_compare_effective_defaults() {
    let repo = Repository::new();
    let path = repo.0.join("bumpthis.toml");
    fs::write(
        &path,
        r#"
version-scheme = "calver"
calver-pattern = "YY.0M"
[linked-groups]
calendar = ["api", "web"]
[components.api]
[components.web]
calver-pattern = "YY.0M"
[components.sdk]
version-scheme = "semver"
[components.cli]
calver-pattern = "YYYY.0W"
"#,
    )
    .unwrap();
    let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
    assert_eq!(config.components["api"].calver_pattern.to_string(), "YY.0M");
    assert_eq!(
        config.components["cli"].calver_pattern.to_string(),
        "YYYY.0W"
    );
    let sdk = &config.components["sdk"];
    assert!(
        config
            .release_scheme(Some(sdk))
            .parse_stable("26.04")
            .is_none()
    );
    fs::write(
        &path,
        r#"
version-scheme = "calver"
[version-families]
calendar = ["api", "web"]
[components.api]
[components.web]
calver-pattern = "YYYY.M.MICRO"
"#,
    )
    .unwrap();
    assert!(bumpthis_config::load_preview(&repo.0).is_ok());
    let config = fs::read_to_string(&path)
        .unwrap()
        .replace("YYYY.M.MICRO", "YY.0M");
    fs::write(&path, config).unwrap();
    let err = bumpthis_config::load_preview(&repo.0).err().unwrap();
    assert_eq!(err.code, "config.invalid_linked_group");
}

#[test]
fn calendar_pattern_errors_name_the_setting_and_pattern() {
    let repo = Repository::new();
    for (scheme, pattern, reason) in [
        (
            "calver",
            "YYYY.D.W",
            "month with optional day or an ISO week",
        ),
        ("semver", "YY.0M", "requires version-scheme"),
    ] {
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!(
                "[components.api]\nversion-scheme = '{scheme}'\ncalver-pattern = '{pattern}'\n"
            ),
        )
        .unwrap();
        let err = bumpthis_config::load_preview(&repo.0).err().unwrap();
        assert_eq!(err.code, "config.invalid_calver_pattern");
        assert!(
            err.message.contains("components.api.calver-pattern"),
            "{err:?}"
        );
        assert!(
            err.message.contains(pattern) && err.message.contains(reason),
            "{err:?}"
        );
    }
}

#[test]
fn the_three_formats_configure_the_same_release() {
    use bumpthis_core::{Bump, VersionStage, bump, parse};
    for (name, contents) in [
        (
            "bumpthis.toml",
            r#"
"$schema" = "offline"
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
$schema: offline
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
  "$schema": "offline",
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
            "notifications = { Release = 'slack' }",
            "notifications: invalid target name 'Release'",
            "lowercase ASCII",
        ),
        (
            "bumpthis.yaml",
            "notifications: {chat-room: discord}",
            "notifications: invalid target name 'chat-room'",
            "lowercase ASCII",
        ),
        (
            "bumpthis.json",
            r#"{"notifications":{"":"matrix"}}"#,
            "notifications: invalid target name ''",
            "lowercase ASCII",
        ),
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
        (
            "bumpthis.toml",
            "[components.api]\ntag-template='r/v{version}'\n[components.python]\nversion-scheme='pep440'\ntag-template='r/{version}'",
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

#[test]
fn closing_released_issues_tells_an_explicit_choice_from_the_default() {
    let repo = Repository::new();
    for (config, expected) in [
        ("", None),
        ("close-released-issues = true", Some(true)),
        ("close-released-issues = false", Some(false)),
    ] {
        fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
        let loaded = bumpthis_config::load_preview(&repo.0).unwrap().config;
        assert_eq!(loaded.close_released_issues, expected, "{config}");
    }
}

#[test]
fn detects_the_root_package_in_the_selected_tree() {
    for (manifest, original, changed) in [
        (
            "Cargo.toml",
            "[package]\nname='tool'\nversion='1.0.0'\n",
            "[package]\nname='other'\nversion='2.0.0'\n",
        ),
        (
            "package.json",
            r#"{"name":"tool","version":"1.0.0"}"#,
            r#"{"name":"other","version":"2.0.0"}"#,
        ),
        (
            "pyproject.toml",
            "[project]\nname='tool'\nversion='1.0.0'\n",
            "[project]\nname='other'\nversion='2.0.0'\n",
        ),
    ] {
        let repo = Repository::new();
        fs::write(repo.0.join(manifest), original).unwrap();
        repo.git(&["add", "."]);
        repo.git(&["commit", "-qm", "chore: set up project"]);
        fs::write(repo.0.join(manifest), changed).unwrap();
        let working = bumpthis_config::load_preview(&repo.0).unwrap();
        assert!(
            working.config.components.contains_key("other"),
            "{manifest}"
        );
        assert!(working.differs_from_head);
        let committed = bumpthis_config::load_at_revision(&repo.0, "HEAD").unwrap();
        assert!(committed.components.contains_key("tool"));
    }
}

#[test]
fn discovers_only_declared_members_and_static_python_projects() {
    for (workspace, contents) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers=['pkgs/*']\nexclude=['pkgs/vendor']\n[workspace.package]\nversion='3.1.0'\n",
        ),
        (
            "package.json",
            r#"{"workspaces":{"packages":["pkgs/*","!pkgs/vendor"]}}"#,
        ),
        (
            "pnpm-workspace.yaml",
            "packages:\n  - 'pkgs/*'\n  - '!pkgs/vendor'\n",
        ),
    ] {
        let repo = Repository::new();
        fs::write(repo.0.join(workspace), contents).unwrap();
        for (dir, filename, content) in [
            (
                "pkgs/py",
                "pyproject.toml",
                "[project]\nname='py'\nversion='1.2.0'",
            ),
            ("pkgs/vendor", "package.json", "bad json"),
            ("examples/demo", "Cargo.toml", "bad toml"),
            ("pkgs/demo/examples", "package.json", "bad json"),
            (
                "pkgs/dynamic",
                "pyproject.toml",
                "[project]\nname='dyn'\ndynamic=['version']",
            ),
        ] {
            fs::create_dir_all(repo.0.join(dir)).unwrap();
            fs::write(repo.0.join(dir).join(filename), content).unwrap();
        }
        let (filename, package) = if workspace == "Cargo.toml" {
            (
                "Cargo.toml",
                "[package]\nname='demo'\nversion.workspace=true",
            )
        } else {
            ("package.json", r#"{"name":"demo","version":"2.1.0"}"#)
        };
        fs::write(repo.0.join("pkgs/demo").join(filename), package).unwrap();
        repo.git(&["add", "."]);
        repo.git(&["commit", "-qm", "chore: configure workspace"]);
        let preview = bumpthis_config::load_preview(&repo.0).unwrap();
        assert!(!preview.differs_from_head);
        fs::remove_dir_all(repo.0.join("pkgs")).unwrap();
        for config in [
            preview.config,
            bumpthis_config::load_at_revision(&repo.0, "HEAD").unwrap(),
        ] {
            assert_eq!(
                config
                    .components
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                ["demo", "py"],
                "{workspace}"
            );
            assert_eq!(config.components["demo"].path, PathBuf::from("pkgs/demo"));
        }
        assert!(
            bumpthis_config::load_preview(&repo.0)
                .unwrap()
                .differs_from_head
        );
    }
}

#[test]
fn the_unqualified_tag_family_belongs_to_the_root_or_sole_package() {
    let repo = Repository::new();
    fs::create_dir(repo.0.join("child")).unwrap();
    fs::write(
        repo.0.join("package.json"),
        r#"{"name":"root","private":true,"workspaces":["child"]}"#,
    )
    .unwrap();
    fs::write(
        repo.0.join("child/package.json"),
        r#"{"name":"@scope/child","version":"0.4.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "chore: configure workspace"]);
    repo.git(&["tag", "v2.0.0"]);
    let first = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["commit", "--allow-empty", "-qm", "chore: release"]);
    repo.git(&["tag", "@scope/child@1.2.3"]);
    for (revision, expected) in [
        (first.as_str(), "{component}-v{version}"),
        ("HEAD", "{component}@{version}"),
    ] {
        let config = bumpthis_config::load_at_revision(&repo.0.join("child"), revision).unwrap();
        assert_eq!(config.components["root"].tag_template, "v{version}");
        assert_eq!(config.components["@scope/child"].tag_template, expected);
    }
}

#[cfg(unix)]
#[test]
fn a_working_copy_member_cannot_follow_a_replaced_directory() {
    let repo = Repository::new();
    let other = Repository::new();
    fs::write(repo.0.join("pnpm-workspace.yaml"), "packages: ['member']").unwrap();
    fs::create_dir(repo.0.join("member")).unwrap();
    fs::write(
        repo.0.join("member/package.json"),
        r#"{"name":"inside","version":"1.0.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "chore: set up workspace"]);
    fs::remove_dir_all(repo.0.join("member")).unwrap();
    fs::write(
        other.0.join("package.json"),
        r#"{"name":"outside","version":"1.0.0"}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(&other.0, repo.0.join("member")).unwrap();
    let error = bumpthis_config::load_preview(&repo.0).unwrap_err();
    assert_eq!(error.code, "config.discovery_failed");
}

#[test]
fn npm_workspace_braces_select_only_the_named_directories() {
    for (manifest, declaration) in [
        ("package.json", r#"{"workspaces":["{apps,libs}/[ab]*"]}"#),
        ("pnpm-workspace.yaml", "packages: ['{apps,libs}/[ab]*']"),
    ] {
        let repo = Repository::new();
        fs::write(repo.0.join(manifest), declaration).unwrap();
        for (dir, name) in [
            ("apps/api", "one"),
            ("libs/base", "two"),
            ("libs/tool", "three"),
            ("vendor/api", "four"),
        ] {
            fs::create_dir_all(repo.0.join(dir)).unwrap();
            fs::write(
                repo.0.join(dir).join("package.json"),
                format!(r#"{{"name":"{name}","version":"1.0.0"}}"#),
            )
            .unwrap();
        }
        let preview = bumpthis_config::load_preview(&repo.0).unwrap();
        assert_eq!(
            preview
                .config
                .components
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["one", "two"]
        );
    }
}

#[test]
fn init_rechecks_the_destination_before_publishing_the_preview() {
    for (before, changed_name) in [
        (None, "bumpthis.toml"),
        (None, "bumpthis.json"),
        (Some("first"), "bumpthis.toml"),
        (Some("first"), "bumpthis.yaml"),
    ] {
        let repo = Repository::new();
        let destination = repo.0.join("bumpthis.toml");
        if let Some(contents) = before {
            fs::write(&destination, contents).unwrap();
        }
        let plan = bumpthis_config::init::InitPlan::prepare(&repo.0, None).unwrap();
        let changed = repo.0.join(changed_name);
        fs::write(&changed, "concurrent edit").unwrap();
        assert_eq!(plan.write().unwrap_err().code, "config.destination_changed");
        assert_eq!(fs::read_to_string(changed).unwrap(), "concurrent edit");
        if changed_name != "bumpthis.toml" {
            assert_eq!(fs::read_to_string(destination).ok().as_deref(), before);
        }
    }
}

#[cfg(unix)]
#[test]
fn init_refuses_a_symbolic_link_before_or_after_preview() {
    use bumpthis_config::init::InitPlan;
    for exists in [false, true] {
        let repo = Repository::new();
        let path = repo.0.join("bumpthis.toml");
        let target = repo.0.join("other-file");
        fs::write(&target, "keep").unwrap();
        if exists {
            fs::write(&path, "keep").unwrap();
        }
        let plan = InitPlan::prepare(&repo.0, None).unwrap();
        if exists {
            fs::remove_file(&path).unwrap();
        }
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(plan.write().is_err());
        assert!(InitPlan::prepare(&repo.0, None).is_err());
        assert!(path.is_symlink());
        assert_eq!(fs::read_to_string(target).unwrap(), "keep");
    }
}

#[test]
fn helm_fields_follow_independent_component_releases() {
    use bumpthis_core::ReleaseVersion;
    use std::collections::BTreeMap;
    let repo = Repository::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        r#"
[components.chart]
[components.api]
[[version-files]]
path = "Chart.yaml"
updater = "yaml"
key = "$.version"
component = "chart"
[[version-files]]
path = "Chart.yaml"
updater = "helm-app-version"
component = "api"
"#,
    )
    .unwrap();
    fs::write(
        repo.0.join("Chart.yaml"),
        "version: 0.1.0\nappVersion: '1.2.3' # image\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "fixture"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let config = bumpthis_config::load_at_revision(&repo.0, &head).unwrap();
    let versions = [
        ("chart".into(), ReleaseVersion::parse("0.1.1").unwrap()),
        ("api".into(), ReleaseVersion::parse("2.0.0-rc.1").unwrap()),
    ]
    .into();
    let mut edits = BTreeMap::new();
    bumpthis_config::version_files::plan_component_version_files(
        &repo.0,
        &head,
        &config,
        &versions,
        &mut BTreeMap::new(),
        &mut edits,
    )
    .unwrap();
    assert_eq!(
        edits["Chart.yaml"],
        "version: 0.1.1\nappVersion: '2.0.0-rc.1' # image\n"
    );
}

fn ecosystem_fixture(path: &str, updater: &str, key: Option<&str>, before: &str, after: &str) {
    use std::collections::BTreeMap;
    let repo = Repository::new();
    fs::write(repo.0.join(path), before).unwrap();
    repo.git(&["add", "."]);
    let head = {
        repo.git(&["commit", "-qm", "fixture"]);
        repo.git(&["rev-parse", "HEAD"])
    };
    let file = serde_json::from_value(serde_json::json!({"path":path,"updater":updater,"key":key}))
        .unwrap();
    let mut edits = BTreeMap::new();
    bumpthis_config::version_files::plan_version_files(
        &repo.0,
        &head,
        &[(
            path.into(),
            bumpthis_core::StableVersion::parse("2.3.4").unwrap(),
        )]
        .into(),
        &[(path.into(), vec![file])].into(),
        &mut BTreeMap::new(),
        &mut edits,
    )
    .unwrap();
    assert_eq!(
        edits.get(path).map(String::as_str).unwrap_or(before),
        after,
        "{path}"
    );
}

#[test]
fn ecosystem_source_files() {
    ecosystem_fixture(
        "version.go",
        "go",
        Some("Version"),
        "const Version string = \"1.0.0\" // current\r\n",
        "const Version string = \"2.3.4\" // current\r\n",
    );
    ecosystem_fixture(
        "__init__.py",
        "python",
        None,
        "__version__ = '1.0rc1'\n",
        "__version__ = '2.3.4'\n",
    );
    ecosystem_fixture(
        "setup.py",
        "python",
        None,
        "setup(name='p', version='1.0.0')\n",
        "setup(name='p', version='2.3.4')\n",
    );
    ecosystem_fixture(
        "setup.cfg",
        "python",
        None,
        "[metadata]\n# release\nversion = 1.0.0\n",
        "[metadata]\n# release\nversion = 2.3.4\n",
    );
    ecosystem_fixture(
        "version.rb",
        "ruby",
        None,
        "  VERSION = '1.0.0'.freeze\n",
        "  VERSION = '2.3.4'.freeze\n",
    );
    ecosystem_fixture(
        "Gemfile.lock",
        "gemfile-lock",
        Some("sample"),
        "PATH\n  specs:\n    sample (1.2.0.pre.rc.1-java)\n      other (1.0.0)\n",
        "PATH\n  specs:\n    sample (2.3.4-java)\n      other (1.0.0)\n",
    );
}

#[test]
fn ecosystem_package_files() {
    ecosystem_fixture(
        "mix.exs",
        "elixir",
        None,
        "def project do\n  [app: :a, deps: [[version: \"8.0.0\"]], version: \"1.0.0\"]\nend",
        "def project do\n  [app: :a, deps: [[version: \"8.0.0\"]], version: \"2.3.4\"]\nend",
    );
    ecosystem_fixture(
        "dune-project",
        "ocaml",
        None,
        "(version 1.2~beta1)\n",
        "(version 2.3.4)\n",
    );
    ecosystem_fixture(
        "a.opam",
        "ocaml",
        None,
        "version: \"1.0.0\"\n",
        "version: \"2.3.4\"\n",
    );
    ecosystem_fixture(
        "DESCRIPTION",
        "r",
        None,
        "Package: demo\nVersion: 1.0.0.9000\n",
        "Package: demo\nVersion: 2.3.4\n",
    );
    ecosystem_fixture(
        "MODULE.bazel",
        "bazel",
        None,
        "module(name='a', # version='8.0.0'\n version='1.0.0')\nbazel_dep(version='1.0.0')",
        "module(name='a', # version='8.0.0'\n version='2.3.4')\nbazel_dep(version='1.0.0')",
    );
    ecosystem_fixture(
        "versions.tf",
        "terraform-module",
        None,
        "module_name = \"blueprints/a/v1.0.0\"\n",
        "module_name = \"blueprints/a/v2.3.4\"\n",
    );
    ecosystem_fixture(
        "blueprint.yaml",
        "krm-blueprint",
        None,
        "metadata:\n  annotations:\n    cnrm.cloud.google.com/blueprint: cnrm/demo/v1.0.0\nimage: registry.example/cnrm/tool/v1.0.0:prod",
        "metadata:\n  annotations:\n    cnrm.cloud.google.com/blueprint: cnrm/demo/v2.3.4\nimage: registry.example/cnrm/tool/v1.0.0:prod",
    );
    ecosystem_fixture(
        "pubspec.yaml",
        "dart",
        None,
        "version: '1.0.0+9' # build\n",
        "version: '2.3.4+10' # build\n",
    );
    ecosystem_fixture(
        "app.json",
        "expo",
        Some("~54.0.0"),
        r#"{"expo":{"version":"1.0.0","android":{"versionCode":321},"ios":{"buildNumber":"1"}}}"#,
        r#"{"expo":{"version":"2.3.4","android":{"versionCode":540020304},"ios":{"buildNumber":"2.3.4"}}}"#,
    );
    ecosystem_fixture(
        "sfdx-project.json",
        "sfdx",
        None,
        r#"{"packageDirectories":[{"default":false,"versionNumber":"1.0.0.5"},{"versionNumber":"1.0.0.NEXT","default":true}]}"#,
        r#"{"packageDirectories":[{"default":false,"versionNumber":"1.0.0.5"},{"versionNumber":"2.3.4.NEXT","default":true}]}"#,
    );
}

#[test]
fn release_me_maps_comment_mention_and_prerelease_labels() {
    let repo = Repository::new();
    fs::write(
        repo.0.join("release-me.yaml"),
        "comment-mention: '@ship'\nlabels:\n  prerelease: {beta: preview, rc: false}\n",
    )
    .unwrap();
    let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
    assert_eq!(config.comment_mention, "@ship");
    assert_eq!(config.prerelease_labels["beta"], "preview");
    assert_eq!(config.prerelease_labels["alpha"], "release: alpha");
    assert!(!config.prerelease_labels.contains_key("rc"));
}

#[test]
fn ecosystem_presets_discover_and_import() {
    for (kind, path, source, after, updater, selector) in [
        (
            "php",
            "composer.json",
            r#"{ "name": "vendor/widget", "version":"1.0.0" }"#,
            r#"{ "name": "vendor/widget", "version":"2.3.4" }"#,
            "json",
            "$.version",
        ),
        (
            "maven",
            "pom.xml",
            r#"<project xmlns="http://maven.apache.org/POM/4.0.0"><parent><version>8</version></parent><artifactId>widget</artifactId><version>1.0.0</version></project>"#,
            r#"<project xmlns="http://maven.apache.org/POM/4.0.0"><parent><version>8</version></parent><artifactId>widget</artifactId><version>2.3.4</version></project>"#,
            "xml",
            "/*[local-name()='project']/*[local-name()='version'] | /*[local-name()='project' and not(*[local-name()='version'])]/*[local-name()='parent']/*[local-name()='version']",
        ),
        (
            "helm",
            "Chart.yaml",
            "name: widget\nversion: 1.0.0 # chart\nappVersion: 1.0.0\n",
            "name: widget\nversion: 2.3.4 # chart\nappVersion: 1.0.0\n",
            "yaml",
            "$.version",
        ),
    ] {
        let repo = Repository::new();
        fs::write(repo.0.join(path), source).unwrap();
        let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
        assert_eq!(config.components.len(), 1, "{path}");
        fs::write(
            repo.0.join("release-please-config.json"),
            serde_json::json!({"release-type":kind}).to_string(),
        )
        .unwrap();
        let imported = bumpthis_config::load_preview(&repo.0).unwrap().config;
        if kind == "maven" {
            let [file] = config.version_files.as_slice() else {
                panic!("expected one automatic Maven selector");
            };
            assert_eq!(file.path, path);
            assert_eq!(file.updater, bumpthis_config::Updater::Xml);
            assert_eq!(
                file.key.as_deref(),
                Some("/*[local-name()='project']/*[local-name()='version']")
            );
        } else {
            assert_eq!(imported.version_files, config.version_files);
        }
        assert_eq!(imported.version_files[0].key.as_deref(), Some(selector));
        ecosystem_fixture(path, updater, Some(selector), source, after);
    }
}

#[test]
fn ecosystem_release_me_files_preserve_keys_and_paths() {
    let repo = Repository::new();
    fs::write(repo.0.join("release-me.yaml"),"files:\n  - {path: chart/Chart.yaml, updater: helm}\ncomponents:\n  chart:\n    path: chart\n  cli:\n    path: cmd\n    files:\n      - {path: cmd/version.go, updater: go, key: BuildVersion}\n").unwrap();
    let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
    assert!(
        config
            .version_files
            .iter()
            .any(|f| f.path == "chart/Chart.yaml"
                && f.updater == bumpthis_config::Updater::Yaml
                && f.key.as_deref() == Some("$.version"))
    );
    assert!(
        config
            .version_files
            .iter()
            .any(|f| f.path == "cmd/version.go"
                && f.updater == bumpthis_config::Updater::Go
                && f.key.as_deref() == Some("BuildVersion"))
    );
}

#[test]
fn ecosystem_ambiguous_source_fails_before_edits() {
    let repo = Repository::new();
    fs::write(
        repo.0.join("version.py"),
        "__version__ = '1.0.0'\n__version__ = '1.1.0'\n",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "fixture"]);
    let path = "version.py";
    let target = bumpthis_core::StableVersion::parse("2.3.4").unwrap();
    let file = bumpthis_config::VersionFile {
        component: None,
        path: path.into(),
        updater: bumpthis_config::Updater::Python,
        key: None,
    };
    let mut edits = Default::default();
    let result = bumpthis_config::version_files::plan_version_files(
        &repo.0,
        "HEAD",
        &[(path.into(), target)].into(),
        &[(path.into(), vec![file])].into(),
        &mut Default::default(),
        &mut edits,
    );
    assert!(result.unwrap_err().message.contains("Ambiguous"));
    assert!(edits.is_empty());
}

#[test]
fn ecosystem_detection_pairs_mobile_and_go_manifests() {
    for (files, name, path, key) in [
        (
            vec![
                (
                    "app.json",
                    r#"{"expo":{"slug":"store-app","version":"1.0.0"}}"#,
                ),
                (
                    "package.json",
                    r#"{"name":"mobile","devDependencies":{"expo":"~54.0.0"}}"#,
                ),
            ],
            "mobile",
            "app.json",
            Some("~54.0.0"),
        ),
        (
            vec![(
                "sfdx-project.json",
                r#"{"packageDirectories":[{"package":"widgets","default":true,"versionNumber":"1.0.0.NEXT"}]}"#,
            )],
            "widgets",
            "sfdx-project.json",
            None,
        ),
        (
            vec![
                ("go.mod", "module example.com/cli\n"),
                ("version.go", "package cli\nconst Version = \"1.0.0\"\n"),
            ],
            "example.com/cli",
            "version.go",
            Some("Version"),
        ),
    ] {
        let repo = Repository::new();
        for (file, source) in files {
            fs::write(repo.0.join(file), source).unwrap();
        }
        let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
        assert!(config.components.contains_key(name), "{name}");
        repo.git(&["add", "."]);
        repo.git(&["commit", "-qm", "fixture"]);
        let targets =
            bumpthis_config::version_files::version_files_at_revision(&repo.0, "HEAD").unwrap();
        assert_eq!(targets[path][0].key.as_deref(), key);
    }
}

#[test]
fn discovers_an_inherited_maven_version_without_an_automatic_write() {
    let source = "<project><parent><version>1.0.0</version></parent><artifactId>child</artifactId><dependencies><dependency><version>1.0.0</version></dependency></dependencies></project>";
    let repo = Repository::new();
    fs::write(repo.0.join("pom.xml"), source).unwrap();
    let config = bumpthis_config::load_preview(&repo.0).unwrap().config;
    assert!(config.detection.iter().any(|e| e.contains("version 1.0.0")));
    repo.git(&["add", "pom.xml"]);
    repo.git(&["commit", "-qm", "fixture"]);
    let files = bumpthis_config::version_files::version_files_at_revision(&repo.0, "HEAD").unwrap();
    assert!(!files.contains_key("pom.xml"));
}

#[test]
fn native_php_uses_a_tracked_version_file_for_an_unversioned_package() {
    let repo = Repository::new();
    fs::write(
        repo.0.join("composer.json"),
        r#"{"name":"vendor/lib","require":{}}"#,
    )
    .unwrap();
    repo.git(&["add", "composer.json"]);
    repo.git(&["commit", "-qm", "add package"]);
    fs::write(repo.0.join("VERSION"), "1.0.0\n").unwrap();
    assert!(
        bumpthis_config::load_preview(&repo.0)
            .unwrap()
            .config
            .version_files
            .is_empty()
    );
    repo.git(&["add", "VERSION"]);
    repo.git(&["commit", "-qm", "track version"]);
    for config in [
        bumpthis_config::load_preview(&repo.0).unwrap().config,
        bumpthis_config::load_at_revision(&repo.0, "HEAD").unwrap(),
    ] {
        assert!(config.components.contains_key("vendor/lib"));
        let [file] = config.version_files.as_slice() else {
            panic!("expected exactly one version file")
        };
        assert_eq!(file.path, "VERSION");
        assert_eq!(file.updater, bumpthis_config::Updater::Plain);
    }
}

#[test]
fn init_links_the_latest_release_schema_in_each_format() {
    let url = "https://github.com/kirchDev/bumpthis/releases/latest/download/bumpthis.schema.json";
    for (name, directive) in [
        ("bumpthis.toml", "#:schema "),
        ("bumpthis.yaml", "# yaml-language-server: $schema="),
        ("bumpthis.json", ""),
    ] {
        let repo = Repository::new();
        fs::write(repo.0.join(name), "").unwrap();
        let plan = bumpthis_config::init::InitPlan::prepare(&repo.0, None).unwrap();
        if directive.is_empty() {
            let config: serde_json::Value = serde_json::from_str(&plan.contents).unwrap();
            assert_eq!(config["$schema"], url);
        } else {
            assert_eq!(
                plan.contents.lines().next().unwrap(),
                format!("{directive}{url}")
            );
        }
        plan.write().unwrap();
        bumpthis_config::load_preview(&repo.0).unwrap();
    }
}

#[test]
fn schema_reference_requires_a_string() {
    for (name, contents) in [
        ("bumpthis.toml", "\"$schema\" = false"),
        ("bumpthis.yaml", "$schema: false"),
        ("bumpthis.json", r#"{"$schema":false}"#),
    ] {
        let repo = Repository::new();
        fs::write(repo.0.join(name), contents).unwrap();
        assert!(bumpthis_config::load_preview(&repo.0).is_err(), "{name}");
    }
}

#[test]
fn plain_attachments_cannot_shadow_generated_evidence() {
    let repo = Repository::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        r#"
[attachments]
"." = ["tool.sigstore.json"]
[verification.artifacts]
"." = ["tool"]
"#,
    )
    .unwrap();
    let err = bumpthis_config::load_preview(&repo.0).err().unwrap();
    assert!(err.message.contains("attachments"));
}

#[test]
fn repository_plugin_uses_the_configuration_revision() {
    let repo = Repository::new();
    fs::create_dir(repo.0.join("tools")).unwrap();
    let file = repo.0.join("tools/program");
    fs::write(&file, b"abc").unwrap();
    fs::write(repo.0.join("bumpthis.toml"),"[plugins.example]\nkind='registry'\npath='tools/program'\nsha256='ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'").unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "feat: plugins"]);
    fs::write(file, b"other").unwrap();
    let config = bumpthis_config::load_at_revision(&repo.0, "HEAD").unwrap();
    assert_eq!(
        config.plugins["example"]
            .verified_bytes("example", &repo.0, Some("HEAD"))
            .unwrap(),
        b"abc"
    );
}

#[test]
fn rejects_a_plugin_edit_that_reads_back_as_the_wrong_version() {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;

    let repo = Repository::new();
    // Return the old version on every read, even after supplying replacement content.
    let read = r#"{"protocol":1,"output":{"version":"1.0.0"}}"#;
    let update = r#"{"protocol":1,"output":{"content":"unchanged"}}"#;
    let wasm = wat::parse_str(format!(
        r#"(module
        (memory (export "memory") 1)
        (func (export "alloc") (param i32) (result i32) i32.const 0)
        (data (i32.const 1024) {read:?})
        (data (i32.const 2048) {update:?})
        (func (export "run") (param i32 i32) (result i64)
          ;; The update request includes current_version and new_version.
          local.get 1 i32.const 110 i32.gt_u
          if (result i64) i64.const {updated} else i64.const {version} end))"#,
        updated = (2048u64 << 32) + update.len() as u64,
        version = (1024u64 << 32) + read.len() as u64
    ))
    .unwrap();
    let pin = hex::encode(Sha256::digest(&wasm));
    fs::write(repo.0.join("wrong.wasm"), wasm).unwrap();
    fs::write(repo.0.join("EDITION"), "original").unwrap();
    fs::write(repo.0.join("bumpthis.toml"), format!(
        "version-files=[{{path='EDITION',updater='plugin',key='wrong'}}]\n[plugins.wrong]\nkind='version-file'\npath='wrong.wasm'\nsha256='{pin}'"
    )).unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "fixture"]);
    let parent = repo.git(&["rev-parse", "HEAD"]);
    let config = bumpthis_config::load_at_revision(&repo.0, &parent).unwrap();
    // Publication checks the merged file with the module from the trusted parent.
    fs::write(repo.0.join("wrong.wasm"), b"replacement").unwrap();
    repo.git(&["commit", "-qam", "replace module"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let mut edits = BTreeMap::new();
    let error = bumpthis_config::version_files::plan_release_version_files(
        &repo.0,
        &head,
        &parent,
        &config,
        &[(".".into(), "2.0.0")].into(),
        &mut BTreeMap::new(),
        &mut edits,
    )
    .unwrap_err();
    assert!(
        error
            .message
            .contains("Plugin wrong returned content with version 1.0.0, expected 2.0.0"),
        "{error:?}"
    );
    assert!(edits.is_empty());
}

#[test]
fn wasm_source_size_is_checked_before_its_pin() {
    let repo = Repository::new();
    let file = fs::File::create(repo.0.join("rules.wasm")).unwrap();
    file.set_len(8 * 1024 * 1024 + 1).unwrap();
    drop(file);
    fs::write(
        repo.0.join("bumpthis.toml"),
        format!(
            "[plugins.rules]\nkind='commit-rules'\npath='rules.wasm'\nsha256='{}'",
            "0".repeat(64)
        ),
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "feat: rules"]);
    let config = bumpthis_config::load_at_revision(&repo.0, "HEAD").unwrap();
    for revision in [None, Some("HEAD")] {
        let err = config.plugins["rules"]
            .verified_bytes("rules", &repo.0, revision)
            .unwrap_err();
        assert!(
            err.message.contains("rules") && err.message.contains("size limit"),
            "{err}"
        );
    }
}
