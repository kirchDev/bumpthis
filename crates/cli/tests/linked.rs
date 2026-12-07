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
fn latest_release_names_a_declared_component() {
    let repo = Repo::new();
    for (name, valid) in [("cli", true), ("missing", false)] {
        let config = format!("latest-release='{name}'\n[components.cli]\n[components.lib]\n");
        fs::write(repo.0.join("bumpthis.toml"), config).unwrap();
        let out = repo.run("components", &["--json"]);
        assert_eq!(out.status.success(), valid, "{out:?}");
        if !valid {
            let doc = serde_json::from_slice::<Value>(&out.stdout).unwrap();
            assert_eq!(doc["error"]["code"], "config.invalid_latest_release");
        }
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

fn family() -> Repo {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[version-families]\nsuite=['a','b','c']\n[components.a]\n[components.b]\n[components.c]\n",
    )
    .unwrap();
    for name in ["a", "b", "c"] {
        fs::create_dir(repo.0.join(name)).unwrap();
        fs::write(
            repo.0.join(name).join("package.json"),
            json!({"name":name,"version":"0.8.0"}).to_string(),
        )
        .unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for name in ["a", "b", "c"] {
        repo.git(&["tag", &format!("{name}-v0.8.0")]);
    }
    repo
}

fn change(repo: &Repo, name: &str, message: &str) {
    fs::write(repo.0.join(name).join("file"), message).unwrap();
    repo.git(&["add", "."]);
    repo.commit(message);
}

fn next_versions(repo: &Repo) -> Vec<Value> {
    data(repo, "components", &[])["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["nextVersion"].clone())
        .collect()
}

#[test]
fn family_members_release_at_the_next_shared_version_only_when_changed() {
    let repo = family();
    for (step, (changed, next)) in [
        (&["a"][..], "0.8.1"),
        (&["c"], "0.8.2"),
        (&["a"], "0.8.3"),
        (&["b", "c"], "0.8.4"),
    ]
    .into_iter()
    .enumerate()
    {
        for name in changed {
            change(&repo, name, &format!("fix: step {step} in {name}"));
        }
        let expected: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|name| changed.contains(name).then_some(next))
            .map(|version| json!(version))
            .collect();
        assert_eq!(next_versions(&repo), expected, "step {step}");
        let plan = &data(&repo, "components", &[])["releasePlan"];
        assert_eq!(plan[0]["nextVersion"], next);
        assert_eq!(plan[0]["members"].as_array().unwrap().len(), changed.len());
        for name in changed {
            repo.git(&["tag", &format!("{name}-v{next}")]);
        }
    }
    assert_eq!(data(&repo, "components", &[])["releasePlan"], json!([]));
}

#[test]
fn family_shares_the_highest_bump_with_changed_members_and_dependents() {
    let repo = family();
    change(&repo, "a", "fix: repair a");
    change(&repo, "b", "feat: extend b");
    assert_eq!(
        next_versions(&repo),
        [json!("0.9.0"), json!("0.9.0"), json!(null)]
    );
    assert_eq!(
        data(&repo, "explain", &["--component", "a"])["decidingMember"],
        "b"
    );

    let config = fs::read_to_string(repo.0.join("bumpthis.toml")).unwrap();
    fs::write(
        repo.0.join("bumpthis.toml"),
        format!("bump-dependents = true\n{config}"),
    )
    .unwrap();
    fs::write(
        repo.0.join("c/package.json"),
        json!({"name":"c","version":"0.8.0","dependencies":{"b":"0.8.0"}}).to_string(),
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: depend on b");
    assert_eq!(next_versions(&repo), vec![json!("0.9.0"); 3]);
}

#[test]
fn family_rejects_a_forced_version_below_its_highest_release() {
    let repo = family();
    repo.git(&["tag", "b-v0.9.0"]);
    change(&repo, "a", "fix: repair a\n\nRelease-As: 0.8.5");
    let out = repo.run("next", &["--component", "a"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("must be higher than 0.9.0"),
        "{out:?}"
    );
    repo.git(&[
        "commit",
        "-q",
        "--amend",
        "-m",
        "fix: repair a\n\nRelease-As: 2.0.0",
    ]);
    assert_eq!(
        next_versions(&repo),
        [json!("2.0.0"), json!(null), json!(null)]
    );
}

#[test]
fn family_shares_the_candidate_counter() {
    let repo = family();
    change(&repo, "a", "fix: repair a");
    repo.git(&["tag", "a-v0.8.1-rc.1"]);
    change(&repo, "b", "fix: repair b");
    for name in ["a", "b"] {
        assert_eq!(
            data(&repo, "next", &["--component", name, "--prerelease", "rc"])["nextVersion"],
            "0.8.1-rc.2"
        );
    }
}

#[test]
fn family_impact_moves_pending_members_and_leaves_idle_ones_alone() {
    use std::{io::Write, process::Stdio};
    let repo = family();
    repo.git(&["tag", "c-v0.8.4"]);
    change(&repo, "a", "fix: repair a");
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_bumpthis"))
        .current_dir(&repo.0)
        .args(["impact", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"message":"feat: extend b","paths":["b/file"]}"#)
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["data"]["components"],
        json!([
            {"name":"a","beforeNextVersion":"0.8.5","afterNextVersion":"0.9.0","bump":"none"},
            {"name":"b","beforeNextVersion":null,"afterNextVersion":"0.9.0","bump":"minor"}
        ])
    );
}

#[test]
fn family_members_cannot_also_belong_to_a_linked_group() {
    let repo = family();
    let config = fs::read_to_string(repo.0.join("bumpthis.toml")).unwrap();
    for group in ["other=['a']", "suite=['a']"] {
        fs::write(
            repo.0.join("bumpthis.toml"),
            format!("[linked-groups]\n{group}\n{config}"),
        )
        .unwrap();
        let out = repo.run("components", &[]);
        assert!(!out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("version-families.suite"));
    }
}
