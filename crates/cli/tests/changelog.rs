mod support;

use support::Repo;

#[test]
fn no_release_pending_for_quiet_or_cancelled_history() {
    for messages in [
        vec![],
        vec!["chore: tidy"],
        vec!["feat: try search", "revert"],
    ] {
        let repo = Repo::new();
        for message in messages {
            if message == "revert" {
                let target = repo.git(&["rev-parse", "HEAD"]);
                repo.commit(&format!("revert: {target}"));
            } else {
                repo.commit(message);
            }
        }
        let output = repo.run("changelog", &[]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"No release pending.\n");
    }
}

fn released_repo(tag: &str) -> Repo {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[type-bumps]\ndocs = 'patch'\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure releases");
    std::fs::write(repo.0.join("cache"), "enabled").unwrap();
    repo.git(&["add", "cache"]);
    repo.commit("feat: cache results");
    repo.git(&["tag", tag]);
    repo
}

#[test]
fn renders_surviving_changes_in_section_order_without_modifying_the_checkout() {
    for (tag, next) in [("v0.4.0", "0.5.0"), ("v1.4.0", "2.0.0")] {
        let repo = released_repo(tag);
        repo.git(&["revert", "--no-edit", "HEAD"]);
        for message in [
            "docs: update the guide",
            "PERF: cache lookups",
            "fix(api): handle errors",
            "feat(ui): add filters",
            "chore: tidy",
            "fix: handle timeouts",
            "feat(api): replace route\n\nBREAKING CHANGE: remove old route",
        ] {
            repo.commit(message);
        }
        let output = repo.run("changelog", &[]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!(
                "# {next}

## Breaking changes

- **api:** replace route

## Features

- **ui:** add filters

## Bug fixes

- **api:** handle errors
- handle timeouts

## Performance

- cache lookups

## Other changes

- Revert \"feat: cache results\"
- update the guide
"
            )
        );
        assert_eq!(
            repo.git(&["status", "--porcelain", "--untracked-files=all"]),
            ""
        );
    }
}

#[test]
fn json_returns_the_rendered_markdown_and_entries_in_the_same_order() {
    use serde_json::json;

    for messages in [
        vec!["chore: tidy"],
        vec!["docs: update the guide"],
        vec!["git revert"],
        vec![
            "docs: update the guide",
            "fix(cli): handle errors",
            "chore: tidy",
        ],
    ] {
        let repo = released_repo("v1.4.0");
        let mut expected = Vec::new();
        for message in messages {
            if message == "git revert" {
                repo.git(&["revert", "--no-edit", "HEAD"]);
            } else {
                repo.commit(message);
            }
            let id = repo.git(&["rev-parse", "HEAD"]);
            match message {
                "docs: update the guide" => expected.push(json!({"section":"Other changes", "id":id, "scope":null, "subject":"update the guide"})),
                "git revert" => expected.push(json!({"section":"Other changes", "id":id, "scope":null, "subject":"Revert \"feat: cache results\""})),
                "fix(cli): handle errors" => expected.insert(0, json!({"section":"Bug fixes", "id":id, "scope":"cli", "subject":"handle errors"})),
                _ => {}
            }
        }
        let plain = repo.run("changelog", &[]);
        let output = repo.run("changelog", &["--json"]);
        assert!(
            plain.status.success() && output.status.success(),
            "{plain:?} {output:?}"
        );
        let doc: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(doc["command"], "changelog");
        assert_eq!(
            doc["data"]["markdown"],
            String::from_utf8(plain.stdout).unwrap()
        );
        assert_eq!(doc["data"]["entries"], json!(expected));
        assert_eq!(
            repo.git(&["status", "--porcelain", "--untracked-files=all"]),
            ""
        );
    }
}

#[test]
fn configured_sections_expose_quiet_types_and_keep_breaking_hidden_types_visible() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        r#"
changelog-sections = [
  { type = "docs", section = "Manual" },
  { type = "breaking", section = "Upgrade" },
  { type = "feat", section = "Features", hidden = true },
]
changelog-sentence-case = true
"#,
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("feat: private addition");
    repo.commit("docs: read this");
    repo.commit("feat!: switch endpoints");
    repo.commit("breaking: ordinary migration note");
    let out = repo.run("changelog", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        doc["data"]["markdown"],
        "# 0.1.0\n\n## Manual\n\n- Read this\n\n## Upgrade\n\n- Switch endpoints\n"
    );
    assert_eq!(doc["data"]["entries"][0]["section"], "Manual");
    let explain = repo.run("explain", &[]);
    assert!(String::from_utf8_lossy(&explain.stdout).contains("private addition"));
}

#[test]
fn empty_sections_show_only_genuine_breaking_changes() {
    let repo = Repo::new();
    std::fs::write(repo.0.join("bumpthis.toml"), "changelog-sections = []").unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("fix: retry");
    repo.commit("breaking: ordinary migration note");
    repo.commit("fix!: remove legacy parser");
    let out = repo.run("changelog", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        doc["data"]["markdown"],
        "# 0.1.0\n\n## Breaking changes\n\n- remove legacy parser\n"
    );
}

#[test]
fn opt_in_notes_show_the_attributed_pull_request_with_the_commit_link() {
    let repo = Repo::new();
    repo.git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/demo/widgets.git",
    ]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "changelog-pull-request-references = true\nchangelog-commit-links = true\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("fix(cli): restore search\n\nCloses #17\n\nPull-Request: #42");
    let id = repo.git(&["rev-parse", "HEAD"]);
    let out = repo.run("changelog", &[]);
    assert!(out.status.success(), "{out:?}");
    let markdown = String::from_utf8(out.stdout).unwrap();
    assert!(
        markdown.contains(&format!(
            "- **cli:** restore search (#42, [{}](https://github.com/demo/widgets/commit/{id}))",
            &id[..7]
        )),
        "{markdown}"
    );
    assert!(!markdown.contains("#17"), "{markdown}");
}

#[test]
fn offline_entries_credit_authors_and_link_commits_and_closing_references() {
    let repo = Repo::new();
    repo.git(&["remote", "add", "origin", "git@gitlab.com:team/demo.git"]);
    std::fs::write(repo.0.join("bumpthis.toml"), "changelog-authors = true\nchangelog-commit-links = true\nchangelog-issue-references = true\n").unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit(
        "fix: retry\n\nCloses #4, #6, related to #5. Resolves peer/tool#8, issues #12 and #14",
    );
    let id = repo.git(&["rev-parse", "HEAD"]);
    let out = repo.run("changelog", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let markdown = doc["data"]["markdown"].as_str().unwrap();
    assert!(markdown.contains("Tester"));
    assert!(markdown.contains(&format!(
        "([{}](https://gitlab.com/team/demo/-/commit/{id}))",
        &id[..7]
    )));
    assert!(markdown.contains("[#4](https://gitlab.com/team/demo/-/issues/4)"));
    assert!(markdown.contains("[#6](https://gitlab.com/team/demo/-/issues/6)"));
    assert!(markdown.contains("[#14](https://gitlab.com/team/demo/-/issues/14)"));
    assert!(!markdown.contains("#5"));
    let issues = doc["data"]["entries"][0]["issues"].as_array().unwrap();
    assert_eq!(
        issues
            .iter()
            .map(|issue| issue["number"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [4, 6, 12, 14]
    );
    assert_eq!(doc["data"]["entries"][0]["author"], "Tester");
}

#[test]
fn gitlab_closing_clauses_only_link_issues_in_the_remote_project() {
    let repo = Repo::new();
    repo.git(&[
        "remote",
        "add",
        "origin",
        "git@gitlab.com:team/tools/demo.git",
    ]);
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "changelog-issue-references = true\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit(concat!(
        "fix: retry\n\nHere is what it fixes\n\n#42 is still open.\n",
        "Fixes  \n#43 is still open.\n",
        "Closes team/tools/demo#7, #8.\n",
        "Resolves https://gitlab.com/team/tools/demo/-/issues/9, #10.\n",
        "Fixes https://gitlab.com/team/tools/demo/-/work_items/11.\n",
        "Closes team/other/demo#12, https://gitlab.com/team/other/demo/-/issues/12, #13.\n",
        "Closes https://other.example/team/tools/demo/-/issues/12, #14.\n",
        "Closes demo#15, #16.\n",
        "Closes other-project#17, #18."
    ));
    let out = repo.run("changelog", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let data = &doc["data"];
    let issues = data["entries"][0]["issues"].as_array().unwrap();
    let expected = [7, 8, 9, 10, 11, 13, 14, 15, 16, 18];
    assert_eq!(
        issues
            .iter()
            .map(|issue| issue["number"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        expected
    );
    let markdown = data["markdown"].as_str().unwrap();
    assert_eq!(
        markdown
            .matches("](https://gitlab.com/team/tools/demo/-/issues/")
            .count(),
        expected.len()
    );
    for id in expected {
        assert!(markdown.contains(&format!(
            "[#{id}](https://gitlab.com/team/tools/demo/-/issues/{id})"
        )));
    }
}

#[test]
fn squashed_pull_request_titles_render_like_commit_headers() {
    let repo = Repo::new();
    repo.commit("feat(search): find matches (#3)");
    repo.commit("fix: skip stale matches (#4)");
    let out = repo.run("changelog", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        doc["data"]["markdown"],
        "# 0.1.0\n\n## Features\n\n- **search:** find matches\n\n## Bug fixes\n\n- skip stale matches\n"
    );
    assert_eq!(doc["data"]["entries"][0]["scope"], "search");
}

#[test]
fn template_controls_sections_and_entries_below_the_version() {
    let repo = Repo::new();
    std::fs::write(repo.0.join("bumpthis.toml"), r#"changelog-template = """
{% for section in sections %}{{ section.name }}
{% for entry in section.entries %}{% if entry.scope %}[{{ entry.scope }}] {% endif %}{{ entry.subject }}
{% endfor %}{% endfor %}"""
changelog-sentence-case = true
"#).unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("fix(api): retry");
    let out = repo.run("changelog", &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"# 0.1.0\n\nBug fixes\n[api] Retry\n");
}
