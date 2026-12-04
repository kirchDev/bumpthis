use bumpthis_core::{Bump, Diagnostic, Rule};

use crate::{
    prediction::ForecastArgs,
    prediction::{Prediction, predict},
};
use serde_json::{Value, json};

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

fn deciding_commit(prediction: &Prediction) -> Option<&bumpthis_git::Commit> {
    let bump = prediction.report.bump;
    if bump == Bump::None || bump != prediction.bump {
        return None;
    }
    prediction
        .state
        .commits
        .iter()
        .zip(&prediction.report.commits)
        .find(|(_, decision)| decision.bump == bump)
        .map(|(commit, _)| commit)
}

fn json_data(prediction: &Prediction) -> Value {
    let commits: Vec<_> = prediction
        .state
        .commits
        .iter()
        .zip(&prediction.report.commits)
        .map(|(commit, decision)| {
            let (number, strategy, evidence) = prediction.state.pull_requests.attribution(commit);
            json!({
                "pullRequest": number,
                "strategy": strategy.as_str(),
                "evidence": evidence,
                "id": commit.id,
                "shortId": commit.short_id,
                "subject": commit.subject,
                "bump": decision.bump.to_string(),
                "rule": rule_name(decision.rule),
                "conventional": decision.commit.is_ok(),
            })
        })
        .collect();
    let mut data = prediction.json_summary();
    if let Some(name) = &prediction.deciding_member {
        data["decidingMember"] = json!(name);
    }
    if !prediction.dependency_paths.is_empty() {
        data["dependencyPaths"] = json!(prediction.dependency_paths);
    }
    if !prediction.detection.is_empty() {
        data["detection"] = json!(prediction.detection);
    }
    data["commits"] = Value::Array(commits);
    data["decidingCommit"] = json!(deciding_commit(prediction).map(|commit| &commit.id));
    data
}

pub fn document(args: ForecastArgs) -> Result<Value, Value> {
    predict(args, "explain")
        .map(|prediction| crate::output::success_document("explain", json_data(&prediction)))
        .map_err(|error| crate::output::failure_document("explain", &error))
}

pub fn run(args: crate::notes::Args, json: bool) -> Result<(), Diagnostic> {
    let prediction = args.predict("explain")?;
    if json {
        crate::output::success("explain", json_data(&prediction));
        return Ok(());
    }
    for note in &prediction.detection {
        println!("{note}");
    }
    for (commit, decision) in prediction
        .state
        .commits
        .iter()
        .zip(&prediction.report.commits)
    {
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
    for commit in &prediction.state.commits {
        let (number, strategy, evidence) = prediction.state.pull_requests.attribution(commit);
        let source = number.map_or_else(|| "strategy".into(), |n| format!("PR #{n}"));
        println!(
            "{}  {source}: {} ({evidence})",
            commit.short_id,
            strategy.as_str()
        );
    }
    if let Some(commit) = deciding_commit(&prediction) {
        println!("Deciding commit: {}  {}", commit.short_id, commit.subject);
    }
    if let Some(name) = &prediction.deciding_member {
        println!("Deciding member: {name}");
    }
    for path in &prediction.dependency_paths {
        println!("Dependency: {}", path.join(" -> "));
    }
    prediction.print_summary();
    Ok(())
}
