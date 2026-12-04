use bumpthis_core::{Bump, Diagnostic, Rule};

use crate::{prediction::predict, repository::RepositoryArgs};

fn rule_name(rule: Rule) -> &'static str {
    match rule {
        Rule::BreakingChange => "breaking change",
        Rule::BreakingBeforeOne => "breaking change before 1.0.0",
        Rule::FeatureBeforeOne => "feature before 1.0.0",
        Rule::Type => "type mapping",
        Rule::UnmappedType => "unmapped type",
        Rule::NonConventional => "non-conventional",
        Rule::IgnoredMerge => "ignored merge",
        Rule::Cancelled => "cancelled by revert",
        Rule::RevertInRange => "revert within release range",
        Rule::RevertReleased => "revert of released change",
        Rule::RevertNoEffect => "revert has no effect",
        Rule::UnresolvedRevert => "unresolved revert target",
    }
}

pub fn run(args: RepositoryArgs) -> Result<(), Diagnostic> {
    let prediction = predict(args, "explain")?;
    let mut deciding = None;
    for (commit, decision) in prediction
        .state
        .commits
        .iter()
        .zip(&prediction.report.commits)
    {
        if deciding.is_none()
            && decision.bump != Bump::None
            && decision.bump == prediction.report.bump
        {
            deciding = Some(commit);
        }
        let bump = decision.bump;
        let rule = rule_name(decision.rule);
        let classification = if decision.commit.is_err() && decision.rule != Rule::NonConventional {
            ", non-conventional"
        } else {
            ""
        };
        println!(
            "{}  {}  {bump} ({rule}{classification})",
            commit.short_id, commit.subject
        );
    }
    if let Some(commit) = deciding {
        println!("Deciding commit: {}  {}", commit.short_id, commit.subject);
    }
    prediction.print_summary();
    Ok(())
}
