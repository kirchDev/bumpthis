#![cfg(target_os = "linux")]
#[path = "support/commit_rules.rs"]
mod commit_rules;
mod support;

use std::{fs, process::Command};
use support::Repo;

const PUSH_SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn release_shell(repo: &Repo) -> Command {
    let path = std::env::var_os("PATH").unwrap();
    let paths = std::iter::once(repo.0.clone()).chain(std::env::split_paths(&path));
    let mut command = Command::new("bash");
    command
        .current_dir(&repo.0)
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("GITHUB_OUTPUT", repo.0.join("outputs"))
        .env("GITHUB_EVENT_NAME", "push")
        .env("GITHUB_REF", "refs/heads/stable/v1")
        .env("GITHUB_SHA", PUSH_SHA)
        .env("GITHUB_REPOSITORY", "org/widget")
        .env("GITHUB_SERVER_URL", "https://github.com")
        .env_remove("GH_HOST")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env("PUSH_DELETED", "false");
    command
}

fn reusable_release(repo: &Repo, operation: &str) -> Command {
    let mut command = release_shell(repo);
    command
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../integrations/github/reusable-release/release.sh"
        ))
        .arg(operation);
    command
}

#[test]
fn reusable_release_uses_an_environment_only_when_the_caller_names_one() {
    let workflow: yaml_serde::Value = yaml_serde::from_str(include_str!(
        "../../../.github/workflows/reusable-release.yml"
    ))
    .unwrap();
    let call = &workflow["on"]["workflow_call"];
    let input = &call["inputs"]["environment"];

    assert_ne!(input["required"].as_bool(), Some(true));
    assert_eq!(input["default"].as_str(), Some(""));
    assert_eq!(
        call["secrets"]["RELEASE_APP_PRIVATE_KEY"]["required"].as_bool(),
        Some(false),
        "the environment may hold the key, so the caller need not pass it"
    );
    let environment = &workflow["jobs"]["release"]["environment"];
    assert_eq!(
        environment["name"].as_str(),
        Some("${{ inputs.environment }}")
    );
    assert_eq!(environment["deployment"].as_bool(), Some(false));
}

/// The `with` table of every step that mints a Release App token, by job.
fn app_tokens(workflow: &yaml_serde::Value) -> Vec<(String, &yaml_serde::Value)> {
    let jobs = workflow["jobs"].as_mapping().unwrap();
    jobs.iter()
        .flat_map(|(job, body)| {
            let steps = body["steps"].as_sequence().into_iter().flatten();
            steps.map(move |step| (job.as_str().unwrap().to_owned(), step))
        })
        .filter(|(_, step)| {
            step["uses"]
                .as_str()
                .is_some_and(|uses| uses.starts_with("actions/create-github-app-token@"))
        })
        .map(|(job, step)| (job, &step["with"]))
        .collect()
}

#[test]
fn reusable_release_requests_issue_access_only_to_publish_for_a_caller_that_opts_in() {
    let workflow: yaml_serde::Value = yaml_serde::from_str(include_str!(
        "../../../.github/workflows/reusable-release.yml"
    ))
    .unwrap();
    let input = &workflow["on"]["workflow_call"]["inputs"]["close-released-issues"];
    assert_eq!(input["type"].as_str(), Some("boolean"));
    assert_eq!(input["default"].as_bool(), Some(false));
    assert_ne!(input["required"].as_bool(), Some(true));

    let tokens = app_tokens(&workflow);
    let [(_, token)] = tokens.as_slice() else {
        panic!("{tokens:?}")
    };
    assert_eq!(token["permission-contents"], "write");
    assert_eq!(
        token["permission-issues"].as_str(),
        Some(
            "${{ inputs.close-released-issues && steps.identify.outputs.pr != '' && 'write' || '' }}"
        )
    );
}

#[test]
fn self_release_separates_deployments_and_trusted_publishers() {
    use yaml_serde::Value;
    let release: Value =
        yaml_serde::from_str(include_str!("../../../.github/workflows/release.yml")).unwrap();
    let image: Value = yaml_serde::from_str(include_str!(
        "../../../.github/workflows/publish-cli-image.yml"
    ))
    .unwrap();
    let site: Value =
        yaml_serde::from_str(include_str!("../../../.github/workflows/site.yml")).unwrap();
    let jobs = &release["jobs"];
    let publish = &jobs["publish"];
    let crates = &jobs["crates-io"];
    let final_job = &jobs["integration-branches"];
    assert_eq!(
        final_job["needs"],
        yaml_serde::from_str::<Value>("[identify, cli, publish, crates-io, npm]").unwrap()
    );
    let condition = final_job["if"].as_str().unwrap();
    for guard in [
        "!cancelled()",
        "needs.publish.result == 'success'",
        "needs.crates-io.result == 'success'",
        "needs.npm.result == 'success'",
        "needs.npm.result == 'skipped' && needs.publish.outputs.cli-version == ''",
    ] {
        assert!(condition.contains(guard), "{condition}");
    }
    for (job, name) in [
        (&jobs["prepare"], "release"),
        (publish, "release"),
        (final_job, "release"),
        (&image["jobs"]["latest"], "ghcr"),
    ] {
        assert_eq!(job["environment"]["name"].as_str(), Some(name));
        assert_eq!(job["environment"]["deployment"].as_bool(), Some(false));
    }
    for name in ["crates-io", "npm", "homebrew"] {
        assert_eq!(jobs[name]["environment"].as_str(), Some(name));
    }
    assert_eq!(
        image["jobs"]["version"]["environment"].as_str(),
        Some("ghcr")
    );
    assert_eq!(
        site["jobs"]["publish"]["environment"]["name"].as_str(),
        Some("docs")
    );

    assert_eq!(
        crates["needs"],
        yaml_serde::from_str::<Value>("[identify, cli, publish]").unwrap()
    );
    assert_eq!(
        crates["permissions"],
        yaml_serde::from_str::<Value>("{contents: read, pull-requests: read, id-token: write}")
            .unwrap()
    );
    for job in [crates, &jobs["npm"], final_job] {
        let steps = job["steps"].as_sequence().unwrap();
        assert!(
            steps
                .iter()
                .any(|step| step["with"]["name"] == "release-cli"
                    && step["with"]["path"] == "target/release")
        );
        assert!(
            steps
                .iter()
                .any(|step| step["run"] == "chmod +x target/release/bumpthis")
        );
    }
    fn action<'a>(job: &'a Value, prefix: &str) -> &'a Value {
        job["steps"]
            .as_sequence()
            .unwrap()
            .iter()
            .find(|step| step["uses"].as_str().is_some_and(|s| s.starts_with(prefix)))
            .unwrap()
    }
    let cosign = "sigstore/cosign-installer@";
    assert_eq!(
        action(crates, cosign)["uses"],
        action(publish, cosign)["uses"]
    );
    let forge = action(publish, "./");
    let registry = action(crates, "./");
    let finalize = action(final_job, "./");
    assert_eq!(
        finalize["env"]["GITHUB_TOKEN"],
        "${{ steps.app.outputs.token }}"
    );
    assert_eq!(
        action(final_job, cosign)["uses"],
        action(publish, cosign)["uses"]
    );
    assert_eq!(registry["env"]["GITHUB_TOKEN"], "${{ github.token }}");
    for key in [
        "BUMPTHIS_BUILDER_ID",
        "BUMPTHIS_SIGSTORE_IDENTITY",
        "BUMPTHIS_SIGSTORE_ISSUER",
    ] {
        assert!(forge["env"][key].is_string());
        assert_eq!(registry["env"][key], forge["env"][key]);
        assert_eq!(finalize["env"][key], forge["env"][key]);
    }
    let command = forge["with"]["command"]
        .as_str()
        .unwrap()
        .strip_suffix(" --defer-packages --write --json")
        .unwrap();
    assert_eq!(
        registry["with"]["command"],
        format!("{command} --packages-only crates-io --write")
    );
    assert_eq!(registry["with"]["binary-path"], "target/release/bumpthis");
    assert_eq!(
        finalize["with"]["command"],
        format!("{command} --integration-branches-only --write")
    );
    assert_eq!(finalize["with"]["binary-path"], "target/release/bumpthis");
}

#[test]
fn npm_self_release_verifies_each_upload_before_publishing_the_launcher() {
    let repo = Repo::new();
    let packages = repo.0.join("packages");
    fs::create_dir(&packages).unwrap();
    fs::create_dir_all(repo.0.join("target/release")).unwrap();
    support::executable::write(
        &repo.0.join("target/release/bumpthis"),
        r#"#!/bin/bash
echo "$*" >> calls
touch "$3.sent"
"#,
    );
    support::executable::write(
        &repo.0.join("curl"),
        r#"#!/bin/bash
name=${!#}
name=${name##*/}
name=${name//%2f//}
if [[ -f ${name##*/}.tgz.sent ]]; then
  cat <<JSON
{"name":"$name","versions":{"1.0.0":{"dist":{"integrity":"${CHECKSUM-ok}"}}},"dist-tags":{"latest":"1.0.0"}}
JSON
else
  printf '{"name":"%s","versions":{}}\n' "$name"
fi
"#,
    );
    let mut expected = String::new();
    for suffix in [
        "-linux-x64",
        "-linux-arm64",
        "-darwin-x64",
        "-darwin-arm64",
        "-win32-x64",
        "",
    ] {
        let name = format!("bumpthis{suffix}");
        let package = if suffix.is_empty() {
            name.clone()
        } else {
            format!("@kirchdev/{name}")
        };
        let record = serde_json::json!({
            "name": package,
            "version": "1.0.0",
            "filename": format!("{name}.tgz"),
            "integrity": "ok",
        });
        let manifest = if suffix.is_empty() {
            serde_json::json!([record])
        } else {
            serde_json::json!({(package): record})
        };
        fs::write(packages.join(format!("{name}.json")), manifest.to_string()).unwrap();
        expected.push_str(&format!(
            "publish npm ./{name}.tgz --tag latest --provenance --write\n"
        ));
    }
    let mut script = Command::new("bash");
    script
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../npm/publish.sh"))
        .arg(&packages)
        .env("GITHUB_WORKSPACE", &repo.0)
        .env("PATH", format!("{}:/usr/bin:/bin", repo.0.display()));
    let first = packages.join("bumpthis-linux-x64.json");
    let good = fs::read(&first).unwrap();
    let map: serde_json::Value = serde_json::from_slice(&good).unwrap();
    let record = &map["@kirchdev/bumpthis-linux-x64"];
    for invalid in [
        serde_json::json!([record, record]),
        serde_json::json!({"other": record}),
        serde_json::json!({"@kirchdev/bumpthis-linux-x64": record, "other": record}),
    ] {
        fs::write(&first, invalid.to_string()).unwrap();
        assert!(!script.output().unwrap().status.success());
        assert!(!packages.join("calls").exists());
    }
    fs::write(&first, good).unwrap();
    let failed = script.env("CHECKSUM", "wrong").output().unwrap();
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("integrity mismatch"));
    let calls = packages.join("calls");
    assert_eq!(fs::read_to_string(&calls).unwrap().lines().count(), 1);
    let retry = script.env_remove("CHECKSUM").output().unwrap();
    assert!(retry.status.success(), "{retry:?}");
    assert_eq!(fs::read_to_string(calls).unwrap(), expected);
}

#[test]
fn only_the_publishing_token_of_this_repository_writes_issues() {
    let workflow: yaml_serde::Value =
        yaml_serde::from_str(include_str!("../../../.github/workflows/release.yml")).unwrap();
    let permissions: Vec<_> = app_tokens(&workflow)
        .into_iter()
        .map(|(job, token)| {
            let access = |scope: &str| token[format!("permission-{scope}").as_str()].as_str();
            (
                job,
                access("contents"),
                access("pull-requests"),
                access("issues"),
            )
        })
        .collect();
    let write = Some("write");
    assert_eq!(
        permissions,
        [
            ("prepare".to_owned(), write, write, None),
            ("publish".to_owned(), write, Some("read"), write),
            ("homebrew".to_owned(), write, None, None),
            ("integration-branches".to_owned(), write, Some("read"), None),
        ]
    );
}

fn identify_step(repo: &Repo, yaml: &str) -> Command {
    let workflow: yaml_serde::Value = yaml_serde::from_str(yaml).unwrap();
    let script = workflow["jobs"]["identify"]["steps"][0]["run"]
        .as_str()
        .unwrap();
    let mut command = release_shell(repo);
    command.args(["-eo", "pipefail", "-c", script]);
    command
}

const SELF_RELEASE: &str = include_str!("../../../.github/workflows/release.yml");

#[test]
fn signed_releases_reject_other_hosts_before_calling_gh_or_bumpthis() {
    let workflow: yaml_serde::Value = yaml_serde::from_str(include_str!(
        "../../../.github/workflows/reusable-release.yml"
    ))
    .unwrap();
    let first = &workflow["jobs"]["release"]["steps"][0];
    assert_eq!(first["uses"], "$/integrations/github/reusable-release");
    assert_eq!(first["with"]["operation"], "identify");

    let repo = Repo::new();
    for tool in ["gh", "bumpthis"] {
        support::executable::write(
            &repo.0.join(tool),
            "#!/bin/sh\necho called >> calls\nexit 1\n",
        );
    }
    for (server, host) in [
        ("https://github.com", "acme.ghe.com"),
        ("https://github.com", "ghe.test"),
        ("https://acme.ghe.com", "github.com"),
        ("https://ghe.test", ""),
        ("http://github.com", ""),
        ("", "github.com"),
    ] {
        for mut command in [
            reusable_release(&repo, "identify"),
            reusable_release(&repo, "apply"),
            identify_step(&repo, SELF_RELEASE),
        ] {
            let out = command
                .env("GITHUB_SERVER_URL", server)
                .env("GH_HOST", host)
                .env("SIGNING_IDENTITY", "123+release")
                .env("MANAGED_PR", "9")
                .output()
                .unwrap();
            assert!(!out.status.success(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("requires https://github.com"),
                "{out:?}"
            );
            assert!(!repo.0.join("calls").exists());
            assert!(!repo.0.join("outputs").exists());
        }
    }
}

#[test]
fn app_signing_rejects_enterprise_hosts_in_both_release_commands() {
    for host in ["acme.ghe.com", "ghe.test"] {
        for args in [&["release-pr"][..], &["release", "--pr=9"]] {
            let out = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
                .env_clear()
                .args(args)
                .args([
                    "--write",
                    "--github-release-only",
                    "--project=org/widget",
                    "--target=main",
                    "--github-app-signing=123+release",
                    "--host",
                    host,
                ])
                .output()
                .unwrap();
            assert!(!out.status.success(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr)
                    .contains("GitHub App signing requires github.com"),
                "{out:?}"
            );
        }
    }
}

#[test]
fn release_lookups_require_one_verified_managed_merge_before_publishing() {
    let example = include_str!("../../../docs/5.publish/2.publish-packages.md")
        .split_once("```yaml\nname: Publish release")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let repo = Repo::new();
    support::executable::write(&repo.0.join("sleep"), "#!/bin/sh\nexit 0\n");
    support::executable::write(
        &repo.0.join("gh"),
        r#"#!/bin/sh
case "$*" in
  'api graphql '*) echo graphql >> attempts; cat graphql ;;
  'api --paginate -H X-GitHub-Api-Version: 2026-03-10 '*) echo rest >> attempts; cat rest ;;
  'pr view 7 '*) echo "$GITHUB_SHA" ;;
  'pr view 8 '*) echo "$OID" ;;
  *) exit 2 ;;
esac
"#,
    );
    let outputs = repo.0.join("outputs");
    for (branch, oid, expected) in [
        ("topic", PUSH_SHA, Some("pr=\n")),
        (
            "bumpthis/release/main",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            Some("pr=7\n"),
        ),
        ("bumpthis/release/main", PUSH_SHA, None),
        ("bumpthis/release/main", "null", None),
        ("bumpthis/release/main", "", None),
        ("bumpthis/release/main", "0123456", None),
        (
            "bumpthis/release/main",
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
            None,
        ),
    ] {
        let numbers = [7, 8];
        let rest = numbers.map(|number| {
            serde_json::json!({
                "number":number,"merged_at":"now","base":{"ref":"main"},
                "head":{"ref":branch,"repo":{"full_name":"org/widget"}}
            })
        });
        let nodes = numbers.map(|number| {
            let sha = if number == 7 { PUSH_SHA } else { oid };
            serde_json::json!({
                "number":number,"merged":true,"baseRefName":"main","headRefName":branch,
                "repository":{"nameWithOwner":"org/widget"},"headRepository":{"nameWithOwner":"org/widget"},
                "mergeCommit":{"oid": (sha != "null").then_some(sha)}
            })
        });
        let graphql = serde_json::json!({"data":{"repository":{"object":{"associatedPullRequests":{"nodes":nodes}}}}});
        fs::write(repo.0.join("rest"), serde_json::to_vec(&rest).unwrap()).unwrap();
        fs::write(repo.0.join("graphql"), graphql.to_string()).unwrap();

        for mut command in [
            identify_step(&repo, SELF_RELEASE),
            identify_step(&repo, example),
            reusable_release(&repo, "identify"),
        ] {
            let attempts = repo.0.join("attempts");
            fs::write(&attempts, "").unwrap();
            let out = command
                .env("GITHUB_REF", "refs/heads/main")
                .env("OID", oid)
                .output()
                .unwrap();
            assert_eq!(out.status.success(), expected.is_some(), "{oid:?} {out:?}");
            if let Some(expected) = expected {
                assert_eq!(fs::read_to_string(&outputs).unwrap(), expected);
                fs::remove_file(&outputs).unwrap();
            } else {
                assert!(!outputs.exists(), "{oid:?} {out:?}");
                assert!(
                    fs::read_to_string(attempts).unwrap().lines().count() > 1,
                    "{out:?}"
                );
            }
        }
    }
}

#[test]
fn reusable_release_finds_the_managed_merge_at_the_pushed_commit() {
    let repo = Repo::new();
    support::executable::write(
        &repo.0.join("gh"),
        r#"#!/bin/sh
case "$*" in *X-GitHub-Api-Version*) exit 2;; esac
case "$*" in
  "api graphql --hostname github.com --paginate -f owner=org -f repo=widget -f sha=$GITHUB_SHA"*'associatedPullRequests('*'mergeCommit { oid }'*'pageInfo { hasNextPage endCursor }'*) ;;
  *) exit 2 ;;
esac
cat <<'JSON'
{"data":{"repository":{"object":{"associatedPullRequests":{"nodes":[]}}}}}
{"data":{"repository":{"object":{"associatedPullRequests":{"nodes":[
  {"number":7,"merged":true,"mergeCommit":{"oid":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
   "headRefName":"bumpthis/release/stable/v1","headRepository":{"nameWithOwner":"org/widget"},
   "baseRefName":"stable/v1","repository":{"nameWithOwner":"org/widget"}},
  {"number":8,"merged":true,"mergeCommit":{"oid":"0123456789abcdef0123456789abcdef01234567"},
   "headRefName":"bumpthis/release/stable/v1","headRepository":{"nameWithOwner":"org/fork"},
   "baseRefName":"stable/v1","repository":{"nameWithOwner":"org/widget"}},
  {"number":9,"merged":true,"mergeCommit":{"oid":"0123456789abcdef0123456789abcdef01234567"},
   "headRefName":"bumpthis/release/stable/v1","headRepository":{"nameWithOwner":"org/widget"},
   "baseRefName":"stable/v1","repository":{"nameWithOwner":"org/widget"}}
]}}}}}
JSON
"#,
    );

    let out = reusable_release(&repo, "identify").output().unwrap();

    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        fs::read_to_string(repo.0.join("outputs")).unwrap(),
        "pr=9\n"
    );
}

#[test]
fn reusable_release_distinguishes_direct_pushes_from_failed_discovery() {
    let repo = Repo::new();
    support::executable::write(&repo.0.join("sleep"), "#!/bin/sh\nexit 0\n");
    support::executable::write(
        &repo.0.join("gh"),
        r#"#!/bin/sh
case "$LOOKUP_FAILED" in
  1) exit 1 ;;
  partial) echo '{"errors":[{}],"data":{"repository":{"object":{"associatedPullRequests":{"nodes":[]}}}}}' ;;
  *) echo '{"data":{"repository":{"object":{"associatedPullRequests":{"nodes":[]}}}}}' ;;
esac
"#,
    );
    let outputs = repo.0.join("outputs");
    let direct = reusable_release(&repo, "identify")
        .env("LOOKUP_FAILED", "")
        .output()
        .unwrap();
    assert!(direct.status.success(), "{direct:?}");
    assert_eq!(fs::read_to_string(&outputs).unwrap(), "pr=\n");
    fs::remove_file(&outputs).unwrap();

    for failure in ["1", "partial"] {
        let failed = reusable_release(&repo, "identify")
            .env("LOOKUP_FAILED", failure)
            .output()
            .unwrap();
        assert!(!failed.status.success(), "{failed:?}");
        assert!(!outputs.exists());
    }

    let tag = reusable_release(&repo, "identify")
        .env("GITHUB_REF", "refs/tags/v1")
        .env("LOOKUP_FAILED", "")
        .output()
        .unwrap();
    assert!(!tag.status.success(), "{tag:?}");
    assert!(!outputs.exists());
}

#[test]
fn reusable_release_forwards_the_draft_tag_only_after_success() {
    let workflow: yaml_serde::Value = yaml_serde::from_str(include_str!(
        "../../../.github/workflows/reusable-release.yml"
    ))
    .unwrap();
    let action: yaml_serde::Value = yaml_serde::from_str(include_str!(
        "../../../integrations/github/reusable-release/action.yml"
    ))
    .unwrap();
    assert_eq!(
        action["outputs"]["draft-tag-name"]["value"],
        "${{ steps.apply.outputs.draft-tag-name }}"
    );
    assert_eq!(
        workflow["jobs"]["release"]["outputs"]["draft-tag-name"],
        "${{ job.status == 'success' && steps.apply.outputs.draft-tag-name || '' }}"
    );
    assert_eq!(
        workflow["on"]["workflow_call"]["outputs"]["draft-tag-name"]["value"],
        "${{ jobs.release.outputs.draft-tag-name }}"
    );
}

#[test]
fn reusable_release_reports_the_selected_draft_or_public_release_on_reruns() {
    let repo = Repo::new();
    support::executable::write(
        &repo.0.join("bumpthis"),
        r#"#!/bin/sh
case "$*" in
  'release-pr --write --github-release-only --host=github.com --project=org/widget --target=stable/v1 --github-app-signing=123+release') exit "$PREPARE_STATUS" ;;
  'release --pr=9 --json --write --github-release-only --host=github.com --project=org/widget --target=stable/v1 --github-app-signing=123+release') ;;
  *) exit 2 ;;
esac
cat <<'JSON'
{"ok":true,"command":"release","data":{"releases":[{"component":"web","tag":"web/2.1.0","version":"2.1.0"},{"component":"api","tag":"api/1.2.3","version":"1.2.3"}]}}
JSON
"#,
    );
    support::executable::write(
        &repo.0.join("gh"),
        r#"#!/bin/sh
test "$*" = "api --hostname github.com -H X-GitHub-Api-Version: 2026-03-10 --paginate --slurp repos/org/widget/releases?per_page=100" || exit 1
echo lookup >> lookups
if test -e stale-list; then
  rm stale-list
  echo '[[]]'
  exit
fi
cat forge-releases.json
"#,
    );
    support::executable::write(&repo.0.join("sleep"), "#!/bin/sh\necho \"$1\" >> sleeps\n");
    let run = |component: &str, pr: &str, prepare_status: &str| {
        reusable_release(&repo, "apply")
            .env("GH_HOST", "github.com")
            .env("MANAGED_PR", pr)
            .env("PREPARE_STATUS", prepare_status)
            .env("SIGNING_IDENTITY", "123+release")
            .env("COMPONENT", component)
            .output()
            .unwrap()
    };
    let outputs = repo.0.join("outputs");
    let apply = |component: &str| run(component, "9", "0");
    let empty = "release-created=false\ntag-name=\nversion=\ndraft-tag-name=\n";
    assert!(run("", "", "0").status.success());
    assert_eq!(fs::read_to_string(&outputs).unwrap(), empty);
    fs::remove_file(&outputs).unwrap();
    assert!(!apply("").status.success(), "ambiguous component");
    assert!(!outputs.exists());
    let absent = apply("absent");
    assert!(absent.status.success(), "{absent:?}");
    assert_eq!(fs::read_to_string(&outputs).unwrap(), empty);

    for (draft, expected) in [
        (
            true,
            "release-created=false\ntag-name=\nversion=\ndraft-tag-name=api/1.2.3\n",
        ),
        (
            false,
            "release-created=true\ntag-name=api/1.2.3\nversion=1.2.3\ndraft-tag-name=\n",
        ),
    ] {
        fs::remove_file(&outputs).unwrap();
        fs::write(
            repo.0.join("forge-releases.json"),
            format!(r#"[[{{"tag_name":"api/1.2.3","draft":{draft}}}]]"#),
        )
        .unwrap();
        if draft {
            // Signing stopped. Preparation on a later push fails until this merge resumes.
            assert!(apply("api").status.success());
            assert_eq!(fs::read_to_string(&outputs).unwrap(), expected);
            fs::remove_file(&outputs).unwrap();
            assert!(!run("", "", "1").status.success());
            assert!(!outputs.exists());
        }
        let out = apply("api");
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read_to_string(&outputs).unwrap(), expected);
    }

    assert!(!repo.0.join("sleeps").exists());

    // The list can lag behind the release that was just created.
    fs::remove_file(&outputs).unwrap();
    fs::remove_file(repo.0.join("lookups")).unwrap();
    fs::write(repo.0.join("stale-list"), "").unwrap();
    let late = apply("api");
    assert!(late.status.success(), "{late:?}");
    assert_eq!(
        fs::read_to_string(&outputs).unwrap(),
        "release-created=true\ntag-name=api/1.2.3\nversion=1.2.3\ndraft-tag-name=\n"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("lookups")).unwrap(),
        "lookup\nlookup\n"
    );
    assert_eq!(fs::read_to_string(repo.0.join("sleeps")).unwrap(), "2\n");

    fs::remove_file(&outputs).unwrap();
    let releases = repo.0.join("forge-releases.json");
    for response in [
        "[[]]",
        r#"[[{"tag_name":"api/1.2.3","draft":"true"}]]"#,
        r#"[[{"tag_name":"api/1.2.3","draft":true}],[{"tag_name":"api/1.2.3","draft":false}]]"#,
    ] {
        fs::write(&releases, response).unwrap();
        assert!(!apply("api").status.success(), "{response}");
        assert!(!outputs.exists());
    }
    fs::remove_file(releases).unwrap();
    assert!(!apply("api").status.success(), "failed lookup");
    assert!(!outputs.exists());
}

fn action(repo: &Repo, provider: &str, arch: &str, tag: &str, command: &str) -> Command {
    let mut cmd = Command::new("bash");
    for prefix in ["GITHUB", "FORGEJO", "GITEA"] {
        cmd.env_remove(format!("{prefix}_OUTPUT"));
    }
    cmd.arg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../integrations/github/action.sh"
    ))
    .current_dir(&repo.0)
    .env("TEST_CLI", env!("CARGO_BIN_EXE_bumpthis"))
    .env("RUNNER_OS", "Linux")
    .env("RUNNER_TEMP", &repo.0)
    .env("RUNNER_ARCH", arch)
    .env("BUMPTHIS_COMMAND", command)
    .env("BUMPTHIS_VERSION", tag)
    .env_remove("BUMPTHIS_BINARY_PATH")
    .env("BUMPTHIS_ASSET_BASE_URL", "https://[fd00::1]/assets/")
    .env(format!("{provider}_OUTPUT"), repo.0.join("output"))
    .env(format!("{provider}_PATH"), repo.0.join("paths"))
    .env(
        "PATH",
        std::env::join_paths(
            std::iter::once(repo.0.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap(),
    );
    cmd
}

fn release_assets(repo: &Repo) {
    let run = |program: &str, args: &[&str]| {
        let out = Command::new(program)
            .args(args)
            .current_dir(&repo.0)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    fs::write(
        repo.0.join("bumpthis"),
        "#!/bin/sh\nexec \"$TEST_CLI\" \"$@\"\n",
    )
    .unwrap();
    let curl = repo.0.join("curl");
    support::executable::write(
        &curl,
        r#"#!/bin/sh
while [ "$1" != -o ]; do shift; done
echo "$3" >> downloads
case "$3" in 'https://[fd00::1]/assets/v1.2.3/'*|'https://[fd00::1]/assets/bumpthis-v1.2.3/'*) cp "${3##*/}" "$2";; *) exit 11;; esac
"#,
    );
    let mut sums = String::new();
    for triple in ["x86_64", "aarch64"] {
        let asset = format!("bumpthis-{triple}-unknown-linux-musl.tar.gz");
        run("tar", &["czf", &asset, "bumpthis"]);
        sums.push_str(&run("sha256sum", &[&asset]));
    }
    fs::write(repo.0.join("SHA256SUMS"), sums).unwrap();
}

#[test]
fn installer_follows_only_https_redirects_and_keeps_headers_on_the_api_request() {
    let repo = Repo::new();
    release_assets(&repo);
    support::executable::write(&repo.0.join("cosign"), "#!/bin/sh\nexit 0\n");
    support::executable::write(
        &repo.0.join("curl"),
        r#"#!/bin/bash
set -eu
echo "$*" >> calls
if [[ $* == *'--write-out %{http_code}:%{redirect_url} '* ]]; then
  [[ $* == "-q --proto =https --globoff -fsS -o "* ]]
  case "${!#}" in
    https://api.github.com/repos/kirchDev/bumpthis/releases/latest)
      [[ $# == 14 && $* == *" -H Accept: application/vnd.github+json -H X-GitHub-Api-Version: 2026-03-10 "* ]]
      echo "$STATUS:$REDIRECT" ;;
    https://mirror.example/latest)
      [[ $# == 10 ]]
      echo "200:"
      STATUS=200 ;;
    *) exit 1 ;;
  esac
  if [[ $STATUS == 200 ]]; then echo '{"tag_name":"bumpthis-v1.2.3"}' > "$7"; fi
  exit 0
fi
[[ $# == 9 && $* == "-q --proto =https --proto-redir =https -fsSL -o "* ]]
out=$8
url=$9
[[ $url == https://github.com/kirchDev/bumpthis/releases/download/bumpthis-v1.2.3/* ]]
name=${url##*/}
case "$name" in
  *.intoto.json)
    archive=${name%.intoto.json}
    digest=$(sha256sum "$archive")
    echo '{"predicateType":"https://slsa.dev/provenance/v1","predicate":{"buildDefinition":{"externalParameters":{"tag":"bumpthis-v1.2.3"}}},"subject":[{"name":"'"$archive"'","digest":{"sha256":"'"${digest%% *}"'"}}]}' > "$out" ;;
  *.sigstore.json) touch "$out" ;;
  *) cp "$name" "$out" ;;
esac
"#,
    );
    let mut install = Command::new("sh");
    install
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../../install.sh"))
        .current_dir(&repo.0)
        .env("HOME", &repo.0)
        .env("TEST_CLI", repo.0.join("version"))
        .env("PATH", format!("{}:/usr/bin:/bin", repo.0.display()));
    support::executable::write(
        &repo.0.join("version"),
        "#!/bin/sh\necho 'bumpthis 1.2.3'\n",
    );
    let calls = repo.0.join("calls");
    let mirror = "https://mirror.example/latest";
    let mut run = |status: &str, location: &str, expected_calls: usize| {
        fs::write(&calls, "").unwrap();
        let out = install
            .env("STATUS", status)
            .env("REDIRECT", location)
            .output()
            .unwrap();
        let log = fs::read_to_string(&calls).unwrap();
        assert_eq!(log.lines().count(), expected_calls, "{out:?} {log}");
        out
    };
    for (status, location, message) in [
        ("302", "http://mirror.example/latest", "HTTPS redirect"),
        ("301", "", "HTTPS redirect"),
        ("304", mirror, "unexpected HTTP response"),
    ] {
        let out = run(status, location, 1);
        assert!(!out.status.success(), "{out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains(message), "{out:?}");
    }
    for location in ["", mirror] {
        let out = run("200", location, 5);
        assert!(out.status.success(), "{out:?}");
    }
    for status in ["301", "302", "303", "307", "308"] {
        let out = run(status, mirror, 6);
        assert!(out.status.success(), "{out:?}");
    }
    assert!(repo.0.join(".local/bin/bumpthis").is_file());
}

#[test]
fn rejects_an_invalid_mirror_before_downloading() {
    let repo = Repo::new();
    release_assets(&repo);
    let out = action(&repo, "GITHUB", "X64", "v1.2.3", "--version")
        .env(
            "BUMPTHIS_ASSET_BASE_URL",
            "https://user@mirror.example/assets",
        )
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!repo.0.join("downloads").exists());
}

#[test]
fn a_new_step_runs_the_installed_cli_from_the_recorded_path() {
    let repo = Repo::new();
    release_assets(&repo);
    let installed = action(&repo, "GITHUB", "X64", "v1.2.3", "--version")
        .output()
        .unwrap();
    assert!(installed.status.success(), "{installed:?}");
    let path = fs::read_to_string(repo.0.join("paths")).unwrap();
    let out = Command::new("bumpthis")
        .arg("--version")
        .env("PATH", path.trim_end())
        .env("TEST_CLI", env!("CARGO_BIN_EXE_bumpthis"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, installed.stdout);
}
#[test]
fn action_installs_the_checked_archive_for_the_runner_and_passes_through_status() {
    let repo = Repo::new();
    repo.commit("fix: search");
    let prediction = repo.run("next", &["--json"]);
    release_assets(&repo);
    let checksum = fs::read_to_string(repo.0.join("SHA256SUMS")).unwrap();
    let invoke = |provider, arch, tag, command| {
        action(&repo, provider, arch, tag, command)
            .output()
            .unwrap()
    };
    for (provider, arch, triple) in [
        ("GITHUB", "X64", "x86_64"),
        ("GITEA", "arm64", "aarch64"),
        ("FORGEJO", "amd64", "x86_64"),
    ] {
        let asset = format!("bumpthis-{triple}-unknown-linux-musl.tar.gz");

        fs::write(repo.0.join("SHA256SUMS"), &checksum).unwrap();
        fs::write(repo.0.join("output"), "").unwrap();
        let out = invoke(provider, arch, "v1.2.3", "next");
        assert_eq!(out.stdout, prediction.stdout);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            fs::read_to_string(repo.0.join("output")).unwrap(),
            "pending=true\nnext-version=0.1.0\nbump=patch\n"
        );
        assert_eq!(
            invoke(provider, arch, "v1.2.3", "lint 'bad title'")
                .status
                .code(),
            Some(1)
        );
        for sums in [
            String::new(),
            checksum.repeat(2),
            format!("{}  {asset}\n", "0".repeat(64)),
        ] {
            fs::write(repo.0.join("SHA256SUMS"), sums).unwrap();
            assert!(
                !invoke(provider, arch, "v1.2.3", "--version")
                    .status
                    .success()
            );
        }
    }
    fs::write(repo.0.join("SHA256SUMS"), &checksum).unwrap();
    let out = invoke("GITHUB", "X64", "bumpthis-v1.2.3", "--version");
    assert!(out.status.success(), "{out:?}");
    let downloads = fs::read_to_string(repo.0.join("downloads")).unwrap();
    assert!(
        downloads
            .lines()
            .last()
            .unwrap()
            .contains("/bumpthis-v1.2.3/")
    );
    for (arch, tag) in [
        ("X64", "bumpthis-forge-v1.2.3"),
        ("X86", "v1.2.3"),
        ("X64", "latest"),
        ("X64", "v1.2.3-rc..1"),
    ] {
        assert!(!invoke("GITHUB", arch, tag, "--version").status.success());
    }
}

#[test]
fn preview_publishes_a_check_without_accessing_comments_when_opted_out() {
    use serde_json::json;
    let repo = Repo::new();
    let pull = json!({"number":43,"state":"open","title":"fix: search","changed_files":1,
        "base":{"sha":"a".repeat(40),"ref":"dev"},"head":{"sha":"b".repeat(40),"ref":"topic"}});
    fs::write(repo.0.join("pull"), pull.to_string()).unwrap();
    fs::write(
        repo.0.join("event"),
        json!({"pull_request":pull}).to_string(),
    )
    .unwrap();
    let curl = repo.0.join("curl");
    support::executable::write(
        &curl,
        r#"#!/bin/sh
set -eu
request=$(cat)
for url; do :; done
case "$*" in *'X-GitHub-Api-Version: 2022-11-28'*) ;; *) exit 1 ;; esac
case "$url" in
  */pulls/43) cat pull ;;
  */commits/*/check-runs\?*) echo '{"check_runs":[]}' ;;
  */check-runs) printf '%s' "$request" > check-request; echo '{}' ;;
  *) touch unexpected-request; exit 1 ;;
esac
printf '\n200:50'
"#,
    );
    let out = preview_command(&repo)
        .env("GITHUB_SERVER_URL", "https://ghe.test")
        .env("GITHUB_API_URL", "https://ghe.test/api/v3")
        .args(["pr-preview", "publish", "--no-comment", "--json"])
        .env(
            "PREVIEW_REPORT",
            r#"{"state":"success","summary":"Preview of the next release"}"#,
        )
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let request = fs::read_to_string(repo.0.join("check-request")).unwrap();
    assert!(request.contains("bumpthis / PR title"), "{request}");
    assert!(request.contains("Preview of the next release"), "{request}");
    assert!(!repo.0.join("unexpected-request").exists());
}

#[test]
fn preview_uses_the_base_rules_and_lists_only_this_pulls_commits() {
    let repo = Repo::init(&["-b", "dev"]);
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[version-targets.\".\".oci]\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: initial release");
    repo.git(&["tag", "v1.0.0"]);
    repo.git(&["switch", "-qc", "topic"]);
    fs::write(repo.0.join("feature"), "feature").unwrap();
    fs::write(repo.0.join("bumpthis.toml"), "invalid-head-setting = true").unwrap();
    repo.git(&["add", "."]);
    repo.commit("feat(cli): index results");
    repo.git(&["switch", "-q", "dev"]);
    fs::write(repo.0.join("cleanup"), "cleanup").unwrap();
    repo.git(&["add", "."]);
    repo.commit("fix: base cleanup");
    repo.git(&["checkout", "--detach", "-q"]);
    mock_preview_api(&repo);
    let head = repo.git(&["rev-parse", "topic"]);
    for (method, wording) in [("merge", "merge commit"), ("rebase", "rebase merge")] {
        fs::write(
            repo.0.join("rules"),
            serde_json::json!([{"type":"pull_request","parameters":{"allowed_merge_methods":[method]}}]).to_string(),
        ).unwrap();
        let report = preview_report_for(&repo, "fix: title only", &head, "topic");
        assert_eq!(report["state"], "success", "{report}");
        let summary = report["summary"].as_str().unwrap();
        assert!(
            summary.contains(wording) && summary.contains("1.1.0"),
            "{summary}"
        );
        assert!(
            summary.contains("## Features") && summary.contains("index results"),
            "{summary}"
        );
        assert!(
            !summary.contains("base cleanup") && !summary.contains("title only"),
            "{summary}"
        );
        assert!(
            summary.contains("## Platform versions") && summary.contains("moving OCI tag"),
            "{summary}"
        );
        assert_eq!(report["versionTargets"][0]["target"], "oci");
    }
}

#[test]
fn squash_preview_uses_base_rules_and_covers_both_ends_of_a_rename() {
    let repo = Repo::new();
    commit_rules::configure(&repo);
    let config_file = repo.0.join("bumpthis.toml");
    let config = fs::read_to_string(&config_file).unwrap();
    fs::write(
        &config_file,
        format!("{config}\n[components.api]\n[components.ui]\n"),
    )
    .unwrap();
    for dir in ["api", "ui"] {
        fs::create_dir(repo.0.join(dir)).unwrap();
    }
    fs::write(repo.0.join("api/old"), "endpoint").unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api-v1.2.0"]);
    repo.git(&["tag", "ui-v2.0.0"]);
    let base = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["switch", "-qc", "topic"]);
    repo.git(&["mv", "api/old", "ui/new"]);
    repo.commit("chore: rename endpoint");
    let renamed = repo.git(&["rev-parse", "HEAD"]);
    fs::create_dir(repo.0.join(".changeset")).unwrap();
    fs::write(
        repo.0.join(".changeset/api.md"),
        "---\napi: minor\n---\nUse the API.\n",
    )
    .unwrap();
    repo.git(&["add", ".changeset"]);
    repo.commit("chore: write release note");
    let with_note = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["checkout", "--detach", "-q", &base]);
    fs::write(&config_file, "invalid-working-copy = true").unwrap();
    fs::write(repo.0.join("rules.wasm"), b"untrusted working copy").unwrap();
    mock_preview_api(&repo);
    fs::write(repo.0.join("rules"), "[]").unwrap();
    for (id, title, state, detail) in [
        (&renamed, "SEARCH+ add endpoint", "success", "1.3.0"),
        (&renamed, "fix: move endpoint", "success", "2.0.1"),
        (&with_note, "fix: handwritten", "success", "1.3.0"),
        (&with_note, "bad title", "failure", "Use the API."),
    ] {
        let report = preview_report_for(&repo, title, id, "topic");
        assert_eq!(report["state"], state, "{report}");
        let summary = report["summary"].as_str().unwrap();
        assert!(
            summary.contains("squash merge") && summary.contains(detail),
            "{report}"
        );
        if id == &renamed && title.starts_with("fix:") {
            assert!(summary.contains("1.2.1"), "{summary}");
        }
    }
}

#[test]
fn managed_release_checks_the_title_even_when_forecast_inputs_are_missing() {
    let repo = Repo::new();
    repo.commit("chore: base");
    mock_preview_api(&repo);
    let head = "b".repeat(40);
    let report = preview_report_for(&repo, "chore: release dev", &head, "bumpthis/release/dev");
    assert_eq!(report["state"], "success", "{report}");
    assert!(
        report["summary"]
            .as_str()
            .unwrap()
            .contains("release notes in the managed pull request body")
    );
    let report = preview_report_for(&repo, "bad title", &head, "bumpthis/release/dev");
    assert_eq!(report["state"], "failure", "{report}");
    let report = preview_report_for(&repo, "feat: search", &head, "topic");
    assert_eq!(report["state"], "success", "{report}");
    assert!(
        report["summary"]
            .as_str()
            .unwrap()
            .contains("Forecast unavailable")
    );
}

fn mock_preview_api(repo: &Repo) {
    let curl = repo.0.join("curl");
    support::executable::write(
        &curl,
        r#"#!/bin/sh
set -eu
cat > /dev/null
for url; do :; done
case "$url" in
  */graphql) case "$*" in *X-GitHub-Api-Version*|*application/vnd.github*) exit 1;; esac ;;
  *) case "$*" in *'X-GitHub-Api-Version: 2026-03-10'*) ;; *) exit 1;; esac ;;
esac
case "$url" in
  */pulls/43) cat pull ;;
  */graphql) echo '{"data":{"repository":{"squashMergeAllowed":true,"mergeCommitAllowed":true,"rebaseMergeAllowed":true}}}' ;;
  */rules/branches/dev\?*) cat rules ;;
  */branches/dev) echo '{"protection":{"enabled":false}}' ;;
  *) exit 1 ;;
esac
printf '\n200:50'
"#,
    );
}

fn preview_report_for(repo: &Repo, title: &str, head: &str, branch: &str) -> serde_json::Value {
    use serde_json::{Value, json};
    let base = repo.git(&["rev-parse", "HEAD"]);
    let pull = json!({"number":43,"state":"open","title":title,"base":{"sha":base,"ref":"dev"},"head":{"sha":head,"ref":branch},"changed_files":1});
    fs::write(repo.0.join("pull"), pull.to_string()).unwrap();
    fs::write(
        repo.0.join("event"),
        json!({"pull_request":pull}).to_string(),
    )
    .unwrap();
    fs::write(repo.0.join("output"), "").unwrap();
    let out = preview_command(repo)
        .args(["pr-preview", "calculate"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let output = fs::read_to_string(repo.0.join("output")).unwrap();
    let report: Value = serde_json::from_str(output.strip_prefix("report=").unwrap()).unwrap();
    report
}

fn preview_command(repo: &Repo) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bumpthis"));
    command
        .current_dir(&repo.0)
        .env("XDG_CACHE_HOME", repo.0.join("cache"))
        .env("GITHUB_SERVER_URL", "https://acme.ghe.com")
        .env("GITHUB_API_URL", "https://api.acme.ghe.com")
        .env("GITHUB_REPOSITORY", "org/repo")
        .env("GITHUB_TOKEN", "test-token")
        .env("GITHUB_EVENT_PATH", "event")
        .env("GITHUB_STEP_SUMMARY", "summary")
        .env("GITHUB_OUTPUT", "output")
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(repo.0.clone())
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        );
    command
}

#[test]
fn preview_names_the_install_command_for_a_missing_base_plugin() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), format!(
        "[plugins.legacy]\nkind='commit-rules'\nurl='https://example.org/rules.wasm'\nsha256='{}'",
        "a".repeat(64)
    )).unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    mock_preview_api(&repo);
    let report = preview_report_for(&repo, "SEARCH+ enable", &"b".repeat(40), "topic");
    assert_eq!(report["state"], "error", "{report}");
    let summary = report["summary"].as_str().unwrap();
    assert!(
        summary.contains("legacy") && summary.contains("bumpthis plugin install"),
        "{summary}"
    );
}

#[test]
fn crate_publication_is_opt_in_and_isolated_from_the_release_app() {
    let workflow: yaml_serde::Value = yaml_serde::from_str(include_str!(
        "../../../.github/workflows/reusable-release.yml"
    ))
    .unwrap();
    let inputs = &workflow["on"]["workflow_call"]["inputs"];
    assert_eq!(inputs["publish-crate"]["default"].as_str(), Some(""));
    let job = &workflow["jobs"]["crates-io"];
    let checkout = &job["steps"][0]["with"];
    assert!(checkout["ref"].is_null());
    assert_eq!(checkout["fetch-depth"].as_u64(), Some(0));
    assert_eq!(checkout["persist-credentials"].as_bool(), Some(false));
    let verify = &job["steps"][1];
    assert_eq!(
        verify["env"]["TAG"].as_str(),
        Some("${{ needs.release.outputs.tag-name }}")
    );
    let repo = Repo::init(&["-b", "main"]);
    repo.commit("feat: first");
    repo.git(&["tag", "old"]);
    repo.commit("feat: second");
    repo.git(&["tag", "-a", "v2", "-m", "release"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let check = |tag: &str, pushed: &str| {
        Command::new("bash")
            .current_dir(&repo.0)
            .args(["-c", verify["run"].as_str().unwrap()])
            .env("TAG", tag)
            .env("GITHUB_SHA", pushed.trim())
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(check("v2", &head));
    assert!(!check("old", &head));
    assert!(!check("missing", &head));
    assert!(!check("v2^{}", &head));
    // Even a matching tag and push must not authorize a different checkout.
    let previous = repo.git(&["rev-parse", "old"]);
    assert!(!check("old", &previous));
    assert_eq!(job["environment"].as_str(), Some("crates-io"));
    assert_eq!(job["permissions"]["id-token"].as_str(), Some("write"));
    assert_eq!(job["permissions"]["contents"].as_str(), Some("read"));
    assert_eq!(
        job["if"].as_str(),
        Some(
            "github.event_name == 'push' && inputs.publish-crate != '' && needs.release.outputs.release-created == 'true'"
        )
    );
    assert!(
        !yaml_serde::to_string(job)
            .unwrap()
            .contains("RELEASE_APP_PRIVATE_KEY")
    );
}
