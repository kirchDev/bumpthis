use super::*;

#[test]
fn parses_headers_and_reports_non_conventional_messages() {
    for (message, kind, scope, breaking, description) in [
        (
            "docs: correct spelling of CHANGELOG",
            "docs",
            None,
            false,
            "correct spelling of CHANGELOG",
        ),
        (
            "feat(lang): add Polish language",
            "feat",
            Some("lang"),
            false,
            "add Polish language",
        ),
        ("feat!: send an email", "feat", None, true, "send an email"),
        (
            "feat(api)!: send a notification: now",
            "feat",
            Some("api"),
            true,
            "send a notification: now",
        ),
    ] {
        let commit = parse(message).unwrap();
        assert_eq!(
            (
                commit.kind.as_str(),
                commit.scope.as_deref(),
                commit.breaking,
                commit.description.as_str()
            ),
            (kind, scope, breaking, description),
            "{message}"
        );
    }
    for message in [
        "",
        "Merge branch 'main'",
        "fix bug: bad type",
        "fix(): empty scope",
        "fix(a: unclosed",
        "fix:no space",
        "fix: ",
        "fix: change\nmissing blank line",
    ] {
        assert!(parse(message).is_err(), "{message}");
    }
}

#[test]
fn calendar_requires_a_date_only_when_a_bump_is_pending() {
    use crate::{ReleaseContext, StableVersion, VersionScheme};

    let scheme = VersionScheme::CalVer.implementation();
    let initial = StableVersion::parse("0.1.0").unwrap();
    let context = ReleaseContext::default();

    assert!(
        scheme
            .next_release(Bump::Patch, None, &initial, context)
            .is_err()
    );
    assert!(
        scheme
            .next_release(Bump::None, None, &initial, context)
            .unwrap()
            .is_none()
    );
}

#[test]
fn separates_free_form_body_and_ordered_multiline_footers() {
    let racing_body = "Introduce a request id and a reference to latest request. Dismiss\n\
                       incoming responses other than from latest request.\n\n\
                       Remove timeouts which were used to mitigate the racing issue but are\n\
                       obsolete now.";
    for (message, body, trailers, breaking) in [
        (
            "fix: x\n\nReviewed-by: Z\n\nRefs #133\n\n",
            None,
            vec![("Reviewed-by", "Z"), ("Refs", "133")],
            false,
        ),
        (
            "fix: correct minor typos in code\n\nSee the issue for details\n\non typos fixed.\n\nReviewed-by: Z\nRefs #133",
            Some("See the issue for details\n\non typos fixed."),
            vec![("Reviewed-by", "Z"), ("Refs", "133")],
            false,
        ),
        (
            &format!(
                "fix: prevent racing of requests\n\n{racing_body}\n\nReviewed-by: Z\nRefs: #123"
            ),
            Some(racing_body),
            vec![("Reviewed-by", "Z"), ("Refs", "#123")],
            false,
        ),
        (
            "revert: let us never again speak of the noodle incident\n\nRefs: 676104e, a215868",
            None,
            vec![("Refs", "676104e, a215868")],
            false,
        ),
        (
            "feat: allow extending config\n\nBREAKING CHANGE: extends now selects a profile\n\n",
            None,
            vec![("BREAKING CHANGE", "extends now selects a profile")],
            true,
        ),
        (
            "chore!: drop Node 6\r\n\r\nBREAKING-CHANGE: first line\r\ncontinued\r\n\r\nmore details\r\nRefs: #1\r\n",
            None,
            vec![
                ("BREAKING-CHANGE", "first line\ncontinued\n\nmore details"),
                ("Refs", "#1"),
            ],
            true,
        ),
        (
            "fix: change\n\nParagraph one.\nBREAKING CHANGE: inline text\n\nParagraph two.",
            Some("Paragraph one.\nBREAKING CHANGE: inline text\n\nParagraph two."),
            vec![],
            false,
        ),
        (
            "fix: change\n\nbreaking-change: ordinary trailer",
            None,
            vec![("breaking-change", "ordinary trailer")],
            false,
        ),
    ] {
        let commit = parse(message).unwrap();
        assert_eq!(commit.body.as_deref(), body, "{message}");
        let got: Vec<_> = commit
            .footers
            .iter()
            .map(|f| (f.token.as_str(), f.value.as_str()))
            .collect();
        assert_eq!(got, trailers, "{message}");
        assert_eq!(commit.breaking, breaking);
    }
}

#[test]
fn attributes_the_highest_bump_to_the_commits_and_rules() {
    let cases = [
        (
            "BREAK",
            "refactor!: change API",
            Bump::Major,
            Rule::BreakingChange,
        ),
        (
            "FEATURE",
            "Feat(lang): add Polish language",
            Bump::Minor,
            Rule::Type,
        ),
        ("FIX", "fix: correct typo", Bump::Patch, Rule::Type),
        ("PERF", "PERF: reuse buffer", Bump::Patch, Rule::Type),
        ("DOC", "docs: update README", Bump::None, Rule::UnmappedType),
        (
            "OTHER",
            "Merge branch 'main'",
            Bump::None,
            Rule::NonConventional,
        ),
    ];
    let rules = BumpRules::default();
    for count in 0..=cases.len() {
        let cases = &cases[cases.len() - count..];
        let commits = cases.iter().map(|(id, msg, _, _)| (*id, parse(msg)));
        let report = bump(commits, VersionStage::OneAndAbove, &rules);
        assert_eq!(report.bump, cases.first().map_or(Bump::None, |c| c.2));
        assert_eq!(report.commits.len(), cases.len());
        for (decision, (id, message, expected, rule)) in report.commits.iter().zip(cases) {
            assert_eq!(decision.id, *id);
            assert_eq!(decision.bump, *expected);
            assert_eq!(decision.rule, *rule);
            assert_eq!(decision.commit, parse(message));
        }
    }
}

#[test]
fn configures_the_type_map_and_both_pre_one_switches() {
    use VersionStage::{BelowOne, OneAndAbove};
    let mut rules = BumpRules::default();
    let messages = ["feat!: change the API", "FEAT: add an API"];
    let check = |stage, rules: &BumpRules, expected: [(Bump, Rule); 2]| {
        let report = bump(messages.map(|msg| (msg, parse(msg))), stage, rules);
        let got: Vec<_> = report.commits.iter().map(|d| (d.bump, d.rule)).collect();
        assert_eq!(got, expected);
    };
    let major = (Bump::Major, Rule::BreakingChange);
    let minor = (Bump::Minor, Rule::Type);
    let reduced_breaking = (Bump::Minor, Rule::BreakingBeforeOne);
    let reduced_feature = (Bump::Patch, Rule::FeatureBeforeOne);
    check(BelowOne, &rules, [reduced_breaking, minor]);
    for (breaking, feature, expected) in [
        (false, false, [major, minor]),
        (true, false, [reduced_breaking, minor]),
        (false, true, [major, reduced_feature]),
        (true, true, [reduced_breaking, reduced_feature]),
    ] {
        rules.breaking_as_minor_before_one = breaking;
        rules.feature_as_patch_before_one = feature;
        check(BelowOne, &rules, expected);
        check(OneAndAbove, &rules, [major, minor]);
    }
    rules.set_type_bump("Docs", Bump::Minor);
    rules.set_type_bump("perf", Bump::None);
    rules.breaking = Bump::Patch;
    for (message, expected, rule) in [
        ("DOCS: publish notes", Bump::Minor, Rule::Type),
        ("perf: cache details", Bump::None, Rule::Type),
        ("docs!: remove docs", Bump::Patch, Rule::BreakingChange),
    ] {
        let report = bump([(42, parse(message))], OneAndAbove, &rules);
        assert_eq!((report.bump, report.commits[0].rule), (expected, rule));
    }
}

#[test]
fn impact_predicts_both_next_versions_and_the_changes_own_bump() {
    let rules = BumpRules::default();
    let initial = StableVersion::parse("0.3.0").unwrap();
    for (tag, pending, message, before, after, bump) in [
        (
            Some("2.3.4"),
            "feat: search",
            "fix: sort",
            Some("2.4.0"),
            Some("2.4.0"),
            Bump::Patch,
        ),
        (
            Some("2.3.4"),
            "fix: sort",
            "feat!: replace API",
            Some("2.3.5"),
            Some("3.0.0"),
            Bump::Major,
        ),
        (
            None,
            "docs: guide",
            "feat!: change",
            None,
            Some("0.3.0"),
            Bump::Minor,
        ),
        (None, "docs: guide", "ci: check", None, None, Bump::None),
    ] {
        let baseline = tag.and_then(StableVersion::parse);
        let history = std::iter::once((1, parse(pending), HistoryEffect::Ordinary));
        let impact = impact_of_change(
            history,
            (2, parse(message).unwrap(), HistoryEffect::Ordinary),
            baseline.as_ref(),
            &initial,
            &rules,
        );
        assert_eq!(impact.before.as_ref().map(StableVersion::as_str), before);
        assert_eq!(impact.after.as_ref().map(StableVersion::as_str), after);
        assert_eq!(impact.bump, bump);
    }
}

#[test]
fn notes_are_opaque_to_footer_parsing() {
    let message = "chore: prepare release\n\nBEGIN_RELEASE_NOTES\nMigration guide\n\nBREAKING CHANGE: old clients need an adapter\nRelease-As: 9.0.0\nEND_RELEASE_NOTES\n\nSigned-off-by: Maintainer";
    let commit = parse(message).unwrap();
    assert!(!commit.breaking);
    assert_eq!(commit.footers.len(), 1);
    assert_eq!(commit.footers[0].token, "Signed-off-by");
    assert!(
        commit
            .body
            .unwrap()
            .contains("BREAKING CHANGE: old clients")
    );
    assert_eq!(crate::overrides::trailer(message, "Release-As"), None);
}

#[test]
fn configured_changelog_renders_templates_and_returns_template_errors() {
    use crate::changelog::{ChangelogOptions, EntryDetails, configured_changelog};
    let report = bump(
        [(1, parse("fix: retry"))],
        VersionStage::OneAndAbove,
        &BumpRules::default(),
    );
    let render = |source: &str| {
        configured_changelog(
            Some("0.1.0"),
            &report,
            &ChangelogOptions {
                changelog_template: Some(source.into()),
                ..Default::default()
            },
            |_| None,
            |_| EntryDetails::default(),
        )
    };
    assert_eq!(
        render("Custom notes").unwrap().markdown,
        "# 0.1.0\n\nCustom notes\n"
    );
    assert!(matches!(render("{{ missing }}"), Err(error) if error.message.contains("line 1")));
}
#[test]
fn built_in_schemes_apply_the_same_bump_to_different_release_contexts() {
    use crate::{ReleaseContext, StableVersion, VersionScheme};

    let baseline = StableVersion::parse("2026.3.9").unwrap();
    let initial = StableVersion::parse("0.1.0").unwrap();
    let tags = [("2026.3.10+linux".into(), "target".into())];
    let context = ReleaseContext {
        date: Some("2026-03-15".parse().unwrap()),
        tags: &tags,
    };

    for (scheme, expected) in [
        (VersionScheme::SemVer, "2027.0.0"),
        (VersionScheme::CalVer, "2026.3.11"),
    ] {
        let next =
            scheme
                .implementation()
                .next_release(Bump::Major, Some(&baseline), &initial, context);
        assert_eq!(next.unwrap().unwrap().as_str(), expected);
    }
}
