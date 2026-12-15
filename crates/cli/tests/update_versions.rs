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
fn metadata_presets_edit_only_the_declared_version_field() {
    for (path, updater, before, after) in [
        (
            "Chart.yaml",
            "helm-app-version",
            "version: 1.0.0\nappVersion: '1.2.3' # image\n",
            "version: 1.0.0\nappVersion: '2.0.0' # image\n",
        ),
        (
            "CITATION.cff",
            "citation",
            "cff-version: 1.2.0\nversion: '1.2.3'\n",
            "cff-version: 1.2.0\nversion: '2.0.0'\n",
        ),
        (
            "codemeta.json",
            "codemeta",
            r#"{"@type":"SoftwareSourceCode", "version":"1.2.3"}"#,
            r#"{"@type":"SoftwareSourceCode", "version":"2.0.0"}"#,
        ),
        (
            "openapi.yaml",
            "openapi",
            "openapi: 3.1.0\ninfo: {version: '1.2.3'}\n",
            "openapi: 3.1.0\ninfo: {version: '2.0.0'}\n",
        ),
        (
            "openapi.json",
            "openapi",
            r#"{"openapi":"3.1.0","info":{ "version":"1.2.3" }}"#,
            r#"{"openapi":"3.1.0","info":{ "version":"2.0.0" }}"#,
        ),
        (
            "deno.json",
            "deno",
            r#"{"name":"@org/lib","version": "1.2.3"}"#,
            r#"{"name":"@org/lib","version": "2.0.0"}"#,
        ),
        (
            "jsr.json",
            "jsr",
            r#"{"name":"@org/lib", "version":"1.2.3"}"#,
            r#"{"name":"@org/lib", "version":"2.0.0"}"#,
        ),
    ] {
        let config = format!("[[version-files]]\npath='{path}'\nupdater='{updater}'");
        let repo = repository(&[("bumpthis.toml", &config), (path, before)]);
        let result = repo.run("update-versions", &[&format!("{path}=2.0.0")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read_to_string(repo.0.join(path)).unwrap(), after);
    }
}

#[test]
fn deploy_image_selectors_update_only_configured_repositories() {
    for (path, updater, before, after) in [
        (
            "kustomization.yaml",
            "kustomize",
            "images:\n- name: reg:5000/api\n  newTag: '1.2.3' # pinned\n- name: reg:5000/worker\n  newTag: '1.2.3'\n",
            "images:\n- name: reg:5000/api\n  newTag: '2.0.0' # pinned\n- name: reg:5000/worker\n  newTag: '1.2.3'\n",
        ),
        (
            "docker-compose.yml",
            "docker-compose",
            "services:\n  api: {image: 'reg:5000/api:1.2.3'}\n  worker: {image: 'reg:5000/worker:1.2.3'}\n",
            "services:\n  api: {image: 'reg:5000/api:2.0.0'}\n  worker: {image: 'reg:5000/worker:1.2.3'}\n",
        ),
    ] {
        let config =
            format!("[[version-files]]\npath='{path}'\nupdater='{updater}'\nkey='reg:5000/api'");
        let repo = repository(&[("bumpthis.toml", &config), (path, before)]);
        let result = repo.run("update-versions", &[&format!("{path}=2.0.0")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read_to_string(repo.0.join(path)).unwrap(), after);
    }
}

fn assert_image_refused(updater: &str, source: &str, version: &str, reason: &str) {
    let config =
        format!("[[version-files]]\npath='deploy.yaml'\nupdater='{updater}'\nkey='team/api'");
    let repo = repository(&[("bumpthis.toml", &config), ("deploy.yaml", source)]);
    let result = repo.run("update-versions", &[&format!("deploy.yaml={version}")]);
    let message = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && message.contains(reason),
        "{message}"
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn yaml_updaters_refuse_anchored_aliased_and_merged_targets() {
    for (updater, key, source) in [
        (
            "helm-app-version",
            "",
            "appVersion: &ver '1.2'\nversion: *ver\n",
        ),
        (
            "yaml",
            "key='$.version'",
            "base: &ver 1.0.0\nversion: *ver\n",
        ),
        (
            "kustomize",
            "key='team/api'",
            "images:\n- &base {name: worker, newTag: 1.0.0, digest: pinned}\n- {<<: *base, name: team/api, newTag: 1.0.0}\n",
        ),
        (
            "dart",
            "",
            "base: &base {name: app}\n<<: *base\nversion: 1.2.3+4\n",
        ),
    ] {
        let config = format!("[[version-files]]\npath='deploy.yaml'\nupdater='{updater}'\n{key}");
        let repo = repository(&[("bumpthis.toml", &config), ("deploy.yaml", source)]);
        let result = repo.run("update-versions", &["deploy.yaml=2.0.0"]);
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && message.contains("shared YAML"),
            "{updater}: {message}"
        );
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn kustomize_updates_an_image_with_an_empty_digest() {
    let source = "images: [{name: team/api, newTag: '1.0.0', digest: \"\"}]\n";
    let config = "[[version-files]]\npath='deploy.yaml'\nupdater='kustomize'\nkey='team/api'";
    let repo = repository(&[("bumpthis.toml", config), ("deploy.yaml", source)]);
    let result = repo.run("update-versions", &["deploy.yaml=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("deploy.yaml")).unwrap(),
        "images: [{name: team/api, newTag: '2.0.0', digest: \"\"}]\n"
    );
}

#[test]
fn deploy_rejects_shared_image_tag_anchors() {
    assert_image_refused(
        "kustomize",
        "images:\n- name: team/api\n  newTag: &tag 1.2.3\n- name: team/worker\n  newTag: *tag\n",
        "2.0.0",
        "shared YAML",
    );
}

#[test]
fn deploy_renders_build_metadata_in_image_tags() {
    for (updater, source) in [
        ("kustomize", "images: [{name: team/api, newTag: '1.2.3'}]"),
        (
            "docker-compose",
            "services: {api: {image: 'team/api:1.2.3'}}",
        ),
    ] {
        let config = format!(
            "version-files = [{{path='deploy.yaml', updater='{updater}', key='team/api'}}]"
        );
        let repo = repository(&[("bumpthis.toml", &config), ("deploy.yaml", source)]);
        let result = repo.run("update-versions", &["deploy.yaml=2.0.0+build.7"]);
        assert!(result.status.success(), "{result:?}");
        assert!(
            repo.git(&["show", ":deploy.yaml"])
                .contains("2.0.0_build.7")
        );
    }
}

#[test]
fn deploy_rejects_digest_pinned_kustomize_images() {
    let source = format!(
        "images:\n- name: team/api\n  newTag: 1.2.3\n  digest: sha256:{}\n",
        "a".repeat(64)
    );
    assert_image_refused("kustomize", &source, "2.0.0", "pinned by digest");
}

#[test]
fn deploy_metadata_accepts_arbitrary_literal_strings() {
    for (path, updater, before, after) in [
        (
            "Chart.yaml",
            "helm-app-version",
            "appVersion: |- # pinned\n  internal beta\n",
            "appVersion: 2.0.0 # pinned\n",
        ),
        (
            "Chart.yaml",
            "helm-app-version",
            "appVersion: '2024.06' # calendar\n",
            "appVersion: '2.0.0' # calendar\n",
        ),
        (
            "openapi.yaml",
            "openapi",
            "info: {version: 'v1'}\n",
            "info: {version: '2.0.0'}\n",
        ),
        (
            "openapi.json",
            "openapi",
            r#"{"info":{"version":""}}"#,
            r#"{"info":{"version":"2.0.0"}}"#,
        ),
    ] {
        let config = format!("[[version-files]]\npath='{path}'\nupdater='{updater}'");
        let repo = repository(&[("bumpthis.toml", &config), (path, before)]);
        let result = repo.run("update-versions", &[&format!("{path}=2.0.0")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read_to_string(repo.0.join(path)).unwrap(), after);
    }
}

#[test]
fn ambiguous_image_leaves_the_index_and_worktree_intact() {
    let source = "services:\n  api: {image: 'team/api:1.0.0'}\n  job: {image: 'team/api:1.0.0'}\n";
    let repo = repository(&[
        (
            "bumpthis.toml",
            "[[version-files]]\npath='compose.yml'\nupdater='docker-compose'\nkey='team/api'",
        ),
        ("compose.yml", source),
    ]);
    let result = repo.run("update-versions", &["compose.yml=2.0.0"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Multiple tag targets"));
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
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
fn keeps_satisfied_npm_ranges_verbatim() {
    let consumer = r#"{
  "name": "companion",
  "dependencies": {"@scope/lib": ">=0.15.0  <1"},
  "devDependencies": {"@scope/lib": "workspace:0.15.x || 0.16.x"},
  "peerDependencies": {"alias": "npm:@scope/lib@0.15.0 - 0.16"},
  "optionalDependencies": {"@scope/lib": ">=0.15.0"}
}
"#;
    let repo = repository(&[
        (
            "lib/package.json",
            r#"{"name":"@scope/lib","version":"0.15.0"}"#,
        ),
        ("consumer/package.json", consumer),
    ]);
    let result = repo.run("update-versions", &["lib/package.json=0.16.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-only"]),
        "lib/package.json"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("consumer/package.json")).unwrap(),
        consumer
    );
}

#[test]
fn refuses_unsatisfied_and_invalid_npm_ranges_before_staging() {
    let path = "consumer/package.json";
    for (spec, reason) in [
        ("npm:@scope/lib@>=0.15.0 <1", "does not satisfy"),
        ("npm:@scope/lib@>=", "invalid"),
    ] {
        let consumer = format!(r#"{{"name":"companion","peerDependencies":{{"alias":"{spec}"}}}}"#);
        let repo = repository(&[
            (
                "lib/package.json",
                r#"{"name":"@scope/lib","version":"0.15.0"}"#,
            ),
            (path, &consumer),
        ]);
        let result = repo.run("update-versions", &["lib/package.json=1.0.0", "--json"]);
        let doc: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(result.status.code(), Some(2), "{doc}");
        let error = &doc["error"];
        assert_eq!(error["code"], "manifest.invalid");
        assert_eq!(error["location"]["value"], path);
        let message = error["message"].as_str().unwrap();
        for detail in [reason, spec, "companion", "'alias'", "'1.0.0'"] {
            assert!(message.contains(detail), "{message}");
        }
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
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

#[test]
fn updates_local_cargo_identities_and_disambiguated_edges() {
    for version in ["1.0.0", "1.1.0"] {
        let lock = format!(
            "version = 4\n\n[[package]]\nname = 'app'\nversion = '0.1.0'\ndependencies = ['lib {version}', 'lib 3.0.0']\n\n[[package]]\nname = 'lib'\nversion = '{version}'\n\n[[package]]\nname = 'lib'\nversion = '3.0.0'\nsource = 'registry+example'\nchecksum = 'abc'\n"
        );
        let manifest = format!("[package]\nname='lib'\nversion='{version}'\n");
        let repo = repository(&[
            ("Cargo.toml", "[workspace]\nmembers=['lib','app']\n"),
            ("lib/Cargo.toml", &manifest),
            ("app/Cargo.toml", "[package]\nname='app'\nversion='0.1.0'\n"),
            ("Cargo.lock", &lock),
        ]);
        let output = repo.run("update-versions", &["lib/Cargo.toml=2.0.0"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            repo.git(&["show", ":Cargo.lock"]),
            lock.replace(version, "2.0.0").trim_end()
        );
    }
}

#[test]
fn npm_v3_changes_manifest_entries_and_preserves_registry_packages_and_links() {
    for (group, spec, expected_spec) in [
        ("dependencies", "^1.0.0", "^2.0.0"),
        ("devDependencies", "^1.0.0", "^2.0.0"),
        ("optionalDependencies", "^1.0.0", "^2.0.0"),
        ("peerDependencies", "^1.0.0", "^2.0.0"),
        ("peerDependencies", ">=1 <3", ">=1 <3"),
    ] {
        let root = format!(
            r#"{{"name":"app","workspaces":["lib"],"version":"4.0.0","{group}":{{"lib":"{spec}"}}}}"#
        );
        let lock = format!(
            r#"{{"name":"app","lockfileVersion":3,"version":"4.0.0","packages":{{"":{root},"lib":{{"version":"1.0.0"}},"node_modules/lib":{{"resolved":"lib","link":true}},"node_modules/x/node_modules/lib":{{"version":"1.0.0","resolved":"registry","integrity":"abc"}}}}}}"#
        );
        let repo = repository(&[
            ("package.json", &root),
            ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
            ("package-lock.json", &lock),
        ]);
        let result = repo.run(
            "update-versions",
            &["package.json=4.1.0", "lib/package.json=2.0.0"],
        );
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let expected = lock
            .replace("4.0.0", "4.1.0")
            .replace(spec, expected_spec)
            .replace(r#""lib":{"version":"1.0.0""#, r#""lib":{"version":"2.0.0""#);
        assert_eq!(repo.git(&["show", ":package-lock.json"]), expected);
    }
}

#[test]
fn pnpm_v9_updates_local_importers_and_injected_package_metadata() {
    for (group, reference) in [
        ("dependencies", "link:../lib"),
        ("devDependencies", "file:lib"),
    ] {
        let app = format!(r#"{{"name":"app","{group}":{{"lib":"workspace:^1.0.0"}}}}"#);
        let lock = format!(
            "lockfileVersion: '9.0'\nimporters:\n  lib: {{}}\n  app:\n    {group}:\n      lib:\n        specifier: 'workspace:^1.0.0' # pin\n        version: {reference}\npackages:\n  lib@file:lib:\n    resolution: {{directory: lib, type: directory}}\n    version: 1.0.0\n  lib@1.0.0:\n    resolution: {{integrity: sha512-external}}\nsnapshots:\n  lib@file:lib: {{}}\n  lib@1.0.0: {{}}\n"
        );
        let repo = repository(&[
            ("pnpm-workspace.yaml", "packages: [app, lib]\n"),
            ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
            ("app/package.json", &app),
            ("pnpm-lock.yaml", &lock),
        ]);
        let result = repo.run("update-versions", &["lib/package.json=2.0.0"]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let expected = lock
            .replace("workspace:^1.0.0", "workspace:^2.0.0")
            .replace("version: 1.0.0", "version: 2.0.0");
        assert_eq!(repo.git(&["show", ":pnpm-lock.yaml"]), expected.trim_end());
    }
}

#[test]
fn pnpm_12_preserves_the_package_manager_document_when_updating_workspace_versions() {
    let manager = "--- # pnpm bootstrap\nlockfileVersion: '9.0'\nimporters:\n  .:\n    packageManagerDependencies:\n      pnpm: {specifier: '1.0.0', version: '1.0.0'}\n";
    let config = "--- # bootstrap config\nimporters:\n  .: {configDependencies: {}}\n  tools: {}\n";
    let workspace = "--- # workspace\nlockfileVersion: '9.0'\nimporters:\n  lib: {}\n  app:\n    configDependencies: {}\n    dependencies:\n      lib: {specifier: 'workspace:^1.0.0', version: 'file:lib'} # pin\npackages:\n  lib@file:lib:\n    resolution: {directory: lib, type: directory}\n    version: 1.0.0 # local package\n";
    for (before, after) in [(manager, ""), ("", config), (config, manager)] {
        let lock = format!("{before}{workspace}{after}").replace('\n', "\r\n");
        let repo = repository(&[
            ("pnpm-workspace.yaml", "packages: [app, lib]\n"),
            ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
            (
                "app/package.json",
                r#"{"dependencies":{"lib":"workspace:^1.0.0"}}"#,
            ),
            ("pnpm-lock.yaml", &lock),
        ]);
        let result = repo.run("update-versions", &["lib/package.json=2.0.0"]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let updated = workspace.replace("1.0.0", "2.0.0");
        let expected = format!("{before}{updated}{after}").replace('\n', "\r\n");
        assert_eq!(
            fs::read_to_string(repo.0.join("pnpm-lock.yaml")).unwrap(),
            expected
        );
        assert_eq!(repo.git(&["show", ":pnpm-lock.yaml"]), expected.trim_end());
    }
}

#[test]
fn pnpm_12_stages_no_lockfile_edit_when_no_scalar_changes() {
    let lock = "---\nimporters: {.: {configDependencies: {}}}\n---\nlockfileVersion: 9.0\nimporters: {.: {}}\n";
    let repo = repository(&[
        ("package.json", r#"{"name":"app","version":"1.0.0"}"#),
        ("pnpm-lock.yaml", lock),
    ]);
    let result = repo.run("update-versions", &["package.json=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "M  package.json");
    assert_eq!(
        fs::read_to_string(repo.0.join("pnpm-lock.yaml")).unwrap(),
        lock
    );
}

#[test]
fn rejects_invalid_pnpm_streams_before_staging_any_file() {
    let manager = "---\nlockfileVersion: '9.0'\nimporters: {.: {packageManagerDependencies: {}}}\n";
    let config = "---\nimporters: {.: {configDependencies: {}}}\n";
    let workspace = "---\nlockfileVersion: '9.0'\nimporters: {.: {}}\n";
    for (lock, version, reason) in [
        (
            format!("{manager}{config}"),
            "unknown",
            Some("Missing pnpm workspace document"),
        ),
        (
            format!("{workspace}{manager}{workspace}"),
            "unknown",
            Some("Multiple pnpm workspace documents"),
        ),
        (
            format!("{manager}{}", workspace.replace("9.0", "6.0")),
            "6.0",
            Some("Expected pnpm lockfile v9"),
        ),
        (
            format!("{workspace}{manager}---\ninvalid: [\n"),
            "9.0",
            None,
        ),
    ] {
        let repo = repository(&[
            ("package.json", r#"{"name":"app","version":"1.0.0"}"#),
            ("pnpm-lock.yaml", &lock),
        ]);
        let result = repo.run("update-versions", &["package.json=2.0.0"]);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success());
        for expected in [
            "lockfile.invalid",
            "pnpm-lock.yaml",
            "package.json",
            &format!("format version {version}"),
        ]
        .into_iter()
        .chain(reason)
        {
            assert!(stderr.contains(expected), "{stderr}");
        }
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn rejects_governing_unsupported_or_stale_locks_before_staging_any_file() {
    for (manifest, package, lock, content, format) in [
        (
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\n",
            "Cargo.lock",
            "version = 3\n",
            "3",
        ),
        (
            "Cargo.toml",
            "[package]\nname='app'\nversion='1.0.0'\n",
            "Cargo.lock",
            "version = 4\n[[package]]\nname='app'\nversion='8.0.0'\n",
            "4",
        ),
        (
            "package.json",
            r#"{"name":"app","version":"1.0.0"}"#,
            "package-lock.json",
            r#"{"lockfileVersion":3,"packages":{}}"#,
            "3",
        ),
        (
            "package.json",
            r#"{"name":"app","version":"1.0.0"}"#,
            "pnpm-lock.yaml",
            "lockfileVersion: '6.0'\n",
            "6.0",
        ),
        (
            "package.json",
            r#"{"name":"app","version":"1.0.0"}"#,
            "yarn.lock",
            "# yarn lockfile v99\n",
            "99",
        ),
        (
            "pyproject.toml",
            "[project]\nname='app'\nversion='1.0.0'\n",
            "uv.lock",
            "version = 1\n",
            "1",
        ),
    ] {
        let repo = repository(&[(manifest, package), (lock, content)]);
        let output = repo.run("update-versions", &[&format!("{manifest}=2.0.0")]);
        assert!(!output.status.success(), "{lock}");
        let message = String::from_utf8_lossy(&output.stderr);
        for part in [lock, &format!("format version {format}"), manifest] {
            assert!(message.contains(part), "{message}");
        }
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn rejects_stale_local_references_without_touching_manifests() {
    for (workspace, file, lock) in [
        (
            ("pnpm-workspace.yaml", "packages: [app, lib]\n"),
            "pnpm-lock.yaml",
            "lockfileVersion: '9.0'\nimporters:\n  lib: {}\n  app:\n    dependencies:\n      lib: {specifier: ^1.0.0, version: 'link:../other'}\n",
        ),
        (
            ("package.json", r#"{"workspaces":["app","lib"]}"#),
            "package-lock.json",
            r#"{"lockfileVersion":3,"packages":{"app":{"dependencies":{"lib":"^1.0.0"}},"lib":{"version":"1.0.0"},"node_modules/lib":{"link":true,"resolved":"other"}}}"#,
        ),
    ] {
        let repo = repository(&[
            workspace,
            ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
            ("app/package.json", r#"{"dependencies":{"lib":"^1.0.0"}}"#),
            (file, lock),
        ]);
        let result = repo.run("update-versions", &["lib/package.json=2.0.0"]);
        assert!(!result.status.success(), "{file}");
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn ignores_ancestor_locks_without_a_workspace_declaration() {
    let node = r#"{"name":"foo","version":"1.0.0"}"#;
    let python = "[project]\nname='foo'\nversion='1.0.0'\n";
    for (lock, content, path, package, root) in [
        (
            "package-lock.json",
            r#"{"lockfileVersion":3,"packages":{"":{}}}"#,
            "packages/foo/package.json",
            node,
            Some(("package.json", r#"{"private":true}"#)),
        ),
        (
            "pnpm-lock.yaml",
            "lockfileVersion: '9.0'\nimporters:\n  .: {}\n",
            "packages/foo/package.json",
            node,
            Some(("package.json", r#"{"private":true}"#)),
        ),
        (
            "yarn.lock",
            "# yarn lockfile v1\n",
            "packages/foo/package.json",
            node,
            Some(("package.json", r#"{"private":true}"#)),
        ),
        (
            "uv.lock",
            "version = 1\n",
            "tools/foo/pyproject.toml",
            python,
            Some((
                "pyproject.toml",
                "[project]\nname='tools'\nversion='0.1.0'\n",
            )),
        ),
        (
            "yarn.lock",
            "# yarn lockfile v1\n",
            "packages/foo/package.json",
            node,
            None,
        ),
    ] {
        let mut files = vec![(path, package), (lock, content)];
        files.extend(root);
        let repo = repository(&files);
        let result = repo.run("update-versions", &[&format!("{path}=1.1.0")]);
        assert!(
            result.status.success(),
            "{lock}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), path);
        assert_eq!(
            repo.git(&["show", &format!(":{path}")]),
            package.replace("1.0.0", "1.1.0").trim_end()
        );
        assert_eq!(fs::read_to_string(repo.0.join(lock)).unwrap(), content);
    }
}

#[test]
fn uv_lock_governs_declared_workspace_members() {
    let member = "tools/foo/pyproject.toml";
    let repo = repository(&[
        (
            "pyproject.toml",
            "[tool.uv.workspace]\nmembers=['tools/*']\n",
        ),
        (member, "[project]\nname='foo'\nversion='1.0.0'\n"),
        ("uv.lock", "version = 1\n"),
    ]);
    let result = repo.run("update-versions", &[&format!("{member}=1.1.0")]);
    assert!(!result.status.success());
    let message = String::from_utf8_lossy(&result.stderr);
    for expected in ["uv.lock", "format version 1", member] {
        assert!(message.contains(expected), "{message}");
    }
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn ignores_locks_of_other_workspaces() {
    for (manifest, root, package, lock, bad) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers=['packages/*']\nexclude=['packages/standalone']\n",
            "[package]\nname='app'\nversion='1.0.0'\n",
            "Cargo.lock",
            "version = 3",
        ),
        (
            "package.json",
            r#"{"workspaces":["packages/*","!packages/standalone"]}"#,
            r#"{"name":"app","version":"1.0.0"}"#,
            "yarn.lock",
            "# yarn lockfile v1",
        ),
        (
            "pyproject.toml",
            "[tool.uv.workspace]\nmembers=['packages/*']\nexclude=['packages/standalone']\n",
            "[project]\nname='app'\nversion='1.0.0'\n",
            "uv.lock",
            "version = 1",
        ),
    ] {
        let path = format!("packages/standalone/{manifest}");
        let repo = repository(&[(manifest, root), (&path, package), (lock, bad)]);
        let result = repo.run("update-versions", &[&format!("{path}=2.0.0")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), path);
    }
}

#[test]
fn updates_independent_cargo_consumer_locks_for_path_dependencies() {
    for spec in ["path='../lib'", "path='../lib',version='1.0.0'"] {
        let lock = "version = 4\n[[package]]\nname='app'\nversion='0.1.0'\ndependencies=['lib']\n[[package]]\nname='lib'\nversion='1.0.0'\n";
        let app =
            format!("[package]\nname='app'\nversion='0.1.0'\n[dependencies]\nlib={{{spec}}}\n");
        let repo = repository(&[
            ("lib/Cargo.toml", "[package]\nname='lib'\nversion='1.0.0'\n"),
            ("app/Cargo.toml", &app),
            ("app/Cargo.lock", lock),
        ]);
        let result = repo.run("update-versions", &["lib/Cargo.toml=2.0.0"]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            repo.git(&["show", ":app/Cargo.lock"]),
            lock.replace("version='1.0.0'", "version='2.0.0'")
                .trim_end()
        );
    }
}

#[test]
fn rejects_dangling_and_ambiguous_cargo_lock_edges() {
    for edge in ["lib 8.0.0", "lib", "lib 3.0.0 (registry+wrong)"] {
        let lock = format!(
            "version = 4\n[[package]]\nname='app'\nversion='1.0.0'\ndependencies=['{edge}']\n[[package]]\nname='lib'\nversion='1.0.0'\n[[package]]\nname='lib'\nversion='3.0.0'\nsource='registry+example'\n"
        );
        let repo = repository(&[
            ("Cargo.toml", "[workspace]\nmembers=['lib']"),
            ("lib/Cargo.toml", "[package]\nname='lib'\nversion='1.0.0'"),
            ("Cargo.lock", &lock),
        ]);
        let result = repo.run("update-versions", &["lib/Cargo.toml=2.0.0"]);
        assert!(!result.status.success(), "{edge}");
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn pnpm_uses_the_installed_dependency_when_a_peer_has_the_same_name() {
    for peer in ["^1.0.0", "^1"] {
        let app = format!(
            r#"{{"devDependencies":{{"lib":"^1.0.0"}},"peerDependencies":{{"lib":"{peer}"}}}}"#
        );
        let lock = "lockfileVersion: '9.0'\nimporters:\n  lib: {}\n  app:\n    devDependencies:\n      lib: {specifier: ^1.0.0, version: 'link:../lib'}\n";
        let repo = repository(&[
            ("pnpm-workspace.yaml", "packages: [app, lib]\n"),
            ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
            ("app/package.json", &app),
            ("pnpm-lock.yaml", lock),
        ]);
        let result = repo.run("update-versions", &["lib/package.json=12.10.0"]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            repo.git(&["show", ":pnpm-lock.yaml"]),
            lock.replace("^1.0.0", "^12.10.0").trim_end()
        );
    }
}

#[test]
fn rejects_shared_pnpm_scalars_that_would_change_external_data() {
    for other in ["resolution", "settings"] {
        let lock = format!(
            "lockfileVersion: '9.0'\n{other}: &shared '^1.0.0'\nimporters:\n  lib: {{}}\n  app:\n    dependencies:\n      lib: {{specifier: *shared, version: 'link:../lib'}}\n"
        );
        let repo = repository(&[
            ("pnpm-workspace.yaml", "packages: [app, lib]\n"),
            ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
            ("app/package.json", r#"{"dependencies":{"lib":"^1.0.0"}}"#),
            ("pnpm-lock.yaml", &lock),
        ]);
        let result = repo.run("update-versions", &["lib/package.json=12.10.0"]);
        assert!(!result.status.success());
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn stages_only_the_version_before_each_configured_marker() {
    for (path, marker, before, after) in [
        (
            "src/version.rs",
            "// release",
            "const OLD: &str = \"1.0.0\";\r\nconst V: &str = \"1.0.0\"; // release\r\n",
            "const OLD: &str = \"1.0.0\";\r\nconst V: &str = \"2.3.4\"; // release\r\n",
        ),
        (
            "Dockerfile",
            "# release",
            "ARG IMAGE=tool:1.0.0-rc.2+build # release",
            "ARG IMAGE=tool:2.3.4 # release",
        ),
    ] {
        let config = format!("[version-markers]\n'{path}' = ['{marker}']\n");
        let repo = repository(&[("bumpthis.toml", &config), (path, before)]);
        let result = repo.run("update-versions", &[&format!("{path}=2.3.4")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read(repo.0.join(path)).unwrap(), after.as_bytes());
        assert_eq!(repo.git(&["show", &format!(":{path}")]), after.trim_end());
    }
}

#[test]
fn invalid_marker_aborts_every_release_target() {
    for (markers, before, why) in [
        ("['# api']", "API=1.0.0 # other", "Missing marker"),
        (
            "['# api']",
            "API=1.0.0 # api\nOLD=1.0.0 # api",
            "Duplicate marker",
        ),
        ("['# api']", "API=1.0.0 # api # api", "Duplicate marker"),
        ("['# api']", "API=current # api 1.0.0", "No version"),
        ("['# api']", "API=01.0.0 # api", "No version"),
        ("['# api']", "API=1.2.3.4 # api", "No version"),
        (
            "['# api']",
            "API=1.2.3 OTHER=2.3.4 # api",
            "Multiple versions",
        ),
        ("['# api', 'api']", "API=1.0.0 # api", "same version"),
        ("['']", "API=1.0.0", "nonempty"),
        ("[]", "API=1.0.0", "at least one marker"),
    ] {
        let config = format!("[version-markers]\n'Dockerfile' = {markers}\n");
        let repo = repository(&[
            ("bumpthis.toml", &config),
            ("package.json", r#"{"version":"1.0.0"}"#),
            ("Dockerfile", before),
        ]);
        let original_index = repo.git(&["write-tree"]);
        let result = repo.run(
            "update-versions",
            &["package.json=2.0.0", "Dockerfile=2.0.0"],
        );
        let message = String::from_utf8_lossy(&result.stderr);
        assert_eq!(
            result.status.code(),
            Some(2),
            "{markers}, {before}: {message}"
        );
        assert!(
            message.contains("Dockerfile") && message.contains(why),
            "{message}"
        );
        assert_eq!(repo.git(&["write-tree"]), original_index);
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn stages_four_part_marker_versions_for_the_owning_component() {
    let repo = repository(&[
        (
            "bumpthis.toml",
            "[components.api]\nversion-scheme = 'four-part'\n[components.web]\n[version-markers]\n'api/Dockerfile' = ['# api']\n'web/Dockerfile' = ['# web']\n",
        ),
        ("api/Dockerfile", "API=1.2.3.4 # api"),
        ("web/Dockerfile", "WEB=1.2.3 # web"),
    ]);
    let result = repo.run(
        "update-versions",
        &["api/Dockerfile=1.2.4.5", "web/Dockerfile=1.2.4"],
    );
    assert!(result.status.success(), "{result:?}");
    assert_eq!(repo.git(&["show", ":api/Dockerfile"]), "API=1.2.4.5 # api");
    assert_eq!(repo.git(&["show", ":web/Dockerfile"]), "WEB=1.2.4 # web");
}

#[test]
fn uses_committed_markers_for_explicit_release_targets() {
    for path in ["build/versions.txt", "tools/Cargo.toml"] {
        let config = format!("[version-markers]\n'{path}' = ['# sdk', '# image']\n");
        let repo = repository(&[
            ("bumpthis.toml", &config),
            (path, "sdk='v1.0.0' # sdk\nimage='1.0.0' # image"),
            ("package.json", r#"{"version":"1.0.0"}"#),
        ]);
        fs::write(repo.0.join("bumpthis.toml"), "").unwrap();
        let result = repo.run(
            "update-versions",
            &["package.json=2.3.4", &format!("{path}=2.3.4")],
        );
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            repo.git(&["show", &format!(":{path}")]),
            "sdk='v2.3.4' # sdk\nimage='2.3.4' # image"
        );
        assert_eq!(
            repo.git(&["show", ":package.json"]),
            r#"{"version":"2.3.4"}"#
        );
        assert_eq!(fs::read(repo.0.join("bumpthis.toml")).unwrap(), b"");
    }
}

#[test]
fn configured_plain_version_file_preserves_whitespace() {
    let repo = repository(&[
        (
            "bumpthis.toml",
            "[[version-files]]\npath='VERSION'\nupdater='plain'",
        ),
        ("VERSION", "v1.0.0\r\n"),
    ]);
    let result = repo.run("update-versions", &["VERSION=2.3.4"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(fs::read(repo.0.join("VERSION")).unwrap(), b"2.3.4\r\n");
}

#[test]
fn configured_structured_files_change_only_the_selected_value() {
    for (updater, key, source) in [
        (
            "json",
            "$.pkgs[?@.name == 'tool'].v",
            r#"{"pkgs":[{"name":"old","v":"1.0.0"},{"name":"tool","v":"TARGET"}]}"#,
        ),
        (
            "yaml",
            "$.pkgs[1].v",
            "# café 1.0.0\r\npkgs:\r\n  - v: 1.0.0\r\n  - v: 'TARGET' # keep\r\n",
        ),
        ("toml", "$.pkg.v", "[pkg]\nv = 'TARGET' # keep 1.0.0\n"),
        (
            "xml",
            "//pkg[@name='tool']/@version",
            "<r><pkg version='1.0.0'/><pkg name='tool' version='TARGET'/></r>",
        ),
    ] {
        let config = format!("[[version-files]]\npath='input'\nupdater='{updater}'\nkey=\"{key}\"");
        let repo = repository(&[
            ("bumpthis.toml", &config),
            ("input", &source.replace("TARGET", "1.0.0.7")),
        ]);
        let result = repo.run("update-versions", &["input=2.3.4"]);
        assert!(
            result.status.success(),
            "{updater}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            fs::read_to_string(repo.0.join("input")).unwrap(),
            source.replace("TARGET", "2.3.4")
        );
    }
}

#[test]
fn yaml_stream_requires_one_match_across_all_documents() {
    for (first, success) in [("kind: Service", true), ("version: old", false)] {
        let source = format!("{first}\n---\nkind: Deployment\nversion: '0.1' # keep\n");
        let repo = repository(&[
            (
                "bumpthis.toml",
                "version-files=[{path='data.yaml',updater='yaml',key='$.version'}]",
            ),
            ("data.yaml", &source),
        ]);
        let out = repo.run("update-versions", &["data.yaml=2.3.4"]);
        assert_eq!(out.status.success(), success, "{out:?}");
        let expected = if success {
            source.replace("'0.1'", "'2.3.4'")
        } else {
            source
        };
        assert_eq!(
            fs::read_to_string(repo.0.join("data.yaml")).unwrap(),
            expected
        );
    }
}

#[test]
fn missing_or_ambiguous_version_file_aborts_all_edits() {
    for (updater, key, source) in [
        (
            "json",
            "$.version",
            r#"{"version":"1.0.0","version":"2.0.0"}"#,
        ),
        ("yaml", "$.*", "v: 1.0.0\nother: 2.0.0"),
        ("toml", "$.missing", "version = '1.0.0'"),
        ("xml", "//v", "<r><v>1.0.0</v><v>2.0.0</v></r>"),
    ] {
        let config = format!("[[version-files]]\npath='input'\nupdater='{updater}'\nkey='{key}'");
        let repo = repository(&[
            ("bumpthis.toml", &config),
            ("input", source),
            ("package.json", r#"{"version":"1.0.0"}"#),
        ]);
        let result = repo.run("update-versions", &["package.json=2.3.4", "input=2.3.4"]);
        assert!(!result.status.success());
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn more_lockfiles_uv_updates_local_records_and_references() {
    let lock = include_str!("fixtures/more-lockfiles/uv.lock");
    let repo = repository(&[
        (
            "pyproject.toml",
            "[project]\nname='app'\nversion='0.1.0'\ndependencies=['lib==1.0.0']\n[tool.uv.workspace]\nmembers=['lib']\n",
        ),
        (
            "lib/pyproject.toml",
            "[project]\nname='lib'\nversion='1.0.0'\n",
        ),
        ("uv.lock", lock),
    ]);
    let result = repo.run("update-versions", &["lib/pyproject.toml=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("uv.lock")).unwrap(),
        lock.replace("1.0.0", "2.0.0")
    );
}

#[test]
fn more_lockfiles_node_keeps_registry_records_intact() {
    for (name, lock, spec) in [
        (
            "yarn.lock",
            include_str!("fixtures/more-lockfiles/yarn-classic.lock"),
            "file:lib",
        ),
        (
            "yarn.lock",
            include_str!("fixtures/more-lockfiles/yarn-berry.lock"),
            "workspace:^1.0.0",
        ),
        (
            "bun.lock",
            include_str!("fixtures/more-lockfiles/bun.lock"),
            "workspace:^1.0.0",
        ),
    ] {
        let root =
            format!(r#"{{"name":"app","workspaces":["lib"],"dependencies":{{"lib":"{spec}"}}}}"#);
        let repo = repository(&[
            ("package.json", &root),
            ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
            (name, lock),
        ]);
        let result = repo.run("update-versions", &["lib/package.json=2.0.0"]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            fs::read_to_string(repo.0.join(name)).unwrap(),
            lock.replace("1.0.0", "2.0.0")
        );
    }
}

#[test]
fn more_lockfiles_updates_independent_path_consumers() {
    for (manifest, package, consumer, file, lock) in [
        (
            "pyproject.toml",
            "[project]\nname='lib'\nversion='1.0.0'\n",
            "[tool.poetry.dependencies]\nlib = {path='../lib'}\n",
            "poetry.lock",
            include_str!("fixtures/more-lockfiles/poetry.lock"),
        ),
        (
            "composer.json",
            r#"{"name":"vendor/lib","version":"1.0.0"}"#,
            r#"{"name":"vendor/app","repositories":[{"type":"path","url":"../lib"}],"require":{"vendor/lib":"*"}} "#,
            "composer.lock",
            include_str!("fixtures/more-lockfiles/composer.lock"),
        ),
    ] {
        let target = format!("lib/{manifest}");
        let lock_path = format!("app/{file}");
        let repo = repository(&[
            (&target, package),
            (&format!("app/{manifest}"), consumer),
            (&lock_path, lock),
            (
                "bumpthis.toml",
                "[[version-files]]\npath='lib/composer.json'\nupdater='json'\nkey='$.version'\n",
            ),
        ]);
        let result = repo.run("update-versions", &[&format!("{target}=2.0.0")]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            fs::read_to_string(repo.0.join(lock_path)).unwrap(),
            lock.replace("1.0.0", "2.0.0")
        );
    }
}

#[test]
fn more_lockfiles_composer_refreshes_the_root_manifest_hash() {
    let repo = repository(&[
        (
            "composer.json",
            r#"{"name":"vendor/app","version":"1.0.0"}"#,
        ),
        (
            "bumpthis.toml",
            "[[version-files]]\npath='composer.json'\nupdater='json'\nkey='$.version'\n",
        ),
        (
            "composer.lock",
            r#"{"plugin-api-version":"2.6.0","content-hash":"476df71403f76b67a9837ca38773d8af","packages":[]}"#,
        ),
    ]);
    let result = repo.run("update-versions", &["composer.json=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        fs::read_to_string(repo.0.join("composer.lock"))
            .unwrap()
            .contains("136efe28bc026f0c97e4b13946fb77ac")
    );
}

#[test]
fn mobile_version_file_fixtures() {
    macro_rules! fixture {
        ($updater:literal, $name:literal) => {{
            let before = include_str!(concat!("fixtures/mobile/before/", $name));
            let after = include_str!(concat!("fixtures/mobile/after/", $name));
            let config = format!(
                "[[version-files]]\npath='{}'\nupdater='{}'",
                $name, $updater
            );
            let repo = repository(&[("bumpthis.toml", &config), ($name, before)]);
            let result = repo.run("update-versions", &[concat!($name, "=1.5.0")]);
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(fs::read(repo.0.join($name)).unwrap(), after.as_bytes());
        }};
    }
    fixture!("gradle-properties", "gradle.properties");
    fixture!("android", "build.gradle");
    fixture!("android", "build.gradle.kts");
    fixture!("xcode", "project.pbxproj");
    fixture!("plist", "Info.plist");
    fixture!("podspec", "Example.podspec");
}

#[test]
fn mobile_build_numbers_across_release_lines() {
    let repo = repository(&[
        (
            "bumpthis.toml",
            "version-files = [{path='app.gradle', updater='android'}, {path='sdk.gradle', updater='android', key='semver'}]\n[components.sdk]\npath='sdk'",
        ),
        ("app.gradle", "versionName '2.0.0'\nversionCode 51"),
        ("sdk.gradle", "versionName '1.4.0'\nversionCode 27"),
    ]);
    repo.git(&["branch", "maintenance"]);
    fs::write(
        repo.0.join("app.gradle"),
        "versionName '2.1.0'\nversionCode 96",
    )
    .unwrap();
    fs::write(
        repo.0.join("sdk.gradle"),
        "versionName '3.0.0'\nversionCode 3000000",
    )
    .unwrap();
    repo.git(&["add", "app.gradle", "sdk.gradle"]);
    repo.commit("feat: main release");
    repo.git(&["tag", "-a", "sdk-v2.1.0", "-m", "SDK release"]);
    repo.git(&["switch", "maintenance"]);
    for target in ["sdk.gradle=1.5.0", "sdk.gradle=3.0.0+build"] {
        let result = repo.run("update-versions", &["app.gradle=1.4.1", target]);
        assert!(!result.status.success());
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(
            message.contains("3000000") && message.contains("increment"),
            "{message}"
        );
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
    let result = repo.run("update-versions", &["app.gradle=1.4.1", "sdk.gradle=3.0.1"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["show", ":app.gradle"]),
        "versionName '1.4.1'\nversionCode 97"
    );
    assert_eq!(
        repo.git(&["show", ":sdk.gradle"]),
        "versionName '3.0.1'\nversionCode 3000001"
    );
    repo.commit("chore: record release");
    for (version, why) in [
        ("1.4.1", "must exceed"),
        ("1.1000.0", "minor must be in 0..=999"),
    ] {
        let result = repo.run(
            "update-versions",
            &["app.gradle=1.4.2", &format!("sdk.gradle={version}")],
        );
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains(why));
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn mobile_gradle_project_versions_support_groovy_and_kotlin() {
    let repo = repository(&[
        (
            "bumpthis.toml",
            "version-files = [{path='build.gradle', updater='gradle'}, {path='build.gradle.kts', updater='gradle'}]",
        ),
        ("build.gradle", "version '1.0.0' // project version\r\n"),
        ("build.gradle.kts", "version = \"1.0.0\""),
    ]);
    let result = repo.run(
        "update-versions",
        &["build.gradle=1.1.0", "build.gradle.kts=1.1.0"],
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        fs::read(repo.0.join("build.gradle")).unwrap(),
        b"version '1.1.0' // project version\r\n"
    );
    assert_eq!(
        repo.git(&["show", ":build.gradle.kts"]),
        "version = \"1.1.0\""
    );
}

#[test]
fn mixed_ecosystem_roots_keep_the_existing_npm_component() {
    for (path, body) in [
        (
            "composer.json",
            r#"{"name":"vendor/app","version":"1.0.0"}"#,
        ),
        ("go.mod", "module example.com/cli\n"),
        (
            "sfdx-project.json",
            r#"{"packageDirectories":[{"package":"widgets","default":true,"versionNumber":"1.0.0.NEXT"}]}"#,
        ),
    ] {
        let repo = repository(&[
            ("package.json", r#"{"name":"frontend","version":"1.0.0"}"#),
            (path, body),
        ]);
        let components = repo.run("components", &[]);
        assert!(
            components.status.success(),
            "{}",
            String::from_utf8_lossy(&components.stderr)
        );
        assert!(String::from_utf8_lossy(&components.stdout).contains("frontend"));
        let update = repo.run("update-versions", &["package.json=2.3.4"]);
        assert!(
            update.status.success(),
            "{}",
            String::from_utf8_lossy(&update.stderr)
        );
        assert_eq!(
            repo.git(&["diff", "--cached", "--name-only"]),
            "package.json"
        );
    }
}

#[test]
fn more_lockfiles_rejects_an_exact_composer_consumer_pin_before_staging() {
    let repo = repository(&[
        (
            "lib/composer.json",
            r#"{"name":"vendor/lib","version":"1.0.0"}"#,
        ),
        (
            "app/composer.json",
            r#"{"name":"vendor/app","repositories":[{"type":"path","url":"../lib"}],"require":{"vendor/lib":"1.0.0"}}"#,
        ),
        (
            "app/composer.lock",
            include_str!("fixtures/more-lockfiles/composer.lock"),
        ),
        (
            "bumpthis.toml",
            "[[version-files]]\npath='lib/composer.json'\nupdater='json'\nkey='$.version'\n",
        ),
    ]);
    let result = repo.run("update-versions", &["lib/composer.json=2.0.0"]);
    assert!(!result.status.success());
    let message = String::from_utf8_lossy(&result.stderr);
    for expected in ["app/composer.json", "vendor/lib", "1.0.0"] {
        assert!(message.contains(expected), "{message}");
    }
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn more_lockfiles_yarn_classic_tracks_file_dependency_without_workspaces() {
    let lock = include_str!("fixtures/more-lockfiles/yarn-classic.lock");
    let repo = repository(&[
        ("package.json", r#"{"dependencies":{"lib":"file:lib"}}"#),
        ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
        ("yarn.lock", lock),
    ]);
    let result = repo.run("update-versions", &["lib/package.json=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["show", ":yarn.lock"]),
        lock.replace("1.0.0", "2.0.0").trim_end()
    );
}

#[test]
fn nested_poetry_lock_updates_the_owner_content_hash() {
    let old = "9a4858eb45a6066bb703f92d8c02e169257ac2c6a01031fed082d5ac6a0ceda8";
    let new = "12b89000115315946690aae6960b6e15a2ec65debc36f4903b699b9c6ab49154";
    let lock = include_str!("fixtures/more-lockfiles/poetry.lock").replace(
        "content-hash = \"abcdef\"",
        &format!("content-hash = \"{old}\""),
    );
    let repo = repository(&[
        (
            "lib/pyproject.toml",
            "[project]\nname='lib'\nversion='1.0.0'\n",
        ),
        (
            "app/pyproject.toml",
            "[project]\nname='app'\nversion='0.1.0'\ndependencies=['lib==1.0.0']\n",
        ),
        ("app/poetry.lock", &lock),
    ]);
    let out = repo.run("update-versions", &["lib/pyproject.toml=2.0.0"]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        repo.git(&["show", ":app/pyproject.toml"])
            .contains("lib==2.0.0")
    );
    assert_eq!(
        repo.git(&["show", ":app/poetry.lock"]),
        lock.replace(old, new).replace("1.0.0", "2.0.0").trim_end()
    );
}

#[test]
fn more_lockfiles_poetry_preserves_markers_on_conditional_requirements() {
    let lock = include_str!("fixtures/more-lockfiles/poetry.lock").replace(
        r#"lib = "^1.0.0""#,
        r#"lib = {version = "==1.0.0", markers = "python_version >= '3.10'"}"#,
    );
    let helper = "[project]\nname='helper'\nversion='0.1.0'\ndependencies=[\"lib==1.0.0; python_version >= '3.10'\"]\n";
    let repo = repository(&[
        (
            "lib/pyproject.toml",
            "[project]\nname='lib'\nversion='1.0.0'\n",
        ),
        ("helper/pyproject.toml", helper),
        (
            "app/pyproject.toml",
            "[tool.poetry.dependencies]\nhelper={path='../helper'}\n",
        ),
        ("app/poetry.lock", &lock),
    ]);
    let result = repo.run("update-versions", &["lib/pyproject.toml=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["show", ":helper/pyproject.toml"]),
        helper.replace("1.0.0", "2.0.0").trim_end()
    );
    assert_eq!(
        repo.git(&["show", ":app/poetry.lock"]),
        lock.replace("1.0.0", "2.0.0").trim_end()
    );
}

#[test]
fn more_lockfiles_poetry_finds_classic_package_metadata() {
    let lock = include_str!("fixtures/more-lockfiles/poetry.lock");
    let repo = repository(&[
        (
            "lib/pyproject.toml",
            "[tool.poetry]\nname='lib'\nversion='1.0.0'\n",
        ),
        (
            "app/pyproject.toml",
            "[tool.poetry.dependencies]\nlib={path='../lib'}\n",
        ),
        ("app/poetry.lock", lock),
        (
            "bumpthis.toml",
            "[[version-files]]\npath='lib/pyproject.toml'\nupdater='toml'\nkey='$.tool.poetry.version'\n",
        ),
    ]);
    let result = repo.run("update-versions", &["lib/pyproject.toml=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["show", ":app/poetry.lock"]),
        lock.replace("1.0.0", "2.0.0").trim_end()
    );
}

#[test]
fn more_lockfiles_yarn_berry_finds_an_unnamed_private_root() {
    let lock = include_str!("fixtures/more-lockfiles/yarn-berry.lock")
        .replace("app@workspace:.", "root-workspace-0b6124@workspace:.");
    let repo = repository(&[
        (
            "package.json",
            r#"{"private":true,"workspaces":["lib"],"dependencies":{"lib":"workspace:^1.0.0"}}"#,
        ),
        ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
        ("yarn.lock", &lock),
    ]);
    let result = repo.run("update-versions", &["lib/package.json=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["show", ":yarn.lock"]),
        lock.replace("1.0.0", "2.0.0").trim_end()
    );
}

#[test]
fn more_lockfiles_composer_hash_encodes_empty_requirement_maps() {
    let lock = r#"{"plugin-api-version":"2.9.0","content-hash":"e9f5416ec3e64ebae8b8996e52647328","packages":[]}"#;
    let repo = repository(&[
        (
            "composer.json",
            r#"{"name":"vendor/app","version":"1.0.0","require":{}}"#,
        ),
        (
            "bumpthis.toml",
            "[[version-files]]\npath='composer.json'\nupdater='json'\nkey='$.version'\n",
        ),
        ("composer.lock", lock),
    ]);
    let result = repo.run("update-versions", &["composer.json=2.0.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        repo.git(&["show", ":composer.lock"]),
        lock.replace(
            "e9f5416ec3e64ebae8b8996e52647328",
            "a501e7d8275704219b3bc6875d65a9ec"
        )
    );
}

#[test]
fn go_runtime_assignment_cannot_substitute_for_a_declaration() {
    let repo = repository(&[
        (
            "bumpthis.toml",
            "version-files = [{ path = 'version.go', updater = 'go', key = 'Version' }]",
        ),
        (
            "version.go",
            "package tool\nvar Version = runtime.Version()\nfunc override() {\n Version = \"1.0.0\"\n}\n",
        ),
    ]);
    let result = repo.run("update-versions", &["version.go=2.3.4"]);
    assert!(!result.status.success());
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
}

#[test]
fn incompatible_build_metadata_is_rejected_before_staging() {
    for (path, body, updater, key) in [
        ("DESCRIPTION", "Version: 1.0.0", "r", ""),
        ("version.rb", "VERSION = '1.0.0'", "ruby", ""),
        (
            "Gemfile.lock",
            "    widget (1.0.0)",
            "gemfile-lock",
            ", key = 'widget'",
        ),
        (
            "sfdx-project.json",
            r#"{"packageDirectories":[{"default":true,"versionNumber":"1.0.0.NEXT"}]}"#,
            "sfdx",
            "",
        ),
    ] {
        let config = format!("version-files = [{{path = '{path}', updater = '{updater}'{key}}}]");
        let repo = repository(&[("bumpthis.toml", &config), (path, body)]);
        let result = repo.run("update-versions", &[&format!("{path}=2.3.4+ci.7")]);
        assert!(!result.status.success(), "{path}");
        assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
    }
}

#[test]
fn mobile_tagged_kotlin_counter_is_read_or_rejected() {
    let path = "build.gradle.kts";
    let config = "version-files = [{path='build.gradle.kts', updater='android'}]";
    let repo = repository(&[("bumpthis.toml", config)]);
    repo.git(&["tag", "v0.1.0"]);
    fs::write(repo.0.join(path), "versionName = \"0.2.0\"").unwrap();
    repo.git(&["add", path]);
    repo.commit("feat: introduce app");
    repo.git(&["tag", "v0.2.0"]);
    fs::write(
        repo.0.join(path),
        "versionName = \"1.0.0\"\nversionCode = 5_1",
    )
    .unwrap();
    repo.git(&["add", path]);
    repo.commit("feat: introduce build number");
    let maintenance = repo.git(&["rev-parse", "HEAD"]);
    for (tag, code) in [("v2.0.0", "1_000"), ("v2.0.1", "buildNumber()")] {
        repo.git(&["switch", "--detach", &maintenance]);
        fs::write(
            repo.0.join(path),
            format!("versionName = \"2.0.0\"\nversionCode = {code}"),
        )
        .unwrap();
        repo.git(&["add", path]);
        repo.commit("feat: main release");
        repo.git(&["tag", tag]);
        repo.git(&["switch", "--detach", &maintenance]);
        let result = repo.run("update-versions", &["build.gradle.kts=1.1.0"]);
        if code == "1_000" {
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                repo.git(&["show", ":build.gradle.kts"]),
                "versionName = \"1.1.0\"\nversionCode = 1001"
            );
            repo.commit("chore: record maintenance build");
        } else {
            assert!(!result.status.success());
            let message = String::from_utf8_lossy(&result.stderr);
            assert!(
                message.contains("build.gradle.kts") && message.contains("versionCode"),
                "{message}"
            );
            assert_eq!(repo.git(&["status", "--porcelain"]), "");
        }
    }
}

#[test]
fn mobile_gradle_selects_only_the_project_scope() {
    let config = "version-files = [{path='build.gradle.kts', updater='gradle'}]";
    let nested = "publishing { publications { create<MavenPublication>(\"legacy\") {\n  version = \"4.0.0\"\n} } }\ndependencies {\n  version { strictly(\"2.0.0\") } // }\n}\n";
    for project in ["", "version = \"1.0.0\"\n"] {
        let source = format!("{nested}{project}");
        let repo = repository(&[("bumpthis.toml", config), ("build.gradle.kts", &source)]);
        let result = repo.run("update-versions", &["build.gradle.kts=1.1.0"]);
        if project.is_empty() {
            assert!(String::from_utf8_lossy(&result.stderr).contains("Missing"));
            assert_eq!(repo.git(&["status", "--porcelain"]), "");
        } else {
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                fs::read_to_string(repo.0.join("build.gradle.kts")).unwrap(),
                format!("{nested}version = \"1.1.0\"\n")
            );
        }
    }
}

#[test]
fn mobile_gradle_accepts_one_shared_project_version() {
    let config = "version-files = [{path='build.gradle', updater='gradle'}]";
    let shared = "allprojects {\n  publishing { publications {\n    version = '4.0'\n  } }\n  version = '1.0'\n}\n";
    for root in ["", "version = '1.0'\n"] {
        let source = format!("{root}{shared}");
        let repo = repository(&[("bumpthis.toml", config), ("build.gradle", &source)]);
        let result = repo.run("update-versions", &["build.gradle=1.1.0"]);
        if root.is_empty() {
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(
                fs::read_to_string(repo.0.join("build.gradle")).unwrap(),
                shared.replace("'1.0'", "'1.1.0'")
            );
        } else {
            assert!(!result.status.success());
            assert!(String::from_utf8_lossy(&result.stderr).contains("Ambiguous"));
            assert_eq!(repo.git(&["status", "--porcelain"]), "");
        }
    }
}

#[test]
fn mobile_podspec_skips_heredoc_description() {
    let config = "version-files = [{path='Kit.podspec', updater='podspec'}]";
    let description =
        "  s.description = <<-DESC\n    It's a framework.\n    s.version = '4.0.0'\n  DESC\n";
    let source = format!("Pod::Spec.new do |s|\n{description}  s.version = '1.0.0'\nend\n");
    let repo = repository(&[("bumpthis.toml", config), ("Kit.podspec", &source)]);
    let result = repo.run("update-versions", &["Kit.podspec=1.1.0"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("Kit.podspec")).unwrap(),
        source.replace("'1.0.0'", "'1.1.0'")
    );
}
