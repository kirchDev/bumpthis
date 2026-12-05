mod support;

use serde_json::{Value, json};
use std::fs;
use support::Repo;

fn data(repo: &Repo, command: &str, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    let out = repo.run(command, &args);
    assert!(out.status.success(), "{out:?}");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["command"], command);
    doc["data"].clone()
}

#[test]
fn lists_single_implicit_and_configured_components() {
    for (config, name, tag, file, bump, next) in [
        ("", ".", "v2.3.4", "file", "minor", Some("2.4.0")),
        (
            "[components.api]",
            "api",
            "api-v2.3.4",
            "outside",
            "none",
            None,
        ),
        (
            "[components.api]\npath='.'\ntag-template='r/{version}'",
            "api",
            "r/2.3.4",
            "file",
            "minor",
            Some("2.4.0"),
        ),
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        repo.git(&["tag", tag]);
        fs::write(repo.0.join(file), "content").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: extend");
        let result = data(&repo, "components", &[]);
        let rows = result["components"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["name"], name);
        assert_eq!(rows[0]["currentVersion"], "2.3.4");
        assert_eq!(rows[0]["nextVersion"], json!(next));
        assert_eq!(rows[0]["bump"], bump);
        assert_eq!(rows[0]["pending"], next.is_some());
        let human = repo.run("components", &[]);
        assert!(human.status.success());
        let text = String::from_utf8(human.stdout).unwrap();
        for field in [name, "2.3.4", next.unwrap_or("No release pending"), bump] {
            assert!(text.contains(field), "{text}");
        }
    }
}

#[test]
fn attributes_renames_and_shared_commits_to_the_deepest_root_in_each_release_range() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "[components.parent]\npath='./pkg'\n[components.nested]\npath='pkg/api'\n[components.web]\n[components.idle]\n").unwrap();
    for dir in ["pkg/api", "web", "pkg-extra"] {
        fs::create_dir_all(repo.0.join(dir)).unwrap();
    }
    fs::write(repo.0.join("web/old"), "original").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["parent-v1.2.3", "nested-v2.0.0", "idle-v4.0.0"] {
        repo.git(&["tag", tag]);
    }
    fs::write(repo.0.join("pkg/api/new"), "feature").unwrap();
    fs::write(repo.0.join("pkg/file"), "feature").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: extend parent and child");
    repo.git(&["tag", "parent-v1.3.0"]);
    repo.git(&["tag", "web-v3.0.0"]);
    repo.git(&["mv", "web/old", "pkg/api/moved"]);
    repo.commit("fix: move asset");
    fs::write(repo.0.join("pkg-extra/read me"), "unowned").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat!: unrelated change");
    let result = data(&repo, "components", &["--path", "pkg/api"]);
    let rows = result["components"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    for (row, (name, current, next, bump)) in rows.iter().zip([
        ("idle", "4.0.0", None, "none"),
        ("nested", "2.0.0", Some("2.1.0"), "minor"),
        ("parent", "1.3.0", None, "none"),
        ("web", "3.0.0", Some("3.0.1"), "patch"),
    ]) {
        assert_eq!(row["name"], name);
        assert_eq!(row["currentVersion"], current);
        assert_eq!(row["nextVersion"], json!(next), "{row}");
        assert_eq!(row["bump"], bump);
        assert_eq!(
            data(&repo, "next", &["--component", name])["nextVersion"],
            json!(next)
        );
    }
    assert_eq!(result["unassignedPaths"], json!(["pkg-extra/read me"]));
    let out = repo.run("components", &[]);
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("pkg-extra/read me")
    );
}

#[test]
fn only_resolution_paths_count_for_a_merge_and_the_merge_stays_visible() {
    for mode in ["clean", "manual", "conflict"] {
        let repo = Repo::new();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[components.web]\n[components.api]",
        )
        .unwrap();
        for dir in ["web", "api"] {
            fs::create_dir(repo.0.join(dir)).unwrap();
            fs::write(repo.0.join(dir).join("file"), "base").unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        for tag in ["api-v1.0.0", "web-v2.0.0"] {
            repo.git(&["tag", tag]);
        }
        let base = repo.git(&["branch", "--show-current"]);
        repo.git(&["switch", "-qc", "topic"]);
        fs::write(repo.0.join("web/file"), "side").unwrap();
        if mode == "conflict" {
            fs::write(repo.0.join("api/file"), "their choice").unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("fix: topic");
        repo.git(&["switch", "-q", &base]);
        fs::write(repo.0.join("api/file"), "our choice").unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: prepare");
        repo.git(&["merge", "--no-ff", "--no-commit", "-X", "ours", "topic"]);
        if mode == "manual" {
            fs::write(repo.0.join("api/file"), "manual edit").unwrap();
            repo.git(&["add", "."]);
        }
        repo.commit("feat!: integration");
        let merge = repo.git(&["rev-parse", "HEAD"]);
        let result = data(&repo, "components", &[]);
        for (row, name, bump) in [
            (0, "api", if mode == "clean" { "none" } else { "major" }),
            (1, "web", "patch"),
        ] {
            assert_eq!(result["components"][row]["bump"], bump, "{mode} {name}");
            let report = data(&repo, "explain", &["--component", name]);
            let entry = report["commits"].as_array().unwrap().last().unwrap();
            assert_eq!(entry["id"], merge, "{mode} {name}");
            let expected = if name == "api" && mode != "clean" {
                "major"
            } else {
                "none"
            };
            assert_eq!(entry["bump"], expected, "{mode} {name}");
        }
    }
}

#[test]
fn octopus_merge_uses_every_parent_before_attributing_its_resolution() {
    for edit in [false, true] {
        let repo = Repo::new();
        fs::write(
            repo.0.join("bumpthis.toml"),
            "[components.root]\npath='.'\n[components.web]\n[components.api]",
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        let base = repo.git(&["branch", "--show-current"]);
        for name in ["root", "api", "web"] {
            repo.git(&["tag", &format!("{name}-v1.0.0")]);
        }
        for name in ["web", "api"] {
            repo.git(&["switch", "-qc", name, &base]);
            fs::create_dir(repo.0.join(name)).unwrap();
            fs::write(repo.0.join(name).join("file"), name).unwrap();
            repo.git(&["add", "."]);
            repo.commit("fix: topic");
        }
        repo.git(&["switch", "-q", &base]);
        fs::write(repo.0.join("guide"), "first parent").unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: prepare");
        repo.git(&["merge", "--no-ff", "--no-commit", "web", "api"]);
        if edit {
            fs::write(repo.0.join("guide"), "resolution").unwrap();
            repo.git(&["add", "."]);
        }
        repo.commit("feat: integrate topics");
        let result = data(&repo, "components", &[]);
        for (row, expected) in result["components"].as_array().unwrap().iter().zip([
            "patch",
            if edit { "minor" } else { "none" },
            "patch",
        ]) {
            assert_eq!(row["bump"], expected, "{edit} {row}");
        }
        assert_eq!(result["unassignedPaths"], json!([]));
    }
}

#[test]
fn repository_can_opt_into_dependent_releases() {
    for (setting, expected) in [("", "none"), ("bump-dependents = true\n", "patch")] {
        let repo = Repo::new();
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("{setting}[components.api]\n[components.web]"),
        )
        .unwrap();
        for (dir, manifest) in [
            ("api", json!({"name":"@app/sdk"})),
            (
                "web",
                json!({"name":"client","peerDependencies":{"@app/sdk":"^1"}}),
            ),
        ] {
            fs::create_dir(repo.0.join(dir)).unwrap();
            fs::write(repo.0.join(dir).join("package.json"), manifest.to_string()).unwrap();
        }
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        for name in ["api", "web"] {
            repo.git(&["tag", &format!("{name}-v1.0.0")]);
        }
        fs::write(repo.0.join("api/file"), "new").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: extend API");
        assert_eq!(
            data(&repo, "components", &[])["components"][1]["bump"],
            expected
        );
        assert_eq!(
            data(&repo, "next", &["--component", "web"])["bump"],
            expected
        );
    }
}

#[test]
fn explains_dependency_chains_through_cycles_and_preserves_direct_bumps() {
    let repo = Repo::new();
    let mut config = "bump-dependents = true\n".to_string();
    for (name, deps) in [
        ("base", json!({"middle":"*"})),
        ("middle", json!({"base":"*"})),
        ("leaf", json!({"middle":"*"})),
        ("other", json!({"base":"*"})),
        ("idle", json!({"idle":"*"})),
    ] {
        config.push_str(&format!("[components.{name}]\n"));
        fs::create_dir(repo.0.join(name)).unwrap();
        fs::write(
            repo.0.join(name).join("package.json"),
            json!({"name":name,"dependencies":deps}).to_string(),
        )
        .unwrap();
    }
    fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for name in ["base", "middle", "leaf", "other", "idle"] {
        repo.git(&["tag", &format!("{name}-v1.0.0")]);
    }
    fs::write(repo.0.join("base/file"), "base").unwrap();
    fs::write(repo.0.join("other/file"), "other").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: extend both packages");
    for (name, next) in [
        ("base", Some("1.1.0")),
        ("middle", Some("1.0.1")),
        ("leaf", Some("1.0.1")),
        ("other", Some("1.1.0")),
        ("idle", None),
    ] {
        assert_eq!(
            data(&repo, "next", &["--component", name])["nextVersion"],
            json!(next)
        );
    }
    let report = data(&repo, "explain", &["--component", "leaf"]);
    assert_eq!(
        report["dependencyPaths"],
        json!([["base", "middle", "leaf"]])
    );
    assert_eq!(report["decidingCommit"], Value::Null);
    let out = repo.run("explain", &["--component", "leaf"]);
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("base -> middle -> leaf")
    );
}

#[test]
fn reads_internal_runtime_build_and_optional_development_edges() {
    for include_dev in [false, true] {
        let repo = Repo::new();
        let mut config =
            format!("bump-dependents = true\ninclude-dev-dependencies = {include_dev}\n");
        fs::write(repo.0.join("Cargo.toml"), "[workspace]\nmembers=['base','rust','dev']\n[workspace.dependencies]\nrenamed={package='engine',path='base'}\n").unwrap();
        for (dir, filename, content) in [
            (
                "base",
                "Cargo.toml",
                "[package]\nname='engine'\nversion='1.0.0'",
            ),
            (
                "rust",
                "Cargo.toml",
                "[package]\nname='builder'\n[target.'cfg(unix)'.build-dependencies]\nrenamed.workspace=true",
            ),
            (
                "dev",
                "Cargo.toml",
                "[package]\nname='harness'\n[dev-dependencies]\nengine={path='../base'}",
            ),
            (
                "foreign",
                "Cargo.toml",
                "[package]\nname='unrelated'\n[dependencies]\nengine={path='../outside'}",
            ),
            (
                "base",
                "pyproject.toml",
                "[project]\nname='My_Lib'\nversion='1.0.0'",
            ),
            (
                "wheel",
                "pyproject.toml",
                "[project]\nname='wheel-app'\n[build-system]\nrequires=['my.lib >= 1']",
            ),
            (
                "pydev",
                "pyproject.toml",
                "[project]\nname='tests'\n[dependency-groups]\ntest=['my-lib[extra]']",
            ),
            ("base", "package.json", r#"{"name":"@app/lib"}"#),
            (
                "client",
                "package.json",
                r#"{"name":"client","optionalDependencies":{"lib":"npm:@app/lib@^1"}}"#,
            ),
            (
                "jsdev",
                "package.json",
                r#"{"name":"tools","devDependencies":{"@app/lib":"workspace:*"}}"#,
            ),
        ] {
            if !repo.0.join(dir).exists() {
                fs::create_dir(repo.0.join(dir)).unwrap();
                config.push_str(&format!("[components.{dir}]\n"));
            }
            fs::write(repo.0.join(dir).join(filename), content).unwrap();
        }
        fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure");
        fs::write(repo.0.join("base/file"), "repair").unwrap();
        repo.git(&["add", "."]);
        repo.commit("fix: repair");
        for row in data(&repo, "components", &[])["components"]
            .as_array()
            .unwrap()
        {
            let name = row["name"].as_str().unwrap();
            let pending = match name {
                "base" | "rust" | "wheel" | "client" => true,
                "dev" | "pydev" | "jsdev" => include_dev,
                "foreign" => false,
                _ => panic!("unexpected component {name}"),
            };
            assert_eq!(
                row["pending"], pending,
                "{name} (include dev = {include_dev})"
            );
        }
    }
}
