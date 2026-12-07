use super::Repository;
use bumpthis_config::{Config, Updater, load_preview};
use serde_json::{Value, json};
use std::fs;

fn import(settings: Value, files: &[(&str, &str)]) -> Config {
    let repo = Repository::new();
    for (name, text) in files {
        let path = repo.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fs::write(
        repo.0.join("release-please-config.json"),
        settings.to_string(),
    )
    .unwrap();
    load_preview(&repo.0).unwrap().config
}

fn paths(config: &Config) -> Vec<&str> {
    let mut paths: Vec<_> = config
        .version_files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    paths.sort();
    paths
}

#[test]
fn helm_preserves_chart_tag_and_initial_release() {
    let config = import(
        json!({"release-type":"helm"}),
        &[("Chart.yaml", "name: widget\nversion: 0.1.0")],
    );
    let component = &config.components["widget"];
    assert_eq!(component.tag_template, "{component}-v{version}");
    assert_eq!(
        config.initial_version_for(Some(component)).as_str(),
        "1.0.0"
    );
}

#[test]
fn ruby_preserves_tag_separator_and_named_version_file() {
    let config = import(
        json!({"release-type":"ruby","component":"my-gem"}),
        &[("lib/my/gem/version.rb", ""), ("lib/other/version.rb", "")],
    );
    assert_eq!(paths(&config), ["lib/my/gem/version.rb"]);
    assert_eq!(
        config.components["my-gem"].tag_template,
        "{component}/v{version}"
    );
}

#[test]
fn go_updates_only_an_explicit_version_file() {
    let files = [("version.go", ""), ("pkg/custom.go", "")];
    assert!(paths(&import(json!({"release-type":"go"}), &files)).is_empty());
    assert_eq!(
        paths(&import(
            json!({"release-type":"go","version-file":"pkg/custom.go"}),
            &files
        )),
        ["pkg/custom.go"]
    );
}

#[test]
fn plain_java_has_no_implicit_pom() {
    let config = import(json!({"release-type":"java"}), &[("pom.xml", "<project/>")]);
    assert!(paths(&config).is_empty());
    assert!(
        config
            .import_notice(None)
            .unwrap()
            .unwrap()
            .contains("snapshot")
    );
}

#[test]
fn maven_includes_nested_inherited_version() {
    let config = import(
        json!({"release-type":"maven"}),
        &[
            ("pom.xml", "<project><version>1.0.0</version></project>"),
            (
                "sub/pom.xml",
                "<project><parent><version>1.0.0</version></parent></project>",
            ),
        ],
    );
    assert_eq!(paths(&config), ["pom.xml", "sub/pom.xml"]);
    assert!(
        config
            .version_files
            .iter()
            .find(|f| f.path == "sub/pom.xml")
            .unwrap()
            .key
            .as_deref()
            .unwrap()
            .contains("parent")
    );
}

#[test]
fn python_selects_project_initializers_and_version_modules() {
    let config = import(
        json!({"release-type":"python","component":"release-name"}),
        &[
            (
                "pyproject.toml",
                "[project]\nname='my-pkg'\nversion='1.0.0'",
            ),
            ("src/my_pkg/__init__.py", "__version__ = '1.0.0'"),
            ("tests/old/__init__.py", "__version__ = '1.0.0'"),
            ("src/my_pkg/version.py", "__version__ = '1.0rc1'"),
        ],
    );
    assert_eq!(
        paths(&config),
        ["src/my_pkg/__init__.py", "src/my_pkg/version.py"]
    );
}

#[test]
fn php_uses_version_file_with_unversioned_composer() {
    let config = import(
        json!({"release-type":"php"}),
        &[
            ("composer.json", r#"{"name":"vendor/app"}"#),
            ("VERSION", "1.0.0"),
        ],
    );
    assert_eq!(paths(&config), ["VERSION"]);
    assert_eq!(config.version_files[0].updater, Updater::Plain);
}

#[test]
fn terraform_selects_blueprint_metadata_and_reports_readme_constraints() {
    let config = import(
        json!({"release-type":"terraform-module"}),
        &[
            ("metadata.yaml", ""),
            ("modules/a/metadata.yaml", ""),
            ("modules/a/README.md", ""),
        ],
    );
    assert_eq!(paths(&config), ["metadata.yaml", "modules/a/metadata.yaml"]);
    assert!(
        config
            .version_files
            .iter()
            .all(|f| f.key.as_deref() == Some("$.spec.info.version"))
    );
    assert!(
        config
            .import_notice(None)
            .unwrap()
            .unwrap()
            .contains("modules/a/README.md")
    );
}

#[test]
fn ocaml_walks_package_files_outside_esy_lock() {
    let config = import(
        json!({"release-type":"ocaml"}),
        &[
            ("lib/a.opam", ""),
            ("lib/esy.json", r#"{"version":"1.0.0"}"#),
            ("esy.lock/lib/a.opam", ""),
            ("lib/config.json", "{}"),
        ],
    );
    assert_eq!(paths(&config), ["lib/a.opam", "lib/esy.json"]);
}

#[test]
fn bazel_uses_custom_module_file() {
    let config = import(
        json!({"release-type":"bazel","version-file":"custom.bazel"}),
        &[("custom.bazel", ""), ("MODULE.bazel", "")],
    );
    assert_eq!(paths(&config), ["custom.bazel"]);
    assert!(config.import_notice(None).is_ok());
}

#[test]
fn expo_reads_sdk_from_dev_dependencies() {
    let config = import(
        json!({"release-type":"expo"}),
        &[
            ("package.json", r#"{"devDependencies":{"expo":"~54.0.0"}}"#),
            ("app.json", "{}"),
        ],
    );
    assert_eq!(config.version_files[0].key.as_deref(), Some("~54.0.0"));
}

#[test]
fn release_me_component_files_replace_defaults() {
    let repo = Repository::new();
    fs::write(repo.0.join("release-me.yaml"),"files: [{path: unused.go, updater: go, key: Version}]\ncomponents:\n  lib: {path: lib, files: [{path: lib/version.go, updater: go, key: Version}]}").unwrap();
    let config = load_preview(&repo.0).unwrap().config;
    assert_eq!(paths(&config), ["lib/version.go"]);
}

#[test]
fn krm_import_selects_only_blueprint_attribution() {
    let config = import(
        json!({"release-type":"krm-blueprint"}),
        &[
            ("deployment.yaml", "image: registry/cnrm/tool/v1.0.0:prod"),
            (
                "blueprint.yaml",
                "metadata:\n  annotations:\n    cnrm.cloud.google.com/blueprint: cnrm/tool/v1.0.0\n",
            ),
        ],
    );
    assert_eq!(paths(&config), ["blueprint.yaml"]);
}

#[test]
fn inherited_files_belong_to_the_component_that_selected_them() {
    let repo = Repository::new();
    fs::write(repo.0.join("release-me.yaml"), "files: [{path: web/VERSION, updater: plain}]\ncomponents:\n  api: {path: api}\n  web: {path: web, files: []}").unwrap();
    let config = load_preview(&repo.0).unwrap().config;
    assert_eq!(paths(&config), ["web/VERSION"]);
    assert_eq!(config.version_files[0].component.as_deref(), Some("api"));
}

#[test]
fn strict_jsonpath_operators_are_translated_and_unsupported_filters_reported() {
    let key = r#"$.packages[?(@.name === "x!==y" && @.type !== "old")].version"#;
    let config = import(
        json!({"extra-files":[
            {"path":"data.json","type":"json","jsonpath":key},
            {"path":"bad.json","type":"json","jsonpath":"$.a[?(@.v.match(/foo/))]"}
        ]}),
        &[],
    );
    assert_eq!(paths(&config), ["data.json"]);
    assert_eq!(
        config.version_files[0].key.as_deref(),
        Some(r#"$.packages[?(@.name == "x!==y" && @.type != "old")].version"#)
    );
    let notice = config.import_notice(None).unwrap().unwrap();
    assert!(
        notice.contains("bad.json") && notice.contains("not migrated"),
        "{notice}"
    );
}

#[test]
fn extra_file_braces_select_existing_alternatives() {
    let config = import(
        json!({"extra-files":[{"path":"{meta,extra}.json","glob":true,"type":"json","jsonpath":"$.version"}]}),
        &[("meta.json", "{}"), ("other.json", "{}")],
    );
    assert_eq!(paths(&config), ["meta.json"]);
}

#[test]
fn python_skips_an_initializer_that_reexports_the_version() {
    let config = import(
        json!({"release-type":"python","component":"widget"}),
        &[
            ("src/widget/__init__.py", "from .version import __version__"),
            ("src/widget/version.py", "__version__ = '1.0rc1'"),
        ],
    );
    assert_eq!(paths(&config), ["src/widget/version.py"]);
}
