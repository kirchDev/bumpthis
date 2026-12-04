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
fn separates_free_form_body_and_ordered_multiline_footers() {
    for (message, body, trailers, breaking) in [
        (
            "fix: correct minor typos in code\n\nSee the issue for details\non typos fixed.\n\nReviewed-by: Z\nRefs #133",
            Some("See the issue for details\non typos fixed."),
            vec![("Reviewed-by", "Z"), ("Refs", "133")],
            false,
        ),
        (
            "feat: allow extending config\n\nBREAKING CHANGE: extends now selects a profile",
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
        assert_eq!(commit.body.as_deref(), body);
        let got: Vec<_> = commit
            .footers
            .iter()
            .map(|f| (f.token.as_str(), f.value.as_str()))
            .collect();
        assert_eq!(got, trailers);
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
