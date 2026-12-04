mod support;

use std::fs;
use support::Repo;

fn repository(files: &[(&str, &str)]) -> Repo {
    let repo = Repo::new();
    for (name, body) in files {
        let path = repo.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: add manifests");
    repo
}

#[test]
fn stages_literal_versions_without_reserializing_the_document() {
    for (file, before, after) in [
        (
            "package.json",
            "{ \"version\" : \"1.0.0\", \"name\":\"lib\", \"other\":\"1.0.0\" }",
            "{ \"version\" : \"2.3.4\", \"name\":\"lib\", \"other\":\"1.0.0\" }",
        ),
        (
            "Cargo.toml",
            "[package]\r\nname='lib'\r\nversion = '1.0.0' # shipped\r\n",
            "[package]\r\nname='lib'\r\nversion = '2.3.4' # shipped\r\n",
        ),
        (
            "pyproject.toml",
            "[project]\nname='lib'\nversion='1.0.0'\n",
            "[project]\nname='lib'\nversion='2.3.4'\n",
        ),
    ] {
        let repo = repository(&[(file, before)]);
        let result = repo.run("update-versions", &[&format!("{file}=2.3.4")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read_to_string(repo.0.join(file)).unwrap(), after);
        assert_eq!(repo.git(&["show", &format!(":{file}")]), after.trim_end());
    }
}

#[test]
fn updates_internal_dependencies_in_unreleased_consumers() {
    for (manifest, package, consumer, expected) in [
        (
            "package.json",
            r#"{"name":"@org/lib","version":"1.0.0"}"#,
            r#"{"dependencies":{"@org/lib":"workspace:^1.0.0","external":"^1.0.0"},"devDependencies":{"@org/lib":"file:../lib"},"peerDependencies":{"@org/lib":"~1.0.0"}}"#,
            r#"{"dependencies":{"@org/lib":"workspace:^2.0.0","external":"^1.0.0"},"devDependencies":{"@org/lib":"file:../lib"},"peerDependencies":{"@org/lib":"~2.0.0"}}"#,
        ),
        (
            "Cargo.toml",
            "[package]\nname='lib'\nversion='1.0.0'\n",
            "[package]\nname='app'\nversion='3.0.0'\n[target.'cfg(unix)'.dependencies]\nalias={ package='lib', path='../lib', version='=1.0.0' } # exact\n[build-dependencies]\nlib = { path = '../lib' }\n",
            "[package]\nname='app'\nversion='3.0.0'\n[target.'cfg(unix)'.dependencies]\nalias={ package='lib', path='../lib', version='=2.0.0' } # exact\n[build-dependencies]\nlib = { path = '../lib' }\n",
        ),
        (
            "pyproject.toml",
            "[project]\nname='my-lib'\nversion='1.0.0'\n",
            "[project]\nname='app'\nversion='3.0.0'\ndependencies=[\"My_Lib[cli] == 1.0.0 ; python_version > '3.8'\"]\n[project.optional-dependencies]\nextra=['my.lib~=1.0.0', 'unrelated==1.0.0']\n",
            "[project]\nname='app'\nversion='3.0.0'\ndependencies=[\"My_Lib[cli] == 2.0.0 ; python_version > '3.8'\"]\n[project.optional-dependencies]\nextra=['my.lib~=2.0.0', 'unrelated==1.0.0']\n",
        ),
    ] {
        let lib = format!("lib/{manifest}");
        let app = format!("app/{manifest}");
        let repo = repository(&[(&lib, package), (&app, consumer)]);
        let result = repo.run("update-versions", &[&format!("{lib}=2.0.0")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read_to_string(repo.0.join(&app)).unwrap(), expected);
        assert_eq!(repo.git(&["show", &format!(":{app}")]), expected.trim_end());
    }
}

#[test]
fn shared_cargo_versions_need_one_owner_and_one_release_version_for_every_inheritor() {
    let owner = "[workspace]\nmembers=['a','b']\n[workspace.package]\nversion='1.0.0' # shared\n[workspace.dependencies]\na={path='a',version='~1.0.0'}\n";
    let a = "[package]\nname='a'\nversion.workspace=true\n";
    let b = "[package]\nname='b'\nversion={workspace=true}\n[dependencies]\na.workspace=true\n";
    for (args, success) in [
        (
            vec![
                "--workspace-owner",
                "Cargo.toml",
                "a/Cargo.toml=2.0.0",
                "b/Cargo.toml=2.0.0",
            ],
            true,
        ),
        (vec!["a/Cargo.toml=2.0.0", "b/Cargo.toml=2.0.0"], false),
        (
            vec!["--workspace-owner", "Cargo.toml", "a/Cargo.toml=2.0.0"],
            false,
        ),
        (
            vec![
                "--workspace-owner",
                "Cargo.toml",
                "a/Cargo.toml=2.0.0",
                "b/Cargo.toml=3.0.0",
            ],
            false,
        ),
    ] {
        let repo = repository(&[
            ("Cargo.toml", owner),
            ("a/Cargo.toml", a),
            ("b/Cargo.toml", b),
        ]);
        let result = repo.run("update-versions", &args);
        assert_eq!(
            result.status.success(),
            success,
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        if success {
            assert_eq!(
                fs::read_to_string(repo.0.join("Cargo.toml")).unwrap(),
                owner.replace("1.0.0", "2.0.0")
            );
            assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "Cargo.toml");
        } else {
            assert!(repo.git(&["status", "--porcelain"]).is_empty());
        }
    }
}

#[test]
fn invalid_edit_anywhere_aborts_the_whole_release_before_writing() {
    let first = r#"{"name":"lib","version":"1.0.0"}"#;
    for (path, body, request, diagnostic) in [
        (
            "other/pyproject.toml",
            "[project]\nname='app'\ndynamic=['version']\n",
            true,
            "version",
        ),
        (
            "other/pyproject.toml",
            "[project]\nname='app'\ndynamic=['version']\nversion='1.0.0'\n",
            true,
            "dynamic",
        ),
        (
            "other/package.json",
            r#"{"version":"${DYNAMIC}"}"#,
            true,
            "literal",
        ),
        (
            "other/package.json",
            r#"{"name":"app","dependencies":{"lib":">=1 <2"}}"#,
            false,
            "constraint",
        ),
        (
            "other/package.json",
            r#"{"dependencies":{"lib":"^1.0.0","lib":"=1.0.0"}}"#,
            false,
            "duplicate",
        ),
        (
            "other/package.json",
            r#"{"name":"lib","version":"1.0.0"}"#,
            false,
            "lib",
        ),
        (
            "other/pyproject.toml",
            "[tool.unknown]\nversion='1.0.0'\n",
            true,
            "project.version",
        ),
        ("other/VERSION", "1.0.0", true, "Unsupported"),
    ] {
        let repo = repository(&[("package.json", first), (path, body)]);
        let second = format!("{path}=2.0.0");
        let mut args = vec!["package.json=2.0.0", "--json"];
        if request {
            args.push(&second);
        }
        let result = repo.run("update-versions", &args);
        let doc: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(result.status.code(), Some(2), "{path}: {doc}");
        assert!(
            doc["error"]["message"]
                .as_str()
                .unwrap()
                .contains(diagnostic),
            "{doc}"
        );
        assert!(repo.git(&["status", "--porcelain"]).is_empty());
    }
}

#[test]
fn conflicts_preserve_existing_work_and_index_entries() {
    for staged in [false, true] {
        let repo = repository(&[
            ("a/package.json", r#"{"name":"a","version":"1.0.0"}"#),
            ("b/package.json", r#"{"name":"b","version":"1.0.0"}"#),
        ]);
        fs::write(repo.0.join("b/package.json"), "local work").unwrap();
        if staged {
            repo.git(&["add", "b/package.json"]);
        }
        let status = repo.git(&["status", "--porcelain"]);
        let index = repo.git(&["write-tree"]);
        let result = repo.run(
            "update-versions",
            &["a/package.json=2.0.0", "b/package.json=2.0.0"],
        );
        assert_eq!(result.status.code(), Some(2));
        assert_eq!(repo.git(&["status", "--porcelain"]), status);
        assert_eq!(repo.git(&["write-tree"]), index);
        assert_eq!(
            fs::read_to_string(repo.0.join("b/package.json")).unwrap(),
            "local work"
        );
    }
}

#[test]
fn preserves_ordinary_short_constraints_and_versionless_local_links() {
    for (manifest, package, consumer, expected) in [
        (
            "Cargo.toml",
            "[package]\nname='lib'\nversion='1.0.0'\n",
            "[dependencies]\nlib='~1.0'\n",
            "[dependencies]\nlib='~2.1.0'\n",
        ),
        (
            "package.json",
            r#"{"name":"lib","version":"1.0.0"}"#,
            r#"{"dependencies":{"lib":"workspace:^1"},"peerDependencies":{"lib":"workspace:*"}}"#,
            r#"{"dependencies":{"lib":"workspace:^2.1.0"},"peerDependencies":{"lib":"workspace:*"}}"#,
        ),
        (
            "pyproject.toml",
            "[project]\nname='lib'\nversion='1.0'\n",
            "[project]\ndependencies=['lib ~= 1.0','lib @ file:../lib','lib == 1!1.0rc1']\n",
            "[project]\ndependencies=['lib ~= 2.1.0','lib @ file:../lib','lib == 2.1.0']\n",
        ),
    ] {
        let lib = format!("lib/{manifest}");
        let consumer_path = format!("consumer/{manifest}");
        let repo = repository(&[(&lib, package), (&consumer_path, consumer)]);
        let result = repo.run("update-versions", &[&format!("{lib}=2.1.0")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            fs::read_to_string(repo.0.join(consumer_path)).unwrap(),
            expected
        );
    }
}

#[test]
fn stages_only_the_released_package_for_unconstrained_internal_dependencies() {
    for (manifest, package, consumer) in [
        (
            "package.json",
            r#"{"name":"lib","version":"1.0.0"}"#,
            r#"{"name":"app","dependencies":{"lib":"*"}}"#,
        ),
        (
            "Cargo.toml",
            "[package]\nname='lib'\nversion='1.0.0'\n",
            "[package]\nname='app'\nversion='0.1.0'\n[dependencies]\nlib = '*'\n",
        ),
        (
            "pyproject.toml",
            "[project]\nname='lib'\nversion='1.0.0'\n",
            r#"[project]
name = "app"
version = "0.1.0"
dependencies = ["lib"]
[project.optional-dependencies]
cli = ["lib[cli]"]
legacy = ["lib ; python_version > '3.8'"]
[tool.uv.sources]
lib = { workspace = true }
"#,
        ),
    ] {
        let lib = format!("lib/{manifest}");
        let app = format!("app/{manifest}");
        let repo = repository(&[(&lib, package), (&app, consumer)]);
        let result = repo.run("update-versions", &[&format!("{lib}=2.0.0")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), lib);
        assert_eq!(
            repo.git(&["show", &format!(":{lib}")]),
            package.replace("1.0.0", "2.0.0").trim_end()
        );
        assert_eq!(fs::read_to_string(repo.0.join(app)).unwrap(), consumer);
    }
}

#[test]
fn selects_cargo_dependencies_by_path_when_a_source_is_explicit() {
    let repo = repository(&[
        ("lib/Cargo.toml", "[package]\nname='lib'\nversion='1.0.0'\n"),
        (
            "consumer/Cargo.toml",
            "[dependencies]\nlocal = {package='lib',path='../lib',version='^1.0.0'}\nexternal = {package='lib',path='../../outside',version='1.0.0'}\n",
        ),
    ]);
    let result = repo.run("update-versions", &["lib/Cargo.toml=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["show", ":consumer/Cargo.toml"]),
        "[dependencies]\nlocal = {package='lib',path='../lib',version='^2.0.0'}\nexternal = {package='lib',path='../../outside',version='1.0.0'}"
    );
}

#[test]
fn a_release_preserves_unrelated_unstaged_files() {
    let repo = repository(&[
        ("package.json", r#"{"version":"1.0.0"}"#),
        ("notes", "original"),
    ]);
    fs::write(repo.0.join("notes"), "working draft").unwrap();
    let result = repo.run("update-versions", &["package.json=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-only"]),
        "package.json"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("notes")).unwrap(),
        "working draft"
    );
}
