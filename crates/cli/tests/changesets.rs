mod support;
use std::fs;
use support::Repo;

fn output(repo: &Repo, cmd: &str, args: &[&str]) -> String {
    let result = repo.run(cmd, args);
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn creates_a_file_and_forecasts_each_named_component_from_committed_text() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "changeset-dir = 'notes'\n[components.api]\npath='api'\n[components.cli]\npath='cli'\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api-v1.0.0"]);
    repo.git(&["tag", "cli-v1.0.0"]);
    output(
        &repo,
        "changeset",
        &[
            "widget",
            "--component",
            "api:patch",
            "--component",
            "cli:minor",
            "--text",
            "Describe the widget.",
        ],
    );
    repo.git(&["add", "notes"]);
    repo.commit("handwritten change");
    fs::write(repo.0.join("notes/widget.md"), "uncommitted").unwrap();
    for (name, version) in [("api", "1.0.1"), ("cli", "1.1.0")] {
        let args = ["--component", name];
        assert!(output(&repo, "changelog", &args).contains("Describe the widget."));
        assert!(output(&repo, "explain", &args).contains(version));
        assert!(output(&repo, "doctor", &args).contains("notes/widget.md"));
    }
    repo.git(&["rm", "-f", "notes/widget.md"]);
    repo.commit("chore: withdraw");
    assert!(output(&repo, "next", &["--component", "api"]).contains("No release pending"));
}

#[test]
fn proven_pr_is_replaced_and_unrelated_changes_survive() {
    for title in [
        "Merge pull request #17 from topic",
        "Merge branch topic into main",
    ] {
        let repo = Repo::init(&["-b", "main"]);
        repo.commit("chore: base");
        repo.git(&["tag", "v1.0.0"]);
        repo.git(&["switch", "-qc", "topic"]);
        repo.commit("feat!: internal migration");
        fs::create_dir(repo.0.join(".changeset")).unwrap();
        for (file, bump) in [("first", "patch"), ("second", "minor")] {
            fs::write(
                repo.0.join(format!(".changeset/{file}.md")),
                format!("---\n'.': {bump}\n---\n{file} note\n"),
            )
            .unwrap();
        }
        repo.git(&["add", ".changeset"]);
        repo.commit(
            "fix: redundant\n\nBEGIN_COMMIT_OVERRIDE\nfeat!: obsolete\nEND_COMMIT_OVERRIDE",
        );
        repo.git(&["switch", "-q", "main"]);
        repo.commit("fix: unrelated");
        repo.git(&["merge", "--no-ff", "-qm", title, "topic"]);
        let notes = output(&repo, "changelog", &[]);
        for text in ["1.1.0", "first note", "second note", "unrelated"] {
            assert!(notes.contains(text), "{notes}");
        }
        for text in ["migration", "obsolete", "redundant"] {
            assert!(!notes.contains(text), "{notes}");
        }
    }
}

#[test]
fn unknown_components_and_malformed_files_report_the_path() {
    let repo = Repo::new();
    fs::create_dir(repo.0.join(".changeset")).unwrap();
    for body in [
        "missing header",
        "---\nunknown: patch\n---\ntext",
        "---\n'.': major\n'.': patch\n---\ntext",
    ] {
        fs::write(repo.0.join(".changeset/bad.md"), body).unwrap();
        repo.git(&["add", ".changeset"]);
        repo.commit("chore: note");
        let out = repo.run("doctor", &["--json"]);
        assert!(!out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains("changeset.invalid") && text.contains(".changeset/bad.md"),
            "{text}"
        );
    }
}

#[test]
fn edits_and_reverts_use_the_committed_note_and_preserve_unproven_commits() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    repo.commit("feat: separate work\n\nPull-Request: #8");
    repo.commit("chore: interrupt the chain");
    output(
        &repo,
        "changeset",
        &["one", "--component", ".:patch", "--text", "Original note."],
    );
    repo.git(&["add", ".changeset"]);
    repo.commit("feat!: oversized\n\nPull-Request: #8");
    fs::write(
        repo.0.join(".changeset/one.md"),
        "---\n'.': patch\n---\nEdited note.",
    )
    .unwrap();
    repo.git(&["add", ".changeset"]);
    repo.commit("chore: edit");
    let notes = output(&repo, "changelog", &[]);
    for text in ["1.1.0", "separate work", "Edited note."] {
        assert!(notes.contains(text), "{notes}");
    }
    repo.git(&["revert", "--no-edit", "HEAD"]);
    assert!(output(&repo, "changelog", &[]).contains("Original note."));
    repo.commit("chore: choose version\n\nRelease-As: 3.0.0\nRelease-Component: .");
    assert!(output(&repo, "next", &[]).contains("3.0.0"));
}

#[test]
fn restored_and_renamed_notes_still_replace_the_original_contribution() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    output(
        &repo,
        "changeset",
        &["one", "--component", ".:patch", "--text", "Handwritten."],
    );
    repo.git(&["add", ".changeset"]);
    repo.commit("feat!: raw");
    repo.git(&["rm", ".changeset/one.md"]);
    repo.commit("chore: withdraw");
    repo.git(&["revert", "--no-edit", "HEAD"]);
    let check = || {
        let notes = output(&repo, "changelog", &[]);
        assert!(
            notes.contains("1.0.1") && notes.contains("Handwritten.") && !notes.contains("raw"),
            "{notes}"
        );
    };
    check();
    repo.git(&["mv", ".changeset/one.md", ".changeset/two.md"]);
    repo.commit("chore: rename");
    check();
}

#[test]
fn an_edit_adds_a_pending_instruction_after_the_recipients_tag() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\n[components.cli]\n",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    output(
        &repo,
        "changeset",
        &[
            "shared",
            "--component",
            "api:patch",
            "--text",
            "Shared note.",
        ],
    );
    repo.git(&["add", ".changeset"]);
    repo.commit("chore: add note");
    repo.git(&["tag", "cli-v1.0.0"]);
    fs::write(
        repo.0.join(".changeset/shared.md"),
        "---\napi: patch\ncli: minor\n---\nShared note.\n",
    )
    .unwrap();
    repo.git(&["add", ".changeset"]);
    repo.commit("chore: include CLI");
    let notes = output(&repo, "changelog", &["--component", "cli"]);
    assert!(
        notes.contains("1.1.0") && notes.contains("Shared note."),
        "{notes}"
    );
}

#[test]
fn deleting_one_of_two_notes_advances_the_component_candidate() {
    let repo = Repo::new();
    fs::write(repo.0.join("bumpthis.toml"), "[components.api]\n").unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api-v1.0.0"]);
    for note in ["first", "second"] {
        output(
            &repo,
            "changeset",
            &[note, "--component", "api:patch", "--text", note],
        );
    }
    repo.git(&["add", ".changeset"]);
    repo.commit("chore: add notes");
    repo.git(&["tag", "api-v1.0.1-rc.1"]);
    repo.git(&["rm", ".changeset/first.md"]);
    repo.commit("chore: withdraw");
    let notes = output(
        &repo,
        "changelog",
        &["--component", "api", "--prerelease", "rc"],
    );
    assert!(
        notes.contains("1.0.1-rc.2") && notes.contains("second") && !notes.contains("first"),
        "{notes}"
    );
}

#[test]
fn identical_note_reused_after_stable_replaces_the_new_feature() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    let path = ".changeset/dependencies.md";
    let add_update = |message| {
        fs::create_dir_all(repo.0.join(".changeset")).unwrap();
        fs::write(
            repo.0.join(path),
            "---\n'.': patch\n---\nUpdate dependencies.\n",
        )
        .unwrap();
        repo.git(&["add", path]);
        repo.commit(message);
    };
    add_update("feat(deps): update client library");
    repo.git(&["rm", path]);
    repo.commit("chore: release 1.0.1");
    repo.git(&["tag", "v1.0.1"]);
    add_update("feat(deps): update SDK");
    let report: serde_json::Value =
        serde_json::from_str(&output(&repo, "changelog", &["--json"])).unwrap();
    let data = &report["data"];
    assert_eq!(data["nextVersion"], "1.0.2", "{data}");
    assert_eq!(data["markdown"], "# 1.0.2\n\nUpdate dependencies.\n");
    assert_eq!(data["entries"], serde_json::json!([]));
}

#[test]
fn shared_note_restores_only_across_pending_withdrawals_for_each_component() {
    let repo = Repo::new();
    fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\n[components.cli]\n",
    )
    .unwrap();
    for name in ["api", "cli"] {
        fs::create_dir(repo.0.join(name)).unwrap();
        fs::write(repo.0.join(name).join("input"), "base").unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for name in ["api", "cli"] {
        repo.git(&["tag", &format!("{name}-v1.0.0")]);
    }
    output(
        &repo,
        "changeset",
        &[
            "dependencies",
            "--component",
            "api:patch",
            "--component",
            "cli:patch",
            "--text",
            "Update dependencies.",
        ],
    );
    for name in ["api", "cli"] {
        fs::write(repo.0.join(name).join("input"), "feature").unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("feat(deps): update client library");
    let original = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["tag", "cli-v1.0.1-rc.1"]);
    let path = ".changeset/dependencies.md";
    repo.git(&["rm", path]);
    for name in ["api", "cli"] {
        fs::write(repo.0.join(name).join("input"), "release").unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: release API");
    repo.git(&["tag", "api-v1.0.1"]);
    repo.git(&["tag", "cli-v1.1.0-rc.1"]);
    repo.git(&["revert", "--no-edit", "HEAD"]);
    let restored = repo.git(&["rev-parse", "HEAD"]);
    // A second pending withdrawal and revert must keep each component's origin.
    repo.git(&["rm", path]);
    repo.commit("chore: withdraw again");
    repo.git(&["revert", "--no-edit", "HEAD"]);
    for (name, version, origin) in [("api", "1.0.2", &restored), ("cli", "1.0.1", &original)] {
        let report: serde_json::Value =
            serde_json::from_str(&output(&repo, "explain", &["--json", "--component", name]))
                .unwrap();
        let data = &report["data"];
        assert_eq!(data["nextVersion"], version, "{data}");
        let decision = data["commits"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == origin.as_str())
            .unwrap();
        assert_eq!(decision["rule"], "replaced by change file", "{data}");
        let notes = output(&repo, "changelog", &["--component", name]);
        assert_eq!(notes, format!("# {version}\n\nUpdate dependencies.\n"));
        let candidate = output(
            &repo,
            "changelog",
            &["--component", name, "--prerelease", "rc"],
        );
        let counter = if name == "cli" { 2 } else { 1 };
        assert_eq!(
            candidate,
            format!("# {version}-rc.{counter}\n\nUpdate dependencies.\n")
        );
    }
}
