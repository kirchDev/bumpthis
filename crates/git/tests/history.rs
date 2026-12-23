use bumpthis_git::{TagFormat, line_source, read_release_state};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Repository(PathBuf);

impl Repository {
    fn new() -> Self {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "bumpthis-git-test-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let repo = Self(path);
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        git(&self.0, args)
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }
}

fn git(path: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    // Hooks export repository paths that override current_dir, including the index.
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    let output = command
        .current_dir(path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Example",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_line_keeps_its_original_commit_and_path_across_renames() {
    let repo = Repository::new();
    let notes = "# 0.1.0 (2026-02-03)\n\n- First entry\n- Second entry\n";
    fs::create_dir(repo.0.join("bücher")).unwrap();
    fs::write(repo.0.join("bücher/NOTES.md"), notes).unwrap();
    repo.git(&["add", "."]);
    let first = repo.commit("docs: add notes");
    let old = "bücher/NOTES.md";
    for path in ["books.md", "archive.md"] {
        let previous = if path == "books.md" { old } else { "books.md" };
        repo.git(&["mv", previous, path]);
        repo.commit("chore: move notes");
        assert_eq!(
            line_source(&repo.0, "HEAD", path, 1).unwrap(),
            (first.clone(), old.to_owned())
        );
    }
}

#[test]
fn attributes_stored_messages_and_footers_to_their_git_ids() {
    use bumpthis_core::{Bump, BumpRules, Rule, VersionStage, bump, parse};

    let cases = [
        (
            "fix: correct minor typos in code\n\nReviewed-by: Z\n\nRefs #133",
            Bump::Patch,
            Rule::Type,
            Some(vec![("Reviewed-by", "Z"), ("Refs", "133")]),
        ),
        (
            "feat: allow extending config\n\nBREAKING-CHANGE: extends now selects a profile",
            Bump::Major,
            Rule::BreakingChange,
            Some(vec![("BREAKING-CHANGE", "extends now selects a profile")]),
        ),
        (
            "Merge feature branch",
            Bump::None,
            Rule::NonConventional,
            None,
        ),
    ];
    let repo = Repository::new();
    let ids: Vec<_> = cases.iter().map(|(msg, ..)| repo.commit(msg)).collect();
    let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
    let commits = state.commits.iter().map(|c| (&c.id, parse(&c.message)));
    let report = bump(commits, VersionStage::OneAndAbove, &BumpRules::default());
    assert_eq!(report.bump, Bump::Major);
    assert_eq!(report.commits.len(), cases.len());
    for ((decision, id), (msg, impact, rule, footers)) in report.commits.iter().zip(&ids).zip(cases)
    {
        assert_eq!(decision.id, id, "{msg}");
        assert_eq!((decision.bump, decision.rule), (impact, rule), "{msg}");
        let parsed = decision.commit.as_ref().ok().map(|commit| {
            commit
                .footers
                .iter()
                .map(|f| (f.token.as_str(), f.value.as_str()))
                .collect()
        });
        assert_eq!(parsed, footers, "{msg}");
    }
}

#[test]
fn selects_the_highest_reachable_stable_release() {
    for (tags, expected, messages) in [
        (vec![], "0.0.0", vec!["fix: first", "feat: second"]),
        (vec!["v2.10.0", "v2.9.9"], "2.10.0", vec!["feat: second"]),
        (
            vec!["v2.0.0-alpha", "v01.0.0", "api-v3.0.0", "v1.0.0suffix"],
            "0.0.0",
            vec!["fix: first", "feat: second"],
        ),
    ] {
        let repo = Repository::new();
        repo.commit("fix: first");
        for tag in tags {
            repo.git(&["tag", "-a", tag, "-m", "release"]);
        }
        repo.git(&["switch", "-qc", "other"]);
        repo.commit("feat: unrelated");
        repo.git(&["tag", "v99.0.0"]);
        repo.git(&["switch", "-q", "main"]);
        repo.commit("feat: second");
        let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
        assert_eq!(state.current_version().to_string(), expected);
        assert_eq!(
            state
                .commits
                .iter()
                .map(|commit| commit.message.trim_end())
                .collect::<Vec<_>>(),
            messages
        );
    }
}

#[test]
fn history_fixtures_ignore_the_callers_git_environment() {
    let caller = Repository::new();
    let head = caller.commit("caller");
    for (variable, path) in [
        ("GIT_DIR", caller.0.join(".git")),
        ("GIT_INDEX_FILE", caller.0.join("hook-index")),
    ] {
        // Only the child inherits the hook environment, so parallel tests stay independent.
        let output = Command::new(std::env::current_exe().unwrap())
            .current_dir(&caller.0)
            .env(variable, path)
            .args(["--exact", "selects_the_highest_reachable_stable_release"])
            .output()
            .unwrap();
        assert_eq!(caller.git(&["rev-parse", "HEAD"]), head, "{variable}");
        assert!(caller.git(&["tag", "--list"]).is_empty(), "{variable}");
        assert!(!caller.0.join("hook-index").exists(), "{variable}");
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{variable}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn shallow_history_must_be_covered_by_the_release() {
    for (depth, expected_count) in [("1", None), ("2", None), ("3", Some(2))] {
        let origin = Repository::new();
        origin.commit("old");
        origin.commit("release");
        origin.git(&["tag", "v1.0.0"]);
        origin.commit("fix: first");
        origin.commit("fix: second");
        let parent = Repository::new();
        parent.git(&[
            "clone",
            "-q",
            "--depth",
            depth,
            "--no-local",
            origin.0.to_str().unwrap(),
            "shallow",
        ]);
        let state = read_release_state(&parent.0.join("shallow"), &TagFormat::default());
        match expected_count {
            None => {
                let diagnostic = state.unwrap_err();
                assert_eq!(diagnostic.code, "git.incomplete_history");
                assert!(
                    diagnostic
                        .suggestion
                        .contains("git fetch --unshallow --tags")
                );
                assert_eq!(
                    diagnostic.location,
                    Some(bumpthis_core::Location::Repository(
                        parent.0.join("shallow").display().to_string()
                    ))
                );
                let error = diagnostic.to_string();
                assert!(
                    error.contains("incomplete") && error.contains("full history and tags"),
                    "{error}"
                );
            }
            Some(count) => assert_eq!(state.unwrap().commits.len(), count),
        }
    }
}

#[test]
fn matches_component_templates_and_rejects_overlapping_namespaces() {
    let repo = Repository::new();
    repo.commit("feat: start");
    for tag in [
        "v8.0.0",
        "client-v1.2.3",
        "xclient-v4.0.0",
        "rel/1.3.0-client",
        "rel/7.0.0-client-extra",
    ] {
        repo.git(&["tag", tag]);
    }
    for (name, template, expected) in [
        (None, None, "8.0.0"),
        (Some("client"), None, "1.2.3"),
        (Some("client"), Some("rel/{version}-{component}"), "1.3.0"),
    ] {
        let format = TagFormat::for_component(name, template).unwrap();
        assert_eq!(
            read_release_state(&repo.0, &format)
                .unwrap()
                .current_version(),
            expected
        );
    }
    for template in [
        "release",
        "{version}-{version}",
        "{unknown}{version}",
        "{component}{version}",
    ] {
        assert!(
            TagFormat::for_component(None, Some(template)).is_err(),
            "{template}"
        );
    }
    for (a, b, collides) in [
        ("v{version}", "v{version}", true),
        ("v{version}", "v1{version}", true),
        ("v{version}", "v{version}+linux", true),
        ("v{version}-dev", "v{version}-prod", false),
        ("api-v{version}", "web-v{version}", false),
    ] {
        let formats = [a, b].map(|s| TagFormat::for_component(None, Some(s)).unwrap());
        assert_eq!(
            TagFormat::validate_namespaces(&formats).is_err(),
            collides,
            "{a} and {b}"
        );
    }
}

#[test]
fn calendar_tag_templates_conflict_with_other_schemes_that_can_claim_the_same_tag() {
    use bumpthis_core::VersionScheme;

    let format = TagFormat::for_component(None, Some("v{version}")).unwrap();
    for scheme in [VersionScheme::Sequential, VersionScheme::FourPart] {
        let configured = [
            (format.clone(), VersionScheme::CalVer),
            (format.clone(), scheme),
        ];
        let error = TagFormat::validate_scheme_namespaces(&configured).unwrap_err();
        assert_eq!(error.code, "git.colliding_tag_namespaces");
    }
}

#[test]
fn keeps_merges_and_identifies_resolution_changes() {
    use bumpthis_git::CommitKind;
    for (adjust, message) in [
        (false, "Merge branch 'side'"),
        (false, "feat: integration"),
        (true, "feat: resolution"),
    ] {
        let repo = Repository::new();
        repo.commit("release");
        repo.git(&["tag", "v2.0.0"]);
        repo.git(&["switch", "-qc", "side"]);
        fs::write(repo.0.join("side"), "side").unwrap();
        repo.git(&["add", "side"]);
        let side = repo.commit("feat: side");
        repo.git(&["switch", "-q", "main"]);
        fs::write(repo.0.join("main"), "main").unwrap();
        repo.git(&["add", "main"]);
        let main = repo.commit("fix: main");
        repo.git(&["merge", "--no-ff", "--no-commit", "side"]);
        if adjust {
            fs::write(repo.0.join("side"), "resolved").unwrap();
            repo.git(&["add", "side"]);
        }
        let merge = repo.commit(message);
        let before = repo.git(&["count-objects", "-v"]);
        let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
        let mut expected = vec![side, main];
        expected.sort();
        expected.push(merge);
        assert_eq!(
            state.commits.iter().map(|c| &c.id).collect::<Vec<_>>(),
            expected.iter().collect::<Vec<_>>()
        );
        let last = state.commits.last().unwrap();
        assert_eq!(last.message.trim_end(), message);
        assert_eq!(
            last.kind,
            CommitKind::Merge {
                resolution_change: adjust
            }
        );
        assert_eq!(before, repo.git(&["count-objects", "-v"]));
    }
}

#[test]
fn first_release_uses_the_initial_version_only_when_a_bump_is_due() {
    use bumpthis_git::StableVersion;
    for (tag, bumped, initial, expected) in [
        (None, None, None, None),
        (None, Some("1.0.0"), None, Some("0.1.0")),
        (None, Some("0.0.1"), Some("2.0.0"), Some("2.0.0")),
        (Some("v0.0.0"), Some("0.0.1"), Some("2.0.0"), Some("0.0.1")),
    ] {
        let repo = Repository::new();
        repo.commit("chore: base");
        if let Some(tag) = tag {
            repo.git(&["tag", tag]);
        }
        let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
        let next = state.next_version(
            bumped.and_then(StableVersion::parse),
            initial.and_then(StableVersion::parse),
        );
        assert_eq!(next.as_ref().map(StableVersion::as_str), expected);
    }
}

#[test]
fn unborn_head_has_an_empty_unreleased_history() {
    let repo = Repository::new();
    let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
    assert!(state.last_release.is_none() && state.commits.is_empty());
    assert_eq!(state.current_version(), "0.0.0");
}

#[test]
fn damaged_head_is_not_an_empty_history() {
    let missing = "1".repeat(40);
    for content in ["", "garbage", &missing] {
        let repo = Repository::new();
        repo.commit("first");
        let branch = repo.git(&["symbolic-ref", "HEAD"]);
        std::fs::write(repo.0.join(".git").join(branch.trim()), content).unwrap();
        let state = read_release_state(&repo.0, &TagFormat::default());
        assert!(state.is_err(), "{content}");
    }
}

#[test]
fn equal_precedence_tags_on_distinct_commits_are_ambiguous() {
    for same_commit in [false, true] {
        let repo = Repository::new();
        repo.commit("first");
        repo.git(&["tag", "v1.0.0+build.1"]);
        if !same_commit {
            repo.commit("second");
        }
        repo.git(&["tag", "v1.0.0+build.2"]);
        let result = read_release_state(&repo.0, &TagFormat::default());
        if same_commit {
            assert_eq!(result.unwrap().current_version(), "1.0.0+build.1");
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.code, "git.ambiguous_release");
            assert_eq!(
                error.location,
                Some(bumpthis_core::Location::Tag("v1.0.0+build.1".into()))
            );
            assert!(error.message.contains("v1.0.0+build.2"));
            assert!(error.suggestion.contains("distinct versions"));
        }
    }
}

#[test]
fn a_visible_release_must_cover_every_reached_shallow_boundary() {
    let source = Repository::new();
    source.commit("root");
    source.git(&["switch", "-qc", "side"]);
    source.commit("feat: side");
    source.git(&["switch", "-q", "main"]);
    source.commit("release");
    source.git(&["tag", "v2.0.0"]);
    source.git(&["merge", "--no-ff", "-m", "Merge side", "side"]);
    let tmp = Repository::new();
    tmp.git(&[
        "clone",
        "-q",
        "--depth",
        "2",
        "--no-local",
        source.0.to_str().unwrap(),
        "clone",
    ]);
    let clone = tmp.0.join("clone");
    assert_eq!(git(&clone, &["tag", "--list"]), "v2.0.0");
    let error = read_release_state(&clone, &TagFormat::default()).unwrap_err();
    assert!(error.to_string().contains("fetch full history and tags"));
}

#[test]
fn repository_access_errors_identify_the_directory_and_next_command() {
    let repo = Repository::new();
    // Turn the fixture root into an ordinary directory outside any repository.
    fs::rename(repo.0.join(".git"), repo.0.join("saved-git")).unwrap();
    for (path, code, suggestion) in [
        (
            repo.0.clone(),
            "git.command_failed",
            "git rev-parse --git-dir",
        ),
        (repo.0.join("missing"), "git.cannot_run", "git --version"),
    ] {
        let error = read_release_state(&path, &TagFormat::default()).unwrap_err();
        assert_eq!(error.code, code);
        assert!(error.suggestion.contains(suggestion), "{error}");
        assert_eq!(
            error.location,
            Some(bumpthis_core::Location::Repository(
                path.display().to_string()
            ))
        );
    }
}

#[test]
fn revert_pairs_cancel_before_computing_the_bump_and_notes() {
    use bumpthis_core::{Bump, BumpRules, VersionStage};
    for template in [
        None, // Git's generated message
        Some("revert: withdraw feature\n\nRefs: SHORT"),
        Some("revert: SHORT"),
        Some("revert: SHORT\n\nRefs: #16"),
        Some("revert: withdraw feature\n\nThis reverts commit FULL.\n\nRefs: #16"),
        Some("revert: withdraw feature\n\nReverts: SHORT\nRefs: #16"),
    ] {
        let repo = Repository::new();
        repo.commit("chore: base");
        fs::write(repo.0.join("feature"), "on").unwrap();
        repo.git(&["add", "feature"]);
        let original = repo.commit("feat: ship feature");
        if let Some(message) = template {
            repo.commit(
                &message
                    .replace("SHORT", &original[..9])
                    .replace("FULL", &original),
            );
        } else {
            repo.git(&["revert", "--no-edit", &original]);
        }
        let revert = repo.git(&["rev-parse", "HEAD"]);
        let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
        let report = state.bump(VersionStage::OneAndAbove, &BumpRules::default());
        assert_eq!(report.bump, Bump::None);
        assert_eq!(report.commits[2].revert_target.as_ref(), Some(&original));
        assert_eq!(report.commits[1].cancelled_by.as_ref(), Some(&revert));
        assert_eq!(report.release_commits().count(), 1); // only the base chore
    }
}

#[test]
fn revert_chains_undo_only_active_effects_in_history_order() {
    use Bump::{Minor, None, Patch};
    use bumpthis_core::{Bump, BumpRules, Rule, VersionStage};

    // Each number indexes a previous commit, with the original feature at 0.
    for (released, targets, impact, entry, last_rule) in [
        (false, vec![0, 1], Minor, Some(0), Rule::RevertInRange),
        (false, vec![0, 0], None, Option::None, Rule::RevertNoEffect),
        (
            false,
            vec![0, 1, 2],
            None,
            Option::None,
            Rule::RevertInRange,
        ),
        (
            false,
            vec![0, 0, 2],
            None,
            Option::None,
            Rule::RevertNoEffect,
        ),
        (
            false,
            vec![0, 1, 0, 1],
            None,
            Option::None,
            Rule::RevertNoEffect,
        ),
        (true, vec![0], Patch, Some(1), Rule::RevertReleased),
        (true, vec![0, 0], Patch, Some(1), Rule::RevertNoEffect),
        (true, vec![0, 1], None, Option::None, Rule::RevertInRange),
        (true, vec![0, 1, 2], Patch, Some(1), Rule::RevertInRange),
        (true, vec![0, 1, 0], Patch, Some(3), Rule::RevertReleased),
    ] {
        let repo = Repository::new();
        let mut ids = vec![repo.commit("feat: start")];
        if released {
            repo.git(&["tag", "v1.0.0"]);
        }
        for &target in &targets {
            ids.push(repo.commit(&format!("revert: {}", ids[target])));
        }
        let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
        let report = state.bump(VersionStage::OneAndAbove, &BumpRules::default());
        assert_eq!(report.bump, impact, "{targets:?}");
        assert_eq!(
            report.release_commits().map(|c| &c.id).collect::<Vec<_>>(),
            entry.map(|i| &ids[i]).into_iter().collect::<Vec<_>>(),
            "{targets:?}"
        );
        let last = report.commits.last().unwrap();
        assert_eq!(last.rule, last_rule, "{targets:?}");
        assert_eq!(
            last.revert_target.as_ref(),
            Some(&ids[*targets.last().unwrap()])
        );
    }
}

#[test]
fn revert_requires_one_explicit_reachable_object() {
    use bumpthis_core::{Bump, BumpRules, Rule, VersionStage};

    let repo = Repository::new();
    let tree = repo.git(&["write-tree"]);
    // These two commit objects share a four-digit prefix. Only the first is
    // reachable, so searching the unreleased range alone would mispair it.
    let [original, unreachable] = [357, 422].map(|n| {
        let data = format!("tree {tree}\nauthor A <a@b> 1000000000 +0000\ncommitter A <a@b> 1000000000 +0000\n\nfeat: {n}\n");
        fs::write(repo.0.join("object"), data).unwrap();
        repo.git(&["hash-object", "-w", "-t", "commit", "object"])
    });
    assert_eq!(original[..4], unreachable[..4]);
    repo.git(&["switch", "--detach", &original]);
    let other = repo.commit("fix: keep this change");
    for message in [
        "revert!: no evidence".to_owned(),
        format!("revert: {}", &original[..4]),
        format!("revert: {unreachable}"),
        format!("revert: {tree}"),
        "revert: deadbeef".to_owned(),
        format!("revert: rollback\n\nRefs: {original}, {other}"),
        format!("revert: {original}\n\nReverts: {other}"),
        format!("revert: title mentions {original} in passing"),
    ] {
        repo.commit(&message);
        let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
        let report = state.bump(VersionStage::OneAndAbove, &BumpRules::default());
        let last = report.commits.last().unwrap();
        assert_eq!(
            (last.rule, last.bump),
            (Rule::UnresolvedRevert, Bump::None),
            "{message}"
        );
        assert_eq!(report.bump, Bump::Minor);
    }
    // Both markers identify the same object. The unrelated fix still counts.
    repo.commit(&format!(
        "revert: {}\n\nThis reverts commit {original}.",
        &original[..10]
    ));
    let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
    let report = state.bump(VersionStage::OneAndAbove, &BumpRules::default());
    assert_eq!(report.bump, Bump::Patch);
    assert_eq!(
        report.release_commits().map(|c| &c.id).collect::<Vec<_>>(),
        [&other]
    );
}

#[test]
fn revert_merge_undoes_only_the_changes_outside_its_mainline() {
    use bumpthis_core::{Bump, BumpRules, Rule, VersionStage};

    for (mainline, restore, impact) in [
        ("1", false, Bump::Patch),
        ("2", false, Bump::Minor),
        ("1", true, Bump::Minor),
        ("2", true, Bump::Minor),
    ] {
        let repo = Repository::new();
        repo.commit("chore: base");
        repo.git(&["tag", "v1.0.0"]);
        repo.git(&["switch", "-c", "topic"]);
        fs::write(repo.0.join("feature"), "on").unwrap();
        repo.git(&["add", "feature"]);
        let feature = repo.commit("feat: ship feature");
        repo.git(&["switch", "main"]);
        fs::write(repo.0.join("fix"), "fixed").unwrap();
        repo.git(&["add", "fix"]);
        let fix = repo.commit("fix: keep this change");
        repo.git(&["merge", "--no-ff", "--no-edit", "topic"]);
        let merge = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["revert", "-m", mainline, "--no-edit", &merge]);
        let revert = repo.git(&["rev-parse", "HEAD"]);
        if restore {
            repo.git(&["revert", "--no-edit", &revert]);
        }

        let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
        let report = state.bump(VersionStage::OneAndAbove, &BumpRules::default());
        let (kept, removed) = if mainline == "1" {
            (&fix, &feature)
        } else {
            (&feature, &fix)
        };
        let mut entries: Vec<_> = report.release_commits().map(|c| &c.id).collect();
        let mut expected = vec![kept];
        if restore {
            expected.push(removed);
        }
        entries.sort();
        expected.sort();
        assert_eq!(report.bump, impact);
        assert_eq!(entries, expected);
        let decision = |id: &String| report.commits.iter().find(|c| &c.id == id).unwrap();
        assert_eq!(decision(&revert).revert_target.as_ref(), Some(&merge));
        assert_eq!(
            decision(removed).cancelled_by.as_ref(),
            (!restore).then_some(&revert)
        );
        if restore {
            assert_eq!(report.commits.last().unwrap().rule, Rule::RevertInRange);
            assert_eq!(
                report.commits.last().unwrap().revert_target.as_ref(),
                Some(&revert)
            );
        }
    }
}

#[test]
fn revert_merge_requires_mainline_evidence_and_cancels_the_introduced_range_once() {
    use bumpthis_core::{Bump, BumpRules, Rule, VersionStage};

    let repo = Repository::new();
    let base = repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    repo.git(&["switch", "-c", "topic"]);
    fs::write(repo.0.join("feature"), "on").unwrap();
    repo.git(&["add", "feature"]);
    let feature = repo.commit("feat: introduce feature");
    let fix = repo.commit("fix: adjust feature");
    let removed = repo.commit("feat: abandoned idea");
    let undo = repo.commit(&format!("revert: {removed}"));
    repo.git(&["switch", "main"]);
    repo.git(&["merge", "--no-ff", "--no-edit", "topic"]);
    let merge = repo.git(&["rev-parse", "HEAD"]);
    let marker = |parent: &str| {
        format!(
            "revert: rollback\n\nThis reverts commit {merge}, reversing\nchanges made to {parent}."
        )
    };

    for (message, rule, impact) in [
        (
            format!("revert: {merge}"),
            Rule::UnresolvedRevert,
            Bump::Minor,
        ),
        (marker(&feature), Rule::UnresolvedRevert, Bump::Minor), // not a parent
        (marker(&base), Rule::RevertInRange, Bump::None),
        (marker(&base), Rule::RevertNoEffect, Bump::None),
    ] {
        repo.commit(&message);
        let state = read_release_state(&repo.0, &TagFormat::default()).unwrap();
        let report = state.bump(VersionStage::OneAndAbove, &BumpRules::default());
        let last = report.commits.last().unwrap();
        assert_eq!((last.rule, report.bump), (rule, impact));
        let entries: Vec<_> = report.release_commits().map(|c| &c.id).collect();
        if impact == Bump::None {
            assert!(entries.is_empty());
        } else {
            assert_eq!(entries, [&feature, &fix]);
        }
        let abandoned = report.commits.iter().find(|c| c.id == removed).unwrap();
        assert_eq!(abandoned.cancelled_by.as_ref(), Some(&undo));
    }
}
