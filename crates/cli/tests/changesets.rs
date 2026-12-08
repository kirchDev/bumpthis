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
    repo.commit("fix: redundant\n\nBEGIN_COMMIT_OVERRIDE\nfeat!: obsolete\nEND_COMMIT_OVERRIDE");
    repo.git(&["switch", "-q", "main"]);
    repo.commit("fix: unrelated");
    repo.git(&[
        "merge",
        "--no-ff",
        "-qm",
        "Merge pull request #17 from topic",
        "topic",
    ]);
    let notes = output(&repo, "changelog", &[]);
    for text in ["1.1.0", "first note", "second note", "unrelated"] {
        assert!(notes.contains(text), "{notes}");
    }
    for text in ["migration", "obsolete", "redundant"] {
        assert!(!notes.contains(text), "{notes}");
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
