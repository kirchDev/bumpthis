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

pub fn run(args: RepositoryArgs, json: bool) -> Result<(), Diagnostic> {
    let prediction = predict(args, "explain")?;
    let mut deciding = None;
    let mut commits = Vec::new();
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
        if json {
            commits.push(serde_json::json!({
                "id": commit.id,
                "shortId": commit.short_id,
                "subject": commit.subject,
                "bump": bump.to_string(),
                "rule": rule,
                "conventional": decision.commit.is_ok(),
            }));
            continue;
        }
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
    if json {
        let mut data = prediction.json_summary();
        data["commits"] = serde_json::json!(commits);
        data["decidingCommit"] = serde_json::json!(deciding.map(|commit| &commit.id));
        crate::output::success("explain", data);
        return Ok(());
    }
    if let Some(commit) = deciding {
        println!("Deciding commit: {}  {}", commit.short_id, commit.subject);
    }
    prediction.print_summary();
    Ok(())
}
