#![cfg(unix)]
#[allow(dead_code)]
mod support;

use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use support::Repo;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const TEMPLATE: &str = "integrations/gitlab/templates/bumpthis.yml";
const EXAMPLE: &str = "examples/gitlab/.gitlab-ci.yml";

#[test]
fn export_copies_the_pinned_commit_into_a_fresh_catalog_project() {
    let repo = Repo::new();
    let files = [
        (TEMPLATE, "templates/bumpthis.yml"),
        ("integrations/gitlab/catalog/README.md", "README.md"),
        (
            "integrations/gitlab/catalog/.gitlab-ci.yml",
            ".gitlab-ci.yml",
        ),
        (EXAMPLE, EXAMPLE),
        ("LICENSE", "LICENSE"),
    ];
    for (source, _) in files {
        let path = repo.0.join(source);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(Path::new(ROOT).join(source), path).unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: initial component");
    let first = repo.git(&["rev-parse", "HEAD"]);
    fs::write(repo.0.join(TEMPLATE), "second template").unwrap();
    repo.git(&["commit", "-qam", "fix: component"]);
    let second = repo.git(&["rev-parse", "HEAD"]);
    fs::write(repo.0.join(TEMPLATE), "unreviewed edit").unwrap();
    let export = |pin: &str, output: &str| {
        Command::new(env!("CARGO"))
            .args([
                "run",
                "--quiet",
                "--locked",
                "--manifest-path",
                concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
                "--example",
                "export_gitlab_component",
                "--",
                pin,
                output,
            ])
            .current_dir(&repo.0)
            .output()
            .unwrap()
    };
    for pin in [&first, &second] {
        let out = export(pin, pin);
        assert!(out.status.success(), "{out:?}");
        let directory = repo.0.join(pin);
        assert_eq!(
            fs::read_to_string(directory.join("SOURCE_COMMIT")).unwrap(),
            format!("{pin}\n")
        );
        assert!(!export(pin, pin).status.success());
        for (source, target) in files {
            let expected = if pin == &second && source == TEMPLATE {
                b"second template".to_vec()
            } else {
                fs::read(Path::new(ROOT).join(source)).unwrap()
            };
            assert_eq!(fs::read(directory.join(target)).unwrap(), expected);
        }
    }
    for pin in [
        "HEAD",
        &first[..7],
        &repo.git(&["rev-parse", "HEAD^{tree}"]),
    ] {
        assert!(!export(pin, "invalid").status.success());
        assert!(!repo.0.join("invalid").exists());
    }
}

fn yaml(source: &str) -> Value {
    serde_yaml_ng::from_str(source).unwrap()
}

fn script(job: &Value) -> String {
    job["script"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn catalog_pipeline_only_releases_stable_component_tags() {
    let catalog = yaml(include_str!(
        "../../../integrations/gitlab/catalog/.gitlab-ci.yml"
    ));
    let job = &catalog["publish-component"];
    assert_eq!(job["release"]["tag_name"], "$CI_COMMIT_TAG");
    let [rule] = job["rules"].as_array().unwrap().as_slice() else {
        panic!("expected a single tag rule")
    };
    let pattern = rule["if"]
        .as_str()
        .unwrap()
        .strip_prefix("$CI_COMMIT_TAG =~ /")
        .unwrap()
        .strip_suffix('/')
        .unwrap();
    let regex = regex::Regex::new(pattern).unwrap();
    for tag in ["", "v1.2.3", "1.2.3-rc.1", "1.02.3"] {
        assert!(!regex.is_match(tag));
    }
    for tag in ["0.1.0", "1.2.3"] {
        assert!(regex.is_match(tag));
    }
}

#[test]
fn component_runs_in_the_consumer_checkout_and_passes_predictions_downstream() {
    let (header, jobs) = include_str!("../../../integrations/gitlab/templates/bumpthis.yml")
        .split_once("\n---\n")
        .unwrap();
    let inputs = &yaml(header)["spec"]["inputs"];
    let job = &yaml(jobs)["bumpthis"];
    let example = yaml(include_str!("../../../examples/gitlab/.gitlab-ci.yml"));
    let include = &example["include"][0];
    let consumer = &example["show-prediction"];
    assert!(
        regex::Regex::new(r"/bumpthis@\d+\.\d+\.\d+$")
            .unwrap()
            .is_match(include["component"].as_str().unwrap())
    );
    assert_eq!(
        consumer["needs"],
        json!([{"job":"bumpthis", "artifacts":true}])
    );
    assert_eq!(job["image"]["entrypoint"], json!([""]));
    assert_eq!(job["variables"]["GIT_DEPTH"], "0");
    assert_eq!(inputs["command"]["default"], "next");
    assert_eq!(
        job["variables"]["BUMPTHIS_COMMAND"]["value"],
        "$[[ inputs.command ]]"
    );
    let version = include["inputs"]["version"].as_str().unwrap();
    for (image, expected) in [
        (
            inputs["image"]["default"].as_str().unwrap(),
            "ghcr.io/kirchdev/bumpthis:1.2.3",
        ),
        (
            "registry.example:5000/ci/bumpthis",
            "registry.example:5000/ci/bumpthis:1.2.3",
        ),
    ] {
        assert_eq!(
            job["image"]["name"]
                .as_str()
                .unwrap()
                .replace("$[[ inputs.image ]]", image)
                .replace("$[[ inputs.version ]]", version),
            expected
        );
    }
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v2.1.0"]);
    let cli = Path::new(env!("CARGO_BIN_EXE_bumpthis"));
    let path = std::env::join_paths(
        std::iter::once(cli.parent().unwrap().to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let report = repo
        .0
        .join(job["artifacts"]["reports"]["dotenv"].as_str().unwrap());
    let run = |command: &str| {
        Command::new("sh")
            .args(["-ec", &script(job)])
            .current_dir(&repo.0)
            .env("HOME", &repo.0)
            .env("CI_PROJECT_DIR", &repo.0)
            .env("PATH", &path)
            .env("BUMPTHIS_COMMAND", command)
            .output()
            .unwrap()
    };
    for (message, command, pending, next, bump) in [
        (
            "docs: example",
            include["inputs"]["command"].as_str().unwrap(),
            false,
            "",
            "none",
        ),
        ("fix: typo", "next", true, "2.1.1", "patch"),
        ("feat: search", "next --json", true, "2.2.0", "minor"),
        ("feat!: replace api", "next", true, "3.0.0", "major"),
    ] {
        repo.commit(message);
        let out = run(command);
        assert!(out.status.success(), "{out:?}");
        let vars = fs::read_to_string(&report).unwrap();
        assert_eq!(
            vars,
            format!(
                "BUMPTHIS_PENDING={pending}\nBUMPTHIS_NEXT_VERSION={next}\nBUMPTHIS_BUMP={bump}\n"
            )
        );
        let downstream = Command::new("sh")
            .args(["-eu", "-c", &script(consumer)])
            .current_dir(&repo.0)
            .envs(vars.lines().map(|line| line.split_once('=').unwrap()))
            .output()
            .unwrap();
        assert!(downstream.status.success(), "{downstream:?}");
        let expected = if pending {
            format!("Next version: {next} ({bump})")
        } else {
            "No release pending.".into()
        };
        assert_eq!(
            String::from_utf8(downstream.stdout).unwrap().trim_end(),
            expected
        );
    }
    for (command, status) in [
        ("lint \"feat: search for files\"", 0),
        ("lint \"bad title\"", 1),
        ("next --component missing", 2),
    ] {
        fs::write(&report, "BUMPTHIS_PENDING=true\n").unwrap();
        assert_eq!(run(command).status.code(), Some(status));
        assert!(!report.exists());
    }
}
