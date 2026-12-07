mod support;

use serde_json::{Value, json};
use std::fs;
use support::Repo;

fn workspace() -> Repo {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "[linked-groups]\nsuite=['cli','lib']\n[components.cli]\ntag-template='v{version}'\n[components.lib]\n[components.other]\n").unwrap();
    for name in ["cli", "lib", "other"] {
        fs::create_dir(repo.0.join(name)).unwrap();
        fs::write(
            repo.0.join(name).join("package.json"),
            json!({"name":name,"version":"1.0.0"}).to_string(),
        )
        .unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo
}

fn data(repo: &Repo, command: &str, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    let out = repo.run(command, &args);
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["data"].clone()
}

#[test]
fn predicts_every_member_from_the_highest_bump() {
    for (message, bump, next) in [
        ("chore: tidy", "none", None),
        ("fix: repair", "patch", Some("1.0.1")),
        ("feat: extend", "minor", Some("1.1.0")),
        ("feat!: replace", "major", Some("2.0.0")),
    ] {
        let repo = workspace();
        for tag in ["v1.0.0", "lib-v1.0.0"] {
            repo.git(&["tag", tag]);
        }
        if matches!(bump, "minor" | "major") {
            fs::write(repo.0.join("cli/file"), "fix").unwrap();
            repo.git(&["add", "."]);
            repo.commit("fix: repair CLI");
        }
        fs::write(repo.0.join("lib/file"), "change").unwrap();
        repo.git(&["add", "."]);
        repo.commit(message);
        let rows = data(&repo, "components", &[])["components"].clone();
        for (i, name) in ["cli", "lib"].into_iter().enumerate() {
            assert_eq!(rows[i]["name"], name);
            assert_eq!(rows[i]["bump"], bump);
            assert_eq!(
                data(&repo, "next", &["--component", name])["nextVersion"],
                json!(next)
            );
        }
        assert_eq!(rows[2]["nextVersion"], Value::Null);
        if next.is_some() {
            for name in ["cli", "lib"] {
                assert_eq!(
                    data(&repo, "explain", &["--component", name])["decidingMember"],
                    "lib"
                );
                let out = repo.run("explain", &["--component", name]);
                assert!(
                    String::from_utf8(out.stdout)
                        .unwrap()
                        .contains("Deciding member: lib")
                );
            }
        }
    }
}

#[test]
fn rejects_divergent_or_partly_missing_baselines_even_when_idle() {
    for lib_tag in [Some("lib-v1.2.0"), None] {
        let repo = workspace();
        repo.git(&["tag", "v0.0.0"]);
        if let Some(tag) = lib_tag {
            repo.git(&["tag", tag]);
        }
        for (command, args) in [
            ("components", vec!["--json"]),
            ("next", vec!["--component", "cli", "--json"]),
        ] {
            let out = repo.run(command, &args);
            assert!(!out.status.success());
            let err = serde_json::from_slice::<Value>(&out.stdout).unwrap()["error"].clone();
            assert_eq!(err["code"], "release.inconsistent_baselines");
            for detail in [
                "suite",
                "lib",
                "cli",
                "0.0.0",
                lib_tag.map_or("untagged", |_| "1.2.0"),
            ] {
                assert!(err["message"].as_str().unwrap().contains(detail), "{err}");
            }
            assert!(err["suggestion"].as_str().unwrap().contains("tag"));
        }
    }
}

#[test]
fn plans_each_custom_tag_and_the_common_first_version() {
    let repo = workspace();
    assert_eq!(data(&repo, "components", &[])["releasePlan"], json!([]));
    fs::write(repo.0.join("lib/file"), "feature").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: first release");
    let expected = json!([{"group":"suite","nextVersion":"0.1.0","members":[{"component":"cli","tag":"v0.1.0"},{"component":"lib","tag":"lib-v0.1.0"}]}]);
    assert_eq!(data(&repo, "components", &[])["releasePlan"], expected);
    let human = String::from_utf8(repo.run("components", &[]).stdout).unwrap();
    for tag in ["v0.1.0", "lib-v0.1.0"] {
        assert!(human.contains(tag));
    }
    assert!(repo.git(&["tag", "-l"]).is_empty());
}

#[test]
fn stages_the_whole_group_using_committed_configuration_or_leaves_it_intact() {
    for missing in [false, true] {
        let repo = workspace();
        for tag in ["v1.0.0", "lib-v1.0.0"] {
            repo.git(&["tag", tag]);
        }
        let config_path = repo.0.join("bumpthis.toml");
        let config = fs::read_to_string(&config_path).unwrap();
        fs::write(
            config_path,
            format!("{config}\n[version-markers]\n'cli/package.json' = ['# explicit only']\n"),
        )
        .unwrap();
        if missing {
            repo.git(&["rm", "lib/package.json"]);
        }
        fs::write(repo.0.join("cli/file"), "feature").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: extend CLI");
        fs::write(repo.0.join("bumpthis.toml"), "[components.other]").unwrap();
        let out = repo.run("update-versions", &["--group", "suite", "--json"]);
        let doc = serde_json::from_slice::<Value>(&out.stdout).unwrap();
        if missing {
            assert!(!out.status.success());
            assert!(doc["error"]["message"].as_str().unwrap().contains("lib"));
            assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
        } else {
            assert!(out.status.success(), "{doc}");
            assert_eq!(
                doc["data"]["files"],
                json!(["cli/package.json", "lib/package.json"])
            );
            for (name, version) in [("cli", "1.1.0"), ("lib", "1.1.0"), ("other", "1.0.0")] {
                let staged = repo.git(&["show", &format!(":{name}/package.json")]);
                assert_eq!(
                    serde_json::from_str::<Value>(&staged).unwrap()["version"],
                    version
                );
            }
            assert_eq!(repo.git(&["tag", "-l"]), "lib-v1.0.0\nv1.0.0");
        }
    }
}

#[test]
fn propagates_dependency_bumps_across_linked_groups_in_both_directions() {
    for (consumer, dependency, changed, driver, bump, other) in [
        ("other", "cli", "lib", "lib", "minor", "patch"),
        ("cli", "other", "other", "cli", "patch", "minor"),
    ] {
        let repo = workspace();
        let config = fs::read_to_string(repo.0.join("bumpthis.toml")).unwrap();
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("bump-dependents=true\n{config}"),
        )
        .unwrap();
        fs::write(
            repo.0.join(consumer).join("package.json"),
            json!({"name":consumer,"version":"1.0.0","dependencies":{dependency:"*"}}).to_string(),
        )
        .unwrap();
        repo.git(&["add", "."]);
        repo.commit("chore: configure dependencies");
        for tag in ["v1.0.0", "lib-v1.0.0", "other-v1.0.0"] {
            repo.git(&["tag", tag]);
        }
        fs::write(repo.0.join(changed).join("file"), "feature").unwrap();
        repo.git(&["add", "."]);
        repo.commit("feat: extend");
        let rows = data(&repo, "components", &[])["components"].clone();
        assert_eq!(rows[0]["bump"], bump);
        assert_eq!(rows[1]["bump"], bump);
        assert_eq!(rows[2]["bump"], other);
        let report = data(&repo, "explain", &["--component", "lib"]);
        assert_eq!(report["decidingMember"], driver);
        assert!(report["dependencyPaths"].is_null(), "{report}");
        let report = data(&repo, "explain", &["--component", consumer]);
        assert_eq!(report["dependencyPaths"], json!([[dependency, consumer]]));
    }
}

#[test]
fn uses_a_shared_nightly_counter_across_member_namespaces() {
    let repo = workspace();
    for tag in ["v1.0.0", "lib-v1.0.0", "lib-v1.1.0-nightly.20261204.3"] {
        repo.git(&["tag", tag]);
    }
    fs::write(repo.0.join("cli/file"), "feature").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat: extend CLI");
    for name in ["cli", "lib"] {
        let version = data(
            &repo,
            "next",
            &[
                "--component",
                name,
                "--prerelease",
                "nightly",
                "--date",
                "2026-12-04",
            ],
        );
        assert_eq!(version["nextVersion"], "1.1.0-nightly.20261204.4");
    }
}

#[test]
fn diagnoses_invalid_group_declarations() {
    for groups in [
        "suite=[]",
        "suite=['missing']",
        "suite=['cli','cli']",
        "suite=['cli','lib']\nother=['lib']",
        "suite=['cli','calendar']",
    ] {
        let repo = Repo::new();
        fs::write(repo.0.join("bumpthis.toml"), format!("[linked-groups]\n{groups}\n[components.cli]\n[components.lib]\n[components.calendar]\nversion-scheme='calver'")).unwrap();
        let out = repo.run("components", &["--json"]);
        assert!(!out.status.success());
        let doc = serde_json::from_slice::<Value>(&out.stdout).unwrap();
        assert_eq!(doc["error"]["code"], "config.invalid_linked_group");
    }
}
